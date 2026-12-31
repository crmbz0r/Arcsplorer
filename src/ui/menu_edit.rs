//! Editing a `.menu` file in the preview pane.

use eframe::egui::{self, RichText, TextEdit, TextureHandle, Ui, vec2};

use super::App;
use super::theme::{self, SMALL};
use arcsplorer::arc::encode_block;
use arcsplorer::menu::{BREAK, Menu};
use arcsplorer::search::Row;

pub struct MenuEdit {
    pub row: Row,
    pub menu: Menu,
    /// What the archive in memory holds.
    pub saved: Menu,
    /// The description with real line breaks.
    description: String,
    pub icon: Option<TextureHandle>,
}

impl MenuEdit {
    pub fn new(row: Row, menu: Menu, icon: Option<TextureHandle>) -> Self {
        let description = menu.description.replace(BREAK, "\n");
        Self { row, saved: menu.clone(), menu, description, icon }
    }

    /// Change a field, and the command that repeats it if both were the same.
    fn follow(&mut self, command: &str, old: &str, new: &str) {
        let same = |c: &&mut Vec<String>| {
            c[0].eq_ignore_ascii_case(command) && c.get(1).is_some_and(|v| v == old)
        };
        if let Some(c) = self.menu.commands.iter_mut().find(same) {
            c[1] = new.to_owned();
        }
    }

    /// True while a text field here has the keyboard.
    pub fn show(&mut self, ui: &mut Ui, fresh: bool) -> bool {
        let mut typing = false;
        ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
        let field = |ui: &mut Ui, label: &str, text: &mut String, lines: usize| {
            ui.horizontal_top(|ui| {
                let l = ui
                    .allocate_ui_with_layout(vec2(78.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(78.0);
                        ui.label(RichText::new(label).size(SMALL).color(theme::DIM))
                    })
                    .inner;
                let edit = if lines > 1 { TextEdit::multiline(text) } else { TextEdit::singleline(text) };
                let edit = edit.desired_rows(lines).font(theme::font(14.0)).margin(egui::Margin::symmetric(6, 3));
                ui.add(edit.desired_width(f32::INFINITY)).labelled_by(l.id)
            })
            .inner
        };
        ui.horizontal_top(|ui| {
            if let Some(t) = &self.icon {
                let k = (84.0 / t.resolution_vec2().max_elem()).min(1.0);
                ui.image((t.id(), t.resolution_vec2() * k));
            }
            ui.vertical(|ui| {
                let (name, category) = (self.menu.name.clone(), self.menu.category.clone());
                let r = field(ui, "Item name", &mut self.menu.name, 1);
                typing |= r.has_focus();
                if r.changed() {
                    let new = self.menu.name.clone();
                    self.follow("name", &name, &new);
                }
                let r = field(ui, "Category", &mut self.menu.category, 1);
                typing |= r.has_focus();
                if r.changed() {
                    let new = self.menu.category.clone();
                    self.follow("category", &category, &new);
                }
                typing |= field(ui, "File name", &mut self.menu.path, 1).has_focus();
            });
        });
        let r = field(ui, "Description", &mut self.description, 3);
        typing |= r.has_focus();
        if r.changed() {
            let old = std::mem::replace(&mut self.menu.description, self.description.replace('\n', BREAK));
            let new = self.menu.description.clone();
            self.follow("setumei", &old, &new);
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Commands ({})", self.menu.commands.len())).size(SMALL).color(theme::DIM));
            if ui.small_button(RichText::new("Add command").size(12.0)).clicked() {
                self.menu.commands.push(vec!["".into()]);
            }
        });

        let (mut delete, mut insert) = (None, None);
        let height = 26.0;
        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
        super::preview::area(fresh).id_salt("commands").show_rows(
            ui,
            height,
            self.menu.commands.len(),
            |ui, range| {
                for i in range {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(height);
                            ui.spacing_mut().button_padding = vec2(5.0, 1.0);
                            for (n, arg) in self.menu.commands[i].iter_mut().enumerate() {
                                let long = arg.chars().count() as f32 * 7.6 + 16.0;
                                let width = if n == 0 { 104.0 } else { long.clamp(60.0, 320.0) };
                                let color = if n == 0 { theme::accent() } else { theme::TEXT };
                                let edit = TextEdit::singleline(arg).font(theme::font(SMALL)).text_color(color);
                                let r = ui.add_sized([width, 23.0], edit.align(egui::Align2::LEFT_CENTER).margin(egui::Margin::symmetric(5, 2)));
                                typing |= r.has_focus();
                            }
                            let small = |ui: &mut Ui, t: &str| ui.small_button(RichText::new(t).size(12.0).color(theme::DIM));
                            if small(ui, "+").on_hover_text("Add a value").clicked() {
                                self.menu.commands[i].push(String::new());
                            }
                            if self.menu.commands[i].len() > 1
                                && small(ui, "-").on_hover_text("Remove the last value").clicked()
                            {
                                self.menu.commands[i].pop();
                            }
                            if small(ui, "Insert").on_hover_text("New command below this one").clicked() {
                                insert = Some(i + 1);
                            }
                            if small(ui, "Delete").on_hover_text("Delete this command").clicked() {
                                delete = Some(i);
                            }
                        });
                    });
                }
            },
        );
        if let Some(i) = delete {
            self.menu.commands.remove(i);
        }
        if let Some(i) = insert {
            self.menu.commands.insert(i, vec!["".into()]);
        }
        typing
    }
}

impl App {
    /// Take over what was typed into the menu editor. Nothing is written to disk.
    pub(super) fn commit_menu(&mut self) {
        let Some(e) = &mut self.preview.edit else { return };
        let mut menu = e.menu.clone();
        // A new line that is still empty isn't a command yet.
        menu.commands.retain(|c| c.iter().any(|a| !a.is_empty()));
        let mut before = e.saved.clone();
        before.commands.retain(|c| c.iter().any(|a| !a.is_empty()));
        if menu == before || self.saving == Some(e.row.arc) {
            return;
        }
        e.saved = e.menu.clone();
        let (row, bytes) = (e.row, menu.to_bytes());
        if self.put_contents(row, "edit menu", &bytes) {
            self.say("Menu changed - not saved yet");
        }
    }

    pub(super) fn put_contents(&mut self, row: Row, what: &str, bytes: &[u8]) -> bool {
        let Some(f) = self.arc(row.arc).and_then(|a| a.files.get(row.file as usize)) else { return false };
        let (dir, name) = (f.parent, f.name.to_string());
        match encode_block(bytes, self.settings.compress.applies(&name)) {
            Ok(b) => self.edit(row.arc, what, |a| a.put_file(dir, &name, b.into())).is_some(),
            Err(e) => {
                self.complain(e.to_string());
                false
            }
        }
    }
}
