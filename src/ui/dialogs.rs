//! Everything that pops up on top of the window.

use std::path::PathBuf;
use std::sync::Arc as Shared;

use eframe::egui::{self, Id, Key, RichText, Ui};

use super::theme::{self, SMALL};
use super::{AfterSave, App, Pick};
use arcsplorer::search::Row;

#[derive(Clone, Copy)]
pub enum NameFor {
    NewDir(u32, u32),
    Dir(u32, u32),
    File(Row),
}

pub enum Dialog {
    Name { what: NameFor, text: String, error: String, fresh: bool },
    Export { rows: Shared<Vec<Row>> },
    /// `close`: the archives to close, or None when leaving the program.
    Unsaved { unsaved: Vec<u32>, close: Option<Vec<u32>> },
    Notes { title: String, lines: Vec<String> },
    /// Saving to `path` would lock the updates that get their key from it.
    Dependents { uid: u32, path: PathBuf, needed: Vec<String> },
    Help,
}

fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(theme::BG)).fill(theme::ACCENT)
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(18.0).strong());
    ui.add_space(6.0);
}

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut keep = true;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(20).corner_radius(8);
        let r = egui::Modal::new(Id::unique("dialog")).frame(frame).show(ctx, |ui| {
            ui.set_width(460.0);
            match &mut d {
                Dialog::Name { what, text, error, fresh } => {
                    title(ui, match what {
                        NameFor::NewDir(..) => "New folder",
                        NameFor::Dir(..) => "Rename folder",
                        NameFor::File(_) => "Rename file",
                    });
                    let out = egui::TextEdit::singleline(text)
                        .margin(egui::Margin::symmetric(8, 6))
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    if std::mem::take(fresh) {
                        out.response.request_focus();
                        // Preselect the name without its extension.
                        let end = match what {
                            NameFor::File(_) => text.rfind('.').filter(|i| *i > 0).unwrap_or(text.len()),
                            _ => text.len(),
                        };
                        let end = text[..end].chars().count();
                        let mut state = out.state;
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(end),
                        )));
                        state.store(ui.ctx(), out.response.id);
                    }
                    if !error.is_empty() {
                        ui.label(RichText::new(&*error).color(theme::WARN));
                    }
                    ui.label(RichText::new("Names are stored in lowercase.").size(SMALL).color(theme::DIM));
                    ui.add_space(10.0);
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.add(primary("OK")).clicked() || enter {
                            match self.give_name(what, text) {
                                Ok(()) => keep = false,
                                Err(e) => *error = e,
                            }
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Export { rows } => {
                    let n = rows.len();
                    title(ui, &format!("Export {} file{}", theme::count(n), if n == 1 { "" } else { "s" }));
                    let s = &mut self.settings;
                    ui.radio_value(&mut s.flatten, false, "Keep folders (archive / path inside it)");
                    ui.radio_value(&mut s.flatten, true, "Everything into one folder");
                    ui.checkbox(&mut s.textures_as_png, "Convert textures (.tex) to .png");
                    ui.add_space(10.0);
                    ui.label(RichText::new("If a file already exists there").color(theme::DIM));
                    ui.radio_value(&mut s.existing, 0, "Keep both (adds a number)");
                    ui.radio_value(&mut s.existing, 1, "Skip it");
                    ui.radio_value(&mut s.existing, 2, "Overwrite it");
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Choose folder and export")).clicked() {
                            self.pick(Pick::Export(rows.clone()));
                            keep = false;
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Unsaved { unsaved, close } => {
                    let n = unsaved.len();
                    title(ui, "Save your changes?");
                    ui.label(if n == 1 { "This archive has unsaved changes:".into() } else { format!("{n} archives have unsaved changes:") });
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for u in unsaved.iter() {
                            if let Some(a) = self.arc(*u) {
                                ui.label(RichText::new(&a.title).color(theme::ACCENT));
                            }
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Save")).clicked() {
                            self.after_save = match close {
                                Some(c) => AfterSave::Close(c.clone()),
                                None => AfterSave::Quit,
                            };
                            self.save(unsaved.clone());
                            keep = false;
                        }
                        if ui.button("Don't save").clicked() {
                            match close {
                                Some(c) => self.really_close(c),
                                None => self.quit = true,
                            }
                            keep = false;
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Dependents { uid, path, needed } => {
                    title(ui, "The game needs this file unchanged");
                    ui.label(format!(
                        "These updates are locked with the current contents of {}. If you overwrite it, the game can no longer open them:",
                        arcsplorer::arc::file_title(path)
                    ));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                        for n in needed.iter() {
                            ui.label(RichText::new(n).color(theme::ACCENT));
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Save under another name")).clicked() {
                            self.pick(Pick::SaveAs(*uid));
                            keep = false;
                        }
                        if ui.button("Overwrite anyway").clicked() {
                            self.save_to(*uid, path.clone(), true);
                            keep = false;
                        }
                        keep &= !ui.button("Cancel").clicked();
                    });
                }
                Dialog::Notes { title: t, lines } => {
                    title(ui, t);
                    let mut text = lines[..lines.len().min(300)].join("\n");
                    if lines.len() > 300 {
                        text += &format!("\n... and {} more (Copy text copies all)", lines.len() - 300);
                    }
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        // A text field that can't be changed: select, Ctrl+A and Ctrl+C work.
                        ui.add(
                            egui::TextEdit::multiline(&mut text.as_str())
                                .font(theme::font(SMALL))
                                .desired_rows(2)
                                .desired_width(f32::INFINITY),
                        );
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        keep &= !ui.add(primary("Close")).clicked();
                        if ui.button("Copy text").clicked() {
                            ui.ctx().copy_text(lines.join("\r\n"));
                        }
                    });
                }
                Dialog::Help => {
                    title(ui, "Search and keyboard");
                    egui::Grid::new("help").num_columns(2).spacing([18.0, 5.0]).show(ui, |ui| {
                        for (k, v) in HELP {
                            if k.is_empty() {
                                ui.end_row();
                                continue;
                            }
                            ui.label(RichText::new(*k).font(theme::mono(14.0)).color(theme::ACCENT));
                            ui.label(*v);
                            ui.end_row();
                        }
                    });
                    ui.add_space(12.0);
                    keep &= !ui.add(primary("Close")).clicked();
                }
            }
        });
        if keep && !r.should_close() {
            // An action above may have opened another dialog; that one wins.
            self.dialog.get_or_insert(d);
        }
    }
}

const HELP: &[(&str, &str)] = &[
    ("body", "part of the path or name"),
    ("ext:tex,menu", "only these file types"),
    ("name:  path:  arc:", "only in the name, folder or archive"),
    ("size:>1m  size:<4k", "by size"),
    ("is:crc", "made for the new body (CRC / GP003)"),
    ("ver:>2100  ver:2001", "by format version (menu, model, mate)"),
    ("-word", "leave these out"),
    ("\"two words\"", "exactly this, with the space"),
    ("", ""),
    ("Ctrl+F", "search"),
    ("Ctrl+A, Shift, Ctrl", "select all, a range, single files"),
    ("Ctrl+E / Ctrl+I", "export / import"),
    ("F2 / Del / Ctrl+Z", "rename / delete / undo"),
    ("Ctrl+S / Ctrl+Alt+S", "save / save all"),
    ("Ctrl+= / Ctrl+- / Ctrl+0", "larger / smaller / normal text"),
];
