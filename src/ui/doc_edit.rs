//! The tree editor for files described in `arcsplorer::schema` (.pmat, .psk, .phy, .col, .anm).
//!
//! Every value is shown with its name; groups and lists fold. Values that decide the file's
//! layout are shown but can't be changed. Like the other editors, a change goes into the archive
//! once nothing is being typed or dragged (one undo step), and Save writes it.

use eframe::egui::{self, CollapsingHeader, DragValue, RichText, TextEdit, Ui, vec2};

use super::App;
use super::theme::{self, SMALL};
use arcsplorer::schema::{Doc, Item, Val};
use arcsplorer::search::Row;

/// Lists longer than this show their first items only; the rest stays as it is.
const SHOWN: usize = 500;
const LABEL_W: f32 = 150.0;

pub struct DocEdit {
    pub row: Row,
    pub doc: Doc,
    /// The bytes the archive in memory holds.
    pub saved: Vec<u8>,
    /// Something was changed since the last write; comparing large files every frame is costly.
    touched: bool,
}

#[derive(Default)]
struct State {
    busy: bool,
    touched: bool,
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_sized([LABEL_W, 20.0], egui::Label::new(RichText::new(text).size(SMALL).color(theme::DIM)).truncate());
}

fn value(ui: &mut Ui, val: &mut Val, fixed: bool, st: &mut State) {
    if fixed {
        let text = match val {
            Val::Str(s) => s.clone(),
            Val::I32(v) => v.to_string(),
            Val::F32(v) => v.to_string(),
            Val::U8(v) => v.to_string(),
            Val::Bytes(b) => format!("{} bytes, kept as they are", b.len()),
        };
        ui.label(RichText::new(text).size(SMALL).color(theme::TEXT)).on_hover_text("Decides the layout of the file: not changed here");
        return;
    }
    let r = match val {
        Val::Str(s) => ui.add(TextEdit::singleline(s).font(theme::font(SMALL)).desired_width(ui.available_width().clamp(80.0, 320.0))),
        Val::I32(v) => ui.add(DragValue::new(v)),
        Val::F32(v) => ui.add(DragValue::new(v).speed(0.01).max_decimals(6).min_decimals(2)),
        Val::U8(v) => ui.add(DragValue::new(v).range(0..=255)),
        Val::Bytes(b) => ui.label(format!("{} bytes", b.len())),
    };
    st.busy |= r.has_focus() || r.dragged();
    st.touched |= r.changed();
}

/// A small group of plain numbers (a vector, a keyframe) on one line.
fn numbers_only(items: &[Item]) -> bool {
    !items.is_empty() && items.len() <= 4 && items.iter().all(|i| matches!(i, Item::Field { val: Val::F32(_), fixed: false, .. }))
}

fn items(ui: &mut Ui, list: &mut [Item], depth: usize, st: &mut State) {
    let n = list.len();
    for (i, item) in list.iter_mut().enumerate().take(SHOWN) {
        ui.push_id(i, |ui| match item {
            Item::Field { label: l, val, fixed } => {
                ui.horizontal(|ui| {
                    label(ui, l);
                    value(ui, val, *fixed, st);
                });
            }
            Item::Group { label: l, items: inner, list: is_list } => {
                if numbers_only(inner) {
                    ui.horizontal(|ui| {
                        label(ui, l);
                        for it in inner.iter_mut() {
                            if let Item::Field { label: name, val, fixed } = it {
                                value(ui, val, *fixed, st);
                                ui.label(RichText::new(name.as_str()).size(11.0).color(theme::DIM));
                            }
                        }
                    });
                    return;
                }
                let title = if *is_list { format!("{l} ({})", inner.len()) } else { l.clone() };
                let open = depth == 0 && !*is_list || *is_list && inner.len() <= 3 && depth < 2;
                CollapsingHeader::new(RichText::new(title).size(SMALL))
                    .id_salt(("doc group", depth, i))
                    .default_open(open)
                    .show(ui, |ui| items(ui, inner, depth + 1, st));
            }
        });
    }
    if n > SHOWN {
        ui.label(RichText::new(format!("... and {} more, not shown and kept as they are", n - SHOWN)).size(SMALL).color(theme::DIM));
    }
}

impl DocEdit {
    pub fn new(row: Row, doc: Doc, saved: Vec<u8>) -> Self {
        Self { row, doc, saved, touched: false }
    }

    /// True while something is being typed or dragged.
    pub fn show(&mut self, ui: &mut Ui, fresh: bool) -> bool {
        let mut st = State::default();
        ui.label(RichText::new(self.doc.format.name()).size(SMALL).color(theme::DIM));
        ui.add_space(2.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
        super::preview::area(fresh).id_salt("doc fields").show(ui, |ui| items(ui, &mut self.doc.items, 0, &mut st));
        self.touched |= st.touched;
        st.busy
    }
}

impl App {
    /// Take over what was changed in the tree editor. Nothing is written to disk.
    pub(super) fn commit_doc(&mut self) {
        let Some(e) = &mut self.preview.doc else { return };
        if !e.touched || self.saving == Some(e.row.arc) {
            return;
        }
        e.touched = false;
        let Some(bytes) = e.doc.to_bytes() else {
            return self.complain("This file could not be put together again; nothing was changed");
        };
        if bytes == e.saved {
            return;
        }
        e.saved = bytes.clone();
        let row = e.row;
        if self.put_contents(row, "edit file", &bytes) {
            self.say("File changed - not saved yet");
        }
    }
}
