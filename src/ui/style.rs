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
pub fn fonts(ctx: &egui::Context) {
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
    let mut bold: Vec<String> = found.into_iter().chain(defaults).collect();
    let mut regular = regular;
    // Chinois, japonais, coréen (noms de fichiers, interface en chinois) : en dernier recours.
    // Interface en japonais : Yu Gothic d'abord, pour des kanji dessinés à la japonaise.
    let mut cjk = vec![("cjk", "msyh.ttc", 1), ("hangul", "malgun.ttf", 0)];
    if diskray::i18n::lang().code().starts_with("ja") {
        cjk.insert(0, ("jp", "YuGothR.ttc", 1));
    }
    for (name, file, index) in cjk {
        if let Some(bytes) = mapped(&format!(r"C:\Windows\Fonts\{file}")) {
            let mut data = egui::FontData::from_static(bytes);
            data.index = index;
            fd.font_data.insert(name.into(), data.into());
            for list in [&mut regular, &mut bold] {
                list.push(name.into());
            }
            if let Some(mono) = fd.families.get_mut(&egui::FontFamily::Monospace) {
                mono.push(name.into());
            }
        }
    }
    fd.families.insert(egui::FontFamily::Proportional, regular);
    fd.families
        .insert(egui::FontFamily::Name(SEMIBOLD.into()), bold);
    ctx.set_fonts(fd);
}

/// Fichier projeté en mémoire, gardé jusqu'à la fin du programme : une police de 20 Mo
/// ne coûte que les pages des caractères affichés.
fn mapped(path: &str) -> Option<&'static [u8]> {
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, GetFileSizeEx, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
    };
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // SAFETY: `wide` est terminé par un zéro ; chaque handle est vérifié avant usage et fermé
    // une fois la vue créée, qui garde la projection valide. La vue (lecture seule, `size`
    // octets) n'est jamais libérée, d'où la durée 'static. Les polices de Windows ne sont pas
    // modifiables par l'utilisateur : le contenu ne change pas sous la tranche.
    unsafe {
        let f = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if f == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut size = 0i64;
        let ok = GetFileSizeEx(f, &mut size) != 0 && size > 0;
        let m = if ok {
            CreateFileMappingW(f, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null())
        } else {
            std::ptr::null_mut()
        };
        CloseHandle(f);
        if m.is_null() {
            return None;
        }
        let view = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(m);
        if view.Value.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(
            view.Value as *const u8,
            size as usize,
        ))
    }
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
