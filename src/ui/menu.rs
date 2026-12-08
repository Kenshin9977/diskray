//! Actions demandées par la treemap et l'arborescence, et leur menu contextuel commun.

use super::style::{DANGER, MUTED};
use diskray::i18n::{fmt_size, tr};
use diskray::linux::has_vhdx_ext;
use diskray::tree::{Kind, Tree};
use eframe::egui::{self, RichText};
use std::path::Path;

pub enum Action {
    /// Sélection ; `true` = venue de la treemap (déplie et fait défiler l'arborescence).
    Select(u32, bool),
    Go(u32),
    Toggle(u32),
    Open(u32),
    Reveal(u32),
    Copy(u32),
    AskDelete(u32, bool),
    /// Analyser le contenu d'une image disque (.vhdx).
    ScanInside(u32),
    /// Ajouter à la sélection, ou l'en retirer.
    Mark(u32),
    /// Maj+clic dans l'arborescence : ajouter à la sélection les lignes entre l'élément
    /// sélectionné et celui-ci.
    MarkRange(u32),
    /// Rescanner ce dossier seulement.
    Refresh(u32),
    /// Afficher l'aperçu de cet élément.
    Preview(u32),
    /// Renommer (F2).
    Rename(u32),
    /// Exclure ce dossier des analyses.
    Exclude(u32),
    /// Exporter ce dossier en CSV.
    Export(u32),
}

/// `marked` : l'élément est dans la sélection.
pub fn context_items(ui: &mut egui::Ui, tree: &Tree, n: u32, marked: bool, acts: &mut Vec<Action>) {
    let kind = tree.kind(n);
    let mut item = |ui: &mut egui::Ui, button: egui::Button, act: Action| {
        if ui.add(button).clicked() {
            acts.push(act);
            ui.close();
        }
    };
    ui.set_min_width(220.0);
    ui.label(RichText::new(tree.name(n)).strong());
    ui.label(
        RichText::new(fmt_size(tree.size(n)))
            .size(12.0)
            .color(MUTED),
    );
    ui.separator();
    if tree.has_kids(n) {
        item(ui, egui::Button::new(tr("Zoomer ici")), Action::Go(n));
    }
    item(
        ui,
        egui::Button::new(tr("Ouvrir dans l'Explorateur")),
        Action::Open(n),
    );
    if kind != Kind::Files {
        item(
            ui,
            egui::Button::new(tr("Afficher dans l'Explorateur")),
            Action::Reveal(n),
        );
    }
    item(
        ui,
        egui::Button::new(tr("Copier le chemin")),
        Action::Copy(n),
    );
    item(
        ui,
        egui::Button::new(tr("Aperçu")).shortcut_text(tr("Espace")),
        Action::Preview(n),
    );
    if kind == Kind::Dir && !tree.method.is_image() {
        item(
            ui,
            egui::Button::new(tr("Rafraîchir ce dossier")).shortcut_text("F5"),
            Action::Refresh(n),
        );
    }
    if kind == Kind::Dir {
        item(
            ui,
            egui::Button::new(tr("Exporter en CSV…")),
            Action::Export(n),
        );
    }
    if kind == Kind::Dir && n != 0 {
        item(
            ui,
            egui::Button::new(tr("Exclure des analyses")),
            Action::Exclude(n),
        )
    }
    if kind == Kind::File && !tree.method.is_image() && has_vhdx_ext(Path::new(tree.name(n))) {
        item(
            ui,
            egui::Button::new(tr("Analyser le contenu (ext4)")),
            Action::ScanInside(n),
        );
    }
    if tree.can_delete(n) {
        item(
            ui,
            egui::Button::new(tr("Renommer")).shortcut_text("F2"),
            Action::Rename(n),
        );
        ui.separator();
        let label = if marked {
            tr("Retirer de la sélection")
        } else {
            tr("Ajouter à la sélection")
        };
        item(
            ui,
            egui::Button::new(label).shortcut_text(tr("M ou Ctrl+clic")),
            Action::Mark(n),
        );
        item(
            ui,
            egui::Button::new(tr("Envoyer à la Corbeille")).shortcut_text(tr("Suppr")),
            Action::AskDelete(n, true),
        );
        let permanent =
            egui::Button::new(RichText::new(tr("Supprimer définitivement")).color(DANGER))
                .shortcut_text(tr("Maj+Suppr"));
        item(ui, permanent, Action::AskDelete(n, false));
    }
}
