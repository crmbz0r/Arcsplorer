//! Batch export and import.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc as Shared;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;

use crate::arc::{ArcError, Archive, Block, Result, Spool, encode_block};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// archive name / folders inside the archive / file
    Keep,
    /// Everything into one folder; equal names get a number.
    Flat,
}

/// What to do when a file already exists on disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Existing {
    Rename,
    Skip,
    Overwrite,
}

/// When to use zlib for new files.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Compress {
    Auto,
    Always,
    Never,
}

impl Compress {
    pub fn applies(self, name: &str) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => PACK.contains(&&*crate::arc::ext_of(name).to_ascii_lowercase()),
        }
    }
}

/// Text-like files. The game's own archives pack .ks and .menu and store the rest.
const PACK: [&str; 10] = ["ks", "menu", "txt", "csv", "tsv", "json", "xml", "ini", "manifest", "meta"];

/// A file name Windows accepts. Archive contents are never trusted: names such
/// as ".." or "C:" must not lead outside the chosen folder.
pub fn safe_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    s.truncate(s.trim_end_matches(['.', ' ']).len());
    let base = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let port = |p: &str| {
        base.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_numeric()))
    };
    if s.is_empty() || matches!(&*base, "CON" | "PRN" | "AUX" | "NUL") || port("COM") || port("LPT") {
        s.insert(0, '_');
    }
    s
}

/// "body.tex", 2 -> "body_2.tex"
fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => format!("{}_{n}{}", &name[..i], &name[i..]),
        None => format!("{name}_{n}"),
    }
}

fn unique(taken: &mut HashSet<String>, dir: &str, name: String) -> String {
    let full = |n: &str| if dir.is_empty() { n.to_owned() } else { format!("{dir}/{n}") };
    let (mut out, mut n) = (full(&name), 1);
    while !taken.insert(out.to_lowercase()) {
        n += 1;
        out = full(&numbered(&name, n));
    }
    out
}

/// Where every item goes, relative to the export folder. No two are the same.
pub fn plan(items: &[(Shared<Archive>, u32)], layout: Layout, png: bool) -> Vec<String> {
    let mut taken = HashSet::new();
    let mut roots: HashMap<u32, String> = HashMap::new();
    let mut root_names = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for (a, i) in items {
        let f = &a.files[*i as usize];
        let dir = match layout {
            Layout::Flat => String::new(),
            Layout::Keep => {
                // Two archives of the same name get separate folders.
                let root = roots
                    .entry(a.uid)
                    .or_insert_with(|| unique(&mut root_names, "", safe_name(a.stem())));
                let inner = a.dir_path(f.parent);
                inner.split('/').filter(|p| !p.is_empty()).fold(root.clone(), |mut d, p| {
                    d.push('/');
                    d.push_str(&safe_name(p));
                    d
                })
            }
        };
        let mut name = safe_name(&f.name);
        if png && f.ext().eq_ignore_ascii_case("tex") {
            name.replace_range(name.len() - 3.., "png");
        }
        out.push(unique(&mut taken, &dir, name));
    }
    out
}

#[derive(Default, Debug)]
pub struct Report {
    pub done: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

pub fn export(
    items: &[(Shared<Archive>, u32)],
    dest: &Path,
    layout: Layout,
    existing: Existing,
    png: bool,
    cancel: &AtomicBool,
    done: &AtomicU64,
) -> Report {
    let names = plan(items, layout, png);
    let dirs: HashSet<PathBuf> =
        names.iter().filter_map(|n| dest.join(n).parent().map(Path::to_path_buf)).collect();
    let mut report = Report::default();
    for d in dirs {
        if let Err(e) = std::fs::create_dir_all(&d) {
            report.errors.push(format!("{}: {e}", d.display()));
            return report;
        }
    }
    let one = |((a, i), name): (&(Shared<Archive>, u32), &String)| -> Result<bool> {
        if cancel.load(Ordering::Relaxed) {
            return Err(ArcError::Cancelled);
        }
        let r = write_one(a, *i, &dest.join(name), existing, png, cancel);
        done.fetch_add(1, Ordering::Relaxed);
        r.map_err(|e| match e {
            ArcError::Cancelled => e,
            e => ArcError::Invalid(format!("{name}: {e}")),
        })
    };
    // A few threads only: more would just make the disk seek.
    let work = || items.par_iter().zip(&names).map(one).collect::<Vec<_>>();
    let results = match rayon::ThreadPoolBuilder::new().num_threads(4).build() {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    };
    for r in results {
        match r {
            Ok(true) => report.done += 1,
            Ok(false) => report.skipped += 1,
            Err(ArcError::Cancelled) => report.cancelled = true,
            Err(e) => report.errors.push(e.to_string()),
        }
    }
    report
}

/// False = skipped because the file exists.
fn write_one(
    a: &Archive,
    i: u32,
    target: &Path,
    existing: Existing,
    png: bool,
    cancel: &AtomicBool,
) -> Result<bool> {
    let mut picture = None;
    let mut target = target.to_path_buf();
    if png && a.files[i as usize].ext().eq_ignore_ascii_case("tex") {
        picture = crate::tex::to_png(&a.read_file(i, u64::MAX)?.1);
        if picture.is_none() {
            target.set_extension("tex"); // can't be converted: export it as it is
        }
    }
    let target = &*target;
    let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let create = |p: &Path| File::options().write(true).create_new(true).open(p);
    let mut path = target.to_path_buf();
    let mut n = 1;
    let file = loop {
        if existing == Existing::Overwrite {
            path = target.with_file_name(format!("{name}.arcsplorer-part"));
        }
        match create(&path) {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match existing {
                Existing::Skip => return Ok(false),
                Existing::Overwrite => std::fs::remove_file(&path)?,
                Existing::Rename => {
                    n += 1;
                    path = target.with_file_name(numbered(&name, n));
                }
            },
            Err(e) => return Err(e.into()),
        }
    };
    let result = (|| {
        let mut w = BufWriter::with_capacity(1 << 16, file);
        match picture {
            Some(p) => w.write_all(&p)?,
            None => drop(a.extract_to(i, &mut w, cancel)?),
        }
        w.flush()?;
        drop(w);
        if existing == Existing::Overwrite {
            std::fs::rename(&path, target)?;
        }
        Ok(true)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&path);
    }
    result
}

// ---------------------------------------------------------------- import

#[derive(Debug, Clone, PartialEq)]
pub struct Incoming {
    /// Folder below the target folder, "/"-separated; "" for none.
    pub dir: String,
    pub name: String,
    pub source: PathBuf,
}

/// List the files behind dropped or picked paths. A folder comes in as a
/// folder of its own, unless `contents_only`.
pub fn collect(paths: &[PathBuf], contents_only: bool) -> (Vec<Incoming>, Vec<String>) {
    fn walk(dir: &Path, inner: &str, depth: u32, out: &mut Vec<Incoming>, errors: &mut Vec<String>) {
        let list = match std::fs::read_dir(dir) {
            Ok(l) => l,
            Err(e) => return errors.push(format!("{}: {e}", dir.display())),
        };
        let mut entries: Vec<_> = list.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            // Links aren't followed, so a loop can't trap us.
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if kind.is_dir() && depth < 64 {
                let sub = if inner.is_empty() { name } else { format!("{inner}/{name}") };
                walk(&e.path(), &sub, depth + 1, out, errors);
            } else if kind.is_file() {
                out.push(Incoming { dir: inner.into(), name, source: e.path() });
            }
        }
    }
    let (mut out, mut errors) = (vec![], vec![]);
    for p in paths {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if p.is_dir() {
            walk(p, if contents_only { "" } else { &name }, 0, &mut out, &mut errors);
        } else {
            out.push(Incoming { dir: String::new(), name, source: p.clone() });
        }
    }
    (out, errors)
}

/// Imports beyond this total wait in a temporary file, not in memory.
const SPOOL_ABOVE: u64 = 256 << 20;

/// Read and encode files, in parallel. The originals aren't needed afterwards.
pub fn load(
    files: Vec<Incoming>,
    compress: Compress,
    cancel: &AtomicBool,
    done: &AtomicU64,
) -> Result<(Vec<(Incoming, Block)>, Vec<String>)> {
    let total: u64 = files.iter().filter_map(|f| f.source.metadata().ok()).map(|m| m.len()).sum();
    let spool = if total > SPOOL_ABOVE { Some(Shared::new(Spool::new()?)) } else { None };
    let one = |f: Incoming| -> Result<(Incoming, Block)> {
        if cancel.load(Ordering::Relaxed) {
            return Err(ArcError::Cancelled);
        }
        let name = |e: String| ArcError::Invalid(format!("{}: {e}", f.source.display()));
        let size = f.source.metadata().map_err(|e| name(e.to_string()))?.len();
        if size > u32::MAX as u64 {
            return Err(name("files of 4 GB and more don't fit in an .arc".into()));
        }
        let raw = std::fs::read(&f.source).map_err(|e| name(e.to_string()))?;
        let block = encode_block(&raw, compress.applies(&f.name))?;
        let block = match &spool {
            Some(s) => s.add(&block)?,
            None => block.into(),
        };
        done.fetch_add(1, Ordering::Relaxed);
        Ok((f, block))
    };
    let work = || files.into_par_iter().map(one).collect::<Vec<_>>();
    let results = match rayon::ThreadPoolBuilder::new().num_threads(4).build() {
        Ok(pool) => pool.install(work),
        Err(e) => return Err(ArcError::Invalid(e.to_string())),
    };
    let (mut good, mut errors) = (vec![], vec![]);
    for r in results {
        match r {
            Ok(x) => good.push(x),
            Err(ArcError::Cancelled) => return Err(ArcError::Cancelled),
            Err(e) => errors.push(e.to_string()),
        }
    }
    Ok((good, errors))
}

/// Every `.arc` file below a folder. Linked folders are followed (a game may have
/// been moved to another drive), but no folder is visited twice.
pub fn find_arcs(root: &Path, cancel: &AtomicBool, found: &AtomicU64) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    let mut seen = HashSet::new();
    while let Some(dir) = stack.pop() {
        if !dir.canonicalize().is_ok_and(|d| seen.insert(d)) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let p = e.path();
            if kind.is_dir() || kind.is_symlink() && p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("arc")) {
                found.fetch_add(1, Ordering::Relaxed);
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder() {
        assert_eq!(safe_name(".."), "_");
        assert_eq!(safe_name("a/..\\b:c"), "a_.._b_c");
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("com1"), "_com1");
        assert_eq!(safe_name("comet.tex"), "comet.tex");
        assert_eq!(safe_name("name. "), "name");
        assert_eq!(numbered("a.tex", 2), "a_2.tex");
    }

    #[test]
    fn automatic_compression() {
        for (n, want) in [("a.txt", true), ("a.ks", true), ("a.menu", true), ("a.OGG", false), ("a.png", false), ("a.tex", false)] {
            assert_eq!(Compress::Auto.applies(n), want, "{n}");
        }
    }
}
