//! Comparaison de deux analyses du même lecteur ou dossier : taille de chaque élément dans
//! l'analyse précédente, par correspondance des noms de dossier en dossier (O(n)).

use crate::tree::{FILES_BIT, Kind, Tree};
use std::collections::HashMap;

/// Absent de l'analyse précédente.
const NEW: u64 = u64::MAX;

/// Ce qu'était un élément dans l'analyse précédente.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Before {
    Size(u64),
    /// N'existait pas.
    New,
    /// Ajouté à l'arbre après la comparaison (rafraîchissement) : on ne sait pas.
    Unknown,
}

pub struct Delta {
    /// Taille de chaque nœud (taille des fichiers ou sur le disque, selon `on_disk`).
    prev: Vec<u64>,
    /// Petits fichiers (« [fichiers] ») de chaque dossier.
    prev_files: Vec<u64>,
    /// Date de l'analyse précédente (secondes Unix).
    pub at: u64,
    pub on_disk: bool,
}

impl Delta {
    pub fn before(&self, id: u32) -> Before {
        let (v, i) = if Tree::is_virtual(id) {
            (&self.prev_files, id & !FILES_BIT)
        } else {
            (&self.prev, id)
        };
        match v.get(i as usize) {
            None => Before::Unknown,
            Some(&NEW) => Before::New,
            Some(&s) => Before::Size(s),
        }
    }
}

/// Compare `cur` à `old` (analyse précédente de la même racine, faite à `at`).
pub fn compare(cur: &Tree, old: &Tree, at: u64) -> Delta {
    let on_disk = cur.on_disk;
    let size = |t: &Tree, i: u32| {
        if on_disk {
            t.alloc_size(i)
        } else {
            t.logical(i)
        }
    };
    let mut d = Delta {
        prev: vec![NEW; cur.len()],
        prev_files: vec![NEW; cur.len()],
        at,
        on_disk,
    };
    let mut stack = vec![(0u32, 0u32)];
    while let Some((c, o)) = stack.pop() {
        d.prev[c as usize] = size(old, o);
        if cur.kind(c) != Kind::Dir || old.kind(o) != Kind::Dir {
            continue;
        }
        d.prev_files[c as usize] = size(old, o | FILES_BIT);
        let olds: HashMap<String, u32> = old
            .children(o)
            .filter(|&k| !old.is_gone(k))
            .map(|k| (old.name(k).to_lowercase(), k))
            .collect();
        if olds.is_empty() {
            continue;
        }
        for k in cur.children(c).filter(|&k| !cur.is_gone(k)) {
            if let Some(&ok) = olds.get(&cur.name(k).to_lowercase())
                && (cur.kind(k) == Kind::Dir) == (old.kind(ok) == Kind::Dir)
            {
                stack.push((k, ok));
            }
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Builder, Method, Own};

    fn tree(dirs: &[&str], small: u64) -> Tree {
        let mut b = Builder::new(r"C:\");
        let mut own = Own::default();
        own.add(small, small, 0, crate::tree::NO_EXT);
        b.push_children(0, dirs.iter().copied(), None::<(&str, u64, u64, u32)>, own);
        b.finish(Method::Walk)
    }

    #[test]
    fn matches_by_name() {
        let old = tree(&["a", "b"], 100);
        let cur = tree(&["B", "c"], 300);
        let d = compare(&cur, &old, 7);
        assert_eq!(d.before(0), Before::Size(100));
        assert_eq!(d.before(FILES_BIT), Before::Size(100));
        let id = |n: &str| cur.children(0).find(|&k| cur.name(k) == n).unwrap();
        assert_eq!(d.before(id("B")), Before::Size(0));
        assert_eq!(d.before(id("c")), Before::New);
        assert_eq!(d.before(cur.len() as u32 + 5), Before::Unknown);
    }
}
