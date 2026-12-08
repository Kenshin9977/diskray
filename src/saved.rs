//! Analyses enregistrées sur le disque, pour rouvrir un lecteur sans attendre au lancement
//! suivant. Le journal NTFS dit ensuite ce qui a changé entre-temps (voir `usn`).
//!
//! Un fichier par lecteur ou dossier dans `%LOCALAPPDATA%\diskray\scans` (lisible par
//! l'utilisateur seul) : l'arbre compressé, sa position dans le journal, et une somme de
//! contrôle. Seules les analyses faites sans admin sont enregistrées : elles ne contiennent
//! rien que l'utilisateur ne puisse déjà lire. Un fichier abîmé ou modifié est ignoré.

use crate::tree::{Frozen, Tree};
use crate::usn::Mark;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 4] = b"DRS1";
/// Au-delà, le fichier n'est pas lu (C: entier : une douzaine de Mo).
const MAX_FILE: u64 = 1 << 30;

/// Analyse relue depuis le disque.
pub struct Saved {
    pub tree: Tree,
    /// Le même arbre compressé (pour le garder sans le recompresser).
    pub frozen: Frozen,
    pub mark: Mark,
    pub took: Duration,
    pub admin_hint: Option<u32>,
    /// Temps écoulé depuis la dernière vérification de l'arbre.
    pub age: Duration,
}

fn setting_file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("garder-analyses.txt"),
    )
}

fn dir() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("diskray")
            .join("scans"),
    )
}

/// « Garder les analyses entre deux lancements » (oui par défaut).
pub fn enabled() -> bool {
    setting_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_none_or(|s| s.trim() != "0")
}

/// Change le réglage ; le couper efface les analyses enregistrées.
pub fn set_enabled(on: bool) {
    if let Some(f) = setting_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
    if !on {
        forget();
    }
}

/// Efface toutes les analyses enregistrées.
pub fn forget() {
    if let Some(d) = dir() {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// FNV-1a 64 bits : repère un fichier tronqué ou abîmé (pas une protection contre une
/// modification volontaire, que la vérification par le journal rattrape).
fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| {
        (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3)
    })
}

fn key(root: &str) -> String {
    crate::paths::normalize(root)
        .trim_end_matches('\\')
        .to_lowercase()
}

fn file_for(root: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!("{:016x}.drs", fnv(key(root).as_bytes()))))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Enregistre l'arbre de `root`, vérifié il y a `age`. Écrit à côté puis renomme : un
/// fichier n'est jamais à moitié écrit.
pub fn save(
    root: &str,
    tree: &Frozen,
    mark: Mark,
    took: Duration,
    admin_hint: Option<u32>,
    age: Duration,
) -> std::io::Result<()> {
    let f = file_for(root).ok_or(std::io::ErrorKind::NotFound)?;
    save_to(&f, root, tree, mark, took, admin_hint, age)
}

fn save_to(
    f: &std::path::Path,
    root: &str,
    tree: &Frozen,
    mark: Mark,
    took: Duration,
    admin_hint: Option<u32>,
    age: Duration,
) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(tree.as_bytes().len() + 256);
    let k = key(root);
    body.extend((k.len() as u32).to_le_bytes());
    body.extend(k.as_bytes());
    body.extend(mark.to_bytes());
    body.extend((took.as_millis() as u64).to_le_bytes());
    body.extend(admin_hint.unwrap_or(0).to_le_bytes());
    body.extend(unix_now().saturating_sub(age.as_secs()).to_le_bytes());
    body.extend(tree.as_bytes());
    let mut out = Vec::with_capacity(body.len() + 12);
    out.extend(MAGIC);
    out.extend(fnv(&body).to_le_bytes());
    out.extend(body);
    std::fs::create_dir_all(f.parent().unwrap())?;
    keep_previous(f);
    let tmp = f.with_extension("tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, f)
}

/// Analyses précédentes gardées par lecteur ou dossier (une par jour), pour comparer.
const HISTORY: usize = 6;

/// Date (secondes Unix) d'une analyse enregistrée, lue dans son en-tête.
fn saved_at(f: &std::path::Path) -> Option<u64> {
    use std::io::Read;
    let mut head = vec![0u8; 4096];
    let k = std::fs::File::open(f).ok()?.read(&mut head).ok()?;
    let b = head.get(..k)?;
    if b.get(..4)? != MAGIC {
        return None;
    }
    let n = u32::from_le_bytes(b.get(12..16)?.try_into().ok()?) as usize;
    let at = 16 + n + Mark::BYTES + 12;
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Avant d'écrire l'analyse du jour : celle d'un autre jour est gardée à côté
/// (`<clé>.<date>.drs`), les plus anciennes au-delà de `HISTORY` effacées.
fn keep_previous(f: &std::path::Path) {
    let Some(at) = saved_at(f) else { return };
    if at / 86_400 == unix_now() / 86_400 {
        return;
    }
    let stem = f
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let _ = std::fs::rename(f, f.with_file_name(format!("{stem}.{at}.drs")));
    let mut old = snapshots(f);
    while old.len() > HISTORY {
        if let Some((_, p)) = old.pop() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Analyses précédentes à côté de `f`, de la plus récente à la plus ancienne.
fn snapshots(f: &std::path::Path) -> Vec<(u64, PathBuf)> {
    let stem = f
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let prefix = format!("{stem}.");
    let mut v: Vec<(u64, PathBuf)> = f
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let at = name
                .strip_prefix(&prefix)?
                .strip_suffix(".drs")?
                .parse()
                .ok()?;
            Some((at, e.path()))
        })
        .collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.0));
    v
}

/// Dates (secondes Unix) des analyses précédentes de `root`, la plus récente d'abord.
pub fn history(root: &str) -> Vec<u64> {
    file_for(root).map_or_else(Vec::new, |f| {
        snapshots(&f).into_iter().map(|s| s.0).collect()
    })
}

/// Analyse précédente de `root` faite à `at` (voir `history`).
pub fn load_previous(root: &str, at: u64) -> Option<Tree> {
    let f = file_for(root)?;
    let (_, p) = snapshots(&f).into_iter().find(|s| s.0 == at)?;
    load_from(&p, root).map(|s| s.tree)
}

/// Analyse enregistrée de `root`, si elle existe et est intacte.
pub fn load(root: &str) -> Option<Saved> {
    load_from(&file_for(root)?, root)
}

fn load_from(f: &std::path::Path, root: &str) -> Option<Saved> {
    if std::fs::metadata(f).ok()?.len() > MAX_FILE {
        return None;
    }
    let b = std::fs::read(f).ok()?;
    let (head, body) = b.split_at_checked(12)?;
    if &head[..4] != MAGIC || u64::from_le_bytes(head[4..12].try_into().ok()?) != fnv(body) {
        return None;
    }
    let (n, rest) = body.split_at_checked(4)?;
    let n = u32::from_le_bytes(n.try_into().ok()?) as usize;
    let (k, rest) = rest.split_at_checked(n)?;
    if k != key(root).as_bytes() {
        return None;
    }
    let (m, rest) = rest.split_at_checked(Mark::BYTES)?;
    let mark = Mark::from_bytes(m)?;
    let (t, rest) = rest.split_at_checked(8)?;
    let (h, rest) = rest.split_at_checked(4)?;
    let (s, rest) = rest.split_at_checked(8)?;
    let took = Duration::from_millis(u64::from_le_bytes(t.try_into().ok()?));
    let hint = u32::from_le_bytes(h.try_into().ok()?);
    let at = u64::from_le_bytes(s.try_into().ok()?);
    let frozen = Frozen::from_bytes(rest.to_vec());
    let tree = frozen.thaw()?;
    Some(Saved {
        tree,
        frozen,
        mark,
        took,
        admin_hint: (hint != 0).then_some(hint),
        age: Duration::from_secs(unix_now().saturating_sub(at)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Builder, Method, Own};

    #[test]
    fn save_and_load() {
        let mut b = Builder::new(r"C:\");
        let mut own = Own::default();
        own.add(10, 12, 0, crate::tree::NO_EXT);
        b.push_children(0, ["a"], None::<(&str, u64, u64, u32)>, own);
        let t = b.finish(Method::WalkNoAdmin);
        let mut mb = [0u8; Mark::BYTES];
        mb[..4].copy_from_slice(&u32::from('C').to_le_bytes());
        mb[4..12].copy_from_slice(&7u64.to_le_bytes());
        let mark = Mark::from_bytes(&mb).unwrap();
        let d = std::env::temp_dir().join(format!("diskray-saved-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("c.drs");
        let fz = t.freeze().unwrap();
        let age = Duration::from_secs(60);
        let took = Duration::from_millis(1500);
        save_to(&f, r"C:\", &fz, mark, took, Some(7), age).unwrap();
        let s = load_from(&f, "c:").unwrap();
        assert_eq!(s.mark, mark);
        assert_eq!(s.took, took);
        assert_eq!(s.admin_hint, Some(7));
        assert!(s.age >= age && s.age < age + Duration::from_secs(5));
        assert_eq!(s.tree.path(1), t.path(1));
        // Autre racine, ou un octet changé : refusé.
        assert!(load_from(&f, r"D:\").is_none());
        let mut raw = std::fs::read(&f).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        std::fs::write(&f, raw).unwrap();
        assert!(load_from(&f, r"C:\").is_none());
        // Une analyse d'un autre jour est gardée à côté avant d'être remplacée.
        save_to(
            &f,
            r"C:\",
            &fz,
            mark,
            took,
            None,
            Duration::from_secs(3 * 86_400),
        )
        .unwrap();
        assert!(snapshots(&f).is_empty());
        save_to(&f, r"C:\", &fz, mark, took, None, age).unwrap();
        let snaps = snapshots(&f);
        assert_eq!(snaps.len(), 1);
        assert!(load_from(&snaps[0].1, r"C:\").is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
