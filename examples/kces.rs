//! Lists what CR EditSystem presets contain, one line per part with a file.
use arcsplorer::{kces, transfer};
fn main() {
    let (files, _) = transfer::collect(&[std::env::args().nth(1).unwrap().into()], true);
    for f in files.iter().filter(|f| f.name.to_lowercase().ends_with(".preset")) {
        let place = format!("{}/{}", f.dir, f.name);
        match kces::parse(&std::fs::read(&f.source).unwrap()) {
            None => println!("UNREADABLE {place}"),
            Some(k) => for p in k.parts.iter().filter(|p| !p.file.is_empty() || !p.more.is_empty()) {
                let mut m: Vec<_> = p.more.iter().map(|s| s.to_lowercase()).collect(); m.sort();
                println!("{place}|{}|{}|{}|{}", p.name, p.value, p.file, m.join(","));
            },
        }
    }
}
