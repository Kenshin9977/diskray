//! Deux autres vues du même dossier : anneaux (un anneau par niveau autour du
//! dossier affiché, comme DaisyDisk ou Filelight) et bandes (une rangée par niveau).

use super::map_view::{Decor, flash_stroke, interact, text_fit};
use super::menu::Action;
use super::palette::{ColorBy, Colorer, color32, luminance};
use super::style::{ACCENT, semibold};
use diskray::i18n::{fmt_size, tr};
use diskray::tree::{NONE, Tree};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Vec2, epaint::TextShape,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Mode {
    /// Rectangles imbriqués (treemap).
    #[default]
    Map,
    Rings,
    Bands,
}

/// Anneaux : nombre de niveaux autour du centre.
const RINGS: u32 = 4;
/// Bandes : nombre de rangées sous la barre du dossier affiché.
const ROWS: u32 = 6;
/// Bandes : hauteur de la barre du dossier affiché.
const TOP: f32 = 28.0;
const BG: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1b);

#[derive(Clone, Copy)]
enum Geom {
    /// Secteur : rayons intérieur et extérieur, angles.
    Arc {
        ri: f32,
        ro: f32,
        a0: f32,
        a1: f32,
    },
    Rect(Rect),
}

struct Seg {
    node: u32,
    geom: Geom,
    color: [f32; 3],
}

type Key = (u32, i32, i32, i32, i32, Mode, ColorBy, u64);

#[derive(Default)]
pub struct PartView {
    segs: Vec<Seg>,
    mesh: Arc<Mesh>,
    key: Option<Key>,
    /// Élément sous la souris à la dernière image.
    pub hovered: Option<u32>,
}

/// Angle de `p` autour de `c`, de -π/2 (haut) à 3π/2, dans le sens des aiguilles.
fn angle(c: Pos2, p: Pos2) -> f32 {
    let a = (p.y - c.y).atan2(p.x - c.x);
    if a < -FRAC_PI_2 { a + TAU } else { a }
}

fn arc_points(c: Pos2, r: f32, a0: f32, a1: f32) -> impl Iterator<Item = Pos2> {
    let steps = (((a1 - a0) * r / 4.0).ceil() as usize).clamp(1, 256);
    (0..=steps).map(move |i| {
        let a = a0 + (a1 - a0) * i as f32 / steps as f32;
        c + Vec2::new(a.cos(), a.sin()) * r
    })
}

impl PartView {
    pub fn clear(&mut self) {
        *self = PartView::default();
    }

    pub fn invalidate(&mut self) {
        self.key = None;
    }

    fn ring_geom(area: Rect) -> (Pos2, f32, f32) {
        let r = area.width().min(area.height()) / 2.0 - 10.0;
        let r0 = r * 0.24;
        (area.center(), r0, (r - r0) / RINGS as f32)
    }

    fn update(&mut self, tree: &Tree, view: u32, area: Rect, mode: Mode, by: ColorBy, d: &Decor) {
        let key = (
            view,
            area.min.x as i32,
            area.min.y as i32,
            area.width() as i32,
            area.height() as i32,
            mode,
            by,
            d.mask_gen,
        );
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.segs.clear();
        let col = Colorer::new(tree, view, by)
            .with_mask(d.mask)
            .with_delta(d.delta);
        let mut mesh = Mesh::default();
        match mode {
            Mode::Rings => {
                let (c, r0, ring) = Self::ring_geom(area);
                self.rings(
                    tree,
                    &col,
                    view,
                    -FRAC_PI_2,
                    3.0 * FRAC_PI_2,
                    1,
                    (c, r0, ring),
                    &mut mesh,
                );
            }
            Mode::Bands => {
                let rh = (area.height() - TOP) / ROWS as f32;
                self.bands(
                    tree,
                    &col,
                    view,
                    area.min.x,
                    area.max.x,
                    1,
                    (area.min.y + TOP, rh),
                    &mut mesh,
                );
            }
            Mode::Map => {}
        }
        self.mesh = Arc::new(mesh);
    }

    #[allow(clippy::too_many_arguments)]
    fn rings(
        &mut self,
        tree: &Tree,
        col: &Colorer,
        n: u32,
        a0: f32,
        a1: f32,
        depth: u32,
        g: (Pos2, f32, f32),
        mesh: &mut Mesh,
    ) {
        if depth > RINGS {
            return;
        }
        let (c, r0, ring) = g;
        let total = tree.size(n).max(1) as f64;
        let (ri, ro) = (
            r0 + ring * (depth - 1) as f32 + 1.0,
            r0 + ring * depth as f32,
        );
        let mut a = a0;
        let kids = if depth == 1 {
            tree.view_kids(n)
        } else {
            tree.kids(n)
        };
        for k in kids {
            let span = ((a1 - a0) as f64 * tree.size(k) as f64 / total) as f32;
            if span * ro < 0.9 {
                break; // triés du plus gros au plus petit : les suivants sont encore plus fins
            }
            let color = col.ring(k, depth);
            // Un demi-pixel de vide entre secteurs voisins quand ils sont assez larges.
            let gap = if span * ro > 3.0 { 0.5 / ro } else { 0.0 };
            let (b0, b1) = (a + gap, a + span - gap);
            let base = mesh.vertices.len() as u32;
            let c32 = color32(color);
            let pts: Vec<(Pos2, Pos2)> = arc_points(c, ro, b0, b1)
                .zip(arc_points(c, ri, b0, b1))
                .collect();
            for (o, i) in &pts {
                mesh.colored_vertex(*o, c32);
                mesh.colored_vertex(*i, c32);
            }
            for s in 0..pts.len() as u32 - 1 {
                let v = base + 2 * s;
                mesh.add_triangle(v, v + 1, v + 2);
                mesh.add_triangle(v + 1, v + 3, v + 2);
            }
            self.segs.push(Seg {
                node: k,
                geom: Geom::Arc {
                    ri,
                    ro,
                    a0: a,
                    a1: a + span,
                },
                color,
            });
            self.rings(tree, col, k, a, a + span, depth + 1, g, mesh);
            a += span;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bands(
        &mut self,
        tree: &Tree,
        col: &Colorer,
        n: u32,
        x0: f32,
        x1: f32,
        depth: u32,
        g: (f32, f32),
        mesh: &mut Mesh,
    ) {
        if depth > ROWS {
            return;
        }
        let (top, rh) = g;
        let total = tree.size(n).max(1) as f64;
        let y = top + rh * (depth - 1) as f32;
        let mut x = x0;
        let kids = if depth == 1 {
            tree.view_kids(n)
        } else {
            tree.kids(n)
        };
        for k in kids {
            let w = ((x1 - x0) as f64 * tree.size(k) as f64 / total) as f32;
            if w < 0.8 {
                break;
            }
            let color = col.ring(k, depth);
            let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, rh));
            let shown = if w > 3.0 { r.shrink(0.5) } else { r };
            mesh.add_colored_rect(shown, color32(color));
            self.segs.push(Seg {
                node: k,
                geom: Geom::Rect(r),
                color,
            });
            self.bands(tree, col, k, x, x + w, depth + 1, g, mesh);
            x += w;
        }
    }

    fn hit(&self, c: Pos2, p: Pos2) -> Option<usize> {
        self.segs.iter().rposition(|s| match s.geom {
            Geom::Rect(r) => r.contains(p),
            Geom::Arc { ri, ro, a0, a1 } => {
                let d = c.distance(p);
                let a = angle(c, p);
                d >= ri && d < ro && a >= a0 && a < a1
            }
        })
    }

    fn outline(p: &egui::Painter, c: Pos2, g: Geom, stroke: Stroke) {
        match g {
            Geom::Rect(r) => {
                p.rect_stroke(r, CornerRadius::ZERO, stroke, StrokeKind::Inside);
            }
            Geom::Arc { ri, ro, a0, a1 } => {
                let mut pts: Vec<Pos2> = arc_points(c, ro - 1.0, a0, a1).collect();
                let inner: Vec<Pos2> = arc_points(c, ri + 1.0, a0, a1).collect();
                pts.extend(inner.into_iter().rev());
                p.add(Shape::closed_line(pts, stroke));
            }
        }
    }

    fn labels(&self, p: &egui::Painter, tree: &Tree, c: Pos2) {
        for s in &self.segs {
            let ink = if luminance(s.color) > 0.55 {
                Color32::from_rgb(0x11, 0x11, 0x11)
            } else {
                Color32::WHITE
            };
            match s.geom {
                Geom::Rect(r) => {
                    if r.width() < 54.0 {
                        continue;
                    }
                    let pc = p.with_clip_rect(r);
                    let t = text_fit(
                        &pc,
                        r.min + Vec2::new(6.0, 5.0),
                        Align2::LEFT_TOP,
                        tree.name(s.node),
                        semibold(12.5),
                        ink,
                        r.width() - 12.0,
                    );
                    if r.height() > 40.0 {
                        let sz = fmt_size(tree.size(s.node));
                        text_fit(
                            &pc,
                            Pos2::new(r.min.x + 6.0, t.max.y + 1.0),
                            Align2::LEFT_TOP,
                            &sz,
                            FontId::proportional(11.5),
                            ink.gamma_multiply(0.8),
                            r.width() - 12.0,
                        );
                    }
                }
                Geom::Arc { ri, ro, a0, a1 } => {
                    let rm = (ri + ro) / 2.0;
                    let len = (a1 - a0) * rm;
                    if len < 50.0 || ro - ri < 16.0 {
                        continue;
                    }
                    // Texte le long de l'arc, retourné dans la moitié basse pour rester lisible.
                    let m = (a0 + a1) / 2.0;
                    let mut rot = m + FRAC_PI_2;
                    let norm = rot.rem_euclid(TAU);
                    if norm > FRAC_PI_2 && norm < 1.5 * PI {
                        rot += PI;
                    }
                    let mut job = egui::text::LayoutJob::single_section(
                        tree.name(s.node).to_string(),
                        egui::TextFormat {
                            font_id: semibold(12.0),
                            color: ink,
                            ..Default::default()
                        },
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_width: len - 10.0,
                        max_rows: 1,
                        break_anywhere: true,
                        overflow_character: Some('…'),
                    };
                    let galley = p.fonts_mut(|f| f.layout_job(job));
                    let half = galley.size() / 2.0;
                    let (sin, cos) = rot.sin_cos();
                    let mid = c + Vec2::new(m.cos(), m.sin()) * rm;
                    // Le texte tourne autour de son coin haut gauche : on le recentre.
                    let pos =
                        mid - Vec2::new(half.x * cos - half.y * sin, half.x * sin + half.y * cos);
                    p.add(TextShape::new(pos, galley, ink).with_angle(rot));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        tree: &Tree,
        view: u32,
        selected: Option<u32>,
        mode: Mode,
        by: ColorBy,
        d: &Decor,
    ) -> Vec<Action> {
        let resp = ui.allocate_rect(area, Sense::click());
        self.update(tree, view, area, mode, by, d);
        self.hovered = None;
        let p = ui.painter_at(area);
        p.rect_filled(area, CornerRadius::ZERO, BG);
        p.add(Shape::mesh(self.mesh.clone()));
        let (c, r0, _) = Self::ring_geom(area);
        self.labels(&p, tree, c);

        // Centre (anneaux) ou barre du haut (bandes) : le dossier affiché, clic pour remonter.
        let pos = resp.hover_pos();
        let parent = tree.parent(view);
        let over_up = match mode {
            Mode::Rings => {
                p.circle_filled(c, r0 - 2.0, Color32::from_rgb(0x2a, 0x2c, 0x31));
                text_fit(
                    &p,
                    c - Vec2::new(0.0, 9.0),
                    Align2::CENTER_CENTER,
                    tree.name(view).trim_end_matches('\\'),
                    semibold(15.0),
                    Color32::WHITE,
                    r0 * 1.7,
                );
                text_fit(
                    &p,
                    c + Vec2::new(0.0, 11.0),
                    Align2::CENTER_CENTER,
                    &fmt_size(tree.size(view)),
                    FontId::proportional(13.0),
                    Color32::from_gray(0xb9),
                    r0 * 1.7,
                );
                pos.is_some_and(|q| q.distance(c) < r0 - 2.0)
            }
            _ => {
                let bar = Rect::from_min_size(area.min, Vec2::new(area.width(), TOP - 2.0));
                p.rect_filled(bar, CornerRadius::ZERO, Color32::from_rgb(0x2a, 0x2c, 0x31));
                let text = format!("{}   {}", tree.path(view), fmt_size(tree.size(view)));
                text_fit(
                    &p,
                    Pos2::new(bar.min.x + 8.0, bar.center().y),
                    Align2::LEFT_CENTER,
                    &text,
                    semibold(13.0),
                    Color32::WHITE,
                    bar.width() - 16.0,
                );
                pos.is_some_and(|q| bar.contains(q))
            }
        };
        if over_up && parent != NONE {
            let resp = resp
                .on_hover_text(tr("Clic : remonter"))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            return if resp.clicked() {
                vec![Action::Go(parent)]
            } else {
                Vec::new()
            };
        }

        let hovered = pos.and_then(|q| self.hit(c, q));
        if let Some(i) = hovered {
            Self::outline(&p, c, self.segs[i].geom, Stroke::new(2.0, Color32::WHITE));
        }
        if let Some(sel) = selected
            && let Some(s) = self.segs.iter().find(|s| s.node == sel)
        {
            Self::outline(&p, c, s.geom, Stroke::new(2.0, Color32::WHITE));
        }
        for s in self.segs.iter().filter(|s| d.marked.contains(&s.node)) {
            Self::outline(&p, c, s.geom, Stroke::new(2.0, ACCENT));
        }
        if let Some((n, t)) = d.flash {
            let mut n = n;
            while n != NONE {
                if let Some(s) = self.segs.iter().find(|s| s.node == n) {
                    Self::outline(&p, c, s.geom, flash_stroke(t, d.motion));
                    break;
                }
                n = tree.parent(n);
            }
        }
        let hovered_node = hovered.map(|i| self.segs[i].node);
        self.hovered = hovered_node;
        let enter = hovered_node.map(|n| if tree.has_kids(n) { n } else { tree.parent(n) });
        interact(resp, tree, view, hovered_node, enter, selected, d)
    }
}
