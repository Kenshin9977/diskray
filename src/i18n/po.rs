//! Lecture et écriture du format gettext (`.po`), le sous-ensemble dont diskray a besoin :
//! msgid, msgstr, drapeau fuzzy, en-tête. Pas de pluriels (les textes ont « 1 … » à part).

use std::collections::HashMap;

pub struct Entry {
    pub msgid: String,
    pub msgstr: String,
    /// Traduction à revoir (`#, fuzzy`) : ignorée à l'affichage.
    pub fuzzy: bool,
}

pub struct File {
    /// Champs de l'en-tête (`Language`, `X-Language-Name`…).
    pub header: HashMap<String, String>,
    /// En-tête tel qu'écrit (le msgstr de l'entrée vide), pour le réécrire à l'identique.
    pub header_text: String,
    pub entries: Vec<Entry>,
}

/// Texte entre guillemets d'une ligne `"…"`, échappements décodés.
fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').unwrap_or(s);
    let s = s.strip_suffix('"').unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(e) => out.push(e),
            None => {}
        }
    }
    out
}

#[cfg(test)]
pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Séparateur écrit tel quel (« , ») ou en point de code (« U+202F », pour les espaces).
pub fn char_of(v: &str) -> Option<char> {
    if let Some(hex) = v.strip_prefix("U+").or_else(|| v.strip_prefix("u+")) {
        return char::from_u32(u32::from_str_radix(hex, 16).ok()?);
    }
    let mut c = v.chars();
    let first = c.next()?;
    c.next().is_none().then_some(first)
}

pub fn parse(text: &str) -> File {
    #[derive(PartialEq)]
    enum Part {
        None,
        Id,
        Str,
        Other,
    }
    let mut file = File {
        header: HashMap::new(),
        header_text: String::new(),
        entries: Vec::new(),
    };
    let (mut id, mut st, mut fuzzy, mut seen) = (String::new(), String::new(), false, false);
    let mut part = Part::None;
    let mut flush = |id: &mut String, st: &mut String, fuzzy: &mut bool, seen: &mut bool| {
        if *seen {
            if id.is_empty() {
                file.header_text = std::mem::take(st);
                for line in file.header_text.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        file.header
                            .insert(k.trim().to_string(), v.trim().to_string());
                    }
                }
            } else {
                file.entries.push(Entry {
                    msgid: std::mem::take(id),
                    msgstr: std::mem::take(st),
                    fuzzy: *fuzzy,
                });
            }
        }
        id.clear();
        st.clear();
        *fuzzy = false;
        *seen = false;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("#,") {
            if seen {
                flush(&mut id, &mut st, &mut fuzzy, &mut seen);
            }
            fuzzy |= line.contains("fuzzy");
        } else if line.starts_with('#') || line.is_empty() {
            // commentaire, entrée obsolète (#~) ou séparation
        } else if let Some(rest) = line.strip_prefix("msgid ") {
            if seen {
                flush(&mut id, &mut st, &mut fuzzy, &mut seen);
            }
            seen = true;
            id = unquote(rest);
            part = Part::Id;
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            st = unquote(rest);
            part = Part::Str;
        } else if ["msgstr[", "msgid_plural", "msgctxt"]
            .iter()
            .any(|p| line.starts_with(p))
        {
            part = Part::Other;
        } else if line.starts_with('"') {
            match part {
                Part::Id => id.push_str(&unquote(line)),
                Part::Str => st.push_str(&unquote(line)),
                _ => {}
            }
        }
    }
    flush(&mut id, &mut st, &mut fuzzy, &mut seen);
    file
}

/// Fichier `.po` (ou `.pot` si `entries` n'a que des msgstr vides) : en-tête, puis une entrée
/// par texte, avec en commentaire les fichiers sources où il apparaît. Sert à la mise à jour
/// des fichiers de traduction (un test lancé à la main), pas à l'application.
#[cfg(test)]
pub fn write(header_text: &str, entries: &[(&str, &str, bool, &[String])]) -> String {
    let mut out = String::from("msgid \"\"\nmsgstr \"\"\n");
    for line in header_text.lines() {
        out.push_str(&quote(&format!("{line}\n")));
        out.push('\n');
    }
    for (id, st, fuzzy, refs) in entries {
        out.push('\n');
        if !refs.is_empty() {
            out.push_str(&format!("#: {}\n", refs.join(" ")));
        }
        if *fuzzy {
            out.push_str("#, fuzzy\n");
        }
        out.push_str(&format!("msgid {}\nmsgstr {}\n", quote(id), quote(st)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = "msgid \"\"\nmsgstr \"\"\n\"Language: pt_BR\\n\"\n\"X-Thousands-Separator: U+00A0\\n\"\n\n\
                    #: src/app.rs\nmsgid \"a \\\"b\\\"\\n\"\n\"c\"\nmsgstr \"x\"\n\n\
                    #, fuzzy\nmsgid \"d\"\nmsgstr \"y\"\n\nmsgid \"e\"\nmsgstr \"\"\n";
        let f = parse(text);
        assert_eq!(f.header["Language"], "pt_BR");
        assert_eq!(char_of(&f.header["X-Thousands-Separator"]), Some('\u{a0}'));
        assert_eq!(f.entries.len(), 3);
        assert_eq!(f.entries[0].msgid, "a \"b\"\nc");
        assert!(!f.entries[0].fuzzy && f.entries[1].fuzzy && !f.entries[2].fuzzy);
        let refs = vec!["src/app.rs".to_string()];
        let back = write(
            &f.header_text,
            &[(f.entries[0].msgid.as_str(), "x", false, &refs)],
        );
        let g = parse(&back);
        assert_eq!(g.header_text, f.header_text);
        assert_eq!(g.entries[0].msgid, "a \"b\"\nc");
    }
}
