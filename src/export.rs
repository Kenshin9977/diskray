//! Export CSV d'une analyse : une ligne par dossier et par gros fichier, à ouvrir dans un
//! tableur ou à donner à un modèle de langage (une ligne se lit seule : chemin complet).
//!
//! Colonnes (en-têtes en anglais, les mêmes quelle que soit la langue) :
//! `path,type,size,size_on_disk,files,folders,small_files_size,modified,note`.
//! Les tailles sont en octets ; `small_files_size` : les petits fichiers posés directement
//! dans le dossier (diskray ne garde un par un que ceux de 256 Mo et plus) ; `modified` :
//! dernière modification de ce que contient l'élément, en UTC ; `note` : `unreadable` pour
//! un dossier illisible (accès refusé : son contenu manque). Parents avant enfants, les
//! enfants du plus gros au plus petit.

use crate::tree::{FILES_BIT, Kind, Tree};
use std::io::{self, Write};

pub const HEADER: &str = "path,type,size,size_on_disk,files,folders,small_files_size,modified,note";

/// Écrit l'export de `top` et de son contenu, sans ce qui pèse moins de `min` octets
/// (taille des fichiers). Renvoie le nombre de lignes écrites (sans l'en-tête).
pub fn write_csv(tree: &Tree, top: u32, min: u64, w: &mut impl Write) -> io::Result<u64> {
    let top = top & !FILES_BIT;
    // Sous-dossiers de chaque dossier (récursif) : du bas vers le haut.
    let order = tree.order();
    let mut folders = vec![0u32; tree.len()];
    for &i in order.iter().rev() {
        if i != 0 && tree.kind(i) == Kind::Dir {
            let p = tree.parent(i) as usize;
            folders[p] += folders[i as usize] + 1;
        }
    }
    let denied: std::collections::HashSet<u32> = tree.denied.iter().map(|d| d.0).collect();
    writeln!(w, "{HEADER}")?;
    let mut rows = 0u64;
    let mut stack = vec![top];
    let mut line = String::new();
    while let Some(i) = stack.pop() {
        if tree.is_gone(i) || (tree.logical(i) < min && i != top) {
            continue;
        }
        let dir = tree.kind(i) == Kind::Dir;
        line.clear();
        quote(&mut line, &tree.path(i));
        line.push_str(if dir { ",folder," } else { ",file," });
        let small = if dir { tree.logical(i | FILES_BIT) } else { 0 };
        let f = folders[i as usize];
        line.push_str(&format!(
            "{},{},{},{},{},{},{}",
            tree.logical(i),
            tree.alloc_size(i),
            tree.files(i),
            f,
            small,
            iso_date(tree.mtime(i)),
            if denied.contains(&i) {
                "unreadable"
            } else {
                ""
            }
        ));
        writeln!(w, "{line}")?;
        rows += 1;
        if dir {
            let mut kids: Vec<u32> = tree
                .children(i)
                .filter(|&c| !tree.is_gone(c) && tree.logical(c) >= min.max(1))
                .collect();
            // Le plus gros sort de la pile en premier.
            kids.sort_unstable_by_key(|&c| tree.logical(c));
            stack.extend(kids);
        }
    }
    Ok(rows)
}

/// Champ CSV entre guillemets (les chemins peuvent contenir des virgules).
fn quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
}

/// « 2024-05-01T12:30:00Z » (vide si la date est inconnue).
pub fn iso_date(t: u32) -> String {
    if t == 0 {
        return String::new();
    }
    let secs = i64::from(t);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Jours depuis 1970 → date civile (algorithme de H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Builder, Method, Own};

    #[test]
    fn dates() {
        assert_eq!(iso_date(0), "");
        assert_eq!(iso_date(1), "1970-01-01T00:00:01Z");
        assert_eq!(iso_date(1_714_566_600), "2024-05-01T12:30:00Z");
        assert_eq!(iso_date(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn csv() {
        let mut b = Builder::new(r"C:\");
        let mut own = Own::default();
        own.add(10, 12, 1_714_566_600, crate::tree::NO_EXT);
        b.push_children(
            0,
            ["a,b", "c"],
            [("big.iso", 1u64 << 30, 1u64 << 30, 1_714_566_600u32)],
            own,
        );
        let t = b.finish(Method::Walk);
        let mut out = Vec::new();
        let rows = write_csv(&t, 0, 0, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines[0], HEADER);
        assert!(
            lines[1].starts_with(r#""C:\",folder,1073741834,"#),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].starts_with(r#""C:\big.iso",file,1073741824,"#),
            "{}",
            lines[2]
        );
        // Dossiers vides : sous le seuil d'une taille d'au moins 1 octet, non listés.
        assert_eq!(rows, 2);
        assert!(!s.contains("a,b"));
    }
}
