//! Scan d'un volume NTFS entier par lecture directe de la MFT (droits admin requis).
//!
//! La MFT est lue séquentiellement par blocs de 8 Mo : une seule passe, sans accès
//! aléatoire. Mesuré à froid : C: (NVMe, 6,6 Go de MFT) 6 s contre 46 s pour le
//! parcours ; E: (disque dur) 11 s contre 331 s.
//!
//! - Un fichier à plusieurs liens physiques n'est compté qu'une fois (premier nom).
//! - Les fichiers système ($MFT, $LogFile, $Extend\$UsnJrnl…) sont ignorés, comme
//!   dans le parcours, qui ne les voit pas.
//! - Petits fichiers : cumulés tout de suite dans leur dossier, jamais stockés.

use crate::scan::{BIG_FILE, Progress};
use crate::sys;
use crate::tree::{self, Method, NONE, Name, Own, Tree};
use std::collections::{HashMap, VecDeque};
use std::os::windows::io::OwnedHandle;
use std::sync::atomic::Ordering::Relaxed;
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GENERIC_READ};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BEGIN, FILE_FLAG_NO_BUFFERING, ReadFile, SetFilePointerEx,
};
use windows_sys::Win32::System::Ioctl::{FSCTL_GET_NTFS_VOLUME_DATA, NTFS_VOLUME_DATA_BUFFER};

const CHUNK: usize = 8 << 20;
/// Alignement exigé par les lectures sans cache.
const ALIGN: usize = 4096;
const ROOT_REC: usize = 5;
/// Enregistrements 0-23 : fichiers système (sauf 5, la racine).
const FIRST_USER_REC: usize = 24;

const ATTR_END: u32 = 0xFFFF_FFFF;
const ATTR_STANDARD_INFORMATION: u32 = 0x10;
const ATTR_LIST: u32 = 0x20;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
/// En-tête d'un attribut résident / non résident.
const RESIDENT_HEADER: usize = 0x18;
const NONRESIDENT_HEADER: usize = 0x40;

pub enum MftError {
    /// Pas les droits d'ouvrir le volume : relancer en admin.
    NotAdmin,
    /// Pas NTFS (FAT, exFAT, ReFS…), MFT illisible : le parcours prend le relais.
    Unsupported,
    Cancelled,
}

/// Tampon aligné sur 4 Ko, sans `unsafe` : une fenêtre alignée dans un Vec un peu plus grand.
struct AlignedBuf {
    v: Vec<u8>,
    off: usize,
    len: usize,
}

impl AlignedBuf {
    fn new(len: usize) -> AlignedBuf {
        let v = vec![0u8; len + ALIGN];
        let off = v.as_ptr().align_offset(ALIGN).min(ALIGN);
        AlignedBuf { v, off, len }
    }
    fn bytes(&mut self) -> &mut [u8] {
        &mut self.v[self.off..self.off + self.len]
    }
}

fn read_at(h: &OwnedHandle, off: u64, buf: &mut [u8]) -> Result<(), MftError> {
    let mut got = 0u32;
    // SAFETY: `h` est un handle ouvert possédé par l'appelant ; `buf` fait `buf.len()` octets
    // inscriptibles pendant l'appel ; lecture synchrone (pas d'OVERLAPPED).
    let ok = unsafe {
        SetFilePointerEx(sys::raw(h), off as i64, std::ptr::null_mut(), FILE_BEGIN) != 0
            && ReadFile(
                sys::raw(h),
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut got,
                std::ptr::null_mut(),
            ) != 0
    };
    if ok {
        Ok(())
    } else {
        Err(MftError::Unsupported)
    }
}

use crate::bytes::{u16_at, u32_at, u64_at};

/// Corrige les fins de secteur (« update sequence »). false si l'enregistrement est abîmé.
fn fixup(r: &mut [u8], sector: usize) -> bool {
    fn apply(r: &mut [u8], sector: usize) -> Option<()> {
        if r.len() < 48 || &r[0..4] != b"FILE" {
            return None;
        }
        let (ofs, cnt) = (usize::from(u16_at(r, 4)?), usize::from(u16_at(r, 6)?));
        if cnt < 2 || ofs + cnt * 2 > r.len() || (cnt - 1) * sector > r.len() {
            return None;
        }
        let usn = u16_at(r, ofs)?;
        for i in 1..cnt {
            let end = (i * sector).checked_sub(2)?;
            if u16_at(r, end)? != usn {
                return None;
            }
            r.copy_within(ofs + i * 2..ofs + i * 2 + 2, end);
        }
        Some(())
    }
    apply(r, sector).is_some()
}

/// Morceaux (lcn, nb de clusters) d'un attribut non résident.
fn runs(r: &[u8], mut p: usize) -> Vec<(i64, u64)> {
    let mut v = Vec::new();
    let mut lcn = 0i64;
    while p < r.len() && r[p] != 0 {
        let (nl, no) = ((r[p] & 0xF) as usize, (r[p] >> 4) as usize);
        p += 1;
        if p + nl + no > r.len() || nl > 8 || no > 8 {
            break;
        }
        let mut len = 0u64;
        for i in 0..nl {
            len |= u64::from(r[p + i]) << (8 * i);
        }
        p += nl;
        let mut off = 0i64;
        for i in 0..no {
            off |= i64::from(r[p + i]) << (8 * i);
        }
        if no > 0 && no < 8 && r[p + no - 1] & 0x80 != 0 {
            off |= -1i64 << (8 * no);
        }
        p += no;
        lcn = lcn.wrapping_add(off);
        // no == 0 : morceau creux (fichier « sparse ») : rien à lire.
        if no > 0 {
            v.push((lcn, len));
        }
    }
    v
}

/// Attributs d'un enregistrement : (type, octets de l'attribut, en-tête compris).
/// S'arrête au marqueur de fin ou au premier attribut qui déborde.
fn attributes(rec: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut a = u16_at(rec, 0x14).map_or(usize::MAX, usize::from);
    std::iter::from_fn(move || {
        let ty = u32_at(rec, a)?;
        let len = u32_at(rec, a + 4)? as usize;
        if ty == ATTR_END || len < RESIDENT_HEADER {
            return None;
        }
        let attr = rec.get(a..a + len)?;
        a += len;
        Some((ty, attr))
    })
}

/// `attr` vient d'`attributes` : au moins un en-tête résident.
fn is_resident(attr: &[u8]) -> bool {
    attr[8] == 0
}

/// Attribut sans nom (le flux principal pour $DATA).
fn is_unnamed(attr: &[u8]) -> bool {
    attr[9] == 0
}

/// $FILE_NAME résident : (n° du dossier parent, espace de noms, nom en UTF-16 s'il tient).
fn file_name(attr: &[u8]) -> Option<(u32, u8, Option<&[u8]>)> {
    if !is_resident(attr) {
        return None;
    }
    let v = attr.get(usize::from(u16_at(attr, 0x14)?)..)?;
    let parent = (u64_at(v, 0)? & 0xFFFF_FFFF) as u32;
    let len = usize::from(*v.get(0x40)?);
    let ns = *v.get(0x41)?;
    Some((parent, ns, v.get(0x42..0x42 + len * 2)))
}

/// $STANDARD_INFORMATION résident : date de dernière modification (secondes Unix).
fn modified(attr: &[u8]) -> Option<u32> {
    if !is_resident(attr) {
        return None;
    }
    let v = attr.get(usize::from(u16_at(attr, 0x14)?)..)?;
    Some(tree::unix_time(u64_at(v, 0x08)? as i64))
}

/// $DATA : (taille, taille allouée). None pour un morceau qui ne porte pas les tailles.
fn data_sizes(attr: &[u8]) -> Option<(u64, u64)> {
    if is_resident(attr) {
        // Stocké dans la MFT elle-même, rien d'alloué ailleurs.
        return Some((u64::from(u32_at(attr, 0x10)?), 0));
    }
    // Seul le premier morceau (VCN 0) porte les tailles.
    if attr.len() < NONRESIDENT_HEADER || u64_at(attr, 0x10)? != 0 {
        return None;
    }
    let flags = u16_at(attr, 0x0C)?;
    let size = u64_at(attr, 0x30)?;
    // Compressé ou creux : la taille réellement allouée est plus loin.
    let alloc = if flags & 0x8001 != 0 && attr.len() >= 0x48 {
        u64_at(attr, 0x40)?
    } else {
        u64_at(attr, 0x28)?
    };
    Some((size, alloc))
}

/// Ce qu'un enregistrement apporte sur un fichier ou dossier.
#[derive(Default)]
struct Part {
    parent: Option<u32>,
    name: Option<String>,
    /// Le nom trouvé est un nom DOS court : un nom Win32 le remplacera.
    dos: bool,
    data: Option<(u64, u64)>,
    /// Dernière modification (secondes Unix, 0 si inconnue).
    mtime: u32,
    has_list: bool,
    /// Extension du nom retenu (lue même quand le nom n'est pas décodé).
    ext: tree::Ext,
}

/// Analyse les attributs utiles d'un enregistrement (après fixup).
/// `names` : décoder le nom (dossiers, gros fichiers, fichiers à attributs répartis).
fn parse(rec: &[u8], names: bool) -> Part {
    let mut p = Part::default();
    for (ty, attr) in attributes(rec) {
        match ty {
            ATTR_LIST => p.has_list = true,
            ATTR_STANDARD_INFORMATION => p.mtime = modified(attr).unwrap_or(p.mtime),
            ATTR_FILE_NAME => {
                let Some((parent, ns, name)) = file_name(attr) else {
                    continue;
                };
                let is_dos = ns == 2;
                if p.parent.is_none() || (p.dos && !is_dos) {
                    p.parent = Some(parent);
                    p.dos = is_dos;
                    p.ext = name.map_or(tree::NO_EXT, |n| {
                        // Les 10 derniers caractères suffisent.
                        let tail = &n[n.len().saturating_sub(20)..];
                        let w: Vec<u16> = tail
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&c| u16::from_le_bytes(c))
                            .collect();
                        tree::ext_key(&w)
                    });
                    p.name = name.filter(|_| names).map(|n| {
                        let w: Vec<u16> = n
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&c| u16::from_le_bytes(c))
                            .collect();
                        String::from_utf16_lossy(&w)
                    });
                }
            }
            ATTR_DATA if is_unnamed(attr) => {
                if let Some(d) = data_sizes(attr) {
                    p.data = Some(d);
                }
            }
            _ => {}
        }
    }
    p
}

fn merge(into: &mut Part, p: Part) {
    if p.parent.is_some() && (into.parent.is_none() || (into.dos && !p.dos)) {
        into.parent = p.parent;
        into.name = p.name;
        into.dos = p.dos;
        into.ext = p.ext;
    }
    if into.data.is_none() {
        into.data = p.data;
    }
    into.mtime = into.mtime.max(p.mtime);
    into.has_list |= p.has_list;
}

/// Géométrie du volume et de la MFT.
struct Geometry {
    cluster: u64,
    record: usize,
    sector: usize,
    records: usize,
    mft_start: u64,
}

fn geometry(h: &OwnedHandle) -> Result<Geometry, MftError> {
    // SAFETY: structure C de simples entiers : tout à zéro est une valeur valide.
    let mut vd: NTFS_VOLUME_DATA_BUFFER = unsafe { std::mem::zeroed() };
    if !sys::ioctl(h, FSCTL_GET_NTFS_VOLUME_DATA, None::<&()>, &mut vd) {
        return Err(MftError::Unsupported); // pas NTFS
    }
    let (cl, rs, sec) = (
        u64::from(vd.BytesPerCluster),
        vd.BytesPerFileRecordSegment as usize,
        vd.BytesPerSector as usize,
    );
    if rs == 0
        || sec == 0
        || cl == 0
        || !CHUNK.is_multiple_of(rs)
        || !(cl as usize).is_multiple_of(rs) && !rs.is_multiple_of(cl as usize)
    {
        return Err(MftError::Unsupported);
    }
    let records =
        u64::try_from(vd.MftValidDataLength).map_err(|_| MftError::Unsupported)? / rs as u64;
    let mft_start = u64::try_from(vd.MftStartLcn).map_err(|_| MftError::Unsupported)?;
    Ok(Geometry {
        cluster: cl,
        record: rs,
        sector: sec,
        records: records as usize,
        mft_start,
    })
}

/// Enregistrement 0 = $MFT : ses morceaux disent où lire toute la table.
fn mft_runs(h: &OwnedHandle, g: &Geometry) -> Result<Vec<(i64, u64)>, MftError> {
    let mut b0 = AlignedBuf::new((g.cluster as usize).max(g.record).max(ALIGN));
    read_at(h, g.mft_start.saturating_mul(g.cluster), b0.bytes())?;
    let r0 = &mut b0.bytes()[..g.record];
    if !fixup(r0, g.sector) {
        return Err(MftError::Unsupported);
    }
    let v = attributes(r0)
        .find(|&(ty, a)| ty == ATTR_DATA && !is_resident(a) && is_unnamed(a))
        .and_then(|(_, a)| Some(runs(a, usize::from(u16_at(a, 0x20)?))))
        .unwrap_or_default();
    if v.is_empty() {
        Err(MftError::Unsupported)
    } else {
        Ok(v)
    }
}

/// Un dossier pendant la lecture (indexé par « slot », pas par n° d'enregistrement).
struct Dir {
    parent_rec: u32,
    name: Name,
    seen: bool,
    own: Own,
}

struct Big {
    parent_rec: u32,
    name: Name,
    size: u64,
    alloc: u64,
    mtime: u32,
}

/// Ce qui est retenu des enregistrements au fil de la lecture.
struct Collector {
    tree: tree::Builder,
    /// n° d'enregistrement → slot de dossier (NONE si aucun). La racine a le slot 0.
    dir_of: Vec<u32>,
    dirs: Vec<Dir>,
    bigs: Vec<Big>,
    /// Fichiers dont les attributs sont répartis sur plusieurs enregistrements
    /// (« attribute list ») : fusionnés à la fin. (dossier ?, ce qui est connu)
    pending: HashMap<u32, (Option<bool>, Part)>,
    /// Nom d'attente des dossiers pas encore vus.
    unknown: Name,
    /// Totaux par extension.
    exts: HashMap<tree::Ext, tree::ExtStat>,
    files: u64,
    bytes: u64,
    seen_dirs: u64,
}

impl Collector {
    fn new(records: usize, root_name: &str) -> Collector {
        let mut tree = tree::Builder::new(root_name);
        let unknown = tree.name("?");
        let mut c = Collector {
            tree,
            dir_of: vec![NONE; records],
            dirs: Vec::with_capacity(records / 8),
            bigs: Vec::new(),
            pending: HashMap::new(),
            unknown,
            exts: HashMap::new(),
            files: 0,
            bytes: 0,
            seen_dirs: 0,
        };
        c.slot(ROOT_REC as u32);
        c
    }

    fn slot(&mut self, rec: u32) -> Option<usize> {
        let s = self.dir_of.get_mut(rec as usize)?;
        if *s == NONE {
            *s = self.dirs.len() as u32;
            self.dirs.push(Dir {
                parent_rec: NONE,
                name: self.unknown,
                seen: false,
                own: Own::default(),
            });
        }
        Some(*s as usize)
    }

    /// Un enregistrement de la MFT (n° `i`), corrigé sur place.
    fn record(&mut self, i: usize, rec: &mut [u8], sector: usize) {
        if (i < FIRST_USER_REC && i != ROOT_REC) || !fixup(rec, sector) {
            return;
        }
        let (Some(flags), Some(base)) = (u16_at(rec, 0x16), u64_at(rec, 0x20)) else {
            return;
        };
        if flags & 1 == 0 {
            return; // libre
        }
        let is_dir = flags & 2 != 0;
        let base = (base & 0xFFFF_FFFF_FFFF) as usize;
        // Le nom ne sert que pour les dossiers et les gros fichiers : pour un
        // fichier, on relit l'enregistrement seulement s'il est gros.
        let mut part = parse(rec, is_dir || base != 0);
        if !is_dir && base == 0 && (part.has_list || part.data.is_some_and(|d| d.0 >= BIG_FILE)) {
            part = parse(rec, true);
        }
        if base != 0 {
            // Extension d'un autre enregistrement.
            if base < self.dir_of.len() {
                merge(&mut self.pending.entry(base as u32).or_default().1, part);
            }
            return;
        }
        if is_dir {
            self.seen_dirs += 1;
        }
        if part.has_list {
            let e = self.pending.entry(i as u32).or_default();
            e.0 = Some(is_dir);
            merge(&mut e.1, part);
        } else {
            self.commit(i, is_dir, part);
        }
    }

    fn commit(&mut self, rec: usize, is_dir: bool, p: Part) {
        // La racine est déjà dans l'arbre, sous le nom du lecteur.
        let Some(parent) = p.parent.filter(|_| rec != ROOT_REC) else {
            return;
        };
        let name = p.name.as_deref().unwrap_or("?");
        if is_dir {
            let Some(s) = self.slot(rec as u32) else {
                return;
            };
            let name = self.tree.name(name);
            let d = &mut self.dirs[s];
            d.parent_rec = parent;
            d.name = name;
            d.seen = true;
        } else {
            let (size, alloc) = p.data.unwrap_or((0, 0));
            self.files += 1;
            self.bytes += size;
            let x = self.exts.entry(p.ext).or_default();
            x.size += size;
            x.alloc += alloc;
            x.files += 1;
            if size >= BIG_FILE {
                let name = self.tree.name(name);
                self.bigs.push(Big {
                    parent_rec: parent,
                    name,
                    size,
                    alloc,
                    mtime: p.mtime,
                });
            } else if let Some(s) = self.slot(parent) {
                self.dirs[s].own.add(size, alloc, p.mtime, p.ext);
            }
        }
    }

    fn report(&self, prog: &Progress) {
        prog.dirs.store(self.seen_dirs, Relaxed);
        prog.files.store(self.files, Relaxed);
        prog.bytes.store(self.bytes, Relaxed);
    }

    /// Fusionne les fichiers répartis, puis construit l'arbre : parcours en largeur
    /// depuis la racine. Les dossiers qui ne remontent pas jusqu'à elle n'y sont pas.
    fn finish(mut self, prog: &Progress) -> Tree {
        for (rec, (is_dir, part)) in std::mem::take(&mut self.pending) {
            // Base jamais vue (libre ou abîmée) : on ignore les extensions orphelines.
            if let Some(is_dir) = is_dir {
                self.commit(rec as usize, is_dir, part);
            }
        }
        self.report(prog);
        let Collector {
            mut tree,
            dir_of,
            dirs,
            bigs,
            exts,
            ..
        } = self;
        for (e, s) in exts {
            tree.add_ext(e, s);
        }
        let (start, items) = child_lists(&dir_of, &dirs, &bigs);
        drop(dir_of);
        let mut queue = VecDeque::from([(0usize, 0u32)]);
        while let Some((s, node)) = queue.pop_front() {
            let kids = &items[start[s] as usize..start[s + 1] as usize];
            let sub = kids
                .iter()
                .filter(|&&it| it & BIG == 0)
                .map(|&it| it as usize);
            let big = kids
                .iter()
                .filter(|&&it| it & BIG != 0)
                .map(|&it| &bigs[(it & !BIG) as usize]);
            let range = tree.push_children(
                node,
                sub.clone().map(|d| dirs[d].name),
                big.map(|g| (g.name, g.size, g.alloc, g.mtime)),
                dirs[s].own,
            );
            queue.extend(sub.zip(range));
        }
        tree.finish(Method::Mft)
    }
}

/// Élément d'une liste d'enfants : slot de dossier, ou indice de gros fichier | BIG.
const BIG: u32 = 1 << 31;

/// Enfants de chaque dossier, au format compact : `items[start[s]..start[s + 1]]`.
fn child_lists(dir_of: &[u32], dirs: &[Dir], bigs: &[Big]) -> (Vec<u32>, Vec<u32>) {
    let parent_slot = |rec: u32| -> u32 { dir_of.get(rec as usize).copied().unwrap_or(NONE) };
    let mut count = vec![0u32; dirs.len() + 1];
    let mut dir_parent = vec![NONE; dirs.len()];
    for (s, d) in dirs.iter().enumerate().skip(1) {
        if d.seen {
            let p = parent_slot(d.parent_rec);
            if p != NONE && p as usize != s {
                dir_parent[s] = p;
                count[p as usize] += 1;
            }
        }
    }
    let big_parent: Vec<u32> = bigs.iter().map(|g| parent_slot(g.parent_rec)).collect();
    for &p in &big_parent {
        if p != NONE {
            count[p as usize] += 1;
        }
    }
    let mut start = vec![0u32; dirs.len() + 1];
    for i in 0..dirs.len() {
        start[i + 1] = start[i] + count[i];
    }
    let mut fill = start.clone();
    let mut items = vec![0u32; start[dirs.len()] as usize];
    let tagged = dir_parent.iter().enumerate().map(|(s, &p)| (s as u32, p));
    let tagged = tagged.chain(
        big_parent
            .iter()
            .enumerate()
            .map(|(g, &p)| (g as u32 | BIG, p)),
    );
    for (it, p) in tagged {
        if p != NONE {
            items[fill[p as usize] as usize] = it;
            fill[p as usize] += 1;
        }
    }
    (start, items)
}

/// Le volume peut-il être lu directement (droits admin effectifs) ? Plus fiable que
/// l'indicateur « élevé » du jeton, que certains lancements à droits réduits gardent.
pub fn can_read_volume(letter: char) -> bool {
    sys::open_volume(letter, GENERIC_READ, 0).is_ok()
}

/// Scanne tout le volume `letter` (ex. 'C'). `root_name` : nom affiché de la racine.
pub fn scan(letter: char, root_name: &str, prog: &Progress) -> Result<Tree, MftError> {
    let h = sys::open_volume(letter, GENERIC_READ, FILE_FLAG_NO_BUFFERING).map_err(|e| {
        if e == ERROR_ACCESS_DENIED {
            MftError::NotAdmin
        } else {
            MftError::Unsupported
        }
    })?;
    let g = geometry(&h)?;
    let mft = mft_runs(&h, &g)?;
    let mut c = Collector::new(g.records, root_name);
    let mut buf = AlignedBuf::new(CHUNK);
    let mut idx = 0usize;
    'outer: for &(lcn, len) in &mft {
        let mut off = u64::try_from(lcn)
            .map_err(|_| MftError::Unsupported)?
            .saturating_mul(g.cluster);
        let mut left = len.saturating_mul(g.cluster);
        while left > 0 {
            if prog.cancel.load(Relaxed) {
                return Err(MftError::Cancelled);
            }
            let n = (left as usize).min(CHUNK);
            let s = &mut buf.bytes()[..n];
            read_at(&h, off, s)?;
            for rec in s.chunks_exact_mut(g.record) {
                if idx >= g.records {
                    break 'outer;
                }
                c.record(idx, rec, g.sector);
                idx += 1;
            }
            c.report(prog);
            off += n as u64;
            left -= n as u64;
        }
    }
    drop(buf);
    drop(h);
    Ok(c.finish(prog))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enregistrement minimal valide (un secteur de 512 octets), attributs à partir de 0x38.
    fn record(attrs: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; 512];
        r[0..4].copy_from_slice(b"FILE");
        r[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        r[6..8].copy_from_slice(&2u16.to_le_bytes());
        r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        r[0x16..0x18].copy_from_slice(&1u16.to_le_bytes());
        r[0x38..0x38 + attrs.len()].copy_from_slice(attrs);
        r
    }

    fn attr(ty: u32, len: usize) -> Vec<u8> {
        let mut a = vec![0u8; len];
        a[0..4].copy_from_slice(&ty.to_le_bytes());
        a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        a
    }

    #[test]
    fn truncated_or_corrupt_records_never_panic() {
        assert_eq!(u32_at(&[1, 2, 3], 0), None);
        assert_eq!(u16_at(&[1, 2], 1), None);
        assert_eq!(u64_at(&[0; 8], usize::MAX - 2), None);
        assert!(!fixup(&mut [0u8; 20], 512));
        let mut short = record(&[]);
        short.truncate(100);
        assert!(!fixup(&mut short, 512));

        // $DATA non résident de 0x30 octets : trop court pour porter les tailles.
        let mut a = attr(ATTR_DATA, 0x30);
        a[8] = 1;
        let mut r = record(&a);
        assert!(fixup(&mut r, 512));
        assert!(parse(&r, true).data.is_none());

        // $FILE_NAME dont la valeur pointe hors de l'attribut.
        let mut a = attr(ATTR_FILE_NAME, 0x20);
        a[0x14..0x16].copy_from_slice(&0x1F0u16.to_le_bytes());
        assert!(parse(&record(&a), true).parent.is_none());

        // Attribut plus long que l'enregistrement, et enregistrement coupé n'importe où.
        let mut a = attr(ATTR_DATA, 0x18);
        a[4..8].copy_from_slice(&0x1000u32.to_le_bytes());
        let r = record(&a);
        assert!(parse(&r, true).data.is_none());
        for n in 0..r.len() {
            let _ = parse(&r[..n], true);
        }
    }

    #[test]
    fn resident_name_and_data() {
        // $FILE_NAME résident « ab » (parent 5, espace Win32), puis $DATA résident de 3 octets.
        let mut f = attr(ATTR_FILE_NAME, 0x18 + 0x42 + 4);
        f[0x14..0x16].copy_from_slice(&0x18u16.to_le_bytes());
        f[0x18] = 5;
        f[0x18 + 0x40] = 2;
        f[0x18 + 0x41] = 1;
        f[0x18 + 0x42..].copy_from_slice(&[b'a', 0, b'b', 0]);
        let mut d = attr(ATTR_DATA, 0x18);
        d[0x10..0x14].copy_from_slice(&3u32.to_le_bytes());
        let p = parse(
            &record(&[f, d, ATTR_END.to_le_bytes().to_vec()].concat()),
            true,
        );
        assert_eq!(
            (p.parent, p.name.as_deref(), p.data),
            (Some(5), Some("ab"), Some((3, 0)))
        );
    }
}
