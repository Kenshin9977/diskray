//! La carte à l'écran : image recalculée seulement quand la vue change, noms,
//! survol (la branche reste nette, le reste s'efface), sélection, menu contextuel,
//! zoom animé, contours de la sélection et de l'élément trouvé.

use super::menu::{Action, context_items};
use super::palette::{ColorBy, Colorer, age_text, luminance};
use super::sizes_text;
use super::style::{ACCENT, MUTED, semibold};
use crate::treemap::{self, Item, R};
use diskray::filter::Mask;
use diskray::i18n::{fmt_count, fmt_size, fnum, tr, trf};
use diskray::tree::{Kind, NONE, Tree, ext_str};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};
use std::time::Instant;

/// Ce qui se superpose aux vues : filtre, sélection, élément trouvé.
#[derive(Clone, Copy)]
pub struct Decor<'a> {
    pub mask: Option<&'a Mask>,
    /// Change à chaque nouveau filtre : l'image est alors recalculée.
    pub mask_gen: u64,
    pub marked: &'a [u32],
    /// Élément à faire clignoter, et avancement de 0 à 1.
    pub flash: Option<(u32, f32)>,
    /// Animations permises (réglage Windows).
    pub motion: bool,
    /// Info-bulle au survol (coupée quand l'aperçu est ouvert).
    pub tooltips: bool,
    /// Comparaison avec une analyse précédente (couleur « Évolution »).
    pub delta: Option<&'a diskray::compare::Delta>,
}

/// Ce dont dépend l'image : dossier affiché, taille de la zone, échelle, couleurs, filtre.
type Key = (u32, i32, i32, u32, ColorBy, u64);

/// Durée du zoom à la souris.
const ZOOM_SECS: f32 = 0.18;

#[derive(Clone, Copy)]
struct Anim {
    /// Case de départ (zoom avant) ou d'arrivée (zoom arrière), à l'écran.
    from: Rect,
    start: Instant,
    out: bool,
}

#[derive(Default)]
pub struct MapView {
    layout: Vec<Item>,
    /// Couleur de chaque feuille (pour choisir un texte noir ou blanc).
    fills: Vec<[f32; 3]>,
    key: Option<Key>,
    tex: Option<egui::TextureHandle>,
    anim: Option<Anim>,
    /// Dossier quitté par un zoom arrière : sa case dans la nouvelle image.
    pending_out: Option<u32>,
    /// Élément sous la souris à la dernière image.
    pub hovered: Option<u32>,
}

fn rect(r: R) -> Rect {
    Rect::from_min_size(Pos2::new(r.x, r.y), Vec2::new(r.w, r.h))
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t))
}

/// Texte sur une ligne, coupé avec « … » au-delà de `max_width`.
pub fn text_fit(
    p: &egui::Painter,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Rect {
    if max_width < 10.0 {
        return Rect::NOTHING;
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = p.fonts_mut(|f| f.layout_job(job));
    let r = anchor.anchor_size(pos, galley.size());
    p.galley(r.min, galley, color);
    r
}

/// Contour clignotant de l'élément trouvé (fixe si les animations sont coupées).
pub fn flash_stroke(t: f32, motion: bool) -> Stroke {
    let a = if motion {
        (1.0 - t) * (0.55 + 0.45 * (t * std::f32::consts::TAU * 2.5).cos())
    } else {
        1.0
    };
    Stroke::new(3.0, ACCENT.gamma_multiply(a.clamp(0.0, 1.0)))
}

impl MapView {
    /// Libère la disposition et l'image (avant un nouveau scan).
    pub fn clear(&mut self) {
        *self = MapView::default();
    }

    /// L'arbre ou le mode d'affichage a changé : tout redessiner.
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// Zoom avant vers `node` : la nouvelle vue grandit depuis sa case actuelle.
    pub fn zoom_in_from(&mut self, tree: &Tree, node: u32) {
        let mut n = node;
        while n != NONE {
            if let Some(it) = self.layout.iter().find(|it| it.node == n) {
                self.anim = Some(Anim {
                    from: rect(it.r),
                    start: Instant::now(),
                    out: false,
                });
                return;
            }
            n = tree.parent(n);
        }
    }

    /// Zoom arrière depuis `old_view` : l'image part de sa case dans la nouvelle vue.
    pub fn zoom_out_from(&mut self, old_view: u32) {
        self.pending_out = Some(old_view);
    }

    fn update(
        &mut self,
        ctx: &egui::Context,
        tree: &Tree,
        view: u32,
        area: Rect,
        by: ColorBy,
        d: &Decor,
    ) {
        let ppp = ctx.pixels_per_point();
        let key = (
            view,
            area.width() as i32,
            area.height() as i32,
            ppp.to_bits(),
            by,
            d.mask_gen,
        );
        if self.key == Some(key) {
            self.pending_out = None;
            return;
        }
        treemap::layout(
            tree,
            view,
            R {
                x: area.min.x,
                y: area.min.y,
                w: area.width(),
                h: area.height(),
            },
            &mut self.layout,
        );
        let size_px = [
            ((area.width() * ppp).round() as usize).max(1),
            ((area.height() * ppp).round() as usize).max(1),
        ];
        let col = Colorer::new(tree, view, by)
            .with_mask(d.mask)
            .with_delta(d.delta);
        let paints: Vec<_> = self.layout.iter().map(|it| col.paint(it.node)).collect();
        self.fills = paints.iter().map(|p| p.fill).collect();
        let buf = treemap::render(
            &self.layout,
            &paints,
            (area.min.x, area.min.y),
            size_px,
            ppp,
        );
        let img = egui::ColorImage::from_rgba_unmultiplied(size_px, buf.as_flattened());
        match &mut self.tex {
            Some(t) => t.set(img, egui::TextureOptions::LINEAR),
            None => self.tex = Some(ctx.load_texture("treemap", img, egui::TextureOptions::LINEAR)),
        }
        // La vue précédente est un descendant : sa case (ou celle de son ancêtre visible).
        if let Some(mut o) = self.pending_out.take() {
            while o != NONE && o != view {
                if let Some(it) = self.layout.iter().find(|it| it.node == o) {
                    self.anim = Some(Anim {
                        from: rect(it.r),
                        start: Instant::now(),
                        out: true,
                    });
                    break;
                }
                o = tree.parent(o);
            }
        }
        self.key = Some(key);
    }

    /// En-tête : « A › B › C   taille ».
    fn head_text(tree: &Tree, it: &Item) -> String {
        let mut names = vec![tree.name(it.node).trim_end_matches('\\')];
        if it.chain != NONE {
            let mut tail = Vec::new();
            let mut c = it.chain;
            while c != it.node && c != NONE {
                tail.push(tree.name(c));
                c = tree.parent(c);
            }
            names.extend(tail.into_iter().rev());
        }
        format!("{}   {}", names.join("  ›  "), fmt_size(tree.size(it.node)))
    }

    /// Noms : en-têtes des dossiers ouverts, nom et taille des grandes feuilles (et
    /// leur âge en mode « Par âge », pour ne pas dire l'information par la seule couleur).
    fn labels(&self, p: &egui::Painter, tree: &Tree, area: Rect, by: ColorBy) {
        for (it, fill) in self.layout.iter().zip(&self.fills) {
            let r = rect(it.r);
            if it.head > 0.0 {
                let pc = p.with_clip_rect(
                    Rect::from_min_size(r.min, Vec2::new(r.width(), treemap::HEAD)).intersect(area),
                );
                let pos = Pos2::new(r.min.x + 6.0, r.min.y + treemap::HEAD / 2.0);
                text_fit(
                    &pc,
                    pos,
                    Align2::LEFT_CENTER,
                    &Self::head_text(tree, it),
                    semibold(12.0),
                    Color32::from_rgb(0xee, 0xf0, 0xf3),
                    r.width() - 12.0,
                );
                continue;
            }
            if it.open || r.width() < 58.0 || r.height() < 34.0 {
                continue;
            }
            let ink = if luminance(*fill) > 0.55 {
                Color32::from_rgb(0x11, 0x11, 0x11)
            } else {
                Color32::WHITE
            };
            let big = r.width() > 150.0 && r.height() > 70.0;
            let (s1, s2) = if big { (15.0, 13.0) } else { (12.5, 11.5) };
            let pc = p.with_clip_rect(r.shrink(1.0).intersect(area));
            let top = text_fit(
                &pc,
                r.min + Vec2::new(7.0, 5.0),
                Align2::LEFT_TOP,
                tree.name(it.node).trim_end_matches('\\'),
                semibold(s1),
                ink,
                r.width() - 14.0,
            );
            let size = fmt_size(tree.size(it.node));
            let second = text_fit(
                &pc,
                Pos2::new(r.min.x + 7.0, top.max.y + 1.0),
                Align2::LEFT_TOP,
                &size,
                FontId::proportional(s2),
                ink.gamma_multiply(0.8),
                r.width() - 14.0,
            );
            if by == ColorBy::Age
                && r.height() > 52.0
                && let Some(age) = age_text(tree.mtime(it.node))
            {
                text_fit(
                    &pc,
                    Pos2::new(r.min.x + 7.0, second.max.y + 1.0),
                    Align2::LEFT_TOP,
                    &age,
                    FontId::proportional(s2),
                    ink.gamma_multiply(0.8),
                    r.width() - 14.0,
                );
            }
        }
    }

    /// Case voisine de `from` dans la direction `dir` (flèches du clavier).
    pub fn neighbor(&self, from: Option<u32>, dir: Vec2) -> Option<u32> {
        let cur = from.and_then(|f| self.layout.iter().find(|it| it.node == f));
        let Some(cur) = cur else {
            return self.layout.iter().find(|it| !it.open).map(|it| it.node);
        };
        let c = rect(cur.r);
        self.layout
            .iter()
            .filter(|it| !it.open && it.node != cur.node)
            .filter_map(|it| {
                let r = rect(it.r);
                let ahead = if dir.x > 0.0 {
                    r.min.x >= c.max.x - 0.5
                } else if dir.x < 0.0 {
                    r.max.x <= c.min.x + 0.5
                } else if dir.y > 0.0 {
                    r.min.y >= c.max.y - 0.5
                } else {
                    r.max.y <= c.min.y + 0.5
                };
                if !ahead {
                    return None;
                }
                let d = r.center() - c.center();
                let along = (d.x * dir.x + d.y * dir.y).abs();
                let across = (d.x * dir.y - d.y * dir.x).abs();
                Some((along + 2.0 * across, it.node))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    }

    /// Contour de `node`, ou de son ancêtre visible le plus proche.
    fn outline(&self, p: &egui::Painter, tree: &Tree, node: u32, stroke: Stroke) {
        let mut n = node;
        while n != NONE {
            if let Some(it) = self.layout.iter().find(|it| it.node == n) {
                p.rect_stroke(rect(it.r), CornerRadius::ZERO, stroke, StrokeKind::Inside);
                return;
            }
            n = tree.parent(n);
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
        by: ColorBy,
        d: &Decor,
    ) -> Vec<Action> {
        let resp = ui.allocate_rect(area, Sense::click());
        self.update(ui.ctx(), tree, view, area, by, d);
        let p = ui.painter_at(area);
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));

        // Zoom : l'image grandit depuis la case choisie, ou s'éloigne vers celle quittée.
        if let Some(a) = self.anim {
            let t = a.start.elapsed().as_secs_f32() / ZOOM_SECS;
            if t < 1.0 && d.motion {
                let e = 1.0 - (1.0 - t).powi(3);
                if let Some(tex) = &self.tex {
                    if a.out {
                        let s = area.size();
                        let n = Rect::from_min_max(
                            ((a.from.min - area.min) / s).to_pos2(),
                            ((a.from.max - area.min) / s).to_pos2(),
                        );
                        p.image(tex.id(), area, lerp_rect(n, full, e), Color32::WHITE);
                    } else {
                        p.image(tex.id(), lerp_rect(a.from, area, e), full, Color32::WHITE);
                    }
                }
                ui.ctx().request_repaint();
                self.hovered = None;
                return Vec::new();
            }
            self.anim = None;
        }

        if let Some(t) = &self.tex {
            p.image(t.id(), area, full, Color32::WHITE);
        }
        self.labels(&p, tree, area, by);

        // Le dernier dessiné qui contient le point est le plus profond.
        let hovered = resp.hover_pos().and_then(|pos| {
            self.layout
                .iter()
                .rposition(|it| it.r.contains(pos.x, pos.y))
        });
        if let Some(i) = hovered {
            // La branche survolée reste nette, le reste s'efface.
            let b = rect(self.layout[self.layout[i].branch].r);
            let dim = Color32::from_rgba_unmultiplied(16, 17, 19, 128);
            for r in [
                Rect::from_min_max(area.min, Pos2::new(area.max.x, b.min.y)),
                Rect::from_min_max(Pos2::new(area.min.x, b.max.y), area.max),
                Rect::from_min_max(Pos2::new(area.min.x, b.min.y), Pos2::new(b.min.x, b.max.y)),
                Rect::from_min_max(Pos2::new(b.max.x, b.min.y), Pos2::new(area.max.x, b.max.y)),
            ] {
                p.rect_filled(r, CornerRadius::ZERO, dim);
            }
            p.rect_stroke(
                rect(self.layout[i].r),
                CornerRadius::ZERO,
                Stroke::new(2.0, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        // Sélection : contour pointillé corail.
        for it in self.layout.iter().filter(|it| d.marked.contains(&it.node)) {
            let r = rect(it.r).shrink(1.5);
            let s = Stroke::new(2.0, ACCENT);
            let pts = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            p.extend(egui::Shape::dashed_line(&pts, s, 6.0, 4.0));
        }
        if let Some(sel) = selected
            && let Some(it) = self.layout.iter().find(|it| it.node == sel)
        {
            let r = rect(it.r);
            p.rect_stroke(
                r.expand(1.0),
                CornerRadius::ZERO,
                Stroke::new(1.0, Color32::BLACK),
                StrokeKind::Inside,
            );
            p.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(2.0, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        if let Some((n, t)) = d.flash {
            self.outline(&p, tree, n, flash_stroke(t, d.motion));
        }

        let hovered_node = hovered.map(|i| self.layout[i].node);
        self.hovered = hovered_node;
        // Double-clic : entre dans le dossier le plus profond sous le curseur.
        let enter = hovered_node.map(|n| {
            let mut d = n;
            while !tree.has_kids(d) && tree.parent(d) != NONE {
                d = tree.parent(d);
            }
            d
        });
        interact(resp, tree, view, hovered_node, enter, selected, d)
    }
}

/// Clic, double-clic, Ctrl+clic, info-bulle et menu contextuel, communs aux trois vues.
/// `enter` : dossier ouvert par un double-clic.
pub fn interact(
    resp: egui::Response,
    tree: &Tree,
    view: u32,
    hovered: Option<u32>,
    enter: Option<u32>,
    selected: Option<u32>,
    d: &Decor,
) -> Vec<Action> {
    let marked = d.marked;
    let resp = match hovered {
        Some(n) if d.tooltips => resp.on_hover_ui_at_pointer(|ui| tooltip(ui, tree, n, d.delta)),
        _ => resp,
    };
    let mut acts = Vec::new();
    if let Some(n) = hovered {
        // Ctrl+clic ou Maj+clic : sur la carte, pas de plage, juste ajouter ou retirer.
        let ctrl = resp.ctx.input(|i| i.modifiers.command || i.modifiers.shift);
        if resp.clicked() && ctrl {
            acts.push(Action::Mark(n));
        } else if resp.clicked() || resp.secondary_clicked() {
            acts.push(Action::Select(n, true));
        }
        if resp.double_clicked()
            && let Some(d) = enter
            && d != view
        {
            acts.push(Action::Go(d));
        }
    }
    let target = selected.or(hovered);
    resp.context_menu(|ui| {
        if let Some(n) = target {
            context_items(ui, tree, n, marked.contains(&n), &mut acts);
        }
    });
    acts
}

pub fn tooltip(ui: &mut egui::Ui, tree: &Tree, n: u32, delta: Option<&diskray::compare::Delta>) {
    let kind = match tree.kind(n) {
        Kind::Dir => tr("Dossier"),
        Kind::Files => tr("Fichiers de ce dossier"),
        Kind::File => tr("Fichier"),
    };
    let share = tree.size(n) as f64 * 100.0 / tree.size(0).max(1) as f64;
    ui.label(RichText::new(tree.path(n)).strong());
    ui.label(if tree.kind(n) == Kind::File {
        trf(
            "{} · {} · {} % de l'analyse",
            &[&kind, &sizes_text(tree, n), &fnum(share, 2)],
        )
    } else {
        trf(
            "{} · {} · {} fichiers · {} % de l'analyse",
            &[
                &kind,
                &sizes_text(tree, n),
                &fmt_count(tree.files(n)),
                &fnum(share, 2),
            ],
        )
    });
    if tree.kind(n) == Kind::Files
        && let Some(e) = tree.ext(n)
    {
        ui.label(trf("Surtout des .{}", &[&ext_str(&e)]));
    }
    if let Some(d) = delta {
        use diskray::compare::Before;
        let since = diskray::export::iso_date(d.at as u32);
        let since = since.get(..10).unwrap_or_default();
        let cur = tree.size(n);
        let line = match d.before(n) {
            Before::New => trf("Nouveau depuis le {}", &[&since]),
            Before::Size(b) if b == cur => trf("Inchangé depuis le {}", &[&since]),
            Before::Size(b) if cur > b => trf("+{} depuis le {}", &[&fmt_size(cur - b), &since]),
            Before::Size(b) => trf("−{} depuis le {}", &[&fmt_size(b - cur), &since]),
            Before::Unknown => String::new(),
        };
        if !line.is_empty() {
            ui.label(RichText::new(line).strong());
        }
    }
    if let Some(age) = age_text(tree.mtime(n)) {
        let line = if tree.kind(n) == Kind::File {
            trf("Modifié il y a {}", &[&age])
        } else {
            trf("Dernière modification il y a {}", &[&age])
        };
        ui.label(line);
    }
    ui.label(
        RichText::new(tr(
            "Double-clic : entrer · Espace : aperçu · Ctrl+clic : sélection · ? : raccourcis",
        ))
        .size(11.5)
        .color(MUTED),
    );
}
