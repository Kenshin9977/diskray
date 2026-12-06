//! Couleurs et style egui, inspirés de rustyfiles : gris très sombres, accent corail.

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, Vec2};

pub const BG: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1b);
pub const PANEL: Color32 = Color32::from_rgb(0x23, 0x23, 0x23);
pub const CARD: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);
pub const LINE: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
pub const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe6, 0xe6);
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0x9a, 0x9a);
pub const ACCENT: Color32 = Color32::from_rgb(0xf0, 0x7a, 0x66);
pub const DANGER: Color32 = Color32::from_rgb(0xe0, 0x4f, 0x4f);
pub const OK: Color32 = Color32::from_rgb(0x7f, 0xd1, 0xa0);
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0xb8, 0x5a);
/// Boutons neutres (Annuler).
pub const BUTTON: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);

/// Fond des lignes de la barre latérale : (active, survolée).
pub const SIDE_ROW: (Color32, Color32) = (
    Color32::from_rgb(0x2c, 0x2c, 0x2c),
    Color32::from_rgb(0x26, 0x26, 0x26),
);
/// Fond des lignes de l'arborescence : (sélectionnée, survolée).
pub const TREE_ROW: (Color32, Color32) = (
    Color32::from_rgb(0x33, 0x33, 0x33),
    Color32::from_rgb(0x29, 0x29, 0x29),
);

/// Famille du demi-gras (noms sur la carte).
const SEMIBOLD: &str = "semibold";

/// Segoe UI Semibold si présente, sinon la police normale.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(SEMIBOLD.into()))
}

/// Segoe UI et Segoe UI Semibold, comme Windows et rustyfiles ; les polices
/// d'egui restent en secours (symboles, autres écritures).
fn fonts(ctx: &egui::Context) {
    let mut fd = egui::FontDefinitions::default();
    let defaults = fd
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut found: Vec<String> = Vec::new();
    for (name, file) in [("segoe-sb", "seguisb.ttf"), ("segoe", "segoeui.ttf")] {
        if let Ok(bytes) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) {
            fd.font_data
                .insert(name.into(), egui::FontData::from_owned(bytes).into());
            found.push(name.into());
        }
    }
    let regular: Vec<String> = found
        .iter()
        .filter(|f| *f == "segoe")
        .cloned()
        .chain(defaults.iter().cloned())
        .collect();
    let bold: Vec<String> = found.into_iter().chain(defaults).collect();
    fd.families.insert(egui::FontFamily::Proportional, regular);
    fd.families
        .insert(egui::FontFamily::Name(SEMIBOLD.into()), bold);
    ctx.set_fonts(fd);
}

pub fn setup(ctx: &egui::Context) {
    fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = Color32::from_rgb(0x16, 0x16, 0x16);
        v.faint_bg_color = PANEL;
        v.selection.bg_fill = ACCENT.linear_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT;
        v.override_text_color = Some(TEXT);
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.weak_bg_fill = BUTTON;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x36, 0x36, 0x36);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(6);
        }
        s.spacing.item_spacing = Vec2::new(6.0, 4.0);
        s.spacing.button_padding = Vec2::new(8.0, 4.0);
        s.spacing.scroll.bar_width = 6.0;
        s.text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(14.0));
        s.text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(14.0));
        s.text_styles
            .insert(egui::TextStyle::Small, FontId::proportional(12.0));
    });
}
