//! Reads every .menu of real archives and folders and writes it again in memory.
use arcsplorer::{arc::Archive, menu, transfer, warp::Bases};
use rayon::prelude::*;
use std::{collections::BTreeMap, path::Path, sync::atomic::*, time::Instant};
fn main() {
    let mut all = vec![]; let mut loose = vec![];
    for a in std::env::args().skip(1) {
        if let Some(d) = a.strip_prefix("loose:") { let (l, _) = transfer::collect(&[d.into()], true); loose.extend(l.into_iter().filter(|f| f.name.to_lowercase().ends_with(".menu")).map(|f| f.source)); }
        else { all.extend(transfer::find_arcs(Path::new(&a), &AtomicBool::new(false), &AtomicU64::new(0))); }
    }
    let t = Instant::now();
    let b = Bases::with_installed_games();
    let one = |id: String, d: Vec<u8>| -> Vec<(String, String)> { match menu::parse_menu(&d) {
        None => vec![("UNREADABLE".into(), id)],
        Some(m) => { let mut v = vec![(if m.to_bytes() == d { "same".into() } else { "DIFFERS".into() }, id.clone()), (format!("v{}", m.version), id.clone()), (format!("cat {}", m.category), id.clone())];
            let sync = |c: &str, h: &str| match m.value(c) { None => format!("no {c}"), Some(x) if x == h => format!("{c} equal"), _ => format!("{c} other") };
            v.push((sync("name", &m.name), id.clone())); v.push((sync("setumei", &m.description), id.clone())); v.push((sync("category", &m.category), id.clone()));
            v.push((format!("icon {}", m.icon().is_some()), id.clone())); if m.description.contains('\n') { v.push(("newline in text".into(), id.clone())) } if m.description.contains(menu::BREAK) { v.push(("break mark".into(), id)) } v } } };
    let mut out: Vec<(String, String)> = all.par_iter().filter_map(|p| Archive::open_with(p, 1, &b).ok()).flat_map_iter(|a| (0..a.files.len() as u32).filter(|i| a.files[*i as usize].ext() == "menu").flat_map(|i| one(format!("{} {}", a.title, a.file_path(i)), a.read_file(i, u64::MAX).unwrap().1)).collect::<Vec<_>>()).collect();
    println!("archives done in {:?}", t.elapsed());
    out.extend(loose.par_iter().flat_map_iter(|p| one(p.display().to_string(), std::fs::read(p).unwrap())).collect::<Vec<_>>());
    println!("all done in {:?}", t.elapsed());
    let mut t: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for (k, e) in out { t.entry(k).or_insert((0, e)).0 += 1; }
    let cats: Vec<_> = t.iter().filter(|(k, _)| k.starts_with("cat ")).map(|(k, v)| format!("{}:{}", &k[4..], v.0)).collect();
    println!("{}", cats.join(" "));
    for (k, (n, e)) in t.iter().filter(|(k, _)| !k.starts_with("cat ")) { println!("{n:7} {k}   e.g. {e}"); }
}
