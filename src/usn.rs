//! Journal des modifications NTFS (USN) : dit si un arbre déjà analysé est encore exact et,
//! sinon, quels dossiers ont changé depuis. Lisible sans admin : la racine du lecteur suffit
//! pour interroger le journal, et la lecture « non privilégiée » (Windows 10 1709 et plus)
//! donne les enregistrements.

use crate::paths::drive_letter;
use crate::sys;
use std::collections::HashSet;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    ExtendedFileIdType, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_128, FILE_ID_DESCRIPTOR,
    FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileIdType, GetFinalPathNameByHandleW, OpenFileById,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1,
    USN_JOURNAL_DATA_V0,
};

/// Position du journal d'un lecteur à un instant donné.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub letter: char,
    journal: u64,
    next: i64,
}

impl Mark {
    pub const BYTES: usize = 20;

    pub fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut b = [0u8; Self::BYTES];
        b[..4].copy_from_slice(&u32::from(self.letter).to_le_bytes());
        b[4..12].copy_from_slice(&self.journal.to_le_bytes());
        b[12..].copy_from_slice(&self.next.to_le_bytes());
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Mark> {
        let letter = char::from_u32(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))?;
        if !letter.is_ascii_uppercase() || b.len() != Self::BYTES {
            return None;
        }
        Some(Mark {
            letter,
            journal: u64::from_le_bytes(b[4..12].try_into().ok()?),
            next: i64::from_le_bytes(b[12..].try_into().ok()?),
        })
    }
}

/// Ce qui a changé sur le lecteur depuis une position du journal.
#[derive(Debug)]
pub enum Changes {
    /// Rien : l'arbre est exact.
    None,
    /// Dossiers dont le contenu direct a changé (fichiers ajoutés, modifiés, supprimés ou
    /// renommés, sous-dossiers créés ou supprimés).
    Dirs(Vec<String>),
    /// Impossible à savoir (journal recréé, trop ancien, ou trop de changements).
    Unknown,
}

/// Au-delà, une nouvelle analyse complète coûte moins cher que dossier par dossier.
const MAX_DIRS: usize = 20_000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Racine du lecteur, ouverte sans droit de lecture (pas besoin d'être admin).
fn open_root(letter: char) -> Option<OwnedHandle> {
    sys::open(
        &wide(&format!("{letter}:\\")),
        FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_FLAG_BACKUP_SEMANTICS,
    )
    .ok()
}

fn query(h: &OwnedHandle) -> Option<USN_JOURNAL_DATA_V0> {
    let mut j: USN_JOURNAL_DATA_V0 = unsafe { std::mem::zeroed() };
    let mut got = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h.as_raw_handle() as HANDLE,
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            (&raw mut j).cast(),
            size_of_val(&j) as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(j)
}

/// Position actuelle du journal du lecteur de `path`. `None` : pas de lecteur local, ou pas
/// de journal (FAT, exFAT, réseau, journal désactivé).
pub fn mark(path: &str) -> Option<Mark> {
    let letter = drive_letter(path.get(..2)?)?;
    let j = query(&open_root(letter)?)?;
    Some(Mark {
        letter,
        journal: j.UsnJournalID,
        next: j.NextUsn,
    })
}

/// Modifications depuis `m`, et la nouvelle position (à garder une fois l'arbre mis à jour).
pub fn changes(m: &Mark) -> (Changes, Option<Mark>) {
    let Some(root) = open_root(m.letter) else {
        return (Changes::Unknown, None);
    };
    let Some(j) = query(&root) else {
        return (Changes::Unknown, None);
    };
    let now = Mark {
        letter: m.letter,
        journal: j.UsnJournalID,
        next: j.NextUsn,
    };
    if j.UsnJournalID != m.journal || m.next < j.FirstUsn || m.next > j.NextUsn {
        return (Changes::Unknown, Some(now));
    }
    if m.next == j.NextUsn {
        return (Changes::None, Some(now));
    }
    match parents(&root, m, j.NextUsn) {
        Some(ids) => {
            let mut dirs: Vec<String> = ids
                .into_iter()
                .filter_map(|id| path_of(&root, id))
                .collect();
            dirs.sort_unstable();
            dirs.dedup();
            (Changes::Dirs(dirs), Some(now))
        }
        None => (Changes::Unknown, Some(now)),
    }
}

/// Numéros de fiche des dossiers parents de tout ce qui a changé entre `m` et `until`.
/// `None` si la lecture échoue ou s'il y en a trop.
fn parents(root: &OwnedHandle, m: &Mark, until: i64) -> Option<HashSet<u128>> {
    let mut rd = READ_USN_JOURNAL_DATA_V1 {
        StartUsn: m.next,
        ReasonMask: u32::MAX,
        ReturnOnlyOnClose: 0,
        Timeout: 0,
        BytesToWaitFor: 0,
        UsnJournalID: m.journal,
        MinMajorVersion: 2,
        MaxMajorVersion: 3,
    };
    let mut buf = vec![0u64; 64 * 1024 / 8];
    let mut ids = HashSet::new();
    while rd.StartUsn < until {
        let mut got = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                root.as_raw_handle() as HANDLE,
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                (&raw mut rd).cast(),
                size_of_val(&rd) as u32,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let b: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), got as usize) };
        if b.len() < 8 {
            break;
        }
        let next = i64::from_le_bytes(b[..8].try_into().ok()?);
        let mut o = 8;
        while o + 8 <= b.len() {
            let len = u32::from_le_bytes(b[o..o + 4].try_into().ok()?) as usize;
            if len == 0 || o + len > b.len() {
                break;
            }
            let r = &b[o..o + len];
            let parent = match u16::from_le_bytes(r[4..6].try_into().ok()?) {
                2 if len >= 24 => u128::from(u64::from_le_bytes(r[16..24].try_into().ok()?)),
                3 if len >= 40 => u128::from_le_bytes(r[24..40].try_into().ok()?),
                _ => 0,
            };
            if parent != 0 {
                ids.insert(parent);
                if ids.len() > MAX_DIRS {
                    return None;
                }
            }
            o += len;
        }
        if next <= rd.StartUsn {
            break;
        }
        rd.StartUsn = next;
    }
    Some(ids)
}

/// Chemin actuel d'un dossier d'après son numéro de fiche. `None` s'il n'existe plus
/// (son propre dossier parent figure alors aussi dans le journal) ou s'il est illisible.
fn path_of(root: &OwnedHandle, id: u128) -> Option<String> {
    let desc = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: if id >> 64 == 0 {
            FileIdType
        } else {
            ExtendedFileIdType
        },
        Anonymous: if id >> 64 == 0 {
            FILE_ID_DESCRIPTOR_0 { FileId: id as i64 }
        } else {
            FILE_ID_DESCRIPTOR_0 {
                ExtendedFileId: FILE_ID_128 {
                    Identifier: id.to_le_bytes(),
                },
            }
        },
    };
    let h = unsafe {
        OpenFileById(
            root.as_raw_handle() as HANDLE,
            &desc,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS,
        )
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return None;
    }
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    let mut buf = vec![0u16; 1024];
    loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(
                h.as_raw_handle() as HANDLE,
                buf.as_mut_ptr(),
                buf.len() as u32,
                0,
            )
        } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            let p = String::from_utf16_lossy(&buf[..n]);
            return Some(p.strip_prefix(r"\\?\").unwrap_or(&p).to_string());
        }
        buf.resize(n + 1, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un fichier créé dans un dossier fait apparaître ce dossier dans les changements.
    #[test]
    fn sees_a_new_file() {
        let dir = std::env::temp_dir().join(format!("diskray-usn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Nom long : le journal ne donne pas les noms courts (RUNNER~1 sur GitHub Actions).
        let dir = std::fs::canonicalize(&dir).unwrap();
        let dir_s = dir.to_string_lossy().to_string();
        let dir_s = dir_s.strip_prefix(r"\\?\").unwrap_or(&dir_s).to_string();
        let Some(m) = mark(&dir_s) else {
            return; // pas de journal sur ce lecteur
        };
        std::fs::write(dir.join("a.bin"), [1u8; 10]).unwrap();
        let (c, now) = changes(&m);
        std::fs::remove_dir_all(&dir).unwrap();
        let now = now.unwrap();
        assert_ne!(now, m);
        let Changes::Dirs(dirs) = c else {
            panic!("attendu : des dossiers, obtenu {c:?}")
        };
        let key = |s: &str| s.trim_end_matches('\\').to_lowercase();
        assert!(dirs.iter().any(|d| key(d) == key(&dir_s)), "{dirs:?}");
        let (c, _) = changes(&now);
        assert!(!matches!(c, Changes::Unknown));
    }
}
