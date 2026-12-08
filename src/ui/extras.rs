//! Barre du haut, à droite : vue, couleur, export, réglages, liens vers GitHub et Ko-fi ;
//! fenêtre Réglages ; légende des couleurs posée sur la carte.

use super::palette::{ColorBy, age_ramp, change_ramp};
use super::partition::Mode;
use super::sidebar::Requests;
use super::style::{ACCENT, BG, LINE, MUTED, PANEL, TEXT};
use super::widgets::heading;
use diskray::i18n::{self, Lang, fmt_size, tr, trf};
use eframe::egui::{
    self, Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};

pub const GITHUB: &str = "https://github.com/Kenshin9977/diskray";
pub const KOFI: &str = "https://ko-fi.com/kenshin9977";

/// Masques 64×64 (tracés simple-icons, CC0).
const GITHUB_A8: &[u8; 4096] = include_bytes!("../../assets/icon-github.a8");
const KOFI_A8: &[u8; 4096] = include_bytes!("../../assets/icon-kofi.a8");

fn texture(ctx: &egui::Context, name: &str, a8: &[u8; 4096]) -> egui::TextureHandle {
    let id = egui::Id::unique(("icone", name));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let px: Vec<Color32> = a8.iter().map(|&a| Color32::from_white_alpha(a)).collect();
    let img = egui::ColorImage::new([64, 64], px);
    let t = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Icône cliquable teintée (gris, claire au survol) qui ouvre `url`.
fn link_icon(ui: &mut egui::Ui, name: &str, a8: &[u8; 4096], url: &str, tip: &str) {
    let t = texture(ui.ctx(), name, a8);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let tint = if resp.hovered() { TEXT } else { MUTED };
    ui.painter().image(
        t.id(),
        Rect::from_center_size(r.center(), Vec2::splat(18.0)),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        tint,
    );
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{tip}\n{url}"));
    if resp.clicked() {
        diskray::sys::open_folder(url);
    }
}

/// Liens GitHub et Ko-fi (dans une mise en page de droite à gauche).
pub fn links(ui: &mut egui::Ui) {
    link_icon(ui, "kofi", KOFI_A8, KOFI, tr("Soutenir diskray (Ko-fi)"));
    link_icon(
        ui,
        "github",
        GITHUB_A8,
        GITHUB,
        tr("Code source, problèmes et idées (GitHub)"),
    );
}

/// Roue dentée dessinée (pas de police d'icônes).
pub fn gear(ui: &mut egui::Ui, active: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let col = if active || resp.hovered() {
        TEXT
    } else {
        MUTED
    };
    let p = ui.painter();
    let c = r.center();
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::TAU / 8.0;
        let d = Vec2::angled(a);
        p.line_segment([c + d * 5.0, c + d * 8.5], Stroke::new(3.0, col));
    }
    p.circle_stroke(c, 5.5, Stroke::new(2.2, col));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Ce que montre la barre du haut à droite.
pub struct Bar<'a> {
    pub mode: Mode,
    pub color_by: ColorBy,
    /// Dates des analyses précédentes de la racine affichée (plus récente d'abord).
    pub history: &'a [u64],
    /// Analyse précédente comparée (couleur « Évolution »).
    pub since: Option<u64>,
    pub settings_open: bool,
    /// Un arbre est affiché.
    pub ready: bool,
}

#[derive(Default)]
pub struct BarOut {
    pub mode: Option<Mode>,
    pub color_by: Option<ColorBy>,
    /// Comparer avec l'analyse de cette date.
    pub compare: Option<u64>,
    /// Export CSV du dossier affiché : taille minimale.
    pub export: Option<u64>,
    pub settings: bool,
}

/// « 2026-12-01 » : jour d'une date Unix.
pub fn day(at: u64) -> String {
    let s = diskray::export::iso_date(at.min(u64::from(u32::MAX)) as u32);
    s.get(..10).unwrap_or_default().to_string()
}

impl Bar<'_> {
    /// Dans une mise en page de droite à gauche.
    pub fn show(&self, ui: &mut egui::Ui) -> BarOut {
        let mut out = BarOut::default();
        links(ui);
        ui.add_space(4.0);
        if gear(ui, self.settings_open)
            .on_hover_text(tr("Réglages"))
            .clicked()
        {
            out.settings = true;
        }
        if !self.ready {
            return out;
        }
        ui.add_space(6.0);
        self.export_menu(ui, &mut out);
        ui.add_space(6.0);
        self.color_menu(ui, &mut out);
        ui.add_space(6.0);
        let mut m = self.mode;
        // De droite à gauche : Bandes, Anneaux, Carte.
        ui.selectable_value(&mut m, Mode::Bands, tr("Bandes"));
        ui.selectable_value(&mut m, Mode::Rings, tr("Anneaux"));
        ui.selectable_value(&mut m, Mode::Map, tr("Carte"));
        if m != self.mode {
            out.mode = Some(m);
        }
        out
    }

    fn color_menu(&self, ui: &mut egui::Ui, out: &mut BarOut) {
        let cur = match (self.color_by, self.since) {
            (ColorBy::Folder, _) => tr("Par dossier").to_string(),
            (ColorBy::Age, _) => tr("Par âge").to_string(),
            (ColorBy::Change, Some(at)) => trf("Évolution depuis le {}", &[&day(at)]),
            (ColorBy::Change, None) => tr("Évolution").to_string(),
        };
        egui::ComboBox::from_id_salt("couleur")
            .selected_text(trf("Couleur : {}", &[&cur]))
            .width(0.0)
            .show_ui(ui, |ui| {
                ui.set_min_width(260.0);
                if ui
                    .selectable_label(self.color_by == ColorBy::Folder, tr("Par dossier"))
                    .clicked()
                {
                    out.color_by = Some(ColorBy::Folder);
                }
                if ui
                    .selectable_label(self.color_by == ColorBy::Age, tr("Par âge"))
                    .on_hover_text(tr(
                        "Date de la dernière modification : récent en gris, ancien en ambre vif",
                    ))
                    .clicked()
                {
                    out.color_by = Some(ColorBy::Age);
                }
                ui.separator();
                if self.history.is_empty() {
                    ui.add_enabled(false, egui::Button::new(tr("Évolution")).frame(false))
                        .on_disabled_hover_text(tr(
                            "Compare avec une analyse d'un autre jour. diskray en garde une par jour (les six dernières) quand « Garder les analyses entre deux lancements » est coché : revenez un autre jour.",
                        ));
                }
                for &at in self.history {
                    let on = self.color_by == ColorBy::Change && self.since == Some(at);
                    if ui
                        .selectable_label(on, trf("Évolution depuis le {}", &[&day(at)]))
                        .on_hover_text(tr(
                            "Orange : a grossi · bleu : a diminué · violet : nouveau · gris : inchangé",
                        ))
                        .clicked()
                    {
                        out.compare = Some(at);
                    }
                }
            });
    }

    fn export_menu(&self, ui: &mut egui::Ui, out: &mut BarOut) {
        ui.menu_button(tr("Exporter"), |ui| {
            ui.set_min_width(330.0);
            ui.label(RichText::new(tr("Export CSV du dossier affiché")).strong());
            ui.label(
                RichText::new(tr(
                    "Une ligne par dossier et par fichier de 256 Mo et plus : chemin complet, tailles en octets, nombre de fichiers, date. Pour un tableur, ou à joindre dans un chat avec une IA.",
                ))
                .size(12.0)
                .color(MUTED),
            );
            ui.add_space(4.0);
            if ui.button(tr("Tout le contenu…")).clicked() {
                out.export = Some(0);
                ui.close();
            }
            if ui
                .button(tr("Seulement ce qui pèse 100 Mo et plus…"))
                .on_hover_text(tr("Fichier bien plus court, plus facile à lire pour une IA"))
                .clicked()
            {
                out.export = Some(100 << 20);
                ui.close();
            }
            ui.separator();
            ui.label(
                RichText::new(tr(
                    "Un assistant qui tourne sur ce PC (Claude Code, Codex, Cursor…) n'a pas besoin d'export : le serveur MCP de diskray (diskray-cli mcp) lui donne les tailles directement.",
                ))
                .size(12.0)
                .color(MUTED),
            );
            if ui
                .add(egui::Button::new(RichText::new(tr("Comment brancher le serveur MCP")).color(ACCENT)).frame(false))
                .clicked()
            {
                diskray::sys::open_folder(&format!("{GITHUB}/blob/master/doc/command-line.md#mcp-server"));
                ui.close();
            }
        });
    }
}

/// Ce que montre la fenêtre Réglages.
pub struct Settings<'a> {
    pub on_disk: Option<bool>,
    pub keep_scans: bool,
    pub elevated: bool,
    pub update_check: bool,
    /// Règles d'exclusion en vigueur.
    pub exclusions: &'a [String],
    /// Saisie d'une nouvelle règle.
    pub new_rule: &'a mut String,
}

impl Settings<'_> {
    /// Fenêtre Réglages ; `open` passe à faux quand on la ferme.
    pub fn show(mut self, ctx: &egui::Context, open: &mut bool) -> Requests {
        let mut req = Requests::default();
        egui::Window::new(tr("Réglages"))
            .id(egui::Id::unique("reglages"))
            .open(open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            // Sous la roue dentée.
            .anchor(egui::Align2::RIGHT_TOP, [-12.0, 48.0])
            .frame(
                Frame::new()
                    .corner_radius(CornerRadius::same(10))
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, LINE))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.set_width(380.0);
                language(ui, &mut req);
                self.size_mode(ui, &mut req);
                self.exclusions(ui, &mut req);
                self.saved_scans(ui, &mut req);
                self.updates(ui, &mut req);
                ui.add_space(12.0);
                heading(ui, tr("À propos"));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(trf(
                            "diskray {} · licence MIT",
                            &[&diskray::update::VERSION],
                        ))
                        .color(MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), links);
                });
            });
        req
    }

    fn size_mode(&self, ui: &mut egui::Ui, req: &mut Requests) {
        let Some(mut v) = self.on_disk else { return };
        ui.add_space(12.0);
        heading(ui, tr("Taille affichée"));
        ui.radio_value(&mut v, false, tr("Taille des fichiers"));
        ui.radio_value(&mut v, true, tr("Taille sur le disque")).on_hover_text(tr(
            "Place réellement occupée : tient compte de la compression NTFS, des fichiers creux et des fichiers OneDrive en ligne uniquement",
        ));
        if Some(v) != self.on_disk {
            req.on_disk = Some(v);
        }
    }

    fn exclusions(&mut self, ui: &mut egui::Ui, req: &mut Requests) {
        ui.add_space(12.0);
        heading(ui, tr("Dossiers exclus"));
        ui.label(
            RichText::new(tr(
                "Ni comptés, ni affichés, ni parcourus. Un chemin complet (D:\\Sauvegardes) ou un nom de dossier, avec * au besoin (node_modules, *.cache).",
            ))
            .size(12.0)
            .color(MUTED),
        );
        let mut remove = None;
        for (i, rule) in self.exclusions.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new(RichText::new("×").color(MUTED)).frame(false))
                    .on_hover_text(tr("Retirer (visible à la prochaine analyse)"))
                    .clicked()
                {
                    remove = Some(i);
                }
                ui.label(RichText::new(rule).monospace().size(12.5));
            });
        }
        if let Some(i) = remove {
            let mut v = self.exclusions.to_vec();
            v.remove(i);
            req.exclusions = Some(v);
        }
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(self.new_rule)
                    .hint_text(tr("node_modules, D:\\Sauvegardes…"))
                    .desired_width(260.0),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button(tr("Exclure")).clicked() || enter) && !self.new_rule.trim().is_empty() {
                let mut v = self.exclusions.to_vec();
                v.push(self.new_rule.trim().to_string());
                self.new_rule.clear();
                req.exclusions = Some(v);
            }
        });
    }

    fn saved_scans(&self, ui: &mut egui::Ui, req: &mut Requests) {
        ui.add_space(12.0);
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
        ui.label(
            RichText::new(tr(
                "Une analyse par jour est aussi gardée (les six dernières) : Couleur > Évolution montre ce qui a grossi depuis.",
            ))
            .size(12.0)
            .color(MUTED),
        );
        if ui.button(tr("Effacer les analyses enregistrées")).clicked() {
            req.forget_scans = true;
        }
    }

    fn updates(&self, ui: &mut egui::Ui, req: &mut Requests) {
        ui.add_space(12.0);
        heading(ui, tr("Mises à jour"));
        ui.horizontal(|ui| {
            let mut v = self.update_check;
            if ui.checkbox(&mut v, tr("Vérifier au démarrage")).changed() {
                req.update_check = Some(v);
            }
            if ui.button(tr("Vérifier maintenant")).clicked() {
                req.check_now = true;
            }
        });
    }
}

fn language(ui: &mut egui::Ui, req: &mut Requests) {
    heading(ui, tr("Langue"));
    let cur = i18n::lang();
    egui::ComboBox::from_id_salt("langue")
        .selected_text(cur.native_name())
        .width(200.0)
        .show_ui(ui, |ui| {
            for l in Lang::all() {
                if ui.selectable_label(cur == l, l.native_name()).clicked() && l != cur {
                    req.lang = Some(l);
                }
            }
        });
}

/// Boîte « Enregistrer sous » de Windows pour un fichier CSV.
pub fn save_dialog(name: &str) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut buf = [0u16; 1024];
    for (d, c) in buf.iter_mut().zip(name.encode_utf16().take(1000)) {
        *d = c;
    }
    let filter: Vec<u16> = "CSV (*.csv)\0*.csv\0\0".encode_utf16().collect();
    let ext: Vec<u16> = "csv\0".encode_utf16().collect();
    // SAFETY: OPENFILENAMEW ne contient que des entiers, des pointeurs et une fonction
    // facultative (Option) : tout à zéro est valide.
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrDefExt = ext.as_ptr();
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    // SAFETY: `lStructSize` est exact ; `filter` (doubles zéros), `ext` et `buf` (terminé par
    // un zéro, `nMaxFile` = sa longueur) vivent pendant l'appel ; pas de fenêtre parente.
    if unsafe { GetSaveFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::path::PathBuf::from(String::from_utf16_lossy(
        &buf[..n],
    )))
}

/// Dégradé horizontal.
fn ramp(p: &egui::Painter, r: Rect, cols: &[Color32]) {
    let mut mesh = egui::Mesh::default();
    let k = (cols.len() - 1) as f32;
    for (i, w) in cols.windows(2).enumerate() {
        let x0 = r.min.x + r.width() * i as f32 / k;
        let x1 = r.min.x + r.width() * (i + 1) as f32 / k;
        let b = mesh.vertices.len() as u32;
        mesh.colored_vertex(Pos2::new(x0, r.min.y), w[0]);
        mesh.colored_vertex(Pos2::new(x1, r.min.y), w[1]);
        mesh.colored_vertex(Pos2::new(x1, r.max.y), w[1]);
        mesh.colored_vertex(Pos2::new(x0, r.max.y), w[0]);
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b, b + 2, b + 3);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// Légende posée en bas à gauche de la vue : âge, ou évolution (avec l'écart du dossier
/// affiché, `change` : taille avant, taille maintenant).
pub fn legend(
    ui: &egui::Ui,
    area: Rect,
    by: ColorBy,
    since: Option<u64>,
    change: Option<(u64, u64)>,
) {
    let (title, left, right, cols): (String, String, String, Vec<Color32>) = match by {
        ColorBy::Folder => return,
        ColorBy::Age => (
            tr("Dernière modification").into(),
            tr("récent").into(),
            tr("plus de 5 ans").into(),
            age_ramp().to_vec(),
        ),
        ColorBy::Change => {
            let Some(at) = since else { return };
            let total = match change {
                Some((b, c)) if c >= b => format!("  +{}", fmt_size(c - b)),
                Some((b, c)) => format!("  −{}", fmt_size(b - c)),
                None => String::new(),
            };
            (
                format!("{}{total}", trf("Depuis le {}", &[&day(at)])),
                tr("baisse").into(),
                tr("hausse · nouveau").into(),
                change_ramp().to_vec(),
            )
        }
    };
    let w = 220.0;
    let r = Rect::from_min_size(
        area.left_bottom() + Vec2::new(10.0, -64.0),
        Vec2::new(w, 54.0),
    );
    let p = ui.painter_at(area);
    p.rect_filled(r, CornerRadius::same(6), BG.gamma_multiply(0.92));
    let font = egui::FontId::proportional(12.0);
    p.text(
        r.min + Vec2::new(10.0, 6.0),
        egui::Align2::LEFT_TOP,
        title,
        font.clone(),
        TEXT,
    );
    let bar = Rect::from_min_size(r.min + Vec2::new(10.0, 24.0), Vec2::new(w - 20.0, 8.0));
    ramp(&p, bar, &cols);
    p.text(
        bar.left_bottom() + Vec2::new(0.0, 3.0),
        egui::Align2::LEFT_TOP,
        left,
        font.clone(),
        MUTED,
    );
    p.text(
        bar.right_bottom() + Vec2::new(0.0, 3.0),
        egui::Align2::RIGHT_TOP,
        right,
        font,
        MUTED,
    );
}
