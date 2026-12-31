//! Colours, fonts and number formats.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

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
/// Scripts and text keep their green in the file list, whatever the accent is.
pub const GREEN: Color32 = Color32::from_rgb(0x5c, 0xd0, 0x93);
/// The blue of the program's icon.
pub const DEFAULT_HUE: f32 = 207.0;

// The accent (buttons, selection, tabs) and the dark selection fill made from it, set at
// run time from the hue in the options.
static ACCENT_RGBA: AtomicU32 = AtomicU32::new(0);
static SELECT_RGBA: AtomicU32 = AtomicU32::new(0);

fn hsv(hue: f32, s: f32, v: f32) -> Color32 {
    hsv_alpha(hue, s, v, 1.0)
}

/// Plain HSV on sRGB values, as most programs (and WPF) do it; egui's own HSV types keep the
/// saturation in linear space, which comes out pale.
pub fn hsv_alpha(hue: f32, s: f32, v: f32, alpha: f32) -> Color32 {
    let h = hue.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let byte = |f: f32| ((f + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(byte(r), byte(g), byte(b), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}
fn pack(c: Color32) -> u32 {
    u32::from_le_bytes(c.to_array())
}
fn unpack(v: u32, or: Color32) -> Color32 {
    if v == 0 { or } else { let [r, g, b, a] = v.to_le_bytes(); Color32::from_rgba_premultiplied(r, g, b, a) }
}
pub fn accent_for(hue: f32) -> Color32 {
    hsv(hue, 0.70, 0.95)
}
pub fn accent() -> Color32 {
    unpack(ACCENT_RGBA.load(Ordering::Relaxed), accent_for(DEFAULT_HUE))
}
pub fn select() -> Color32 {
    unpack(SELECT_RGBA.load(Ordering::Relaxed), hsv(DEFAULT_HUE, 0.55, 0.36))
}
/// A new accent: colours and the widgets that use them.
pub fn set_hue(ctx: &egui::Context, hue: f32) {
    ACCENT_RGBA.store(pack(accent_for(hue)), Ordering::Relaxed);
    SELECT_RGBA.store(pack(hsv(hue, 0.55, 0.36)), Ordering::Relaxed);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.selection.bg_fill = select();
        v.selection.stroke = Stroke::new(1.0, accent());
        v.hyperlink_color = accent();
        v.widgets.active.bg_fill = select();
        v.widgets.active.weak_bg_fill = select();
    });
    ctx.request_repaint();
}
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
        "ks" | "txt" | "csv" | "nei" => GREEN,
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
        v.selection.bg_fill = select();
        v.selection.stroke = Stroke::new(1.0, accent());
        v.hyperlink_color = accent();
        v.warn_fg_color = WARN;
        v.error_fg_color = BAD;
        let r = CornerRadius::same(5);
        for (w, fill, text) in [
            (&mut v.widgets.noninteractive, PANEL, TEXT),
            (&mut v.widgets.inactive, RAISED, TEXT),
            (&mut v.widgets.hovered, HOVER, Color32::WHITE),
            (&mut v.widgets.active, select(), Color32::WHITE),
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

#[cfg(test)]
mod tests {
    /// The same numbers as the HsvToColor of WPF programs: full colours, not pale ones.
    #[test]
    fn colours() {
        assert_eq!(super::accent_for(0.0).to_array(), [242, 73, 73, 255]);
        assert_eq!(super::accent_for(120.0).to_array(), [73, 242, 73, 255]);
        assert_eq!(super::accent_for(super::DEFAULT_HUE).to_array(), [73, 166, 242, 255]);
    }
}
