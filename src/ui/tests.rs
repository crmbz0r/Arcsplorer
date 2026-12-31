//! Clicks and keystrokes through the real window code, on made-up archives.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant};

use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::{App, Scope, View};
use crate::Start;
use arcsplorer::arc::{Archive, encode_block};
use arcsplorer::menu::{BREAK, Menu, parse_menu};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An archive with menu/, tex/ (with a subfolder) and a file at the top.
fn sample(test: &str) -> (Temp, PathBuf) {
    let dir = std::env::temp_dir().join(format!("arcsplorer-ui-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = Archive::new_empty(1, "test.arc");
    for (d, n) in [
        ("", "readme.txt"),
        ("menu", "a.menu"),
        ("menu", "b.menu"),
        ("tex", "a.tex"),
        ("tex", "b.tex"),
        ("tex/deep", "c.tex"),
    ] {
        let d = a.ensure_dir(0, d).unwrap();
        a.put_file(d, n, encode_block(n.as_bytes(), false).unwrap().into()).unwrap();
    }
    let p = dir.join("test.arc");
    a.save(&p, false, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();
    (Temp(dir), p)
}

type H = Harness<'static, App>;

fn start(paths: Vec<PathBuf>) -> H {
    let start = Start { paths, ..Default::default() };
    let mut h: H = Harness::builder()
        .with_size(vec2(1280.0, 760.0))
        .allow_missing_glyphs()
        .build_eframe(move |cc| App::new(cc, start));
    h.step();
    h
}

/// Work happens on other threads: draw until it is there.
fn until(h: &mut H, what: &str, ok: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        h.step();
        if ok(h.state()) {
            break;
        }
        assert!(Instant::now() < end, "timed out: {what}; status {:?}", h.state().status);
        std::thread::sleep(Duration::from_millis(5));
    }
    h.step();
    h.step();
}
fn quiet(a: &App) -> bool {
    a.jobs.is_empty() && a.search_due.is_none() && a.saving.is_none()
}
fn settle(h: &mut H) {
    // One search debounce, then everything that follows from it.
    std::thread::sleep(Duration::from_millis(80));
    until(h, "idle", quiet);
    std::thread::sleep(Duration::from_millis(30));
    until(h, "idle", quiet);
}

fn shown(a: &App) -> Vec<String> {
    a.rows.iter().map(|r| a.arc(r.arc).unwrap().file_path(r.file)).collect()
}
fn picked(a: &App) -> Vec<String> {
    a.sel.in_order(&a.rows).iter().map(|r| a.arc(r.arc).unwrap().file_path(r.file)).collect()
}
fn on_disk(p: &Path) -> Vec<String> {
    let a = Archive::open(p, 9).unwrap();
    let mut v: Vec<_> = (0..a.files.len() as u32).map(|f| a.file_path(f)).collect();
    v.sort();
    v
}
const ALL: [&str; 6] =
    ["readme.txt", "menu/a.menu", "menu/b.menu", "tex/a.tex", "tex/b.tex", "tex/deep/c.tex"];

fn click(h: &mut H, role: Role, label: &str, m: Modifiers) {
    h.get_by_role_and_label(role, label).click_modifiers(m);
    h.step();
    h.step();
}
fn row(h: &mut H, label: &str, m: Modifiers) {
    click(h, Role::ListItem, label, m);
}
fn press(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.step();
    h.step();
}

#[test]
fn selecting_with_mouse_and_keys() {
    let (_t, p) = sample("select");
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    assert_eq!(shown(h.state()), ALL);
    assert!(h.state().title.starts_with("test.arc - "), "{}", h.state().title);

    row(&mut h, "a.menu", Modifiers::NONE);
    assert_eq!(picked(h.state()), ["menu/a.menu"]);
    row(&mut h, "b.tex", Modifiers::SHIFT);
    assert_eq!(picked(h.state()), ALL[1..5]);
    row(&mut h, "readme.txt", Modifiers::COMMAND);
    row(&mut h, "a.tex", Modifiers::COMMAND);
    assert_eq!(picked(h.state()), ["readme.txt", "menu/a.menu", "menu/b.menu", "tex/b.tex"]);

    row(&mut h, "a.menu", Modifiers::NONE);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(picked(h.state()), ["menu/b.menu"]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(picked(h.state()), ALL[2..5]);
    press(&mut h, Modifiers::NONE, Key::End);
    assert_eq!(picked(h.state()), ["tex/deep/c.tex"]);
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(picked(h.state()).len(), 6);
}

#[test]
fn searching_filtering_and_sorting() {
    let (_t, p) = sample("search");
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    press(&mut h, Modifiers::COMMAND, Key::A);

    press(&mut h, Modifiers::COMMAND, Key::F);
    h.event(eframe::egui::Event::Text("ext:tex a".into()));
    settle(&mut h);
    assert_eq!(shown(h.state()), ["tex/a.tex"]);
    // What the search hides is no longer selected.
    assert_eq!(picked(h.state()), ["tex/a.tex"]);
    // Delete while typing edits the text, not the archive.
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert!(h.state().dirty().is_empty());
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert_eq!(shown(h.state()).len(), 6);

    click(&mut h, Role::Button, ".menu", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()), ALL[1..3]);
    click(&mut h, Role::Button, "Clear filters", Modifiers::NONE);
    settle(&mut h);

    click(&mut h, Role::Button, "Sort by Name", Modifiers::NONE);
    click(&mut h, Role::Button, "Sort by Name", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state())[0], "readme.txt");

    click(&mut h, Role::TreeItem, "tex", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()).len(), 3);
}

#[test]
fn delete_undo_rename_save() {
    let (_t, p) = sample("edit");
    let before = std::fs::read(&p).unwrap();
    let mut h = start(vec![p.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 6);

    row(&mut h, "a.menu", Modifiers::NONE);
    row(&mut h, "a.tex", Modifiers::SHIFT);
    press(&mut h, Modifiers::NONE, Key::Delete);
    settle(&mut h);
    assert_eq!(shown(h.state()).len(), 3);
    assert!(h.state().title.contains("test.arc*"), "{}", h.state().title);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(shown(h.state()), ALL);
    assert!(h.state().dirty().is_empty(), "undoing everything leaves nothing to save");

    // Rename: the name without its extension is preselected.
    row(&mut h, "b.tex", Modifiers::NONE);
    press(&mut h, Modifiers::NONE, Key::F2);
    h.step();
    h.event(eframe::egui::Event::Text("Body".into()));
    h.step();
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert!(shown(h.state()).contains(&"tex/body.tex".to_owned()), "{:?}", shown(h.state()));
    assert_eq!(picked(h.state()), ["tex/body.tex"]);
    assert_eq!(std::fs::read(&p).unwrap(), before, "nothing is saved by itself");

    press(&mut h, Modifiers::COMMAND, Key::S);
    settle(&mut h);
    assert!(h.state().dirty().is_empty());
    assert!(on_disk(&p).contains(&"tex/body.tex".to_owned()));
    // The selection is still on the same file.
    assert_eq!(picked(h.state()), ["tex/body.tex"]);

    // Edit again after saving: offsets now point into the new file.
    press(&mut h, Modifiers::NONE, Key::Delete);
    press(&mut h, Modifiers::COMMAND, Key::S);
    settle(&mut h);
    assert_eq!(on_disk(&p).len(), 5);
    let a = Archive::open(&p, 1).unwrap();
    let f = a.child_file(a.find_dir("tex/deep").unwrap(), "c.tex").unwrap();
    assert_eq!(a.read_file(f, 99).unwrap().1, b"c.tex");
}

#[test]
fn importing_into_a_folder() {
    let (t, p) = sample("import");
    let new = t.0.join("extra");
    std::fs::create_dir_all(new.join("sub")).unwrap();
    std::fs::write(new.join("sub/New.txt"), "hello").unwrap();
    std::fs::write(t.0.join("A.TEX"), "replaced").unwrap();
    let mut h = start(vec![p.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    click(&mut h, Role::TreeItem, "tex", Modifiers::NONE);
    let (u, d) = h.state().target().unwrap();
    h.state_mut().import(vec![t.0.join("A.TEX"), new], u, d, false);
    settle(&mut h);
    assert_eq!(h.state().status.0, "1 files added, 1 replaced - not saved yet");
    assert!(shown(h.state()).contains(&"tex/extra/sub/new.txt".to_owned()));
    press(&mut h, Modifiers::COMMAND, Key::S);
    settle(&mut h);
    assert!(matches!(h.state().scope, Scope::Dir(..)));
    let a = Archive::open(&p, 1).unwrap();
    let f = a.child_file(a.find_dir("tex").unwrap(), "a.tex").unwrap();
    assert_eq!(a.read_file(f, 99).unwrap().1, b"replaced");
}

#[test]
fn closing_with_unsaved_changes_asks() {
    let (_t, p) = sample("close");
    let mut h = start(vec![p.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    row(&mut h, "readme.txt", Modifiers::NONE);
    press(&mut h, Modifiers::NONE, Key::Delete);
    let u = h.state().open[0].arc.uid;

    h.state_mut().close_archives(vec![u]);
    h.run_steps(3);
    click(&mut h, Role::Button, "Cancel", Modifiers::NONE);
    assert_eq!(h.state().open.len(), 1);
    // Keys don't reach the list while a question is open.
    h.state_mut().close_archives(vec![u]);
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(h.state().rows.len(), 5);
    let save = h.get_all_by_role_and_label(Role::Button, "Save").last().unwrap();
    save.click();
    h.step();
    settle(&mut h);
    assert!(h.state().open.is_empty());
    assert_eq!(on_disk(&p).len(), 5);
}

#[test]
fn an_archive_that_updates_need_is_not_overwritten_silently() {
    let (_t, p) = sample("needed");
    let before = std::fs::read(&p).unwrap();
    let mut h = start(vec![p.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    row(&mut h, "readme.txt", Modifiers::NONE);
    press(&mut h, Modifiers::NONE, Key::Delete);
    let uid = h.state().open[0].arc.uid;
    let needed = vec!["test_2.arc".to_owned()];
    let result = Err(arcsplorer::arc::ArcError::Dependents(needed));
    h.state_mut().saved(uid, p.clone(), result);
    h.run_steps(3);
    assert_eq!(std::fs::read(&p).unwrap(), before);
    click(&mut h, Role::Button, "Overwrite anyway", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(on_disk(&p).len(), 5);
}

fn copied(h: &H) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        eframe::egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

#[test]
fn text_can_be_copied() {
    use eframe::egui::{Event, Id};
    let (t, _) = sample("copy");
    let mut a = Archive::new_empty(1, "k.arc");
    let text = "*top\r\n\u{57fa}\u{672c}\r\n@end";
    a.put_file(0, "a.ks", encode_block(text.as_bytes(), true).unwrap().into()).unwrap();
    let p = t.0.join("k.arc");
    a.save(&p, false, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 1);
    row(&mut h, "a.ks", Modifiers::NONE);
    settle(&mut h);

    h.state().ctx.memory_mut(|m| m.request_focus(Id::unique("text preview")));
    h.step();
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(Event::Copy);
    h.step();
    assert_eq!(copied(&h).as_deref(), Some("*top\n\u{57fa}\u{672c}\n@end"));

    // The same in a message window.
    h.state_mut().show_errors("Problem", vec!["first line".into(), "second".into()]);
    h.run_steps(3);
    let field = h.get_all_by_role(Role::MultilineTextInput).find(|n| n.value().is_some_and(|v| v.contains("first")));
    field.unwrap().click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(Event::Copy);
    h.step();
    assert_eq!(copied(&h).as_deref(), Some("first line\nsecond"));
}

/// A small preset: one item, one slider, one colour.
fn sample_preset(file: &str) -> Vec<u8> {
    use arcsplorer::menu::put;
    let (mut v, version) = (vec![], 21702i32);
    let ints = |v: &mut Vec<u8>, list: &[i32]| list.iter().for_each(|n| v.extend(n.to_le_bytes()));
    put(&mut v, "CM3D2_PRESET");
    ints(&mut v, &[version, 2, 0]);
    put(&mut v, "CM3D2_MPROP_LIST");
    ints(&mut v, &[version, 2]);
    for (name, kind, value, file, max) in [("wear", 3, 0, file, 0), ("MuneL", 1, 50, "", 130)] {
        put(&mut v, name);
        put(&mut v, "CM3D2_MPROP");
        ints(&mut v, &[version, 7]);
        put(&mut v, name);
        ints(&mut v, &[kind, 10, value, value, 0]);
        put(&mut v, file);
        ints(&mut v, &[0]);
        v.push(1);
        ints(&mut v, &[max, 0]);
    }
    v.extend(b"the rest");
    v
}

fn menu(name: &str, category: &str, icon: bool) -> Vec<u8> {
    let mut commands: Vec<Vec<String>> = vec![
        vec!["name".into(), name.into()],
        vec!["category".into(), category.into()],
        vec!["setumei".into(), format!("one{BREAK}two")],
    ];
    if icon {
        commands.push(vec!["icons".into(), "i.tex".into()]);
    }
    let description = format!("one{BREAK}two");
    Menu { version: 1000, path: "x.txt".into(), name: name.into(), category: category.into(), description, commands }.to_bytes()
}

/// A folder with loose files, spelled as people do.
fn mods(test: &str) -> (Temp, PathBuf) {
    let dir = std::env::temp_dir().join(format!("arcsplorer-mods-{}-{test}", std::process::id()));
    let root = dir.join("Mod");
    std::fs::create_dir_all(root.join("My Dress")).unwrap();
    std::fs::write(root.join("My Dress/Red.menu"), menu("Red Dress", "wear", true)).unwrap();
    std::fs::write(root.join("My Dress/Red_lifted.menu"), menu("Red lifted", "wear", false)).unwrap();
    std::fs::write(root.join("Boots.menu"), menu("Boots", "shoes", true)).unwrap();
    (Temp(dir), root)
}

#[test]
fn browsing_items_and_editing_a_menu() {
    let (_t, root) = mods("items");
    let mut h = start(vec![root.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 3);
    click(&mut h, Role::Tab, "Menu", Modifiers::NONE);
    assert!(h.state().view == View::Items);
    until(&mut h, "items", |a| !a.items.is_empty());
    settle(&mut h);
    // Without the one that has no icon.
    assert_eq!(shown(h.state()), ["Boots.menu", "My Dress/Red.menu"]);
    assert_eq!(h.state().categories, [("shoes".into(), 1), ("wear".into(), 1)]);
    click(&mut h, Role::ListItem, "Tops", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()), ["My Dress/Red.menu"]);
    click(&mut h, Role::ListItem, "All items", Modifiers::NONE);
    // The search also finds item names.
    h.state_mut().query = "red dress".into();
    h.state_mut().search_now();
    settle(&mut h);
    assert_eq!(shown(h.state()), ["My Dress/Red.menu"]);

    row(&mut h, "Red Dress", Modifiers::NONE);
    settle(&mut h);
    let name = |h: &H| h.state().preview.edit.as_ref().unwrap().menu.clone();
    assert_eq!(name(&h).name, "Red Dress");
    h.get_by_role_and_label(Role::TextInput, "Item name").click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("Blue Dress".into()));
    h.run_steps(2);
    let path = root.join("My Dress/Red.menu");
    assert!(h.state().dirty().is_empty(), "nothing is taken over while typing");
    // Leaving the field takes it over, in memory only.
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().dirty().len(), 1);
    assert_eq!(parse_menu(&std::fs::read(&path).unwrap()).unwrap().name, "Red Dress");
    h.state_mut().query.clear();
    settle(&mut h);
    let all = h.state().dirty();
    h.state_mut().save(all);
    settle(&mut h);
    let m = parse_menu(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!((&*m.name, m.value("name")), ("Blue Dress", Some("Blue Dress")));
    assert_eq!(m.description, format!("one{BREAK}two"));
    assert!(h.state().dirty().is_empty());
    assert_eq!(std::fs::read_dir(root.join("My Dress")).unwrap().count(), 2);

    // Undo brings an unsaved change back, and Delete never touches a real folder.
    h.state_mut().set_view(View::Files);
    settle(&mut h);
    row(&mut h, "Boots.menu", Modifiers::NONE);
    press(&mut h, Modifiers::NONE, Key::Delete);
    settle(&mut h);
    assert_eq!(h.state().rows.len(), 3);
    assert!(root.join("Boots.menu").exists());
}

#[test]
fn unfinished_typing_is_kept_when_moving_on() {
    let (_t, root) = mods("typing");
    let mut h = start(vec![root]);
    until(&mut h, "rows", |a| a.rows.len() == 3);
    row(&mut h, "Boots.menu", Modifiers::NONE);
    settle(&mut h);
    h.get_by_role_and_label(Role::TextInput, "Item name").click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("Shoes!".into()));
    h.run_steps(2);
    row(&mut h, "Red.menu", Modifiers::NONE);
    settle(&mut h);
    let (r, a) = (h.state().rows[0], h.state().open[0].arc.clone());
    let m = parse_menu(&a.read_file(r.file, u64::MAX).unwrap().1).unwrap();
    assert_eq!((&*m.name, m.value("name")), ("Shoes!", Some("Shoes!")));
    assert_eq!(h.state().preview.edit.as_ref().unwrap().menu.name, "Red Dress");
}

#[test]
fn the_panes_keep_their_width() {
    let (_t, p) = sample("width");
    let (_u, root) = mods("width");
    let mut h = start(vec![p, root]);
    until(&mut h, "rows", |a| a.rows.len() == 9);
    // Two archives, nothing selected.
    let left = |h: &H| h.get_by_role_and_label(Role::ListItem, "readme.txt").rect();
    let before = left(&h);
    h.run_steps(60);
    assert_eq!(left(&h), before);
}

#[test]
fn tabs_work_before_anything_is_open() {
    let mut h = start(vec![]);
    click(&mut h, Role::Tab, "Menu", Modifiers::NONE);
    settle(&mut h);
    assert!(h.state().view == View::Items);
    let (_t, root) = mods("early");
    h.state_mut().open_paths(vec![root], false);
    until(&mut h, "items", |a| a.rows.len() == 2);
}

/// Set the path to a CR EditSystem preset to try the editor with a real one.
#[test]
fn changing_a_kces_preset() {
    use arcsplorer::kces;
    let Ok(real) = std::env::var("KCES_PRESET") else { return };
    let dir = std::env::temp_dir().join(format!("arcsplorer-kces-{}", std::process::id()));
    let _t = Temp(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let old = std::fs::read(real).unwrap();
    let path = dir.join("Look.preset");
    std::fs::write(&path, &old).unwrap();
    let before = kces::parse(&old).unwrap();
    let i = before.parts.iter().position(|p| p.name == "body").unwrap();
    let mut h = start(vec![dir.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 1);
    click(&mut h, Role::Tab, "Preset", Modifiers::NONE);
    settle(&mut h);
    row(&mut h, "Look", Modifiers::NONE);
    settle(&mut h);
    let field = h.get_all_by_role(Role::TextInput).find(|n| n.value().as_ref() == Some(&before.parts[i].file));
    field.unwrap().click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("blue_dress.menu".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert_eq!(std::fs::read(&path).unwrap(), old, "nothing is saved by itself");
    let all = h.state().dirty();
    h.state_mut().save(all);
    settle(&mut h);
    let after = kces::parse(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(after.parts[i].file, "blue_dress.menu");
    let same = |a: &kces::Part, b: &kces::Part| a.name == b.name && a.value == b.value && a.file == b.file && a.more == b.more;
    let differ = before.parts.iter().zip(&after.parts).filter(|(a, b)| !same(a, b)).count();
    assert_eq!(differ, 1);
}

#[test]
fn changing_a_preset() {
    use arcsplorer::preset::parse_preset;
    let dir = std::env::temp_dir().join(format!("arcsplorer-preset-{}", std::process::id()));
    let _t = Temp(dir.clone());
    std::fs::create_dir_all(dir.join("Mod")).unwrap();
    std::fs::create_dir_all(dir.join("Preset")).unwrap();
    let old = sample_preset("Red.menu");
    let path = dir.join("Preset/Look.preset");
    std::fs::write(&path, &old).unwrap();
    std::fs::write(dir.join("Mod/red.menu"), menu("Red", "wear", false)).unwrap();

    let mut h = start(vec![dir.join("Mod"), dir.join("Preset")]);
    until(&mut h, "rows", |a| a.rows.len() == 2);
    click(&mut h, Role::Tab, "Preset", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()), ["Look.preset"]);
    assert_eq!(h.state().categories[2], ("Both".into(), 1));
    row(&mut h, "Look", Modifiers::NONE);
    settle(&mut h);
    // The item is worn, and it comes from the Mod folder.
    h.get_by_label("Tops");
    h.get_by_label("Mod");
    let field = h.get_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some("Red.menu"));
    field.unwrap().click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("blue_dress.menu".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    h.get_by_label("not found");
    h.get_by_label("1 not found");
    click(&mut h, Role::RadioButton, "Clothes", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(std::fs::read(&path).unwrap(), old, "nothing is saved by itself");
    let all = h.state().dirty();
    h.state_mut().save(all);
    settle(&mut h);
    let new = std::fs::read(&path).unwrap();
    let p = parse_preset(&new).unwrap();
    assert_eq!((p.kind, &*p.parts[0].file, p.parts[1].value), (0, "blue_dress.menu", 50));
    assert!(new.ends_with(b"the rest"));
}

#[test]
fn pasting_japanese_into_search() {
    let (_t, p) = sample("paste-jp");
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    press(&mut h, Modifiers::COMMAND, Key::F);
    h.event(eframe::egui::Event::Paste("text:灯りを、ひとつ落とす".into()));
    h.step();
    assert_eq!(h.state().query, "text:灯りを、ひとつ落とす");
    std::thread::sleep(Duration::from_millis(600));
    settle(&mut h);
    assert!(shown(h.state()).is_empty());
    h.event(eframe::egui::Event::Ime(eframe::egui::ImeEvent::Commit("基本".into())));
    h.step();
    assert!(h.state().query.ends_with("基本"), "{}", h.state().query);
}

/// Needs a real script.arc: `ARCSPLORER_SCRIPT_ARC=<path> cargo test -- --ignored`.
#[test]
#[ignore]
fn real_script_text_search() {
    let Some(p) = std::env::var_os("ARCSPLORER_SCRIPT_ARC").map(PathBuf::from) else { return };
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() > 1000);
    press(&mut h, Modifiers::COMMAND, Key::F);
    h.event(eframe::egui::Event::Paste("灯りを、ひとつ落とす。部屋が、ほのかな明るさになる。".into()));
    std::thread::sleep(Duration::from_millis(600));
    settle(&mut h);
    eprintln!("plain: query={:?} rows={}", h.state().query, h.state().rows.len());
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Paste("text:灯りを、ひとつ落とす。部屋が、ほのかな明るさになる。".into()));
    std::thread::sleep(Duration::from_millis(600));
    settle(&mut h);
    std::thread::sleep(Duration::from_millis(3000));
    settle(&mut h);
    eprintln!("text: query={:?} rows={:?}", h.state().query, shown(h.state()));
}

#[test]
fn search_buttons() {
    let (_t, p) = sample("buttons");
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    // Every file holds its own name, so readme.txt has "readme.txt" inside.
    click(&mut h, Role::Button, "TXT", Modifiers::NONE);
    assert_eq!(h.state().active_fields(), [arcsplorer::search::Field::Text]);
    press(&mut h, Modifiers::COMMAND, Key::F);
    h.event(eframe::egui::Event::Text("readme".into()));
    std::thread::sleep(Duration::from_millis(600));
    settle(&mut h);
    assert_eq!(shown(h.state()), ["readme.txt"]);
    click(&mut h, Role::Button, "NAME", Modifiers::NONE);
    press(&mut h, Modifiers::COMMAND, Key::F);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("read | -readme".into()));
    std::thread::sleep(Duration::from_millis(600));
    settle(&mut h);
    assert!(shown(h.state()).is_empty());
    assert!(h.state().search_problem.is_none());
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("a | b | c".into()));
    std::thread::sleep(Duration::from_millis(600));
    settle(&mut h);
    assert!(h.state().search_problem.is_some());
}

#[test]
fn chips_hide_archives() {
    let (_t, p) = sample("chips-hide");
    // A second archive with nothing but sounds.
    let mut b = Archive::new_empty(1, "voice.arc");
    b.put_file(0, "hello.ogg", encode_block(b"ogg", false).unwrap().into()).unwrap();
    let q = p.with_file_name("voice.arc");
    b.save(&q, false, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();
    let mut h = start(vec![p, q]);
    until(&mut h, "rows", |a| a.rows.len() == 7);
    click(&mut h, Role::Button, ".tex", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()).len(), 3);
    assert!(h.state().hit_arcs.is_none());
    click(&mut h, Role::Button, ".tex", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()).len(), 3);
    let hit = h.state().hit_arcs.clone().unwrap();
    let titles: Vec<String> = hit.iter().map(|u| h.state().arc(*u).unwrap().title.clone()).collect();
    assert_eq!(titles, ["test.arc"]);
    assert!(h.query_by_label("voice.arc").is_none());
    click(&mut h, Role::Button, ".tex ▾", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()).len(), 7);
    assert!(h.state().hit_arcs.is_none());
    assert!(h.query_by_label("voice.arc").is_some());
}

#[test]
fn help_opens_on_the_page_of_the_tab() {
    let (_t, p) = sample("help");
    let mut h = start(vec![p]);
    settle(&mut h);
    // No welcome card without stored settings, so tests and check runs are not blocked.
    assert!(!h.state().intro);
    press(&mut h, Modifiers::NONE, Key::F1);
    assert_eq!(h.state().help, Some(super::help::topic_for(View::Files)));
    assert!(h.query_all_by_label("Arc tab").count() >= 2, "topic and its page");
    click(&mut h, Role::Button, "Search", Modifiers::NONE);
    assert_eq!(h.state().help, Some(super::help::SEARCH));
    h.get_by_label("The buttons in the search bar");
}

fn readme(a: &App) -> Vec<u8> {
    let arc = &a.open[0].arc;
    arc.read_file(arc.child_file(0, "readme.txt").unwrap(), u64::MAX).unwrap().1
}

#[test]
fn editing_a_text_file_in_the_preview() {
    let (_t, p) = sample("textedit");
    let mut h = start(vec![p.clone()]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    row(&mut h, "readme.txt", Modifiers::NONE);
    h.get_by_role_and_label(Role::Button, "Edit text");
    settle(&mut h);
    let narrow = h.state().preview_width;
    click(&mut h, Role::Button, "Edit text", Modifiers::NONE);
    assert!(h.state().preview.text.is_some());
    h.run_steps(2);
    // Clicking into the text spreads the editor over the list; the button folds it back.
    let field = h.get_all_by_role(Role::MultilineTextInput).find(|n| n.value().is_some_and(|v| v.contains("readme")));
    field.unwrap().click();
    h.run_steps(30);
    assert!(h.state().preview.wide);
    click(&mut h, Role::Button, "▶ Narrow", Modifiers::NONE);
    h.run_steps(30);
    assert!(!h.state().preview.wide);
    assert!((h.state().preview_width - narrow).abs() < 1.0, "{} -> {}", narrow, h.state().preview_width);
    h.get_all_by_role(Role::MultilineTextInput).find(|n| n.value().is_some_and(|v| v.contains("readme"))).unwrap().click();
    h.run_steps(2);
    // The field has the focus: go to the end and add a line.
    press(&mut h, Modifiers::COMMAND, Key::End);
    h.event(eframe::egui::Event::Text("\n@motion".into()));
    h.run_steps(2);
    assert_eq!(readme(h.state()), b"readme.txt", "nothing is written while typing");
    click(&mut h, Role::Button, "Done", Modifiers::NONE);
    settle(&mut h);
    assert!(h.state().preview.text.is_none());
    assert_eq!(readme(h.state()), b"readme.txt\n@motion");
    assert!(h.state().title.contains("test.arc*"), "{}", h.state().title);

    press(&mut h, Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(readme(h.state()), b"readme.txt");

    // Ctrl+S in the middle of typing saves what was typed.
    click(&mut h, Role::Button, "Edit text", Modifiers::NONE);
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::End);
    h.event(eframe::egui::Event::Text("!".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::S);
    settle(&mut h);
    let a = Archive::open(&p, 1).unwrap();
    assert_eq!(a.read_file(a.child_file(0, "readme.txt").unwrap(), 99).unwrap().1, b"readme.txt!");
}

#[test]
fn options_window() {
    let mut h = start(vec![]);
    assert_eq!(h.state().settings.hue, super::theme::DEFAULT_HUE, "blue like the icon at first");
    assert!(h.state().settings.auto_update);
    click(&mut h, Role::Button, "Options", Modifiers::NONE);
    assert!(h.state().options_open);
    h.get_by_label("Updates");
    click(&mut h, Role::CheckBox, "Show the animated RGB wave in the menu bar", Modifiers::NONE);
    assert!(!h.state().settings.wave);
    // No check runs in a test, so nothing is asked of GitHub here.
    assert!(matches!(h.state().updates, super::options::Updates::Idle));
}

#[test]
fn clear_closes_one_or_all() {
    let (_a, p1) = sample("clear1");
    let (_b, p2) = sample("clear2");
    let mut h = start(vec![p1, p2]);
    until(&mut h, "both open", |a| a.open.len() == 2);
    // A click closes the archive chosen on the left.
    let uid = h.state().open[0].arc.uid;
    h.state_mut().set_scope(Scope::Archive(uid));
    h.run_steps(2);
    // A real click, with the pointer: press and let go on the button.
    let at = h.get_by_role_and_label(Role::Button, "Clear").rect().center();
    h.get_by_role_and_label(Role::Button, "Clear").hover();
    h.step();
    for pressed in [true, false] {
        h.event(eframe::egui::Event::PointerButton { pos: at, button: eframe::egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    settle(&mut h);
    assert_eq!(h.state().open.len(), 1);
    // Held for three seconds, it closes everything.
    let at = h.get_by_role_and_label(Role::Button, "Clear").rect().center();
    h.get_by_role_and_label(Role::Button, "Clear").hover();
    h.step();
    h.event(eframe::egui::Event::PointerButton {
        pos: at,
        button: eframe::egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    let end = Instant::now() + Duration::from_secs(5);
    while !h.state().open.is_empty() && Instant::now() < end {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.event(eframe::egui::Event::PointerButton {
        pos: at,
        button: eframe::egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(h.state().open.is_empty());
}

fn material() -> arcsplorer::mate::Mate {
    use arcsplorer::mate::{Mate, Prop, Value};
    Mate {
        version: 1000,
        name: "body".into(),
        material: "body".into(),
        shader: "CM3D2/Toony_Lighted".into(),
        shader_file: "toony_lighted".into(),
        props: vec![
            Prop { name: "_MainTex".into(), value: Value::Tex { cube: false, file: "body_skin".into(), path: "a/body_skin.png".into(), offset: [0.0; 2], scale: [1.0; 2] } },
            Prop { name: "_Color".into(), value: Value::Col([1.0, 0.5, 0.25, 1.0]) },
            Prop { name: "_Shininess".into(), value: Value::F(0.25) },
        ],
        rest: vec![],
    }
}

#[test]
fn editing_a_material() {
    let dir = std::env::temp_dir().join(format!("arcsplorer-ui-{}-mate", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _t = Temp(dir.clone());
    let mut a = Archive::new_empty(1, "mat.arc");
    let d = a.ensure_dir(0, "material").unwrap();
    a.put_file(d, "body.mate", encode_block(&material().to_bytes(), false).unwrap().into()).unwrap();
    a.put_file(d, "body_skin.tex", encode_block(b"tex", false).unwrap().into()).unwrap();
    let p = dir.join("mat.arc");
    a.save(&p, false, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();

    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 2);
    row(&mut h, "body.mate", Modifiers::NONE);
    until(&mut h, "editor", |a| a.preview.mate.is_some());
    // The shader field: a new shader goes into the archive once the field is left.
    let shader = h.get_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some("CM3D2/Toony_Lighted"));
    shader.unwrap().click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("CM3D2/Toony_Lighted_Trans".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    let read = |a: &App| {
        let arc = &a.open[0].arc;
        let f = arc.child_file(arc.find_dir("material").unwrap(), "body.mate").unwrap();
        arcsplorer::mate::parse_mate(&arc.read_file(f, u64::MAX).unwrap().1).unwrap()
    };
    let changed = read(h.state());
    assert_eq!(changed.shader, "CM3D2/Toony_Lighted_Trans");
    assert_eq!(changed.props, material().props, "the rest stays as it was");
    // Find: the texture in the file list.
    click(&mut h, Role::Button, "Find", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(shown(h.state()), ["material/body_skin.tex"], "query {:?}", h.state().query);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(read(h.state()).shader, "CM3D2/Toony_Lighted");
}

#[test]
fn editing_a_file_as_a_tree() {
    let dir = std::env::temp_dir().join(format!("arcsplorer-ui-{}-pmat", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _t = Temp(dir.clone());
    let mut b = vec![];
    arcsplorer::menu::put(&mut b, "CM3D2_PMATERIAL");
    b.extend(1000i32.to_le_bytes());
    b.extend(77i32.to_le_bytes());
    arcsplorer::menu::put(&mut b, "dress");
    b.extend(3000f32.to_le_bytes());
    arcsplorer::menu::put(&mut b, "CM3D2/Toony");
    let mut a = Archive::new_empty(1, "pmat.arc");
    a.put_file(0, "dress.pmat", encode_block(&b, false).unwrap().into()).unwrap();
    let p = dir.join("pmat.arc");
    a.save(&p, false, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();

    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 1);
    row(&mut h, "dress.pmat", Modifiers::NONE);
    until(&mut h, "editor", |a| a.preview.doc.is_some());
    // The signature is shown but can't be typed into.
    assert!(h.get_all_by_role(Role::TextInput).all(|n| n.value().as_deref() != Some("CM3D2_PMATERIAL")));
    let field = h.get_all_by_role(Role::TextInput).find(|n| n.value().as_deref() == Some("dress"));
    field.unwrap().click();
    h.run_steps(2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(eframe::egui::Event::Text("skirt".into()));
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    let arc = &h.state().open[0].arc;
    let now = arc.read_file(arc.child_file(0, "dress.pmat").unwrap(), u64::MAX).unwrap().1;
    let mut want = vec![];
    arcsplorer::menu::put(&mut want, "CM3D2_PMATERIAL");
    want.extend(1000i32.to_le_bytes());
    want.extend(77i32.to_le_bytes());
    arcsplorer::menu::put(&mut want, "skirt");
    want.extend(3000f32.to_le_bytes());
    arcsplorer::menu::put(&mut want, "CM3D2/Toony");
    assert_eq!(now, want);
}

#[test]
fn right_click_turns_a_chip_off() {
    let (_t, p) = sample("chipoff");
    let mut h = start(vec![p]);
    until(&mut h, "rows", |a| a.rows.len() == 6);
    let i = super::CHIPS.iter().position(|c| *c == "tex").unwrap();
    click(&mut h, Role::Button, ".tex", Modifiers::NONE);
    settle(&mut h);
    assert_eq!(h.state().chips[i], 1);
    assert_eq!(h.state().rows.len(), 3);
    // Right-click: straight back to off, without going through the second step.
    h.get_by_role_and_label(Role::Button, ".tex").click_secondary();
    h.run_steps(2);
    settle(&mut h);
    assert_eq!(h.state().chips[i], 0);
    assert_eq!(h.state().rows.len(), 6);
    // Right-click on a chip that is off does nothing.
    h.get_by_role_and_label(Role::Button, ".tex").click_secondary();
    h.run_steps(2);
    assert_eq!(h.state().chips[i], 0);
    assert_eq!(h.state().settings.volume, 0.5, "half loud at first");
}
