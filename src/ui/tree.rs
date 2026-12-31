//! The left pane: archives and their folders.

use std::collections::HashSet;

use eframe::egui::{
    self, Align2, Id, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Ui, WidgetInfo, Role,
    pos2, vec2,
};

use super::dialogs::{Dialog, NameFor};
use super::list::{chevron, line};
use super::theme::{self, ROW, SMALL};
use super::{App, Pane, Pick, View};
use arcsplorer::arc::Archive;
use arcsplorer::search::{Opened, Scope};

#[derive(Clone)]
struct Node {
    scope: Scope,
    depth: u16,
    label: String,
    note: String,
    /// None = nothing inside.
    open: Option<bool>,
    dirty: bool,
    warn: bool,
}

#[derive(Default)]
pub struct TreeState {
    pub expanded: HashSet<(u32, u32)>,
    pub stale: bool,
    /// Updates that could not be opened, with the reason.
    pub locked: Vec<String>,
    filter: String,
    nodes: Vec<Node>,
    reveal: bool,
    /// Where rows were painted last, to find a drop target.
    shown: Vec<(Rect, Scope)>,
    area: Option<Rect>,
}

impl TreeState {
    pub fn dir_at(&self, p: Pos2) -> Option<(u32, u32)> {
        self.area.filter(|a| a.contains(p))?;
        match self.shown.iter().find(|(r, _)| r.contains(p))?.1 {
            Scope::Archive(u) => Some((u, 0)),
            Scope::Dir(u, d) => Some((u, d)),
            Scope::All => None,
        }
    }
    pub fn reveal(&mut self, a: &Archive, dir: u32) {
        let mut d = dir;
        while d != 0 {
            d = a.dirs[d as usize].parent;
            self.expanded.insert((a.uid, d));
        }
        self.filter.clear();
        self.stale = true;
        self.reveal = true;
    }

    /// `only`: show just these archives, and `keep` whatever else is chosen.
    fn rebuild(&mut self, open: &[Opened], only: Option<&HashSet<u32>>, keep: Option<u32>) {
        self.nodes.clear();
        let want = self.filter.trim().to_lowercase();
        self.nodes.push(Node {
            scope: Scope::All,
            depth: 0,
            label: "All archives".into(),
            note: match only {
                Some(s) => format!("{} of {}", theme::count(s.len()), theme::count(open.len())),
                None => theme::count(open.len()),
            },
            open: None,
            dirty: false,
            warn: false,
        });
        for o in open {
            let a = &*o.arc;
            if !want.is_empty() && !a.title.to_lowercase().contains(&want) {
                continue;
            }
            if only.is_some_and(|s| !s.contains(&a.uid)) && keep != Some(a.uid) {
                continue;
            }
            let has = !a.dirs[0].dirs.is_empty();
            let is_open = self.expanded.contains(&(a.uid, 0));
            self.nodes.push(Node {
                scope: Scope::Archive(a.uid),
                depth: 0,
                label: a.title.clone(),
                note: theme::count(o.index.len()),
                open: has.then_some(is_open),
                dirty: a.dirty,
                warn: !a.warnings.is_empty(),
            });
            if has && is_open {
                self.add_dirs(a, 0, 1);
            }
        }
    }
    fn add_dirs(&mut self, a: &Archive, dir: u32, depth: u16) {
        let mut kids = a.dirs[dir as usize].dirs.clone();
        kids.sort_by(|x, y| a.dirs[*x as usize].name.cmp(&a.dirs[*y as usize].name));
        for d in kids {
            let node = &a.dirs[d as usize];
            let is_open = self.expanded.contains(&(a.uid, d));
            self.nodes.push(Node {
                scope: Scope::Dir(a.uid, d),
                depth,
                label: node.name.to_string(),
                note: if node.files.is_empty() { String::new() } else { theme::count(node.files.len()) },
                open: (!node.dirs.is_empty()).then_some(is_open),
                dirty: false,
                warn: false,
            });
            if is_open {
                self.add_dirs(a, d, depth + 1);
            }
        }
    }
    fn toggle(&mut self, s: Scope) {
        let key = match s {
            Scope::Archive(u) => (u, 0),
            Scope::Dir(u, d) => (u, d),
            Scope::All => return,
        };
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        self.stale = true;
    }
}

impl App {
    pub(super) fn tree_pane(&mut self, ui: &mut Ui) {
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            let edit = egui::TextEdit::singleline(&mut self.tree.filter)
                .hint_text(RichText::new("Filter archives").color(theme::DIM))
                .margin(egui::Margin::symmetric(8, 4))
                .desired_width(f32::INFINITY);
            self.tree.stale |= ui.add(edit).changed();
        });
        if std::mem::take(&mut self.tree.stale) {
            let keep = match self.scope {
                Scope::Archive(u) | Scope::Dir(u, _) => Some(u),
                Scope::All => None,
            };
            let only = if self.view == View::Files { self.hit_arcs.as_ref() } else { None };
            self.tree.rebuild(&self.open, only, keep);
        }
        if !self.tree.locked.is_empty() {
            egui::Panel::bottom("protected").show(ui, |ui| {
                let text = format!("{} locked updates skipped", theme::count(self.tree.locked.len()));
                let r = ui.add(egui::Button::new(RichText::new(text).size(SMALL).color(theme::DIM)).frame(false));
                if r.on_hover_text("Show which archives they need to open").clicked() {
                    self.dialog = Some(Dialog::Notes {
                        title: "Locked updates".into(),
                        lines: self.tree.locked.clone(),
                    });
                }
            });
        }
        let area = ui.available_rect_before_wrap();
        self.tree.area = Some(area);
        self.tree.shown.clear();
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink(false);
        if std::mem::take(&mut self.tree.reveal)
            && let Some(at) = self.tree.nodes.iter().position(|n| n.scope == self.scope)
        {
            scroll = scroll.vertical_scroll_offset((at as f32 * ROW - area.height() / 2.0).max(0.0));
        }
        let dragging = ui.input(|i| !i.raw.hovered_files.is_empty());
        scroll.show_rows(ui, ROW, self.tree.nodes.len(), |ui, range| {
            for i in range {
                let Some(n) = self.tree.nodes.get(i).cloned() else { break };
                let size = vec2(ui.available_width(), ROW);
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                self.tree.shown.push((r, n.scope));
                self.node(ui, r, &n, dragging);
            }
        });
    }

    fn node(&mut self, ui: &mut Ui, r: Rect, n: &Node, dragging: bool) {
        let resp = ui.interact(r, Id::unique(("node", n.scope)), Sense::click());
        let here = self.scope == n.scope;
        resp.widget_info(|| WidgetInfo::selected(Role::TreeItem, true, here, &n.label));
        let p = ui.painter();
        if here {
            p.rect_filled(r, 0.0, theme::select());
            if self.pane == Pane::Tree {
                p.rect_filled(r.with_max_x(r.left() + 3.0), 0.0, theme::accent());
            }
        } else if resp.hovered() {
            p.rect_filled(r, 0.0, theme::RAISED);
        }
        let drop = match (n.scope, self.drop_target) {
            (Scope::Archive(u), Some((t, 0))) => u == t,
            (Scope::Dir(u, d), Some(t)) => (u, d) == t,
            _ => false,
        };
        if dragging && drop {
            p.rect_stroke(r.shrink(1.0), 3.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
        }
        let x = r.left() + 14.0 + n.depth as f32 * 14.0;
        let arrow = pos2(x, r.center().y);
        if let Some(open) = n.open {
            chevron(ui, arrow, open, theme::DIM);
        }
        let mut right = r.right() - 10.0;
        if !n.note.is_empty() {
            let w = 58.0;
            let note = Rect::from_x_y_ranges(right - w..=right, r.y_range());
            line(ui, note, &n.note, SMALL, theme::DIM, Align2::RIGHT_CENTER);
            right -= 8.0 + n.note.len() as f32 * 7.5;
        }
        let label = if n.dirty { format!("{} *", n.label) } else { n.label.clone() };
        let color = match n {
            _ if n.dirty => theme::accent(),
            _ if n.warn => theme::WARN,
            _ => theme::TEXT,
        };
        let text = Rect::from_x_y_ranges(x + 12.0..=right.max(x + 12.0), r.y_range());
        line(ui, text, &label, theme::BASE, color, Align2::LEFT_CENTER);

        if resp.clicked() {
            let on_arrow = n.open.is_some()
                && resp.interact_pointer_pos().is_some_and(|p| (p.x - x).abs() < 11.0);
            if on_arrow {
                self.tree.toggle(n.scope);
            } else {
                self.set_scope(n.scope);
                self.pane = Pane::Tree;
            }
        }
        if resp.double_clicked() && n.open.is_some() {
            self.tree.toggle(n.scope);
        }
        if resp.secondary_clicked() {
            self.set_scope(n.scope);
            self.pane = Pane::Tree;
        }
        let (uid, dir) = match n.scope {
            Scope::Archive(u) => (u, 0),
            Scope::Dir(u, d) => (u, d),
            Scope::All => return,
        };
        resp.context_menu(|ui| self.node_menu(ui, uid, dir));
    }

    fn node_menu(&mut self, ui: &mut Ui, uid: u32, dir: u32) {
        ui.set_min_width(230.0);
        if ui.button("Import files...").clicked() {
            self.pick(Pick::Import(uid, dir));
        }
        if ui.button("Import folder contents...").clicked() {
            self.pick(Pick::ImportFolder(uid, dir));
        }
        let folder = self.arc(uid).is_some_and(|a| a.folder);
        if !folder && ui.button("New folder...").clicked() {
            self.ask_name(NameFor::NewDir(uid, dir));
        }
        if ui.button("Export everything in here...").clicked() {
            self.export_dir(uid, dir);
        }
        if dir != 0 && folder {
            return;
        }
        ui.separator();
        if dir != 0 {
            if ui.button("Rename...").clicked() {
                self.ask_name(NameFor::Dir(uid, dir));
            }
            if ui.button("Delete").clicked() {
                self.delete_dir(uid, dir);
            }
            return;
        }
        let Some(a) = self.arc(uid).cloned() else { return };
        if ui.add_enabled(a.dirty, egui::Button::new("Save")).clicked() {
            self.save([uid]);
        }
        if ui.button(if folder { "Pack into an .arc..." } else { "Save as..." }).clicked() {
            self.pick(Pick::SaveAs(uid));
        }
        if let Some(p) = a.path()
            && ui.button("Show in Explorer").clicked()
        {
            // Explorer wants the path quoted by itself, right after the comma.
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{}\"", p.display()))
                .spawn();
        }
        if ui.button("Close").clicked() {
            self.close_archives(vec![uid]);
        }
    }

    pub(super) fn tree_keys(&mut self, ctx: &egui::Context) {
        let hit = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let Some(at) = self.tree.nodes.iter().position(|n| n.scope == self.scope) else { return };
        let mut to = at;
        if hit(Key::ArrowDown) {
            to = (at + 1).min(self.tree.nodes.len() - 1);
        }
        if hit(Key::ArrowUp) {
            to = at.saturating_sub(1);
        }
        let open = self.tree.nodes[at].open;
        if hit(Key::ArrowRight) && open == Some(false) || open == Some(true) && hit(Key::ArrowLeft) {
            self.tree.toggle(self.scope);
        } else if hit(Key::ArrowLeft) {
            let depth = self.tree.nodes[at].depth;
            to = (0..at).rev().find(|i| self.tree.nodes[*i].depth < depth).unwrap_or(at);
        }
        if to != at {
            self.set_scope(self.tree.nodes[to].scope);
            self.tree.reveal = true;
        }
    }
}
