//! Parcours parallèle, sans droits admin.
//!
//! - Chaque dossier est lu par blocs de 64 Ko avec GetFileInformationByHandleEx
//!   (FileIdExtdDirectoryInfo) : des centaines d'entrées par appel système, et la
//!   taille sur disque (AllocationSize) est fournie gratuitement.
//! - Les sous-dossiers sont parcourus dans l'ordre de leur numéro de fiche MFT : sur
//!   disque dur, la tête de lecture balaie la MFT au lieu de sauter (−18 % à froid sur
//!   E:, neutre sur SSD). Un tampon plus grand ou l'ouverture relative au dossier
//!   parent n'ont rien apporté (mesuré à froid et à chaud, 2026-11-29).
//! - Seuls les noms de dossiers et de gros fichiers sont convertis en UTF-8.
//! - L'arbre plat final est construit pendant le parcours (pas d'arbre
//!   intermédiaire) : les enfants d'un dossier sont réservés d'un bloc.
//! - Les dossiers impossibles à ouvrir sont notés avec le code d'erreur Windows.

use crate::i18n::{tr, trf};
use crate::linux::{self, ImageError};
use crate::mft::{self, MftError};
use crate::paths::drive_letter;
use crate::sys;
use crate::tree::{Builder, Method, Own, Tally, Tree, ext_key, unix_time};
use crate::usn::Mark;
use rayon::prelude::*;
use std::cell::RefCell;
use std::mem::offset_of;
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, GetLastError};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FULL_DIR_INFO, FILE_ID_BOTH_DIR_INFO, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo,
    FileFullDirectoryRestartInfo, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo,
    GetFileInformationByHandleEx,
};

/// Fichiers à partir de cette taille gardés individuellement.
pub const BIG_FILE: u64 = 256 * 1024 * 1024;
const BUF_BYTES: usize = 64 * 1024;
/// Bit « name surrogate » d'un tag de reparse (IsReparseTagNameSurrogate) :
/// jonctions et liens symboliques.
const REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub cancel: AtomicBool,
}

#[derive(Debug)]
pub enum ScanError {
    NotFound(PathBuf),
    /// Image .vhdx verrouillée par une machine virtuelle qui n'est pas une distribution WSL.
    InUseByVm(PathBuf),
    BadImage(PathBuf, ImageError),
    Cancelled,
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::NotFound(p) => {
                f.write_str(&trf("Dossier introuvable : {}", &[&p.display()]))
            }
            ScanError::InUseByVm(p) => f.write_str(&trf(
                "{} est utilisé par une machine virtuelle : impossible de le lire",
                &[&p.display()],
            )),
            ScanError::BadImage(p, e) => write!(f, "{} : {e}", p.display()),
            ScanError::Cancelled => f.write_str(tr("Analyse annulée")),
        }
    }
}

impl std::error::Error for ScanError {}

/// Threads du parcours de `root` : `DISKRAY_THREADS`, sinon 24 sur disque dur, sinon la
/// moitié des cœurs logiques (4 à 16).
pub fn threads(root: &Path) -> usize {
    if let Some(n) = std::env::var("DISKRAY_THREADS")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        return n;
    }
    // Mesuré à froid sur E: (disque dur) : 24 threads 280 s, 12 threads 320 s, 4 threads 469 s,
    // 48 threads 339 s. Le disque réordonne lui-même les lectures en attente.
    let letter = root
        .to_string_lossy()
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic);
    if letter.and_then(|l| sys::is_hdd(l.to_ascii_uppercase())) == Some(true) {
        return 24;
    }
    // Mesuré sur C: (SSD, 24 cœurs logiques) : 12 threads est le plus rapide ; au-delà,
    // la contention (verrou, disque) coûte plus qu'elle ne rapporte.
    (std::thread::available_parallelism().map_or(8, std::num::NonZero::get) / 2).clamp(4, 16)
}

/// Pseudo-chemin « tous les lecteurs » : les lecteurs locaux non amovibles, ensemble.
pub const ALL_DRIVES: &str = "::all";

pub fn is_all(root: &Path) -> bool {
    root.as_os_str().eq_ignore_ascii_case(ALL_DRIVES)
}

/// Lecteurs analysés par « tous les lecteurs » : ni amovibles, ni réseau.
pub fn all_drives() -> Vec<String> {
    crate::sys::drives()
        .into_iter()
        .filter(|d| !d.removable && !d.network)
        .map(|d| d.root)
        .collect()
}

/// Analyse plusieurs lecteurs en même temps (un disque chacun), réunis sous `name`.
/// Un lecteur illisible est sauté.
pub fn scan_many(roots: &[String], name: &str, prog: &Progress) -> Result<Tree, ScanError> {
    let parts = roots.iter().map(|r| (r.clone(), None)).collect();
    scan_parts(parts, name, prog).map(|(t, _)| t)
}

/// Arbre d'un lecteur déjà connu (gardé en mémoire ou enregistré), avec sa position dans
/// le journal NTFS ; `None` : à analyser.
pub type Known = Box<dyn FnOnce() -> Option<(Tree, Option<Mark>)> + Send>;

/// Comme `scan_many`, mais les lecteurs déjà connus ne sont pas analysés de nouveau.
/// Renvoie aussi la position du journal de chaque lecteur (prise avant son analyse).
pub fn scan_parts(
    parts: Vec<(String, Option<Known>)>,
    name: &str,
    prog: &Progress,
) -> Result<(Tree, Vec<Mark>), ScanError> {
    let subs: Vec<Progress> = parts.iter().map(|_| Progress::default()).collect();
    let results: Vec<Result<(Tree, Option<Mark>), ScanError>> = std::thread::scope(|s| {
        let handles: Vec<_> = parts
            .into_iter()
            .zip(&subs)
            .map(|((r, known), p)| {
                s.spawn(move || {
                    if let Some(k) = known.and_then(|k| k()) {
                        return Ok(k);
                    }
                    let mark = crate::usn::mark(&r);
                    scan_with_method(Path::new(&r), p).map(|t| (t, mark))
                })
            })
            .collect();
        // Avancement cumulé, et annulation transmise à chaque lecteur.
        while !handles.iter().all(|h| h.is_finished()) {
            let sum = |f: fn(&Progress) -> &AtomicU64| {
                subs.iter().map(|p| f(p).load(Relaxed)).sum::<u64>()
            };
            prog.files.store(sum(|p| &p.files), Relaxed);
            prog.dirs.store(sum(|p| &p.dirs), Relaxed);
            prog.bytes.store(sum(|p| &p.bytes), Relaxed);
            if prog.cancel.load(Relaxed) {
                for p in &subs {
                    p.cancel.store(true, Relaxed);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(Err(ScanError::Cancelled)))
            .collect()
    });
    if prog.cancel.load(Relaxed) {
        return Err(ScanError::Cancelled);
    }
    let (trees, marks): (Vec<Tree>, Vec<Option<Mark>>) =
        results.into_iter().filter_map(Result::ok).unzip();
    if trees.is_empty() {
        return Err(ScanError::NotFound(PathBuf::from(ALL_DRIVES)));
    }
    Ok((
        Tree::combine(name, trees),
        marks.into_iter().flatten().collect(),
    ))
}

/// Ce qui peut être scanné : un dossier, ou une image .vhdx.
pub fn check_target(root: &Path) -> Result<(), ScanError> {
    if is_all(root) || root.is_dir() || linux::is_vhdx(root) {
        Ok(())
    } else {
        Err(ScanError::NotFound(root.to_path_buf()))
    }
}

/// Choisit la méthode selon la cible : image .vhdx, distribution WSL, lecteur, dossier.
/// Lecteur entier en admin sur NTFS : lecture de la MFT ; sinon parcours des dossiers.
pub fn scan_with_method(root: &Path, prog: &Progress) -> Result<Tree, ScanError> {
    // Le parcours saute déjà les dossiers exclus ; la MFT et les images les lisent.
    scan_raw(root, prog).map(|mut t| {
        crate::exclude::apply(&mut t, &crate::exclude::rules());
        t
    })
}

fn scan_raw(root: &Path, prog: &Progress) -> Result<Tree, ScanError> {
    check_target(root)?;
    if is_all(root) {
        return scan_many(&all_drives(), crate::i18n::tr("Tous les lecteurs"), prog);
    }
    let threads = threads(root);
    let root_str = root.to_string_lossy();
    if linux::is_vhdx(root) {
        let distro = linux::distro_for(&root_str);
        if linux::is_locked(root) {
            // WSL tourne : son partage réseau donne le même contenu, plus lentement.
            return match distro {
                Some(d) => walk_tree(Path::new(&d.unc()), prog, threads, Method::WalkWsl),
                None => Err(ScanError::InUseByVm(root.to_path_buf())),
            };
        }
        let name = distro
            .as_ref()
            .map_or_else(|| root_str.to_string(), linux::Distro::unc);
        let live = distro.is_some_and(|d| linux::is_running(&d.name));
        return linux::scan_vhdx(
            root,
            &name,
            if live {
                Method::ImageLive
            } else {
                Method::Image
            },
            prog,
        );
    }
    if linux::is_wsl_path(&root_str) {
        return walk_tree(root, prog, threads, Method::WalkWsl);
    }
    if let Some(letter) = drive_letter(&root_str)
        && std::env::var_os("DISKRAY_NO_MFT").is_none()
    {
        match mft::scan(letter, &format!("{letter}:\\"), prog) {
            Ok(tree) => return Ok(tree),
            Err(MftError::Cancelled) => return Err(ScanError::Cancelled),
            Err(MftError::NotAdmin) => return walk_tree(root, prog, threads, Method::WalkNoAdmin),
            Err(MftError::Unsupported) => {}
        }
    }
    walk_tree(root, prog, threads, Method::Walk)
}

/// Partagé par les threads du parcours. Un seul verrou, pris une fois par dossier.
struct Ctx<'a> {
    tree: Mutex<Builder>,
    prog: &'a Progress,
    /// Dossiers ignorés à la racine (racine d'une distribution WSL : systèmes de
    /// fichiers virtuels et lecteurs Windows montés).
    skip_root: Vec<Vec<u16>>,
    /// Le système de fichiers donne le numéro de fiche de chaque entrée (NTFS, ReFS) :
    /// les sous-dossiers sont alors parcourus dans cet ordre.
    with_id: bool,
    /// Le dossier de départ seulement, sans descendre dans ses sous-dossiers.
    shallow: bool,
    /// Dossiers exclus des analyses (`exclude`).
    rules: crate::exclude::Rules,
}

/// Sous la racine d'une distribution WSL : /proc, /sys, /dev, /run sont virtuels
/// (tailles fictives) et /mnt contient les lecteurs Windows (déjà comptés ailleurs).
const WSL_SKIP: [&str; 5] = ["proc", "sys", "dev", "run", "mnt"];

thread_local! {
    // Vec<u64> : les entrées doivent être alignées sur 8 octets.
    static BUF: RefCell<Vec<u64>> = RefCell::new(vec![0u64; BUF_BYTES / 8]);
}

fn walk_tree(
    root: &Path,
    prog: &Progress,
    threads: usize,
    method: Method,
) -> Result<Tree, ScanError> {
    let root_str = root.to_string_lossy();
    let skip_root = if linux::is_wsl_root(&root_str) {
        WSL_SKIP
            .iter()
            .map(|s| s.encode_utf16().collect())
            .collect()
    } else {
        Vec::new()
    };

    // Préfixe \\?\ : chemins de plus de 260 caractères.
    let mut wpath: Vec<u16> = r"\\?\".encode_utf16().collect();
    let trimmed = root_str.trim_end_matches('\\');
    if let Some(letter) = drive_letter(trimmed) {
        // « \\?\C: » désignerait le volume lui-même : la racine garde sa barre finale.
        wpath.extend(format!("{letter}:\\").encode_utf16());
    } else if let Some(unc) = trimmed.strip_prefix(r"\\") {
        // Partage réseau \\serveur\partage → \\?\UNC\serveur\partage
        wpath.extend(format!(r"UNC\{unc}").encode_utf16());
    } else {
        wpath.extend(trimmed.encode_utf16());
    }
    let ctx = Ctx {
        tree: Mutex::new(Builder::new(&root_str)),
        prog,
        skip_root,
        with_id: supports_ids(&wpath),
        shallow: false,
        rules: crate::exclude::rules(),
    };

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(8 * 1024 * 1024)
        .build()
        .expect("pool rayon");
    pool.install(|| walk(&ctx, 0, &wpath));

    if prog.cancel.load(Relaxed) {
        return Err(ScanError::Cancelled);
    }
    Ok(ctx
        .tree
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .finish(method))
}

/// Contenu direct de `dir` (sous-dossiers vides, gros fichiers, petits fichiers cumulés),
/// pour mettre à jour un dossier sans relire ses sous-dossiers. Erreur : code Windows.
pub fn scan_shallow(dir: &str, method: Method) -> Result<Tree, u32> {
    let trimmed = dir.trim_end_matches('\\');
    let mut wpath: Vec<u16> = r"\\?\".encode_utf16().collect();
    match drive_letter(trimmed) {
        Some(letter) => wpath.extend(format!("{letter}:\\").encode_utf16()),
        None => wpath.extend(trimmed.encode_utf16()),
    }
    let prog = Progress::default();
    let ctx = Ctx {
        tree: Mutex::new(Builder::new(dir)),
        prog: &prog,
        skip_root: Vec::new(),
        with_id: false,
        shallow: true,
        rules: crate::exclude::rules(),
    };
    walk(&ctx, 0, &wpath);
    let tree = ctx
        .tree
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .finish(method);
    match tree.denied.first() {
        Some(&(_, code)) => Err(code),
        None => Ok(tree),
    }
}

struct Entry {
    name: Vec<u16>,
    size: u64,
    alloc: u64,
    mtime: u32,
}

fn walk(ctx: &Ctx, idx: u32, path: &[u16]) {
    if ctx.prog.cancel.load(Relaxed) {
        return;
    }
    let mut subdirs: Vec<(u64, Vec<u16>)> = Vec::new();
    let mut big: Vec<Entry> = Vec::new();
    let mut own = Own::default();
    let mut tally = Tally::default();
    let res = open_dir(path).and_then(|h| {
        list_dir(
            &h,
            ctx.with_id,
            &mut |name, attrs, size, alloc, tag, id, mtime| {
                if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                    // Jonctions et liens symboliques : non suivis. Les dossiers OneDrive
                    // sont aussi des points d'analyse, mais pas de ce type.
                    if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0
                        && tag & REPARSE_TAG_NAME_SURROGATE != 0
                    {
                        return;
                    }
                    if idx == 0 && ctx.skip_root.iter().any(|s| s.as_slice() == name) {
                        return;
                    }
                    if !ctx.rules.is_empty()
                        && ctx.rules.skips(
                            &String::from_utf16_lossy(path),
                            &String::from_utf16_lossy(name),
                        )
                    {
                        return;
                    }
                    subdirs.push((id, name.to_vec()));
                } else if size >= BIG_FILE {
                    tally.add(ext_key(name), size, alloc);
                    big.push(Entry {
                        name: name.to_vec(),
                        size,
                        alloc,
                        mtime,
                    });
                } else {
                    let e = ext_key(name);
                    tally.add(e, size, alloc);
                    own.add(size, alloc, mtime, e);
                }
            },
        )
    });
    subdirs.sort_unstable_by_key(|s| s.0);

    let big_bytes: u64 = big.iter().map(|e| e.size).sum();
    ctx.prog
        .files
        .fetch_add(u64::from(own.files) + big.len() as u64, Relaxed);
    ctx.prog.bytes.fetch_add(own.size + big_bytes, Relaxed);
    ctx.prog.dirs.fetch_add(1, Relaxed);

    let range = {
        let mut t = ctx
            .tree
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(code) = res {
            t.deny(idx, code);
        }
        t.add_exts(&tally);
        t.push_children(
            idx,
            subdirs.iter().map(|(_, n)| String::from_utf16_lossy(n)),
            big.iter()
                .map(|e| (String::from_utf16_lossy(&e.name), e.size, e.alloc, e.mtime)),
            own,
        )
    };
    drop(big);
    if ctx.shallow {
        return;
    }

    // On ne garde que les noms des sous-dossiers en attente : le chemin complet
    // n'est construit qu'à l'entrée de chacun (moins de RAM au pic).
    range
        .zip(subdirs)
        .collect::<Vec<_>>()
        .into_par_iter()
        .for_each(|(i, (_, name))| {
            let mut p = Vec::with_capacity(path.len() + 1 + name.len());
            p.extend_from_slice(path);
            if path.last() != Some(&u16::from(b'\\')) {
                p.push(u16::from(b'\\'));
            }
            p.extend_from_slice(&name);
            drop(name);
            walk(ctx, i, &p);
        });
}

fn open_dir(path: &[u16]) -> Result<OwnedHandle, u32> {
    let mut z = Vec::with_capacity(path.len() + 1);
    z.extend_from_slice(path);
    z.push(0);
    sys::open(
        &z,
        FILE_LIST_DIRECTORY,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_FLAG_BACKUP_SEMANTICS,
    )
}

/// Le système de fichiers sait-il donner les numéros de fiche (FileIdExtdDirectoryInfo) ?
/// Non pour FAT et exFAT ; un partage réseau dépend du serveur.
fn supports_ids(root: &[u16]) -> bool {
    const ERROR_INVALID_FUNCTION: u32 = 1;
    const ERROR_NOT_SUPPORTED: u32 = 50;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_INVALID_LEVEL: u32 = 124;
    !matches!(
        open_dir(root).and_then(|h| list_dir(&h, true, &mut |_, _, _, _, _, _, _| {})),
        Err(ERROR_INVALID_FUNCTION
            | ERROR_NOT_SUPPORTED
            | ERROR_INVALID_PARAMETER
            | ERROR_INVALID_LEVEL)
    )
}

/// `f(nom, attributs, taille, taille sur disque, tag de reparse, numéro MFT, modification)`.
pub(crate) type OnEntry<'a> = dyn FnMut(&[u16], u32, u64, u64, u32, u64, u32) + 'a;

/// Énumère un dossier. Avec `with_id`, donne aussi le numéro de fiche MFT (sinon 0).
fn list_dir(h: &OwnedHandle, with_id: bool, f: &mut OnEntry) -> Result<(), u32> {
    let (first, then) = if with_id {
        (FileIdExtdDirectoryRestartInfo, FileIdExtdDirectoryInfo)
    } else {
        (FileFullDirectoryRestartInfo, FileFullDirectoryInfo)
    };
    BUF.with(|b| {
        let mut b = b.borrow_mut();
        let len = (b.len() * 8) as u32;
        let mut class = first;
        loop {
            // SAFETY: `h` est un dossier ouvert et vivant ; le tampon fait `len` octets, est aligné
            // sur 8 et reste emprunté pendant l'appel.
            let ok = unsafe {
                GetFileInformationByHandleEx(sys::raw(h), class, b.as_mut_ptr().cast(), len)
            };
            class = then;
            if ok == 0 {
                // SAFETY: simple lecture du code d'erreur du thread.
                let e = unsafe { GetLastError() };
                return if e == ERROR_NO_MORE_FILES {
                    Ok(())
                } else {
                    Err(e)
                };
            }
            entries(&b, if with_id { &EXTD } else { &FULL }, f);
        }
    })
}

fn is_dot(name: &[u16]) -> bool {
    name == [u16::from(b'.')] || name == [u16::from(b'.'), u16::from(b'.')]
}

/// Position des champs utiles dans une entrée FILE_FULL_DIR_INFO ou FILE_ID_EXTD_DIR_INFO.
pub(crate) struct Fields {
    write: usize,
    size: usize,
    alloc: usize,
    attrs: usize,
    name_len: usize,
    /// EaSize pour FILE_FULL_DIR_INFO : il contient le tag de reparse d'un point d'analyse.
    tag: usize,
    id: Option<usize>,
    name: usize,
}

pub(crate) const FULL: Fields = Fields {
    write: offset_of!(FILE_FULL_DIR_INFO, LastWriteTime),
    size: offset_of!(FILE_FULL_DIR_INFO, EndOfFile),
    alloc: offset_of!(FILE_FULL_DIR_INFO, AllocationSize),
    attrs: offset_of!(FILE_FULL_DIR_INFO, FileAttributes),
    name_len: offset_of!(FILE_FULL_DIR_INFO, FileNameLength),
    tag: offset_of!(FILE_FULL_DIR_INFO, EaSize),
    id: None,
    name: offset_of!(FILE_FULL_DIR_INFO, FileName),
};

pub(crate) const EXTD: Fields = Fields {
    write: offset_of!(FILE_ID_EXTD_DIR_INFO, LastWriteTime),
    size: offset_of!(FILE_ID_EXTD_DIR_INFO, EndOfFile),
    alloc: offset_of!(FILE_ID_EXTD_DIR_INFO, AllocationSize),
    attrs: offset_of!(FILE_ID_EXTD_DIR_INFO, FileAttributes),
    name_len: offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength),
    tag: offset_of!(FILE_ID_EXTD_DIR_INFO, ReparsePointTag),
    id: Some(offset_of!(FILE_ID_EXTD_DIR_INFO, FileId)),
    name: offset_of!(FILE_ID_EXTD_DIR_INFO, FileName),
};

pub(crate) const BOTH: Fields = Fields {
    write: offset_of!(FILE_ID_BOTH_DIR_INFO, LastWriteTime),
    size: offset_of!(FILE_ID_BOTH_DIR_INFO, EndOfFile),
    alloc: offset_of!(FILE_ID_BOTH_DIR_INFO, AllocationSize),
    attrs: offset_of!(FILE_ID_BOTH_DIR_INFO, FileAttributes),
    name_len: offset_of!(FILE_ID_BOTH_DIR_INFO, FileNameLength),
    tag: offset_of!(FILE_ID_BOTH_DIR_INFO, EaSize),
    id: Some(offset_of!(FILE_ID_BOTH_DIR_INFO, FileId)),
    name: offset_of!(FILE_ID_BOTH_DIR_INFO, FileName),
};

/// Parcourt les entrées chaînées (NextEntryOffset) d'un tampon rempli par
/// GetFileInformationByHandleEx. Toutes les lectures sont bornées : une entrée qui
/// déborderait du tampon arrête le parcours au lieu de lire au-delà. « . » et « .. » sont omis.
pub(crate) fn entries(buf: &[u64], k: &Fields, f: &mut OnEntry) {
    // SAFETY: u8 et u16 acceptent toute suite d'octets et ont un alignement inférieur à celui
    // de u64 ; les deux vues couvrent exactement les octets de `buf`, empruntés en lecture.
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len() * 8) };
    // SAFETY: idem.
    let words: &[u16] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len() * 4) };
    let u32_at =
        |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    let u64_at = |o: usize| u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap_or_default());
    let mut off = 0usize;
    // Les entrées sont alignées sur 8 octets : le nom (UTF-16) commence sur un octet pair.
    while off.is_multiple_of(8) && off + k.name <= bytes.len() {
        let start = off + k.name;
        let end = start + u32_at(off + k.name_len) as usize;
        let Some(name) = words.get(start / 2..end / 2) else {
            break;
        };
        if !is_dot(name) {
            // Sur NTFS, les 48 bits de poids faible de l'identifiant sont le numéro de fiche MFT.
            let id = k.id.map_or(0, |o| u64_at(off + o) & 0xFFFF_FFFF_FFFF);
            f(
                name,
                u32_at(off + k.attrs),
                u64_at(off + k.size),
                u64_at(off + k.alloc),
                u32_at(off + k.tag),
                id,
                unix_time(u64_at(off + k.write) as i64),
            );
        }
        match u32_at(off) as usize {
            0 => break,
            next => off += next,
        }
    }
}

/// Ces tests ne font aucun appel à Windows : ils passent aussi sous Miri
/// (`cargo +nightly miri test --lib miri_`).
#[cfg(test)]
mod tests {
    use super::*;

    type Seen = Vec<(String, u32, u64, u64, u32, u64, u32)>;

    /// Écrit une entrée à `off` et renvoie l'offset de la suivante (aligné sur 8).
    fn put(buf: &mut [u64], k: &Fields, off: usize, name: &str, id: u64, last: bool) -> usize {
        let mut b: Vec<u8> = buf.iter().flat_map(|w| w.to_le_bytes()).collect();
        let name: Vec<u16> = name.encode_utf16().collect();
        let len = k.name + name.len() * 2;
        let next = if last { 0 } else { len.div_ceil(8) * 8 };
        let mut w = |o: usize, v: &[u8]| b[off + o..off + o + v.len()].copy_from_slice(v);
        w(0, &(next as u32).to_le_bytes());
        w(
            k.write,
            &(116_444_736_000_000_000i64 + 10_000_000).to_le_bytes(),
        );
        w(k.size, &1234u64.to_le_bytes());
        w(k.alloc, &4096u64.to_le_bytes());
        w(k.attrs, &0x20u32.to_le_bytes());
        w(k.name_len, &((name.len() * 2) as u32).to_le_bytes());
        w(k.tag, &7u32.to_le_bytes());
        if let Some(o) = k.id {
            w(o, &id.to_le_bytes());
        }
        for (i, c) in name.iter().enumerate() {
            w(k.name + i * 2, &c.to_le_bytes());
        }
        for (i, c) in b.chunks(8).enumerate() {
            buf[i] = u64::from_le_bytes(c.try_into().unwrap());
        }
        off + next
    }

    fn read(buf: &[u64], k: &Fields) -> Seen {
        let mut seen = Seen::new();
        entries(buf, k, &mut |n, a, s, al, t, id, m| {
            seen.push((String::from_utf16_lossy(n), a, s, al, t, id, m));
        });
        seen
    }

    #[test]
    fn miri_reads_full_entries() {
        let mut buf = vec![0u64; 64];
        let o = put(&mut buf, &FULL, 0, ".", 0, false);
        let o = put(&mut buf, &FULL, o, "..", 0, false);
        put(&mut buf, &FULL, o, "été.txt", 0, true);
        assert_eq!(
            read(&buf, &FULL),
            [("été.txt".into(), 0x20, 1234, 4096, 7, 0, 1)]
        );
    }

    #[test]
    fn miri_reads_ids_and_keeps_48_bits() {
        let mut buf = vec![0u64; 64];
        let o = put(&mut buf, &EXTD, 0, "a", 0xABCD_0000_0000_0042, false);
        put(&mut buf, &EXTD, o, "b", 7, true);
        let seen = read(&buf, &EXTD);
        assert_eq!(seen.len(), 2);
        assert_eq!((seen[0].5, seen[1].5), (0x42, 7));
    }

    /// Un tampon incohérent arrête le parcours sans lire au-delà ni paniquer.
    #[test]
    fn miri_stops_on_bad_entries() {
        let k = &FULL;
        let set = |buf: &mut Vec<u64>, at: usize, v: u32| {
            let mut b: Vec<u8> = buf.iter().flat_map(|w| w.to_le_bytes()).collect();
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            *buf = b
                .chunks(8)
                .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
                .collect();
        };
        // Nom plus long que le tampon.
        let mut buf = vec![0u64; 16];
        put(&mut buf, k, 0, "x", 0, true);
        set(&mut buf, k.name_len, u32::MAX);
        assert!(read(&buf, &FULL).is_empty());
        // Entrée suivante hors du tampon, puis mal alignée.
        for next in [10_000, 12] {
            let mut buf = vec![0u64; 16];
            put(&mut buf, k, 0, "x", 0, true);
            set(&mut buf, 0, next);
            assert_eq!(read(&buf, &FULL).len(), 1);
        }
        // Tampon plus petit qu'un en-tête.
        assert!(read(&[0u64; 2], &EXTD).is_empty());
    }
}
