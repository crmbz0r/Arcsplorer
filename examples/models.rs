//! Tries the model reader on real archives, without changing any of them.
//! `--all` reads every model, otherwise a sample of six per archive.
use arcsplorer::{arc::Archive, model, transfer, warp::Bases};
use rayon::prelude::*;
use std::{collections::BTreeMap, path::Path, sync::atomic::*, time::*};
fn main() {
    let (mut all, mut every) = (vec![], false);
    for a in std::env::args().skip(1) {
        let p = Path::new(&a);
        if a == "--all" { every = true } else if p.is_file() { all.push(p.to_path_buf()) }
        else { all.extend(transfer::find_arcs(p, &AtomicBool::new(false), &AtomicU64::new(0))) }
    }
    let mut b = Bases::with_installed_games(); all.iter().for_each(|p| b.add(p));
    let end = Instant::now() + Duration::from_secs(45);
    let late = AtomicU64::new(0);
    let out: Vec<(String, String)> = all.par_iter().filter_map(|p| Archive::open_with(p, 1, &b).ok()).flat_map_iter(|a| {
        let n = a.files.iter().filter(|f| f.ext() == "model").count();
        let step = if every { 1 } else { (n / 6).max(1) };
        (0..a.files.len() as u32).filter(|i| a.files[*i as usize].ext() == "model").step_by(step).filter_map(|i| {
            if Instant::now() > end { late.fetch_add(1, Ordering::Relaxed); return None }
            let d = a.read_file(i, u64::MAX).ok()?.1; let v = i32::from_le_bytes(d.get(11..15)?.try_into().ok()?);
            let r = match model::parse_model(&d) { Ok(m) if m.indices.is_empty() => "ok, but nothing to draw".into(), Ok(_) => "ok".to_string(), Err(e) => format!("FAILED at {e}") };
            Some((format!("{v}: {r}"), format!("{} {}", a.title, a.file_path(i))))
        }).collect::<Vec<_>>()
    }).collect();
    let mut t: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for (k, e) in out { let x = t.entry(k).or_insert((0, e)); x.0 += 1; }
    for (k, (n, e)) in t { println!("{n:6} {k}   e.g. {e}"); }
    println!("not reached in time: {}", late.into_inner());
}
