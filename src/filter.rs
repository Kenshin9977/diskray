//! Filtre de la carte : noms, taille, âge. Ce qui ne correspond pas s'efface sans que
//! la disposition bouge, et les éléments trouvés sont listés. Syntaxe : voir l'aide
//! du champ (`HELP`) et le README.

use crate::tree::{FILES_BIT, Kind, NONE, Tree, ext_str};

#[derive(Clone, Debug, PartialEq)]
enum Pat {
    Contains(String),
    Exact(String),
    Glob(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    names: Vec<Pat>,
    min_size: Option<u64>,
    max_size: Option<u64>,
    /// Âge minimal / maximal en secondes.
    older: Option<u64>,
    newer: Option<u64>,
}

/// `*` et `?` (motif et texte déjà en minuscules).
fn glob(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

fn number(s: &str) -> Option<(f64, &str)> {
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(s.len());
    let v: f64 = s[..end].replace(',', ".").parse().ok()?;
    Some((v, s[end..].trim()))
}

enum Bound {
    Size(u64),
    Age(u64),
}

fn bound(s: &str) -> Option<Bound> {
    let (v, unit) = number(s)?;
    let size = |m: f64| Some(Bound::Size((v * m) as u64));
    let age = |d: f64| Some(Bound::Age((v * d * 86_400.0) as u64));
    match unit.to_lowercase().as_str() {
        "" | "o" | "b" => size(1.0),
        "k" | "ko" | "kb" | "kio" | "kib" => size(1024.0),
        "m" | "mo" | "mb" | "mio" | "mib" => size(1024f64.powi(2)),
        "g" | "go" | "gb" | "gio" | "gib" => size(1024f64.powi(3)),
        "t" | "to" | "tb" | "tio" | "tib" => size(1024f64.powi(4)),
        "j" | "jour" | "jours" | "d" | "day" | "days" | "dia" | "dias" | "tag" | "tage" => age(1.0),
        "sem" | "semaine" | "semaines" | "w" | "week" | "weeks" | "semana" | "semanas"
        | "woche" | "wochen" => age(7.0),
        "mois" | "month" | "months" | "mes" | "meses" | "monat" | "monate" => age(30.44),
        "an" | "ans" | "a" | "y" | "year" | "years" | "año" | "años" | "jahr" | "jahre" => {
            age(365.25)
        }
        _ => None,
    }
}

impl Filter {
    /// Lit le texte du filtre ; `Err(terme)` pour un terme incompris.
    pub fn parse(text: &str) -> Result<Filter, String> {
        let mut f = Filter::default();
        // Entre guillemets : nom exact, espaces compris (« "Program Files" »).
        let mut terms = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix('"') {
                let end = r.find('"').unwrap_or(r.len());
                terms.push((true, &r[..end]));
                rest = r.get(end + 1..).unwrap_or("").trim_start();
            } else {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                terms.push((false, &rest[..end]));
                rest = rest[end..].trim_start();
            }
        }
        for (quoted, t) in terms {
            if t.is_empty() {
                continue;
            }
            if quoted {
                f.names.push(Pat::Exact(t.to_lowercase()));
                continue;
            }
            let (op, num) = if let Some(r) = t.strip_prefix(">=").or(t.strip_prefix('>')) {
                (Some(true), r)
            } else if let Some(r) = t.strip_prefix("<=").or(t.strip_prefix('<')) {
                (Some(false), r)
            } else {
                (None, t)
            };
            match (op, op.and_then(|_| bound(num))) {
                (Some(true), Some(Bound::Size(v))) => f.min_size = Some(v),
                (Some(false), Some(Bound::Size(v))) => f.max_size = Some(v),
                (Some(true), Some(Bound::Age(v))) => f.older = Some(v),
                (Some(false), Some(Bound::Age(v))) => f.newer = Some(v),
                (Some(_), None) => return Err(t.to_string()),
                (None, _) => {
                    for alt in t.split('|').filter(|a| !a.is_empty()) {
                        let a = alt.to_lowercase();
                        f.names.push(if a.contains(['*', '?']) {
                            Pat::Glob(a)
                        } else {
                            Pat::Contains(a)
                        });
                    }
                }
            }
        }
        Ok(f)
    }

    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }

    fn name_matches(&self, name: &str) -> bool {
        let n = name.to_lowercase();
        self.names.iter().any(|p| match p {
            Pat::Contains(s) => n.contains(s.as_str()),
            Pat::Exact(s) => n == *s,
            Pat::Glob(g) => {
                let (p, s): (Vec<char>, Vec<char>) = (g.chars().collect(), n.chars().collect());
                glob(&p, &s)
            }
        })
    }

    fn bounds_ok(&self, size: u64, mtime: u32, now: u32) -> bool {
        if self.min_size.is_some_and(|m| size < m) || self.max_size.is_some_and(|m| size > m) {
            return false;
        }
        if self.older.is_none() && self.newer.is_none() {
            return true;
        }
        if mtime == 0 {
            return false;
        }
        let age = u64::from(now.saturating_sub(mtime));
        !(self.older.is_some_and(|o| age < o) || self.newer.is_some_and(|n| age > n))
    }
}

/// Résultat d'un filtre sur un arbre (un bit par nœud).
pub struct Mask {
    /// Trouvé, ou dans un dossier trouvé.
    inside: Vec<u64>,
    /// Contient quelque chose de trouvé.
    holds: Vec<u64>,
    /// « [fichiers] » du dossier trouvés.
    files: Vec<u64>,
    /// Éléments trouvés qui ne sont pas dans un autre élément trouvé, du plus gros
    /// au plus petit (au plus `MAX_HITS`).
    pub hits: Vec<u32>,
    /// Nombre et taille des éléments trouvés, sans compter deux fois l'imbriqué.
    pub count: u64,
    pub total: u64,
}

const MAX_HITS: usize = 200;

fn get(b: &[u64], i: u32) -> bool {
    b[(i >> 6) as usize] >> (i & 63) & 1 != 0
}
fn set(b: &mut [u64], i: u32) {
    b[(i >> 6) as usize] |= 1 << (i & 63);
}

impl Mask {
    /// À garder net sur la carte.
    pub fn lit(&self, id: u32) -> bool {
        if Tree::is_virtual(id) {
            let d = id & !FILES_BIT;
            return get(&self.files, d) || get(&self.inside, d);
        }
        get(&self.inside, id) || get(&self.holds, id) || get(&self.files, id)
    }
}

/// Applique `f` à tout l'arbre (`now` : date de référence pour l'âge).
pub fn apply(tree: &Tree, f: &Filter, now: u32) -> Mask {
    let len = tree.len() as u32;
    let words = (len as usize).div_ceil(64).max(1);
    let mut m = Mask {
        inside: vec![0; words],
        holds: vec![0; words],
        files: vec![0; words],
        hits: Vec::new(),
        count: 0,
        total: 0,
    };
    // Le nom du nœud ou d'un dossier parent correspond.
    let mut name_in = vec![0u64; words];
    // Accessible depuis la racine (un rafraîchissement détache l'ancien contenu).
    let mut alive = vec![0u64; words];
    set(&mut alive, 0);
    let no_names = f.names.is_empty();
    let mut found: Vec<(u64, u32)> = Vec::new();
    let mut hit = |m: &mut Mask, id: u32, size: u64| {
        m.count += 1;
        m.total += size;
        found.push((size, id));
    };
    // Dans l'ordre des indices : un parent passe toujours avant ses enfants.
    for i in 0..len {
        if !get(&alive, i) {
            continue;
        }
        for c in tree.children(i) {
            set(&mut alive, c);
        }
        let p = tree.parent(i);
        let parent_in = p != NONE && get(&m.inside, p);
        let parent_name = p != NONE && get(&name_in, p);
        let own_name = !no_names && i != 0 && f.name_matches(tree.name(i));
        if own_name || parent_name {
            set(&mut name_in, i);
        }
        let kind = tree.kind(i);
        let size = tree.size(i);
        if size == 0 {
            continue;
        }
        let is_hit = match kind {
            // Un dossier n'est trouvé que par son propre nom.
            Kind::Dir => own_name && f.bounds_ok(size, tree.mtime(i), now),
            _ => (no_names || own_name || parent_name) && f.bounds_ok(size, tree.mtime(i), now),
        };
        if parent_in || is_hit {
            set(&mut m.inside, i);
        }
        if is_hit && !parent_in {
            hit(&mut m, i, size);
        }
        if kind == Kind::Dir && !get(&m.inside, i) {
            let v = i | FILES_BIT;
            let vs = tree.size(v);
            let by_name = || {
                no_names
                    || parent_name
                    || tree
                        .ext(v)
                        .is_some_and(|e| f.name_matches(&format!("x.{}", ext_str(&e))))
            };
            if vs > 0 && by_name() && f.bounds_ok(vs, tree.mtime(v), now) {
                set(&mut m.files, i);
                hit(&mut m, v, vs);
            }
        }
    }
    // Ce qui contient un élément trouvé reste net : de bas en haut.
    for i in (1..len).rev() {
        if get(&alive, i) && (get(&m.inside, i) || get(&m.files, i) || get(&m.holds, i)) {
            set(&mut m.holds, tree.parent(i));
        }
    }
    found.sort_unstable_by_key(|h| std::cmp::Reverse(h.0));
    found.truncate(MAX_HITS);
    m.hits = found.into_iter().map(|h| h.1).collect();
    m
}

/// Piste de ménage : un filtre prêt à l'emploi et ce qu'il trouve.
pub struct Tip {
    pub label: &'static str,
    pub filter: String,
    pub count: u64,
    pub total: u64,
}

/// Dossiers connus pour grossir sans qu'on y pense (nom en minuscules, libellé).
const KNOWN: [(&str, &str); 15] = [
    ("node_modules", "Dépendances JavaScript (node_modules)"),
    ("__pycache__", "Caches Python (__pycache__)"),
    (".cache", "Caches (.cache)"),
    ("temp", "Fichiers temporaires (Temp)"),
    ("tmp", "Fichiers temporaires (tmp)"),
    ("windows.old", "Ancien Windows (Windows.old)"),
    ("$recycle.bin", "Corbeille ($Recycle.Bin)"),
    (".gradle", "Cache Gradle (.gradle)"),
    (".nuget", "Paquets NuGet (.nuget)"),
    ("npm-cache", "Cache npm (npm-cache)"),
    ("crashdumps", "Rapports de plantage (CrashDumps)"),
    ("cache", "Caches d'applications (Cache)"),
    ("code cache", "Caches de code (Code Cache)"),
    ("gpucache", "Caches GPU (GPUCache)"),
    ("downloads", "Téléchargements (Downloads)"),
];

/// Seuil d'affichage d'une piste.
const TIP_MIN: u64 = 64 * 1024 * 1024;

/// Pistes de ménage pour cet arbre, de la plus lourde à la plus légère.
pub fn tips(tree: &Tree, now: u32) -> Vec<Tip> {
    let len = tree.len() as u32;
    let words = (len as usize).div_ceil(64).max(1);
    let mut alive = vec![0u64; words];
    let mut covered = vec![0u64; words];
    set(&mut alive, 0);
    let mut acc = [(0u64, 0u64); KNOWN.len()];
    for i in 0..len {
        if !get(&alive, i) {
            continue;
        }
        for c in tree.children(i) {
            set(&mut alive, c);
        }
        let p = tree.parent(i);
        if p != NONE && get(&covered, p) {
            set(&mut covered, i);
            continue;
        }
        if i == 0 || tree.kind(i) != Kind::Dir {
            continue;
        }
        let name = tree.name(i).to_lowercase();
        if let Some(k) = KNOWN.iter().position(|(n, _)| *n == name) {
            set(&mut covered, i);
            acc[k].0 += 1;
            acc[k].1 += tree.size(i);
        }
    }
    let mut out: Vec<Tip> = KNOWN
        .iter()
        .zip(acc)
        .filter(|(_, (_, total))| *total >= TIP_MIN)
        .map(|((name, label), (count, total))| Tip {
            label,
            filter: format!("\"{name}\""),
            count,
            total,
        })
        .collect();
    for (label, text) in [
        ("Fichiers de 1 Go et plus", ">1Go"),
        ("Rien de modifié depuis 2 ans", ">2ans"),
        (
            "Archives et images disque",
            "*.iso|*.zip|*.7z|*.rar|*.msi|*.cab|*.img|*.vhd|*.vhdx",
        ),
    ] {
        if let Ok(f) = Filter::parse(text) {
            let m = apply(tree, &f, now);
            if m.total >= TIP_MIN {
                out.push(Tip {
                    label,
                    filter: text.to_string(),
                    count: m.count,
                    total: m.total,
                });
            }
        }
    }
    out.sort_unstable_by_key(|t| std::cmp::Reverse(t.total));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Builder, Method, Own, ext_key_bytes};

    #[test]
    fn parse_terms() {
        let f = Filter::parse(r#"*.MP4|*.mkv  >1,5Go <2ans "Program Files""#).unwrap();
        assert_eq!(f.names.len(), 3);
        assert_eq!(f.min_size, Some((1.5 * 1024f64.powi(3)) as u64));
        assert_eq!(f.newer, Some((2.0 * 365.25 * 86_400.0) as u64));
        assert!(f.name_matches("film.mp4") && f.name_matches("PROGRAM FILES"));
        assert!(!f.name_matches("program files (x86)"));
        assert_eq!(Filter::parse(">abc"), Err(">abc".to_string()));
        assert!(Filter::parse("  ").unwrap().is_empty());
        assert!(glob(&['a', '*', 'c'], &['a', 'b', 'b', 'c']));
        assert!(!glob(&['a', '?'], &['a']));
    }

    #[test]
    fn mask_marks_hits_and_ancestors() {
        // R ─ node_modules (50) ─ lib (30)
        //   └ src ─ film.mp4 (gros, 400), plus 10 de petits .mp4
        let mut b = Builder::new("R");
        let own = |size: u64, ext: &[u8]| {
            let mut o = Own::default();
            o.add(size, size, 100, ext_key_bytes(ext));
            o
        };
        let none = None::<(&str, u64, u64, u32)>;
        b.push_children(0, ["node_modules", "src"], none, Own::default());
        b.push_children(1, ["lib"], none, own(20, b"a.js"));
        b.push_children(
            2,
            None::<&str>,
            [("film.mp4", 400, 400, 100)],
            own(10, b"b.mp4"),
        );
        b.push_children(3, None::<&str>, none, own(30, b"c.js"));
        let t = b.finish(Method::Walk);

        let m = apply(&t, &Filter::parse("\"node_modules\"").unwrap(), 200);
        assert_eq!((m.count, m.total, m.hits.clone()), (1, 50, vec![1]));
        assert!(m.lit(0) && m.lit(1) && m.lit(3) && m.lit(1 | FILES_BIT));
        assert!(!m.lit(2) && !m.lit(4));

        let m = apply(&t, &Filter::parse("*.mp4").unwrap(), 200);
        assert_eq!(m.total, 410);
        assert!(m.lit(4) && m.lit(2 | FILES_BIT) && m.lit(2) && !m.lit(1));

        let m = apply(&t, &Filter::parse(">100").unwrap(), 200);
        assert_eq!(m.hits, vec![4]);
    }
}
