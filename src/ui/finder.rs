//! Barre « Filtrer ou chercher » au-dessus de la carte : le texte filtre la carte
//! (`diskray::filter`) et la liste déroulante mène aux éléments trouvés.

use super::style::{ACCENT, DANGER, MUTED, PANEL, TEXT};
use super::widgets;
use diskray::filter::Mask;
use diskray::i18n::{fmt_count, fmt_size, tr, trf};
use diskray::tree::{Kind, Tree};
use eframe::egui::{
    self, Align2, CornerRadius, FontId, Frame, Margin, RichText, Sense, Stroke, Vec2,
};

/// Ce que l'utilisateur a demandé dans la barre de filtre.
#[derive(Default)]
pub struct Out {
    /// Élément à rejoindre (Entrée ou clic dans la liste).
    pub jump: Option<u32>,
    /// Mettre les résultats dans la sélection.
    pub to_basket: bool,
    /// Vérifier les doublons par empreinte.
    pub verify: bool,
    /// Supprimer les dossiers vides trouvés.
    pub delete_empty: bool,
}

#[derive(Default)]
pub struct Finder {
    pub text: String,
    /// Ligne choisie dans la liste des résultats.
    cursor: usize,
    focus_next: bool,
    /// La souris est sur la liste : elle reste ouverte même si le champ perd le focus.
    over_list: bool,
}

/// Loupe dessinée (pas de police d'emoji).
fn magnifier(p: &egui::Painter, c: egui::Pos2, col: egui::Color32) {
    p.circle_stroke(c - Vec2::splat(1.5), 5.0, Stroke::new(1.6, col));
    p.line_segment(
        [c + Vec2::splat(2.2), c + Vec2::splat(6.0)],
        Stroke::new(2.0, col),
    );
}

impl Finder {
    /// Ctrl+F : place le curseur dans le champ.
    pub fn focus(&mut self) {
        self.focus_next = true;
    }

    /// Dessine la barre. `busy` : une vérification des doublons ou une suppression est en
    /// cours.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        tree: &Tree,
        mask: Option<&Mask>,
        error: Option<&str>,
        busy: bool,
    ) -> Out {
        let mut jump = None;
        let mut to_basket = false;
        let mut verify = false;
        let mut delete_empty = false;
        let id = egui::Id::unique("filtre");
        let bar = Frame::new()
            .fill(PANEL)
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin {
                left: 8,
                right: 6,
                top: 3,
                bottom: 3,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(16.0, 22.0), Sense::hover());
                    magnifier(ui.painter(), r.center(), MUTED);
                    let hits = mask.map_or(&[][..], |m| &m.hits[..]);
                    // Flèches et Entrée pour la liste, avant que le champ ne les prenne.
                    let focused = ui.memory(|m| m.has_focus(id));
                    if focused && !hits.is_empty() {
                        ui.input_mut(|i| {
                            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                                self.cursor = (self.cursor + 1).min(hits.len() - 1);
                            }
                            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                                self.cursor = self.cursor.saturating_sub(1);
                            }
                        });
                    }
                    let right = if mask.is_some_and(|m| (m.dups && !m.verified) || m.empty) {
                        380.0
                    } else {
                        230.0
                    };
                    let te = ui.add(
                        egui::TextEdit::singleline(&mut self.text)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .hint_text(tr("Filtrer ou chercher : steam, *.mp4|*.mkv, >1Go, >2ans…  (Ctrl+F)"))
                            .desired_width((ui.available_width() - right).max(80.0)),
                    );
                    if self.focus_next {
                        te.request_focus();
                        self.focus_next = false;
                    }
                    if te.changed() {
                        self.cursor = 0;
                    }
                    let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if enter && let Some(&n) = hits.get(self.cursor) {
                        jump = Some(n);
                    }
                    if te.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        if self.text.is_empty() {
                            te.surrender_focus();
                        } else {
                            self.text.clear();
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let help = ui.add(egui::Label::new(RichText::new(" ? ").color(MUTED)).sense(Sense::hover()));
                        help.on_hover_text(tr(
                            "Filtrer ou chercher, termes combinés :\n• steam : nom qui contient « steam »\n• \"Temp\" : nom exact\n• *.mp4|*.mkv : motifs, | pour « ou »\n• >1Go, <500Mo : taille\n• >2ans, <3mois : plus vieux, plus récent que\n• :vides : dossiers sans aucun fichier\n• :doublons : gros fichiers (256 Mo et plus) de même taille, à vérifier par empreinte\nCe qui ne correspond pas s'efface. ↑ ↓ puis Entrée : aller à un résultat. Échap : effacer.",
                        ));
                        if !self.text.is_empty()
                            && ui
                                .add(egui::Button::new(RichText::new("×").size(16.0)).frame(false))
                                .on_hover_text(tr("Effacer le filtre (Échap)"))
                                .clicked()
                        {
                            self.text.clear();
                        }
                        if let Some(e) = error {
                            ui.label(RichText::new(trf("Terme incompris : {}", &[&e])).size(12.5).color(DANGER));
                        } else if let Some(m) = mask {
                            let deletable = m.hits.iter().any(|&n| tree.can_delete(n));
                            if m.count > 0 && m.dups && !m.verified {
                                let b = ui
                                    .add_enabled(!busy, egui::Button::new(RichText::new(tr("Vérifier par empreinte")).size(12.5)).frame(false))
                                    .on_hover_text(tr("Lit les fichiers de même taille (quel que soit le nom) et ne garde que ceux au contenu identique (SHA-256). Les fichiers OneDrive en ligne uniquement ne sont pas téléchargés."));
                                verify = b.clicked();
                            }
                            if m.count > 0 && m.empty {
                                let b = ui
                                    .add_enabled(!busy, egui::Button::new(RichText::new(tr("Supprimer les dossiers vides")).size(12.5)).frame(false))
                                    .on_hover_text(tr("Chaque dossier est vérifié de nouveau sur le disque. Ceux qui contiennent un fichier, une jonction ou un lien sont gardés, comme les dossiers du système."));
                                delete_empty = b.clicked();
                            }
                            if m.count > 0
                                && !m.empty
                                && deletable
                                && ui
                                    .add(egui::Button::new(RichText::new(tr("Tout sélectionner")).size(12.5)).frame(false))
                                    .on_hover_text(if m.dups {
                                        tr("Ajoute à la sélection les copies en trop, pas l'original (le plus ancien)")
                                    } else {
                                        tr("Ajoute à la sélection les éléments trouvés (200 au plus)")
                                    })
                                    .clicked()
                            {
                                to_basket = true;
                            }
                            let t = if m.count == 0 {
                                tr("rien trouvé").to_string()
                            } else if m.dups && m.verified && m.count == 1 {
                                trf("1 copie confirmée · {} récupérables", &[&fmt_size(m.total)])
                            } else if m.dups && m.verified {
                                trf("{} copies confirmées · {} récupérables", &[&fmt_count(m.count), &fmt_size(m.total)])
                            } else if m.dups && m.count == 1 {
                                trf("1 copie probable · {}", &[&fmt_size(m.total)])
                            } else if m.dups {
                                trf("{} copies probables · {}", &[&fmt_count(m.count), &fmt_size(m.total)])
                            } else if m.empty && m.count == 1 {
                                tr("1 dossier vide").to_string()
                            } else if m.empty {
                                trf("{} dossiers vides", &[&fmt_count(m.count)])
                            } else if m.count == 1 {
                                trf("1 élément · {}", &[&fmt_size(m.total)])
                            } else {
                                trf("{} éléments · {}", &[&fmt_count(m.count), &fmt_size(m.total)])
                            };
                            ui.label(RichText::new(t).size(12.5).color(ACCENT));
                        }
                    });
                    te
                })
                .inner
            });
        let te = bar.inner;

        // Liste des éléments trouvés, sous la barre.
        let hits = mask.map_or(&[][..], |m| &m.hits[..]);
        let show_list = (te.has_focus() || self.over_list) && !hits.is_empty();
        self.over_list = false;
        if show_list {
            let r = bar.response.rect;
            let area = egui::Area::new(egui::Id::unique("filtre-liste"))
                .order(egui::Order::Foreground)
                .fixed_pos(r.left_bottom() + Vec2::new(0.0, 4.0))
                .show(ui.ctx(), |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_width(r.width() - 16.0);
                        egui::ScrollArea::vertical()
                            .max_height(320.0)
                            .show(ui, |ui| {
                                for (i, &n) in hits.iter().enumerate() {
                                    let (row, resp) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), 38.0),
                                        Sense::click(),
                                    );
                                    let p = ui.painter_at(row);
                                    if i == self.cursor || resp.hovered() {
                                        p.rect_filled(
                                            row,
                                            CornerRadius::same(4),
                                            egui::Color32::from_gray(0x33),
                                        );
                                    }
                                    if i == self.cursor
                                        && resp.ctx.input(|i| {
                                            i.key_down(egui::Key::ArrowDown)
                                                || i.key_down(egui::Key::ArrowUp)
                                        })
                                    {
                                        resp.scroll_to_me(None);
                                    }
                                    let kind = tree.kind(n);
                                    widgets::icon(
                                        &p,
                                        row.left_top() + Vec2::new(8.0, 11.0),
                                        kind,
                                        MUTED,
                                    );
                                    let name = if kind == Kind::Files {
                                        tr("[fichiers]")
                                    } else {
                                        tree.name(n)
                                    };
                                    p.text(
                                        row.left_top() + Vec2::new(32.0, 3.0),
                                        Align2::LEFT_TOP,
                                        name,
                                        FontId::proportional(13.5),
                                        TEXT,
                                    );
                                    p.text(
                                        row.left_top() + Vec2::new(32.0, 21.0),
                                        Align2::LEFT_TOP,
                                        tree.path(tree.parent(n)),
                                        FontId::proportional(11.5),
                                        MUTED,
                                    );
                                    p.text(
                                        row.right_center() - Vec2::new(8.0, 0.0),
                                        Align2::RIGHT_CENTER,
                                        fmt_size(tree.size(n)),
                                        FontId::proportional(13.0),
                                        TEXT,
                                    );
                                    if resp.clicked() {
                                        jump = Some(n);
                                    }
                                }
                            });
                    });
                });
            self.over_list = area.response.contains_pointer();
        }
        if jump.is_some() {
            self.over_list = false;
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        Out {
            jump,
            to_basket,
            verify,
            delete_empty,
        }
    }
}
