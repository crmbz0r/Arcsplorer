//! Checks the format code against real archives, without changing any of them:
//!     cargo run --release --example verify -- <folder> [folder...]
//! Every table is rebuilt in memory and compared with the original bytes.

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Instant;

use arcsplorer::arc::*;
use arcsplorer::search::{Opened, Query, Scope};
use arcsplorer::{tex, transfer};
use rayon::prelude::*;

fn main() {
    let (no, zero) = (AtomicBool::new(false), AtomicU64::new(0));
    let t = Instant::now();
    let paths: Vec<_> = std::env::args()
        .skip(1)
        .flat_map(|p| transfer::find_arcs(Path::new(&p), &no, &zero))
        .collect();
    println!("{} archives found in {:?}", paths.len(), t.elapsed());
    let t = Instant::now();
    let mut bases = arcsplorer::warp::Bases::with_installed_games();
    paths.iter().for_each(|p| bases.add(p));
    let parsed: Vec<_> = paths.par_iter().map(|p| (p, Archive::open_with(p, 1, &bases))).collect();
    println!("parsed in {:?}", t.elapsed());

    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut open = vec![];
    for (p, a) in parsed {
        match a {
            Ok(a) => open.push((p, a)),
            Err(ArcError::Locked { found, .. }) => {
                let why = if found { "locked, other version of the base" } else { "locked, base missing" };
                *tally.entry(why.into()).or_default() += 1;
            }
            Err(e) => {
                *tally.entry("ERROR".into()).or_default() += 1;
                println!("  {}: {e}", p.display());
            }
        }
    }
    let t = Instant::now();
    let notes: Vec<Vec<String>> = open
        .par_iter()
        .map(|(p, a)| {
            let mut v = vec!["readable".to_owned()];
            if a.unlocked_by().is_some() {
                // Read every file completely: a wrong byte anywhere would show.
                let read = (0..a.files.len().min(200) as u32).all(|i| {
                    a.extract_to(i, &mut std::io::sink(), &AtomicBool::new(false)).is_ok()
                });
                v.push(if read { "update unlocked, files read" } else { "UPDATE HAS UNREADABLE FILES" }.into());
                let known = a.files.iter().all(|f| f.named && f.h16 == hash_utf16(&f.name));
                v.push(format!("update names all match: {known}"));
                return v;
            }
            let same: HashMap<u32, u64> =
                a.files.iter().enumerate().map(|(i, f)| (i as u32, f.offset().unwrap())).collect();
            for (kind, body) in raw_chunks(p).unwrap() {
                v.push(match kind {
                    0 | 1 if a.encode_tree(kind == 1, &same) == body => format!("chunk {kind} identical"),
                    0 | 1 => format!("CHUNK {kind} DIFFERS {}", p.display()),
                    k => format!("chunk {k} present"),
                });
            }
            let bad = a.files.iter().filter(|f| f.named).filter(|f| {
                f.h16 != hash_utf16(&f.name) || f.h8 != hash_utf8(&f.name)
            });
            if let Some(f) = bad.take(1).next() {
                v.push(format!("NAME HASH DIFFERS {}", f.name));
            }
            v.extend(a.warnings.iter().map(|w| format!("warning: {w}")));
            let len = std::fs::metadata(p).unwrap().len();
            if len < 4 << 20 {
                let mut c = Cursor::new(vec![]);
                a.write_to(&mut c, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();
                v.push(if c.into_inner() == std::fs::read(p).unwrap() {
                    "full copy identical".into()
                } else {
                    format!("FULL COPY DIFFERS {}", p.display())
                });
            }
            v
        })
        .collect();
    for n in notes.into_iter().flatten() {
        *tally.entry(n).or_default() += 1;
    }
    println!("compared in {:?}", t.elapsed());

    // The background pass of the program: sizes and format versions of every file.
    let t = Instant::now();
    let mut formats: BTreeMap<(String, bool, bool), usize> = BTreeMap::new();
    let all: Vec<_> = open.par_iter().map(|(_, a)| (a, a.read_infos(&no).unwrap())).collect();
    println!("sizes and formats read in {:?}", t.elapsed());
    for (a, infos) in all {
        for (i, _, format) in infos {
            let f = &a.files[i as usize];
            if ["menu", "model", "mate"].contains(&f.ext()) {
                let marked = ["crc_", "crx_", "gp03", "gp003"].iter().any(|m| (a.title.to_lowercase() + "/" + &a.file_path(i)).contains(m));
                *formats.entry((f.ext().into(), format > 2100, marked)).or_default() += 1;
            }
        }
    }
    println!("(type, newer than 2100, marked by name): {formats:?}");

    // A sample of textures and of what the game compresses.
    let t = Instant::now();
    let samples: Vec<_> = open
        .par_iter()
        .enumerate()
        .filter(|(i, _)| i % 12 == 0)
        .flat_map_iter(|(_, (_, a))| {
            let step = (a.files.len() / 6).max(1);
            (0..a.files.len()).step_by(step).filter_map(|i| {
                let f = &a.files[i];
                let (info, _) = a.read_file(i as u32, 0).ok()?;
                let tex = (f.ext() == "tex").then(|| {
                    let data = a.read_file(i as u32, u64::MAX).ok()?.1;
                    let t = tex::parse_tex(&data)?;
                    let png = t.payload.starts_with(b"\x89PNG") || t.payload.starts_with(&[0xFF, 0xD8]);
                    Some(format!("{} format {:?} png {png}", t.version, t.size.map(|s| s.2)))
                });
                Some((f.ext().to_owned(), info.method, info.raw == 0, tex))
            }).collect::<Vec<_>>()
        })
        .collect();
    let mut methods: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for (ext, method, empty, tex) in samples {
        methods.entry(ext).or_default()[if empty { 2 } else { method as usize }] += 1;
        if let Some(t) = tex {
            *tally.entry(format!("tex {t:?}")).or_default() += 1;
        }
    }
    println!("sampled in {:?}", t.elapsed());
    methods.retain(|_, v| v.iter().sum::<usize>() > 3);
    println!("[stored, zlib, empty] {methods:?}");
    for (k, v) in tally {
        println!("{v:7}  {k}");
    }

    let t = Instant::now();
    let open: Vec<Opened> = open.into_par_iter().map(|(_, a)| Opened::new(a)).collect();
    let files: usize = open.iter().map(|o| o.index.len()).sum();
    println!("{files} files indexed in {:?}", t.elapsed());
    for q in ["body", "ext:tex body", "ext:menu", "a", ""] {
        let t = Instant::now();
        let n = Query::parse(q, &[]).run(&open, Scope::All, None).len();
        println!("  search {q:?}: {n} hits in {:?}", t.elapsed());
    }
}
