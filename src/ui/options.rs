//! The Options window: look, saving, text size and updates.

use eframe::egui::{self, Id, RichText, Sense, Ui};

use super::theme::{self, SMALL};
use super::update::{self, Release};
use super::{App, Msg};
use arcsplorer::transfer::Compress;

/// Where the search for updates stands.
#[derive(Default)]
pub enum Updates {
    #[default]
    Idle,
    Checking { by_hand: bool },
    Latest,
    Found(Release),
    Failed(String),
    Installing,
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(17.0).strong());
    ui.add_space(2.0);
}

impl App {
    pub(super) fn options_window(&mut self, ctx: &egui::Context) {
        if !self.options_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Options")
            .id(Id::unique("options window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.set_width(460.0);
                self.appearance(ui);
                ui.separator();
                self.saving_options(ui);
                ui.separator();
                self.update_options(ui);
            });
        self.options_open = open;
    }

    fn appearance(&mut self, ui: &mut Ui) {
        heading(ui, "Appearance");
        ui.label(RichText::new("Accent colour: buttons, selection, tabs").color(theme::DIM));
        // A rainbow strip to pick from, with the slider below it.
        let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), Sense::click_and_drag());
        let steps = 72;
        for i in 0..steps {
            let x0 = r.left() + r.width() * i as f32 / steps as f32;
            let x1 = r.left() + r.width() * (i + 1) as f32 / steps as f32;
            let c = theme::accent_for(i as f32 / steps as f32 * 360.0);
            ui.painter().rect_filled(egui::Rect::from_x_y_ranges(x0..=x1 + 0.5, r.y_range()), 0.0, c);
        }
        let at = r.left() + r.width() * self.settings.hue / 360.0;
        ui.painter().vline(at, r.y_range(), egui::Stroke::new(2.0, egui::Color32::WHITE));
        let mut hue = self.settings.hue;
        if let Some(p) = resp.interact_pointer_pos() {
            hue = ((p.x - r.left()) / r.width() * 360.0).clamp(0.0, 360.0);
        }
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut hue, 0.0..=360.0).suffix("°").fixed_decimals(0));
            if ui.button("Icon blue").on_hover_text("Back to the colour of the program's icon").clicked() {
                hue = theme::DEFAULT_HUE;
            }
        });
        if hue != self.settings.hue {
            self.settings.hue = hue;
            theme::set_hue(ui.ctx(), hue);
        }
        ui.add_space(4.0);
        ui.checkbox(&mut self.settings.wave, "Show the animated RGB wave in the menu bar");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Text size").color(theme::DIM));
            let z = ui.ctx().zoom_factor();
            for (text, new) in [("-", z - 0.1), ("Reset", 1.0), ("+", z + 0.1)] {
                if ui.button(text).clicked() {
                    ui.ctx().set_zoom_factor(new.clamp(0.5, 4.0));
                }
            }
            ui.label(format!("{:.0} %", z * 100.0));
        });
    }

    fn saving_options(&mut self, ui: &mut Ui) {
        heading(ui, "Saving");
        ui.label(RichText::new("Compress new files (zlib)").color(theme::DIM));
        let c = &mut self.settings.compress;
        ui.radio_value(c, Compress::Auto, "Automatic: scripts, menus and text only");
        ui.radio_value(c, Compress::Always, "Always, when it saves space");
        ui.radio_value(c, Compress::Never, "Never");
        ui.add_space(2.0);
        ui.checkbox(&mut self.settings.backup, "Keep the previous version as .bak when saving");
    }

    fn update_options(&mut self, ui: &mut Ui) {
        heading(ui, "Updates");
        ui.checkbox(&mut self.settings.auto_update, "Check for a new version when Arcsplorer starts");
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            let busy = matches!(self.updates, Updates::Checking { .. } | Updates::Installing);
            if ui.add_enabled(!busy, egui::Button::new("Check now")).clicked() {
                self.check_updates(true);
            }
            let (text, color) = match &self.updates {
                Updates::Idle => (format!("This is version {}", update::current()), theme::DIM),
                Updates::Checking { .. } => ("Looking on GitHub...".to_owned(), theme::DIM),
                Updates::Latest => (format!("Version {} is the newest", update::current()), theme::DIM),
                Updates::Found(r) => (format!("Version {} is out (this is {})", r.version, update::current()), theme::accent()),
                Updates::Failed(e) => (format!("Could not check: {e}"), theme::WARN),
                Updates::Installing => ("Downloading the new version...".to_owned(), theme::DIM),
            };
            ui.add(egui::Label::new(RichText::new(text).size(SMALL).color(color)).wrap());
        });
        if let Updates::Found(r) = &self.updates {
            let r = r.clone();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let unsaved = !self.dirty().is_empty();
                let can = r.exe.is_some() && !unsaved;
                let button = egui::Button::new(RichText::new("Update now").color(theme::BG)).fill(theme::accent());
                let tip = if unsaved {
                    "Save or undo your changes first"
                } else if r.exe.is_none() {
                    "This release has no arcsplorer.exe of its own; use the release page"
                } else {
                    "Downloads the new version, puts it in place of this one and restarts"
                };
                if ui.add_enabled(can, button).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                    self.install_update(r.clone());
                }
                if ui.button("Release page").clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&r.page));
                }
            });
        }
    }

    /// `by_hand`: the button was pressed, so "nothing new" and errors are shown too.
    pub(super) fn check_updates(&mut self, by_hand: bool) {
        self.updates = Updates::Checking { by_hand };
        let send = self.send();
        std::thread::spawn(move || send(Msg::Update(update::check())));
    }

    fn install_update(&mut self, r: Release) {
        self.updates = Updates::Installing;
        let send = self.send();
        std::thread::spawn(move || send(Msg::Installed(update::install(&r).map_err(|e| (e, r)))));
    }

    pub(super) fn update_checked(&mut self, result: Result<Option<Release>, String>) {
        let by_hand = matches!(self.updates, Updates::Checking { by_hand: true });
        self.updates = match result {
            Ok(Some(r)) => Updates::Found(r),
            Ok(None) => Updates::Latest,
            Err(e) if by_hand => Updates::Failed(e),
            // A quiet check at the start says nothing when it can't reach GitHub.
            Err(_) => Updates::Idle,
        };
    }

    pub(super) fn update_installed(&mut self, result: Result<std::path::PathBuf, (String, Release)>) {
        match result {
            Ok(exe) => match std::process::Command::new(&exe).spawn() {
                Ok(_) => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => {
                    self.updates = Updates::Idle;
                    self.complain(format!("The new version is in place but didn't start ({e}); start Arcsplorer again"));
                }
            },
            Err((e, r)) => {
                self.complain(format!("Update failed: {e}"));
                self.updates = Updates::Found(r);
            }
        }
    }

    /// In the menu bar while a new version waits.
    pub(super) fn update_badge(&mut self, ui: &mut Ui) {
        if let Updates::Found(r) = &self.updates {
            let text = RichText::new(format!("↑ {} is out", r.version)).size(SMALL).color(theme::BG);
            if ui.add(egui::Button::new(text).fill(theme::accent()).frame(true)).on_hover_text("Open Options to update").clicked() {
                self.options_open = true;
            }
        }
    }
}
