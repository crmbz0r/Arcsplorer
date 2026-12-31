//! The animated strip of thin rainbow bars in the menu bar.
//!
//! hue(x, t)    = (x * HUE_PER_PX + t * HUE_SPEED) mod 360
//! height(x, t) = MIN + (BASE + AMPLITUDE * sin(x * WAVE_PER_PX - t * WAVE_SPEED)) * envelope(x)
//!
//! It only moves while the window has focus and is not minimized, at most 30 times a
//! second; otherwise it stands still and dims. Turned off, it shows one still frame.

use eframe::egui::{self, Color32, CornerRadius, Rect, Ui, epaint::RectShape};

const BAR_WIDTH: f32 = 3.0;
const BAR_GAP: f32 = 2.0;
const HUE_PER_PX: f32 = 0.7;
const WAVE_PER_PX: f32 = 0.064;
/// The tapered part at each end, as a share of the width.
const EDGE: f32 = 0.10;
const MIN_HEIGHT: f32 = 0.08;
const HUE_SPEED: f64 = 40.0;
const WAVE_SPEED: f64 = 2.6;
const AMPLITUDE: f32 = 0.30;
const BASE: f32 = 0.50;
const SATURATION: f32 = 0.80;
const VALUE: f32 = 0.95;
const ACTIVE: f32 = 0.85;
const INACTIVE: f32 = 0.35;
const FPS: f64 = 30.0;

/// The strip's clock: it runs only while the strip moves, so it goes on where it stopped.
#[derive(Default)]
pub struct Wave {
    t: f64,
    last: Option<f64>,
}

impl Wave {
    /// Fills `rect` with the strip. `on` is the setting.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, on: bool) {
        if rect.width() < 20.0 || rect.height() < 4.0 {
            return;
        }
        let (now, moving) = ui.ctx().input(|i| (i.time, on && i.focused && i.viewport().minimized != Some(true)));
        if moving {
            if let Some(last) = self.last {
                // A long pause (a dialog, the window in the background) is not caught up.
                self.t += (now - last).min(0.25);
            }
            self.last = Some(now);
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(1.0 / FPS));
        } else {
            self.last = None;
        }
        paint(ui.painter(), rect, self.t, if moving { ACTIVE } else { INACTIVE });
    }
}

fn paint(painter: &egui::Painter, rect: Rect, t: f64, opacity: f32) {
    let pitch = BAR_WIDTH + BAR_GAP;
    let count = (((rect.width() + BAR_GAP) / pitch).floor() as usize).max(2);
    let x0 = rect.left() + ((rect.width() - (count as f32 * pitch - BAR_GAP)) / 2.0).max(0.0);
    let (mid, h) = (rect.center().y, rect.height());
    // Kept small, so the phase stays exact after hours of running.
    let shift = (t * WAVE_SPEED).rem_euclid(std::f64::consts::TAU) as f32;
    for i in 0..count {
        // Smoothstep: 0 at both ends, 1 after EDGE of the width.
        let along = i as f32 / (count - 1) as f32;
        let e = (along.min(1.0 - along) / EDGE).clamp(0.0, 1.0);
        let env = e * e * (3.0 - 2.0 * e);
        let x = i as f32 * pitch;
        let hue = ((x * HUE_PER_PX) as f64 + t * HUE_SPEED).rem_euclid(360.0) as f32;
        let phase = x * WAVE_PER_PX - shift;
        let scale = (MIN_HEIGHT + (BASE + AMPLITUDE * phase.sin()) * env).clamp(MIN_HEIGHT, 1.0);
        let alpha = opacity * (0.25 + 0.75 * env);
        // HSV on sRGB values, like WPF; egui's own HSV types come out pale.
        let color: Color32 = super::theme::hsv_alpha(hue, SATURATION, VALUE, alpha);
        let left = x0 + x;
        let bar = Rect::from_x_y_ranges(left..=left + BAR_WIDTH, mid - h * scale / 2.0..=mid + h * scale / 2.0);
        // egui snaps rectangles to whole pixels by default; then the bars grow and shrink in
        // steps and the wave looks pushed along instead of flowing. Unsnapped, the edges are
        // drawn with sub-pixel smoothing, like the ScaleTransform in WPF.
        painter.add(RectShape::filled(bar, CornerRadius::same(1), color).with_round_to_pixels(false));
    }
}
