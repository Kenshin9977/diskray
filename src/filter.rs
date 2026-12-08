//! Filtre de la carte : noms, taille, âge. Ce qui ne correspond pas s'efface sans que
//! la disposition bouge, et les éléments trouvés sont listés. Syntaxe : voir l'aide
//! du champ (`HELP`) et le README.

use crate::i18n::n_;
use crate::tree::{FILES_BIT, Kind, NONE, Tree, ext_str};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
enum Pat {
    Contains(String),
    Exact(String),
    /// `*.iso` : fin du nom (le cas le plus courant, sans passer par `glob`).
    Suffix(String),
    Prefix(String),
    Glob(Vec<char>),
}

/// Motif en minuscules : `*texte`, `texte*` et `*texte*` sans autre joker se comparent
/// directement ; le reste passe par `glob`.
fn pattern(a: String) -> Pat {
    if !a.contains(['*', '?']) {
        return Pat::Contains(a);
    }
    let inner = a.trim_matches('*');
    if !inner.is_empty() && !inner.contains(['*', '?']) {
        let (lead, trail) = (a.starts_with('*'), a.ends_with('*'));
        return match (lead, trail) {
            (true, true) => Pat::Contains(inner.to_string()),
            (true, false) => Pat::Suffix(inner.to_string()),
            (false, true) => Pat::Prefix(inner.to_string()),
            (false, false) => Pat::Glob(a.chars().collect()),
        };
    }
    Pat::Glob(a.chars().collect())
}

/// « x.ext » pour comparer une extension aux motifs de noms, sans allouer.
fn ext_name(e: &crate::tree::Ext) -> ArrayStr {
    let mut b = [0u8; 10];
    b[..2].copy_from_slice(b"x.");
    let n = ext_str(e).len();
    b[2..2 + n].copy_from_slice(&e[..n]);
    ArrayStr(b, 2 + n)
}

struct ArrayStr([u8; 10], usize);

impl std::ops::Deref for ArrayStr {
    type Target = str;
    fn deref(&self) -> &str {
        // Extension en ASCII (voir `ext_key`).
        std::str::from_utf8(&self.0[..self.1]).unwrap_or("")
    }
}

thread_local! {
    /// Nom en minuscules, sans allouer à chaque nœud.
    static LOWER: std::cell::RefCell<(String, Vec<char>)> = Default::default();
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    names: Vec<Pat>,
    min_size: Option<u64>,
    max_size: Option<u64>,
    /// Âge minimal / maximal en secondes.
    older: Option<u64>,
    newer: Option<u64>,
    /// `:vides` : dossiers sans aucun fichier.
    empty: bool,
    /// `:doublons` : gros fichiers de même taille (à vérifier par empreinte).
    dups: bool,
}

/// Mots-clés `:…`, dans toutes les langues de l'interface.
const EMPTY_WORDS: &[&str] = &[
    "vide",
    "vides",
    "empty",
    "vacio",
    "vacios",
    "vacío",
    "vacíos",
    "leer",
    "leere",
    "vazio",
    "vazios",
    "vazia",
    "vazias",
    "пустые",
    "пустой",
    "空",
];
const DUP_WORDS: &[&str] = &[
    "doublon",
    "doublons",
    "dup",
    "dups",
    "duplicates",
    "duplicados",
    "duplikate",
    "copies",
    "copias",
    "cópias",
    "дубликаты",
    "дубли",
    "重複",
];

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
        "" | "o" | "b" | "б" => size(1.0),
        "k" | "ko" | "kb" | "kio" | "kib" | "кб" => size(1024.0),
        "m" | "mo" | "mb" | "mio" | "mib" | "мб" => size(1024f64.powi(2)),
        "g" | "go" | "gb" | "gio" | "gib" | "гб" => size(1024f64.powi(3)),
        "t" | "to" | "tb" | "tio" | "tib" | "тб" => size(1024f64.powi(4)),
        "j" | "jour" | "jours" | "d" | "day" | "days" | "dia" | "dias" | "día" | "días" | "tag"
        | "tage" | "д" | "дн" | "день" | "дня" | "дней" | "日" => age(1.0),
        "sem" | "semaine" | "semaines" | "w" | "week" | "weeks" | "semana" | "semanas"
        | "woche" | "wochen" | "нед" | "неделя" | "недели" | "недель" | "週" | "週間" => {
            age(7.0)
        }
        "mois" | "month" | "months" | "mes" | "meses" | "mês" | "monat" | "monate" | "мес"
        | "месяц" | "месяца" | "месяцев" | "か月" | "ヶ月" | "ヵ月" => {
            age(30.44)
        }
        "an" | "ans" | "a" | "y" | "year" | "years" | "año" | "años" | "ano" | "anos" | "jahr"
        | "jahre" | "г" | "год" | "года" | "лет" | "年" => age(365.25),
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
            if let Some(k) = t.strip_prefix(':') {
                let k = k.to_lowercase();
                if EMPTY_WORDS.contains(&k.as_str()) {
                    f.empty = true;
                } else if DUP_WORDS.contains(&k.as_str()) {
                    f.dups = true;
                } else {
                    return Err(t.to_string());
                }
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
                        f.names.push(pattern(alt.to_lowercase()));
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
        let ascii = name.is_ascii();
        let nb = name.as_bytes();
        // Nom ASCII : fin, début et nom exact se comparent sans copie en minuscules.
        let quick = |p: &Pat| -> Option<bool> {
            if !ascii {
                return None;
            }
            match p {
                Pat::Exact(s) => Some(name.eq_ignore_ascii_case(s)),
                Pat::Suffix(s) => Some(
                    nb.len() >= s.len()
                        && nb[nb.len() - s.len()..].eq_ignore_ascii_case(s.as_bytes()),
                ),
                Pat::Prefix(s) => {
                    Some(nb.len() >= s.len() && nb[..s.len()].eq_ignore_ascii_case(s.as_bytes()))
                }
                _ => None,
            }
        };
        let mut slow = false;
        for p in &self.names {
            match quick(p) {
                Some(true) => return true,
                Some(false) => {}
                None => slow = true,
            }
        }
        if !slow {
            return false;
        }
        LOWER.with_borrow_mut(|(n, chars)| {
            n.clear();
            if ascii {
                n.extend(nb.iter().map(|b| char::from(b.to_ascii_lowercase())));
            } else {
                n.extend(name.chars().flat_map(char::to_lowercase));
            }
            chars.clear();
            self.names.iter().any(|p| match p {
                Pat::Contains(s) => n.contains(s.as_str()),
                Pat::Exact(s) => n == s,
                Pat::Suffix(s) => n.ends_with(s.as_str()),
                Pat::Prefix(s) => n.starts_with(s.as_str()),
                Pat::Glob(g) => {
                    if chars.is_empty() {
                        chars.extend(n.chars());
                    }
                    glob(g, chars)
                }
            })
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
    /// Filtre `:doublons` : `count` et `total` comptent les copies en trop.
    pub dups: bool,
    /// Filtre `:vides`.
    pub empty: bool,
    /// Doublons confirmés par empreinte (sinon : probables, même taille).
    pub verified: bool,
}

const MAX_HITS: usize = 200;

fn get(b: &[u64], i: u32) -> bool {
    b[(i >> 6) as usize] >> (i & 63) & 1 != 0
}
fn set(b: &mut [u64], i: u32) {
    b[(i >> 6) as usize] |= 1 << (i & 63);
}

impl Mask {
    /// Trouvé, ou dans un dossier trouvé (nœud réel).
    pub fn found(&self, id: u32) -> bool {
        !Tree::is_virtual(id) && get(&self.inside, id)
    }

    /// À garder net sur la carte.
    pub fn lit(&self, id: u32) -> bool {
        if Tree::is_virtual(id) {
            let d = id & !FILES_BIT;
            return get(&self.files, d) || get(&self.inside, d);
        }
        get(&self.inside, id) || get(&self.holds, id) || get(&self.files, id)
    }
}

/// Nœuds accessibles depuis la racine (un rafraîchissement détache l'ancien contenu),
/// chaque parent avant ses enfants, et le même ensemble en bits.
fn alive(tree: &Tree) -> (Vec<u32>, Vec<u64>) {
    let order = tree.order();
    let mut a = vec![0u64; tree.len().div_ceil(64).max(1)];
    for &i in &order {
        set(&mut a, i);
    }
    (order, a)
}

/// Doublons à vérifier par empreinte : gros fichiers de même taille, quel que soit le nom.
pub fn dup_candidates(tree: &Tree) -> Vec<Vec<crate::dupes::Candidate>> {
    let mut by: HashMap<u64, Vec<u32>> = HashMap::new();
    for i in tree.order() {
        if tree.kind(i) == Kind::File && tree.logical(i) > 0 {
            by.entry(tree.logical(i)).or_default().push(i);
        }
    }
    by.into_values()
        .filter(|g| g.len() > 1)
        .map(|g| {
            g.into_iter()
                .map(|i| crate::dupes::Candidate {
                    node: i,
                    path: tree.path(i),
                    size: tree.logical(i),
                })
                .collect()
        })
        .collect()
}

/// Gros fichiers en double : (tous les exemplaires, copies en trop). Probables : même taille
/// (au-delà de 256 Mo, à l'octet près, c'est rarement un hasard) ; avec `verified`, les
/// groupes confirmés par empreinte.
/// L'original gardé est le plus ancien.
fn duplicates(
    tree: &Tree,
    alive: &[u64],
    verified: Option<&crate::dupes::Verified>,
) -> (Vec<u64>, Vec<u64>) {
    let mut groups: HashMap<(String, u64), Vec<u32>> = HashMap::new();
    for i in 0..tree.len() as u32 {
        if get(alive, i) && tree.kind(i) == Kind::File && tree.logical(i) > 0 {
            let key = match verified {
                Some(v) => match v.group.get(&i) {
                    Some(g) => (g.to_string(), 0),
                    None => continue,
                },
                None => (String::new(), tree.logical(i)),
            };
            groups.entry(key).or_default().push(i);
        }
    }
    let mut all = vec![0u64; alive.len()];
    let mut extra = vec![0u64; alive.len()];
    for g in groups.values().filter(|g| g.len() > 1) {
        let date = |i: u32| match tree.mtime(i) {
            0 => u32::MAX,
            t => t,
        };
        let keep = g.iter().copied().min_by_key(|&i| (date(i), i));
        for &i in g {
            set(&mut all, i);
            if Some(i) != keep {
                set(&mut extra, i);
            }
        }
    }
    (all, extra)
}

/// Applique `f` à tout l'arbre (`now` : date de référence pour l'âge).
pub fn apply(tree: &Tree, f: &Filter, now: u32) -> Mask {
    apply_with(tree, f, now, None)
}

/// Comme `apply`, avec les doublons confirmés par empreinte s'ils sont connus.
pub fn apply_with(
    tree: &Tree,
    f: &Filter,
    now: u32,
    verified: Option<&crate::dupes::Verified>,
) -> Mask {
    let len = tree.len() as u32;
    let words = (len as usize).div_ceil(64).max(1);
    let mut m = Mask {
        inside: vec![0; words],
        holds: vec![0; words],
        files: vec![0; words],
        hits: Vec::new(),
        count: 0,
        total: 0,
        dups: f.dups,
        empty: f.empty,
        verified: f.dups && verified.is_some(),
    };
    // Le nom du nœud ou d'un dossier parent correspond.
    let mut name_in = vec![0u64; words];
    let (order, alive) = alive(tree);
    let (dup_all, dup_extra) = if f.dups {
        duplicates(tree, &alive, verified)
    } else {
        (Vec::new(), Vec::new())
    };
    // Un dossier illisible n'est pas vide pour autant.
    let mut denied = vec![0u64; if f.empty { words } else { 0 }];
    if f.empty {
        for &(n, _) in &tree.denied {
            if n < len {
                set(&mut denied, n);
            }
        }
    }
    let special = f.empty || f.dups;
    let no_names = f.names.is_empty();
    let mut found: Vec<(u64, u32)> = Vec::new();
    let mut hit = |m: &mut Mask, id: u32, size: u64| {
        m.count += 1;
        m.total += size;
        found.push((size, id));
    };
    for &i in &order {
        let p = tree.parent(i);
        let parent_in = p != NONE && get(&m.inside, p);
        let parent_name = p != NONE && get(&name_in, p);
        let own_name = !no_names && i != 0 && f.name_matches(tree.name(i));
        if own_name || parent_name {
            set(&mut name_in, i);
        }
        let kind = tree.kind(i);
        let size = tree.size(i);
        if size == 0 && !f.empty {
            continue;
        }
        let names_ok = no_names || own_name || parent_name;
        let is_hit = match kind {
            Kind::Dir if f.empty => {
                i != 0 && tree.files(i) == 0 && !get(&denied, i) && (no_names || own_name)
            }
            _ if f.empty => false,
            Kind::File if f.dups => {
                get(&dup_all, i) && names_ok && f.bounds_ok(size, tree.mtime(i), now)
            }
            _ if f.dups => false,
            // Un dossier n'est trouvé que par son propre nom.
            Kind::Dir => own_name && f.bounds_ok(size, tree.mtime(i), now),
            _ => names_ok && f.bounds_ok(size, tree.mtime(i), now),
        };
        if parent_in || is_hit {
            set(&mut m.inside, i);
        }
        // Doublons : l'original reste net sur la carte, mais seules les copies en trop
        // sont comptées et listées.
        if is_hit && !parent_in && (!f.dups || get(&dup_extra, i)) {
            hit(&mut m, i, size);
        }
        if kind == Kind::Dir && !special && !get(&m.inside, i) {
            let v = i | FILES_BIT;
            let vs = tree.size(v);
            let by_name = || {
                no_names
                    || parent_name
                    || tree.ext(v).is_some_and(|e| f.name_matches(&ext_name(&e)))
            };
            if vs > 0 && by_name() && f.bounds_ok(vs, tree.mtime(v), now) {
                set(&mut m.files, i);
                hit(&mut m, v, vs);
            }
        }
    }
    // Ce qui contient un élément trouvé reste net : de bas en haut.
    for &i in order.iter().skip(1).rev() {
        if get(&m.inside, i) || get(&m.files, i) || get(&m.holds, i) {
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
    ("node_modules", n_("Dépendances JavaScript (node_modules)")),
    ("__pycache__", n_("Caches Python (__pycache__)")),
    (".cache", n_("Caches (.cache)")),
    ("temp", n_("Fichiers temporaires (Temp)")),
    ("tmp", n_("Fichiers temporaires (tmp)")),
    ("windows.old", n_("Ancien Windows (Windows.old)")),
    ("$recycle.bin", n_("Corbeille ($Recycle.Bin)")),
    (".gradle", n_("Cache Gradle (.gradle)")),
    (".nuget", n_("Paquets NuGet (.nuget)")),
    ("npm-cache", n_("Cache npm (npm-cache)")),
    ("crashdumps", n_("Rapports de plantage (CrashDumps)")),
    ("cache", n_("Caches d'applications (Cache)")),
    ("code cache", n_("Caches de code (Code Cache)")),
    ("gpucache", n_("Caches GPU (GPUCache)")),
    ("downloads", n_("Téléchargements (Downloads)")),
];

/// Seuil d'affichage d'une piste.
const TIP_MIN: u64 = 64 * 1024 * 1024;

/// Pistes de ménage pour cet arbre, de la plus lourde à la plus légère.
pub fn tips(tree: &Tree, now: u32) -> Vec<Tip> {
    let words = tree.len().div_ceil(64).max(1);
    let mut covered = vec![0u64; words];
    let mut acc = [(0u64, 0u64); KNOWN.len()];
    for i in tree.order() {
        let p = tree.parent(i);
        if p != NONE && get(&covered, p) {
            set(&mut covered, i);
            continue;
        }
        if i == 0 || tree.kind(i) != Kind::Dir {
            continue;
        }
        // Noms connus en ASCII : comparaison sans copie en minuscules.
        let name = tree.name(i);
        if let Some(k) = KNOWN.iter().position(|(n, _)| name.eq_ignore_ascii_case(n)) {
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
        (n_("Fichiers de 1 Go et plus"), n_(">1Go")),
        (n_("Rien de modifié depuis 2 ans"), n_(">2ans")),
        (n_("Gros fichiers en double"), n_(":doublons")),
        (
            n_("Archives et images disque"),
            "*.iso|*.zip|*.7z|*.rar|*.msi|*.cab|*.img|*.vhd|*.vhdx",
        ),
    ] {
        if let Ok(f) = Filter::parse(text) {
            let m = apply(tree, &f, now);
            if m.total >= TIP_MIN {
                out.push(Tip {
                    label,
                    // Écrit dans la langue de l'interface (le filtre comprend les quatre).
                    filter: crate::i18n::tr(text).to_string(),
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
    fn tip_filters_parse_in_every_language() {
        use crate::i18n::{Lang, translate};
        for l in Lang::all() {
            for t in [">1Go", ">2ans", ":doublons"] {
                let text = translate(l, t);
                assert!(Filter::parse(text).is_ok(), "{}: {text:?}", l.code());
            }
        }
    }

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

    #[test]
    fn empty_folders_and_duplicates() {
        // R ─ vide ─ vide2          (aucun fichier : seul « vide » est listé)
        //   ├ a ─ x.iso (400, date 100)
        //   ├ b ─ X.ISO (400, date 50)   → original : le plus ancien
        //   ├ c ─ x.iso (300)            → autre taille : pas un doublon
        //   └ refus                      (illisible : pas vide pour autant)
        let mut b = Builder::new("R");
        let none = None::<(&str, u64, u64, u32)>;
        b.push_children(0, ["vide", "a", "b", "c", "refus"], none, Own::default());
        b.push_children(1, ["vide2"], none, Own::default());
        b.push_children(2, None::<&str>, [("x.iso", 400, 400, 100)], Own::default());
        b.push_children(3, None::<&str>, [("X.ISO", 400, 400, 50)], Own::default());
        b.push_children(4, None::<&str>, [("x.iso", 300, 300, 10)], Own::default());
        b.push_children(5, None::<&str>, none, Own::default());
        b.push_children(6, None::<&str>, none, Own::default());
        b.deny(5, 5);
        let t = b.finish(Method::Walk);
        let xa = t.find("R\\a\\x.iso").unwrap();
        let xb = t.find("R\\b\\x.iso").unwrap();
        let xc = t.find("R\\c\\x.iso").unwrap();

        let m = apply(&t, &Filter::parse(":vides").unwrap(), 200);
        assert_eq!((m.count, m.hits.clone()), (1, vec![1]));
        assert!(m.empty && m.lit(1) && m.lit(6) && !m.lit(5));

        let m = apply(&t, &Filter::parse(":doublons").unwrap(), 200);
        assert_eq!((m.count, m.total, m.hits.clone()), (1, 400, vec![xa]));
        assert!(m.dups && m.lit(xa) && m.lit(xb) && !m.lit(xc));
        assert!(!m.verified);
        // Confirmés par empreinte : seuls les groupes vérifiés comptent.
        let mut v = crate::dupes::Verified::default();
        v.group.extend([(xa, 0), (xb, 0)]);
        let m = apply_with(&t, &Filter::parse(":doublons").unwrap(), 200, Some(&v));
        assert_eq!((m.count, m.total, m.hits.clone()), (1, 400, vec![xa]));
        assert!(m.verified && m.lit(xa) && m.lit(xb) && !m.lit(xc));
        assert!(Filter::parse(":nimporte").is_err());
    }
}
