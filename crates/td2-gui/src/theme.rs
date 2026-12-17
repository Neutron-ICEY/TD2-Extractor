use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke, TextStyle, Ui,
    vec2,
};
use std::{fs, path::PathBuf};

pub const BASE: Color32 = Color32::from_rgb(24, 26, 29);
pub const PANEL: Color32 = Color32::from_rgb(32, 35, 39);
pub const FIELD: Color32 = Color32::from_rgb(19, 21, 24);
pub const LINE: Color32 = Color32::from_rgb(58, 63, 70);
pub const INK: Color32 = Color32::from_rgb(232, 234, 238);
pub const SOFT: Color32 = Color32::from_rgb(166, 174, 184);
pub const ACCENT: Color32 = Color32::from_rgb(255, 157, 77);
pub const TINT: Color32 = Color32::from_rgb(66, 50, 37);
pub const ISSUE: Color32 = Color32::from_rgb(255, 147, 125);

pub fn install(ctx: &egui::Context) -> Result<(), &'static str> {
    let root = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .ok_or("This desktop build requires Windows system fonts.")?
        .join("Fonts");
    install_from(ctx, |file| fs::read(root.join(file)).ok())
}

// The UI uses Latin system fonts. Optional fallback fonts cover paths and file contents.
pub(super) fn install_from(
    ctx: &egui::Context,
    mut load: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Result<(), &'static str> {
    let mut fonts = FontDefinitions::empty();
    for (name, files) in [
        (
            "CJK",
            &[
                "msyh.ttc",
                "msyh.ttf",
                "simhei.ttf",
                "simsun.ttc",
                "Deng.ttf",
            ][..],
        ),
        ("UI", &["segoeui.ttf", "arial.ttf", "tahoma.ttf"]),
        ("Mono", &["consola.ttf", "cour.ttf"]),
    ] {
        if let Some(bytes) = files.iter().copied().find_map(&mut load) {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
        }
    }
    if fonts.font_data.is_empty() {
        return Err("No supported Windows fonts found. Restore Segoe UI or Arial and try again.");
    }
    for (family, order) in [
        (FontFamily::Proportional, ["UI", "Mono", "CJK"]),
        (FontFamily::Monospace, ["Mono", "UI", "CJK"]),
    ] {
        let names = order
            .into_iter()
            .filter(|name| fonts.font_data.contains_key(*name))
            .map(String::from)
            .collect();
        fonts.families.insert(family, names);
    }
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BASE;
    v.window_fill = PANEL;
    v.faint_bg_color = PANEL;
    v.extreme_bg_color = FIELD;
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = TINT;
    v.selection.stroke = Stroke::new(1.5_f32, ACCENT);
    v.widgets.noninteractive.fg_stroke.color = INK;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, LINE);
    v.widgets.inactive.bg_fill = FIELD;
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(44, 48, 54);
    v.widgets.inactive.bg_stroke = Stroke::new(1_f32, LINE);
    v.widgets.inactive.fg_stroke.color = INK;
    v.widgets.hovered.bg_stroke = Stroke::new(1_f32, ACCENT);
    v.widgets.hovered.bg_fill = LINE;
    v.widgets.hovered.weak_bg_fill = LINE;
    v.widgets.active.bg_stroke = Stroke::new(1_f32, ACCENT);
    v.widgets.active.bg_fill = TINT;
    v.widgets.active.weak_bg_fill = TINT;
    ctx.set_visuals(v);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(8., 6.);
        style.spacing.button_padding = vec2(10., 4.);
        style.spacing.interact_size.y = 27.;
        style.spacing.combo_width = 104.;
        style.spacing.text_edit_width = 140.;
        style.text_styles.extend([
            (TextStyle::Body, FontId::proportional(14.)),
            (TextStyle::Button, FontId::proportional(14.)),
            (TextStyle::Heading, FontId::proportional(18.)),
            (TextStyle::Monospace, FontId::monospace(13.)),
            (TextStyle::Small, FontId::proportional(12.)),
        ]);
    });
    Ok(())
}

pub fn heading(text: &str) -> RichText {
    RichText::new(text).size(16.).strong().color(INK)
}

pub fn subtle(text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.).color(SOFT)
}

pub fn front(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let fill = if enabled { ACCENT } else { LINE };
    ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(label)
                .strong()
                .color(if enabled { FIELD } else { INK }),
        )
        .min_size(vec2(94., 30.))
        .fill(fill)
        .stroke(Stroke::NONE),
    )
}

pub fn number(n: u64) -> String {
    let mut digits = n.to_string();
    let len = digits.len();
    for offset in (3..len).step_by(3) {
        digits.insert(len - offset, ',');
    }
    digits
}

pub fn size(bytes: u64) -> String {
    let mut amount = bytes as f64;
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    for unit in ["KiB", "MiB", "GiB", "TiB"] {
        amount /= 1024.;
        if amount < 1024. || unit == "TiB" {
            return format!("{amount:.1} {unit}");
        }
    }
    unreachable!()
}
