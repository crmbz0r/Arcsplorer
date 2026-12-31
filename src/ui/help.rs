//! The Help window (one page per tab, plus search, saving, keys and problems) and the
//! welcome card on the very first start. Not modal: it can stay open while you work.
//!
//! A line of help text is a paragraph, "- bullet", "1. step", "Tip: ..." / "Note: ..." (a
//! box) or "keys :: what they do" (a row of the key table). Keep it in step with the window
//! when buttons change.

use eframe::egui::{self, Id, RichText, Ui};

use super::theme::{self, SMALL};
use super::{App, Pick, View};

pub struct Topic {
    pub title: &'static str,
    pub summary: &'static str,
    pub sections: &'static [(&'static str, &'static [&'static str])],
}

pub const OVERVIEW: usize = 0;
pub const SEARCH: usize = 4;

/// The page that explains a tab.
pub fn topic_for(view: View) -> usize {
    match view {
        View::Files => 1,
        View::Presets => 2,
        View::Items => 3,
    }
}

pub const TOPICS: &[Topic] = &[
    Topic {
        title: "Overview",
        summary: "Arcsplorer opens the .arc archives of KISS games (CM3D2, COM3D2, COM3D2.5), shows what is inside and changes it. Nothing is unpacked to disk, and nothing on disk changes until you save.",
        sections: &[
            ("A few words first", &[
                "- An .arc file is an archive: one big file that holds many game files, like a zip. The game's GameData folder is full of them.",
                "- A .menu file describes one item the game offers: a dress, a hair style, an accessory. It names the models and textures the item uses.",
                "- A .preset file is a saved look of a maid: what she wears and her body values. The game keeps them in its Preset folder.",
                "- A Mod folder holds loose files (not packed in an .arc) that the game loads as well.",
            ]),
            ("Quick start", &[
                "1. Press \"Scan folder\" and pick the game folder (or drop it onto the window). Every .arc below it opens, with the Mod and Preset folders.",
                "2. Type into the search box at the top. The list shows matching files from all archives while you type.",
                "3. Click a file to see it on the right: textures, pictures, scripts, models in 3D.",
                "4. Export, import, rename or delete files from the right-click menu or the Edit menu. Press Save (Ctrl+S) when you want the archive on disk to change.",
                "Tip: the Preset and Menu tabs above the archive list show presets and clothing with their pictures instead of files.",
            ]),
            ("The tabs at a glance", &[
                "- Arc: archives and folders on the left, their files in the middle, the preview on the right.",
                "- Preset: every preset with its picture, what it wears and whether you have those items.",
                "- Menu: all items by category, with icons, and an editor for .menu files.",
                "- Help (F1) opens this window on the page of the tab you are in.",
            ]),
            ("Safety", &[
                "- Every change stays in memory until you save. Ctrl+Z takes back the last changes.",
                "- Saving writes a new file next to the archive, checks it and only then swaps it in. If anything goes wrong, the old archive stays as it was.",
                "- An archive that another program changed since you opened it is not overwritten.",
                "- \"Keep the previous version as .bak\" (Options) keeps a copy of every archive you save.",
            ]),
        ],
    },
    Topic {
        title: "Arc tab",
        summary: "Archives and folders on the left, their files in the list, the selected file in the preview.",
        sections: &[
            ("Open archives", &[
                "- Open (Ctrl+O): one or more .arc files.",
                "- Scan folder (Ctrl+Shift+O): every .arc below a folder, such as the game folder. Its Mod and Preset folders come along.",
                "- Mod folder: a folder with loose files, shown like an archive.",
                "- Or drop files and folders onto the window. File > Recent opens what you had before.",
                "- Clear closes the archive chosen on the left. Hold it for 3 seconds (it fills up) to close all archives. Unsaved changes are asked about first.",
                "Note: only the tables at the end of each archive are read when it opens, so even a whole game folder opens in a moment.",
            ]),
            ("The tree on the left", &[
                "- \"All archives\" shows the files of everything that is open; an archive or folder shows only its own.",
                "- Right-click an archive or folder: import files, new folder, export everything in it, rename, delete, save, show in Explorer, close.",
                "- An archive with unsaved changes has a * after its name.",
            ]),
            ("The file list", &[
                "- Click, Shift+click and Ctrl+click select files; Ctrl+A selects all of the list.",
                "- Click a column head to sort. The columns can be made wider or narrower.",
                "- Right-click a file: replace with another file, rename, copy its path, go to its folder.",
                "- Drop files from Explorer onto the list to import them into the archive or folder selected on the left.",
            ]),
            ("The preview", &[
                "- Textures (.tex) and pictures, with \"Save as PNG...\" and \"Replace picture...\" to put a PNG or JPEG into a texture.",
                "- Models (.model) in 3D, with their textures from the open archives.",
                "- Scripts and text (.ks, .txt, .csv ...): what you searched for inside the file is marked. ▲ / ▼ or F3 / Shift+F3 go from place to place.",
                "- Other files show their first bytes.",
            ]),
            ("Sounds (.ogg, .opus)", &[
                "- Select a sound and press Play. The first time it is decoded, which takes a moment for long music.",
                "- Pause and Stop do what they say; click or drag in the bar to jump to a place.",
                "- The volume slider holds for every sound and is kept for the next start; it begins at half.",
                "- Choosing another file stops the sound.",
            ]),
            ("Physics, animations and render order (.psk, .phy, .col, .anm, .pmat)", &[
                "Select such a file: the preview shows everything in it as a tree that folds open, with the name of each value.",
                "- Numbers: drag them, or click and type. Text: click and type. Curves are lists of keys (time, value and the two tangents).",
                "- Values that decide how the file is laid out (signature, version, types, modes) are shown but can't be changed, so the file can't break.",
                "- Long lists show their first 500 entries; the rest stays as it is.",
                "- A change goes into the archive once nothing is being typed or dragged (one step for Ctrl+Z); Save writes it. Untouched values keep their exact bytes.",
            ]),
            ("Materials (.mate)", &[
                "Select a .mate file: the preview shows what the material is made of, and every part of it can be changed.",
                "- At the top: material name, shader, shader file and name.",
                "- Below, one card per property: textures (file name, path, offset, scale), colours (a colour field and four numbers, which may go above 1), vectors, numbers and keywords.",
                "- Drag a number to change it, or click it and type. Find shows a texture in the file list.",
                "- A change goes into the archive once nothing is being typed or dragged (one step for Ctrl+Z); Save writes it. What you don't touch stays exactly as it was, down to the last bit.",
                "Note: a material that is damaged or of an unknown kind is shown as bytes, with a note.",
            ]),
            ("Editing scripts and text", &[
                "1. Select a .ks, .txt, .csv or other text file and press \"Edit text\" above the preview.",
                "2. Click into the text: the editor slides out over the file list. \"▶ Narrow\" folds it back, \"◀ Wide\" out again.",
                "3. Type, or paste lines copied from another script. What you searched for stays marked.",
                "4. Click outside the text or press Done: the change goes into the archive (one step for Ctrl+Z). Save (Ctrl+S) writes it to disk, also in the middle of typing.",
                "- The file is written back in its own encoding (Shift-JIS, UTF-8 with or without BOM, UTF-16) and with its own line breaks; nothing else in it changes.",
                "- \"Back to the file\" throws away what was typed since editing started.",
                "Note: Shift-JIS can't hold every character (emoji, for example). Arcsplorer says which one and writes nothing until it is gone.",
            ]),
            ("Export and import", &[
                "- Export (Ctrl+E) writes the selected files to a folder, with or without their folders; it can also turn textures into .png.",
                "- Import (Ctrl+I) adds files to the archive or folder that is selected on the left; files of the same name are replaced or renamed, as you choose.",
            ]),
        ],
    },
    Topic {
        title: "Preset tab",
        summary: "Every preset with its picture: what it wears, whether you have those items, and its body values and colours.",
        sections: &[
            ("Find presets", &[
                "1. Scan the game folder (its Preset folder comes along), or use the button below the list to open a preset folder.",
                "2. Pick a group on the left, or search at the top. FILE and WEARS in the search bar choose where words are looked for.",
                "3. Click a preset to see it on the right.",
            ]),
            ("What it shows", &[
                "- Items: what the preset puts on, and for each item whether it is official, from a mod, or missing. \"Also empty places\" lists the slots it leaves empty too.",
                "- Body and Colours: the body values and the colour settings of the preset.",
                "Tip: \"missing\" means none of the open archives and folders has that item. Scan the game folder first, so all items can be found.",
            ]),
            ("Changing a preset", &[
                "Items, body values and colours can be changed on the right. The change goes into the preset file in memory; Save writes it like any other change.",
                "Note: presets of CR EditSystem work too; there items and body values can be changed.",
            ]),
        ],
    },
    Topic {
        title: "Menu tab",
        summary: "All clothing and other items by category, with their icons, and an editor for .menu files.",
        sections: &[
            ("Find items", &[
                "- The categories on the left are the slots of the game's edit screen: tops, bottoms, hair, accessories ...",
                "- Search at the top. The buttons choose where words are looked for: ITEM (the name the game shows), FILE (the .menu file name), DESC (the description) and USES (every file the menu names).",
                "- \"Also without icon\" shows items that have no icon too.",
            ]),
            ("Change a menu", &[
                "Click an item to open its .menu in the editor on the right: item name, category, file name, description and every command with its values.",
                "- + and - add or remove a value, Insert adds a command below, Delete removes one, \"Add command\" adds one at the end.",
                "- The change goes into the .menu in memory; Save writes the archive or folder it came from.",
                "Tip: USES with a texture or model name finds every item that uses that file.",
            ]),
        ],
    },
    Topic {
        title: "Search",
        summary: "Searches all files of all open archives while you type. Words, filters and the buttons at the right end of the bar can be combined.",
        sections: &[
            ("Words and filters", &[
                "body tex :: both words, anywhere in the path or name",
                "ext:tex,menu :: one of these file types (the chips below the bar do the same)",
                "name:  path:  arc: :: only in the file name, the folder or the archive name",
                "size:>1m  size:<4k :: by unpacked size",
                "is:crc :: made for the new body (CRC / GP003)",
                "ver:>2100  ver:2001 :: by format version of .menu, .model and .mate",
                "text:ひとつ落とす :: inside scripts and text files",
                "-word  -ext:ogg :: leave these out",
                "\"two words\" :: exactly this, with the space",
            ]),
            ("The buttons in the search bar", &[
                "- NAME, PATH, ARC and TXT say where plain words are looked for: file name, folder and name, archive name, inside text files. \" \" keeps every part whole, spaces and all.",
                "- With several buttons on, a word may be in any of them.",
                "- Split the search with | and every button that is on takes one part, from left to right: with PATH and TXT on, \"c3_rs | 灯りを\" finds c3_rs in the path and 灯りを inside the file.",
                "- - in front of a word or part leaves it out. When parts and buttons don't add up, the buttons turn red.",
            ]),
            ("Searching inside files", &[
                "text: and TXT read .ks, .txt, .csv, .tsv, .json, .xml and .ini files in UTF-8, Shift-JIS or UTF-16. The first search reads them all and takes a moment; later searches are quick.",
                "Tip: a sentence copied from a translation tool is often slightly different from the script. Search for a short, rare part of it.",
            ]),
            ("The type chips", &[
                "- One click shows only files of that type.",
                "- A second click (shown filled, with ▾) also hides the archives on the left that have nothing the search finds.",
                "- A third click, or a right-click at any step, turns the chip off again. Several chips can be on at once.",
            ]),
        ],
    },
    Topic {
        title: "Saving",
        summary: "How changes get to the disk, and how new files are packed.",
        sections: &[
            ("Save", &[
                "- Save (Ctrl+S) writes the archive that is selected; Save all (Ctrl+Alt+S) every changed one; Save as... (Ctrl+Shift+S) a copy under a new name.",
                "- Arcsplorer writes <name>.arc.tmp next to the archive, reads it back to compare its file list, and then swaps it in with one rename.",
                "- Untouched files are copied as they are, never packed again.",
                "- In a Mod folder only the changed and new files are written, each to its own place.",
                "Note: close the game before saving. A running game keeps its archives locked.",
            ]),
            ("Packing new files", &[
                "\"Compress new files\" in the Options window decides how new files are stored:",
                "- Automatic packs scripts, menus and text and stores everything else (.ogg, .png ...) as it is. The game's own archives do the same.",
                "- Always packs every file that gets smaller; Never packs nothing.",
            ]),
            ("Protected updates", &[
                "Some official update archives get their key from another archive. Arcsplorer warns before a save would break that link, and tells you which archives depend on it.",
            ]),
        ],
    },
    Topic {
        title: "Keyboard",
        summary: "Everything the keyboard does.",
        sections: &[
            ("Anywhere", &[
                "F1 :: this help, on the page of the tab you are in",
                "Ctrl+F :: search",
                "Ctrl+O / Ctrl+Shift+O :: open archives / scan a folder",
                "Ctrl+N :: new archive",
                "Ctrl+S / Ctrl+Alt+S / Ctrl+Shift+S :: save / save all / save as",
                "Ctrl+Z :: undo",
                "Ctrl+= / Ctrl+- / Ctrl+0 :: larger / smaller / normal text",
            ]),
            ("In the list", &[
                "Up, Down, Page Up, Home, End :: move",
                "Shift / Ctrl + click :: a range / single files",
                "Ctrl+A :: select all",
                "Ctrl+E / Ctrl+I :: export / import",
                "F2 / Del :: rename / delete",
            ]),
            ("In the search box", &[
                "Enter or Down :: go on to the results",
                "Esc :: clear the search",
            ]),
            ("In the text preview", &[
                "F3 / Shift+F3 :: next / previous place that was searched for",
            ]),
        ],
    },
    Topic {
        title: "Options",
        summary: "The Options button in the menu bar opens a window with the look, saving and updates.",
        sections: &[
            ("Appearance", &[
                "- Accent colour: click or drag in the rainbow strip, or use the slider. It colours buttons, selections and tabs. \"Icon blue\" puts the colour of the program's icon back.",
                "- Show the animated RGB wave: turns the colourful strip in the menu bar on or off. It only moves while Arcsplorer is the active window.",
                "- Text size: also Ctrl+= / Ctrl+- / Ctrl+0.",
            ]),
            ("Saving", &[
                "- Compress new files: see the Saving page.",
                "- Keep the previous version as .bak: a copy of every archive before it is saved over.",
            ]),
            ("Updates", &[
                "- \"Check for a new version when Arcsplorer starts\" is on at first. It asks GitHub once per start and says nothing unless there is something new.",
                "- \"Check now\" asks right away and also says when this is the newest version or GitHub can't be reached.",
                "- When a new version is out, a button in the menu bar says so. \"Update now\" downloads it, puts it in place of this program and starts it; \"Release page\" opens the page with the changes.",
                "Note: Update now needs everything saved first. The previous program is kept as arcsplorer.exe.old until the new one has started, then removed.",
            ]),
        ],
    },
    Topic {
        title: "Problems & questions",
        summary: "Common problems and what to do about them.",
        sections: &[
            ("A search finds nothing", &[
                "- Plain words look in file paths and names only. To look inside scripts, start with text: or turn on TXT.",
                "- Check the chips and buttons: a chip that is on hides every other file type. \"Clear filters\" turns them all off.",
                "- \"All archives\" on the left must be selected to search everything; an archive or folder there limits the search to it.",
            ]),
            ("Saving does not work", &[
                "- Close the game, and any other program that has the archive open.",
                "- If another program changed the archive since you opened it, Arcsplorer leaves it alone. Close it and open it again.",
                "- The status bar at the bottom says what went wrong.",
            ]),
            ("An item in a preset is \"missing\"", &[
                "None of the open archives and folders has it. Scan the whole game folder (with its Mod folder), not only some archives. If it is still missing, the preset needs a mod you don't have.",
            ]),
            ("Where are my settings?", &[
                "Window size, column widths, options and recent files are kept by Windows for your user (in %AppData%\\Arcsplorer). Nothing is written next to the program or into the game folder, except when you save.",
            ]),
        ],
    },
];

enum Line<'a> {
    Text(&'a str),
    Bullet(&'a str),
    Step(&'a str, &'a str),
    Note(&'a str, &'a str),
    Key(&'a str, &'a str),
}

fn parse(raw: &str) -> Line<'_> {
    if let Some(rest) = raw.strip_prefix("- ") {
        return Line::Bullet(rest);
    }
    if let Some((num, rest)) = raw.split_once(". ") {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return Line::Step(&raw[..num.len() + 1], rest);
        }
    }
    for tag in ["Tip", "Note"] {
        if let Some(rest) = raw.strip_prefix(tag).and_then(|r| r.strip_prefix(": ")) {
            return Line::Note(tag, rest);
        }
    }
    if let Some((k, v)) = raw.split_once(" :: ") {
        return Line::Key(k, v);
    }
    Line::Text(raw)
}

fn line(ui: &mut Ui, raw: &str) {
    let marked = |ui: &mut Ui, marker: &str, text: &str| {
        ui.horizontal_top(|ui| {
            ui.add_sized([22.0, 18.0], egui::Label::new(RichText::new(marker).color(theme::accent()).strong()));
            ui.add(egui::Label::new(text).wrap());
        });
    };
    match parse(raw) {
        Line::Text(t) => {
            ui.add(egui::Label::new(t).wrap());
        }
        Line::Bullet(t) => marked(ui, "•", t),
        Line::Step(n, t) => marked(ui, n, t),
        Line::Note(tag, t) => {
            egui::Frame::new()
                .fill(theme::select())
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(tag).color(theme::accent()).strong());
                        // "Tip: the ..." reads as a sentence of its own in the box.
                        let mut c = t.chars();
                        let t: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
                        ui.add(egui::Label::new(t).wrap());
                    });
                });
        }
        Line::Key(k, v) => {
            ui.horizontal_top(|ui| {
                let left = egui::Layout::left_to_right(egui::Align::Min);
                ui.allocate_ui_with_layout(egui::vec2(290.0, 18.0), left, |ui| {
                    ui.set_min_width(290.0);
                    ui.label(RichText::new(k).font(theme::mono(14.0)).color(theme::accent()));
                });
                ui.add(egui::Label::new(v).wrap());
            });
        }
    }
}

impl App {
    /// The Help window, if it is open.
    pub(super) fn help_window(&mut self, ctx: &egui::Context) {
        let Some(mut topic) = self.help else { return };
        let mut open = true;
        let fresh = std::mem::take(&mut self.help_fresh);
        egui::Window::new("Help")
            .id(Id::unique("help window"))
            .open(&mut open)
            .collapsible(false)
            .default_size([900.0, 600.0])
            .min_size([600.0, 320.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                egui::Panel::left("help topics")
                    .resizable(false)
                    .exact_size(200.0)
                    .frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 10, top: 4, bottom: 0 }))
                    .show(ui, |ui| {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                            ui.spacing_mut().button_padding = egui::vec2(12.0, 7.0);
                            for (i, t) in TOPICS.iter().enumerate() {
                                if ui.add(egui::Button::selectable(i == topic, t.title)).clicked() {
                                    topic = i;
                                }
                            }
                        });
                    });
                let t = &TOPICS[topic];
                let mut area = egui::ScrollArea::vertical().id_salt("help text").auto_shrink([false, false]);
                if fresh || self.help != Some(topic) {
                    // A new page starts at the top.
                    area = area.vertical_scroll_offset(0.0);
                }
                area.show(ui, |ui| {
                    ui.set_max_width(720.0);
                    ui.add_space(6.0);
                    ui.label(RichText::new(t.title).size(22.0).strong());
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(t.summary).color(theme::DIM)).wrap());
                    ui.add_space(14.0);
                    for (heading, lines) in t.sections {
                        ui.label(RichText::new(*heading).size(17.0).strong());
                        ui.add_space(4.0);
                        ui.spacing_mut().item_spacing.y = 7.0;
                        for l in *lines {
                            line(ui, l);
                        }
                        ui.add_space(16.0);
                    }
                });
            });
        self.help = open.then_some(topic);
    }

    pub(super) fn show_help(&mut self, topic: usize) {
        self.help = Some(topic.min(TOPICS.len() - 1));
        self.help_fresh = true;
    }

    /// The card on the very first start.
    pub(super) fn intro(&mut self, ctx: &egui::Context) {
        if !self.intro {
            return;
        }
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(24).corner_radius(10);
        let mut done = false;
        let r = egui::Modal::new(Id::unique("intro")).frame(frame).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(RichText::new("Welcome to Arcsplorer").size(22.0).strong());
            ui.add_space(2.0);
            ui.label(RichText::new("A browser and editor for the .arc archives of KISS games.").color(theme::DIM));
            ui.add_space(14.0);
            for l in [
                "1. Press \"Scan folder\" and pick the game folder, or drop it onto the window.",
                "2. Type into the search box: the list shows matching files of all archives at once.",
                "3. Click a file to see it. Preset and Menu above the list show presets and clothing with pictures.",
                "Note: nothing on disk changes until you press Save, and saving swaps the archive in only once the new one checks out.",
            ] {
                line(ui, l);
                ui.add_space(4.0);
            }
            ui.add_space(4.0);
            ui.label(RichText::new("F1 opens the help at any time.").size(SMALL).color(theme::DIM));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let scan = egui::Button::new(RichText::new("Scan the game folder").color(theme::BG)).fill(theme::accent());
                if ui.add(scan).clicked() {
                    done = true;
                    self.pick(Pick::Scan);
                }
                if ui.button("Show me around").clicked() {
                    done = true;
                    self.show_help(OVERVIEW);
                }
                if ui.button("Close").clicked() {
                    done = true;
                }
            });
        });
        if done || r.should_close() {
            self.intro = false;
            self.settings.seen_intro = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_a_page() {
        for v in [View::Files, View::Presets, View::Items] {
            assert!(topic_for(v) < TOPICS.len());
        }
        assert_eq!(TOPICS[SEARCH].title, "Search");
    }

    #[test]
    fn lines_parse() {
        assert!(matches!(parse("- a"), Line::Bullet("a")));
        assert!(matches!(parse("12. go"), Line::Step("12.", "go")));
        assert!(matches!(parse("Tip: x"), Line::Note("Tip", "x")));
        assert!(matches!(parse("F1 :: help"), Line::Key("F1", "help")));
        assert!(matches!(parse("Plain. Text"), Line::Text(_)));
    }
}
