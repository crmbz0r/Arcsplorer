//! The file list. Rows are painted by hand: only the visible ones are touched,
//! and the scroll position is kept in rows, which stays exact for millions.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui, WidgetInfo,
    Role, pos2, vec2,
};

use super::dialogs::NameFor;
use super::theme::{self, ROW, SMALL};
use super::{App, Pane, Pick, View};
use arcsplorer::search::{Column, Row, Scope, ratio};

/// Name, Path (takes the remaining room), Ext, Size, Packed, Ratio, Archive.
pub const DEFAULT_WIDTHS: [f32; 7] = [220.0, 0.0, 60.0, 82.0, 82.0, 68.0, 130.0];
const COLUMNS: [(Column, &str); 7] = [
    (Column::Name, "Name"),
    (Column::Path, "Path"),
    (Column::Ext, "Ext"),
    (Column::Size, "Size"),
    (Column::Packed, "Packed"),
    (Column::Ratio, "Ratio"),
    (Column::Archive, "Archive"),
];
const HEAD: f32 = 30.0;
const BAR: f32 = 12.0;
const PATH: usize = 1;

#[derive(Default)]
pub struct ListState {
    /// First visible row, with fraction.
    top: f64,
    page: usize,
    /// Bring the cursor into view on the next frame.
    reveal: bool,
}

impl ListState {
    pub fn reveal(&mut self) {
        self.reveal = true;
    }
}

/// Paint one line of text, shortened with "..." to fit.
pub fn line(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32, align: Align2) {
    if rect.width() < 4.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), theme::font(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let g = ui.painter().layout_job(job);
    let at: Pos2 = align.align_size_within_rect(g.size(), rect).min;
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(at, g, color);
}

/// A scroll bar for `n` lines of which `fit` are visible.
pub fn scrollbar(ui: &Ui, track: Rect, id: &str, n: f64, fit: f64, top: &mut f64) {
    ui.painter().rect_filled(track, 0.0, theme::BG);
    let max_top = n - fit;
    if max_top <= 0.0 {
        return;
    }
    let len = ((fit / n) as f32 * track.height()).clamp(28.0_f32.min(track.height()), track.height());
    let room = (track.height() - len).max(1.0);
    let resp = ui.interact(track, Id::unique(id), Sense::click_and_drag());
    if let Some(p) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on())
    {
        let k = ((p.y - track.top() - len / 2.0) / room).clamp(0.0, 1.0);
        *top = k as f64 * max_top;
    }
    let y = track.top() + (*top / max_top) as f32 * room;
    let handle = Rect::from_min_size(pos2(track.left() + 2.0, y), vec2(track.width() - 4.0, len));
    let hot = resp.hovered() || resp.dragged();
    ui.painter().rect_filled(handle, 4.0, if hot { theme::DIM } else { theme::HOVER });
}

/// Fit the columns into `total`. The path gets what is left over. When it's tight,
/// the long texts give way first, so that the numbers stay readable.
fn fit_widths(mut w: [f32; 7], total: f32) -> [f32; 7] {
    const PATH_MIN: f32 = 90.0;
    w[PATH] = 0.0;
    let mut over = w.iter().sum::<f32>() + PATH_MIN - total;
    for (i, least) in [(0, 200.0), (6, 90.0), (0, 110.0)] {
        let give = (w[i] - least).min(over).max(0.0);
        w[i] -= give;
        over -= give;
    }
    let sum: f32 = w.iter().sum();
    if over > 0.0 {
        let k = ((total - PATH_MIN) / sum).clamp(0.3, 1.0);
        w = w.map(|w| w * k);
    }
    w[PATH] = (total - w.iter().sum::<f32>()).max(PATH_MIN);
    w
}

impl App {
    pub(super) fn list_pane(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        let head = Rect::from_min_size(full.min, vec2(full.width() - BAR, HEAD));
        let body = Rect::from_min_max(pos2(full.left(), head.bottom()), full.max);
        let rows_rect = Rect::from_min_max(body.min, pos2(body.right() - BAR, body.bottom()));
        let cols = self.columns(head);
        self.header(ui, head, &cols);
        self.body(ui, rows_rect, &cols);
        let track = Rect::from_min_max(pos2(body.right() - BAR, body.top()), body.max);
        let fit = (track.height() / ROW) as f64;
        scrollbar(ui, track, "list-scroll", self.rows.len() as f64, fit, &mut self.list.top);
        ui.advance_cursor_after_rect(full);
    }

    /// Left and right edge of every column.
    fn columns(&mut self, head: Rect) -> [(f32, f32); 7] {
        let w = &mut self.settings.widths;
        for (i, w) in w.iter_mut().enumerate() {
            *w = w.clamp(if i == PATH { 0.0 } else { 44.0 }, 900.0);
        }
        fit_widths(*w, head.width()).map({
            let mut x = head.left();
            move |w| {
                let left = x;
                x += w;
                (left, x)
            }
        })
    }

    fn header(&mut self, ui: &mut Ui, head: Rect, cols: &[(f32, f32); 7]) {
        ui.painter().rect_filled(head.with_max_x(head.right() + BAR), 0.0, theme::PANEL);
        ui.painter().hline(head.left()..=head.right() + BAR, head.bottom(), Stroke::new(1.0, theme::LINE));
        for (i, (col, title)) in COLUMNS.iter().enumerate() {
            let r = Rect::from_x_y_ranges(cols[i].0..=cols[i].1, head.y_range());
            let resp = ui.interact(r.shrink2(vec2(4.0, 0.0)), Id::unique(("head", i)), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Sort by {title}")));
            if resp.hovered() {
                ui.painter().rect_filled(r, 0.0, theme::RAISED);
            }
            let sorted = self.sort.filter(|s| s.0 == *col);
            let color = if sorted.is_some() { theme::accent() } else { theme::DIM };
            let right = matches!(col, Column::Size | Column::Packed | Column::Ratio);
            let inner = r.shrink2(vec2(8.0, 0.0));
            let align = if right { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
            let arrow_room = if sorted.is_some() { 14.0 } else { 0.0 };
            let text = inner.with_max_x(inner.right() - arrow_room);
            line(ui, text, title, SMALL, color, align);
            if let Some((_, up)) = sorted {
                let c = pos2(inner.right() - 4.0, inner.center().y);
                let d = if up { -3.0 } else { 3.0 };
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![c + vec2(-4.5, -d), c + vec2(4.5, -d), c + vec2(0.0, d)],
                    theme::accent(),
                    Stroke::NONE,
                ));
            }
            if resp.clicked() {
                // Ascending, descending, unsorted.
                self.sort = match self.sort {
                    Some((c, true)) if c == *col => Some((c, false)),
                    Some((c, false)) if c == *col => None,
                    _ => Some((*col, true)),
                };
                self.list.reveal = true;
                self.search_now();
            }
        }
        for i in 0..6 {
            let x = cols[i].1;
            let grip = Rect::from_x_y_ranges(x - 4.0..=x + 4.0, head.y_range());
            let resp = ui.interact(grip, Id::unique(("grip", i)), Sense::click_and_drag());
            let hot = resp.hovered() || resp.dragged();
            ui.painter().vline(
                x,
                head.shrink(7.0).y_range(),
                Stroke::new(1.0, if hot { theme::accent() } else { theme::LINE }),
            );
            if hot {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            // Left of the path the column itself grows, right of it its neighbour.
            let (which, sign) = if i < PATH { (i, 1.0) } else { (i + 1, -1.0) };
            self.settings.widths[which] += sign * resp.drag_delta().x;
            if resp.double_clicked() {
                self.settings.widths[which] = DEFAULT_WIDTHS[which];
            }
        }
    }

    fn body(&mut self, ui: &mut Ui, area: Rect, cols: &[(f32, f32); 7]) {
        let fit = (area.height() / ROW) as f64;
        let max_top = (self.rows.len() as f64 - fit).max(0.0);
        self.list.page = (fit as usize).max(1);
        if std::mem::take(&mut self.list.reveal)
            && let Some(at) = self.sel.cursor_at(&self.rows)
        {
            let at = at as f64;
            if at < self.list.top {
                self.list.top = at;
            } else if at + 1.0 > self.list.top + fit {
                self.list.top = at + 1.0 - fit;
            }
        }
        // Behind the rows, so clicks on empty space land here.
        let back = ui.interact(area, Id::unique("rows"), Sense::click());
        if back.clicked() {
            self.sel.clear();
            self.pane = Pane::List;
        }
        if ui.rect_contains_pointer(area) {
            let dy = ui.input(|i| i.smooth_scroll_delta().y);
            self.list.top -= dy as f64 / ROW as f64;
        }
        self.list.top = self.list.top.clamp(0.0, max_top);

        if self.rows.is_empty() {
            let text = if self.search_due.is_some() {
                ""
            } else if !self.query.trim().is_empty() && !self.query.contains("text:") {
                "No file names match. To search inside scripts and text files, start with  text:"
            } else {
                "No files match"
            };
            line(ui, area, text, theme::BASE, theme::DIM, Align2::CENTER_CENTER);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        child.set_clip_rect(area.intersect(ui.clip_rect()));
        let first = self.list.top as usize;
        let offset = (self.list.top.fract() * ROW as f64) as f32;
        for n in 0..(area.height() / ROW) as usize + 2 {
            let Some(row) = self.rows.get(first + n).copied() else { break };
            let y = area.top() - offset + n as f32 * ROW;
            let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), ROW));
            self.row(&mut child, r, first + n, row, cols);
        }
        if self.drop_target.is_some() && ui.input(|i| !i.raw.hovered_files.is_empty()) {
            ui.painter().rect_stroke(
                area.shrink(1.0),
                4.0,
                Stroke::new(2.0, theme::accent()),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn row(&mut self, ui: &mut Ui, r: Rect, at: usize, row: Row, cols: &[(f32, f32); 7]) {
        let Some(a) = self.arc(row.arc).cloned() else { return };
        let Some(f) = a.files.get(row.file as usize) else { return };
        // The id follows the file, so an open menu stays with it.
        let resp = ui.interact(r, Id::unique(("row", row)), Sense::click());
        let selected = self.sel.has(row);
        resp.widget_info(|| WidgetInfo::selected(Role::ListItem, true, selected, &*f.name));
        let p = ui.painter();
        if selected {
            p.rect_filled(r, 0.0, theme::select());
        } else if resp.hovered() {
            p.rect_filled(r, 0.0, theme::RAISED);
        }
        if self.sel.cursor == Some(row) && self.pane == Pane::List {
            p.rect_filled(r.with_max_x(r.left() + 3.0), 0.0, theme::accent());
        }
        let cell = |i: usize| {
            Rect::from_x_y_ranges(cols[i].0 + 8.0..=cols[i].1 - 8.0, r.y_range())
        };
        let (left, right) = (Align2::LEFT_CENTER, Align2::RIGHT_CENTER);
        let mut name = cell(0);
        if f.is_new() {
            // Added or replaced since the last save.
            p.circle_filled(pos2(name.left() + 2.0, r.center().y), 3.0, theme::accent());
            name.min.x += 12.0;
        }
        line(ui, name, &f.name, theme::BASE, theme::TEXT, left);
        line(ui, cell(1), &a.dir_path(f.parent), SMALL, theme::DIM, left);
        let ext = f.ext();
        line(ui, cell(2), ext, SMALL, theme::ext_color(&ext.to_ascii_lowercase()), left);
        let raw = f.info.map_or_else(|| "...".into(), |i| theme::size(i.raw as u64));
        line(ui, cell(3), &raw, SMALL, theme::TEXT, right);
        line(ui, cell(4), &theme::size(f.packed()), SMALL, theme::DIM, right);
        let part = ratio(&a, row.file).map_or(String::new(), |r| format!("{:.0} %", r * 100.0));
        line(ui, cell(5), &part, SMALL, theme::DIM, right);
        line(ui, cell(6), &a.title, SMALL, theme::DIM, left);

        if resp.clicked() {
            let m = ui.input(|i| i.modifiers);
            self.sel.click(&self.rows, at, m.command, m.shift);
            self.pane = Pane::List;
        }
        if resp.secondary_clicked() {
            if !selected {
                self.sel.click(&self.rows, at, false, false);
            }
            self.pane = Pane::List;
        }
        resp.context_menu(|ui| self.row_menu(ui, row));
    }

    pub(super) fn row_menu(&mut self, ui: &mut Ui, row: Row) {
        ui.set_min_width(220.0);
        let n = self.sel.len();
        let many = if n > 1 { format!(" {} files", theme::count(n)) } else { String::new() };
        if ui.button(format!("Export{many}...")).clicked() {
            self.export_selected();
        }
        if ui.button("Replace with...").clicked() {
            self.pick(Pick::Replace(row));
        }
        if !self.arc(row.arc).is_some_and(|a| a.folder) {
            if ui.button("Rename...").clicked() {
                self.ask_name(NameFor::File(row));
            }
            if ui.button(format!("Delete{many}")).clicked() {
                self.delete_rows();
            }
        }
        ui.separator();
        if ui.button("Copy path").clicked() {
            self.copy_paths(ui.ctx());
        }
        if ui.button("Go to folder").clicked()
            && let Some(a) = self.arc(row.arc).cloned()
        {
            let dir = a.files[row.file as usize].parent;
            self.view = View::Files;
            self.tree.reveal(&a, dir);
            self.query.clear();
            self.set_scope(Scope::Dir(row.arc, dir));
            self.search_now();
            self.list.reveal = true;
        }
    }

    fn copy_paths(&self, ctx: &egui::Context) {
        let list: Vec<String> = self
            .sel
            .in_order(&self.rows)
            .iter()
            .filter_map(|r| self.arc(r.arc).map(|a| a.file_path(r.file)))
            .collect();
        ctx.copy_text(list.join("\r\n"));
    }

    pub(super) fn list_keys(&mut self, ctx: &egui::Context) {
        let copy = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        if copy && self.sel.len() > 0 {
            self.copy_paths(ctx);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.sel.all(&self.rows);
        }
        let Some(last) = self.rows.len().checked_sub(1) else { return };
        let grid = self.view != View::Files;
        // In the grid up and down move by a whole line.
        let down = if grid { self.grid.across.max(1) as isize } else { 1 };
        let page = if grid { down as usize * 4 } else { self.list.page };
        let side = grid as isize;
        for (key, step) in [
            (Key::ArrowUp, -down),
            (Key::ArrowDown, down),
            (Key::ArrowLeft, -side),
            (Key::ArrowRight, side),
            (Key::PageUp, -(page as isize)),
            (Key::PageDown, page as isize),
            (Key::Home, isize::MIN),
            (Key::End, isize::MAX),
        ] {
            let mut times = 0;
            let mut shift = false;
            ctx.input(|i| {
                for e in &i.events {
                    if let egui::Event::Key { key: k, pressed: true, modifiers, .. } = e
                        && *k == key
                        && !modifiers.command
                        && !modifiers.alt
                    {
                        times += 1;
                        shift = modifiers.shift;
                    }
                }
            });
            if times == 0 {
                continue;
            }
            let at = match self.sel.cursor_at(&self.rows) {
                Some(at) => at.saturating_add_signed(step.saturating_mul(times)).min(last),
                None if key == Key::End => last,
                None => 0,
            };
            if step == 0 {
                continue;
            }
            self.sel.click(&self.rows, at, false, shift);
            self.list.reveal = true;
            self.grid.reveal = true;
        }
    }
}

/// Shared with the tree: a small open or closed triangle.
pub fn chevron(ui: &Ui, c: Pos2, open: bool, color: Color32) {
    let pts = if open {
        vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
    } else {
        vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
    };
    ui.painter().add(egui::Shape::Path(egui::epaint::PathShape::convex_polygon(pts, color, Stroke::NONE)));
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_readable() {
        let mut w = DEFAULT_WIDTHS;
        w[0] = 600.0;
        let f = fit_widths(w, 700.0);
        assert_eq!(f[2..6], DEFAULT_WIDTHS[2..6]);
        assert!((f.iter().sum::<f32>() - 700.0).abs() < 0.1 && f[PATH] >= 90.0);
        // With enough room nothing shrinks.
        assert_eq!(fit_widths(w, 1500.0)[0], 600.0);
        assert!((fit_widths(w, 300.0).iter().sum::<f32>() - 300.0).abs() < 0.1);
    }
}
