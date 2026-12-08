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
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, GetLastError};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FULL_DIR_INFO, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo, FileFullDirectoryRestartInfo,
    FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, GetFileInformationByHandleEx,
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
type OnEntry<'a> = dyn FnMut(&[u16], u32, u64, u64, u32, u64, u32) + 'a;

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
        let ptr = b.as_mut_ptr().cast::<u8>();
        let mut class = first;
        loop {
            let ok = unsafe { GetFileInformationByHandleEx(sys::raw(h), class, ptr.cast(), len) };
            class = then;
            if ok == 0 {
                let e = unsafe { GetLastError() };
                return if e == ERROR_NO_MORE_FILES {
                    Ok(())
                } else {
                    Err(e)
                };
            }
            let mut off = 0usize;
            loop {
                // SAFETY : Windows a rempli le tampon d'entrées chaînées par NextEntryOffset.
                let next = unsafe {
                    if with_id {
                        entry_extd(ptr.add(off), f)
                    } else {
                        entry_full(ptr.add(off), f)
                    }
                };
                if next == 0 {
                    break;
                }
                off += next;
            }
        }
    })
}

fn is_dot(name: &[u16]) -> bool {
    name == [u16::from(b'.')] || name == [u16::from(b'.'), u16::from(b'.')]
}

/// SAFETY : `p` pointe une entrée FILE_FULL_DIR_INFO complète.
unsafe fn entry_full(p: *const u8, f: &mut OnEntry) -> usize {
    unsafe {
        let info = p.cast::<FILE_FULL_DIR_INFO>();
        let name = std::slice::from_raw_parts(
            std::ptr::addr_of!((*info).FileName).cast::<u16>(),
            (*info).FileNameLength as usize / 2,
        );
        if !is_dot(name) {
            // Pour un point d'analyse, EaSize contient le tag de reparse.
            f(
                name,
                (*info).FileAttributes,
                (*info).EndOfFile as u64,
                (*info).AllocationSize as u64,
                (*info).EaSize,
                0,
                unix_time((*info).LastWriteTime),
            );
        }
        (*info).NextEntryOffset as usize
    }
}

/// SAFETY : `p` pointe une entrée FILE_ID_EXTD_DIR_INFO complète.
unsafe fn entry_extd(p: *const u8, f: &mut OnEntry) -> usize {
    unsafe {
        let info = p.cast::<FILE_ID_EXTD_DIR_INFO>();
        let name = std::slice::from_raw_parts(
            std::ptr::addr_of!((*info).FileName).cast::<u16>(),
            (*info).FileNameLength as usize / 2,
        );
        if !is_dot(name) {
            // Sur NTFS, les 48 bits de poids faible de l'identifiant sont le numéro de fiche MFT.
            let id = std::ptr::addr_of!((*info).FileId)
                .cast::<u64>()
                .read_unaligned()
                & 0xFFFF_FFFF_FFFF;
            f(
                name,
                (*info).FileAttributes,
                (*info).EndOfFile as u64,
                (*info).AllocationSize as u64,
                (*info).ReparsePointTag,
                id,
                unix_time((*info).LastWriteTime),
            );
        }
        (*info).NextEntryOffset as usize
    }
}
