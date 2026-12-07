//! Suppression forcée, en admin seulement : avec les droits de sauvegarde et de restauration
//! de Windows, on ouvre et on supprime un élément quel que soit son propriétaire
//! (TrustedInstaller…), sans en prendre possession ni changer ses droits. Un seul passage,
//! bien plus rapide que takeown + icacls + suppression. Toujours définitif.

use crate::i18n::trf;
use crate::sys::{self, wide};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES,
    TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FileBasicInfo,
    FileDispositionInfo, FileDispositionInfoEx, FileIdBothDirectoryInfo,
    FileIdBothDirectoryRestartInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    SYNCHRONIZE, SetFileInformationByHandle,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_NOT_ALL_ASSIGNED: u32 = 1300;

/// Active les droits de sauvegarde et de restauration du processus (il faut être admin).
fn enable_privileges() -> bool {
    let mut tok: HANDLE = std::ptr::null_mut();
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut tok,
        )
    } == 0
    {
        return false;
    }
    let mut ok = true;
    for name in ["SeBackupPrivilege", "SeRestorePrivilege"] {
        let mut tp: TOKEN_PRIVILEGES = unsafe { std::mem::zeroed() };
        tp.PrivilegeCount = 1;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        let n = wide(name);
        if unsafe {
            LookupPrivilegeValueW(std::ptr::null(), n.as_ptr(), &mut tp.Privileges[0].Luid)
        } == 0
        {
            ok = false;
            continue;
        }
        let r = unsafe {
            AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut())
        };
        if r == 0 || unsafe { GetLastError() } == ERROR_NOT_ALL_ASSIGNED {
            ok = false;
        }
    }
    unsafe {
        CloseHandle(tok);
    }
    ok
}

#[derive(Default)]
struct Outcome {
    failed: u64,
    first_error: Option<String>,
}

impl Outcome {
    fn fail(&mut self, path: &str, code: u32) {
        self.failed += 1;
        if self.first_error.is_none() {
            let p = path.strip_prefix(r"\\?\").unwrap_or(path);
            self.first_error = Some(format!("{p} : {}", sys::error_text(code)));
        }
    }
}

fn raw(h: &OwnedHandle) -> HANDLE {
    h.as_raw_handle()
}

/// Éléments du dossier ouvert `h` : nom et attributs (sans « . » ni « .. »).
fn list(h: &OwnedHandle) -> Result<Vec<(String, u32)>, u32> {
    let mut names = Vec::new();
    // Tampon aligné sur 8 octets, comme FILE_ID_BOTH_DIR_INFO l'exige.
    let mut buf = vec![0u64; 8192];
    let mut class = FileIdBothDirectoryRestartInfo;
    loop {
        let ok = unsafe {
            GetFileInformationByHandleEx(
                raw(h),
                class,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
            )
        };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            return if e == ERROR_NO_MORE_FILES {
                Ok(names)
            } else {
                Err(e)
            };
        }
        class = FileIdBothDirectoryInfo;
        let base = buf.as_ptr().cast::<u8>();
        let mut off = 0usize;
        loop {
            // SAFETY : Windows a rempli le tampon d'entrées chaînées par NextEntryOffset.
            let e = unsafe { &*base.add(off).cast::<FILE_ID_BOTH_DIR_INFO>() };
            let name = unsafe {
                std::slice::from_raw_parts(e.FileName.as_ptr(), e.FileNameLength as usize / 2)
            };
            let name = String::from_utf16_lossy(name);
            if name != "." && name != ".." {
                names.push((name, e.FileAttributes));
            }
            if e.NextEntryOffset == 0 {
                break;
            }
            off += e.NextEntryOffset as usize;
        }
    }
}

/// Marque l'élément ouvert pour suppression (effacé à la fermeture de `h`).
fn dispose(h: &OwnedHandle, attrs: u32) -> Result<(), u32> {
    let ex = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    let size = std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32;
    if unsafe {
        SetFileInformationByHandle(
            raw(h),
            FileDispositionInfoEx,
            (&ex as *const FILE_DISPOSITION_INFO_EX).cast(),
            size,
        )
    } != 0
    {
        return Ok(());
    }
    // Windows plus ancien que 10 1809 : retirer la lecture seule, puis l'ancienne méthode.
    if attrs & FILE_ATTRIBUTE_READONLY != 0 {
        let mut b: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
        b.FileAttributes = attrs & !FILE_ATTRIBUTE_READONLY;
        unsafe {
            SetFileInformationByHandle(
                raw(h),
                FileBasicInfo,
                (&b as *const FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            );
        }
    }
    let d = FILE_DISPOSITION_INFO { DeleteFile: true };
    let size = std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32;
    if unsafe {
        SetFileInformationByHandle(
            raw(h),
            FileDispositionInfo,
            (&d as *const FILE_DISPOSITION_INFO).cast(),
            size,
        )
    } != 0
    {
        Ok(())
    } else {
        Err(unsafe { GetLastError() })
    }
}

/// Supprime `p` (chemin `\\?\…`) et, pour un dossier, tout son contenu. Les jonctions et liens
/// sont supprimés eux-mêmes, sans descendre dedans. `attrs` : attributs déjà connus (lus dans
/// le dossier parent), pour ouvrir un fichier sans le droit de lecture : un antivirus analyse
/// chaque fichier ouvert en lecture, ce qui coûtait ~20 ms par DLL.
fn remove(p: &str, attrs: Option<u32>, out: &mut Outcome, done: &AtomicU64) {
    let base = DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE;
    let is_dir =
        |a: u32| a & FILE_ATTRIBUTE_DIRECTORY != 0 && a & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    let access = match attrs {
        Some(a) if !is_dir(a) => base,
        _ => base | FILE_LIST_DIRECTORY,
    };
    let h = match sys::open(
        &wide(p),
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    ) {
        Ok(h) => h,
        Err(e) => return out.fail(p, e),
    };
    let attrs = match attrs {
        Some(a) => a,
        None => {
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
            if unsafe { GetFileInformationByHandle(raw(&h), &mut info) } == 0 {
                return out.fail(p, unsafe { GetLastError() });
            }
            info.dwFileAttributes
        }
    };
    if is_dir(attrs) {
        match list(&h) {
            Ok(names) => {
                for (n, a) in names {
                    remove(&format!("{p}\\{n}"), Some(a), out, done);
                }
            }
            Err(e) => return out.fail(p, e),
        }
    }
    match dispose(&h, attrs) {
        Ok(()) => {
            if attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
                done.fetch_add(1, Ordering::Relaxed);
            }
        }
        Err(e) => out.fail(p, e),
    }
}

/// Supprime définitivement `path` en passant outre son propriétaire et ses droits.
/// `done` compte les fichiers supprimés, pour la progression.
pub fn force_delete(path: &str, done: &AtomicU64) -> Result<(), String> {
    if !enable_privileges() {
        return Err(
            crate::i18n::tr("Il faut lancer diskray en admin pour forcer la suppression.").into(),
        );
    }
    let p = if path.starts_with(r"\\") {
        path.to_string()
    } else {
        format!(r"\\?\{}", path.trim_end_matches('\\'))
    };
    delete_tree(&p, done)
}

/// Supprime `p` (chemin `\\?\…`) et tout son contenu.
fn delete_tree(p: &str, done: &AtomicU64) -> Result<(), String> {
    let mut out = Outcome::default();
    remove(p, None, &mut out, done);
    match out.first_error {
        None => Ok(()),
        Some(e) => Err(trf(
            "{} éléments non supprimés (premier : {})",
            &[&out.failed, &e],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_tree_without_following_junctions() {
        let base = std::env::temp_dir().join(format!("diskray-force-{}", std::process::id()));
        let tree = base.join("arbre");
        let outside = base.join("dehors");
        std::fs::create_dir_all(tree.join("a").join("b")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("garder.txt"), b"x").unwrap();
        std::fs::write(tree.join("a").join("b").join("f.txt"), b"x").unwrap();
        let ro = tree.join("a").join("lecture-seule.txt");
        std::fs::write(&ro, b"x").unwrap();
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();
        // Jonction vers un dossier extérieur : supprimée elle-même, sans vider sa cible.
        let link = tree.join("lien");
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/j"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok);
        let done = AtomicU64::new(0);
        let mut out = Outcome::default();
        remove(&format!(r"\\?\{}", tree.display()), None, &mut out, &done);
        assert_eq!(out.first_error, None);
        assert!(!tree.exists());
        assert!(outside.join("garder.txt").exists());
        assert_eq!(done.load(Ordering::Relaxed), 2);
        std::fs::remove_dir_all(&base).unwrap();
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `DISKRAY_BENCH=<dossier> cargo test --release --lib bench_force -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_force() {
        let Ok(dir) = std::env::var("DISKRAY_BENCH") else {
            return;
        };
        let done = AtomicU64::new(0);
        let t = std::time::Instant::now();
        let r = delete_tree(&format!(r"\\?\{dir}"), &done);
        let n = done.load(Ordering::Relaxed);
        let s = t.elapsed().as_secs_f64();
        println!(
            "{n} fichiers en {s:.2} s = {:.3} ms/fichier ; {r:?}",
            s * 1000.0 / n.max(1) as f64
        );
    }
}
