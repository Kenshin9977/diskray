//! Langues de l'interface.
//!
//! Le français est la langue source : la clé d'une traduction est le texte français lui-même
//! (`tr("Annuler")`), le code reste lisible. Les autres langues sont des fichiers gettext,
//! un par langue dans `locales` (`en.po`, `pt-BR.po`…), intégrés à l'exe par `build.rs` :
//! déposer un fichier suffit à ajouter une langue. Un texte sans traduction s'affiche en
//! anglais, puis en français. `trf` remplace les `{}` dans l'ordre par les valeurs données.
//!
//! Mettre à jour `locales/diskray.pot` et les `.po` après un changement de texte :
//! `cargo test --lib update_locales -- --ignored` (voir CONTRIBUTING.md).

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

mod po;

// `FILES` : (code, contenu) de chaque fichier `.po` du dossier `locales`.
include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// Langue de l'interface : indice dans `languages()` (0 = français, 1 = anglais).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Lang(u8);

struct Language {
    code: String,
    name: String,
    /// Nom de paramètres régionaux Windows (« pt-BR »), pour les messages du système.
    locale: String,
    decimal: char,
    thousands: char,
    texts: HashMap<String, String>,
}

fn languages() -> &'static [Language] {
    static L: OnceLock<Vec<Language>> = OnceLock::new();
    L.get_or_init(|| {
        let mut out = vec![Language {
            code: "fr".into(),
            name: "Français".into(),
            locale: "fr-FR".into(),
            decimal: ',',
            thousands: '\u{202f}',
            texts: HashMap::new(),
        }];
        let mut rest: Vec<Language> = FILES
            .iter()
            .map(|(code, text)| {
                let f = po::parse(text);
                let head = |k: &str| f.header.get(k).map(|v| v.trim().to_string());
                let sep = |k: &str, d: char| head(k).and_then(|v| po::char_of(&v)).unwrap_or(d);
                Language {
                    code: code.to_string(),
                    name: head("X-Language-Name").unwrap_or_else(|| code.to_string()),
                    locale: head("Language")
                        .unwrap_or_else(|| code.to_string())
                        .replace('_', "-"),
                    decimal: sep("X-Decimal-Separator", '.'),
                    thousands: sep("X-Thousands-Separator", ','),
                    texts: f
                        .entries
                        .into_iter()
                        .filter(|e| !e.fuzzy && !e.msgstr.is_empty())
                        .map(|e| (e.msgid, e.msgstr))
                        .collect(),
                }
            })
            .collect();
        // Anglais en second (c'est le repli), puis les autres par code.
        rest.sort_by_key(|l| (l.code != "en", l.code.clone()));
        assert!(
            rest.first().is_some_and(|l| l.code == "en"),
            "locales/en.po manquant"
        );
        out.extend(rest);
        out
    })
}

impl Lang {
    pub const FR: Lang = Lang(0);
    pub const EN: Lang = Lang(1);

    /// Toutes les langues, français et anglais en tête.
    pub fn all() -> impl Iterator<Item = Lang> {
        (0..languages().len() as u8).map(Lang)
    }
    fn info(self) -> &'static Language {
        &languages()[self.0 as usize]
    }
    pub fn native_name(self) -> &'static str {
        &self.info().name
    }
    pub fn code(self) -> &'static str {
        &self.info().code
    }
    pub fn from_code(s: &str) -> Option<Lang> {
        let s = match s.trim() {
            "zh" => "zh-Hans", // langue.txt écrit par diskray 0.2
            s => s,
        };
        Lang::all().find(|l| l.code().eq_ignore_ascii_case(s))
    }
    /// Identifiant de langue Windows (pour les messages d'erreur du système) ; 0 si inconnu.
    pub fn langid(self) -> u32 {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn LocaleNameToLCID(name: *const u16, flags: u32) -> u32;
        }
        let name: Vec<u16> = self.info().locale.encode_utf16().chain([0]).collect();
        // SAFETY: chaîne terminée par un zéro, vivante pendant l'appel.
        unsafe { LocaleNameToLCID(name.as_ptr(), 0) & 0xFFFF }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    Lang(LANG.load(Relaxed))
}

pub fn set_lang(l: Lang) {
    LANG.store(l.0, Relaxed);
}

/// Langue proposée pour un nom de langue Windows (« pt-PT », « zh-TW »…) : le nom exact,
/// sinon la même langue d'une autre région ; le chinois traditionnel ne prend pas le simplifié.
pub fn best_match(name: &str) -> Lang {
    let name = name.trim().replace('_', "-").to_ascii_lowercase();
    let primary = name.split('-').next().unwrap_or_default().to_string();
    let wanted = if primary == "zh" {
        let simplified = name.contains("hans") || name.ends_with("-cn") || name.ends_with("-sg");
        if simplified { "zh-hans" } else { "zh-hant" }.to_string()
    } else {
        name
    };
    let code = |l: &Lang| l.code().to_ascii_lowercase();
    Lang::all()
        .find(|l| code(l) == wanted)
        .or_else(|| {
            if primary == "zh" {
                return None;
            }
            Lang::all().find(|l| {
                let c = code(l);
                c == primary || c.starts_with(&format!("{primary}-"))
            })
        })
        .unwrap_or(Lang::EN)
}

/// Langue de l'interface Windows ; anglais si aucun fichier ne la couvre.
pub fn detect() -> Lang {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
        fn LCIDToLocaleName(lcid: u32, name: *mut u16, len: i32, flags: u32) -> i32;
    }
    let mut buf = [0u16; 85];
    // SAFETY: `buf` a LOCALE_NAME_MAX_LENGTH (85) caractères, longueur passée exacte ;
    // GetUserDefaultUILanguage n'a pas de précondition.
    let n = unsafe {
        LCIDToLocaleName(
            GetUserDefaultUILanguage() as u32,
            buf.as_mut_ptr(),
            buf.len() as i32,
            0,
        )
    };
    if n <= 1 {
        return Lang::EN;
    }
    best_match(&String::from_utf16_lossy(&buf[..n as usize - 1]))
}

fn settings_file() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("langue.txt"),
    )
}

/// Langue enregistrée par l'utilisateur, sinon celle de Windows.
pub fn load() -> Lang {
    settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| Lang::from_code(&s))
        .unwrap_or_else(detect)
}

pub fn save(l: Lang) {
    if let Some(f) = settings_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, l.code());
    }
}

/// Marque un texte traduit plus loin par `tr` (dans une liste, une constante) : la mise à
/// jour des fichiers de traduction le trouve ainsi.
pub const fn n_(fr: &'static str) -> &'static str {
    fr
}

/// Texte dans une langue donnée : sa traduction, sinon l'anglais, sinon le français.
pub fn translate(l: Lang, fr: &'static str) -> &'static str {
    if l == Lang::FR {
        return fr;
    }
    let all = languages();
    all[l.0 as usize]
        .texts
        .get(fr)
        .or_else(|| all[1].texts.get(fr))
        .map_or(fr, |s| s.as_str())
}

/// Texte traduit dans la langue courante.
pub fn tr(fr: &'static str) -> &'static str {
    translate(lang(), fr)
}

/// Comme `tr`, puis remplace chaque `{}` par la valeur suivante.
pub fn trf(fr: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut parts = tr(fr).split("{}");
    if let Some(p) = parts.next() {
        out.push_str(p);
    }
    for p in parts {
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        out.push_str(p);
    }
    out
}

/// Nombre décimal avec le séparateur de la langue (« 3,5 » ou « 3.5 »).
pub fn fnum(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    match lang().info().decimal {
        '.' => s,
        c => s.replace('.', &c.to_string()),
    }
}

/// Taille lisible : « 3,5 Go », « 512 Ko » (« 3.5 GB » en anglais).
pub fn fmt_size(b: u64) -> String {
    // Les cinq unités se traduisent d'un bloc, séparées par des espaces.
    let mut units = tr("o Ko Mo Go To").split(' ');
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    let unit = units.nth(i).unwrap_or("");
    format!("{} {unit}", fnum(v, if i < 2 { 0 } else { 1 }))
}

/// Nombre entier avec le séparateur de milliers de la langue.
pub fn fmt_count(n: u64) -> String {
    let sep = lang().info().thousands;
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests;
