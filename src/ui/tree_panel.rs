//! Arborescence repliable à droite, synchronisée avec la treemap. Les dossiers
//! parents de la première ligne visible restent épinglés en haut, comme dans VS Code.

use super::menu::{Action, context_items};
use super::palette::{Ranks, base_color, color32, ranks};
use super::style::{ACCENT, BG, CARD, LINE, MUTED, TEXT, TREE_ROW};
use super::{sizes_text, widgets};
use diskray::i18n::{fmt_count, fmt_size, fnum, tr, trf};
use diskray::tree::{Kind, NONE, Tree};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, Sense, Stroke, Vec2,
};
use std::collections::HashSet;

const ROW_H: f32 = 24.0;

#[derive(Default)]
pub struct TreePanel {
    expanded: HashSet<u32>,
    /// Ligne à amener à l'écran à la prochaine image.
    scroll_to: Option<u32>,
}

/// Ce qu'il faut pour dessiner une ligne.
struct RowCtx<'a> {
    tree: &'a Tree,
    selected: Option<u32>,
    view: u32,
    expanded: &'a HashSet<u32>,
    pal_view: Ranks,
    pal_root: Ranks,
    /// Sélection.
    marked: &'a [u32],
}

impl TreePanel {
    /// Dossiers dépliés, gardés avec l'arbre quand on passe à un autre lecteur.
    pub fn take_expanded(&mut self) -> HashSet<u32> {
        std::mem::take(&mut self.expanded)
    }

    pub fn set_expanded(&mut self, e: HashSet<u32>) {
        self.expanded = e;
        self.expanded.insert(0);
        self.scroll_to = None;
    }

    /// Nouveaux numéros après une mise à jour de l'arbre (`None` : disparu).
    pub fn remap(&mut self, f: &dyn Fn(u32) -> Option<u32>) {
        let e = std::mem::take(&mut self.expanded);
        self.set_expanded(e.into_iter().filter_map(f).collect());
    }

    /// Nouvel arbre : seule la racine est dépliée.
    pub fn reset(&mut self) {
        self.expanded.clear();
        self.expanded.insert(0);
        self.scroll_to = None;
    }

    pub fn expand(&mut self, n: u32) {
        self.expanded.insert(n);
    }

    pub fn toggle(&mut self, n: u32) {
        if !self.expanded.remove(&n) {
            self.expanded.insert(n);
        }
    }

    /// Déplie les ancêtres de `n` et fait défiler jusqu'à lui.
    pub fn reveal(&mut self, tree: &Tree, n: u32) {
        let anc = tree.ancestors(n);
        self.expanded.extend(&anc[..anc.len().saturating_sub(1)]);
        self.scroll_to = Some(n);
    }

    /// Lignes visibles (nœud, profondeur) : nœuds dont tous les ancêtres sont dépliés.
    /// Lignes affichées de `a` à `b` (dans un ordre ou l'autre), bornes comprises.
    pub fn range(&self, tree: &Tree, a: u32, b: u32) -> Vec<u32> {
        let rows = self.rows(tree);
        let pos = |n: u32| rows.iter().position(|r| r.0 == n);
        match (pos(a), pos(b)) {
            (Some(i), Some(j)) => rows[i.min(j)..=i.max(j)].iter().map(|r| r.0).collect(),
            _ => vec![b],
        }
    }

    fn rows(&self, tree: &Tree) -> Vec<(u32, u8)> {
        fn collect(tree: &Tree, n: u32, d: u8, exp: &HashSet<u32>, rows: &mut Vec<(u32, u8)>) {
            for k in tree.kids(n) {
                rows.push((k, d));
                if exp.contains(&k) && tree.has_kids(k) {
                    collect(tree, k, d.saturating_add(1), exp, rows);
                }
            }
        }
        let mut rows = vec![(0, 0)];
        if self.expanded.contains(&0) {
            collect(tree, 0, 1, &self.expanded, &mut rows);
        }
        rows
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        tree: &Tree,
        view: u32,
        selected: Option<u32>,
        marked: &[u32],
        open: &mut bool,
    ) -> Vec<Action> {
        let rows = self.rows(tree);
        let scroll_row = self
            .scroll_to
            .and_then(|s| rows.iter().position(|r| r.0 == s));
        let rc = RowCtx {
            tree,
            selected,
            view,
            expanded: &self.expanded,
            pal_view: ranks(tree, view),
            pal_root: ranks(tree, 0),
            marked,
        };
        let mut acts = Vec::new();
        egui::Panel::right("tree")
            .resizable(true)
            .default_size(360.0)
            .size_range(260.0..=640.0)
            .frame(Frame::new().fill(BG).inner_margin(Margin {
                left: 8,
                right: 10,
                top: 0,
                bottom: 8,
            }))
            // Tiré au-delà de sa largeur minimale, le panneau se replie ; double-clic sur son
            // bord : idem. Replié, il garde une poignée pour le rouvrir en tirant.
            .show_collapsible(ui, open, |ui| {
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.horizontal(|ui| {
                            widgets::heading(ui, tr("Arborescence"));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    widgets::heading(ui, tr("Taille"));
                                },
                            );
                        });
                        ui.add_space(2.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
                        if let Some(i) = scroll_row {
                            let h = ui.available_height();
                            sa = sa.vertical_scroll_offset((i as f32 * ROW_H - h * 0.4).max(0.0));
                        }
                        let out = sa.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                            for &(k, depth) in &rows[range] {
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), ROW_H),
                                    Sense::click(),
                                );
                                row(ui, &rc, rect, resp, k, depth, false, &mut acts);
                            }
                        });
                        sticky_rows(ui, &rc, &rows, &out, &mut acts);
                    });
            });
        if scroll_row.is_some()
            || self
                .scroll_to
                .is_some_and(|s| !rows.iter().any(|r| r.0 == s))
        {
            self.scroll_to = None;
        }
        acts
    }
}

/// Lignes collantes : les dossiers parents de la première ligne visible.
fn sticky_rows(
    ui: &mut egui::Ui,
    rc: &RowCtx,
    rows: &[(u32, u8)],
    out: &egui::scroll_area::ScrollAreaOutput<()>,
    acts: &mut Vec<Action>,
) {
    let top = (out.state.clamped_offset().y / ROW_H).floor().max(0.0) as usize;
    if top == 0 || top >= rows.len() {
        return;
    }
    let max_sticky = ((out.inner_rect.height() / ROW_H) as usize / 3).clamp(1, 10);
    // Nombre de lignes collantes n = profondeur de la ligne juste dessous.
    let mut n = 0usize;
    for _ in 0..32 {
        let d = rows[(top + n).min(rows.len() - 1)].1 as usize;
        if d <= n {
            n = d;
            break;
        }
        n = d;
    }
    let below = rows[(top + n).min(rows.len() - 1)].0;
    let mut chain = rc.tree.ancestors(below);
    chain.pop(); // la ligne elle-même
    let chain = &chain[chain.len().saturating_sub(max_sticky)..];
    let x = out.inner_rect.left();
    let w = out.inner_rect.width() - 8.0; // laisse la barre de défilement libre
    for (i, &k) in chain.iter().enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(x, out.inner_rect.top() + i as f32 * ROW_H),
            Vec2::new(w, ROW_H),
        );
        ui.painter().rect_filled(rect, CornerRadius::ZERO, CARD);
        let resp = ui.interact(rect, ui.scope_id().with(("sticky", k)), Sense::click());
        let depth = rows.iter().find(|r| r.0 == k).map_or(0, |r| r.1);
        row(ui, rc, rect, resp, k, depth, true, acts);
    }
    if !chain.is_empty() {
        let y = out.inner_rect.top() + chain.len() as f32 * ROW_H;
        ui.painter().hline(x..=x + w, y, Stroke::new(1.0, LINE));
        ui.painter().rect_filled(
            Rect::from_min_size(Pos2::new(x, y + 0.5), Vec2::new(w, 4.0)),
            CornerRadius::ZERO,
            Color32::from_black_alpha(60),
        );
    }
}

/// Pour la racine, juste le dernier dossier du chemin (le chemin complet est dans le fil d'Ariane).
fn display_name(tree: &Tree, n: u32) -> &str {
    let name = tree.name(n);
    if n == 0 {
        let t = name.trim_end_matches('\\');
        return t
            .rsplit('\\')
            .next()
            .filter(|s| !s.is_empty() && t.contains('\\'))
            .unwrap_or(name);
    }
    name
}

/// Une ligne. `sticky` : ligne parente épinglée en haut ; un clic y sélectionne
/// le dossier et fait défiler jusqu'à lui.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    c: &RowCtx,
    rect: Rect,
    resp: egui::Response,
    k: u32,
    depth: u8,
    sticky: bool,
    acts: &mut Vec<Action>,
) {
    let tree = c.tree;
    let kind = tree.kind(k);
    let p = ui.painter_at(rect);
    widgets::row_background(&p, rect, 5, c.selected == Some(k), resp.hovered(), TREE_ROW);
    if k == c.view {
        p.rect_filled(
            Rect::from_min_size(
                rect.left_top() + Vec2::new(0.0, 4.0),
                Vec2::new(3.0, rect.height() - 8.0),
            ),
            CornerRadius::same(2),
            ACCENT,
        );
    }
    let x0 = rect.left() + 6.0 + f32::from(depth) * 14.0;
    let cy = rect.center().y;
    let expandable = tree.has_kids(k);
    if expandable {
        widgets::chevron(&p, Pos2::new(x0 + 5.0, cy), c.expanded.contains(&k), MUTED);
    }
    let under_view = k != c.view && tree.is_ancestor(c.view, k);
    let col = if under_view {
        base_color(tree, k, c.view, &c.pal_view)
    } else {
        base_color(tree, k, 0, &c.pal_root)
    };
    widgets::icon(&p, Pos2::new(x0 + 14.0, cy - 6.5), kind, color32(col));
    let size = tree.size(k);
    p.text(
        Pos2::new(rect.right() - 6.0, cy),
        Align2::RIGHT_CENTER,
        fmt_size(size),
        FontId::proportional(12.5),
        MUTED,
    );
    let parent = tree.parent(k);
    let psize = if parent == NONE {
        size
    } else {
        tree.size(parent)
    };
    let frac = if psize > 0 {
        size as f32 / psize as f32
    } else {
        1.0
    };
    let bar = Rect::from_min_size(
        Pos2::new(rect.right() - 128.0, cy - 2.0),
        Vec2::new(48.0, 4.0),
    );
    widgets::bar(&p, bar, frac.max(1.0 / bar.width()), ACCENT);
    let name_clip = Rect::from_min_max(
        Pos2::new(x0 + 34.0, rect.top()),
        Pos2::new(bar.left() - 6.0, rect.bottom()),
    );
    p.with_clip_rect(name_clip).text(
        Pos2::new(x0 + 34.0, cy),
        Align2::LEFT_CENTER,
        display_name(tree, k),
        FontId::proportional(13.5),
        if kind == Kind::Files { MUTED } else { TEXT },
    );
    let on_chevron = resp
        .interact_pointer_pos()
        .is_some_and(|pos| pos.x < x0 + 12.0);
    let resp = resp.on_hover_ui(|ui| {
        ui.label(trf(
            "{}\n{} · {} % du parent · {} fichiers",
            &[
                &tree.path(k),
                &sizes_text(tree, k),
                &fnum(f64::from(frac) * 100.0, 1),
                &fmt_count(tree.files(k)),
            ],
        ));
    });
    if resp.double_clicked() && expandable {
        acts.push(Action::Go(k));
    } else if resp.clicked() && ui.input(|i| i.modifiers.command) {
        acts.push(Action::Mark(k));
    } else if resp.clicked() && ui.input(|i| i.modifiers.shift) {
        acts.push(Action::MarkRange(k));
    } else if resp.clicked() {
        acts.push(if on_chevron && expandable {
            Action::Toggle(k)
        } else {
            Action::Select(k, sticky)
        });
    }
    if resp.secondary_clicked() {
        acts.push(Action::Select(k, false));
    }
    let marked = c.marked.contains(&k);
    if marked {
        p.rect_stroke(
            rect.shrink(1.0),
            egui::CornerRadius::same(3),
            egui::Stroke::new(1.5, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    resp.context_menu(|ui| context_items(ui, tree, k, marked, acts));
}
