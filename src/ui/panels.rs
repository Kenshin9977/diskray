//! Fenêtres et bandeaux posés sur la carte : aperçu (Espace), raccourcis (?), tous
//! les types de fichiers, annulation après la Corbeille.

use super::palette::age_text;
use super::sizes_text;
use super::style::{ACCENT, MUTED, PANEL, TEXT};
use super::widgets;
use diskray::i18n::{fmt_count, fmt_size, fnum, n_, tr, trf};
use diskray::tree::{Ext, ExtStat, Kind, Tree, ext_str};
use eframe::egui::{
    self, Align2, CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Vec2,
};

/// Aperçu de `n` dans le coin haut droit de `area`. Renvoie false pour le fermer.
pub fn preview(ctx: &egui::Context, area: Rect, tree: &Tree, n: u32) -> bool {
    let mut open = true;
    egui::Window::new(tr("Aperçu"))
        .id(egui::Id::unique("apercu"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .pivot(Align2::RIGHT_TOP)
        .default_pos(Pos2::new(area.max.x - 12.0, area.min.y + 48.0))
        .show(ctx, |ui| {
            let kind = tree.kind(n);
            let name = if kind == Kind::Files {
                tr("[fichiers]")
            } else {
                tree.name(n)
            };
            ui.label(
                RichText::new(name.trim_end_matches('\\'))
                    .size(17.0)
                    .strong(),
            );
            ui.label(RichText::new(tree.path(n)).size(12.0).color(MUTED));
            ui.add_space(6.0);
            let share = tree.size(n) as f64 * 100.0 / tree.size(0).max(1) as f64;
            egui::Grid::new("apercu-grille")
                .num_columns(2)
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    let mut line = |k: &str, v: String| {
                        ui.label(RichText::new(k).color(MUTED));
                        ui.label(v);
                        ui.end_row();
                    };
                    line(tr("Taille"), sizes_text(tree, n));
                    line(tr("Part de l'analyse"), format!("{} %", fnum(share, 2)));
                    line(tr("Fichiers"), fmt_count(tree.files(n)));
                    if kind == Kind::Dir {
                        let dirs = tree
                            .children(n)
                            .filter(|&c| tree.kind(c) == Kind::Dir)
                            .count();
                        line(tr("Sous-dossiers"), fmt_count(dirs as u64));
                    }
                    if let Some(e) = tree.ext(n) {
                        let what = if kind == Kind::Files {
                            tr("Surtout")
                        } else {
                            tr("Type")
                        };
                        line(what, format!(".{}", ext_str(&e)));
                    }
                    if let Some(age) = age_text(tree.mtime(n)) {
                        line(tr("Modifié il y a"), age);
                    }
                });
            let kids = tree.kids(n);
            if !kids.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(tr("Contenu le plus lourd")).color(MUTED));
                let total = tree.size(n).max(1) as f64;
                for &k in kids.iter().take(8) {
                    let (r, _) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
                    let p = ui.painter_at(r);
                    let frac = (tree.size(k) as f64 / total) as f32;
                    widgets::bar(
                        &p,
                        Rect::from_min_size(
                            Pos2::new(r.min.x, r.max.y - 3.0),
                            Vec2::new(r.width(), 2.0),
                        ),
                        frac.max(0.01),
                        ACCENT,
                    );
                    widgets::icon(&p, Pos2::new(r.min.x, r.min.y + 3.0), tree.kind(k), MUTED);
                    let kn = if tree.kind(k) == Kind::Files {
                        tr("[fichiers]")
                    } else {
                        tree.name(k)
                    };
                    super::map_view::text_fit(
                        &p,
                        Pos2::new(r.min.x + 22.0, r.min.y + 9.0),
                        Align2::LEFT_CENTER,
                        kn,
                        FontId::proportional(13.0),
                        TEXT,
                        r.width() - 110.0,
                    );
                    p.text(
                        Pos2::new(r.max.x, r.min.y + 9.0),
                        Align2::RIGHT_CENTER,
                        format!(
                            "{}  {} %",
                            fmt_size(tree.size(k)),
                            fnum(f64::from(frac) * 100.0, 0)
                        ),
                        FontId::proportional(12.0),
                        MUTED,
                    );
                }
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr("Espace : fermer · suit la souris"))
                    .size(11.5)
                    .color(MUTED),
            );
        });
    open
}

const KEYS: [(&str, &str); 18] = [
    (
        n_("Flèches"),
        n_("Case voisine sur la carte (frère ou parent dans les anneaux et bandes)"),
    ),
    (n_("Entrée"), n_("Entrer dans le dossier choisi")),
    (n_("Retour arrière"), n_("Dossier parent")),
    (n_("Alt+← / Alt+→"), n_("Précédent / suivant")),
    (
        n_("Ctrl+B / Ctrl+Alt+B"),
        n_("Masquer ou afficher le panneau de gauche / de droite"),
    ),
    (n_("Espace"), n_("Aperçu de l'élément survolé ou choisi")),
    (n_("Ctrl+F"), n_("Filtrer ou chercher")),
    (n_("Échap"), n_("Effacer le filtre, fermer")),
    (
        n_("M ou Ctrl+clic"),
        n_("Ajouter à la sélection, ou retirer"),
    ),
    (
        n_("Maj+clic"),
        n_("Ajouter une plage de lignes à la sélection"),
    ),
    (n_("Suppr"), n_("Envoyer à la Corbeille")),
    (n_("Maj+Suppr"), n_("Supprimer définitivement")),
    (n_("Ctrl+Z"), n_("Annuler l'envoi à la Corbeille")),
    (n_("F5"), n_("Rafraîchir le dossier affiché")),
    (n_("F2"), n_("Renommer")),
    (n_("Ctrl+molette"), n_("Taille du texte")),
    (n_("Double-clic"), n_("Entrer dans le dossier")),
    (n_("?"), n_("Cette aide")),
];

/// Liste des raccourcis. Renvoie false pour la fermer.
pub fn help(ctx: &egui::Context) -> bool {
    let mut open = true;
    egui::Window::new(tr("Raccourcis"))
        .id(egui::Id::unique("raccourcis"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Grid::new("raccourcis-grille")
                .num_columns(2)
                .spacing([18.0, 6.0])
                .show(ui, |ui| {
                    for (k, what) in KEYS {
                        ui.label(RichText::new(tr(k)).strong().color(ACCENT));
                        ui.label(tr(what));
                        ui.end_row();
                    }
                });
        });
    open && !ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// Tous les types de fichiers ; renvoie (ouverte, filtre choisi).
pub fn all_types(
    ctx: &egui::Context,
    exts: &[(Ext, ExtStat)],
    folder: Option<&str>,
    current: &str,
) -> (bool, Option<String>) {
    let mut open = true;
    let mut pick = None;
    egui::Window::new(tr("Types de fichiers"))
        .id(egui::Id::unique("types"))
        .open(&mut open)
        .collapsible(false)
        .default_size([380.0, 480.0])
        .show(ctx, |ui| {
            let note = match folder {
                None => tr(
                    "Sur toute l'analyse. Sur la carte, les petits fichiers d'un dossier sont repérés par leur extension majoritaire.",
                )
                .to_string(),
                Some(f) => trf(
                    "Dans {}, estimation : les gros fichiers (256 Mo et plus) sont comptés exactement, les petits fichiers d'un dossier comptent pour son extension majoritaire.",
                    &[&f],
                ),
            };
            ui.label(RichText::new(note).size(12.0).color(MUTED));
            ui.add_space(4.0);
            let top = exts.first().map_or(1, |e| e.1.size.max(1)) as f64;
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("types-grille").num_columns(4).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (e, st) in exts {
                        let name = ext_str(e);
                        let f = format!("*.{name}");
                        let label = if name.is_empty() { tr("(sans extension)").to_string() } else { format!(".{name}") };
                        let active = !name.is_empty() && current == f;
                        let txt = RichText::new(label).color(if active { ACCENT } else { TEXT });
                        if ui.add_enabled(!name.is_empty(), egui::Button::new(txt).frame(false)).clicked() {
                            pick = Some(if active { String::new() } else { f });
                        }
                        let (r, _) = ui.allocate_exact_size(Vec2::new(90.0, 14.0), Sense::hover());
                        widgets::bar(ui.painter(), r.shrink2(Vec2::new(0.0, 4.0)), (st.size as f64 / top) as f32, ACCENT);
                        ui.label(fmt_size(st.size));
                        ui.label(RichText::new(trf("{} fichiers", &[&fmt_count(st.files)])).color(MUTED));
                        ui.end_row();
                    }
                });
            });
        });
    (open, pick)
}

/// Bandeau « Envoyé à la Corbeille · Annuler » en bas de `area`. true : annuler.
pub fn undo_toast(ui: &egui::Ui, area: Rect, text: &str, left: f32) -> bool {
    let mut undo = false;
    egui::Area::new(egui::Id::unique("annuler"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(Pos2::new(area.center().x, area.max.y - 16.0))
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(PANEL)
                .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.6)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(text).color(TEXT));
                        ui.add_space(10.0);
                        let b = egui::Button::new(
                            RichText::new(tr("Restaurer")).strong().color(ACCENT),
                        );
                        undo = ui
                            .add(b)
                            .on_hover_text(tr("Remettre en place depuis la Corbeille (Ctrl+Z)"))
                            .clicked();
                        ui.label(
                            RichText::new(format!("{} s", left.ceil()))
                                .size(11.5)
                                .color(MUTED),
                        );
                    });
                });
        });
    undo
}
