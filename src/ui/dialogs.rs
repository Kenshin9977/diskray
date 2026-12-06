//! Confirmation de suppression et liste des dossiers inaccessibles.

use super::style::{ACCENT, BUTTON, DANGER, LINE, MUTED, PANEL, WARN};
use diskray::i18n::{fmt_count, tr, trf};
use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke, Vec2};

/// Fenêtre modale « Supprimer ? ». Some(true) : confirmé, Some(false) : annulé, None : en attente.
pub fn confirm_delete(ctx: &egui::Context, path: &str, what: &str, recycle: bool) -> Option<bool> {
    let mut answer = None;
    let m = egui::Modal::new(egui::Id::unique("confirm-delete"))
        .frame(
            Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18)),
        )
        .show(ctx, |ui| {
            ui.set_width(460.0);
            let title = if recycle {
                tr("Envoyer à la Corbeille ?")
            } else {
                tr("Supprimer définitivement ?")
            };
            ui.label(RichText::new(title).size(17.0).strong());
            ui.add_space(8.0);
            ui.label(RichText::new(path).monospace().size(12.5));
            ui.add_space(4.0);
            ui.label(RichText::new(what).color(MUTED));
            if !recycle {
                ui.add_space(6.0);
                ui.label(RichText::new(tr("Cette action est irréversible.")).color(DANGER));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if recycle {
                        tr("Envoyer à la Corbeille")
                    } else {
                        tr("Supprimer")
                    };
                    let fill = if recycle {
                        ACCENT.linear_multiply(0.55)
                    } else {
                        DANGER.linear_multiply(0.7)
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(label).strong())
                                .fill(fill)
                                .min_size(Vec2::new(0.0, 30.0)),
                        )
                        .clicked()
                    {
                        answer = Some(true);
                    }
                    if ui
                        .add(
                            egui::Button::new(tr("Annuler"))
                                .fill(BUTTON)
                                .min_size(Vec2::new(0.0, 30.0)),
                        )
                        .clicked()
                    {
                        answer = answer.or(Some(false));
                    }
                });
            });
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                answer = Some(true);
            }
        });
    if m.should_close() {
        answer = answer.or(Some(false));
    }
    answer
}

/// Dossiers impossibles à lire (chemin, raison), regroupés par raison. false quand on la ferme.
pub fn denied_window(ctx: &egui::Context, list: &[(String, String)]) -> bool {
    let mut open = true;
    let mut copy = false;
    egui::Window::new(trf("Dossiers inaccessibles ({})", &[&fmt_count(list.len() as u64)]))
        .id(egui::Id::unique("denied-window"))
        .open(&mut open)
        .default_size([760.0, 460.0])
        .collapsible(false)
        .show(ctx, |ui| {
            let mut by: Vec<(&str, usize)> = Vec::new();
            for (_, r) in list {
                match by.iter_mut().find(|(k, _)| *k == r.as_str()) {
                    Some(e) => e.1 += 1,
                    None => by.push((r.as_str(), 1)),
                }
            }
            by.sort_by_key(|a| std::cmp::Reverse(a.1));
            for (r, c) in &by {
                ui.label(RichText::new(format!("{c} × {r}")).color(WARN));
            }
            ui.label(
                RichText::new(tr("Sans droits admin, ces dossiers ne sont pas comptés. Les tailles au-dessus d'eux sont donc des minimums."))
                    .size(12.0)
                    .color(MUTED),
            );
            ui.horizontal(|ui| {
                if ui.button(tr("Copier la liste")).clicked() {
                    copy = true;
                }
            });
            ui.separator();
            egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, 20.0, list.len(), |ui, range| {
                for (p, r) in &list[range] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(r).size(12.0).color(WARN));
                        ui.label(RichText::new(p).size(12.5));
                    });
                }
            });
        });
    if copy {
        ctx.copy_text(list.iter().map(|(p, r)| format!("{p}\t{r}\n")).collect());
    }
    open
}
