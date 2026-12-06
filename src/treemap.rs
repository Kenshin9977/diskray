//! Disposition « squarified » (Bruls, Huizing, van Wijk) et rendu « cushion »
//! discret (van Wijk & van de Wetering) dans une image, indépendants d'egui.

use diskray::tree::{NONE, Tree};

#[derive(Clone, Copy, Debug)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

pub struct Item {
    pub node: u32,
    pub r: R,
    /// Hauteur réservée à l'en-tête (nom du dossier), 0 si aucun.
    pub head: f32,
    /// Coefficients du coussin : s1x, s2x, s1y, s2y.
    pub cushion: [f32; 4],
    /// Ses enfants sont dessinés dedans (dossier ouvert) : fond et en-tête unis.
    pub open: bool,
    /// Dernier dossier fusionné dans l'en-tête (« A › B › C »), NONE si aucun.
    pub chain: u32,
    /// Indice (dans la disposition) de sa branche de premier niveau.
    pub branch: usize,
}

/// Un enfant qui pèse au moins cette part de son parent est fusionné dans l'en-tête
/// du parent au lieu d'ajouter le sien (Program Files (x86) › Steam › steamapps).
const DOMINANT: f64 = 0.9;

pub const PAD: f32 = 2.0;
pub const HEAD: f32 = 17.0;
/// Plafond de rectangles : garde l'affichage fluide.
pub const MAX_ITEMS: usize = 80_000;
const CUSHION_H: f32 = 0.42;
const CUSHION_F: f32 = 0.78;

pub fn layout(tree: &Tree, root: u32, area: R, out: &mut Vec<Item>) {
    out.clear();
    place_children(
        tree,
        &tree.view_kids(root),
        area,
        [0.0; 4],
        CUSHION_H,
        None,
        None,
        out,
    );
}

fn ridge(c: &mut [f32; 4], i: usize, a: f32, b: f32, h: f32) {
    let d = (b - a).max(0.5);
    c[i] += 4.0 * h * (b + a) / d;
    c[i + 1] -= 4.0 * h / d;
}

/// `ids` : enfants (non vides, triés) du dossier qui occupe `area`.
/// `header` : élément dont l'en-tête montre ce dossier (peut absorber un enfant dominant).
/// `branch` : branche de premier niveau (None au premier niveau).
#[allow(clippy::too_many_arguments)]
fn place_children(
    tree: &Tree,
    ids: &[u32],
    area: R,
    cush: [f32; 4],
    h: f32,
    header: Option<usize>,
    branch: Option<usize>,
    out: &mut Vec<Item>,
) {
    if area.w < 2.0 || area.h < 2.0 || ids.is_empty() {
        return;
    }
    let mut placed = Vec::new();
    squarify(tree, ids, area, &mut placed);
    for (n, r) in placed {
        if out.len() >= MAX_ITEMS {
            return;
        }
        if r.w < 1.0 || r.h < 1.0 {
            continue;
        }
        let mut c = cush;
        ridge(&mut c, 0, r.x, r.x + r.w, h);
        ridge(&mut c, 2, r.y, r.y + r.h, h);
        let kids = tree.kids(n);
        let me = out.len();
        let parent_size = tree.size(tree.parent(n)) as f64;
        let absorbed =
            header.filter(|_| !kids.is_empty() && tree.size(n) as f64 >= DOMINANT * parent_size);
        if let Some(hd) = absorbed {
            out[hd].chain = n;
        }
        let head = if !kids.is_empty() && absorbed.is_none() && r.w > 48.0 && r.h > HEAD + 14.0 {
            HEAD
        } else {
            0.0
        };
        let branch_ix = branch.unwrap_or(me);
        out.push(Item {
            node: n,
            r,
            head,
            cushion: c,
            open: false,
            chain: NONE,
            branch: branch_ix,
        });
        if !kids.is_empty() && r.w > 2.0 * PAD + 3.0 && r.h > 2.0 * PAD + head + 3.0 {
            let inner = R {
                x: r.x + PAD,
                y: r.y + PAD + head,
                w: r.w - 2.0 * PAD,
                h: r.h - 2.0 * PAD - head,
            };
            let next_header = absorbed.or((head > 0.0).then_some(me));
            place_children(
                tree,
                &kids,
                inner,
                c,
                h * CUSHION_F,
                next_header,
                Some(branch_ix),
                out,
            );
            out[me].open = out.len() > me + 1;
        }
    }
}

/// `ids` : enfants non vides triés par taille décroissante.
fn squarify(tree: &Tree, ids: &[u32], area: R, out: &mut Vec<(u32, R)>) {
    let sizes: Vec<f64> = ids.iter().map(|&k| tree.size(k) as f64).collect();
    let total: f64 = sizes.iter().sum();
    if total <= 0.0 {
        return;
    }
    let (mut x, mut y, mut w, mut h) = (area.x as f64, area.y as f64, area.w as f64, area.h as f64);
    let scale = (w * h) / total;
    let mut i = 0;
    while i < ids.len() {
        let short = w.min(h);
        if short <= 0.5 || sizes[i] * scale < 0.5 {
            break;
        }
        let (mut j, mut sum, mut mn, mut mx, mut worst) = (i, 0.0f64, f64::MAX, 0.0f64, f64::MAX);
        let s2 = short * short;
        while j < ids.len() {
            let a = sizes[j] * scale;
            let ns = sum + a;
            let nmn = mn.min(a);
            let nmx = mx.max(a);
            let nw = (s2 * nmx / (ns * ns)).max((ns * ns) / (s2 * nmn));
            if j > i && nw > worst {
                break;
            }
            sum = ns;
            mn = nmn;
            mx = nmx;
            worst = nw;
            j += 1;
        }
        let thick = sum / short;
        let mut off = 0.0;
        for (o, &k) in ids[i..j].iter().enumerate() {
            let len = sizes[i + o] * scale / thick;
            let r = if w >= h {
                R {
                    x: x as f32,
                    y: (y + off) as f32,
                    w: thick as f32,
                    h: len as f32,
                }
            } else {
                R {
                    x: (x + off) as f32,
                    y: y as f32,
                    w: len as f32,
                    h: thick as f32,
                }
            };
            out.push((k, r));
            off += len;
        }
        if w >= h {
            x += thick;
            w -= thick;
        } else {
            y += thick;
            h -= thick;
        }
        i = j;
    }
}

/// Rendu dans un tampon RGBA (pixels physiques) : dossiers ouverts en aplat
/// (fond et en-tête), feuilles en coussin discret séparées d'un pixel, petits
/// fichiers hachurés. `paints[i]` : couleurs (0..1) de `items[i]`.
pub fn render(
    items: &[Item],
    paints: &[Paint],
    origin: (f32, f32),
    size_px: [usize; 2],
    ppp: f32,
) -> Vec<[u8; 4]> {
    let [w, h] = size_px;
    let mut buf = vec![[0x1b, 0x1b, 0x1b, 255]; w * h];
    // Lumière venant du haut à gauche.
    let (lx, ly, lz) = {
        let (x, y, z) = (-1.0f32, -2.0, 10.0);
        let n = (x * x + y * y + z * z).sqrt();
        (x / n, y / n, z / n)
    };
    // Relief atténué : la lumière ne fait varier la couleur que de ±15 % environ.
    const AMBIENT: f32 = 0.76;
    const DIFFUSE: f32 = 0.30;
    let gap = ppp.round().max(1.0) as usize;
    let hatch_step = (6.0 * ppp).round().max(4.0) as usize;
    let hatch_w = (1.5 * ppp).round().max(1.0) as usize;
    let px = |c: [f32; 3], k: f32| {
        let f = |v: f32| ((v * k).clamp(0.0, 1.0) * 255.0) as u8;
        [f(c[0]), f(c[1]), f(c[2]), 255]
    };
    for (it, pt) in items.iter().zip(paints) {
        let x0 = (((it.r.x - origin.0) * ppp).round().max(0.0)) as usize;
        let y0 = (((it.r.y - origin.1) * ppp).round().max(0.0)) as usize;
        let x1 = ((((it.r.x + it.r.w) - origin.0) * ppp).round() as usize).min(w);
        let y1 = ((((it.r.y + it.r.h) - origin.1) * ppp).round() as usize).min(h);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        if it.open {
            let head_end = y0 + (it.head * ppp).round() as usize;
            let (bg, head) = (px(pt.bg, 1.0), px(pt.head, 1.0));
            for py in y0..y1 {
                buf[py * w + x0..py * w + x1].fill(if py < head_end { head } else { bg });
            }
            continue;
        }
        // Un pixel de vide en haut et à gauche, si le bloc est assez grand.
        let xa = if x1 - x0 > 3 * gap { x0 + gap } else { x0 };
        let ya = if y1 - y0 > 3 * gap { y0 + gap } else { y0 };
        let [s1x, s2x, s1y, s2y] = it.cushion;
        for py in ya..y1 {
            let y = origin.1 + (py as f32 + 0.5) / ppp;
            let ny = -(2.0 * s2y * y + s1y);
            let row = &mut buf[py * w..py * w + w];
            for (pxi, out) in row.iter_mut().enumerate().take(x1).skip(xa) {
                let x = origin.0 + (pxi as f32 + 0.5) / ppp;
                let nx = -(2.0 * s2x * x + s1x);
                let cos = (nx * lx + ny * ly + lz) / (nx * nx + ny * ny + 1.0).sqrt();
                let mut i = AMBIENT + DIFFUSE * cos.max(0.0);
                if pt.hatch && (pxi + py) % hatch_step < hatch_w {
                    i *= 0.72;
                }
                *out = px(pt.fill, i);
            }
        }
    }
    buf
}

/// Couleurs d'un bloc (0..1).
pub struct Paint {
    /// Feuille (fichier, petits fichiers, dossier trop petit pour être ouvert).
    pub fill: [f32; 3],
    /// Fond d'un dossier ouvert, visible entre ses enfants.
    pub bg: [f32; 3],
    /// Bandeau de nom d'un dossier ouvert.
    pub head: [f32; 3],
    /// « [fichiers] » : hachuré.
    pub hatch: bool,
}
