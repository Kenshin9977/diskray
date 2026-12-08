//! Suppression des dossiers vides, vérifiés de nouveau sur le disque.
//!
//! Un dossier n'est supprimé que s'il ne contient aucun fichier, à aucun niveau. Les
//! jonctions, liens symboliques et autres points d'analyse (OneDrive) ne sont jamais
//! traversés : un dossier qui en contient un n'est pas vide, et un point d'analyse n'est pas
//! supprimé. Les dossiers du système (Windows, Program Files…) sont laissés.

use std::os::windows::fs::MetadataExt;
use std::path::Path;

const REPARSE: u32 = 0x400;

/// Dossiers à ne jamais toucher (et leur contenu), en minuscules, sans la lettre.
const PROTECTED: [&str; 8] = [
    r"\windows",
    r"\program files",
    r"\program files (x86)",
    r"\programdata",
    r"\$recycle.bin",
    r"\system volume information",
    r"\recovery",
    r"\$windows.~bt",
];

/// Sous un dossier du système ?
pub fn protected(path: &str) -> bool {
    let p = path.to_lowercase();
    let rest = match crate::paths::drive_of(&p) {
        Some(_) => &p[2..],
        None => return false,
    };
    PROTECTED
        .iter()
        .any(|d| rest == *d || rest.strip_prefix(d).is_some_and(|r| r.starts_with('\\')))
}

/// Supprime `dir` s'il est vide (sous-dossiers vides compris). Renvoie le nombre de dossiers
/// supprimés, et si `dir` lui-même l'a été.
pub fn remove_empty(dir: &Path) -> (u64, bool) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return (0, false);
    };
    if !meta.is_dir() || meta.file_attributes() & REPARSE != 0 {
        return (0, false);
    }
    let Ok(list) = std::fs::read_dir(dir) else {
        return (0, false);
    };
    let mut removed = 0;
    let mut empty = true;
    for e in list {
        let Ok(e) = e else {
            empty = false;
            continue;
        };
        // Métadonnées de l'entrée elle-même (un lien n'est pas suivi).
        let Ok(m) = e.metadata() else {
            empty = false;
            continue;
        };
        if m.is_dir() && m.file_attributes() & REPARSE == 0 {
            let (n, gone) = remove_empty(&e.path());
            removed += n;
            empty &= gone;
        } else {
            empty = false;
        }
    }
    if empty && std::fs::remove_dir(dir).is_ok() {
        (removed + 1, true)
    } else {
        (removed, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_files_and_junctions() {
        let d = std::env::temp_dir().join(format!("diskray-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b/c")).unwrap();
        std::fs::create_dir_all(d.join("full/x")).unwrap();
        std::fs::write(d.join("full/x/f.txt"), "x").unwrap();
        std::fs::create_dir_all(d.join("link")).unwrap();
        // Jonction vers un dossier qui contient un fichier : ni suivie, ni supprimée.
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(d.join("link").join("j"))
            .arg(d.join("full"))
            .output()
            .is_ok_and(|o| o.status.success());
        assert_eq!(remove_empty(&d.join("a")), (3, true));
        assert!(!d.join("a").exists());
        assert!(!remove_empty(&d.join("full")).1);
        assert!(d.join("full/x/f.txt").exists());
        if ok {
            assert_eq!(remove_empty(&d.join("link")), (0, false));
            assert!(d.join("full/x/f.txt").exists());
            std::fs::remove_dir(d.join("link").join("j")).unwrap();
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert!(protected(r"C:\Windows\Temp") && protected(r"c:\program files"));
        assert!(!protected(r"C:\Program Files Extra") && !protected(r"D:\Users"));
    }
}
