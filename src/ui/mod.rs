//! The window: state, background work and actions. The panes draw themselves in
//! the sub-modules and report back by calling the actions here.

mod audio;
mod dialogs;
mod doc_edit;
mod help;
mod items;
mod list;
mod mate_edit;
mod menu_edit;
mod model_view;
mod options;
mod preset_edit;
mod preview;
mod select;
mod text_edit;
mod theme;
mod titlebar;
mod tree;
mod update;
mod wave;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc as Shared;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, RichText};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::Start;
use arcsplorer::arc::{ArcError, Archive, Block, BlockInfo, same_path};
use arcsplorer::menu::{self, ArcItems, Items};
use arcsplorer::preset;
use arcsplorer::search::{Column, Field, Opened, Query, Row, Scope, plain_words};
use arcsplorer::warp::{self, Bases};
use arcsplorer::transfer::{self, Compress, Existing, Incoming, Layout, Report};
use dialogs::{Dialog, NameFor};
use select::Selection;

pub const CHIPS: [&str; 14] = [
    "anm", "menu", "model", "tex", "nei", "mate", "pmat", "psk", "phy", "col", "ks", "txt", "ogg", "opus",
];
const DEBOUNCE: Duration = Duration::from_millis(60);
const UNDO_STEPS: usize = 30;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    zoom: f32,
    compress: Compress,
    backup: bool,
    flatten: bool,
    textures_as_png: bool,
    /// 0 = rename, 1 = skip, 2 = overwrite.
    existing: u8,
    widths: [f32; 7],
    recent: Vec<PathBuf>,
    /// The animated strip in the menu bar.
    wave: bool,
    /// The welcome card was shown once.
    seen_intro: bool,
    /// Hue of the accent colour, in degrees.
    hue: f32,
    /// Look for a new version at the start.
    auto_update: bool,
    /// Loudness of sounds played in the preview, 0..1.
    volume: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            compress: Compress::Auto,
            backup: false,
            flatten: false,
            textures_as_png: false,
            existing: 0,
            widths: list::DEFAULT_WIDTHS,
            recent: vec![],
            wave: true,
            seen_intro: false,
            hue: theme::DEFAULT_HUE,
            auto_update: true,
            volume: 0.5,
        }
    }
}

/// Results of background work.
enum Msg {
    Opened { open: Vec<Opened>, failed: Vec<(PathBuf, String)>, locked: Vec<String>, scan: bool },
    /// Everything that was asked for is open; now the sizes can be read.
    AllOpened,
    Infos { uid: u32, epoch: u32, infos: Vec<(u32, BlockInfo, u16)> },
    Rows { ticket: u64, rows: Vec<Row>, categories: Option<Vec<(String, usize)>>, took: Duration },
    /// The archives with anything the search finds, for hiding the rest in the tree.
    HitArcs { ticket: u64, arcs: HashSet<u32> },
    Items(Items),
    Said(Result<String, String>),
    Picked { why: Pick, paths: Vec<PathBuf> },
    Exported(Report, PathBuf),
    Loaded { uid: u32, dir: u32, files: Vec<(Incoming, Block)>, errors: Vec<String> },
    LoadFailed(String),
    Saved { uid: u32, path: PathBuf, result: Result<Archive, ArcError> },
    JobDone(u64),
    Update(Result<Option<update::Release>, String>),
    Installed(Result<PathBuf, (String, update::Release)>),
}

/// What a file dialog was opened for.
#[derive(Clone)]
pub enum Pick {
    Open,
    Scan,
    Import(u32, u32),
    ImportFolder(u32, u32),
    Replace(Row),
    ModFolder,
    SavePng(Row),
    ReplacePicture(Row),
    SaveAs(u32),
    Export(Shared<Vec<Row>>),
}

struct Job {
    id: u64,
    label: String,
    done: Shared<AtomicU64>,
    /// 0 = not known yet.
    total: Shared<AtomicU64>,
    cancel: Shared<AtomicBool>,
    bytes: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Files,
    /// The contents of all .menu files, with icons.
    Items,
    /// All .preset files with their pictures.
    Presets,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Tree,
    List,
}

pub struct App {
    ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    settings: Settings,
    start: Start,
    frames: u32,
    /// The page of the Help window, while it is open.
    help: Option<usize>,
    help_fresh: bool,
    /// The welcome card is up.
    intro: bool,
    wave: wave::Wave,
    /// The preview's own width, to slide back to after editing wide.
    preview_width: f32,
    preview_slid: bool,
    options_open: bool,
    /// Playing a sound from the preview.
    audio: audio::Audio,
    /// The program's icon, for the title bar.
    icon: Option<egui::TextureHandle>,
    /// When the Clear button was pressed down, and whether holding it already closed all.
    clear_hold: Option<f64>,
    clear_fired: bool,
    updates: options::Updates,

    open: Vec<Opened>,
    by_uid: HashMap<u32, usize>,
    next_uid: Shared<AtomicU32>,
    /// Counts how often an archive was re-read, so late results can be dropped.
    epoch: HashMap<u32, u32>,
    undo: Vec<(String, Shared<Archive>)>,

    scope: Scope,
    query: String,
    /// The extension chips: 0 off, 1 filters the list, 2 also hides archives without hits.
    chips: [u8; CHIPS.len()],
    /// Archives the tree shows while a chip hides the others.
    pub(super) hit_arcs: Option<HashSet<u32>>,
    /// Only files for the new body.
    crc: bool,
    /// The buttons in the search bar that are on, for each view; and exact.
    pub(super) field_on: Vec<(View, Field)>,
    exact: bool,
    /// What doesn't fit in the search with the buttons, shown on them.
    search_problem: Option<String>,
    /// What the search looks for inside files: marked in the text preview.
    pub(super) marks: Vec<String>,
    /// The current result may change while the files' headers are being read.
    needs_contents: bool,
    view: View,
    items: Shared<Items>,
    items_stale: bool,
    items_busy: bool,
    categories: Vec<(String, usize)>,
    category: Option<String>,
    /// Also list items that have no icon.
    bare_items: bool,
    /// The Preset folders of the installed games.
    preset_folders: Vec<PathBuf>,
    grid: items::GridState,
    icons: items::Icons,
    sort: Option<(Column, bool)>,
    rows: Vec<Row>,
    ticket: u64,
    search_due: Option<Instant>,
    search_took: Duration,
    sel: Selection,
    list: list::ListState,
    tree: tree::TreeState,
    preview: preview::PreviewState,
    pane: Pane,

    jobs: Vec<Job>,
    next_job: u64,
    /// Archives being written; they can't be edited meanwhile.
    saving: Option<u32>,
    save_queue: VecDeque<u32>,
    after_save: AfterSave,
    waiting: Vec<Msg>,
    picking: bool,
    dialog: Option<Dialog>,
    status: (String, bool),
    title: String,
    quit: bool,
    drop_target: Option<(u32, u32)>,
}

#[derive(Default, Clone, PartialEq)]
enum AfterSave {
    #[default]
    Nothing,
    Quit,
    Close(Vec<u32>),
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Start) -> Self {
        theme::apply(&cc.egui_ctx);
        let settings: Settings =
            cc.storage.and_then(|s| eframe::get_value(s, "settings")).unwrap_or_default();
        if start.screenshot.is_none() {
            cc.egui_ctx.set_zoom_factor(settings.zoom.clamp(0.5, 4.0));
        }
        let (tx, rx) = channel();
        // Only a real start shows the welcome card: not a check run, not a test without storage.
        let intro = cc.storage.is_some() && !settings.seen_intro && start.screenshot.is_none();
        theme::set_hue(&cc.egui_ctx, settings.hue);
        // A real start (not a test or check run) may look for a new version.
        let look = cc.storage.is_some() && settings.auto_update && start.screenshot.is_none();
        update::clean_up();
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            tx,
            rx,
            settings,
            frames: 0,
            help: None,
            help_fresh: false,
            intro,
            wave: wave::Wave::default(),
            preview_width: 380.0,
            preview_slid: false,
            options_open: false,
            audio: audio::Audio::default(),
            icon: None,
            clear_hold: None,
            clear_fired: false,
            updates: options::Updates::default(),
            open: vec![],
            by_uid: HashMap::new(),
            next_uid: Shared::new(AtomicU32::new(1)),
            epoch: HashMap::new(),
            undo: vec![],
            scope: Scope::All,
            query: start.search.clone().unwrap_or_default(),
            chips: [0; CHIPS.len()],
            hit_arcs: None,
            crc: false,
            field_on: vec![],
            exact: false,
            search_problem: None,
            marks: vec![],
            needs_contents: false,
            view: View::Files,
            items: Default::default(),
            items_stale: true,
            items_busy: false,
            categories: vec![],
            category: None,
            bare_items: false,
            preset_folders: vec![],
            grid: Default::default(),
            icons: items::Icons::new(&cc.egui_ctx),
            sort: None,
            rows: vec![],
            ticket: 0,
            search_due: None,
            search_took: Duration::ZERO,
            sel: Selection::default(),
            list: list::ListState::default(),
            tree: tree::TreeState::default(),
            preview: preview::PreviewState::new(cc.egui_ctx.clone()),
            pane: Pane::List,
            jobs: vec![],
            next_job: 0,
            saving: None,
            save_queue: VecDeque::new(),
            after_save: AfterSave::Nothing,
            waiting: vec![],
            picking: false,
            dialog: None,
            status: (String::new(), false),
            title: String::new(),
            quit: false,
            drop_target: None,
            start,
        };
        let paths = std::mem::take(&mut app.start.paths);
        app.open_paths(paths, false);
        if app.start.items {
            app.set_view(View::Items);
        }
        if app.start.presets {
            app.set_view(View::Presets);
        }
        if look {
            app.check_updates(false);
        }
        app
    }

    // -------------------------------------------------------- small helpers

    pub fn arc(&self, uid: u32) -> Option<&Shared<Archive>> {
        self.by_uid.get(&uid).map(|i| &self.open[*i].arc)
    }
    fn say(&mut self, text: impl Into<String>) {
        self.status = (text.into(), false);
    }
    fn complain(&mut self, text: impl Into<String>) {
        self.status = (text.into(), true);
    }
    fn send(&self) -> impl Fn(Msg) + Send + Clone + 'static {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        move |m| {
            let _ = tx.send(m);
            ctx.request_repaint();
        }
    }
    fn job(&mut self, label: impl Into<String>, total: u64, bytes: bool) -> JobHandle {
        self.next_job += 1;
        let h = JobHandle {
            id: self.next_job,
            done: Default::default(),
            total: Shared::new(AtomicU64::new(total)),
            cancel: Default::default(),
        };
        self.jobs.push(Job {
            id: h.id,
            label: label.into(),
            done: h.done.clone(),
            total: h.total.clone(),
            cancel: h.cancel.clone(),
            bytes,
        });
        h
    }
    fn reindex(&mut self) {
        self.by_uid = self.open.iter().enumerate().map(|(i, o)| (o.arc.uid, i)).collect();
        self.tree.stale = true;
    }
    fn dirty(&self) -> Vec<u32> {
        self.open.iter().filter(|o| o.arc.dirty).map(|o| o.arc.uid).collect()
    }
    /// The archive that Save, Import and New folder refer to.
    pub fn current(&self) -> Option<u32> {
        match self.scope {
            Scope::Archive(u) | Scope::Dir(u, _) => Some(u),
            Scope::All => match self.sel.cursor {
                Some(r) => Some(r.arc),
                None if self.open.len() == 1 => Some(self.open[0].arc.uid),
                None => None,
            },
        }
    }
    /// The folder that new files go into.
    pub fn target(&self) -> Option<(u32, u32)> {
        match self.scope {
            Scope::Dir(u, d) => Some((u, d)),
            Scope::Archive(u) => Some((u, 0)),
            Scope::All if self.open.len() == 1 => Some((self.open[0].arc.uid, 0)),
            Scope::All => None,
        }
    }

    // -------------------------------------------------------------- search

    pub fn search_soon(&mut self) {
        // Searching inside files is slow: wait until the typing stops.
        let inside = |f: &Field| !matches!(f, Field::Name | Field::Path | Field::Arc);
        let slow = self.query.contains("text:") || self.active_fields().iter().any(inside);
        let wait = if slow { DEBOUNCE * 8 } else { DEBOUNCE };
        self.search_due = Some(Instant::now() + wait);
    }
    pub fn search_now(&mut self) {
        self.search_due = Some(Instant::now());
    }
    pub fn set_scope(&mut self, s: Scope) {
        if self.scope != s {
            self.scope = s;
            self.search_now();
        }
    }
    pub fn set_view(&mut self, v: View) {
        if self.view != v {
            self.view = v;
            // Archives without hits are hidden only among the files.
            self.tree.stale = true;
            self.pane = Pane::List;
            self.grid.top = 0.0;
            self.category = None;
            self.categories.clear();
            if v != View::Files {
                self.scope = Scope::All;
            }
            if v == View::Presets && self.preset_folders.is_empty() {
                let folders = warp::installed_games().into_iter().map(|g| g.join("Preset"));
                self.preset_folders = folders.filter(|p| p.is_dir()).collect();
            }
            // What is selected stays selected if the other view shows it, too.
            self.list.reveal();
            self.grid.reveal = true;
            self.search_now();
        }
    }

    /// Read the menus behind the item browser, once it is looked at.
    fn load_items(&mut self) {
        let scanning = self.jobs.iter().any(|j| j.label == "Scanning");
        if self.view != View::Items || !self.items_stale || self.items_busy || scanning {
            return;
        }
        (self.items_stale, self.items_busy) = (false, true);
        let is_menu = |f: &&arcsplorer::arc::FileNode| f.alive && f.ext().eq_ignore_ascii_case("menu");
        let n = self.open.iter().map(|o| o.arc.files.iter().filter(is_menu).count()).sum::<usize>();
        let h = self.job("Reading items", n as u64, false);
        let (send, open, old) = (self.send(), self.open.clone(), self.items.clone());
        std::thread::spawn(move || {
            let read = || menu::read_items(&open, &old, &h.cancel, &h.done);
            let items = match rayon::ThreadPoolBuilder::new().num_threads(8).build() {
                Ok(pool) => pool.install(read),
                Err(_) => read(),
            };
            send(Msg::Items(items));
            send(Msg::JobDone(h.id));
        });
    }

    fn search_items(&mut self) {
        let crc = |q: Query| if self.crc { q.crc_only() } else { q };
        let everything = crc(Query::parse("", &["menu"]));
        let fields = self.active_fields();
        let (by_file, problem) = Query::parse_with(&self.query, &["menu"], &fields, self.exact);
        self.search_problem = problem;
        let by_file = crc(by_file);
        self.needs_contents = by_file.needs_contents();
        // With buttons on, they alone say where to look.
        let words = if fields.is_empty() { plain_words(&self.query) } else { None };
        let bare = self.bare_items;
        let (open, items, category) = (self.open.clone(), self.items.clone(), self.category.clone());
        let (send, ticket, sort) = (self.send(), self.ticket, self.sort);
        std::thread::spawn(move || {
            let t = Instant::now();
            let menus = everything.run(&open, Scope::All, sort);
            let hits: HashSet<Row> = by_file.run(&open, Scope::All, None).into_iter().collect();
            let f = menu::find_items(&items, &menus, &hits, words.as_deref(), category.as_deref(), bare);
            let categories = Some(f.categories);
            send(Msg::Rows { ticket, rows: f.rows, categories, took: t.elapsed() });
        });
    }

    fn search_presets(&mut self) {
        let (query, problem) = Query::parse_with(&self.query, &["preset"], &self.active_fields(), self.exact);
        self.search_problem = problem;
        self.needs_contents = false;
        let (open, category) = (self.open.clone(), self.category.clone());
        let (send, ticket, sort) = (self.send(), self.ticket, self.sort);
        std::thread::spawn(move || {
            let t = Instant::now();
            let by_uid: HashMap<u32, &Opened> = open.iter().map(|o| (o.arc.uid, o)).collect();
            let kind = |r: &Row| {
                let start = by_uid.get(&r.arc)?.arc.read_file(r.file, 32).ok()?.1;
                preset::kind_of(&start)
            };
            let all: Vec<(Row, Option<usize>)> =
                query.run(&open, Scope::All, sort).into_par_iter().map(|r| (r, kind(&r))).collect();
            let count = |k| all.iter().filter(|a| a.1 == Some(k)).count();
            let categories: Vec<(String, usize)> =
                preset::GROUPS.iter().enumerate().map(|(k, n)| ((*n).to_owned(), count(k))).collect();
            let wanted = |a: &&(Row, Option<usize>)| {
                category.is_none() || a.1.map(|k| preset::GROUPS[k]) == category.as_deref()
            };
            let rows = all.iter().filter(wanted).map(|a| a.0).collect();
            send(Msg::Rows { ticket, rows, categories: Some(categories), took: t.elapsed() });
        });
    }

    fn run_search(&mut self) {
        self.search_due = None;
        self.ticket += 1;
        self.marks.clear();
        match self.view {
            View::Files => {}
            View::Items => return self.search_items(),
            View::Presets => return self.search_presets(),
        }
        let chips: Vec<&str> =
            CHIPS.iter().zip(self.chips).filter(|(_, on)| *on > 0).map(|(c, _)| *c).collect();
        let hide = self.chips.contains(&2);
        if !hide && self.hit_arcs.take().is_some() {
            self.tree.stale = true;
        }
        let fields = self.active_fields();
        let (mut query, problem) = Query::parse_with(&self.query, &chips, &fields, self.exact);
        self.search_problem = problem;
        self.marks = query.text_words();
        if self.crc {
            query = query.crc_only();
        }
        self.needs_contents = query.needs_contents();
        let (open, scope, sort, ticket) = (self.open.clone(), self.scope, self.sort, self.ticket);
        let send = self.send();
        std::thread::spawn(move || {
            let t = Instant::now();
            let rows = query.run(&open, scope, sort);
            let took = t.elapsed();
            // Which archives have hits, whatever is chosen in the tree.
            let arcs: Option<HashSet<u32>> = hide.then(|| match scope {
                Scope::All => rows.iter().map(|r| r.arc).collect(),
                _ => query.run(&open, Scope::All, None).iter().map(|r| r.arc).collect(),
            });
            send(Msg::Rows { ticket, rows, categories: None, took });
            if let Some(arcs) = arcs {
                send(Msg::HitArcs { ticket, arcs });
            }
        });
    }

    // ------------------------------------------------------------- opening

    /// Files are opened; folders are scanned for archives.
    /// So is a folder without any, or with `as_folder`, as a set of loose files.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, as_folder: bool) {
        if paths.is_empty() {
            return;
        }
        let scan = paths.iter().any(|p| p.is_dir());
        let h = self.job(if scan { "Scanning" } else { "Opening" }, 0, false);
        let known: HashSet<String> = self
            .open
            .iter()
            .filter_map(|o| o.arc.path())
            .map(|p| p.to_string_lossy().to_lowercase())
            .collect();
        let opened: Vec<PathBuf> =
            self.open.iter().filter_map(|o| o.arc.path().map(Path::to_path_buf)).collect();
        for p in &paths {
            let p = std::path::absolute(p).unwrap_or_else(|_| p.clone());
            self.settings.recent.retain(|r| *r != p);
            self.settings.recent.insert(0, p);
        }
        self.settings.recent.truncate(10);
        let (send, uids) = (self.send(), self.next_uid.clone());
        std::thread::spawn(move || {
            let (mut files, mut folders) = (vec![], vec![]);
            for p in paths {
                let p = std::path::absolute(&p).unwrap_or(p);
                if p.is_dir() && as_folder {
                    folders.push(p);
                } else if p.is_dir() {
                    let arcs = transfer::find_arcs(&p, &h.cancel, &AtomicU64::new(0));
                    // Scanning a game brings its mods and presets along.
                    let own = ["Mod", "Preset"].map(|n| p.join(n));
                    if arcs.is_empty() {
                        folders.push(p);
                    } else {
                        folders.extend(own.into_iter().filter(|p| p.is_dir()));
                    }
                    files.extend(arcs);
                } else {
                    files.push(p);
                }
            }
            files.retain(|p| !known.contains(&p.to_string_lossy().to_lowercase()));
            files.dedup();
            // Protected updates are opened with the archives they belong to.
            let mut bases = Bases::with_installed_games();
            files.iter().chain(&opened).for_each(|p| bases.add(p));
            h.total.store(files.len() as u64, Ordering::Relaxed);
            let read = |p: &PathBuf| {
                if h.cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let r = Archive::open_with(p, uids.fetch_add(1, Ordering::Relaxed), &bases).map(Opened::new);
                h.done.fetch_add(1, Ordering::Relaxed);
                Some((p.clone(), r))
            };
            // Hand results over in portions, so the window fills up while scanning.
            for part in files.chunks(400) {
                let results: Vec<_> = part.par_iter().filter_map(read).collect();
                let (mut open, mut failed, mut locked) = (vec![], vec![], vec![]);
                for (p, r) in results {
                    match r {
                        Ok(o) => open.push(o),
                        Err(e @ ArcError::Locked { .. }) if scan => locked.push(format!("{}: {e}", p.display())),
                        Err(e) => failed.push((p, e.to_string())),
                    }
                }
                send(Msg::Opened { open, failed, locked, scan });
            }
            for p in folders {
                if known.contains(&p.to_string_lossy().to_lowercase()) {
                    continue;
                }
                let r = Archive::open_folder(&p, uids.fetch_add(1, Ordering::Relaxed), &h.cancel);
                let (open, failed) = match r {
                    Ok(a) => (vec![Opened::new(a)], vec![]),
                    Err(ArcError::Cancelled) => break,
                    Err(e) => (vec![], vec![(p, e.to_string())]),
                };
                send(Msg::Opened { open, failed, locked: vec![], scan });
            }
            send(Msg::JobDone(h.id));
            send(Msg::AllOpened);
        });
    }

    /// Read real sizes from the block headers, in the background.
    fn load_infos(&mut self, uids: &[u32]) {
        let todo: Vec<(Shared<Archive>, u32)> = uids
            .iter()
            .filter_map(|u| self.arc(*u).map(|a| (a.clone(), self.epoch.get(u).copied().unwrap_or(0))))
            .filter(|(a, _)| a.needs_infos())
            .collect();
        if todo.is_empty() {
            return;
        }
        let h = self.job("Reading sizes", todo.len() as u64, false);
        let send = self.send();
        std::thread::spawn(move || {
            let one = |(a, epoch): &(Shared<Archive>, u32)| {
                if let Ok(infos) = a.read_infos(&h.cancel) {
                    send(Msg::Infos { uid: a.uid, epoch: *epoch, infos });
                }
                h.done.fetch_add(1, Ordering::Relaxed);
            };
            // Its own small pool, so searching stays quick meanwhile.
            if let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(6).build() {
                pool.install(|| todo.par_iter().for_each(one));
            }
            send(Msg::JobDone(h.id));
        });
    }

    fn add_opened(&mut self, mut new: Vec<Opened>) {
        // The same file could have been picked twice while a scan was running.
        let known: HashSet<PathBuf> =
            self.open.iter().filter_map(|o| o.arc.path().map(Path::to_path_buf)).collect();
        new.retain(|o| o.arc.path().is_none_or(|p| !known.contains(p)));
        let first = self.open.is_empty();
        let uids: Vec<u32> = new.iter().map(|o| o.arc.uid).collect();
        self.open.extend(new);
        self.items_stale = true;
        self.reindex();
        if let (true, [only]) = (first, &uids[..]) {
            self.tree.expanded.insert((*only, 0));
        }
        self.search_now();
    }

    pub fn new_archive(&mut self) {
        let uid = self.next_uid.fetch_add(1, Ordering::Relaxed);
        let n = self.open.iter().filter(|o| o.arc.origin.is_none()).count() + 1;
        let mut a = Archive::new_empty(uid, format!("new{n}.arc"));
        a.dirty = true;
        self.add_opened(vec![Opened::new(a)]);
        self.set_scope(Scope::Archive(uid));
        self.pane = Pane::Tree;
    }

    pub fn close_archives(&mut self, uids: Vec<u32>) {
        self.commit_edits();
        if uids.iter().any(|u| self.saving == Some(*u)) {
            return self.complain("This archive is being saved - try again in a moment");
        }
        let unsaved: Vec<u32> =
            uids.iter().copied().filter(|u| self.arc(*u).is_some_and(|a| a.dirty)).collect();
        if unsaved.is_empty() {
            self.really_close(&uids);
        } else {
            self.dialog = Some(Dialog::Unsaved { unsaved, close: Some(uids) });
        }
    }
    fn really_close(&mut self, uids: &[u32]) {
        let gone: HashSet<u32> = uids.iter().copied().collect();
        self.open.retain(|o| !gone.contains(&o.arc.uid));
        self.undo.retain(|(_, a)| !gone.contains(&a.uid));
        self.tree.expanded.retain(|(u, _)| !gone.contains(u));
        if matches!(self.scope, Scope::Archive(u) | Scope::Dir(u, _) if gone.contains(&u)) {
            self.scope = Scope::All;
        }
        self.reindex();
        // Never leave rows of a closed archive on screen.
        self.rows.retain(|r| !gone.contains(&r.arc));
        self.sel.keep_visible(&self.rows);
        self.search_now();
    }

    // ------------------------------------------------------------- editing

    /// Change an archive in memory, remembering the state before.
    fn edit<T>(
        &mut self,
        uid: u32,
        what: &str,
        change: impl FnOnce(&mut Archive) -> Result<T, ArcError>,
    ) -> Option<T> {
        if self.saving == Some(uid) {
            self.complain("This archive is being saved - try again in a moment");
            return None;
        }
        let i = *self.by_uid.get(&uid)?;
        let before = self.open[i].arc.clone();
        let mut a = (*before).clone();
        match change(&mut a) {
            Ok(v) => {
                self.undo.push((what.to_owned(), before));
                if self.undo.len() > UNDO_STEPS {
                    self.undo.remove(0);
                }
                self.open[i] = Opened::new(a);
                self.icons.forget(uid);
                self.items_stale = true;
                self.refresh();
                Some(v)
            }
            Err(e) => {
                self.complain(e.to_string());
                None
            }
        }
    }
    /// Files in a real folder are only added or changed here, never moved or removed.
    fn is_folder(&mut self, uid: u32) -> bool {
        let folder = self.arc(uid).is_some_and(|a| a.folder);
        if folder {
            self.complain("This is a real folder - rename and delete its files in Explorer");
        }
        folder
    }
    /// After any change to archives: folders may be gone, rows may be outdated.
    fn refresh(&mut self) {
        if let Scope::Dir(u, d) = self.scope {
            let there = self.arc(u).is_some_and(|a| a.dirs.get(d as usize).is_some_and(|d| d.alive));
            if !there {
                self.scope = Scope::Archive(u);
            }
        }
        let (open, by) = (&self.open, &self.by_uid);
        self.rows.retain(|r| {
            by.get(&r.arc)
                .and_then(|i| open[*i].arc.files.get(r.file as usize))
                .is_some_and(|f| f.alive)
        });
        self.sel.keep_visible(&self.rows);
        self.tree.stale = true;
        self.preview.stale = true;
        self.search_now();
    }

    pub fn undo(&mut self) {
        self.commit_edits();
        self.preview.edit = None;
        self.preview.preset = None;
        self.preview.mate = None;
        self.preview.doc = None;
        self.preview.text = None;
        self.preview.wide = false;
        let Some((what, before)) = self.undo.pop() else { return };
        let uid = before.uid;
        if self.saving == Some(uid) {
            self.undo.push((what, before));
            return;
        }
        let Some(i) = self.by_uid.get(&uid).copied() else { return };
        self.open[i] = Opened::new((*before).clone());
        self.icons.forget(uid);
        self.items_stale = true;
        self.refresh();
        self.load_infos(&[uid]);
        self.say(format!("Undone: {what}"));
    }

    pub fn delete_rows(&mut self) {
        let mut by_arc: HashMap<u32, Vec<u32>> = HashMap::new();
        for r in self.sel.rows() {
            by_arc.entry(r.arc).or_default().push(r.file);
        }
        let n = self.sel.len();
        if by_arc.keys().copied().collect::<Vec<_>>().into_iter().any(|u| self.is_folder(u)) {
            return;
        }
        for (uid, files) in by_arc {
            let what = format!("delete {} files", theme::count(files.len()));
            if self.edit(uid, &what, |a| { a.delete_files(&files); Ok(()) }).is_none() {
                return;
            }
        }
        if n > 0 {
            self.say(format!("{} files deleted - not saved yet, Ctrl+Z brings them back", theme::count(n)));
        }
    }

    pub fn delete_dir(&mut self, uid: u32, dir: u32) {
        if dir == 0 || self.is_folder(uid) {
            return;
        }
        let ok = self.edit(uid, "delete folder", |a| {
            a.delete_dir(dir);
            Ok(())
        });
        if ok.is_some() {
            self.say("Folder deleted - not saved yet, Ctrl+Z brings it back");
        }
    }

    pub fn rename(&mut self) {
        match (self.pane, self.scope, self.sel.cursor) {
            (Pane::Tree, Scope::Dir(u, d), _) => self.ask_name(NameFor::Dir(u, d)),
            (Pane::List, _, Some(r)) => self.ask_name(NameFor::File(r)),
            _ => {}
        }
    }
    pub fn ask_name(&mut self, what: NameFor) {
        let (NameFor::NewDir(uid, _) | NameFor::Dir(uid, _) | NameFor::File(Row { arc: uid, .. })) = what;
        if self.is_folder(uid) {
            return;
        }
        let text = match what {
            NameFor::NewDir(..) => "new folder".to_owned(),
            NameFor::Dir(u, d) => match self.arc(u) {
                Some(a) if d != 0 => a.dirs[d as usize].name.to_string(),
                _ => return,
            },
            NameFor::File(r) => match self.arc(r.arc) {
                Some(a) => a.files[r.file as usize].name.to_string(),
                None => return,
            },
        };
        self.dialog = Some(Dialog::Name { what, text, error: String::new(), fresh: true });
    }
    /// Err = message for the dialog.
    fn give_name(&mut self, what: &NameFor, name: &str) -> Result<(), String> {
        self.status = Default::default();
        let done = match *what {
            NameFor::NewDir(u, d) => {
                let made = self.edit(u, "new folder", |a| a.add_dir(d, name));
                if let Some(id) = made {
                    self.tree.expanded.insert((u, d));
                    self.set_scope(Scope::Dir(u, id));
                }
                made.is_some()
            }
            NameFor::Dir(u, d) => self.edit(u, "rename folder", |a| a.rename_dir(d, name)).is_some(),
            NameFor::File(r) => {
                self.edit(r.arc, "rename file", |a| a.rename_file(r.file, name)).is_some()
            }
        };
        if done { Ok(()) } else { Err(std::mem::take(&mut self.status.0)) }
    }

    // ------------------------------------------------------ import, export

    pub fn import(&mut self, paths: Vec<PathBuf>, uid: u32, dir: u32, contents_only: bool) {
        self.start_import(uid, dir, move || transfer::collect(&paths, contents_only));
    }

    /// Replace one file by another one, whatever that is called.
    fn replace(&mut self, row: Row, source: PathBuf) {
        let Some(a) = self.arc(row.arc) else { return };
        let f = &a.files[row.file as usize];
        let (name, dir) = (f.name.to_string(), f.parent);
        let one = Incoming { dir: String::new(), name, source };
        self.start_import(row.arc, dir, move || (vec![one], vec![]));
    }

    /// Put a picture into a texture file.
    fn replace_picture(&mut self, row: Row, source: PathBuf) {
        let Some(a) = self.arc(row.arc).cloned() else { return };
        let f = &a.files[row.file as usize];
        let one = Incoming { dir: String::new(), name: f.name.to_string(), source };
        let (uid, dir, zip) = (row.arc, f.parent, self.settings.compress.applies(&f.name));
        let send = self.send();
        std::thread::spawn(move || {
            let new = || -> Result<Vec<u8>, String> {
                let old = a.read_file(row.file, u64::MAX).map_err(|e| e.to_string())?.1;
                let picture = std::fs::read(&one.source).map_err(|e| e.to_string())?;
                let tex = arcsplorer::tex::replace_picture(&old, &picture)?;
                arcsplorer::arc::encode_block(&tex, zip).map_err(|e| e.to_string())
            };
            match new() {
                Ok(b) => send(Msg::Loaded { uid, dir, files: vec![(one, b.into())], errors: vec![] }),
                Err(e) => send(Msg::Said(Err(format!("The picture was not replaced: {e}")))),
            }
        });
    }

    fn save_png(&mut self, row: Row, path: PathBuf) {
        let Some(a) = self.arc(row.arc).cloned() else { return };
        let send = self.send();
        std::thread::spawn(move || {
            let done = || -> Result<(), String> {
                let tex = a.read_file(row.file, u64::MAX).map_err(|e| e.to_string())?.1;
                let png = arcsplorer::tex::to_png(&tex).ok_or("this texture can't be converted")?;
                std::fs::write(&path, png).map_err(|e| e.to_string())
            };
            send(Msg::Said(match done() {
                Ok(()) => Ok(format!("Picture saved as {}", path.display())),
                Err(e) => Err(format!("The picture was not saved: {e}")),
            }));
        });
    }

    fn start_import(
        &mut self,
        uid: u32,
        dir: u32,
        list: impl FnOnce() -> (Vec<Incoming>, Vec<String>) + Send + 'static,
    ) {
        let h = self.job("Reading files", 0, false);
        let (send, compress) = (self.send(), self.settings.compress);
        std::thread::spawn(move || {
            let (files, mut errors) = list();
            h.total.store(files.len() as u64, Ordering::Relaxed);
            match transfer::load(files, compress, &h.cancel, &h.done) {
                Ok((files, more)) => {
                    errors.extend(more);
                    send(Msg::Loaded { uid, dir, files, errors });
                }
                Err(e) => send(Msg::LoadFailed(e.to_string())),
            }
            send(Msg::JobDone(h.id));
        });
    }

    fn loaded(&mut self, uid: u32, dir: u32, files: Vec<(Incoming, Block)>, mut errors: Vec<String>) {
        let n = files.len();
        if n > 0 {
            let what = format!("import {} files", theme::count(n));
            let counts = self.edit(uid, &what, |a| {
                if !a.dirs.get(dir as usize).is_some_and(|d| d.alive) {
                    return Err(ArcError::Invalid("The target folder no longer exists".into()));
                }
                let (mut added, mut replaced) = (0, 0);
                for (f, block) in files {
                    let r = a.ensure_dir(dir, &f.dir).and_then(|d| a.put_file(d, &f.name, block));
                    match r {
                        Ok((_, true)) => replaced += 1,
                        Ok((_, false)) => added += 1,
                        Err(e) => errors.push(format!("{}: {e}", f.source.display())),
                    }
                }
                Ok((added, replaced))
            });
            if let Some((added, replaced)) = counts {
                self.tree.expanded.insert((uid, dir));
                self.say(format!(
                    "{} files added, {} replaced - not saved yet",
                    theme::count(added),
                    theme::count(replaced)
                ));
            }
        } else if errors.is_empty() {
            self.say("Nothing to import");
        }
        self.show_errors("Some files could not be imported", errors);
    }

    fn export(&mut self, rows: &[Row], dest: PathBuf) {
        let items: Vec<(Shared<Archive>, u32)> =
            rows.iter().filter_map(|r| self.arc(r.arc).map(|a| (a.clone(), r.file))).collect();
        let layout = if self.settings.flatten { Layout::Flat } else { Layout::Keep };
        let existing = match self.settings.existing {
            1 => Existing::Skip,
            2 => Existing::Overwrite,
            _ => Existing::Rename,
        };
        let h = self.job("Exporting", items.len() as u64, false);
        let (send, png) = (self.send(), self.settings.textures_as_png);
        std::thread::spawn(move || {
            let r = transfer::export(&items, &dest, layout, existing, png, &h.cancel, &h.done);
            send(Msg::Exported(r, dest));
            send(Msg::JobDone(h.id));
        });
    }

    pub fn export_selected(&mut self) {
        let rows = self.sel.in_order(&self.rows);
        if rows.is_empty() {
            return self.complain("Select the files to export first");
        }
        self.dialog = Some(Dialog::Export { rows: Shared::new(rows) });
    }
    pub fn export_dir(&mut self, uid: u32, dir: u32) {
        let Some(a) = self.arc(uid) else { return };
        let rows: Vec<Row> =
            a.files_under(dir).into_iter().map(|file| Row { arc: uid, file }).collect();
        if rows.is_empty() {
            return self.complain("This folder has no files");
        }
        self.dialog = Some(Dialog::Export { rows: Shared::new(rows) });
    }

    fn show_errors(&mut self, title: &str, lines: Vec<String>) {
        if !lines.is_empty() {
            self.dialog = Some(Dialog::Notes { title: title.into(), lines });
        }
    }

    // -------------------------------------------------------------- saving

    pub fn save(&mut self, uids: impl IntoIterator<Item = u32>) {
        self.commit_edits();
        for u in uids {
            if self.arc(u).is_some_and(|a| a.dirty) && !self.save_queue.contains(&u) {
                self.save_queue.push_back(u);
            }
        }
        self.next_save();
    }
    fn next_save(&mut self) {
        if self.saving.is_some() || self.picking {
            return;
        }
        let Some(uid) = self.save_queue.pop_front() else {
            match std::mem::take(&mut self.after_save) {
                AfterSave::Nothing => {}
                AfterSave::Quit => self.quit = true,
                AfterSave::Close(uids) => self.really_close(&uids),
            }
            return;
        };
        // A protected update can't be written back; it becomes an ordinary archive.
        let place = |a: &Shared<Archive>| match a.unlocked_by() {
            Some(_) => None,
            None => a.path().map(Path::to_path_buf),
        };
        match self.arc(uid).map(place) {
            Some(Some(p)) => self.save_to(uid, p, false),
            Some(None) => self.pick(Pick::SaveAs(uid)),
            None => self.next_save(),
        }
    }
    fn save_to(&mut self, uid: u32, path: PathBuf, force: bool) {
        let Some(a) = self.arc(uid).cloned() else { return };
        if self.saving.is_some() {
            return self.complain("Another archive is being saved - try again in a moment");
        }
        let other = self
            .open
            .iter()
            .any(|o| o.arc.uid != uid && o.arc.path().is_some_and(|p| same_path(p, &path)));
        if other {
            self.stop_saving();
            return self.complain("That file is open here as another archive - close it first");
        }
        let h = self.job(format!("Saving {}", arcsplorer::arc::file_title(&path)), a.save_size(), true);
        self.saving = Some(uid);
        let (send, backup) = (self.send(), self.settings.backup);
        std::thread::spawn(move || {
            // Updates take their key from the first bytes of the archive they belong to.
            if a.folder && a.path() == Some(&path) {
                let result = a
                    .save_folder(backup, &h.cancel, &h.done)
                    .and_then(|()| Archive::open_folder(&path, uid, &h.cancel));
                send(Msg::Saved { uid, path, result });
                return send(Msg::JobDone(h.id));
            }
            let needed = if force || !path.exists() { vec![] } else { warp::dependents(&path) };
            if !needed.is_empty() {
                send(Msg::Saved { uid, path, result: Err(ArcError::Dependents(needed)) });
                return send(Msg::JobDone(h.id));
            }
            let result =
                a.save(&path, backup, &h.cancel, &h.done).and_then(|()| a.reopened(&path));
            send(Msg::Saved { uid, path, result });
            send(Msg::JobDone(h.id));
        });
    }
    fn stop_saving(&mut self) {
        self.save_queue.clear();
        self.after_save = AfterSave::Nothing;
    }
    fn saved(&mut self, uid: u32, path: PathBuf, result: Result<Archive, ArcError>) {
        self.saving = None;
        match result {
            Ok(new) => {
                let Some(i) = self.by_uid.get(&uid).copied() else { return };
                let mut new = new;
                // File numbers changed: carry the selection over by path.
                let old = self.open[i].arc.clone();
                if old.folder && !new.folder {
                    // A folder was packed: the new archive opens beside it.
                    new.uid = self.next_uid.fetch_add(1, Ordering::Relaxed);
                    self.add_opened(vec![Opened::new(new)]);
                    self.say(format!("Packed into {}", path.display()));
                    return self.next_save();
                }
                let map: HashMap<u32, u32> = if old.folder {
                    // Other files may have come or gone in a real folder.
                    let place = |a: &Archive, f: u32| a.file_path(f).to_lowercase();
                    let now: HashMap<String, u32> =
                        (0..new.files.len() as u32).map(|f| (place(&new, f), f)).collect();
                    (0..old.files.len() as u32)
                        .filter_map(|f| Some((f, *now.get(&place(&old, f))?)))
                        .collect()
                } else {
                    old.files_in_tree_order().into_iter().zip(new.files_in_tree_order()).collect()
                };
                for (o, n) in &map {
                    new.files[*n as usize].format = old.files[*o as usize].format;
                }
                let dirs: HashMap<u32, u32> = (0..old.dirs.len() as u32)
                    .filter(|d| old.dirs[*d as usize].alive)
                    .filter_map(|d| Some((d, new.find_dir(&old.dir_path(d))?)))
                    .collect();
                let row = |r: Row| match r.arc == uid {
                    true => map.get(&r.file).map(|f| Row { arc: uid, file: *f }),
                    false => Some(r),
                };
                self.rows = self.rows.iter().filter_map(|r| row(*r)).collect();
                self.sel.remap(row);
                self.preview.edit = self.preview.edit.take().and_then(|mut e| {
                    e.row = row(e.row)?;
                    Some(e)
                });
                self.preview.preset = self.preview.preset.take().and_then(|mut e| {
                    e.row = row(e.row)?;
                    Some(e)
                });
                self.preview.moved(row);
                self.icons.forget(uid);
                if let Some(old) = self.items.get(&uid).cloned() {
                    let move_item = |(f, item): (&u32, &menu::Item)| {
                        let (file, mut item) = (*map.get(f)?, item.clone());
                        item.file = file;
                        item.icon = item.icon.and_then(row);
                        Some((file, item))
                    };
                    let items = Shared::new(old.items.iter().filter_map(move_item).collect());
                    let arc = Shared::new(new.clone());
                    Shared::make_mut(&mut self.items).insert(uid, Shared::new(ArcItems { arc, items }));
                }
                self.items_stale = true;
                if let Scope::Dir(u, d) = self.scope
                    && u == uid
                {
                    self.scope = dirs.get(&d).map_or(Scope::Archive(uid), |d| Scope::Dir(uid, *d));
                }
                self.tree.expanded = self
                    .tree
                    .expanded
                    .iter()
                    .filter_map(|(u, d)| if *u == uid { Some((*u, *dirs.get(d)?)) } else { Some((*u, *d)) })
                    .collect();
                *self.epoch.entry(uid).or_default() += 1;
                // Older states point into the old file; they can't be restored.
                self.undo.retain(|(_, a)| a.uid != uid);
                self.open[i] = Opened::new(new);
                self.refresh();
                self.load_infos(&[uid]);
                self.say(format!("Saved {}", path.display()));
                self.next_save();
            }
            Err(e) => {
                self.stop_saving();
                match e {
                    ArcError::Dependents(needed) => {
                        self.dialog = Some(Dialog::Dependents { uid, path, needed });
                    }
                    ArcError::Cancelled => self.say("Saving cancelled - the file on disk is unchanged"),
                    e => self.show_errors("The archive was not saved", vec![
                        format!("{}: {e}", path.display()),
                        "Your changes are still here, and the file on disk is unchanged.".into(),
                    ]),
                }
            }
        }
    }

    // ------------------------------------------------------- file dialogs

    pub fn pick(&mut self, why: Pick) {
        if std::mem::replace(&mut self.picking, true) {
            return;
        }
        let mut d = rfd::FileDialog::new();
        let arc = ["arc"];
        d = match &why {
            Pick::Open => d.set_title("Open archives").add_filter("Arc archives", &arc),
            Pick::Scan => d.set_title("Choose a folder to scan for .arc files"),
            Pick::Import(..) => d.set_title("Choose files to import"),
            Pick::ImportFolder(..) => d.set_title("Choose a folder whose contents are imported"),
            Pick::Replace(_) => d.set_title("Choose the replacement"),
            Pick::Export(_) => d.set_title("Choose where to export to"),
            Pick::ModFolder => d.set_title("Choose a folder with loose files, such as Mod"),
            Pick::ReplacePicture(_) => {
                d.set_title("Choose the new picture").add_filter("Pictures", &["png", "jpg", "jpeg"])
            }
            Pick::SavePng(row) => {
                let name = self.arc(row.arc).map(|a| a.files[row.file as usize].name.to_string());
                let name = name.unwrap_or_default().to_lowercase();
                let name = format!("{}.png", name.trim_end_matches(".tex"));
                d.set_title("Save picture as").add_filter("PNG picture", &["png"]).set_file_name(name)
            }
            Pick::SaveAs(uid) => {
                let a = self.arc(*uid);
                let d = d.set_title("Save archive as").add_filter("Arc archives", &arc);
                // Suggest a new name where the old file must stay.
                let name = a.map_or("new.arc".into(), |a| match a.unlocked_by() {
                    Some(_) => format!("{}_edited.arc", a.stem()),
                    None if a.folder => format!("{}.arc", a.title.to_lowercase()),
                    None => a.title.clone(),
                });
                let d = d.set_file_name(name);
                match a.and_then(|a| a.path()).and_then(Path::parent) {
                    Some(p) => d.set_directory(p),
                    None => d,
                }
            }
        };
        let send = self.send();
        // On its own thread, so the window keeps drawing behind it.
        std::thread::spawn(move || {
            let paths = match &why {
                Pick::Open | Pick::Import(..) => d.pick_files(),
                Pick::Scan | Pick::ModFolder | Pick::ImportFolder(..) | Pick::Export(_) => d.pick_folder().map(|p| vec![p]),
                Pick::Replace(_) | Pick::ReplacePicture(_) => d.pick_file().map(|p| vec![p]),
                Pick::SaveAs(_) | Pick::SavePng(_) => d.save_file().map(|p| vec![p]),
            };
            send(Msg::Picked { why, paths: paths.unwrap_or_default() });
        });
    }
    fn picked(&mut self, why: Pick, mut paths: Vec<PathBuf>) {
        self.picking = false;
        if paths.is_empty() {
            if let Pick::SaveAs(_) = why {
                self.stop_saving();
            }
            return;
        }
        match why {
            Pick::Open | Pick::Scan => self.open_paths(paths, false),
            Pick::ModFolder => self.open_paths(paths, true),
            Pick::SavePng(r) => self.save_png(r, paths.remove(0)),
            Pick::ReplacePicture(r) => self.replace_picture(r, paths.remove(0)),
            Pick::Import(u, d) => self.import(paths, u, d, false),
            Pick::ImportFolder(u, d) => self.import(paths, u, d, true),
            Pick::Replace(row) => self.replace(row, paths.remove(0)),
            Pick::Export(rows) => self.export(&rows, paths.remove(0)),
            Pick::SaveAs(u) => self.save_to(u, paths.remove(0), false),
        }
        if !self.save_queue.is_empty() {
            self.next_save();
        }
    }

    // ------------------------------------------------------------ messages

    fn receive(&mut self) {
        let until = Instant::now() + Duration::from_millis(10);
        let mut sizes_changed = false;
        for m in std::mem::take(&mut self.waiting) {
            self.handle(m, &mut sizes_changed);
        }
        while let Ok(m) = self.rx.try_recv() {
            self.handle(m, &mut sizes_changed);
            if Instant::now() > until {
                self.ctx.request_repaint();
                break;
            }
        }
        let by_size = matches!(self.sort, Some((Column::Size | Column::Packed | Column::Ratio, _)));
        if sizes_changed && (by_size || self.needs_contents) && self.search_due.is_none() {
            self.search_due = Some(Instant::now() + Duration::from_millis(500));
        }
    }

    fn handle(&mut self, m: Msg, sizes_changed: &mut bool) {
        match m {
            Msg::Opened { open, failed, locked, scan } => {
                self.add_opened(open);
                self.tree.locked.extend(locked);
                if !failed.is_empty() {
                    let lines = failed.iter().map(|(p, e)| format!("{}: {e}", p.display())).collect();
                    if scan && matches!(self.dialog, Some(Dialog::Notes { .. })) {
                        if let Some(Dialog::Notes { lines: l, .. }) = &mut self.dialog {
                            l.extend::<Vec<String>>(lines);
                        }
                    } else {
                        self.show_errors("Some files could not be opened", lines);
                    }
                }
            }
            Msg::AllOpened => {
                let all: Vec<u32> = self.open.iter().map(|o| o.arc.uid).collect();
                self.load_infos(&all);
            }
            Msg::Infos { uid, epoch, infos } => {
                if self.epoch.get(&uid).copied().unwrap_or(0) != epoch {
                    return;
                }
                if let Some(i) = self.by_uid.get(&uid).copied() {
                    let a = Shared::make_mut(&mut self.open[i].arc);
                    for (f, info, format) in infos {
                        if let Some(f) = a.files.get_mut(f as usize).filter(|f| !f.is_new()) {
                            f.info = Some(info);
                            f.format = format;
                        }
                    }
                    self.sel.stale = true;
                    *sizes_changed = true;
                }
            }
            Msg::Items(items) => {
                self.items = Shared::new(items);
                self.items_busy = false;
                self.search_now();
            }
            Msg::Said(Ok(s)) => self.say(s),
            Msg::Said(Err(s)) => self.complain(s),
            Msg::Rows { ticket, rows, categories, took } if ticket == self.ticket => {
                self.rows = rows;
                if let Some(c) = categories {
                    self.categories = c;
                }
                self.search_took = took;
                // A result may be older than an edit made while searching.
                let (open, by) = (&self.open, &self.by_uid);
                self.rows.retain(|r| {
                    by.get(&r.arc)
                        .and_then(|i| open[*i].arc.files.get(r.file as usize))
                        .is_some_and(|f| f.alive)
                });
                self.sel.keep_visible(&self.rows);
                if self.start.select && self.sel.len() == 0 && !self.rows.is_empty() {
                    self.sel.click(&self.rows, 0, false, false);
                }
            }
            Msg::Rows { .. } => {}
            Msg::HitArcs { ticket, arcs } if ticket == self.ticket => {
                if self.hit_arcs.as_ref() != Some(&arcs) {
                    self.hit_arcs = Some(arcs);
                    self.tree.stale = true;
                }
            }
            Msg::HitArcs { .. } => {}
            Msg::Picked { why, paths } => self.picked(why, paths),
            Msg::Exported(r, dest) => {
                let mut s = format!("{} files exported to {}", theme::count(r.done), dest.display());
                if r.skipped > 0 {
                    s += &format!(", {} skipped", theme::count(r.skipped));
                }
                if r.cancelled {
                    s += " (cancelled)";
                }
                self.say(s);
                self.show_errors("Some files could not be exported", r.errors);
            }
            Msg::Loaded { uid, dir, files, errors } => {
                if self.saving == Some(uid) {
                    self.waiting.push(Msg::Loaded { uid, dir, files, errors });
                } else {
                    self.loaded(uid, dir, files, errors);
                }
            }
            Msg::LoadFailed(e) => self.complain(format!("Import stopped: {e}")),
            Msg::Saved { uid, path, result } => self.saved(uid, path, result),
            Msg::JobDone(id) => self.jobs.retain(|j| j.id != id),
            Msg::Update(r) => self.update_checked(r),
            Msg::Installed(r) => self.update_installed(r),
        }
    }

    // --------------------------------------------------------------- input

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() || self.intro {
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if hit(Modifiers::NONE, Key::F1) {
            self.show_help(help::topic_for(self.view));
        }
        let ctrl = Modifiers::COMMAND;
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        if hit(shift, Key::S) {
            if let Some(u) = self.current() {
                self.pick(Pick::SaveAs(u));
            }
        } else if hit(ctrl | Modifiers::ALT, Key::S) {
            self.save(self.dirty());
        } else if hit(ctrl, Key::S) {
            self.save_current();
        } else if hit(shift, Key::O) {
            self.pick(Pick::Scan);
        } else if hit(ctrl, Key::O) {
            self.pick(Pick::Open);
        } else if hit(ctrl, Key::N) {
            self.new_archive();
        } else if hit(ctrl, Key::E) {
            self.export_selected();
        } else if hit(ctrl, Key::I) {
            self.import_picker();
        } else if hit(ctrl, Key::F) {
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
        }
        // Everything below would get in the way while typing.
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if hit(ctrl, Key::Z) {
            self.undo();
        }
        if hit(Modifiers::NONE, Key::F2) {
            self.rename();
        }
        if hit(Modifiers::NONE, Key::Delete) {
            match (self.pane, self.scope) {
                (Pane::List, _) => self.delete_rows(),
                (Pane::Tree, Scope::Dir(u, d)) => self.delete_dir(u, d),
                _ => {}
            }
        }
        match self.pane {
            Pane::List => self.list_keys(ctx),
            Pane::Tree => self.tree_keys(ctx),
        }
    }

    pub fn save_current(&mut self) {
        // Ctrl+S while typing: what was typed counts, so the archive is changed first.
        self.commit_edits();
        match self.current() {
            Some(u) if self.arc(u).is_some_and(|a| a.dirty) => self.save([u]),
            Some(_) => self.say("No changes to save"),
            None => self.complain("Choose an archive first, or use Save all"),
        }
    }
    pub fn import_picker(&mut self) {
        match self.target() {
            Some((u, d)) => self.pick(Pick::Import(u, d)),
            None => self.complain("Choose an archive or folder on the left first"),
        }
    }

    fn dropped(&mut self, ctx: &egui::Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let files: Vec<PathBuf> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect()
        });
        if !hovering && files.is_empty() {
            self.drop_target = None;
            return;
        }
        // Windows doesn't report the pointer during a drag, so ask for it.
        let pos = pointer_during_drag(ctx);
        self.drop_target = pos.and_then(|p| self.tree.dir_at(p)).or_else(|| self.target());
        if hovering {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        if files.is_empty() || self.dialog.is_some() {
            return;
        }
        let is_arc = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("arc"));
        if self.open.is_empty() || files.iter().all(is_arc) {
            return self.open_paths(files, false);
        }
        match self.drop_target.take() {
            Some((u, d)) => self.import(files, u, d, false),
            None => self.complain("Drop files onto an archive or folder on the left"),
        }
    }

    fn closing(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.commit_edits();
        }
        if self.quit {
            self.quit = false;
            self.after_save = AfterSave::Quit;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !ctx.input(|i| i.viewport().close_requested()) || self.start.screenshot.is_some() {
            return;
        }
        if self.saving.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.after_save = AfterSave::Quit;
            return self.say("Closing as soon as the archive is saved");
        }
        // Set when the person already decided about the unsaved changes.
        if std::mem::take(&mut self.after_save) == AfterSave::Quit {
            return;
        }
        let unsaved = self.dirty();
        if !unsaved.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Unsaved { unsaved, close: None });
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let mut t = String::new();
        if let Some(a) = self.current().and_then(|u| self.arc(u)) {
            t = format!("{}{} - ", a.title, if a.dirty { "*" } else { "" });
        }
        t += "Arcsplorer";
        if !self.dirty().is_empty() && !t.contains('*') {
            t += " *";
        }
        if t != self.title {
            self.title = t.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t));
        }
    }

    /// `--screenshot`: draw a while, save the picture, leave.
    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.start.screenshot.clone() else { return };
        self.frames += 1;
        ctx.request_repaint();
        if self.frames == 120 {
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let px: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                if let Some(d) = path.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let r = image::save_buffer(&path, &px, w as u32, h as u32, image::ColorType::Rgba8);
                if r.is_err() {
                    std::process::exit(1);
                }
                ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
    }
}

struct JobHandle {
    id: u64,
    done: Shared<AtomicU64>,
    total: Shared<AtomicU64>,
    cancel: Shared<AtomicBool>,
}

fn pointer_during_drag(ctx: &egui::Context) -> Option<egui::Pos2> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos only writes to the POINT we own.
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return None;
    }
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    let ppp = ctx.pixels_per_point();
    Some(egui::pos2(p.x as f32 / ppp - inner.min.x, p.y as f32 / ppp - inner.min.y))
}

// -------------------------------------------------------------------- drawing

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive();
        self.load_items();
        self.shortcuts(&ctx);
        self.dropped(&ctx);
        if let Some(due) = self.search_due {
            match due.checked_duration_since(Instant::now()) {
                Some(wait) if !wait.is_zero() => ctx.request_repaint_after(wait),
                _ => self.run_search(),
            }
        }
        self.window_edges(&ctx);
        egui::Panel::top("title bar")
            .frame(egui::Frame::new().fill(theme::BG))
            .exact_size(titlebar::HEIGHT)
            .resizable(false)
            .show(ui, |ui| self.title_bar(ui));
        let bar = egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(10, 6));
        egui::Panel::top("top").frame(bar).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status")
            .frame(bar)
            .show(ui, |ui| self.status_bar(ui));
        let pane = egui::Frame::new().fill(theme::PANEL);
        if self.open.is_empty() {
            // The same tabs as later, so it is clear from the start what there is.
            egui::Panel::left("tree")
                .frame(pane)
                .default_size(270.0)
                .size_range(160.0..=600.0)
                .show(ui, |ui| {
                    self.tabs(ui);
                    let text = match self.view {
                        View::Files => "Archives and folders",
                        View::Items => "Items by category",
                        View::Presets => "Presets",
                    };
                    if self.view == View::Presets {
                        egui::Panel::bottom("preset folder").show(ui, |ui| self.preset_folder_button(ui));
                    }
                    let area = ui.available_rect_before_wrap();
                    list::line(ui, area, text, theme::BASE, theme::DIM, egui::Align2::CENTER_CENTER);
                });
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::BG))
                .show(ui, |ui| self.welcome(ui));
        } else {
            egui::Panel::left("tree")
                .frame(pane)
                .default_size(270.0)
                .size_range(160.0..=600.0)
                .show(ui, |ui| {
                    self.tabs(ui);
                    match self.view {
                        View::Files => self.tree_pane(ui),
                        View::Items | View::Presets => self.category_pane(ui),
                    }
                });
            // While editing text the pane can spread over the file list, sliding out and back.
            let wide = self.preview.wide && self.preview.text.is_some();
            let t = ctx.animate_bool_with_time(egui::Id::unique("preview wide"), wide, 0.18);
            let mut panel = egui::Panel::right("preview").frame(pane.inner_margin(12));
            // One more exact frame after sliding back, so the pane keeps its own width
            // even when the slide ends in one step.
            let was = std::mem::replace(&mut self.preview_slid, t > 0.0);
            let sliding = t > 0.0 || was;
            if sliding {
                let room = (ui.available_width() - 40.0).max(self.preview_width);
                let w = self.preview_width + (room - self.preview_width) * t;
                panel = panel.exact_size(w);
            } else {
                panel = panel.default_size(380.0).size_range(240.0..=1000.0);
            }
            if !sliding {
                // The width it goes back to: the outer size egui keeps for the panel.
                let id = ui.scope_id().with_salt(egui::IdSalt::new("preview"));
                if let Some(state) = egui::PanelState::load(&ctx, id) {
                    self.preview_width = state.size().x;
                }
            }
            panel.show(ui, |ui| self.preview_pane(ui));
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::BG))
                .show(ui, |ui| match self.view {
                    View::Files => self.list_pane(ui),
                    View::Items | View::Presets => self.grid_pane(ui),
                });
        }
        self.help_window(&ctx);
        self.options_window(&ctx);
        self.dialogs(&ctx);
        self.intro(&ctx);
        self.closing(&ctx);
        self.update_title(&ctx);
        self.window_border(&ctx);
        self.screenshot(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // A check run leaves the person's settings alone.
        if self.start.screenshot.is_none() {
            self.settings.zoom = self.ctx.zoom_factor();
            eframe::set_value(storage, "settings", &self.settings);
        }
    }
    fn persist_egui_memory(&self) -> bool {
        self.start.screenshot.is_none()
    }
}

impl App {
    fn tabs(&mut self, ui: &mut egui::Ui) {
        let size = egui::vec2(ui.available_width() / 3.0, 32.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (view, text, tip) in [
                (View::Files, "Arc", "Archives, folders and files"),
                (View::Presets, "Preset", "Saved looks of maids, with pictures"),
                (View::Items, "Menu", "Clothing and other items by category, with icons"),
            ] {
                let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                let on = self.view == view;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, text));
                let color = if on || resp.hovered() { theme::TEXT } else { theme::DIM };
                list::line(ui, r, text, theme::BASE, color, egui::Align2::CENTER_CENTER);
                let under = egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { theme::accent() } else { theme::LINE });
                ui.painter().hline(r.x_range(), r.bottom() - 1.0, under);
                if resp.on_hover_text(tip).clicked() {
                    self.set_view(view);
                }
            }
        });
    }

    /// Click: close the archive chosen on the left. Held for three seconds: close all of them.
    fn clear_button(&mut self, ui: &mut egui::Ui) {
        const HOLD: f64 = 3.0;
        let tip = "Click: close the archive chosen on the left\nHold for 3 seconds: close all archives";
        let some = !self.open.is_empty();
        let resp = ui.add_enabled(some, egui::Button::new("Clear")).on_hover_text(tip);
        // Followed by hand: egui lets go of a button that is held still for a while.
        let (now, pressed, down, released) =
            ui.input(|i| (i.time, i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released()));
        let over = some && resp.contains_pointer();
        if pressed && over {
            self.clear_hold = Some(now);
            self.clear_fired = false;
        }
        let Some(start) = self.clear_hold else { return };
        if down && over {
            let part = ((now - start) / HOLD).min(1.0) as f32;
            // The button fills up while it is held.
            let r = resp.rect;
            ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * part), 5.0, theme::accent().gamma_multiply(0.45));
            ui.ctx().request_repaint();
            if part >= 1.0 && !self.clear_fired {
                self.clear_fired = true;
                self.close_archives(self.open.iter().map(|o| o.arc.uid).collect());
            }
            return;
        }
        if released && over && !self.clear_fired {
            match self.current() {
                Some(u) => self.close_archives(vec![u]),
                None => self.say("Choose an archive on the left first, or hold Clear to close all"),
            }
        }
        // Let go, or moved off the button: nothing more happens.
        self.clear_hold = None;
        self.clear_fired = false;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Open").on_hover_text("Open .arc files (Ctrl+O)").clicked() {
                self.pick(Pick::Open);
            }
            if ui.button("Scan folder").on_hover_text("Find every .arc below a folder (Ctrl+Shift+O)").clicked() {
                self.pick(Pick::Scan);
            }
            if ui.button("Mod folder").on_hover_text("Open a folder with loose .menu, .tex and .model files").clicked() {
                self.pick(Pick::ModFolder);
            }
            let dirty = !self.dirty().is_empty();
            if ui.add_enabled(dirty, egui::Button::new("Save")).on_hover_text("Ctrl+S").clicked() {
                self.save_current();
            }
            self.clear_button(ui);
            ui.separator();
            let some = !self.open.is_empty();
            if ui.add_enabled(some, egui::Button::new("Import")).on_hover_text("Add or replace files (Ctrl+I)").clicked() {
                self.import_picker();
            }
            let sel = self.sel.len() > 0;
            if ui.add_enabled(sel, egui::Button::new("Export")).on_hover_text("Export the selected files (Ctrl+E)").clicked() {
                self.export_selected();
            }
            ui.separator();
            let hint = match self.view {
                View::Files => "Search all files, e.g.  ext:tex body",
                View::Items => "Search by item name or file name",
                View::Presets => "Search presets by name",
            };
            let r = ui
                .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.search_buttons(ui);
                    let edit = egui::TextEdit::singleline(&mut self.query)
                        .id(egui::Id::unique("search"))
                        .hint_text(RichText::new(hint).color(theme::DIM))
                        .margin(egui::Margin::symmetric(10, 5))
                        .desired_width(ui.available_width());
                    ui.add(edit)
                })
                .inner;
            if r.changed() {
                self.search_soon();
            }
            if (r.has_focus() || r.lost_focus()) && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.query.clear();
                self.search_now();
            }
            // Down or Enter goes on to the results.
            if (r.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown)))
                || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                r.surrender_focus();
                self.pane = Pane::List;
                if self.sel.cursor.is_none() && !self.rows.is_empty() {
                    self.sel.click(&self.rows, 0, false, false);
                }
            }
        });
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            ui.spacing_mut().interact_size.y = 24.0;
            let files = self.view == View::Files;
            for (i, ext) in CHIPS.iter().enumerate().filter(|_| files) {
                let state = self.chips[i];
                let on = state > 0;
                let color = match state {
                    0 => theme::ext_color(ext),
                    1 => egui::Color32::WHITE,
                    _ => theme::BG,
                };
                // The second step also hides archives: shown filled in.
                let label = if state == 2 { format!(".{ext} ▾") } else { format!(".{ext}") };
                let chip = egui::Button::new(RichText::new(label).size(theme::SMALL).color(color))
                    .corner_radius(12)
                    .fill(match state {
                        0 => theme::RAISED,
                        1 => theme::select(),
                        _ => theme::accent(),
                    })
                    .stroke(egui::Stroke::new(1.0, if on { theme::accent() } else { theme::LINE }));
                let tip = match state {
                    0 => "Click: only these files in the list",
                    1 => "Click again: also hide archives on the left without such files\nRight-click: off",
                    _ => "Click again or right-click: off",
                };
                let r = ui.add(chip).on_hover_text(tip);
                if r.clicked() {
                    self.chips[i] = (state + 1) % 3;
                    self.search_now();
                } else if r.secondary_clicked() && state > 0 {
                    self.chips[i] = 0;
                    self.search_now();
                }
            }
            if self.view == View::Files {
                ui.separator();
            }
            let color = if self.crc { egui::Color32::WHITE } else { theme::TEXT };
            let chip = egui::Button::new(RichText::new("CRC / GP003").size(theme::SMALL).color(color))
                .corner_radius(12)
                .fill(if self.crc { theme::select() } else { theme::RAISED })
                .stroke(egui::Stroke::new(1.0, if self.crc { theme::accent() } else { theme::LINE }));
            let tip = "Only files for the new body: marked crc_, crx_, gp03 or gp003, or saved in a newer format than 2100";
            // Presets themselves have no such mark.
            if self.view != View::Presets {
                let r = ui.add(chip).on_hover_text(tip);
                if r.clicked() || r.secondary_clicked() && self.crc {
                    self.crc = !self.crc;
                    self.search_now();
                }
            }
            if (files && self.chips.iter().any(|c| *c > 0) || self.view != View::Presets && self.crc) && ui.small_button("Clear filters").clicked() {
                self.chips = [0; CHIPS.len()];
                self.crc = false;
                self.search_now();
            }
        });
    }

    /// The search buttons of a view, from left to right.
    fn field_buttons(view: View) -> &'static [(&'static str, Field, &'static str)] {
        match view {
            View::Files => &[
                ("NAME", Field::Name, "In the file name only"),
                ("PATH", Field::Path, "In the folder and file name"),
                ("ARC", Field::Arc, "In the archive name"),
                ("TXT", Field::Text, "Inside .ks, .txt, .csv, .tsv, .json, .xml and .ini files"),
            ],
            View::Items => &[
                ("ITEM", Field::Item, "In the item name, as the game shows it"),
                ("FILE", Field::Name, "In the .menu file name"),
                ("DESC", Field::Desc, "In the description"),
                ("USES", Field::Uses, "In the files the menu names: models, textures, materials, other menus"),
            ],
            View::Presets => &[
                ("FILE", Field::Name, "In the .preset file name"),
                ("WEARS", Field::Wears, "In the .menu and .mod files the preset puts on"),
            ],
        }
    }

    /// The buttons of this view that are on, from left to right.
    pub(super) fn active_fields(&self) -> Vec<Field> {
        let on = |f: &Field| self.field_on.contains(&(self.view, *f));
        Self::field_buttons(self.view).iter().map(|b| b.1).filter(on).collect()
    }

    /// The buttons at the right end of the search bar, and " ".
    /// Laid out right to left, so the last one comes first.
    fn search_buttons(&mut self, ui: &mut egui::Ui) {
        const HELP: &str = "Buttons: words are looked for where a button is on.\n\
            Several on: a word may be in any of them, or split the search with |\n\
            and every button takes one part, from left to right:  c3_rs | 灯り\n\
            -word or -part leaves it out.\n\n\
            Typed, also with the buttons:\n\
            ext:tex,menu   only these file types\n\
            name:  path:  arc:  text:   only there\n\
            size:>1m  size:<4k   by size\n\
            is:crc   made for the new body\n\
            ver:>2100   by format version (menu, model, mate)\n\
            \"two words\"   with the space";
        let view = self.view;
        let mut buttons: Vec<(&str, Option<Field>, &str)> =
            vec![("\" \"", None, "Exact: every part as a whole, spaces and all")];
        buttons.extend(Self::field_buttons(view).iter().rev().map(|(l, f, t)| (*l, Some(*f), *t)));
        let bad = self.search_problem.clone();
        ui.spacing_mut().item_spacing.x = 3.0;
        for (label, field, tip) in buttons {
            let on = match field {
                None => self.exact,
                Some(f) => self.field_on.contains(&(view, f)),
            };
            let line = match (&bad, on) {
                (Some(_), true) => theme::BAD,
                (_, true) => theme::accent(),
                _ => theme::LINE,
            };
            let text = RichText::new(label).size(theme::SMALL - 1.0).monospace();
            let b = egui::Button::new(text.color(if on { egui::Color32::WHITE } else { theme::DIM }))
                .corner_radius(4)
                .fill(if on { theme::select() } else { theme::RAISED })
                .stroke(egui::Stroke::new(1.0, line));
            let tip = match &bad {
                Some(p) if on => format!("{tip}\n\n{p}"),
                _ => format!("{tip}\n\n{HELP}"),
            };
            if ui.add(b).on_hover_text(tip).clicked() {
                match field {
                    None => self.exact = !self.exact,
                    Some(f) if on => self.field_on.retain(|x| *x != (view, f)),
                    Some(f) => self.field_on.push((view, f)),
                }
                // Typing goes on where it was.
                ui.memory_mut(|m| m.request_focus(egui::Id::unique("search")));
                self.search_now();
            }
        }
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(230.0);
        let item = |ui: &mut egui::Ui, on: bool, text: &str, keys: &str| {
            ui.add_enabled(on, egui::Button::new(text).shortcut_text(keys)).clicked()
        };
        if item(ui, true, "New archive", "Ctrl+N") {
            self.new_archive();
        }
        if item(ui, true, "Open...", "Ctrl+O") {
            self.pick(Pick::Open);
        }
        if item(ui, true, "Scan folder...", "Ctrl+Shift+O") {
            self.pick(Pick::Scan);
        }
        if item(ui, true, "Open Mod folder...", "") {
            self.pick(Pick::ModFolder);
        }
        if !self.settings.recent.is_empty() {
            ui.menu_button("Recent", |ui| {
                let hit = self.settings.recent.iter().find(|p| ui.button(p.display().to_string()).clicked());
                if let Some(p) = hit.cloned() {
                    self.open_paths(vec![p], false);
                }
            });
        }
        ui.separator();
        let current = self.current();
        let dirty = self.dirty();
        if item(ui, current.is_some_and(|u| dirty.contains(&u)), "Save", "Ctrl+S") {
            self.save_current();
        }
        if item(ui, current.is_some(), "Save as...", "Ctrl+Shift+S")
            && let Some(u) = current
        {
            self.pick(Pick::SaveAs(u));
        }
        if item(ui, !dirty.is_empty(), "Save all", "Ctrl+Alt+S") {
            self.save(dirty);
        }
        ui.separator();
        if item(ui, current.is_some(), "Close archive", "")
            && let Some(u) = current
        {
            self.close_archives(vec![u]);
        }
        if item(ui, !self.open.is_empty(), "Close all", "") {
            self.close_archives(self.open.iter().map(|o| o.arc.uid).collect());
        }
        ui.separator();
        if item(ui, true, "Exit", "") {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(250.0);
        let item = |ui: &mut egui::Ui, on: bool, text: &str, keys: &str| {
            ui.add_enabled(on, egui::Button::new(text).shortcut_text(keys)).clicked()
        };
        let undo = self.undo.last().map_or("Undo".into(), |(w, _)| format!("Undo {w}"));
        if item(ui, !self.undo.is_empty(), &undo, "Ctrl+Z") {
            self.undo();
        }
        ui.separator();
        let target = self.target();
        if item(ui, target.is_some(), "Import files...", "Ctrl+I") {
            self.import_picker();
        }
        if item(ui, target.is_some(), "Import folder contents...", "")
            && let Some((u, d)) = target
        {
            self.pick(Pick::ImportFolder(u, d));
        }
        if item(ui, target.is_some(), "New folder...", "")
            && let Some((u, d)) = target
        {
            self.ask_name(NameFor::NewDir(u, d));
        }
        ui.separator();
        let some = self.sel.len() > 0;
        if item(ui, some, "Export selected...", "Ctrl+E") {
            self.export_selected();
        }
        if item(ui, self.sel.cursor.is_some(), "Rename...", "F2")
            && let Some(r) = self.sel.cursor
        {
            self.ask_name(NameFor::File(r));
        }
        if item(ui, some, "Delete selected", "Del") {
            self.delete_rows();
        }
        if item(ui, !self.rows.is_empty(), "Select all", "Ctrl+A") {
            self.sel.all(&self.rows);
            self.pane = Pane::List;
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            for j in &self.jobs {
                let (done, total) = (j.done.load(Ordering::Relaxed), j.total.load(Ordering::Relaxed));
                let text = match (total, j.bytes) {
                    (0, _) => format!("{}...", j.label),
                    (_, true) => format!("{}  {} of {}", j.label, theme::size(done), theme::size(total)),
                    _ => format!("{}  {} of {}", j.label, theme::count(done as usize), theme::count(total as usize)),
                };
                ui.label(RichText::new(text).size(theme::SMALL));
                let part = if total == 0 { 0.0 } else { done as f32 / total as f32 };
                ui.add(egui::ProgressBar::new(part.min(1.0)).desired_width(120.0).desired_height(8.0).fill(theme::accent()));
                if ui.small_button("Cancel").clicked() {
                    j.cancel.store(true, Ordering::Relaxed);
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            let (text, bad) = &self.status;
            if !self.open.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let total: usize = self.open.iter().map(|o| o.index.len()).sum();
                    let mut s = match self.view {
                        View::Files => format!("{} of {} files", theme::count(self.rows.len()), theme::count(total)),
                        View::Items => format!("{} items", theme::count(self.rows.len())),
                        View::Presets => format!("{} presets", theme::count(self.rows.len())),
                    };
                    if self.sel.len() > 0 {
                        let (open, by) = (&self.open, &self.by_uid);
                        let bytes = self.sel.bytes(|r| {
                            let f = &open[by[&r.arc]].arc.files[r.file as usize];
                            f.info.map_or(f.packed(), |i| i.raw as u64)
                        });
                        s = format!("{} selected ({})   |   {s}", theme::count(self.sel.len()), theme::size(bytes));
                    }
                    ui.label(RichText::new(s).size(theme::SMALL).color(theme::DIM))
                        .on_hover_text(format!("Last search: {:.1} ms", self.search_took.as_secs_f64() * 1000.0));
                    let color = if *bad { theme::WARN } else { theme::TEXT };
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(text).size(theme::SMALL).color(color)).truncate());
                    });
                });
            } else {
                let color = if *bad { theme::WARN } else { theme::DIM };
                let text = if text.is_empty() { "No archive open" } else { text };
                ui.label(RichText::new(text).size(theme::SMALL).color(color));
            }
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.28).max(20.0));
            ui.label(RichText::new("Open an archive to start").size(26.0).color(theme::TEXT));
            ui.add_space(4.0);
            ui.label(
                RichText::new("Drop .arc files, a game folder or a Mod folder here. Nothing is unpacked or changed until you say so.")
                    .color(theme::DIM),
            );
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                let w = 150.0;
                ui.add_space((ui.available_width() - 3.0 * w - 16.0).max(0.0) / 2.0);
                let size = egui::vec2(w, 38.0);
                let main = egui::Button::new(RichText::new("Open archive").color(theme::BG)).fill(theme::accent());
                if ui.add_sized(size, main).clicked() {
                    self.pick(Pick::Open);
                }
                if ui.add_sized(size, egui::Button::new("Scan a folder")).clicked() {
                    self.pick(Pick::Scan);
                }
                if ui.add_sized(size, egui::Button::new("New archive")).clicked() {
                    self.new_archive();
                }
            });
            if !self.settings.recent.is_empty() && self.start.screenshot.is_none() {
                ui.add_space(26.0);
                ui.label(RichText::new("Recent").size(theme::SMALL).color(theme::DIM));
                let hit = self.settings.recent.iter().take(6).find(|p| {
                    ui.add(egui::Button::new(p.display().to_string()).frame(false)).clicked()
                });
                if let Some(p) = hit.cloned() {
                    self.open_paths(vec![p], false);
                }
            }
        });
    }
}
