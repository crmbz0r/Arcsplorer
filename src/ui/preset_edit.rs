//! Editing a `.preset` of COM3D2 or CR EditSystem in the preview pane.

use std::collections::HashMap;

use eframe::egui::{self, DragValue, RichText, TextEdit, TextureHandle, Ui, vec2};

use super::App;
use super::items::label;
use super::theme::{self, SMALL};
use arcsplorer::kces;
use arcsplorer::preset::{KINDS, Preset, parse_preset};
use arcsplorer::search::Row;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Items,
    Body,
    Colours,
}

/// Where items were found: the archive's name, and whether it's a Mod folder.
/// None = nothing is open that has any items.
pub type Found = Option<HashMap<String, (String, bool)>>;

pub struct PresetEdit {
    pub row: Row,
    bytes: Vec<u8>,
    saved: Vec<u8>,
    preset: Preset,
    /// Set for presets of CR EditSystem, which are packed.
    kces: Option<kces::Editor>,
    changed: bool,
    /// Also list places where nothing is worn.
    empty: bool,
    /// What is typed into the file fields.
    files: Vec<String>,
    picture: Option<TextureHandle>,
    found: Found,
    page: Page,
}

impl PresetEdit {
    pub fn new(
        row: Row,
        bytes: Vec<u8>,
        picture: Option<TextureHandle>,
        found: Found,
    ) -> Option<Self> {
        let kces = kces::Editor::new(&bytes);
        let preset = match &kces {
            Some(k) => Preset::of_kces(&k.parts),
            None => parse_preset(&bytes)?,
        };
        let files = preset.parts.iter().map(|p| p.file.clone()).collect();
        Some(Self { row, saved: bytes.clone(), bytes, preset, kces, changed: false, empty: false, files, picture, found, page: Page::Items })
    }
    pub fn holds(&self, bytes: &[u8]) -> bool {
        self.saved == bytes || self.bytes == bytes
    }
    /// The same preset came back after a change.
    pub fn refresh(&mut self, found: Found) {
        self.found = found;
    }
    fn set_file(&mut self, i: usize) {
        let file = self.files[i].trim().to_owned();
        if let Some(k) = &mut self.kces {
            self.changed |= k.set_file(i, &file).is_some();
            self.preset = Preset::of_kces(&k.parts);
        } else {
            self.preset.set_file(&mut self.bytes, i, &file);
            if let Some(p) = parse_preset(&self.bytes) {
                self.preset = p;
            }
        }
        self.files[i] = self.preset.parts[i].file.clone();
    }

    /// True while something is being typed or dragged.
    pub fn show(&mut self, ui: &mut Ui, fresh: bool) -> bool {
        let mut busy = false;
        ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
        ui.horizontal_top(|ui| {
            if let Some(t) = &self.picture {
                let k = (96.0 / t.resolution_vec2().max_elem()).min(1.0);
                ui.image((t.id(), t.resolution_vec2() * k));
            }
            ui.vertical(|ui| {
                if self.kces.is_some() {
                    ui.label(RichText::new("CR EditSystem preset").size(SMALL));
                    ui.checkbox(&mut self.empty, RichText::new("Also empty places").size(SMALL))
                        .on_hover_text("Places where nothing is worn (items ending in _del)");
                    return;
                }
                ui.label(RichText::new("Applies to").size(SMALL).color(theme::DIM));
                for (i, name) in KINDS.iter().enumerate() {
                    if ui.radio(self.preset.kind == i as i32, *name).clicked() {
                        self.preset.set_kind(&mut self.bytes, i as i32);
                        self.preset.kind = i as i32;
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (page, text) in [(Page::Items, "Items"), (Page::Body, "Body"), (Page::Colours, "Colours")] {
                if page == Page::Colours && self.kces.is_some() {
                    continue;
                }
                if ui.selectable_label(self.page == page, RichText::new(text).size(SMALL)).clicked() {
                    self.page = page;
                }
            }
        });
        let area = super::preview::area(fresh).id_salt(("preset", self.page as u8));
        area.show(ui, |ui| match self.page {
            Page::Items => busy |= self.items(ui),
            Page::Body => busy |= self.body(ui),
            Page::Colours => busy |= self.colours(ui),
        });
        busy
    }

    fn items(&mut self, ui: &mut Ui) -> bool {
        let mut busy = false;
        if self.found.is_none() && self.kces.is_none() {
            let text = "Scan the game folder to see which of these items you have.";
            ui.label(RichText::new(text).size(SMALL).color(theme::DIM));
        }
        // CR EditSystem keeps most items outside of archives: a missing one means nothing.
        let new = self.kces.is_some();
        if let Some(found) = self.found.as_ref().filter(|_| !new) {
            let worn = || self.preset.parts.iter().map(|p| p.file.to_lowercase()).filter(|f| !f.is_empty());
            let missing = worn().filter(|f| !found.contains_key(f)).count();
            let mods = worn().filter(|f| found.get(f).is_some_and(|p| p.1)).count();
            ui.horizontal(|ui| {
                let official = worn().count() - missing - mods;
                for (n, text, color) in
                    [(official, "official", theme::TEXT), (mods, "mod", theme::accent()), (missing, "not found", theme::WARN)]
                {
                    ui.label(RichText::new(format!("{n} {text}")).size(SMALL).color(color));
                }
            });
        }
        let mut change = None;
        let width = (ui.clip_rect().width() - if new { 130.0 } else { 210.0 }).clamp(150.0, 320.0);
        egui::Grid::new("preset items").num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
            for (i, p) in self.preset.parts.iter().enumerate().filter(|(_, p)| p.is_item()) {
                let more: &[String] = self.kces.as_ref().map_or(&[], |k| &k.parts[i].more);
                let nothing = |f: &String| f.is_empty() || f.to_lowercase().contains("_del.");
                if new && !self.empty && nothing(&self.files[i]) && more.iter().all(nothing) {
                    continue;
                }
                ui.label(RichText::new(label(&p.name.to_lowercase())).size(SMALL)).on_hover_text(&p.name);
                let place = self.found.as_ref().map(|f| f.get(&p.file.to_lowercase()));
                let color = match place {
                    Some(None) if !p.file.is_empty() && !new => theme::WARN,
                    Some(Some((_, true))) => theme::accent(),
                    _ => theme::TEXT,
                };
                let edit = TextEdit::singleline(&mut self.files[i]).font(theme::font(SMALL)).text_color(color);
                let r = ui.add_sized([width, 23.0], edit);
                busy |= r.has_focus();
                if !r.has_focus() && self.files[i].trim() != p.file {
                    change = Some(i);
                }
                let (text, color) = match place.flatten() {
                    _ if p.file.is_empty() || self.found.is_none() => (String::new(), theme::DIM),
                    Some((place, false)) => (place.clone(), theme::DIM),
                    Some((place, true)) => (place.clone(), theme::accent()),
                    None if new => (String::new(), theme::DIM),
                    None => ("not found".into(), theme::WARN),
                };
                ui.label(RichText::new(text).size(12.0).color(color));
                ui.end_row();
                for f in more.iter().filter(|f| self.empty || !nothing(f)) {
                    ui.label("");
                    let text = RichText::new(f).size(12.0).color(theme::DIM);
                    ui.add_sized([width, 14.0], egui::Label::new(text).truncate()).on_hover_text(f);
                    ui.end_row();
                }
            }
        });
        if let Some(i) = change {
            self.set_file(i);
        }
        busy
    }

    fn body(&mut self, ui: &mut Ui) -> bool {
        let mut busy = false;
        egui::Grid::new("preset body").num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
            let sliders = |p: &arcsplorer::preset::Part| !p.is_item() && p.kind != 0 && p.min < p.max;
            for i in 0..self.preset.parts.len() {
                let p = &self.preset.parts[i];
                if !sliders(p) {
                    continue;
                }
                ui.label(RichText::new(&p.name).size(SMALL));
                // A value outside its limits is shown, and only changed on request.
                let range = p.min.min(p.value)..=p.max.max(p.value);
                let (limits, mut v) = (format!("{} to {}", p.min, p.max), p.value);
                let r = ui.add(DragValue::new(&mut v).range(range));
                busy |= r.has_focus() || r.dragged();
                if r.changed() {
                    if let Some(k) = &mut self.kces {
                        k.set_value(i, v);
                        self.changed = true;
                    } else {
                        self.preset.set_value(&mut self.bytes, i, v);
                    }
                    self.preset.parts[i].value = v;
                }
                ui.label(RichText::new(limits).size(12.0).color(theme::DIM));
                ui.end_row();
            }
        });
        busy
    }

    fn colours(&mut self, ui: &mut Ui) -> bool {
        const HEAD: [&str; 11] = [
            "", "Use", "Hue", "Saturation", "Brightness", "Contrast", "Shadow", "S. hue", "S. saturation",
            "S. brightness", "S. contrast",
        ];
        let mut busy = false;
        egui::Grid::new("preset colours").num_columns(HEAD.len()).spacing([8.0, 4.0]).show(ui, |ui| {
            for h in HEAD {
                ui.label(RichText::new(h).size(12.0).color(theme::DIM));
            }
            ui.end_row();
            for i in 0..self.preset.colours.len() {
                let c = &mut self.preset.colours[i];
                ui.label(RichText::new(c.name.replace('_', " ").to_lowercase()).size(SMALL));
                let mut changed = ui.checkbox(&mut c.used, "").changed();
                for v in &mut c.values {
                    let most = (*v).max(511);
                    let r = ui.add(DragValue::new(v).range(0..=most));
                    busy |= r.has_focus() || r.dragged();
                    changed |= r.changed();
                }
                let (used, values) = (c.used, c.values);
                if changed {
                    self.preset.set_colour(&mut self.bytes, i, used, values);
                }
                ui.end_row();
            }
        });
        busy
    }
}

impl App {
    /// Take over changes to the preset. Nothing is written to disk.
    pub(super) fn commit_preset(&mut self) {
        let Some(e) = &mut self.preview.preset else { return };
        // Text that is still in a field when moving on counts, too.
        for i in 0..e.files.len() {
            if e.files[i].trim() != e.preset.parts[i].file {
                e.set_file(i);
            }
        }
        if e.changed && self.saving != Some(e.row.arc) {
            e.changed = false;
            match e.kces.as_ref().and_then(|k| k.save()) {
                Some(b) => e.bytes = b,
                None => return self.say("This preset can't be changed"),
            }
        }
        if e.bytes == e.saved || self.saving == Some(e.row.arc) {
            return;
        }
        e.saved = e.bytes.clone();
        let (row, bytes) = (e.row, e.bytes.clone());
        if self.put_contents(row, "edit preset", &bytes) {
            self.say("Preset changed - not saved yet");
        }
    }

    pub(super) fn commit_edits(&mut self) {
        self.commit_menu();
        self.commit_preset();
        self.commit_mate();
        self.commit_doc();
        self.commit_text();
    }
}
