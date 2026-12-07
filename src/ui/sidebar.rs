//! Barre latérale : lecteurs, distributions WSL, dossier à analyser, sélection, pistes
//! de ménage, types de fichiers, vue, couleurs, mode de taille, langue, mises à jour.

use super::palette::{ColorBy, age_ramp};
use super::partition::Mode;
use super::style::{ACCENT, BG, DANGER, MUTED, PANEL, TEXT};
use super::widgets::{self, heading};
use diskray::filter::Tip;
use diskray::i18n::{self, Lang, fmt_count, fmt_size, tr, trf};
use diskray::linux::Distro;
use diskray::sys::Drive;
use diskray::tree::{Ext, ExtStat, Tree, ext_str};
use eframe::egui::{self, CornerRadius, Frame, Margin, Pos2, RichText, Sense, Vec2};
use std::path::PathBuf;

/// Ce que l'utilisateur a demandé dans la barre latérale.
#[derive(Default)]
pub struct Requests {
    pub scan: Option<PathBuf>,
    /// Nouveau mode « taille sur le disque ».
    pub on_disk: Option<bool>,
    pub lang: Option<Lang>,
    pub mode: Option<Mode>,
    pub color_by: Option<ColorBy>,
    /// Nouveau texte du filtre.
    pub filter: Option<String>,
    pub unmark: Option<u32>,
    pub clear_basket: bool,
    /// `Some(true)` : vers la Corbeille ; `Some(false)` : définitivement.
    pub delete_basket: Option<bool>,
    /// Aller à cet élément (clic dans la sélection).
    pub goto: Option<u32>,
    pub all_types: bool,
    /// Nouvelle valeur de « Vérifier au démarrage ».
    pub update_check: Option<bool>,
    /// Nouvelle valeur de « Garder les analyses entre deux lancements ».
    pub keep_scans: Option<bool>,
    pub forget_scans: bool,
    pub check_now: bool,
}

pub struct Sidebar<'a> {
    pub drives: &'a [Drive],
    pub distros: &'a [Distro],
    /// Cible du scan affiché ou en cours, en majuscules.
    pub current: Option<String>,
    pub path_input: &'a mut String,
    /// Mode de taille de l'arbre affiché (None : pas d'arbre).
    pub on_disk: Option<bool>,
    pub mode: Mode,
    pub color_by: ColorBy,
    pub tree: Option<&'a Tree>,
    pub basket: &'a [u32],
    pub tips: &'a [Tip],
    /// Texte actuel du filtre : la piste ou le type correspondant est surligné.
    pub filter: &'a str,
    /// Vérification des mises à jour au démarrage.
    pub update_check: bool,
    pub keep_scans: bool,
    /// Lancé en admin : les analyses ne sont pas enregistrées.
    pub elevated: bool,
    /// Types de fichiers du dossier affiché, et son nom s'il n'est pas la racine
    /// (estimation).
    pub exts: &'a [(Ext, ExtStat)],
    pub exts_folder: Option<&'a str>,
}

/// Ligne cliquable : libellé, taille à droite, barre de proportion dessous.
fn stat_row(ui: &mut egui::Ui, label: &str, size: u64, frac: f32, active: bool) -> egui::Response {
    let w = ui.available_width() - 4.0;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
    let p = ui.painter_at(r);
    if active || resp.hovered() {
        p.rect_filled(
            r,
            CornerRadius::same(4),
            if active {
                PANEL
            } else {
                BG.gamma_multiply(1.4)
            },
        );
    }
    let sz = fmt_size(size);
    let font = egui::FontId::proportional(12.5);
    let sw = p.layout_no_wrap(sz.clone(), font.clone(), TEXT).size().x;
    p.text(
        Pos2::new(r.max.x - 4.0, r.min.y + 11.0),
        egui::Align2::RIGHT_CENTER,
        sz,
        font.clone(),
        MUTED,
    );
    super::map_view::text_fit(
        &p,
        Pos2::new(r.min.x + 4.0, r.min.y + 11.0),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        if active { ACCENT } else { TEXT },
        w - sw - 14.0,
    );
    let bar = egui::Rect::from_min_size(
        Pos2::new(r.min.x + 4.0, r.max.y - 4.0),
        Vec2::new(w - 8.0, 2.0),
    );
    widgets::bar(
        &p,
        bar,
        frac.clamp(1.0 / bar.width(), 1.0),
        if active {
            ACCENT
        } else {
            MUTED.gamma_multiply(0.6)
        },
    );
    resp
}

impl Sidebar<'_> {
    pub fn show(mut self, ui: &mut egui::Ui) -> Requests {
        let mut req = Requests::default();
        egui::Panel::left("side")
            .resizable(false)
            .exact_size(220.0)
            .frame(Frame::new().fill(BG).inner_margin(Margin {
                left: 10,
                right: 10,
                top: 4,
                bottom: 8,
            }))
            .show(ui, |ui| {
                // Défile si la fenêtre est trop basse pour tout montrer.
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.drives(ui, &mut req);
                        self.distros(ui, &mut req);
                        self.folder(ui, &mut req);
                        self.basket(ui, &mut req);
                        self.tips(ui, &mut req);
                        self.types(ui, &mut req);
                        self.display(ui, &mut req);
                        self.size_mode(ui, &mut req);
                        language(ui, &mut req);
                        self.saved_scans(ui, &mut req);
                        self.updates(ui, &mut req);
                    });
            });
        req
    }

    fn is_current(&self, p: &str) -> bool {
        self.current.as_deref() == Some(p.to_uppercase().as_str())
    }

    fn drives(&self, ui: &mut egui::Ui, req: &mut Requests) {
        heading(ui, tr("Lecteurs"));
        ui.add_space(2.0);
        for d in self.drives {
            if widgets::drive_row(ui, d, self.is_current(&d.root))
                .on_hover_text(trf("Analyser {}", &[&d.root]))
                .clicked()
            {
                req.scan = Some(PathBuf::from(&d.root));
            }
        }
        let local: Vec<&Drive> = self
            .drives
            .iter()
            .filter(|d| !d.removable && !d.network)
            .collect();
        if local.len() > 1 {
            let all = Drive {
                root: diskray::scan::ALL_DRIVES.into(),
                label: tr("Tous les lecteurs").into(),
                total: local.iter().map(|d| d.total).sum(),
                free: local.iter().map(|d| d.free).sum(),
                removable: false,
                network: false,
                fs: String::new(),
            };
            let names: Vec<&str> = local.iter().map(|d| &d.root[..2]).collect();
            if widgets::drive_row(ui, &all, self.is_current(&all.root))
                .on_hover_text(trf("Analyser {} en même temps", &[&names.join(" ")]))
                .clicked()
            {
                req.scan = Some(PathBuf::from(&all.root));
            }
        }
    }

    fn distros(&self, ui: &mut egui::Ui, req: &mut Requests) {
        if self.distros.is_empty() {
            return;
        }
        ui.add_space(8.0);
        heading(ui, "Linux (WSL)");
        for d in self.distros {
            let active = self.is_current(&d.vhdx.to_string_lossy());
            if widgets::distro_row(ui, d, active)
                .on_hover_text(d.vhdx.display().to_string())
                .clicked()
            {
                req.scan = Some(d.vhdx.clone());
            }
        }
    }

    fn folder(&mut self, ui: &mut egui::Ui, req: &mut Requests) {
        ui.add_space(10.0);
        heading(ui, tr("Dossier"));
        let r = ui.add(
            egui::TextEdit::singleline(self.path_input)
                .hint_text(tr("C:\\chemin\\…"))
                .desired_width(f32::INFINITY),
        );
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let button = egui::Button::new(tr("Analyser ce dossier"))
            .fill(PANEL)
            .min_size(Vec2::new(ui.available_width(), 28.0));
        if (ui.add(button).clicked() || enter) && !self.path_input.trim().is_empty() {
            req.scan = Some(PathBuf::from(self.path_input.trim()));
        }
    }

    /// Sélection : éléments marqués pour une seule suppression.
    fn basket(&self, ui: &mut egui::Ui, req: &mut Requests) {
        let Some(t) = self.tree else { return };
        if self.basket.is_empty() {
            return;
        }
        let total: u64 = self.basket.iter().map(|&n| t.size(n)).sum();
        ui.add_space(14.0);
        heading(ui, &trf("Sélection · {}", &[&fmt_size(total)]));
        for &n in self.basket {
            ui.horizontal(|ui| {
                let x = ui.add(egui::Button::new(RichText::new("×").color(MUTED)).frame(false));
                if x.on_hover_text(tr("Retirer de la sélection")).clicked() {
                    req.unmark = Some(n);
                }
                let r = stat_row(
                    ui,
                    t.name(n),
                    t.size(n),
                    (t.size(n) as f64 / total.max(1) as f64) as f32,
                    false,
                );
                if r.on_hover_text(t.path(n)).clicked() {
                    req.goto = Some(n);
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Vider")).clicked() {
                req.clear_basket = true;
            }
            let del = egui::Button::new(RichText::new(tr("Envoyer à la Corbeille")).color(DANGER))
                .fill(PANEL);
            if ui.add(del).clicked() {
                req.delete_basket = Some(true);
            }
        });
        ui.horizontal(|ui| {
            let del =
                egui::Button::new(RichText::new(tr("Supprimer définitivement")).color(DANGER))
                    .fill(PANEL);
            if ui
                .add(del)
                .on_hover_text(tr("Sans passer par la Corbeille (Maj+Suppr)"))
                .clicked()
            {
                req.delete_basket = Some(false);
            }
        });
    }

    /// Pistes de ménage : un clic applique le filtre correspondant.
    fn tips(&self, ui: &mut egui::Ui, req: &mut Requests) {
        let Some(t) = self.tree else { return };
        if self.tips.is_empty() {
            return;
        }
        ui.add_space(14.0);
        heading(ui, tr("Pistes de ménage"));
        let top = self.tips[0].total.max(1) as f64;
        for tip in self.tips.iter().take(7) {
            let active = self.filter == tip.filter;
            let r = stat_row(
                ui,
                tr(tip.label),
                tip.total,
                (tip.total as f64 / top) as f32,
                active,
            );
            let r = r.on_hover_text(trf(
                "{} éléments · {} % de l'analyse
Clic : filtrer la carte ({})",
                &[
                    &fmt_count(tip.count),
                    &i18n::fnum(tip.total as f64 * 100.0 / t.size(0).max(1) as f64, 1),
                    &tip.filter,
                ],
            ));
            if r.clicked() {
                req.filter = Some(if active {
                    String::new()
                } else {
                    tip.filter.clone()
                });
            }
        }
    }

    /// Plus gros types de fichiers du dossier affiché.
    fn types(&self, ui: &mut egui::Ui, req: &mut Requests) {
        if self.tree.is_none() || self.exts.is_empty() {
            return;
        }
        ui.add_space(14.0);
        heading(ui, tr("Types de fichiers"));
        if let Some(f) = self.exts_folder {
            ui.label(RichText::new(trf("Dans {} · estimation", &[&f])).size(12.0).color(MUTED))
                .on_hover_text(tr(
                    "Les gros fichiers (256 Mo et plus) sont comptés exactement. Les petits fichiers d'un dossier comptent pour son extension majoritaire.",
                ));
        }
        let top = self.exts[0].1.size.max(1) as f64;
        for (e, st) in self.exts.iter().take(6) {
            let name = ext_str(e);
            let (label, filter) = if name.is_empty() {
                (tr("(sans extension)").to_string(), None)
            } else {
                (format!(".{name}"), Some(format!("*.{name}")))
            };
            let active = filter.as_deref() == Some(self.filter);
            let r = stat_row(ui, &label, st.size, (st.size as f64 / top) as f32, active)
                .on_hover_text(trf(
                    "{} fichiers · clic : les montrer sur la carte",
                    &[&fmt_count(st.files)],
                ));
            if r.clicked()
                && let Some(f) = filter
            {
                req.filter = Some(if active { String::new() } else { f });
            }
        }
        if ui
            .add(
                egui::Button::new(RichText::new(tr("Tous les types…")).size(12.5).color(MUTED))
                    .frame(false),
            )
            .clicked()
        {
            req.all_types = true;
        }
    }

    /// Vue (carte, anneaux, bandes) et ce que dit la couleur.
    fn display(&self, ui: &mut egui::Ui, req: &mut Requests) {
        if self.on_disk.is_none() {
            return;
        }
        ui.add_space(14.0);
        heading(ui, tr("Vue"));
        let mut m = self.mode;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut m, Mode::Map, tr("Carte"));
            ui.selectable_value(&mut m, Mode::Rings, tr("Anneaux"));
            ui.selectable_value(&mut m, Mode::Bands, tr("Bandes"));
        });
        if m != self.mode {
            req.mode = Some(m);
        }
        ui.add_space(8.0);
        heading(ui, tr("Couleur"));
        let mut c = self.color_by;
        ui.radio_value(&mut c, ColorBy::Folder, tr("Par dossier"));
        ui.radio_value(&mut c, ColorBy::Age, tr("Par âge"))
            .on_hover_text(tr(
                "Date de la dernière modification : récent en gris, ancien en ambre vif",
            ));
        if c != self.color_by {
            req.color_by = Some(c);
        }
        if self.color_by == ColorBy::Age {
            // Légende : dégradé du récent vers l'ancien.
            let (r, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width() - 8.0, 10.0), Sense::hover());
            let ramp = age_ramp();
            let mut mesh = egui::Mesh::default();
            for (i, w) in ramp.windows(2).enumerate() {
                let x0 = r.min.x + r.width() * i as f32 / 3.0;
                let x1 = r.min.x + r.width() * (i + 1) as f32 / 3.0;
                let b = mesh.vertices.len() as u32;
                mesh.colored_vertex(Pos2::new(x0, r.min.y), w[0]);
                mesh.colored_vertex(Pos2::new(x1, r.min.y), w[1]);
                mesh.colored_vertex(Pos2::new(x1, r.max.y), w[1]);
                mesh.colored_vertex(Pos2::new(x0, r.max.y), w[0]);
                mesh.add_triangle(b, b + 1, b + 2);
                mesh.add_triangle(b, b + 2, b + 3);
            }
            ui.painter().add(egui::Shape::mesh(mesh));
            ui.painter().rect_stroke(
                r,
                CornerRadius::same(2),
                egui::Stroke::new(1.0, BG),
                egui::StrokeKind::Outside,
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("récent")).size(12.0).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(tr("plus de 5 ans")).size(12.0).color(MUTED));
                });
            });
        }
    }

    fn saved_scans(&self, ui: &mut egui::Ui, req: &mut Requests) {
        ui.add_space(14.0);
        heading(ui, tr("Analyses"));
        let mut v = self.keep_scans;
        let hint = if self.elevated {
            tr(
                "Lancé en admin : les analyses ne sont pas enregistrées (elles contiennent des dossiers que vous ne pouvez pas lire sans admin).",
            )
        } else {
            tr(
                "Rouvre un lecteur sans attendre au lancement suivant ; le journal NTFS dit ce qui a changé entre-temps. Environ 12 Mo par lecteur, dans votre profil. Les analyses faites en admin ne sont pas enregistrées.",
            )
        };
        if ui
            .checkbox(&mut v, tr("Garder entre deux lancements"))
            .on_hover_text(hint)
            .changed()
        {
            req.keep_scans = Some(v);
        }
        if ui.button(tr("Effacer les analyses enregistrées")).clicked() {
            req.forget_scans = true;
        }
    }

    fn updates(&self, ui: &mut egui::Ui, req: &mut Requests) {
        ui.add_space(14.0);
        heading(ui, tr("Mises à jour"));
        let mut v = self.update_check;
        if ui.checkbox(&mut v, tr("Vérifier au démarrage")).changed() {
            req.update_check = Some(v);
        }
        ui.label(
            RichText::new(trf("Version {}", &[&diskray::update::VERSION]))
                .size(12.0)
                .color(MUTED),
        );
        if ui.button(tr("Vérifier maintenant")).clicked() {
            req.check_now = true;
        }
    }

    fn size_mode(&self, ui: &mut egui::Ui, req: &mut Requests) {
        let Some(mut v) = self.on_disk else { return };
        ui.add_space(14.0);
        heading(ui, tr("Taille affichée"));
        ui.radio_value(&mut v, false, tr("Taille des fichiers"));
        ui.radio_value(&mut v, true, tr("Taille sur le disque")).on_hover_text(tr(
            "Place réellement occupée : tient compte de la compression NTFS, des fichiers creux et des fichiers OneDrive en ligne uniquement",
        ));
        if Some(v) != self.on_disk {
            req.on_disk = Some(v);
        }
    }
}

fn language(ui: &mut egui::Ui, req: &mut Requests) {
    ui.add_space(14.0);
    heading(ui, tr("Langue"));
    let cur = i18n::lang();
    egui::ComboBox::from_id_salt("langue")
        .selected_text(cur.native_name())
        .width(ui.available_width() - 8.0)
        .show_ui(ui, |ui| {
            for l in Lang::ALL {
                if ui.selectable_label(cur == l, l.native_name()).clicked() && l != cur {
                    req.lang = Some(l);
                }
            }
        });
}
