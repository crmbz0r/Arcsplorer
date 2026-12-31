//! The program's own title bar, in place of the one Windows draws: icon, menus, the title,
//! the RGB wave in all the room that is left, and the window buttons, in one row.
//!
//! Dragging the empty parts moves the window (through Windows, so snapping to the screen edges
//! works), a double click maximizes, and the window can be resized at its edges.

use eframe::egui::{self, Color32, CursorIcon, Id, PointerButton, Rect, RichText, Sense, Stroke, Ui, ViewportCommand, pos2, vec2};
use egui::viewport::ResizeDirection;

use super::help;
use super::theme::{self, SMALL};
use super::App;

pub const HEIGHT: f32 = 34.0;
const BUTTON_W: f32 = 46.0;
/// How close to the window's edge the pointer has to be to resize it.
const EDGE: f32 = 5.0;

impl App {
    pub(super) fn title_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let bar = ui.max_rect();
        let maximized = ctx.input(|i| i.viewport().maximized == Some(true));
        // The empty parts of the bar: registered first, so the widgets on top of it win.
        let empty = ui.interact(bar, Id::unique("title bar"), Sense::click_and_drag());
        if empty.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if empty.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let buttons = Rect::from_x_y_ranges(bar.right() - 3.0 * BUTTON_W..=bar.right(), bar.y_range());
        let mut left = bar.left();
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar.with_max_x(buttons.left())), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(10.0);
                let icon = self.icon_texture(&ctx);
                ui.add(egui::Image::new((icon.id(), vec2(18.0, 18.0))));
                ui.add_space(4.0);
                // Not in a MenuBar, which takes the whole width; flat buttons look the same.
                ui.scope(|ui| {
                    ui.visuals_mut().button_frame = false;
                    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
                    self.menus(ui);
                });
                ui.add_space(6.0);
                // Which archive, and whether anything is unsaved; the taskbar shows the same.
                let title = egui::Label::new(RichText::new(&self.title).size(SMALL).color(theme::DIM)).truncate().selectable(false);
                ui.scope(|ui| {
                    ui.set_max_width(320.0);
                    ui.add(title);
                });
                left = ui.cursor().min.x;
            });
        });

        let wave = Rect::from_x_y_ranges(left + 14.0..=buttons.left() - 14.0, bar.top() + 7.0..=bar.bottom() - 7.0);
        self.wave.show(ui, wave, self.settings.wave);
        window_buttons(ui, buttons, maximized);
    }

    fn menus(&mut self, ui: &mut Ui) {
        ui.menu_button("File", |ui| self.file_menu(ui));
        ui.menu_button("Edit", |ui| self.edit_menu(ui));
        if ui.button("Options").clicked() {
            self.options_open = !self.options_open;
        }
        ui.menu_button("Help", |ui| {
            if ui.add(egui::Button::new("Help").shortcut_text("F1")).clicked() {
                self.show_help(help::topic_for(self.view));
            }
            if ui.button("Search").clicked() {
                self.show_help(help::SEARCH);
            }
            if ui.button("Keyboard").clicked() {
                self.show_help(help::TOPICS.iter().position(|t| t.title == "Keyboard").unwrap_or(0));
            }
            ui.separator();
            if ui.button("Welcome card").clicked() {
                self.intro = true;
            }
        });
        self.update_badge(ui);
    }

    fn icon_texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        self.icon
            .get_or_insert_with(|| {
                let img = image::load_from_memory(include_bytes!("../../assets/icon.png"))
                    .map(|i| i.resize(64, 64, image::imageops::FilterType::Lanczos3).to_rgba8())
                    .unwrap_or_else(|_| image::RgbaImage::new(1, 1));
                let size = [img.width() as usize, img.height() as usize];
                ctx.load_texture("app icon", egui::ColorImage::from_rgba_unmultiplied(size, &img), egui::TextureOptions::LINEAR)
            })
            .clone()
    }

    /// Without Windows' frame the edges are ours: the pointer near one resizes the window.
    pub(super) fn window_edges(&mut self, ctx: &egui::Context) {
        let maximized = ctx.input(|i| i.viewport().maximized == Some(true));
        if maximized || self.start.screenshot.is_some() {
            return;
        }
        let r = ctx.content_rect();
        let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let (w, e, n, s) = (p.x - r.left() < EDGE, r.right() - p.x < EDGE, p.y - r.top() < EDGE, r.bottom() - p.y < EDGE);
        let (dir, cursor) = match (w, e, n, s) {
            (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest),
            (_, true, true, _) => (ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast),
            (true, _, _, true) => (ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest),
            (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast),
            (true, ..) => (ResizeDirection::West, CursorIcon::ResizeWest),
            (_, true, ..) => (ResizeDirection::East, CursorIcon::ResizeEast),
            (_, _, true, _) => (ResizeDirection::North, CursorIcon::ResizeNorth),
            (.., true) => (ResizeDirection::South, CursorIcon::ResizeSouth),
            _ => return,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }

    /// A thin line round the window, which Windows would draw otherwise.
    pub(super) fn window_border(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized == Some(true)) {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("window border")));
        painter.rect_stroke(ctx.content_rect(), 0.0, Stroke::new(1.0, theme::HOVER), egui::StrokeKind::Inside);
    }
}

/// Minimize, maximize or restore, and close, drawn like Windows 11 draws them.
fn window_buttons(ui: &mut Ui, r: Rect, maximized: bool) {
    let ctx = ui.ctx().clone();
    for (i, kind) in [0, 1, 2].into_iter().enumerate() {
        let b = Rect::from_x_y_ranges(r.left() + i as f32 * BUTTON_W..=r.left() + (i + 1) as f32 * BUTTON_W, r.y_range());
        let resp = ui.interact(b, Id::unique("window button").with(kind), Sense::click());
        let (tip, fill) = match kind {
            0 => ("Minimize", theme::HOVER),
            1 => (if maximized { "Restore" } else { "Maximize" }, theme::HOVER),
            _ => ("Close", Color32::from_rgb(0xc4, 0x2b, 0x1c)),
        };
        let resp = resp.on_hover_text(tip);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        if resp.hovered() {
            ui.painter().rect_filled(b, 0.0, fill);
        }
        let color = if resp.hovered() { Color32::WHITE } else { theme::TEXT };
        let stroke = Stroke::new(1.0, color);
        let c = b.center();
        let p = ui.painter();
        match kind {
            0 => {
                p.hline(c.x - 5.0..=c.x + 5.0, c.y, stroke);
            }
            1 if maximized => {
                p.rect_stroke(Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(8.0, 8.0)), 1.0, stroke, egui::StrokeKind::Middle);
                p.line_segment([pos2(c.x - 3.0, c.y - 5.5), pos2(c.x + 5.5, c.y - 5.5)], stroke);
                p.line_segment([pos2(c.x + 5.5, c.y - 5.5), pos2(c.x + 5.5, c.y + 3.0)], stroke);
            }
            1 => {
                p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 1.0, stroke, egui::StrokeKind::Middle);
            }
            _ => {
                p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], stroke);
                p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], stroke);
            }
        }
        if resp.clicked() {
            ctx.send_viewport_cmd(match kind {
                0 => ViewportCommand::Minimized(true),
                1 => ViewportCommand::Maximized(!maximized),
                _ => ViewportCommand::Close,
            });
        }
    }
}
