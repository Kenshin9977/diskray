//! Confirmation de suppression, suppressions bloquées et liste des dossiers inaccessibles.

use super::style::{ACCENT, BUTTON, DANGER, LINE, MUTED, PANEL, TEXT, WARN};
use diskray::blocked::{Fix, Why};
use diskray::i18n::{fmt_count, tr, trf};
use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke, Vec2};

/// Fenêtre modale « Supprimer ? ». Some(true) : confirmé, Some(false) : annulé, None : en attente.
pub fn confirm_delete(
    ctx: &egui::Context,
    path: &str,
    what: &str,
    warning: Option<&str>,
    recycle: bool,
) -> Option<bool> {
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
            if let Some(w) = warning {
                ui.add_space(6.0);
                ui.label(RichText::new(w).color(WARN));
            }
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

/// Fenêtre « Renommer ». Some(true) : valider, Some(false) : annuler, None : en attente.
pub fn rename(
    ctx: &egui::Context,
    old: &str,
    name: &mut String,
    error: Option<&str>,
) -> Option<bool> {
    let mut answer = None;
    let m = egui::Modal::new(egui::Id::unique("rename"))
        .frame(
            Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18)),
        )
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(tr("Renommer")).size(17.0).strong());
            ui.add_space(4.0);
            ui.label(RichText::new(old).color(MUTED).size(12.5));
            ui.add_space(8.0);
            let id = egui::Id::unique("rename-field");
            let first =
                !ui.memory(|m| m.has_focus(id)) && ui.data(|d| d.get_temp::<bool>(id).is_none());
            let mut out = egui::TextEdit::singleline(name)
                .id(id)
                .desired_width(f32::INFINITY)
                .show(ui);
            if first {
                ui.data_mut(|d| d.insert_temp(id, true));
                out.response.request_focus();
                // Nom sélectionné sans l'extension, comme dans l'Explorateur.
                let end = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
                let end = name[..end].chars().count();
                out.state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(end),
                    )));
                out.state.store(ui.ctx(), id);
            }
            if let Some(e) = error {
                ui.add_space(4.0);
                ui.label(RichText::new(e).color(DANGER).size(12.5));
            }
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new(tr("Renommer")).strong())
                            .fill(ACCENT.linear_multiply(0.55))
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
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                answer = Some(true);
            }
        });
    if m.should_close() {
        answer = answer.or(Some(false));
    }
    if answer.is_some() {
        ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique("rename-field")));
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

/// Ce que l'utilisateur demande depuis la fenêtre des suppressions bloquées.
pub enum BlockedAction {
    /// Supprimer à nouveau l'élément n° i de la liste.
    Retry(usize),
    /// Supprimer définitivement l'élément n° i en passant outre ses droits (admin).
    Force(usize),
    Admin,
    VirtualMemory,
    Copy(String),
}

/// Suppressions qui ont échoué : pourquoi, le risque, et comment faire. false quand on la ferme.
pub fn blocked_window(
    ctx: &egui::Context,
    list: &[Why],
    armed: &mut Option<usize>,
) -> (bool, Option<BlockedAction>) {
    let mut open = true;
    let mut action = None;
    egui::Window::new(trf("Suppression impossible ({})", &[&list.len()]))
        .id(egui::Id::unique("blocked-window"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .default_width(620.0)
        .collapsible(false)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(520.0)
                .show(ui, |ui| {
                    for (i, w) in list.iter().enumerate() {
                        if i > 0 {
                            ui.separator();
                        }
                        ui.label(RichText::new(&w.path).monospace().size(12.5));
                        ui.add_space(4.0);
                        ui.label(RichText::new(&w.reason).color(WARN));
                        if !w.risk.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(tr("Avant de supprimer"))
                                    .size(12.0)
                                    .strong()
                                    .color(MUTED),
                            );
                            ui.label(&w.risk);
                        }
                        if !w.todo.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(tr("Comment faire"))
                                    .size(12.0)
                                    .strong()
                                    .color(MUTED),
                            );
                            ui.label(&w.todo);
                        }
                        if !w.command.is_empty() {
                            Frame::new()
                                .fill(BUTTON)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(&w.command).monospace().size(12.5));
                                });
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button(tr("Réessayer")).clicked() {
                                action = Some(BlockedAction::Retry(i));
                            }
                            // En admin, au lieu des commandes : un seul passage, sans changer les droits.
                            if w.command.starts_with("takeown") {
                                let danger = |s: &str| {
                                    egui::Button::new(RichText::new(s).color(TEXT)).fill(DANGER.linear_multiply(0.7))
                                };
                                if *armed == Some(i) {
                                    if ui.add(danger(tr("Confirmer : supprimer définitivement"))).clicked() {
                                        action = Some(BlockedAction::Force(i));
                                    }
                                    if ui.button(tr("Annuler")).clicked() {
                                        *armed = None;
                                    }
                                } else if ui
                                    .add(danger(tr("Supprimer en forçant")))
                                    .on_hover_text(tr("Supprime définitivement, sans passer par la Corbeille ni changer les droits : diskray utilise le droit de restauration de l'admin, comme une sauvegarde. Plus rapide que les commandes, avec la progression."))
                                    .clicked()
                                {
                                    *armed = Some(i);
                                }
                            }
                            match w.fix {
                                Fix::Admin => {
                                    if ui.button(tr("Relancer en admin")).clicked() {
                                        action = Some(BlockedAction::Admin);
                                    }
                                }
                                Fix::VirtualMemory => {
                                    if ui
                                        .button(tr("Ouvrir les réglages de performances"))
                                        .clicked()
                                    {
                                        action = Some(BlockedAction::VirtualMemory);
                                    }
                                }
                                Fix::Command => {
                                    if ui.button(tr("Copier la commande")).clicked() {
                                        action = Some(BlockedAction::Copy(w.command.clone()));
                                    }
                                }
                                Fix::None => {}
                            }
                            if w.error != w.reason && !w.error.is_empty() {
                                ui.label(RichText::new(&w.error).size(11.5).color(MUTED));
                            }
                        });
                    }
                });
        });
    (open, action)
}
