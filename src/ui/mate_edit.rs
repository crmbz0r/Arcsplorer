//! Editing a `.mate` material in the preview pane: shader, textures, colours and numbers.
//!
//! Like the menu editor, a change goes into the archive in memory once nothing is being typed
//! or dragged (one undo step), and Save writes it. Values nobody touched keep their exact bits.

use eframe::egui::{self, DragValue, RichText, TextEdit, Ui, vec2};

use super::App;
use super::theme::{self, SMALL};
use arcsplorer::mate::{Mate, Value};
use arcsplorer::search::Row;

pub struct MateEdit {
    pub row: Row,
    pub mate: Mate,
    /// The bytes the archive in memory holds; compared as bytes, as NaN != NaN.
    pub saved: Vec<u8>,
}

/// What the editor asks of the app this frame.
#[derive(Default)]
pub struct Asked {
    /// A field has the keyboard or a value is being dragged: don't write yet.
    pub busy: bool,
    /// Look for this texture in the open archives.
    pub find: Option<String>,
}

fn number(ui: &mut Ui, v: &mut f32, busy: &mut bool) {
    let r = ui.add(DragValue::new(v).speed(0.01).max_decimals(6).min_decimals(2));
    *busy |= r.dragged() || r.has_focus();
}

fn text(ui: &mut Ui, s: &mut String, width: f32, busy: &mut bool) {
    let r = ui.add(TextEdit::singleline(s).font(theme::font(SMALL)).desired_width(width).margin(egui::Margin::symmetric(5, 2)));
    *busy |= r.has_focus();
}

impl MateEdit {
    pub fn new(row: Row, mate: Mate) -> Self {
        let saved = mate.to_bytes();
        Self { row, mate, saved }
    }

    pub fn changed(&self) -> bool {
        self.mate.to_bytes() != self.saved
    }

    pub fn show(&mut self, ui: &mut Ui, fresh: bool) -> Asked {
        let mut asked = Asked::default();
        let busy = &mut asked.busy;
        ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
        let m = &mut self.mate;
        egui::Grid::new("material head").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            for (label, s) in [
                ("Material", &mut m.material),
                ("Shader", &mut m.shader),
                ("Shader file", &mut m.shader_file),
                ("Name", &mut m.name),
            ] {
                ui.label(RichText::new(label).size(SMALL).color(theme::DIM));
                text(ui, s, ui.available_width().min(360.0), busy);
                ui.end_row();
            }
        });
        ui.add_space(2.0);
        let textures = m.props.iter().filter(|p| matches!(p.value, Value::Tex { .. })).count();
        let says = format!("{} properties · {textures} textures · version {}", m.props.len(), m.version);
        ui.label(RichText::new(says).size(SMALL).color(theme::DIM));
        ui.add_space(2.0);

        super::preview::area(fresh).id_salt("material properties").show(ui, |ui| {
            // One card per property, the values below its name: fits the narrow pane.
            for (i, p) in m.props.iter_mut().enumerate() {
                let card = egui::Frame::new().fill(theme::RAISED).corner_radius(5).inner_margin(egui::Margin::symmetric(8, 6));
                card.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(p.value.kind()).font(theme::mono(13.0)).color(theme::accent()));
                            text(ui, &mut p.name, ui.available_width().min(320.0), busy);
                        });
                        ui.horizontal_wrapped(|ui| match &mut p.value {
                            Value::Tex { cube, file, path, offset, scale } => {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        let find = ui.small_button("Find").on_hover_text("Show this texture in the file list");
                                        if find.clicked() && !file.is_empty() {
                                            asked.find = Some(file.clone());
                                        }
                                        let kind = if *cube { "cube" } else { "tex2d" };
                                        ui.label(RichText::new(kind).size(SMALL).color(theme::DIM));
                                        text(ui, file, ui.available_width().clamp(80.0, 260.0), busy);
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("path").size(SMALL).color(theme::DIM));
                                        text(ui, path, ui.available_width().clamp(80.0, 360.0), busy);
                                    });
                                    for (label, pair) in [("offset", offset), ("scale", scale)] {
                                        ui.horizontal(|ui| {
                                            ui.add_sized([40.0, 18.0], egui::Label::new(RichText::new(label).size(SMALL).color(theme::DIM)));
                                            pair.iter_mut().for_each(|v| number(ui, v, busy));
                                        });
                                    }
                                });
                            }
                            Value::TexRt(a, b) => {
                                ui.label(RichText::new("render texture").size(SMALL).color(theme::DIM));
                                text(ui, a, 120.0, busy);
                                text(ui, b, 120.0, busy);
                            }
                            Value::TexNull => {
                                ui.label(RichText::new("no texture").size(SMALL).color(theme::DIM));
                            }
                            Value::Col(c) => {
                                // The swatch shows the colour within 0..1; the numbers may go beyond.
                                let mut shown = c.map(|v| v.clamp(0.0, 1.0));
                                let before = shown;
                                let r = ui.color_edit_button_rgba_unmultiplied(&mut shown);
                                // egui rounds the colour through its own types on every frame:
                                // only a colour that was really picked replaces the stored one.
                                if r.changed() && shown != before {
                                    *c = shown;
                                }
                                *busy |= r.has_focus();
                                c.iter_mut().for_each(|v| number(ui, v, busy));
                            }
                            Value::Vec(v) => v.iter_mut().for_each(|v| number(ui, v, busy)),
                            Value::F(v) | Value::Range(v) => number(ui, v, busy),
                            Value::TexOffset(v) | Value::TexScale(v) => v.iter_mut().for_each(|v| number(ui, v, busy)),
                            Value::Keyword(keys) => {
                                ui.vertical(|ui| {
                                    for (k, (name, on)) in keys.iter_mut().enumerate() {
                                        ui.push_id(k, |ui| {
                                            ui.horizontal(|ui| {
                                                let mut b = *on != 0;
                                                if ui.checkbox(&mut b, "").changed() {
                                                    *on = b as u8;
                                                }
                                                text(ui, name, 200.0, busy);
                                            });
                                        });
                                    }
                                });
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });
        asked
    }
}

impl App {
    /// Take over what was changed in the material editor. Nothing is written to disk.
    pub(super) fn commit_mate(&mut self) {
        let Some(e) = &mut self.preview.mate else { return };
        if !e.changed() || self.saving == Some(e.row.arc) {
            return;
        }
        let (row, bytes) = (e.row, e.mate.to_bytes());
        e.saved = bytes.clone();
        if self.put_contents(row, "edit material", &bytes) {
            self.say("Material changed - not saved yet");
        }
    }

    /// The Find button: the texture in the file list.
    pub(super) fn find_texture(&mut self, name: &str) {
        self.set_view(super::View::Files);
        self.set_scope(arcsplorer::search::Scope::All);
        self.query = format!("name:{name}.tex");
        self.search_now();
    }
}
