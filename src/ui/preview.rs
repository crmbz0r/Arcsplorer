//! The right pane: a preview of the current file, and everything known about it.

use std::collections::HashMap;
use std::sync::Arc as Shared;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, Color32, RichText, Sense, TextureHandle, Ui, vec2};

use super::{App, Pick};
use super::list::line;
use super::doc_edit::DocEdit;
use super::mate_edit::MateEdit;
use super::menu_edit::MenuEdit;
use super::preset_edit::{Found, PresetEdit};
use super::text_edit::TextEditor;
use super::model_view::ModelView;
use super::theme::{self, SMALL};
use arcsplorer::arc::{Archive, BlockInfo, DATA_START, DEFAULT_VERSION};
use arcsplorer::preview::{self, Content, Preview};
use arcsplorer::model::Model;
use arcsplorer::kces;
use arcsplorer::preset::parse_preset;
use arcsplorer::search::{Opened, Row, Scope, find_by_name, find_names};
use arcsplorer::warp::Bases;

type Request = (u64, Shared<Archive>, u32, Vec<Opened>);
struct Answer {
    ticket: u64,
    result: Result<(BlockInfo, Preview), String>,
    /// For presets: which of the items exist, and where.
    found: Found,
}

pub struct PreviewState {
    ask: Sender<Request>,
    answers: Receiver<Answer>,
    ticket: u64,
    row: Option<Row>,
    pub stale: bool,
    shown: Option<Result<(BlockInfo, Preview), String>>,
    texture: Option<TextureHandle>,
    model: Option<Shared<Model>>,
    /// Which answer the model came with.
    model_id: u64,
    view: ModelView,
    actual_size: bool,
    pub edit: Option<MenuEdit>,
    pub preset: Option<PresetEdit>,
    /// A material being shown and changed.
    pub mate: Option<MateEdit>,
    /// A .pmat, .psk, .phy, .col or .anm being shown and changed.
    pub doc: Option<DocEdit>,
    /// A text file being changed.
    pub text: Option<TextEditor>,
    /// The pane is spread over the file list, for editing.
    pub wide: bool,
    menu_bytes: bool,
    /// Another file is shown for the first time: start at its top.
    fresh: bool,
    moving: bool,
}

/// Read a texture by name: from the open archives, or, as CM3D2 keeps them apart,
/// from the "texture_..." archive that lies next to a "model_..." one.
fn find_texture(open: &[Opened], a: &Archive, beside: &Option<Archive>, name: &str) -> Option<Vec<u8>> {
    let read = |a: &Archive, i: u32| a.read_file(i, 512 << 20).ok().map(|r| r.1);
    if let Some(r) = find_by_name(open, a.uid, name) {
        return read(&open.iter().find(|o| o.arc.uid == r.arc)?.arc, r.file);
    }
    let b = beside.as_ref()?;
    read(b, b.files.iter().position(|f| f.name.eq_ignore_ascii_case(name))? as u32)
}

fn texture_archive(a: &Archive) -> Option<Archive> {
    let rest = a.title.strip_prefix("model")?;
    let path = a.path()?.with_file_name(format!("texture{rest}"));
    Archive::open_with(&path, 0, &Bases::with_installed_games()).ok()
}

impl PreviewState {
    pub fn new(ctx: egui::Context) -> Self {
        let (ask, requests) = channel::<Request>();
        let (tx, answers) = channel();
        std::thread::spawn(move || {
            while let Ok(mut r) = requests.recv() {
                // Only the latest one matters when moving through the list quickly.
                while let Ok(newer) = requests.try_recv() {
                    r = newer;
                }
                let (ticket, a, file, open) = r;
                let ext = a.files[file as usize].ext().to_ascii_lowercase();
                let result = a
                    .read_file(file, preview::bytes_needed(&ext))
                    .map(|(info, data)| (info, preview::build(&ext, &data, info.raw as u64)))
                    .map(|(info, mut p)| {
                        if let Content::Menu(m, _, icon) = &mut p.content
                            && let Some(name) = m.icon()
                            && let Some(data) = find_texture(&open, &a, &None, name)
                            && let Content::Picture(pic) =
                                preview::build("tex", &data, data.len() as u64).content
                        {
                            *icon = Some(pic);
                        }
                        if let Content::Model(m, _) = &mut p.content {
                            let beside = texture_archive(&a);
                            let n = preview::add_textures(m, |name| find_texture(&open, &a, &beside, name));
                            let all = m.materials.iter().filter(|m| m.texture.is_some()).count();
                            let mut text = format!("{n} of {all} found");
                            if n < all {
                                text += " (scan the game folder to find the rest)";
                            }
                            p.facts.push(("Textures", text));
                        }
                        (info, p)
                    })
                    .map_err(|e| e.to_string());
                let mut found: Found = None;
                let worn: Option<Vec<String>> = match &result {
                    Ok((_, Preview { content: Content::Preset(b, _), .. })) => {
                        let old = parse_preset(b).map(|p| p.parts.into_iter().map(|p| p.file).collect());
                        let of = |p: kces::Part| p.more.into_iter().chain([p.file]);
                        old.or_else(|| Some(kces::parse(b)?.parts.into_iter().flat_map(of).collect()))
                    }
                    _ => None,
                };
                if let Some(worn) = worn {
                    let is_menu = |f: &arcsplorer::arc::FileNode| f.ext().eq_ignore_ascii_case("menu");
                    let any = open.iter().any(|o| o.arc.files.iter().any(is_menu));
                    let map = found.insert(HashMap::new());
                    let names = worn.iter().map(|f| f.to_lowercase()).filter(|f| !f.is_empty());
                    for (name, row) in find_names(&open, &names.collect()) {
                        if let Some(o) = open.iter().find(|o| o.arc.uid == row.arc) {
                            // An official place is named before a mod that repeats it.
                            let place = (o.arc.title.clone(), o.arc.folder);
                            map.entry(name).and_modify(|e: &mut (String, bool)| {
                                if e.1 && !place.1 {
                                    *e = place.clone();
                                }
                            }).or_insert(place);
                        }
                    }
                    if !any {
                        found = None;
                    }
                }
                if tx.send(Answer { ticket, result, found }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self {
            ask,
            answers,
            ticket: 0,
            row: None,
            stale: false,
            shown: None,
            texture: None,
            model: None,
            model_id: 0,
            view: ModelView::default(),
            actual_size: false,
            edit: None,
            preset: None,
            mate: None,
            doc: None,
            text: None,
            wide: false,
            menu_bytes: false,
            fresh: false,
            moving: false,
        }
    }
}

impl PreviewState {
    /// Files got other numbers by saving.
    pub fn moved(&mut self, f: impl Fn(Row) -> Option<Row>) {
        self.row = self.row.and_then(f);
    }
}

impl App {
    pub(super) fn preview_pane(&mut self, ui: &mut Ui) {
        self.update_preview(ui.ctx());
        let row = self.sel.cursor.filter(|_| self.sel.len() > 0);
        let Some((row, a)) = row.and_then(|r| Some((r, self.arc(r.arc)?.clone()))) else {
            return self.archive_facts(ui);
        };
        let f = &a.files[row.file as usize];
        ui.add(egui::Label::new(RichText::new(&*f.name).size(17.0).strong()).truncate());
        if self.sel.len() > 1 {
            let more = format!("and {} more selected", theme::count(self.sel.len() - 1));
            ui.label(RichText::new(more).size(SMALL).color(theme::DIM));
        }
        ui.add_space(4.0);
        // Editors need the room more than the facts do.
        let editing = self.preview.edit.is_some() || self.preview.preset.is_some() || self.preview.mate.is_some() || self.preview.doc.is_some() || self.preview.text.is_some();
        let half = if editing { 120.0 } else { ui.available_height() * 0.45 };
        egui::Panel::bottom(if editing { "facts while editing" } else { "facts" })
            .frame(egui::Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() }))
            .resizable(true)
            .default_size(half)
            .size_range(80.0..=(ui.available_height() - 80.0).max(81.0))
            .show(ui, |ui| self.file_facts(ui, &a, row));
        egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| self.content(ui));
    }

    fn update_preview(&mut self, ctx: &egui::Context) {
        let row = self.sel.cursor.filter(|_| self.sel.len() > 0);
        if self.preview.row != row {
            // Moving on finishes what was typed before.
            self.commit_edits();
            self.preview.edit = None;
            self.preview.preset = None;
            self.preview.mate = None;
            self.preview.doc = None;
            self.preview.text = None;
            self.preview.wide = false;
        }
        let p = &mut self.preview;
        if p.row != row || std::mem::take(&mut p.stale) {
            // The old picture stays until the new one is ready, so nothing flickers.
            if p.row != row {
                p.view.recenter();
                p.moving = true;
            }
            p.row = row;
            p.ticket += 1;
            match row.and_then(|r| self.by_uid.get(&r.arc).map(|i| (r, &self.open[*i].arc))) {
                Some((r, a)) => {
                    let _ = p.ask.send((p.ticket, a.clone(), r.file, self.open.clone()));
                }
                None => {
                    p.shown = None;
                    p.texture = None;
                    p.model = None;
                }
            }
        }
        while let Ok(mut a) = p.answers.try_recv() {
            if a.ticket != p.ticket {
                continue;
            }
            p.texture = None;
            if let Ok((_, Preview { content: Content::Picture(pic), .. })) = &a.result {
                let img = egui::ColorImage::from_rgba_unmultiplied(pic.shown, &pic.rgba);
                p.texture = Some(ctx.load_texture("preview", img, egui::TextureOptions::LINEAR));
            }
            p.model = None;
            if let Ok((_, view)) = &mut a.result {
                // The drawing code keeps the model for itself.
                view.content = match std::mem::replace(&mut view.content, Content::Empty) {
                    Content::Model(m, head) => {
                        p.model = Some(Shared::new(*m));
                        p.model_id = a.ticket;
                        Content::Hex(head)
                    }
                    Content::Menu(m, head, icon) => {
                        let icon = icon.map(|i| {
                            let i = egui::ColorImage::from_rgba_unmultiplied(i.shown, &i.rgba);
                            ctx.load_texture("menu icon", i, egui::TextureOptions::LINEAR)
                        });
                        match p.edit.as_mut().filter(|e| Some(e.row) == p.row) {
                            // Our own change coming back: don't disturb the typing.
                            Some(e) if e.saved == *m || e.menu == *m => e.icon = icon,
                            _ => p.edit = p.row.map(|r| MenuEdit::new(r, *m, icon)),
                        }
                        Content::Hex(head)
                    }
                    Content::Mate(m, head) => {
                        let bytes = m.to_bytes();
                        match p.mate.as_mut().filter(|e| Some(e.row) == p.row) {
                            // Our own change coming back: don't disturb the editing.
                            Some(e) if e.saved == bytes || e.mate.to_bytes() == bytes => {}
                            _ => p.mate = p.row.map(|r| MateEdit::new(r, *m)),
                        }
                        Content::Hex(head)
                    }
                    Content::Doc(d, bytes) => {
                        match p.doc.as_mut().filter(|e| Some(e.row) == p.row) {
                            // Our own change coming back: don't disturb the editing.
                            Some(e) if e.saved == bytes => {}
                            _ => p.doc = p.row.map(|r| DocEdit::new(r, *d, bytes.clone())),
                        }
                        Content::Hex(bytes[..bytes.len().min(preview::HEX_BYTES)].to_vec())
                    }
                    Content::Preset(b, picture) => {
                        let found = std::mem::take(&mut a.found);
                        let head = b[..b.len().min(preview::HEX_BYTES)].to_vec();
                        match p.preset.as_mut().filter(|e| Some(e.row) == p.row && e.holds(&b)) {
                            Some(e) => e.refresh(found),
                            None => {
                                let picture = picture.map(|i| {
                                    let i = egui::ColorImage::from_rgba_unmultiplied(i.shown, &i.rgba);
                                    ctx.load_texture("preset", i, egui::TextureOptions::LINEAR)
                                });
                                p.preset = p.row.and_then(|r| PresetEdit::new(r, b, picture, found));
                            }
                        }
                        Content::Hex(head)
                    }
                    other => other,
                };
            }
            p.fresh = std::mem::take(&mut p.moving);
            p.shown = Some(a.result);
        }
    }

    fn content(&mut self, ui: &mut Ui) {
        let fresh = std::mem::take(&mut self.preview.fresh);
        if let Some(e) = self.preview.text.as_mut().filter(|e| Some(e.row) == self.preview.row) {
            let asked = e.show(ui, &self.marks, self.preview.wide);
            if !asked.typing || asked.done {
                self.commit_text();
            }
            if asked.toggle {
                self.preview.wide = !self.preview.wide;
            } else if asked.widen {
                self.preview.wide = true;
            }
            if asked.done {
                self.preview.text = None;
                self.preview.wide = false;
                self.preview.stale = true;
            }
            return;
        }
        if self.preview.edit.is_some() || self.preview.preset.is_some() || self.preview.mate.is_some() || self.preview.doc.is_some() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (bytes, text) in [(false, "Edit"), (true, "Bytes")] {
                    if ui.selectable_label(self.preview.menu_bytes == bytes, RichText::new(text).size(SMALL)).clicked() {
                        self.preview.menu_bytes = bytes;
                    }
                }
            });
            if !self.preview.menu_bytes {
                let p = &mut self.preview;
                let mut typing = p.edit.as_mut().is_some_and(|e| e.show(ui, fresh));
                typing |= p.preset.as_mut().is_some_and(|e| e.show(ui, fresh));
                let asked = p.mate.as_mut().map(|e| e.show(ui, fresh)).unwrap_or_default();
                typing |= p.doc.as_mut().is_some_and(|e| e.show(ui, fresh));
                if !typing && !asked.busy {
                    self.commit_edits();
                }
                if let Some(name) = asked.find {
                    self.find_texture(&name);
                }
                return;
            }
        }
        let row = self.preview.row;
        let is_tex = |r: Row| {
            self.arc(r.arc).is_some_and(|a| a.files[r.file as usize].ext().eq_ignore_ascii_case("tex"))
        };
        if let Some(r) = row.filter(|r| self.preview.texture.is_some() && is_tex(*r)) {
            ui.horizontal(|ui| {
                if ui.small_button("Save as PNG...").clicked() {
                    self.pick(Pick::SavePng(r));
                }
                if ui.small_button("Replace picture...").on_hover_text("Put a PNG or JPEG into this texture").clicked() {
                    self.pick(Pick::ReplacePicture(r));
                }
            });
        }
        let is_sound = |r: Row| {
            self.arc(r.arc).is_some_and(|a| {
                let e = a.files[r.file as usize].ext();
                e.eq_ignore_ascii_case("ogg") || e.eq_ignore_ascii_case("opus")
            })
        };
        match row.filter(|r| is_sound(*r)).and_then(|r| Some((r, self.arc(r.arc)?.clone()))) {
            Some((r, a)) => self.audio.bar(ui, r, &a, &mut self.settings.volume),
            None => self.audio.stop(),
        }
        let marks = self.marks.clone();
        let p = &mut self.preview;
        let (_, view) = match &p.shown {
            None => return,
            Some(Err(e)) => {
                ui.label(RichText::new(format!("Can't show this file: {e}")).color(theme::WARN));
                return;
            }
            Some(Ok(v)) => v,
        };
        if p.model.is_some() {
            p.view.switches(ui);
        }
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 5.0, theme::BG);
        if let Some(m) = p.model.as_ref().filter(|_| !p.view.hex) {
            return p.view.show(ui, full, m, p.model_id);
        }
        match &view.content {
            Content::Model(..) | Content::Menu(..) | Content::Mate(..) | Content::Doc(..) | Content::Preset(..) => {}
            Content::Empty => {
                line(ui, full, "Empty file", theme::BASE, theme::DIM, egui::Align2::CENTER_CENTER);
            }
            Content::Picture(pic) => {
                let Some(t) = &p.texture else { return };
                let real = vec2(pic.shown[0] as f32, pic.shown[1] as f32) / ui.ctx().pixels_per_point();
                let room = full.size() - vec2(12.0, 12.0);
                let fit = (room.x / real.x).min(room.y / real.y);
                let hint = "Click to switch between fitted and actual size";
                if p.actual_size && fit < 1.0 {
                    let area = egui::ScrollArea::both().auto_shrink(false);
                    area.show(ui, |ui| {
                        let (r, resp) = ui.allocate_exact_size(real, Sense::click());
                        paint_picture(ui, r, t);
                        if resp.on_hover_text(hint).clicked() {
                            p.actual_size = false;
                        }
                    });
                } else {
                    // Small pictures are enlarged a little, never blown up.
                    let size = real * fit.min(if p.actual_size { 1.0 } else { 3.0 }).max(0.001);
                    let r = egui::Rect::from_center_size(full.center(), size);
                    paint_picture(ui, r, t);
                    if ui.interact(r, ui.scope_id().with("picture"), Sense::click()).on_hover_text(hint).clicked() {
                        p.actual_size = !p.actual_size;
                    }
                }
            }
            Content::Text { text, cut } => {
                let edit = ui
                    .add(egui::Button::new(RichText::new("Edit text").size(SMALL)))
                    .on_hover_text("Change this file here; Save writes it into the archive")
                    .clicked();
                text_area(ui, text, *cut, fresh, &marks);
                if let Some(r) = row.filter(|_| edit) {
                    self.edit_text(r);
                }
            }
            Content::Hex(data) => {
                let height = 18.0;
                let mono = theme::mono(13.0);
                let char_w = ui.painter().layout_no_wrap("0".into(), mono.clone(), theme::TEXT).size().x;
                // Offset, three characters per byte, the text column and the gaps.
                let fits = |n: f32| (4.0 + 3.0 * n + 1.0 + n) * char_w + 30.0 < full.width();
                let across = if fits(16.0) { 16 } else { 8 };
                ui.spacing_mut().item_spacing.y = 0.0;
                area(fresh).show_rows(ui, height, data.len().div_ceil(across), |ui, range| {
                    for i in range {
                        let part = &data[i * across..data.len().min((i + 1) * across)];
                        let mut hex = String::new();
                        let mut text = String::new();
                        for n in 0..across {
                            match part.get(n) {
                                Some(b) => hex += &format!("{b:02x} "),
                                None => hex += "   ",
                            }
                            if n == 7 && across == 16 {
                                hex.push(' ');
                            }
                        }
                        text.extend(part.iter().map(|b| if (32..127).contains(b) { *b as char } else { '.' }));
                        ui.horizontal(|ui| {
                            ui.set_height(height);
                            ui.spacing_mut().item_spacing.x = 10.0;
                            for (s, c) in [(format!("{:04x}", i * across), theme::DIM), (hex, theme::TEXT), (text, theme::accent())] {
                                ui.add(egui::Label::new(RichText::new(s).font(mono.clone()).color(c)).extend());
                            }
                        });
                    }
                });
            }
        }
    }

    fn file_facts(&mut self, ui: &mut Ui, a: &Archive, row: Row) {
        let f = &a.files[row.file as usize];
        let shown = self.preview.shown.as_ref().and_then(|r| r.as_ref().ok());
        let mut facts: Vec<(&str, String)> = vec![];
        let info = f.info.or(shown.map(|s| s.0));
        if let Some(i) = info.filter(|_| a.folder) {
            facts.push(("Size", exact(i.raw as u64)));
        } else if let Some(i) = info {
            facts.push(("Raw size", exact(i.raw as u64)));
            facts.push(("Stored size", exact(if i.raw == 0 { 0 } else { i.stored as u64 })));
            facts.push(("Method", i.method_name().into()));
            if i.raw > 0 {
                facts.push(("Ratio", format!("{:.1} %", i.stored as f64 * 100.0 / i.raw as f64)));
            }
        }
        if let Some((_, p)) = shown {
            facts.extend(p.facts.iter().map(|(k, v)| (*k, v.clone())));
        }
        facts.push(("Path", a.file_path(row.file)));
        if a.folder {
            facts.push(("Folder", a.path().map_or(String::new(), |p| p.display().to_string())));
            if f.is_new() {
                facts.push(("State", "changed - not saved yet".into()));
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| table(ui, &facts, a));
            return;
        }
        facts.push(("Archive", a.path().map_or(a.title.clone(), |p| p.display().to_string())));
        facts.push(("Archive version", a.version_text()));
        match f.offset() {
            Some(o) => facts.push(("Offset", format!("{o} (0x{:x} in the file)", o + DATA_START))),
            None => facts.push(("Offset", "new - set when saving".into())),
        }
        facts.push(("UTF-16 hash", format!("{:016x}", f.h16)));
        facts.push(("UTF-8 hash", format!("{:016x}", f.h8)));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| table(ui, &facts, a));
    }

    /// Shown while no file is selected.
    fn archive_facts(&mut self, ui: &mut Ui) {
        let uid = match self.scope {
            Scope::Archive(u) | Scope::Dir(u, _) => Some(u),
            Scope::All if self.open.len() == 1 => Some(self.open[0].arc.uid),
            Scope::All => None,
        };
        let Some(i) = uid.and_then(|u| self.by_uid.get(&u)) else {
            // Painted, not laid out: a stretched label would push the pane wider and wider.
            let text = "Select a file to see its preview";
            let area = ui.available_rect_before_wrap();
            return line(ui, area, text, theme::BASE, theme::DIM, egui::Align2::CENTER_CENTER);
        };
        let (a, files) = (self.open[*i].arc.clone(), self.open[*i].index.len());
        ui.add(egui::Label::new(RichText::new(&a.title).size(17.0).strong()).truncate());
        ui.add_space(8.0);
        let mut facts = vec![
            ("Files", theme::count(files)),
            ("Folders", theme::count(a.dirs.iter().filter(|d| d.alive).count() - 1)),
            ("Data", exact(a.data_len)),
        ];
        if a.folder {
            facts.push(("Saving", "changed files are written to their place in this folder".into()));
        } else {
            facts.push(("Archive version", a.version_text()));
        }
        if !a.extra_chunks.is_empty() {
            let kinds: Vec<String> = a.extra_chunks.iter().map(|c| c.0.to_string()).collect();
            facts.push(("Unknown tables", format!("{} (kept as they are)", kinds.join(", "))));
        }
        if let Some(b) = a.unlocked_by() {
            facts.push(("Protected", format!("yes, opened with {}", b.display())));
            facts.push(("Saving", "as an ordinary archive under a new name".into()));
        }
        facts.push(("Location", a.path().map_or("not saved yet".into(), |p| p.display().to_string())));
        table(ui, &facts, &a);
        for w in &a.warnings {
            ui.add_space(6.0);
            ui.label(RichText::new(w).color(theme::WARN));
        }
    }
}

fn exact(n: u64) -> String {
    if n < 1024 { format!("{n} bytes") } else { format!("{} ({} bytes)", theme::size(n), theme::count(n as usize)) }
}

/// Label and value per line; a click copies the value.
fn table(ui: &mut Ui, facts: &[(&str, String)], a: &Archive) {
    ui.spacing_mut().item_spacing = vec2(10.0, 5.0);
    let left = 112.0;
    for (k, v) in facts {
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(left, 18.0), |ui| {
                ui.set_min_width(left);
                ui.label(RichText::new(*k).size(SMALL).color(theme::DIM));
            });
            let odd = *k == "Archive version" && a.version() != DEFAULT_VERSION;
            let color = if odd || *k == "Note" { theme::WARN } else { theme::TEXT };
            let text = RichText::new(v).size(SMALL).color(color);
            let r = ui.add(egui::Label::new(text).wrap().sense(Sense::click()));
            if r.on_hover_text("Click to copy").clicked() {
                ui.ctx().copy_text(v.clone());
            }
        });
    }
}

/// On a checkerboard, so transparent parts can be told apart.
fn paint_picture(ui: &Ui, r: egui::Rect, t: &TextureHandle) {
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let seen = p.clip_rect();
    if !seen.is_positive() {
        return;
    }
    p.rect_filled(r, 0.0, Color32::from_gray(0x3a));
    let step = 12.0;
    let cells = |from: f32, to: f32, origin: f32| {
        (((from - origin) / step).floor() as i32)..=(((to - origin) / step).ceil() as i32)
    };
    for y in cells(seen.top(), seen.bottom(), r.top()) {
        for x in cells(seen.left(), seen.right(), r.left()) {
            if (x + y) % 2 == 0 {
                let min = r.min + vec2(x as f32, y as f32) * step;
                p.rect_filled(egui::Rect::from_min_size(min, vec2(step, step)), 0.0, Color32::from_gray(0x4c));
            }
        }
    }
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    p.image(t.id(), r, uv, Color32::WHITE);
}

/// A scroll area that starts at the top for a new file.
pub fn area(fresh: bool) -> egui::ScrollArea {
    let a = egui::ScrollArea::both().auto_shrink(false);
    if fresh { a.scroll_offset(egui::Vec2::ZERO) } else { a }
}

/// Where `marks` (lowercase) are in `text`, in order and not overlapping.
pub(super) fn find_marks(text: &str, marks: &[String]) -> Vec<std::ops::Range<usize>> {
    let lower = text.to_lowercase();
    // Lowercase only works as a stand-in when it keeps every byte in place.
    let hay = if lower.len() == text.len() { lower.as_str() } else { text };
    let mut spans: Vec<std::ops::Range<usize>> = marks
        .iter()
        .filter(|m| !m.is_empty())
        .flat_map(|m| {
            let f = memchr::memmem::Finder::new(m.as_bytes()).into_owned();
            f.find_iter(hay.as_bytes()).map(|i| i..i + m.len()).collect::<Vec<_>>()
        })
        .filter(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
        .collect();
    spans.sort_by_key(|r| r.start);
    let mut out: Vec<std::ops::Range<usize>> = vec![];
    for r in spans {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// Text that can be selected and copied, with line numbers. What the search
/// found inside is marked, and a new file opens at the first place.
fn text_area(ui: &mut Ui, text: &str, cut: bool, fresh: bool, marks: &[String]) {
    let id = egui::Id::unique("text preview");
    if fresh {
        // Nothing stays selected from the file before.
        egui::TextEdit::store_state(ui.ctx(), id, Default::default());
    }
    let spans = find_marks(text, marks);
    // Jump again when the search changes while the file stays.
    let seen = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (marks, text.len()).hash(&mut h);
        h.finish()
    };
    let changed = ui.ctx().data_mut(|d| {
        let key = id.with("marks");
        let before = d.get_temp::<u64>(key);
        d.insert_temp(key, seen);
        before != Some(seen)
    });
    // Which place is the current one; F3 and Shift+F3 step, too.
    let at_key = id.with("at");
    let mut cur = if fresh || changed { 0 } else { ui.ctx().data_mut(|d| d.get_temp::<usize>(at_key)).unwrap_or(0) };
    let mut jump = (fresh || changed) && !spans.is_empty();
    if !marks.is_empty() {
        let n = spans.len();
        let (mut back, mut on) = ui.input_mut(|i| {
            (i.consume_key(egui::Modifiers::SHIFT, egui::Key::F3), i.consume_key(egui::Modifiers::NONE, egui::Key::F3))
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            back |= ui.add_enabled(n > 1, egui::Button::new("▲").small()).on_hover_text("Place before (Shift+F3)").clicked();
            on |= ui.add_enabled(n > 1, egui::Button::new("▼").small()).on_hover_text("Next place (F3)").clicked();
            let says = match n {
                0 => "Not in what the preview shows".to_owned(),
                _ => format!("{} of {n} found", cur.min(n - 1) + 1),
            };
            ui.label(RichText::new(says).size(SMALL).color(theme::DIM));
        });
        if n > 0 && (back || on) {
            cur = if on { (cur + 1) % n } else { (cur + n - 1) % n };
            jump = true;
        }
    }
    let cur = cur.min(spans.len().saturating_sub(1));
    ui.ctx().data_mut(|d| d.insert_temp(at_key, cur));
    let font = theme::mono(14.0);
    area(fresh).show(ui, |ui| {
        let mut plain = |ui: &Ui, t: &dyn egui::TextBuffer, _: f32| {
            let t = t.as_str();
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            let normal = egui::TextFormat::simple(font.clone(), theme::TEXT);
            let marked = egui::TextFormat {
                background: Color32::from_rgb(0x6a, 0x52, 0x14),
                color: Color32::WHITE,
                ..normal.clone()
            };
            let current = egui::TextFormat { background: Color32::from_rgb(0xc0, 0x8a, 0x1a), color: Color32::BLACK, ..marked.clone() };
            let mut at = 0;
            for (k, r) in spans.iter().enumerate() {
                job.append(&t[at..r.start], 0.0, normal.clone());
                job.append(&t[r.clone()], 0.0, if k == cur { current.clone() } else { marked.clone() });
                at = r.end;
            }
            job.append(&t[at..], 0.0, normal);
            ui.painter().layout_job(job)
        };
        let out = egui::TextEdit::multiline(&mut &*text)
            .id(id)
            .layouter(&mut plain)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 58, right: 10, top: 6, bottom: 6 }))
            .desired_width(f32::INFINITY)
            .show(ui);
        line_numbers(ui, &out, &font);
        if jump {
            let chars = text[..spans[cur].start].chars().count();
            let r = out.galley.pos_from_cursor(egui::text::CCursor::new(chars));
            ui.scroll_to_rect(r.translate(out.galley_pos.to_vec2()).expand(4.0), Some(egui::Align::Center));
        }
        if cut {
            ui.label(RichText::new("The preview ends here - export the file to see the rest").color(theme::DIM));
        }
    });
}

/// Line numbers left of a text field's rows, only for the rows in sight.
pub(super) fn line_numbers(ui: &Ui, out: &egui::text_edit::TextEditOutput, font: &egui::FontId) {
    let seen = ui.clip_rect();
    for (i, row) in out.galley.rows.iter().enumerate() {
        let y = out.galley_pos.y + row.min_y();
        if y > seen.bottom() {
            break;
        }
        if y + 30.0 > seen.top() {
            let at = egui::pos2(out.galley_pos.x - 12.0, y);
            let color = Color32::from_rgb(0x6b, 0x74, 0x83);
            ui.painter().text(at, egui::Align2::RIGHT_TOP, i + 1, font.clone(), color);
        }
    }
}
