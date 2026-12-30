//! Reads real presets; rewrites every field with its own value, in memory only.
use arcsplorer::{preset::*, transfer};
fn main() {
    let dirs: Vec<_> = std::env::args().skip(1).map(Into::into).collect();
    let (files, _) = transfer::collect(&dirs, true);
    let (mut ok, mut bad, mut differ) = (0, vec![], 0);
    for f in files.iter().filter(|f| f.name.to_lowercase().ends_with(".preset")) {
        let old = std::fs::read(&f.source).unwrap();
        let Some(p) = parse_preset(&old) else { bad.push(f.source.clone()); continue };
        let mut b = old.clone();
        p.set_kind(&mut b, p.kind);
        for (i, x) in p.parts.iter().enumerate() { p.set_value(&mut b, i, x.value); p.set_file(&mut b, i, &x.file); }
        for (i, c) in p.colours.iter().enumerate() { p.set_colour(&mut b, i, c.used, c.values); }
        if b != old { println!("{} at {:?} png {:?}", f.source.display(), b.iter().zip(&old).position(|(a, b)| a != b), p.picture) } else if !old[p.picture.clone()].starts_with(b"\x89PNG") { println!("no png {} {:?}", f.source.display(), p.picture) }
        ok += 1; differ += (b != old || !old[p.picture.clone()].starts_with(b"\x89PNG")) as usize;
    }
    println!("{ok} read, {differ} differ after rewriting, unreadable: {bad:?}");
}
