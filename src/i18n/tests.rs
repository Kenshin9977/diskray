use super::*;
use std::path::{Path, PathBuf};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn trf_and_numbers() {
    // `translate` et les tables directement : d'autres tests changent la langue en parallèle.
    assert_eq!(
        translate(Lang::EN, "Supprimé : {} ({} libérés)"),
        "Deleted: {} ({} freed)"
    );
    assert_eq!(
        translate(Lang::EN, "texte sans traduction"),
        "texte sans traduction"
    );
    assert_eq!(translate(Lang::FR, "Annuler"), "Annuler");
    let de = Lang::from_code("de").unwrap();
    assert_eq!(de.info().decimal, ',');
    assert_eq!(Lang::from_code("zh"), Lang::from_code("zh-Hans"));
    assert_eq!(translate(de, "o Ko Mo Go To"), "B KB MB GB TB");
}

#[test]
fn windows_language_names() {
    let code = |n: &str| best_match(n).code();
    assert_eq!(code("fr-CA"), "fr");
    assert_eq!(code("de-AT"), "de");
    assert_eq!(code("zh-CN"), "zh-Hans");
    assert_eq!(code("zh-SG"), "zh-Hans");
    // Pas de chinois traditionnel : anglais plutôt que des caractères simplifiés.
    assert_eq!(code("zh-TW"), "en");
    assert_eq!(code("xx-YY"), "en");
    if Lang::from_code("pt-BR").is_some() {
        assert_eq!(code("pt-PT"), "pt-BR");
    }
}

/// Littéraux passés à `tr("…")`, `trf("…", …)` ou `n_("…")` dans un source, décodés comme
/// Rust le ferait.
fn keys_in(src: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for pat in ["tr(", "trf(", "n_("] {
        for (i, _) in src.match_indices(pat) {
            let before = src[..i].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            // Le texte peut commencer à la ligne suivante (cargo fmt).
            let Some(rest) = src[i + pat.len()..].trim_start().strip_prefix('"') else {
                continue;
            };
            let mut key = String::new();
            let mut chars = rest.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => key.push('\n'),
                        Some(e) => key.push(e),
                        None => {}
                    },
                    c => key.push(c),
                }
            }
            found.push((i, key));
        }
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

/// Textes à traduire, dans l'ordre où ils apparaissent, avec les fichiers qui les utilisent.
fn source_keys() -> Vec<(String, Vec<String>)> {
    fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && p.file_name().is_some_and(|n| n != "tests.rs")
            {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    rs_files(&root().join("src"), &mut files);
    files.sort();
    let mut keys: Vec<(String, Vec<String>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for f in files {
        let rel = f
            .strip_prefix(root())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&f).unwrap().replace("\r\n", "\n");
        // Les tests utilisent exprès des textes sans traduction.
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for k in keys_in(code) {
            let i = *at.entry(k.clone()).or_insert_with(|| {
                keys.push((k, Vec::new()));
                keys.len() - 1
            });
            if !keys[i].1.contains(&rel) {
                keys[i].1.push(rel.clone());
            }
        }
    }
    keys
}

#[test]
fn keys_in_reads_rust_literals() {
    assert_eq!(
        keys_in(
            r#"x.tr("a\"b\\c\n") ctr("no") trf("d {}", &[&1]) tr(x) tr(
                "e") n_("f")"#
        ),
        ["a\"b\\c\n", "d {}", "e", "f"]
    );
}

#[test]
fn english_is_complete_and_locales_are_up_to_date() {
    let keys = source_keys();
    assert!(keys.len() > 300);
    let pot = po::parse(&std::fs::read_to_string(root().join("locales/diskray.pot")).unwrap());
    let pot_ids: Vec<&str> = pot.entries.iter().map(|e| e.msgid.as_str()).collect();
    let src_ids: Vec<&str> = keys.iter().map(|k| k.0.as_str()).collect();
    assert!(
        pot_ids == src_ids,
        "locales/diskray.pot n'est plus à jour : cargo test --lib update_locales -- --ignored"
    );
    let missing: Vec<&str> = src_ids
        .iter()
        .copied()
        .filter(|k| !languages()[1].texts.contains_key(*k))
        .collect();
    assert!(
        missing.is_empty(),
        "sans traduction anglaise (locales/en.po) :\n{}",
        missing.join("\n")
    );
}

/// Une traduction garde autant de `{}` que le texte français, sinon une valeur se perd.
#[test]
fn placeholders_are_kept() {
    let mut bad = Vec::new();
    for (code, text) in FILES {
        for e in po::parse(text).entries {
            if !e.msgstr.is_empty()
                && e.msgstr.matches("{}").count() != e.msgid.matches("{}").count()
            {
                bad.push(format!("{code}: {:?} => {:?}", e.msgid, e.msgstr));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "nombre de {{}} différent :\n{}",
        bad.join("\n")
    );
}

const POT_HEADER: &str = "Project-Id-Version: diskray
Report-Msgid-Bugs-To: https://github.com/Kenshin9977/diskray/issues
MIME-Version: 1.0
Content-Type: text/plain; charset=UTF-8
Content-Transfer-Encoding: 8bit
X-Source-Language: fr
";

/// Outil, pas un test : réécrit `locales/diskray.pot` d'après le code, et chaque `.po` dans le
/// même ordre (traductions gardées, textes nouveaux vides, textes disparus retirés).
/// `DISKRAY_NEW_LANG=pt-BR` crée en plus `locales/pt-BR.po`.
/// `cargo test --lib update_locales -- --ignored --nocapture`
#[test]
#[ignore]
fn update_locales() {
    let dir = root().join("locales");
    let keys = source_keys();
    let pot: Vec<(&str, &str, bool, &[String])> = keys
        .iter()
        .map(|(k, refs)| (k.as_str(), "", false, refs.as_slice()))
        .collect();
    std::fs::write(dir.join("diskray.pot"), po::write(POT_HEADER, &pot)).unwrap();
    if let Ok(code) = std::env::var("DISKRAY_NEW_LANG") {
        let p = dir.join(format!("{code}.po"));
        if !p.exists() {
            let header = format!(
                "{POT_HEADER}Language: {}\nX-Language-Name: {code}\nX-Decimal-Separator: .\nX-Thousands-Separator: ,\n",
                code.replace('-', "_")
            );
            std::fs::write(&p, po::write(&header, &[])).unwrap();
        }
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "po"))
        .collect();
    files.sort();
    for p in files {
        let old = po::parse(&std::fs::read_to_string(&p).unwrap());
        let by_id: HashMap<&str, &po::Entry> =
            old.entries.iter().map(|e| (e.msgid.as_str(), e)).collect();
        let entries: Vec<(&str, &str, bool, &[String])> = keys
            .iter()
            .map(|(k, refs)| match by_id.get(k.as_str()) {
                Some(e) => (k.as_str(), e.msgstr.as_str(), e.fuzzy, refs.as_slice()),
                None => (k.as_str(), "", false, refs.as_slice()),
            })
            .collect();
        let done = entries.iter().filter(|e| !e.1.is_empty() && !e.2).count();
        let gone = old
            .entries
            .iter()
            .filter(|e| !keys.iter().any(|k| k.0 == e.msgid))
            .count();
        std::fs::write(&p, po::write(&old.header_text, &entries)).unwrap();
        println!(
            "{}: {done}/{} traduits ({} %), {gone} retirés",
            p.file_name().unwrap().to_string_lossy(),
            keys.len(),
            done * 100 / keys.len()
        );
    }
}
