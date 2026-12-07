//! Pourquoi un élément refuse d'être supprimé, ce qu'on risque à le supprimer et comment
//! faire : fichiers de Windows à la racine (échange, veille prolongée), droits, fichier ouvert.

use crate::i18n::{tr, trf};
use crate::paths::drive_letter;
use crate::sys;
use std::path::Path;

/// Fichier de Windows à la racine d'un lecteur.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Special {
    Pagefile,
    Swapfile,
    Hiberfil,
}

/// Ce que diskray peut proposer pour débloquer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fix {
    /// Relancer diskray en admin, puis supprimer à nouveau.
    Admin,
    /// Ouvrir les réglages de la mémoire virtuelle.
    VirtualMemory,
    /// Une commande à lancer dans un terminal en admin (`Why::command`).
    Command,
    None,
}

/// Explication d'un échec de suppression.
#[derive(Clone, Debug)]
pub struct Why {
    pub path: String,
    /// Message d'erreur brut.
    pub error: String,
    pub reason: String,
    /// Ce qu'on risque à le supprimer (vide si rien à dire).
    pub risk: String,
    pub todo: String,
    pub fix: Fix,
    pub command: String,
}

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_SHARING_VIOLATION: u32 = 32;
const ERROR_LOCK_VIOLATION: u32 = 33;

/// pagefile.sys, swapfile.sys ou hiberfil.sys à la racine d'un lecteur.
pub fn special(path: &str) -> Option<Special> {
    let p = Path::new(path);
    drive_letter(p.parent()?.to_str()?)?;
    match p.file_name()?.to_str()?.to_ascii_lowercase().as_str() {
        "pagefile.sys" => Some(Special::Pagefile),
        "swapfile.sys" => Some(Special::Swapfile),
        "hiberfil.sys" => Some(Special::Hiberfil),
        _ => None,
    }
}

/// Le Windows en cours se sert-il de ce fichier ?
fn in_use(s: Special, letter: char) -> bool {
    let system = sys::system_drive();
    match s {
        Special::Pagefile => {
            sys::active_pagefiles().map_or(letter == system, |l| l.contains(&letter))
        }
        // swapfile.sys accompagne le fichier d'échange du lecteur système.
        Special::Swapfile => {
            letter == system || sys::active_pagefiles().is_some_and(|l| l.contains(&letter))
        }
        Special::Hiberfil => letter == system,
    }
}

/// Dans Windows, Program Files ou ProgramData ?
fn protected(path: &str) -> bool {
    let p = path.to_lowercase();
    [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ]
    .iter()
    .filter_map(|v| std::env::var(v).ok())
    .any(|d| {
        let d = d.trim_end_matches('\\').to_lowercase();
        p == d || p.starts_with(&format!("{d}\\"))
    })
}

/// Commandes pour prendre possession d'un élément (groupe Administrateurs, par son SID
/// pour ne pas dépendre de la langue de Windows). `/d` répond à la question que takeown pose
/// pour les dossiers illisibles : la lettre « oui » dépend de la langue de Windows.
fn take_ownership(path: &str, dir: bool) -> String {
    if dir {
        let yes = sys::yes_letter();
        format!(
            "takeown /f \"{path}\" /a /r /d {yes}\nicacls \"{path}\" /grant *S-1-5-32-544:F /t /c /q"
        )
    } else {
        format!("takeown /f \"{path}\" /a\nicacls \"{path}\" /grant *S-1-5-32-544:F")
    }
}

/// Le message d'échec dit-il « accès refusé » ?
fn denied(error: &str) -> bool {
    error.contains("os error 5)") || error.contains("(code 0x5)") || error.contains("(code 0x78)")
}

/// `X:\Windows`, `X:\Program Files`… d'un Windows installé sur un autre lecteur que celui en
/// cours (un ancien disque système) : la lettre de ce lecteur.
fn other_windows(path: &str) -> Option<char> {
    let p = Path::new(path);
    let mut parts = p.components();
    let letter = drive_letter(parts.next()?.as_os_str().to_str()?)?;
    parts.next()?; // la racine « \ »
    let top = parts.next()?.as_os_str().to_str()?.to_lowercase();
    let system_dirs = [
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
    ];
    // La racine a la disposition d'un disque système (même si X:\Windows est déjà supprimé).
    let layout = ["Windows", "Program Files", "ProgramData", "Users"]
        .iter()
        .filter(|d| Path::new(&format!("{letter}:\\{d}")).is_dir())
        .count();
    (letter != sys::system_drive() && system_dirs.contains(&top.as_str()) && layout >= 2)
        .then_some(letter)
}

/// Avertissement à montrer avant de supprimer un fichier de Windows. None pour le reste.
pub fn warning(path: &str) -> Option<String> {
    let s = special(path)?;
    let letter = drive_letter(Path::new(path).parent()?.to_str()?)?;
    let w = explain_special(path, s, letter, String::new(), sys::is_elevated());
    let mut text = w.reason;
    for more in [&w.risk, &w.todo] {
        if !more.is_empty() {
            text = format!("{text}\n{more}");
        }
    }
    Some(text)
}

fn explain_special(path: &str, s: Special, letter: char, error: String, elevated: bool) -> Why {
    let mut w = Why {
        path: path.to_string(),
        error,
        reason: String::new(),
        risk: String::new(),
        todo: String::new(),
        fix: Fix::None,
        command: String::new(),
    };
    if in_use(s, letter) {
        match s {
            Special::Pagefile | Special::Swapfile => {
                w.reason = if s == Special::Pagefile {
                    tr("Fichier d'échange (mémoire virtuelle) du Windows en cours : il sert en ce moment.").into()
                } else {
                    tr("Fichier d'échange des applications du Microsoft Store, utilisé par le Windows en cours.").into()
                };
                w.risk = tr("Windows y range la mémoire qui ne tient pas en RAM. On ne peut pas le supprimer tant qu'il sert. S'en passer complètement peut faire planter les programmes gourmands quand la mémoire manque.").into();
                w.todo = tr("Pour le déplacer sur un autre lecteur ou le réduire : onglet Avancé, Mémoire virtuelle, Modifier. Décocher « Gestion automatique du fichier d'échange pour tous les lecteurs », choisir le lecteur et une taille (ou « Aucun fichier d'échange »), puis redémarrer : Windows retire alors le fichier lui-même.").into();
                w.fix = Fix::VirtualMemory;
            }
            Special::Hiberfil => {
                w.reason = tr(
                    "Fichier de la veille prolongée et du démarrage rapide du Windows en cours.",
                )
                .into();
                w.risk = tr("Le supprimer désactive la veille prolongée et le démarrage rapide : le PC démarre un peu moins vite après un arrêt. Rien d'autre ne change.").into();
                w.todo = tr("Dans un terminal en admin, cette commande le supprime (« powercfg /hibernate on » le remet) :").into();
                w.fix = Fix::Command;
                w.command = "powercfg /hibernate off".into();
            }
        }
        return w;
    }
    w.reason = tr("Reste d'une autre installation de Windows (par exemple un ancien disque système) : le Windows en cours ne s'en sert pas.").into();
    w.risk = tr("Le supprimer est sans risque pour ce Windows. Si vous redémarrez un jour sur le Windows de ce disque, il le recréera.").into();
    if elevated {
        w.todo = tr("Même en admin, Windows le protège. Pour en prendre possession, dans un terminal en admin, puis supprimez-le à nouveau :").into();
        w.fix = Fix::Command;
        w.command = take_ownership(path, false);
    } else {
        w.todo = tr("Windows le protège : il faut les droits admin. Relancez diskray en admin, puis supprimez-le à nouveau.").into();
        w.fix = Fix::Admin;
    }
    w
}

/// Jusqu'à `cap` fichiers sous le dossier `dir` (sans suivre les jonctions).
fn files_under(dir: &str, cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut todo = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                todo.push(e.path());
            } else if ft.is_file() {
                out.push(e.path().to_string_lossy().into_owned());
                if out.len() >= cap {
                    return out;
                }
            }
        }
    }
    out
}

/// Explique l'échec de la suppression de `path` (`error` : message reçu).
pub fn explain(path: &str, error: &str) -> Why {
    let elevated = sys::is_elevated();
    if let Some(s) = special(path)
        && let Some(letter) = Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .and_then(drive_letter)
    {
        return explain_special(path, s, letter, error.to_string(), elevated);
    }
    let dir = Path::new(path).is_dir();
    let mut w = Why {
        path: path.to_string(),
        error: error.to_string(),
        reason: error.to_string(),
        risk: String::new(),
        todo: String::new(),
        fix: Fix::None,
        command: String::new(),
    };
    if let Some(letter) = other_windows(path) {
        w.reason = trf(
            "Fait partie d'une autre installation de Windows, présente sur {} : le Windows en cours ne s'en sert pas.",
            &[&format!("{letter}:")],
        );
        w.risk = tr("Sans risque pour ce Windows. En revanche, l'ancien Windows de ce disque ne démarrera plus, et les programmes installés sur ce disque ne fonctionneront plus.").into();
        if elevated {
            w.todo = tr("Ses fichiers appartiennent à TrustedInstaller, que même l'admin ne peut pas supprimer. Pour en prendre possession (plusieurs minutes pour un dossier Windows), dans un terminal en admin, puis supprimez-le à nouveau :").into();
            w.fix = Fix::Command;
            w.command = take_ownership(path, dir);
        } else {
            w.todo = tr("Relancez diskray en admin, puis supprimez-le à nouveau.").into();
            w.fix = Fix::Admin;
        }
        return w;
    }
    let guarded = protected(path);
    let risk = if guarded {
        tr(
            "Il fait partie de Windows ou d'un programme installé : le supprimer à la main peut casser ce programme, voire Windows. Préférez la désinstallation (Paramètres, Applications) ou le Nettoyage de disque.",
        )
    } else {
        tr("Vérifiez qu'il n'appartient pas à un programme encore utilisé.")
    };
    let probe = sys::delete_probe(path);
    // Qui le garde ouvert (pour un dossier : les fichiers qu'il contient).
    let lockers = if dir || matches!(probe, Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)) {
        let files = if dir {
            files_under(path, 300)
        } else {
            vec![path.to_string()]
        };
        sys::lockers(&files)
    } else {
        Vec::new()
    };
    if !lockers.is_empty() {
        let names: Vec<String> = lockers
            .iter()
            .map(|(n, pid)| format!("{n} (PID {pid})"))
            .collect();
        let names = names.join(", ");
        w.reason = if dir {
            trf("Un fichier de ce dossier est ouvert par : {}", &[&names])
        } else {
            trf("Ouvert par : {}", &[&names])
        };
        w.todo = tr("Enregistrez votre travail et fermez ce programme (ou terminez-le dans le Gestionnaire des tâches), puis cliquez sur Réessayer.").into();
        return w;
    }
    match probe {
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => {
            w.reason = tr("Ouvert par un programme en ce moment.").into();
            w.todo = tr("Windows ne dit pas lequel (souvent un service ou un antivirus). Redémarrez le PC, puis supprimez-le à nouveau.").into();
        }
        // Windows ou un programme installé : on ne propose pas de forcer.
        Some(ERROR_ACCESS_DENIED) if guarded => {
            w.reason = tr("Accès refusé : Windows protège cet élément.").into();
            w.risk = risk.into();
        }
        Some(ERROR_ACCESS_DENIED) if !elevated => {
            w.reason = tr("Accès refusé : il appartient au système ou à un autre compte.").into();
            w.risk = risk.into();
            w.todo = tr("Relancez diskray en admin, puis supprimez-le à nouveau.").into();
            w.fix = Fix::Admin;
        }
        Some(ERROR_ACCESS_DENIED) => {
            w.reason = tr("Accès refusé même en admin : son propriétaire (souvent SYSTEM ou TrustedInstaller) le protège.").into();
            w.risk = risk.into();
            w.todo = tr("Pour en prendre possession, dans un terminal en admin, puis supprimez-le à nouveau :").into();
            w.fix = Fix::Command;
            w.command = take_ownership(path, dir);
        }
        // Le dossier s'ouvre, mais des fichiers à l'intérieur sont refusés.
        _ if dir && denied(error) && !guarded => {
            w.reason = tr("Accès refusé à des fichiers à l'intérieur : ils appartiennent au système ou à TrustedInstaller.").into();
            w.risk = risk.into();
            if elevated {
                w.todo = tr("Pour en prendre possession, dans un terminal en admin, puis supprimez-le à nouveau :").into();
                w.fix = Fix::Command;
                w.command = take_ownership(path, true);
            } else {
                w.todo = tr("Relancez diskray en admin, puis supprimez-le à nouveau.").into();
                w.fix = Fix::Admin;
            }
        }
        None if dir => {
            w.todo = tr("Un fichier à l'intérieur est protégé ou ouvert : analysez ce dossier pour le trouver.").into();
        }
        _ => {}
    }
    if w.reason.is_empty() {
        w.reason = trf("Échec : {}", &[&error]);
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_messages_and_folder_ownership() {
        assert!(denied("Accès refusé. (os error 5)"));
        assert!(denied("échec de la suppression (code 0x78)"));
        assert!(!denied("échec de la suppression (code 0x20)"));
        let c = take_ownership(r"K:\Windows", true);
        assert!(c.starts_with(r#"takeown /f "K:\Windows" /a /r /d "#));
        assert!(c.contains("/grant *S-1-5-32-544:F /t /c /q"));
        // Le Windows en cours n'est pas « une autre installation ».
        let sys = sys::system_drive();
        assert_eq!(other_windows(&format!(r"{sys}:\Windows")), None);
    }

    #[test]
    fn special_files_only_at_drive_root() {
        assert_eq!(special(r"K:\pagefile.sys"), Some(Special::Pagefile));
        assert_eq!(special(r"C:\HIBERFIL.SYS"), Some(Special::Hiberfil));
        assert_eq!(special(r"D:\swapfile.sys"), Some(Special::Swapfile));
        assert_eq!(special(r"D:\backup\pagefile.sys"), None);
        assert_eq!(special(r"D:\pagefile.sys.bak"), None);
    }

    #[test]
    fn leftover_pagefile_is_safe_and_needs_admin() {
        // Un lecteur que le Windows en cours n'utilise pas pour son fichier d'échange.
        let w = explain_special(
            r"Z:\pagefile.sys",
            Special::Pagefile,
            'Z',
            String::new(),
            false,
        );
        assert_eq!(w.fix, Fix::Admin);
        let w = explain_special(
            r"Z:\pagefile.sys",
            Special::Pagefile,
            'Z',
            String::new(),
            true,
        );
        assert_eq!(w.fix, Fix::Command);
        assert!(w.command.contains(r#"takeown /f "Z:\pagefile.sys" /a"#));
    }
}
