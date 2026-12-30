//! Colours, fonts and number formats.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};

pub const BASE: f32 = 15.0;
pub const SMALL: f32 = 13.0;
pub const ROW: f32 = 25.0;

pub const BG: Color32 = Color32::from_rgb(0x14, 0x16, 0x1a);
pub const PANEL: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x24);
pub const RAISED: Color32 = Color32::from_rgb(0x26, 0x2a, 0x32);
pub const HOVER: Color32 = Color32::from_rgb(0x2f, 0x34, 0x3e);
pub const LINE: Color32 = Color32::from_rgb(0x2c, 0x31, 0x3a);
pub const TEXT: Color32 = Color32::from_rgb(0xdd, 0xe1, 0xe8);
pub const DIM: Color32 = Color32::from_rgb(0x98, 0xa1, 0xb0);
pub const ACCENT: Color32 = Color32::from_rgb(0x5c, 0xd0, 0x93);
pub const SELECT: Color32 = Color32::from_rgb(0x23, 0x4a, 0x3a);
pub const WARN: Color32 = Color32::from_rgb(0xf0, 0xb7, 0x5a);
pub const BAD: Color32 = Color32::from_rgb(0xf0, 0x7a, 0x7a);

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// A colour per kind of file, so a mixed list can be scanned quickly.
pub fn ext_color(ext: &str) -> Color32 {
    match ext {
        "tex" | "png" | "jpg" => Color32::from_rgb(0x6f, 0xc3, 0xf0),
        "menu" | "mate" | "pmat" => Color32::from_rgb(0xf0, 0xb7, 0x5a),
        "model" | "psk" | "phy" | "col" => Color32::from_rgb(0xc3, 0x9a, 0xf2),
        "anm" => Color32::from_rgb(0xf2, 0x93, 0xb8),
        "ks" | "txt" | "csv" | "nei" => ACCENT,
        "ogg" | "opus" => Color32::from_rgb(0xec, 0x8f, 0x6a),
        _ => DIM,
    }
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        for (style, id) in [
            (TextStyle::Body, font(BASE)),
            (TextStyle::Button, font(BASE)),
            (TextStyle::Small, font(SMALL)),
            (TextStyle::Heading, font(20.0)),
            (TextStyle::Monospace, mono(14.0)),
        ] {
            s.text_styles.insert(style, id);
        }
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 28.0;
        let v = &mut s.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, HOVER);
        v.extreme_bg_color = BG;
        v.faint_bg_color = RAISED;
        v.selection.bg_fill = SELECT;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARN;
        v.error_fg_color = BAD;
        let r = CornerRadius::same(5);
        for (w, fill, text) in [
            (&mut v.widgets.noninteractive, PANEL, TEXT),
            (&mut v.widgets.inactive, RAISED, TEXT),
            (&mut v.widgets.hovered, HOVER, Color32::WHITE),
            (&mut v.widgets.active, SELECT, Color32::WHITE),
            (&mut v.widgets.open, HOVER, Color32::WHITE),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.fg_stroke = Stroke::new(1.0, text);
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x45, 0x4d, 0x5a));
    });
}

/// Windows' own fonts, including one for Japanese file names.
fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let mut defs = FontDefinitions::default();
    let mut load = |key: &str, files: &[&str]| {
        for f in files {
            if let Ok(b) = std::fs::read(format!("{dir}{f}")) {
                defs.font_data.insert(key.into(), Arc::new(FontData::from_owned(b)));
                return true;
            }
        }
        false
    };
    let ui = load("ui", &["segoeui.ttf"]);
    let code = load("code", &["consola.ttf"]);
    let jp = load("jp", &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]);
    for (family, first) in
        [(FontFamily::Proportional, ui.then_some("ui")), (FontFamily::Monospace, code.then_some("code"))]
    {
        let list = defs.families.entry(family).or_default();
        if jp {
            list.insert(0, "jp".into());
        }
        if let Some(f) = first {
            list.insert(0, f.into());
        }
    }
    ctx.set_fonts(defs);
}

/// 1234567 -> "1,234,567"
pub fn count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn size(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1024.0 {
            return if unit == "B" { format!("{n} B") } else { format!("{v:.1} {unit}") };
        }
        v /= 1024.0;
    }
    format!("{v:.1} TB")
}
