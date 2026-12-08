//! Dossiers exclus des analyses : ni comptés, ni affichés, ni parcourus.
//!
//! Une règle par ligne dans `%APPDATA%\diskray\exclusions.txt` :
//! - un chemin complet (`D:\Backups`, `\\nas\share`) exclut ce dossier ;
//! - un nom, avec `*` et `?` au besoin (`node_modules`, `.git`, `*.tmp`), exclut tous les
//!   dossiers de ce nom.
//!
//! La casse ne compte pas. Le parcours des dossiers les saute ; pour la MFT et les arbres déjà
//! connus, `apply` les retire après coup.

use crate::tree::{Kind, Tree};
use std::path::PathBuf;
use std::sync::RwLock;

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Rules {
    /// Chemins complets, normalisés, en minuscules, sans barre finale.
    paths: Vec<String>,
    /// Noms (motifs), en minuscules.
    names: Vec<Vec<char>>,
    /// Les règles telles qu'écrites, pour l'affichage.
    pub lines: Vec<String>,
}

static RULES: RwLock<Option<Rules>> = RwLock::new(None);

fn file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("exclusions.txt"),
    )
}

fn key(path: &str) -> String {
    crate::paths::normalize(path)
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Un chemin complet (lettre de lecteur ou partage réseau), pas un simple nom.
pub fn is_path(rule: &str) -> bool {
    let r = rule.trim();
    r.starts_with(r"\\") || r.as_bytes().get(1) == Some(&b':')
}

impl Rules {
    pub fn parse(text: &str) -> Rules {
        let mut r = Rules::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if r.lines.iter().any(|l| l.eq_ignore_ascii_case(line)) {
                continue;
            }
            r.lines.push(line.to_string());
            if is_path(line) {
                r.paths.push(key(line));
            } else {
                r.names.push(line.to_lowercase().chars().collect());
            }
        }
        r
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Un dossier de ce nom est-il exclu, où qu'il soit ?
    pub fn name(&self, name: &str) -> bool {
        if self.names.is_empty() {
            return false;
        }
        let n: Vec<char> = name.to_lowercase().chars().collect();
        self.names.iter().any(|p| glob(p, &n))
    }

    /// Pendant un parcours : le sous-dossier `name` du dossier `parent` (chemin Windows,
    /// préfixe `\\?\` accepté) est-il exclu ? Le chemin n'est construit que si besoin.
    pub fn skips(&self, parent: &str, name: &str) -> bool {
        if self.name(name) {
            return true;
        }
        let low = name.to_lowercase();
        if !self
            .paths
            .iter()
            .any(|p| p.rsplit('\\').next() == Some(low.as_str()))
        {
            return false;
        }
        let parent = parent
            .strip_prefix(r"\\?\UNC\")
            .map(|p| format!(r"\\{p}"))
            .unwrap_or_else(|| parent.strip_prefix(r"\\?\").unwrap_or(parent).to_string());
        self.paths
            .contains(&key(&format!("{}\\{name}", parent.trim_end_matches('\\'))))
    }

    /// Ce dossier (chemin complet) est-il exclu, par son chemin ou par son nom ?
    pub fn dir(&self, path: &str) -> bool {
        if !self.paths.is_empty() {
            let k = key(path);
            if self.paths.contains(&k) {
                return true;
            }
        }
        let name = path
            .trim_end_matches('\\')
            .rsplit('\\')
            .next()
            .unwrap_or("");
        self.name(name)
    }
}

/// `*` et `?` (motif et texte déjà en minuscules).
fn glob(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, si));
            pi += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Règles en vigueur (lues une fois, puis gardées).
pub fn rules() -> Rules {
    if let Some(r) = RULES.read().ok().and_then(|g| g.clone()) {
        return r;
    }
    let r = file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| Rules::parse(&t))
        .unwrap_or_default();
    if let Ok(mut g) = RULES.write() {
        *g = Some(r.clone());
    }
    r
}

/// Remplace les règles et les enregistre.
pub fn set(lines: &[String]) -> Rules {
    let r = Rules::parse(&lines.join("\n"));
    if let Some(f) = file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, r.lines.join("\r\n"));
    }
    if let Ok(mut g) = RULES.write() {
        *g = Some(r.clone());
    }
    r
}

/// Retire de l'arbre les dossiers exclus ; renvoie combien.
pub fn apply(tree: &mut Tree, rules: &Rules) -> usize {
    let hit = find(tree, rules);
    for &i in &hit {
        tree.remove(i);
    }
    hit.len()
}

/// Dossiers exclus présents dans l'arbre (les plus hauts seulement).
pub fn find(tree: &Tree, rules: &Rules) -> Vec<u32> {
    if rules.is_empty() {
        return Vec::new();
    }
    // Dernier élément des chemins exclus : le chemin complet n'est construit que pour eux.
    let lasts: Vec<&str> = rules
        .paths
        .iter()
        .filter_map(|p| p.rsplit('\\').next())
        .collect();
    let mut under = vec![false; tree.len()];
    let mut hit = Vec::new();
    // Parent avant enfants : ce qui est sous un dossier exclu part avec lui.
    for i in tree.order().into_iter().skip(1) {
        let p = tree.parent(i) as usize;
        if under.get(p).copied().unwrap_or(false) {
            under[i as usize] = true;
            continue;
        }
        if tree.kind(i) != Kind::Dir {
            continue;
        }
        let name = tree.name(i);
        let by_path = || {
            let low = name.to_lowercase();
            lasts.contains(&low.as_str()) && rules.paths.contains(&key(&tree.path(i)))
        };
        if rules.name(name) || by_path() {
            under[i as usize] = true;
            hit.push(i);
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let r = Rules::parse("node_modules\nD:\\Backups\\\n*.cache\n\nnode_modules");
        assert_eq!(r.lines.len(), 3);
        assert!(r.name("Node_Modules"));
        assert!(r.name("pip.cache"));
        assert!(!r.name("src"));
        assert!(r.dir(r"d:\backups"));
        assert!(r.dir(r"C:\x\node_modules"));
        assert!(!r.dir(r"D:\Backups2"));
        assert!(is_path(r"\\nas\share") && !is_path(".git"));
    }
}
