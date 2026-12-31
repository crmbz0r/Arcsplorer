//! The "Menu" tab: everything the clothing editor offers, by category, with icons.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc as Shared, Condvar, Mutex};

use eframe::egui::{
    self, Align2, ColorImage, Id, Rect, RichText, Role, Sense, Stroke, TextureHandle, Ui, WidgetInfo,
    pos2, vec2,
};

use super::list::line;
use super::theme::{self, ROW, SMALL};
use super::{App, Pane, View};
use arcsplorer::arc::Archive;
use arcsplorer::preview::{self, Content};
use arcsplorer::search::Row;

/// Size of a cell and of the picture in it.
const ITEM: (egui::Vec2, f32) = (vec2(116.0, 136.0), 88.0);
const PRESET: (egui::Vec2, f32) = (vec2(140.0, 206.0), 158.0);
const BAR: f32 = 12.0;

type Wanted = Vec<(Row, Shared<Archive>)>;

/// Icons are decoded on a few threads, always the ones on screen first.
pub struct Icons {
    ready: HashMap<Row, Option<TextureHandle>>,
    queue: Shared<(Mutex<(Wanted, HashSet<Row>)>, Condvar)>,
    results: Receiver<(Row, Option<ColorImage>)>,
}

impl Icons {
    pub fn new(ctx: &egui::Context) -> Self {
        let queue: Shared<(Mutex<(Wanted, HashSet<Row>)>, Condvar)> = Default::default();
        let (tx, results): (Sender<(Row, Option<ColorImage>)>, _) = channel();
        for _ in 0..3 {
            let (queue, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let (row, a) = {
                        let Ok(mut q) = queue.0.lock() else { return };
                        loop {
                            if let Some(job) = q.0.pop() {
                                q.1.insert(job.0);
                                break job;
                            }
                            q = match queue.1.wait(q) {
                                Ok(q) => q,
                                Err(_) => return,
                            };
                        }
                    };
                    let image = load_icon(&a, row.file);
                    if tx.send((row, image)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self { ready: HashMap::new(), queue, results }
    }
    /// Forget the icons of an archive whose contents changed.
    pub fn forget(&mut self, uid: u32) {
        self.ready.retain(|r, _| r.arc != uid);
    }
    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok((row, image)) = self.results.try_recv() {
            let t = image.map(|i| ctx.load_texture("icon", i, egui::TextureOptions::LINEAR));
            self.ready.insert(row, t);
            if let Ok(mut q) = self.queue.0.lock() {
                q.1.remove(&row);
            }
        }
    }
    /// Ask for what is on screen now; older wishes are dropped.
    fn want(&mut self, list: Wanted, visible: &HashSet<Row>) {
        if self.ready.len() > 3000 {
            self.ready.retain(|r, _| visible.contains(r));
        }
        if let Ok(mut q) = self.queue.0.lock() {
            let mut list = list;
            list.retain(|(r, _)| !q.1.contains(r));
            list.reverse(); // the last one is taken first
            q.0 = list;
            if !q.0.is_empty() {
                self.queue.1.notify_all();
            }
        }
    }
}

fn load_icon(a: &Archive, file: u32) -> Option<ColorImage> {
    let data = a.read_file(file, 64 << 20).ok()?.1;
    let ext = a.files[file as usize].ext().to_ascii_lowercase();
    let p = match preview::build(&ext, &data, data.len() as u64).content {
        Content::Picture(p) | Content::Preset(_, Some(p)) => p,
        _ => return None,
    };
    let img = image::RgbaImage::from_raw(p.shown[0] as u32, p.shown[1] as u32, p.rgba)?;
    let k = (260.0 / img.width().max(img.height()) as f32).min(1.0);
    let side = |v: u32| ((v as f32 * k) as u32).max(1);
    let img = image::imageops::thumbnail(&img, side(img.width()), side(img.height()));
    let size = [img.width() as usize, img.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

#[derive(Default)]
pub struct GridState {
    /// First visible line of the grid, with fraction.
    pub top: f64,
    pub across: usize,
    pub reveal: bool,
}

/// What a category is called in English, where that isn't obvious.
pub fn label(category: &str) -> &str {
    match category {
        "" => "(none)",
        "wear" => "Tops",
        "skirt" => "Bottoms",
        "onepiece" => "One-piece",
        "mizugi" => "Swimwear",
        "mizugi_top" => "Swimwear, top",
        "mizugi_buttom" => "Swimwear, bottom",
        "bra" => "Bra",
        "panz" => "Panties",
        "stkg" => "Stockings",
        "shoes" => "Shoes",
        "headset" => "Headdress",
        "glove" => "Gloves",
        "acchat" => "Hats",
        "acchead" => "Head accessories",
        "acckami" => "Hair accessories, front",
        "acckamisub" => "Hair accessories, ribbon",
        "accmimi" => "Ears",
        "acckubi" => "Necklaces",
        "acckubiwa" => "Chokers",
        "accude" => "Arms",
        "accashi" => "Ankles",
        "accsenaka" => "Back",
        "accshippo" => "Tail",
        "accheso" => "Navel",
        "acchana" => "Nose accessories",
        "accnip" => "Nipples",
        "accnail" => "Nails",
        "accxxx" => "Front accessories",
        "accvag" | "accanl" => "Intimate accessories",
        "acctatoo" => "Tattoos",
        "accha" => "Teeth",
        "megane" => "Glasses",
        "handitem" => "Hand items",
        "hairf" => "Hair, front",
        "hairr" => "Hair, back",
        "hairs" => "Hair, side",
        "hairt" => "Hair, extension",
        "hairaho" => "Hair, antenna",
        "haircolor" => "Hair colour",
        "eye" => "Eyes",
        "eye_hi" => "Eye highlights",
        "eye_hi_r" => "Eye highlights, right",
        "eyewhite" => "Whites of the eyes",
        "mayu" => "Eyebrows",
        "matsuge_up" => "Eyelashes, upper",
        "matsuge_low" => "Eyelashes, lower",
        "futae" => "Eyelids",
        "nose" => "Nose",
        "lip" => "Lipstick",
        "facegloss" => "Face gloss",
        "blush" => "Blush",
        "hokuro" => "Moles",
        "head" => "Face",
        "body" => "Body",
        "skin" => "Skin",
        "chikubi" => "Nipple shape",
        "chikubicolor" => "Nipple colour",
        "underhair" => "Pubic hair",
        "kousoku_upper" => "Restraints, upper",
        "kousoku_lower" => "Restraints, lower",
        "set_maidwear" => "Set: maid clothes",
        "set_mywear" => "Set: outfit",
        "set_underwear" => "Set: underwear",
        "set_body" => "Set: body",
        c => c,
    }
}

impl App {
    /// The list of categories, in place of the archive tree.
    pub(super) fn category_pane(&mut self, ui: &mut Ui) {
        if self.view == View::Presets {
            egui::Panel::bottom("preset folder").show(ui, |ui| self.preset_folder_button(ui));
        } else {
            egui::Panel::bottom("bare").show(ui, |ui| {
            let r = ui.checkbox(&mut self.bare_items, RichText::new("Also without icon").size(SMALL));
            if r.on_hover_text("Variants such as lifted skirts have no icon of their own").changed() {
                self.search_now();
            }
            });
        }
        let total: usize = self.categories.iter().map(|c| c.1).sum();
        let mut list: Vec<(Option<String>, String, usize)> = vec![(None, if self.view == View::Presets { "All presets" } else { "All items" }.into(), total)];
        for (c, n) in &self.categories {
            list.push((Some(c.clone()), label(c).to_owned(), *n));
        }
        // The chosen category stays visible even when the search leaves nothing in it.
        if let Some(c) = &self.category
            && !self.categories.iter().any(|x| x.0 == *c)
        {
            list.push((Some(c.clone()), label(c).to_owned(), 0));
        }
        list[1..].sort_by(|a, b| a.1.cmp(&b.1));
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, list.len(), |ui, range| {
            for (raw, name, n) in &list[range] {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                let here = self.category == *raw;
                resp.widget_info(|| WidgetInfo::selected(Role::ListItem, true, here, name));
                if here || resp.hovered() {
                    ui.painter().rect_filled(r, 0.0, if here { theme::select() } else { theme::RAISED });
                }
                let text = Rect::from_x_y_ranges(r.left() + 14.0..=r.right() - 64.0, r.y_range());
                line(ui, text, name, theme::BASE, theme::TEXT, Align2::LEFT_CENTER);
                let count = Rect::from_x_y_ranges(r.right() - 64.0..=r.right() - 10.0, r.y_range());
                line(ui, count, &theme::count(*n), SMALL, theme::DIM, Align2::RIGHT_CENTER);
                let resp = match raw {
                    Some(raw) if self.view == View::Items => resp.on_hover_text(format!("Category \"{raw}\"")),
                    _ => resp,
                };
                if resp.clicked() && !here {
                    self.category = raw.clone();
                    self.grid.top = 0.0;
                    self.search_now();
                }
            }
        });
    }

    /// Offers the Preset folders of the installed games that aren't open yet.
    pub(super) fn preset_folder_button(&mut self, ui: &mut Ui) {
        let mut open = None;
        for p in &self.preset_folders {
            if self.open.iter().any(|o| o.arc.path() == Some(p)) {
                continue;
            }
            let game = p.parent().and_then(|g| g.file_name()).unwrap_or_default().to_string_lossy();
            if ui.button(format!("Open presets of {game}")).on_hover_text(p.display().to_string()).clicked() {
                open = Some(p.clone());
            }
        }
        if let Some(p) = open {
            self.open_paths(vec![p], true);
        }
    }

    pub(super) fn grid_pane(&mut self, ui: &mut Ui) {
        self.icons.receive(ui.ctx());
        let (size, _) = if self.view == View::Presets { PRESET } else { ITEM };
        let full = ui.available_rect_before_wrap();
        let area = full.with_max_x(full.right() - BAR);
        let across = ((area.width() / size.x) as usize).max(1);
        self.grid.across = across;
        let wide = area.width() / across as f32;
        let lines = self.rows.len().div_ceil(across);
        let fit = (area.height() / size.y) as f64;
        if std::mem::take(&mut self.grid.reveal)
            && let Some(at) = self.sel.cursor_at(&self.rows)
        {
            let at = (at / across) as f64;
            self.grid.top = self.grid.top.min(at).max(at + 1.0 - fit);
        }
        let back = ui.interact(area, Id::unique("grid"), Sense::click());
        if back.clicked() {
            self.sel.clear();
            self.pane = Pane::List;
        }
        if ui.rect_contains_pointer(area) {
            self.grid.top -= (ui.input(|i| i.smooth_scroll_delta().y) / size.y) as f64;
        }
        self.grid.top = self.grid.top.clamp(0.0, (lines as f64 - fit).max(0.0));
        if self.rows.is_empty() {
            let text = if self.view == View::Presets {
                "No presets here - open a Preset folder"
            } else if self.items_busy || self.search_due.is_some() { "Reading items..." } else { "No items match" };
            line(ui, area, text, theme::BASE, theme::DIM, Align2::CENTER_CENTER);
        }

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        child.set_clip_rect(area.intersect(ui.clip_rect()));
        let first = self.grid.top as usize;
        let offset = (self.grid.top.fract() * size.y as f64) as f32;
        let (mut wanted, mut visible) = (vec![], HashSet::new());
        for l in 0..(area.height() / size.y) as usize + 2 {
            for c in 0..across {
                let at = (first + l) * across + c;
                let Some(row) = self.rows.get(at).copied() else { break };
                let min = area.min + vec2(c as f32 * wide, l as f32 * size.y - offset);
                let r = Rect::from_min_size(min, vec2(wide, size.y)).shrink(3.0);
                self.cell(&mut child, r, at, row, &mut wanted, &mut visible);
            }
        }
        self.icons.want(wanted, &visible);
        let track = Rect::from_min_max(pos2(full.right() - BAR, full.top()), full.max);
        super::list::scrollbar(ui, track, "grid-scroll", lines as f64, fit, &mut self.grid.top);
        ui.advance_cursor_after_rect(full);
    }

    fn cell(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        at: usize,
        row: Row,
        wanted: &mut Wanted,
        visible: &mut HashSet<Row>,
    ) {
        let items = self.items.clone();
        let item = items.get(&row.arc).and_then(|a| a.items.get(&row.file));
        let presets = self.view == View::Presets;
        if item.is_none() && !presets {
            return;
        }
        let edge = if presets { PRESET.1 } else { ITEM.1 };
        let Some(a) = self.arc(row.arc).cloned() else { return };
        let Some(f) = a.files.get(row.file as usize) else { return };
        let name = match item {
            Some(i) if !presets && !i.name.is_empty() => &i.name,
            _ if presets => f.name.rsplit_once('.').map_or(&*f.name, |n| n.0),
            _ => &*f.name,
        };
        let icon = if presets { Some(row) } else { item.and_then(|i| i.icon) };
        let resp = ui.interact(r, Id::unique(("item", row)), Sense::click());
        let selected = self.sel.has(row);
        resp.widget_info(|| WidgetInfo::selected(Role::ListItem, true, selected, name));
        let fill = if selected {
            theme::select()
        } else if resp.hovered() {
            theme::HOVER
        } else {
            theme::PANEL
        };
        ui.painter().rect_filled(r, 6.0, fill);
        if self.sel.cursor == Some(row) {
            ui.painter().rect_stroke(r, 6.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
        }
        let place = Rect::from_center_size(pos2(r.center().x, r.top() + 5.0 + edge / 2.0), vec2(edge, edge));
        if let Some(i) = icon {
            visible.insert(i);
            match self.icons.ready.get(&i) {
                Some(Some(t)) => {
                    let s = t.resolution_vec2();
                    let k = (edge / s.max_elem()).min(1.2);
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    let at = Rect::from_center_size(place.center(), s * k);
                    ui.painter().image(t.id(), at, uv, egui::Color32::WHITE);
                }
                Some(None) => {}
                None => {
                    if let Some(a) = self.arc(i.arc) {
                        wanted.push((i, a.clone()));
                    }
                }
            }
        }
        let mut job = egui::text::LayoutJob::simple(name.to_owned(), theme::font(12.0), theme::TEXT, r.width() - 10.0);
        job.wrap.max_rows = 2;
        job.wrap.break_anywhere = true;
        job.halign = egui::Align::Center;
        let g = ui.painter().layout_job(job);
        let text = pos2(r.center().x, place.bottom() + 4.0);
        ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).galley(text, g, theme::TEXT);
        if f.is_new() {
            ui.painter().circle_filled(r.right_top() + vec2(-9.0, 9.0), 3.5, theme::accent());
        }

        let resp = resp.on_hover_text(format!("{name}\n{}\n{}", f.name, a.title));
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
}
