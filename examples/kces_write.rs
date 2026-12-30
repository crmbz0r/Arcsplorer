//! Changes every CR EditSystem preset of a folder and writes the results elsewhere:
//! `same/` saved without a change, `changed/` with another top and one other value.
use arcsplorer::{kces, transfer};
fn main() {
    let arg = |n| std::env::args().nth(n).unwrap();
    let out = std::path::PathBuf::from(arg(2));
    let (files, _) = transfer::collect(&[arg(1).into()], true);
    let mut n = 0;
    for f in files.iter().filter(|f| f.name.to_lowercase().ends_with(".preset")) {
        let old = std::fs::read(&f.source).unwrap();
        let mut e = kces::Editor::new(&old).unwrap();
        let put = |kind: &str, b: Vec<u8>| {
            let dir = out.join(kind).join(&f.dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(&f.name), b).unwrap();
        };
        put("same", e.save().unwrap());
        let i = e.parts.iter().position(|p| p.name == "wear").unwrap();
        e.set_file(i, "test_dress_with_a_new_name.menu").unwrap();
        let i = e.parts.iter().position(|p| p.min < p.value && p.file.is_empty()).unwrap();
        e.set_value(i, e.parts[i].value - 1);
        put("changed", e.save().unwrap());
        // Every place that can hold a file takes one, too.
        for i in 0..e.parts.len() {
            e.set_file(i, "x.menu").unwrap();
        }
        e.save().unwrap();
        n += 1;
    }
    println!("{n} presets written");
}
