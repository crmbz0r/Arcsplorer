//! Changing a script or other text file right in the preview.
//!
//! The whole file is read, edited with plain line breaks, and written back in the encoding
//! and with the line breaks it came with. Like the menu editor, a change goes into the
//! archive in memory when the text field is left (one undo step), and Save writes it.

use eframe::egui::{self, Color32, RichText, Ui};

use super::theme::{self, SMALL};
use super::App;
use arcsplorer::preview::{EditText, encode_text, text_for_edit};
use arcsplorer::search::Row;

pub struct TextEditor {
    pub row: Row,
    pub text: EditText,
    /// What the archive holds now.
    saved: String,
    /// What the file held when editing started.
    first: String,
    /// A text that could not be written in the file's encoding; asked about once.
    refused: Option<String>,
    fresh: bool,
}

/// What the editor asks of the app this frame.
#[derive(Default)]
pub struct Asked {
    /// Keys go into the text field.
    pub typing: bool,
    pub done: bool,
    /// Clicked into the text: the editor wants the room of the file list.
    pub widen: bool,
    /// The button that folds it back (or out again).
    pub toggle: bool,
}

impl TextEditor {
    pub fn changed(&self) -> bool {
        self.text.text != self.saved
    }

    pub fn show(&mut self, ui: &mut Ui, marks: &[String], wide: bool) -> Asked {
        let mut asked = Asked::default();
        let id = egui::Id::unique("text editor");
        // Wrapped: a toolbar wider than the pane would push the pane wider.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let done = egui::Button::new(RichText::new("Done").size(SMALL).color(theme::BG)).fill(theme::accent());
            asked.done = ui.add(done).on_hover_text("Stop editing; the change stays in the archive until you save").clicked();
            let back = self.text.text != self.first;
            if ui.add_enabled(back, egui::Button::new(RichText::new("Back to the file").size(SMALL)))
                .on_hover_text("Throw away everything typed since editing started")
                .clicked()
            {
                self.text.text = self.first.clone();
            }
            let (icon, tip) = if wide { ("▶ Narrow", "Give the file list its room back") } else { ("◀ Wide", "Spread the editor over the file list") };
            asked.toggle = ui.add(egui::Button::new(RichText::new(icon).size(SMALL))).on_hover_text(tip).clicked();
            let breaks = if self.text.crlf { "CRLF" } else { "LF" };
            let what = format!("{} · {breaks} · {} lines", self.text.encoding.name(), self.text.text.lines().count());
            ui.label(RichText::new(what).size(SMALL).color(theme::DIM));
        });
        ui.label(
            RichText::new("Changes go into the archive when you click outside the text; Save writes them to disk.")
                .size(SMALL)
                .color(theme::DIM),
        );
        ui.add_space(4.0);
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 5.0, theme::BG);
        let font = theme::mono(14.0);
        let fresh = std::mem::take(&mut self.fresh);
        super::preview::area(fresh).show(ui, |ui| {
            let mut layouter = |ui: &Ui, t: &dyn egui::TextBuffer, _: f32| {
                let t = t.as_str();
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = f32::INFINITY;
                let normal = egui::TextFormat::simple(font.clone(), theme::TEXT);
                let marked = egui::TextFormat { background: Color32::from_rgb(0x6a, 0x52, 0x14), color: Color32::WHITE, ..normal.clone() };
                let mut at = 0;
                for r in super::preview::find_marks(t, marks) {
                    job.append(&t[at..r.start], 0.0, normal.clone());
                    job.append(&t[r.clone()], 0.0, marked.clone());
                    at = r.end;
                }
                job.append(&t[at..], 0.0, normal);
                ui.painter().layout_job(job)
            };
            let out = egui::TextEdit::multiline(&mut self.text.text)
                .id(id)
                .code_editor()
                .lock_focus(true)
                .layouter(&mut layouter)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 58, right: 10, top: 6, bottom: 6 }))
                .desired_width(f32::INFINITY)
                .show(ui);
            if fresh {
                out.response.request_focus();
            }
            asked.typing = out.response.has_focus();
            asked.widen = out.response.clicked() || out.response.gained_focus();
            super::preview::line_numbers(ui, &out, &font);
        });
        asked
    }
}

impl App {
    /// Starts editing the file in the preview, read whole.
    pub(super) fn edit_text(&mut self, row: Row) {
        let Some(a) = self.arc(row.arc).cloned() else { return };
        if self.saving == Some(row.arc) {
            return self.complain("This archive is being saved - try again in a moment");
        }
        let text = match a.read_file(row.file, u64::MAX) {
            Ok((_, b)) => text_for_edit(&b),
            Err(e) => return self.complain(e.to_string()),
        };
        let Some(text) = text else {
            return self.complain("This file can't be edited as text: it mixes line breaks or isn't plain text");
        };
        let first = text.text.clone();
        self.preview.text = Some(TextEditor { row, saved: first.clone(), first, text, fresh: true, refused: None });
    }

    pub(super) fn commit_text(&mut self) {
        let Some(e) = &mut self.preview.text else { return };
        if !e.changed() || self.saving == Some(e.row.arc) || e.refused.as_ref() == Some(&e.text.text) {
            return;
        }
        match encode_text(&e.text) {
            Ok(bytes) => {
                e.saved = e.text.text.clone();
                let row = e.row;
                if self.put_contents(row, "edit text", &bytes) {
                    self.say("Text changed - not saved yet");
                }
            }
            Err(why) => {
                // Not written; said once, until the text changes again.
                e.refused = Some(e.text.text.clone());
                self.complain(why);
            }
        }
    }
}
