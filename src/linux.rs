//! Disques Linux : distributions WSL et images .vhdx contenant de l'ext4.
//!
//! Deux chemins, selon que WSL tourne ou non :
//! - arrêté : son disque `ext4.vhdx` est libre, on le lit directement
//!   (conteneur VHDX : crate `vhdx-core` ; système de fichiers : crate `ext4-view`) ;
//! - en marche : WSL garde le .vhdx verrouillé, on passe par son partage réseau
//!   `\\wsl.localhost\<distro>` (beaucoup plus lent : chaque fichier est un aller-retour).

use crate::i18n::tr;
use crate::scan::{BIG_FILE, Progress, ScanError};
use crate::sys::wide;
use crate::tree::{Builder, Method, Own, Tally, Tree, ext_key_bytes};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};

/// Taille sur disque d'un fichier ext4 : arrondie au bloc de 4 Ko (ext4-view ne la donne pas).
const EXT4_BLOCK: u64 = 4096;

/// La distribution tourne-t-elle (`wsl --list --running`) ?
pub fn is_running(name: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(out) = std::process::Command::new("wsl.exe")
        .args(["--list", "--running", "--quiet"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    // wsl.exe écrit en UTF-16.
    let w: Vec<u16> = out
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    String::from_utf16_lossy(&w)
        .lines()
        .any(|l| l.trim().trim_matches('\0').eq_ignore_ascii_case(name))
}

/// Chemin sous le partage réseau de WSL (`\\wsl.localhost\…` ou `\\wsl$\…`) : ce qui suit le préfixe.
fn wsl_rest(p: &str) -> Option<&str> {
    let strip = |pre: &str| {
        p.get(..pre.len())
            .filter(|h| h.eq_ignore_ascii_case(pre))
            .map(|_| &p[pre.len()..])
    };
    strip(r"\\wsl.localhost\").or_else(|| strip(r"\\wsl$\"))
}

pub fn is_wsl_path(p: &str) -> bool {
    wsl_rest(p).is_some()
}

/// Nom de la distribution si `p` est la racine de son partage (`\\wsl.localhost\Ubuntu`).
fn wsl_root_name(p: &str) -> Option<&str> {
    wsl_rest(p.trim_end_matches('\\')).filter(|r| !r.is_empty() && !r.contains('\\'))
}

pub fn is_wsl_root(p: &str) -> bool {
    wsl_root_name(p).is_some()
}

pub struct Distro {
    pub name: String,
    pub vhdx: PathBuf,
    /// Taille du fichier .vhdx (lue une fois).
    pub size: u64,
}

impl Distro {
    /// Chemin réseau de la distribution quand WSL tourne.
    pub fn unc(&self) -> String {
        format!(r"\\wsl.localhost\{}", self.name)
    }
}

/// Clé du registre ouverte, refermée en fin de portée.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: une `Key` n'est construite qu'avec une clé ouverte par RegOpenKeyExW, fermée
        // une seule fois ici.
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn open(parent: HKEY, path: &str) -> Option<Key> {
        let mut h: HKEY = std::ptr::null_mut();
        // SAFETY: `parent` est une clé prédéfinie ou ouverte ; la chaîne large temporaire,
        // terminée par NUL, vit jusqu'à la fin de l'instruction ; `h` est une variable locale.
        (unsafe { RegOpenKeyExW(parent, wide(path).as_ptr(), 0, KEY_READ, &mut h) } == 0)
            .then(|| Key(h))
    }

    /// Valeur texte `name` de la sous-clé `sub` (terminée par un zéro).
    fn string(&self, sub: &[u16], name: &str) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let n = wide(name);
        // SAFETY: `self.0` est une clé ouverte ; `sub` (terminé par un zéro, voir `subkeys`) et
        // `n` vivent pendant l'appel ; `len` annonce la taille réelle de `buf` en octets.
        let r = unsafe {
            RegGetValueW(
                self.0,
                sub.as_ptr(),
                n.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }

    /// Noms des sous-clés, terminés par un zéro.
    fn subkeys(&self) -> impl Iterator<Item = Vec<u16>> + '_ {
        (0..).map_while(move |i| {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            // SAFETY: `self.0` est une clé ouverte ; `len` annonce la taille de `name` en
            // caractères, zéro final compris ; les paramètres facultatifs sont nuls.
            let r = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    name.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            (r == 0).then(|| {
                name[..len as usize]
                    .iter()
                    .copied()
                    .chain(std::iter::once(0))
                    .collect()
            })
        })
    }
}

/// Distributions WSL de l'utilisateur dont le disque .vhdx existe.
pub fn distros() -> Vec<Distro> {
    let Some(lxss) = Key::open(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Lxss",
    ) else {
        return Vec::new();
    };
    let mut v: Vec<Distro> = lxss
        .subkeys()
        .filter_map(|sub| {
            let name = lxss.string(&sub, "DistributionName")?;
            let base = lxss.string(&sub, "BasePath")?;
            let file = lxss
                .string(&sub, "VhdFileName")
                .unwrap_or_else(|| "ext4.vhdx".into());
            let vhdx = Path::new(base.trim_start_matches(r"\\?\")).join(file);
            let meta = std::fs::metadata(&vhdx)
                .ok()
                .filter(std::fs::Metadata::is_file)?;
            Some(Distro {
                name,
                vhdx,
                size: meta.len(),
            })
        })
        .collect();
    v.sort_by_key(|d| d.name.to_lowercase());
    v
}

/// La distribution qui possède ce .vhdx, ou dont `path` est le partage réseau.
pub fn distro_for(path: &str) -> Option<Distro> {
    let p = path.trim_end_matches('\\').to_lowercase();
    let share = wsl_root_name(&p);
    distros().into_iter().find(|d| {
        d.vhdx.to_string_lossy().to_lowercase() == p
            || share.is_some_and(|n| n == d.name.to_lowercase())
    })
}

/// Extension .vhdx (sans regarder le disque).
pub fn has_vhdx_ext(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("vhdx"))
}

pub fn is_vhdx(path: &Path) -> bool {
    has_vhdx_ext(path) && path.is_file()
}

/// Le .vhdx est-il verrouillé (WSL ou Hyper-V l'utilise) ?
pub fn is_locked(vhdx: &Path) -> bool {
    match std::fs::File::open(vhdx) {
        Ok(_) => false,
        Err(e) => e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32),
    }
}

/// Image illisible.
#[derive(Debug)]
pub enum ImageError {
    Vhdx(String),
    NoExt4,
    Ext4(String),
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageError::Vhdx(e) => write!(f, "VHDX : {e}"),
            ImageError::NoExt4 => f.write_str(tr("pas de système ext4 dans ce disque")),
            ImageError::Ext4(e) => write!(f, "ext4 : {e}"),
        }
    }
}

/// Lecteur ext4 au-dessus du disque virtuel, décalé au début de la partition.
struct DiskReader {
    disk: vhdx::VhdxReader,
    offset: u64,
}

impl ext4_view::Ext4Read for DiskReader {
    fn read(
        &mut self,
        start: u64,
        dst: &mut [u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
        self.disk.seek(SeekFrom::Start(self.offset + start))?;
        self.disk.read_exact(dst)?;
        Ok(())
    }
}

/// Lecture de `n` octets à une position du disque.
type ReadAt<'a> = dyn FnMut(u64, usize) -> Option<Vec<u8>> + 'a;

use crate::bytes::{u32_at, u64_at};

/// Début du système ext4 : disque entier (cas de WSL), ou première partition qui en contient un.
fn find_ext4(read: &mut ReadAt) -> Option<u64> {
    let is_ext4 =
        |read: &mut ReadAt, off: u64| read(off + 1024 + 56, 2).is_some_and(|m| m == [0x53, 0xEF]);
    if is_ext4(read, 0) {
        return Some(0);
    }
    let mbr = read(0, 512)?;
    if mbr.get(510..512)? != [0x55, 0xAA] {
        return None;
    }
    let mut starts = Vec::new();
    if mbr[450] == 0xEE {
        // GPT : en-tête au secteur 1, entrées à partir de l'adresse donnée.
        let gpt = read(512, 512)?;
        let lba = u64_at(&gpt, 72)?;
        let count = u32_at(&gpt, 80)?.min(128) as usize;
        let size = u32_at(&gpt, 84)? as usize;
        if !(128..=4096).contains(&size) || !size.is_power_of_two() {
            return None;
        }
        let table = read(lba.checked_mul(512)?, count * size)?;
        for e in table.chunks_exact(size) {
            let first = u64_at(e, 32)?;
            if first != 0 {
                starts.push(first.checked_mul(512)?);
            }
        }
    } else {
        for e in mbr[446..510].as_chunks::<16>().0 {
            let lba = u64::from(u32_at(e, 8)?);
            if e[4] != 0 && lba != 0 {
                starts.push(lba * 512);
            }
        }
    }
    starts.into_iter().find(|&s| is_ext4(read, s))
}

/// Analyse l'ext4 d'une image .vhdx. `root_name` : nom affiché de la racine
/// (`\\wsl.localhost\Ubuntu` pour une distribution, sinon le chemin du fichier).
pub fn scan_vhdx(
    vhdx_path: &Path,
    root_name: &str,
    method: Method,
    prog: &Progress,
) -> Result<Tree, ScanError> {
    let bad = |e| ScanError::BadImage(vhdx_path.to_path_buf(), e);
    let mut disk =
        vhdx::VhdxReader::open(vhdx_path).map_err(|e| bad(ImageError::Vhdx(e.to_string())))?;
    let offset = find_ext4(&mut |off, n| {
        let mut b = vec![0u8; n];
        disk.seek(SeekFrom::Start(off)).ok()?;
        disk.read_exact(&mut b).ok()?;
        Some(b)
    })
    .ok_or_else(|| bad(ImageError::NoExt4))?;
    let fs = ext4_view::Ext4::load(Box::new(DiskReader { disk, offset }))
        .map_err(|e| bad(ImageError::Ext4(e.to_string())))?;

    let mut tree = Builder::new(root_name);
    // Pile de (nœud, chemin ext4 du dossier).
    let mut stack: Vec<(u32, ext4_view::PathBuf)> = vec![(0, ext4_view::PathBuf::new("/"))];
    let (mut files, mut bytes, mut dirs) = (0u64, 0u64, 0u64);
    let round = |n: u64| n.div_ceil(EXT4_BLOCK) * EXT4_BLOCK;
    while let Some((idx, path)) = stack.pop() {
        if prog.cancel.load(Relaxed) {
            return Err(ScanError::Cancelled);
        }
        dirs += 1;
        let mut sub: Vec<(String, ext4_view::PathBuf)> = Vec::new();
        let mut big: Vec<(String, u64, u64, u32)> = Vec::new();
        let mut own = Own::default();
        let mut tally = Tally::default();
        if let Ok(rd) = fs.read_dir(&path) {
            for e in rd.flatten() {
                let name = e.file_name();
                if matches!(name.as_ref(), b"." | b"..") {
                    continue;
                }
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    sub.push((name.display().to_string(), e.path()));
                } else if ft.is_regular_file() {
                    let (len, mtime) = e
                        .metadata()
                        .map(|m| {
                            (
                                m.len(),
                                m.modified().seconds().clamp(0, i64::from(u32::MAX)) as u32,
                            )
                        })
                        .unwrap_or((0, 0));
                    let e = ext_key_bytes(name.as_ref());
                    tally.add(e, len, round(len));
                    if len >= BIG_FILE {
                        big.push((name.display().to_string(), len, round(len), mtime));
                    } else {
                        own.add(len, round(len), mtime, e);
                    }
                }
            }
        }
        files += u64::from(own.files) + big.len() as u64;
        bytes += own.size + big.iter().map(|b| b.1).sum::<u64>();
        prog.files.store(files, Relaxed);
        prog.dirs.store(dirs, Relaxed);
        prog.bytes.store(bytes, Relaxed);

        let (names, paths): (Vec<String>, Vec<ext4_view::PathBuf>) = sub.into_iter().unzip();
        tree.add_exts(&tally);
        let range = tree.push_children(idx, names, big, own);
        stack.extend(range.zip(paths));
    }
    Ok(tree.finish(method))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Disque en mémoire : MBR protecteur, en-tête GPT donné, pas d'ext4.
    fn gpt_disk(lba: u64, count: u32, size: u32) -> Vec<u8> {
        let mut d = vec![0u8; 4096];
        d[450] = 0xEE;
        d[510..512].copy_from_slice(&[0x55, 0xAA]);
        d[512 + 72..512 + 80].copy_from_slice(&lba.to_le_bytes());
        d[512 + 80..512 + 84].copy_from_slice(&count.to_le_bytes());
        d[512 + 84..512 + 88].copy_from_slice(&size.to_le_bytes());
        d
    }

    fn find(disk: &[u8]) -> Option<u64> {
        find_ext4(&mut |off, n| {
            let s = usize::try_from(off).ok()?;
            disk.get(s..s.checked_add(n)?).map(<[u8]>::to_vec)
        })
    }

    #[test]
    fn malformed_gpt_is_rejected_without_panic() {
        assert_eq!(find(&gpt_disk(2, 4, 0)), None);
        assert_eq!(find(&gpt_disk(2, 4, 16)), None);
        assert_eq!(find(&gpt_disk(2, 4, 200)), None);
        assert_eq!(find(&gpt_disk(u64::MAX, 128, 128)), None);
        assert_eq!(find(&gpt_disk(2, u32::MAX, 4096)), None);
        assert_eq!(find(&[0u8; 100]), None);
    }

    #[test]
    fn ext4_partition_found_through_gpt() {
        let mut d = gpt_disk(2, 1, 128);
        d[1024 + 32..1024 + 40].copy_from_slice(&4u64.to_le_bytes()); // 1re partition au secteur 4
        d.resize(4 * 512 + 2048, 0);
        d[4 * 512 + 1024 + 56..4 * 512 + 1024 + 58].copy_from_slice(&[0x53, 0xEF]);
        assert_eq!(find(&d), Some(4 * 512));
    }

    #[test]
    fn wsl_paths() {
        assert!(is_wsl_path(r"\\WSL.localhost\Ubuntu\home"));
        assert!(is_wsl_root(r"\\wsl$\Ubuntu\"));
        assert!(!is_wsl_root(r"\\wsl.localhost\Ubuntu\home"));
        assert!(!is_wsl_root(r"\\wsl.localhost\"));
        assert!(!is_wsl_path(r"C:\wsl"));
    }
}
