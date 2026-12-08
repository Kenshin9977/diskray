//! Couleurs de la carte, des anneaux, des bandes et des icônes : une teinte par
//! branche de premier niveau, ou une couleur selon l'âge.

use diskray::compare::{Before, Delta};
use diskray::filter::Mask;
use diskray::i18n::{fnum, tr, trf};
use diskray::tree::{Kind, NONE, Tree};
use eframe::egui::Color32;
use std::collections::HashMap;

/// Huit teintes de même intensité, attribuées aux branches par ordre de taille.
/// Pas de rouge face au vert : lisible par les daltoniens.
const HUES: [f32; 8] = [214.0, 160.0, 34.0, 272.0, 338.0, 22.0, 192.0, 58.0];

/// Rang (par taille) de chaque enfant direct d'un dossier : sert à choisir sa teinte.
pub type Ranks = HashMap<u32, usize>;

pub fn ranks(tree: &Tree, anchor: u32) -> Ranks {
    tree.kids(anchor)
        .into_iter()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect()
}

/// Ce que dit la couleur.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum ColorBy {
    /// Une teinte par dossier du premier niveau.
    #[default]
    Folder,
    /// Date de dernière modification : récent en gris, ancien en ambre vif.
    Age,
    /// Écart avec une analyse précédente : hausse en orange, baisse en bleu, nouveau en violet.
    Change,
}

fn hash(s: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for b in s.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(16_777_619);
    }
    h
}

/// Petit écart de clarté propre à chaque nom, pour distinguer des voisins.
fn jitter(tree: &Tree, n: u32) -> f32 {
    (hash(tree.name(n)) % 11) as f32 - 5.0
}

/// Teinte de la branche de premier niveau sous `anchor` qui contient `n`.
fn hue(tree: &Tree, n: u32, anchor: u32, pal: &Ranks) -> f32 {
    let mut top = n;
    while tree.parent(top) != anchor && tree.parent(top) != NONE {
        top = tree.parent(top);
    }
    let rank = pal
        .get(&top)
        .copied()
        .unwrap_or(hash(tree.name(top)) as usize);
    HUES[rank % HUES.len()]
}

/// Teinte (degrés), saturation et clarté (0..100) vers RVB 0..1.
pub fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let (s, l) = (s / 100.0, l / 100.0);
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

pub fn color32([r, g, b]: [f32; 3]) -> Color32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(c(r), c(g), c(b))
}

/// Clarté perçue (0..1) : texte noir au-dessus de 0,55, blanc en dessous.
pub fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Couleur des icônes de l'arborescence.
pub fn base_color(tree: &Tree, n: u32, anchor: u32, pal: &Ranks) -> [f32; 3] {
    let h = hue(tree, n, anchor, pal);
    match tree.kind(n) {
        Kind::Dir => hsl(h, 44.0, 58.0),
        Kind::Files => hsl(h, 18.0, 56.0),
        Kind::File => hsl(h, 58.0, 64.0),
    }
}

/// Âge vers l'ambre : gris sous trois semaines, ambre vif au-delà de cinq ans.
fn age_color(mtime: u32, now: u32) -> [f32; 3] {
    if mtime == 0 {
        return [0.42, 0.44, 0.47];
    }
    let days = (now.saturating_sub(mtime) as f32 / 86_400.0).max(1.0);
    let t = ((days / 20.0).ln() / (1800.0f32 / 20.0).ln()).clamp(0.0, 1.0);
    hsl(36.0, 12.0 + 78.0 * t, 30.0 + 30.0 * t)
}

/// Dégradé de la légende « Par âge », du plus récent au plus ancien.
pub fn age_ramp() -> [Color32; 4] {
    let now = 1_000_000_000;
    [20.0, 120.0, 500.0, 1800.0].map(|d: f32| color32(age_color(now - (d * 86_400.0) as u32, now)))
}

/// Évolution : gris si stable, orange si en hausse, bleu si en baisse (plus vif selon le
/// rapport), violet si nouveau.
fn change_color(cur: u64, before: Before) -> [f32; 3] {
    match before {
        Before::Unknown => [0.30, 0.31, 0.33],
        Before::New => hsl(285.0, 50.0, 56.0),
        Before::Size(b) if b == cur => [0.27, 0.28, 0.30],
        Before::Size(b) => {
            let (hi, lo) = (cur.max(b) as f32, cur.min(b).max(1) as f32);
            // Un écart de 2 % à peine teinté, × 8 et plus au maximum.
            let t = ((hi / lo).log2() / 3.0).clamp(0.0, 1.0).sqrt().max(0.15);
            if cur > b {
                hsl(26.0, 25.0 + 65.0 * t, 32.0 + 24.0 * t)
            } else {
                hsl(208.0, 25.0 + 55.0 * t, 32.0 + 22.0 * t)
            }
        }
    }
}

/// Légende « Évolution » : baisse forte, baisse, stable, hausse, hausse forte, nouveau.
pub fn change_ramp() -> [Color32; 6] {
    [
        change_color(1, Before::Size(8)),
        change_color(10, Before::Size(13)),
        change_color(5, Before::Size(5)),
        change_color(13, Before::Size(10)),
        change_color(8, Before::Size(1)),
        change_color(1, Before::New),
    ]
    .map(color32)
}

/// « 3 mois » : âge lisible d'une date de modification.
pub fn age_text(mtime: u32) -> Option<String> {
    if mtime == 0 {
        return None;
    }
    let days = now().saturating_sub(mtime) / 86_400;
    Some(match days {
        0 => tr("moins d'un jour").to_string(),
        1..=59 => trf("{} jours", &[&days]),
        60..=729 => trf("{} mois", &[&(days / 30)]),
        _ => trf("{} ans", &[&fnum(f64::from(days) / 365.25, 1)]),
    })
}

pub fn now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs().min(u64::from(u32::MAX)) as u32)
}

pub use crate::treemap::Paint;

/// Couleur effacée par le filtre : un reste de teinte sur fond sombre.
fn fade(c: [f32; 3]) -> [f32; 3] {
    let g = [0.13, 0.135, 0.145];
    [0, 1, 2].map(|i| g[i] + (c[i] - g[i]) * 0.16)
}

/// Choix des couleurs pour un dossier affiché.
pub struct Colorer<'a> {
    tree: &'a Tree,
    /// Filtre : ce qui n'est pas trouvé s'efface.
    mask: Option<&'a Mask>,
    anchor: u32,
    pal: Ranks,
    by: ColorBy,
    now: u32,
    delta: Option<&'a Delta>,
}

impl<'a> Colorer<'a> {
    pub fn new(tree: &'a Tree, anchor: u32, by: ColorBy) -> Self {
        Colorer {
            tree,
            mask: None,
            anchor,
            pal: ranks(tree, anchor),
            by,
            now: now(),
            delta: None,
        }
    }

    pub fn with_delta(mut self, delta: Option<&'a Delta>) -> Self {
        self.delta = delta;
        self
    }

    pub fn with_mask(mut self, mask: Option<&'a Mask>) -> Self {
        self.mask = mask;
        self
    }

    fn faded(&self, n: u32) -> bool {
        self.mask.is_some_and(|m| !m.lit(n))
    }

    pub fn paint(&self, n: u32) -> Paint {
        let p = self.paint_raw(n);
        if self.faded(n) {
            Paint {
                fill: fade(p.fill),
                bg: fade(p.bg),
                head: fade(p.head),
                hatch: p.hatch,
            }
        } else {
            p
        }
    }

    fn paint_raw(&self, n: u32) -> Paint {
        let t = self.tree;
        let j = jitter(t, n);
        let kind = t.kind(n);
        match self.by {
            ColorBy::Folder => {
                let h = hue(t, n, self.anchor, &self.pal);
                let fill = match kind {
                    Kind::File => hsl(h, 44.0, 52.0 + j),
                    Kind::Files => hsl(h, 26.0, 36.0),
                    Kind::Dir => hsl(h, 34.0, 42.0 + j),
                };
                Paint {
                    fill,
                    bg: hsl(h, 22.0, 15.0),
                    head: hsl(h, 34.0, 27.0),
                    hatch: kind == Kind::Files,
                }
            }
            ColorBy::Age => {
                let base = age_color(t.mtime(n), self.now);
                let k = if kind == Kind::Files {
                    0.7
                } else {
                    1.0 + j * 0.008
                };
                Paint {
                    fill: base.map(|v| v * k),
                    bg: [0.14, 0.15, 0.17],
                    head: [0.20, 0.22, 0.24],
                    hatch: kind == Kind::Files,
                }
            }
            ColorBy::Change => {
                let before = self.delta.map_or(Before::Unknown, |d| d.before(n));
                let base = change_color(t.size(n), before);
                let k = if kind == Kind::Files {
                    0.75
                } else {
                    1.0 + j * 0.008
                };
                Paint {
                    fill: base.map(|v| v * k),
                    bg: [0.14, 0.15, 0.17],
                    head: [0.20, 0.22, 0.24],
                    hatch: kind == Kind::Files,
                }
            }
        }
    }

    /// Couleur d'un segment des anneaux ou des bandes, plus clair en profondeur.
    pub fn ring(&self, n: u32, depth: u32) -> [f32; 3] {
        let c = self.ring_raw(n, depth);
        if self.faded(n) { fade(c) } else { c }
    }

    fn ring_raw(&self, n: u32, depth: u32) -> [f32; 3] {
        let t = self.tree;
        let d = depth.min(5) as f32;
        match self.by {
            ColorBy::Folder => {
                let h = hue(t, n, self.anchor, &self.pal);
                if t.kind(n) == Kind::Files {
                    hsl(h, 20.0, 30.0 + d * 5.0)
                } else {
                    hsl(h, 46.0, 32.0 + d * 7.0 + jitter(t, n))
                }
            }
            ColorBy::Age | ColorBy::Change => self.paint_raw(n).fill,
        }
    }
}
