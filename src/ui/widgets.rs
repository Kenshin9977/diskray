//! Petits dessins (pas besoin de police d'emoji, donc moins de RAM) et lignes de la barre latérale.

use super::style::{ACCENT, CARD, DANGER, LINE, MUTED, PANEL, SIDE_ROW, TEXT};
use diskray::i18n::{fmt_size, trf};
use diskray::linux::Distro;
use diskray::sys::Drive;
use diskray::tree::Kind;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

/// Titre de section discret (« Lecteurs », « Arborescence »…).
pub fn heading(ui: &mut egui::Ui, s: &str) {
    ui.label(RichText::new(s).size(12.5).color(MUTED));
}

/// Fond d'une ligne cliquable : `shades` = (active, survolée).
pub fn row_background(
    p: &Painter,
    rect: Rect,
    radius: u8,
    active: bool,
    hovered: bool,
    shades: (Color32, Color32),
) {
    if active {
        p.rect_filled(rect, CornerRadius::same(radius), shades.0);
    } else if hovered {
        p.rect_filled(rect, CornerRadius::same(radius), shades.1);
    }
}

/// Barre de proportion : fond gris, remplie à `frac`.
pub fn bar(p: &Painter, r: Rect, frac: f32, fill: Color32) {
    p.rect_filled(r, CornerRadius::same(2), LINE);
    let mut f = r;
    f.set_width(r.width() * frac);
    p.rect_filled(f, CornerRadius::same(2), fill);
}

pub fn chevron(p: &Painter, c: Pos2, open: bool, col: Color32) {
    let pts = if open {
        vec![
            c + Vec2::new(-3.5, -1.8),
            c + Vec2::new(3.5, -1.8),
            c + Vec2::new(0.0, 2.6),
        ]
    } else {
        vec![
            c + Vec2::new(-1.8, -3.5),
            c + Vec2::new(2.6, 0.0),
            c + Vec2::new(-1.8, 3.5),
        ]
    };
    p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
}

/// Flèche de navigation (précédent, suivant, parent), au même trait que `refresh_arrow` :
/// `dir` est un vecteur unitaire vers la pointe.
pub fn nav_arrow(p: &Painter, c: Pos2, dir: Vec2, col: Color32) {
    let s = Stroke::new(1.6, col);
    let tip = c + dir * 6.0;
    let side = Vec2::new(-dir.y, dir.x) * 4.5;
    p.line_segment([c - dir * 6.0, tip - dir * 0.6], s);
    p.add(egui::Shape::line(
        vec![tip - dir * 4.5 + side, tip, tip - dir * 4.5 - side],
        s,
    ));
}

/// Icône de panneau latéral : un cadre dont la bande du côté du panneau est pleine quand il
/// est affiché, vide quand il est masqué.
pub fn panel_icon(p: &Painter, c: Pos2, left: bool, open: bool, col: Color32) {
    let r = Rect::from_center_size(c.round(), Vec2::new(16.0, 13.0));
    let x = if left { r.min.x + 5.0 } else { r.max.x - 5.0 };
    if open {
        let strip = if left {
            Rect::from_min_max(r.min, Pos2::new(x, r.max.y))
        } else {
            Rect::from_min_max(Pos2::new(x, r.min.y), r.max)
        };
        p.rect_filled(strip, CornerRadius::same(2), col);
    }
    p.line_segment(
        [Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)],
        Stroke::new(1.4, col),
    );
    p.rect_stroke(
        r,
        CornerRadius::same(2),
        Stroke::new(1.4, col),
        StrokeKind::Inside,
    );
}

/// Icône de dossier, de fichier ou de groupe de petits fichiers.
pub fn icon(p: &Painter, o: Pos2, kind: Kind, c: Color32) {
    match kind {
        Kind::Dir => {
            p.rect_filled(
                Rect::from_min_size(o + Vec2::new(0.0, 0.5), Vec2::new(7.0, 3.0)),
                CornerRadius::same(1),
                c,
            );
            p.rect_filled(
                Rect::from_min_size(o + Vec2::new(0.0, 2.5), Vec2::new(15.0, 10.0)),
                CornerRadius::same(2),
                c,
            );
        }
        Kind::File => {
            let r = Rect::from_min_size(o + Vec2::new(2.0, 0.0), Vec2::new(11.0, 13.0));
            p.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(1.4, c),
                StrokeKind::Inside,
            );
            for i in 0..3 {
                let y = r.top() + 4.0 + i as f32 * 2.6;
                p.line_segment(
                    [Pos2::new(r.left() + 3.0, y), Pos2::new(r.right() - 3.0, y)],
                    Stroke::new(1.0, c),
                );
            }
        }
        Kind::Files => {
            for (dx, dy) in [(4.0, 0.0), (2.0, 2.0), (0.0, 4.0)] {
                let r = Rect::from_min_size(o + Vec2::new(dx, dy), Vec2::new(10.0, 9.0));
                p.rect_filled(r, CornerRadius::same(2), CARD);
                p.rect_stroke(
                    r,
                    CornerRadius::same(2),
                    Stroke::new(1.2, c),
                    StrokeKind::Inside,
                );
            }
        }
    }
}

/// Flèche circulaire « rescanner ».
pub fn refresh_arrow(p: &Painter, c: Pos2, col: Color32) {
    const STEPS: usize = 20;
    let r = 6.5;
    let a0 = -0.6f32;
    let a1 = a0 + 5.0;
    let at = |a: f32| c + Vec2::new(a.cos() * r, a.sin() * r);
    let pts: Vec<Pos2> = (0..=STEPS)
        .map(|i| at(a0 + i as f32 / STEPS as f32 * (a1 - a0)))
        .collect();
    let end = at(a1);
    p.add(egui::Shape::line(pts, Stroke::new(1.6, col)));
    let tangent = Vec2::new(-a1.sin(), a1.cos());
    let normal = Vec2::new(a1.cos(), a1.sin());
    p.add(egui::Shape::convex_polygon(
        vec![end + tangent * 3.5, end - normal * 3.2, end + normal * 3.2],
        col,
        Stroke::NONE,
    ));
}

/// Texte d'une ligne de la barre latérale : titre, puis détail en petit.
fn two_lines(p: &Painter, o: Pos2, (y1, y2): (f32, f32), title: &str, detail: String) {
    p.text(
        o + Vec2::new(30.0, y1),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.0),
        TEXT,
    );
    p.text(
        o + Vec2::new(30.0, y2),
        Align2::LEFT_CENTER,
        detail,
        FontId::proportional(11.5),
        MUTED,
    );
}

/// Lecteur : nom, espace libre et barre de remplissage.
pub fn drive_row(ui: &mut egui::Ui, d: &Drive, active: bool) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
    let p = ui.painter();
    row_background(p, rect, 6, active, resp.hovered(), SIDE_ROW);
    let o = rect.left_top();
    let ic = Rect::from_min_size(o + Vec2::new(8.0, 8.0), Vec2::new(15.0, 10.0));
    p.rect_stroke(
        ic,
        CornerRadius::same(2),
        Stroke::new(1.3, MUTED),
        StrokeKind::Inside,
    );
    p.circle_filled(
        ic.right_center() - Vec2::new(3.5, 0.0),
        1.3,
        if d.removable { MUTED } else { ACCENT },
    );
    let title = if d.root.starts_with("::") {
        d.label.clone()
    } else {
        format!("{} ({})", d.label, &d.root[..2])
    };
    two_lines(
        p,
        o,
        (13.0, 29.0),
        &title,
        trf("{} libres sur {}", &[&fmt_size(d.free), &fmt_size(d.total)]),
    );
    let frac = (d.total - d.free) as f32 / d.total as f32;
    let r = Rect::from_min_size(
        o + Vec2::new(30.0, 38.0),
        Vec2::new(rect.width() - 38.0, 3.0),
    );
    bar(p, r, frac, if frac > 0.9 { DANGER } else { ACCENT });
    resp
}

/// Distribution WSL : pingouin stylisé (un ovale et un ventre clair), nom et taille du disque.
pub fn distro_row(ui: &mut egui::Ui, d: &Distro, active: bool) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    let p = ui.painter();
    row_background(p, rect, 6, active, resp.hovered(), SIDE_ROW);
    let c = rect.left_top() + Vec2::new(15.5, 17.0);
    p.circle_filled(c, 6.0, MUTED);
    p.circle_filled(c + Vec2::new(0.0, 1.5), 3.6, PANEL);
    two_lines(
        p,
        rect.left_top(),
        (11.0, 25.0),
        &d.name,
        trf("disque virtuel · {}", &[&fmt_size(d.size)]),
    );
    resp
}
