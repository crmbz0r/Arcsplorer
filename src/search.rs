//! The search index and the query language of the search bar.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc as Shared, Mutex, OnceLock};

use memchr::memmem::Finder;
use rayon::prelude::*;

use crate::arc::{Archive, ext_of};
use crate::preview::decode_text;

/// All paths of one archive as a single lowercase text, one per line, sorted
/// by path. Searching it is one linear scan.
pub struct ArcIndex {
    text: String,
    /// Start of every line, plus the end of the text.
    starts: Vec<u32>,
    /// Start of the file name in every line.
    names: Vec<u32>,
    files: Vec<u32>,
}

impl ArcIndex {
    pub fn new(a: &Archive) -> Self {
        let mut dirs = vec![String::new(); a.dirs.len()];
        // Parents always come before their children.
        for (i, d) in a.dirs.iter().enumerate().skip(1) {
            if d.alive {
                dirs[i] = format!("{}{}/", dirs[d.parent as usize], d.name).to_lowercase();
            }
        }
        let mut list: Vec<(u32, String)> = a
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.alive)
            .map(|(i, f)| (i as u32, f.name.to_lowercase()))
            .collect();
        let dir = |i: u32| &*dirs[a.files[i as usize].parent as usize];
        list.sort_unstable_by(|x, y| (dir(x.0), &x.1).cmp(&(dir(y.0), &y.1)));

        let mut ix = Self { text: String::new(), starts: vec![], names: vec![], files: vec![] };
        for (i, name) in &list {
            ix.starts.push(ix.text.len() as u32);
            ix.text.push_str(dir(*i));
            ix.names.push(ix.text.len() as u32);
            ix.text.push_str(name);
            ix.text.push('\n');
            ix.files.push(*i);
        }
        ix.starts.push(ix.text.len() as u32);
        ix
    }
    pub fn len(&self) -> usize {
        self.files.len()
    }
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
    fn path(&self, i: usize) -> &str {
        &self.text[self.starts[i] as usize..self.starts[i + 1] as usize - 1]
    }
    fn name(&self, i: usize) -> &str {
        &self.text[self.names[i] as usize..self.starts[i + 1] as usize - 1]
    }
}

/// An open archive together with its index. Cheap to clone.
#[derive(Clone)]
pub struct Opened {
    pub arc: Shared<Archive>,
    pub index: Shared<ArcIndex>,
}

impl Opened {
    pub fn new(arc: Archive) -> Self {
        let index = Shared::new(ArcIndex::new(&arc));
        Self { arc: Shared::new(arc), index }
    }
}

/// Find a file by its exact name, in `first` if possible, else in any archive.
pub fn find_by_name(open: &[Opened], first: u32, name: &str) -> Option<Row> {
    let line = format!("{}\n", name.to_lowercase());
    let finder = Finder::new(line.as_bytes());
    let look = |o: &Opened| {
        let ix = &*o.index;
        let mut hits = finder.find_iter(ix.text.as_bytes());
        let at = hits.find_map(|h| ix.names.binary_search(&(h as u32)).ok())?;
        Some(Row { arc: o.arc.uid, file: ix.files[at] })
    };
    let near = open.iter().find(|o| o.arc.uid == first).and_then(look);
    near.or_else(|| open.par_iter().find_map_first(look))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Scope {
    All,
    Archive(u32),
    Dir(u32, u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Column {
    Name,
    Path,
    Ext,
    Size,
    Packed,
    Ratio,
    Archive,
}

/// One line of the file list: archive uid and file index.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Row {
    pub arc: u32,
    pub file: u32,
}

#[derive(Debug, Clone, PartialEq)]
enum Test {
    Any(String),
    Name(String),
    Dir(String),
    Arc(String),
    Ext(Vec<String>),
    Larger(u64),
    Smaller(u64),
    /// Made for the new body (CRC / GP003).
    Crc,
    /// Format version of the file, from - to.
    Version(u16, u16),
    /// Inside the text of scripts and other text files.
    Text(String),
    /// In what a menu or preset holds.
    Inside(Inside, String),
    /// At least one of these.
    Either(Vec<Test>),
}

/// What is read from inside menus and presets.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Inside {
    Text,
    /// The item name of a menu.
    Item,
    /// The description of a menu.
    Desc,
    /// Every file a menu names in its commands.
    Uses,
    /// The menus a preset puts on.
    Wears,
}

impl Inside {
    fn ext(self) -> &'static [&'static str] {
        match self {
            Inside::Text => &TEXT_EXTS,
            Inside::Item | Inside::Desc | Inside::Uses => &["menu"],
            Inside::Wears => &["preset"],
        }
    }
    /// The lowercase text of this part, None if the file has none.
    fn read(self, b: &[u8]) -> Option<String> {
        let text = match self {
            Inside::Text => decode_text(b, false)?.0,
            Inside::Item | Inside::Desc | Inside::Uses => {
                let m = crate::menu::parse_menu(b)?;
                match self {
                    Inside::Item => m.name,
                    Inside::Desc => m.description.replace(crate::menu::BREAK, "\n"),
                    _ => m.commands.iter().flat_map(|c| c.iter().skip(1)).cloned().collect::<Vec<_>>().join("\n"),
                }
            }
            Inside::Wears => match crate::preset::parse_preset(b) {
                Some(p) => p.parts.iter().filter(|p| p.is_item()).map(|p| p.file.clone()).collect::<Vec<_>>().join("\n"),
                None => {
                    let k = crate::kces::parse(b)?;
                    let files = k.parts.iter().flat_map(|p| std::iter::once(&p.file).chain(&p.more));
                    files.filter(|f| !f.is_empty()).cloned().collect::<Vec<_>>().join("\n")
                }
            },
        };
        Some(text.to_lowercase())
    }
}

/// Where the words of the search bar are looked for, switched on by its buttons.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Name,
    /// Folder and name.
    Path,
    Arc,
    Text,
    /// Item name of a menu.
    Item,
    Desc,
    Uses,
    Wears,
}

impl Field {
    fn test(self, word: &str) -> Test {
        match self {
            Field::Name => Test::Name(word.into()),
            Field::Path => Test::Any(word.replace('\\', "/")),
            Field::Arc => Test::Arc(word.into()),
            Field::Text => Test::Text(word.into()),
            Field::Item => Test::Inside(Inside::Item, word.into()),
            Field::Desc => Test::Inside(Inside::Desc, word.into()),
            Field::Uses => Test::Inside(Inside::Uses, word.into()),
            Field::Wears => Test::Inside(Inside::Wears, word.into()),
        }
    }
}

/// `ext:tex` and the like: Some(None) while the value is still being typed,
/// None for a plain word.
fn special(word: &str) -> Option<Option<Test>> {
    let (key, v) = word.split_once(':')?;
    Some(match (key, v) {
        ("ext" | "name" | "path" | "arc" | "size" | "is" | "ver" | "text", "") => None,
        ("is", "crc" | "gp03" | "gp003") => Some(Test::Crc),
        ("ver", v) => parse_version(v),
        ("ext", v) => Some(Test::Ext(
            v.split(',').map(|e| e.trim_start_matches('.').to_owned()).filter(|e| !e.is_empty()).collect(),
        )),
        ("name", v) => Some(Test::Name(v.into())),
        ("path", v) => Some(Test::Dir(v.replace('\\', "/"))),
        ("arc", v) => Some(Test::Arc(v.into())),
        ("size", v) => parse_size(v),
        ("text", v) => Some(Test::Text(v.into())),
        _ => return None,
    })
}

/// A leading `-` means "leave out".
fn negated(word: &str) -> (&str, bool) {
    match word.strip_prefix('-') {
        Some(w) if !w.is_empty() => (w, true),
        _ => (word, false),
    }
}

/// Files whose contents `text:` searches.
const TEXT_EXTS: [&str; 7] = ["ks", "txt", "csv", "tsv", "json", "xml", "ini"];
/// Larger files are left out of `text:`.
const TEXT_MAX: u64 = 64 << 20;
/// How much decoded text is kept between searches.
const CACHE_LIMIT: usize = 1 << 30;

#[derive(Default)]
struct TextCache {
    /// By archive uid, file, packed size and part; None where there is no such text.
    map: HashMap<(u32, u32, u64, Inside), Option<Shared<str>>>,
    bytes: usize,
}

static TEXTS: OnceLock<Mutex<TextCache>> = OnceLock::new();

/// The lowercase text of a file, or of a part of a menu or preset, read once and then kept.
fn file_text(a: &Archive, file: u32, part: Inside) -> Option<Shared<str>> {
    let key = (a.uid, file, a.files[file as usize].packed(), part);
    let cache = TEXTS.get_or_init(Default::default);
    if let Some(t) = cache.lock().ok()?.map.get(&key) {
        return t.clone();
    }
    let text = a.read_file(file, TEXT_MAX).ok().and_then(|(_, b)| part.read(&b)).map(Shared::<str>::from);
    let mut c = cache.lock().ok()?;
    let len = text.as_ref().map_or(0, |t| t.len());
    if c.bytes + len <= CACHE_LIMIT {
        c.bytes += len;
        c.map.insert(key, text.clone());
    }
    text
}

/// How files for the new body are marked, anywhere in the path or archive name.
const CRC_MARKS: [&str; 4] = ["crc_", "crx_", "gp03", "gp003"];
/// Menus, models and materials of the new body have a later format than this.
const OLD_FORMAT: u16 = 2100;

/// A parsed query: every term has to match, `-term` must not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    terms: Vec<(Test, bool)>,
}

impl Query {
    /// `chips` are the extensions switched on below the search bar.
    pub fn parse(input: &str, chips: &[&str]) -> Self {
        Self::parse_with(input, chips, &[], false).0
    }

    /// With the buttons of the search bar: plain words are looked for in `fields`
    /// (in any of them), or, when the input is split with `|`, part by part in one
    /// field each, in the order of the buttons. `exact` keeps every part whole,
    /// spaces and all. Also says what doesn't fit, such as too many parts.
    pub fn parse_with(input: &str, chips: &[&str], fields: &[Field], exact: bool) -> (Self, Option<String>) {
        let lower = input.to_lowercase();
        let parts: Vec<&str> = if fields.len() > 1 && lower.contains('|') {
            lower.split('|').map(str::trim).collect()
        } else {
            vec![lower.trim()]
        };
        let split = parts.len() > 1;
        let problem = (split && parts.len() != fields.len()).then(|| {
            format!("{} parts for {} buttons: every button that is on takes one part, from left to right", parts.len(), fields.len())
        });
        let mut terms = vec![];
        for (k, part) in parts.iter().enumerate() {
            let targets: Vec<Field> = match (fields.is_empty(), split) {
                (true, _) => vec![Field::Path],
                (false, true) => match fields.get(k) {
                    Some(f) => vec![*f],
                    None => continue,
                },
                (false, false) => fields.to_vec(),
            };
            let words = if exact { vec![(*part).to_owned()] } else { split_words(part) };
            for word in &words {
                let (word, not) = negated(word.trim());
                if word.is_empty() {
                    continue;
                }
                let test = match (exact, special(word)) {
                    // Still typing the value: don't filter yet.
                    (false, Some(None)) => continue,
                    (false, Some(Some(t))) => t,
                    _ => {
                        let mut v: Vec<Test> = targets.iter().map(|f| f.test(word)).collect();
                        if v.len() == 1 { v.remove(0) } else { Test::Either(v) }
                    }
                };
                terms.push((test, not));
            }
        }
        if !chips.is_empty() {
            terms.push((Test::Ext(chips.iter().map(|c| c.to_string()).collect()), false));
        }
        (Self { terms }, problem)
    }

    /// What is looked for inside files, to mark it in the preview.
    pub fn text_words(&self) -> Vec<String> {
        fn collect(t: &Test, out: &mut Vec<String>) {
            match t {
                Test::Text(s) if !s.is_empty() => out.push(s.clone()),
                Test::Either(v) => v.iter().for_each(|t| collect(t, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        self.terms.iter().filter(|(_, not)| !not).for_each(|(t, _)| collect(t, &mut out));
        out
    }

    /// Does it read inside files?
    pub fn reads_text(&self) -> bool {
        fn text(t: &Test) -> bool {
            match t {
                Test::Text(_) | Test::Inside(..) => true,
                Test::Either(v) => v.iter().any(text),
                _ => false,
            }
        }
        self.terms.iter().any(|(t, _)| text(t))
    }

    /// Only what is made for the new body.
    pub fn crc_only(mut self) -> Self {
        self.terms.push((Test::Crc, false));
        self
    }
    /// Does the result depend on what is read from the files in the background?
    pub fn needs_contents(&self) -> bool {
        let deep = |t: &Test| matches!(t, Test::Larger(_) | Test::Smaller(_) | Test::Crc | Test::Version(..));
        self.terms.iter().any(|(t, _)| deep(t))
    }

    fn run_one(&self, o: &Opened, scope: Scope, out: &mut Vec<(u32, u32)>, at: u32) {
        let (a, ix) = (&*o.arc, &*o.index);
        let prefix = match scope {
            Scope::Archive(u) | Scope::Dir(u, _) if u != a.uid => return,
            Scope::Dir(_, d) if d != 0 => a.dir_path(d).to_lowercase() + "/",
            _ => String::new(),
        };
        let title = a.title.to_lowercase();
        if self.terms.iter().any(|(t, not)| matches!(t, Test::Arc(s) if title.contains(&**s) == *not)) {
            return;
        }
        // The longest plain word drives the scan; the rest is checked per hit.
        let driver = self
            .terms
            .iter()
            .enumerate()
            .filter_map(|(i, (t, not))| match t {
                Test::Any(s) if !not => Some((i, s)),
                _ => None,
            })
            .max_by_key(|(_, s)| s.len());
        let mut rest: Vec<(Check<'_>, bool)> = self
            .terms
            .iter()
            .enumerate()
            .filter(|(i, (t, _))| driver.is_none_or(|d| d.0 != *i) && !matches!(t, Test::Arc(_)))
            .map(|(_, (t, not))| (Check::new(t, &title), *not))
            .collect();
        // Reading contents is the slow part: only for what passes the rest.
        rest.sort_by_key(|(c, _)| matches!(c, Check::Inside(..) | Check::Either(_)));
        let fits = |i: usize| {
            (prefix.is_empty() || ix.path(i).starts_with(&prefix))
                && rest.iter().all(|(c, not)| c.matches(a, ix, i) != *not)
        };
        match driver {
            None => out.extend((0..ix.len()).filter(|i| fits(*i)).map(|i| (at, i as u32))),
            Some((_, word)) => {
                let finder = Finder::new(word.as_bytes());
                let text = ix.text.as_bytes();
                let (mut pos, mut line) = (0usize, 0usize);
                while let Some(hit) = finder.find(&text[pos..]) {
                    let hit = pos + hit;
                    // Gallop to the line that holds the hit.
                    let mut step = 1;
                    while line + step < ix.len() && ix.starts[line + step] as usize <= hit {
                        line += step;
                        step *= 2;
                    }
                    let end = (line + step).min(ix.len());
                    line += ix.starts[line + 1..=end].partition_point(|s| *s as usize <= hit);
                    if fits(line) {
                        out.push((at, line as u32));
                    }
                    pos = ix.starts[line + 1] as usize;
                    line += 1;
                    if line >= ix.len() {
                        break;
                    }
                }
            }
        }
    }

    /// Search all archives in parallel. Rows come in archive order, then by path.
    pub fn run(&self, open: &[Opened], scope: Scope, sort: Option<(Column, bool)>) -> Vec<Row> {
        let parts: Vec<Vec<(u32, u32)>> = open
            .par_iter()
            .enumerate()
            .map(|(at, o)| {
                let mut v = vec![];
                self.run_one(o, scope, &mut v, at as u32);
                v
            })
            .collect();
        let mut hits = Vec::with_capacity(parts.iter().map(Vec::len).sum());
        parts.into_iter().for_each(|p| hits.extend(p));
        if let Some((col, up)) = sort {
            sort_hits(&mut hits, open, col, up);
        }
        hits.into_par_iter()
            .map(|(a, i)| {
                let o = &open[a as usize];
                Row { arc: o.arc.uid, file: o.index.files[i as usize] }
            })
            .collect()
    }
}

/// A test with its substring search prepared.
enum Check<'q> {
    Any(Finder<'q>),
    Name(Finder<'q>),
    Dir(Finder<'q>),
    Ext(&'q [String]),
    Larger(u64),
    Smaller(u64),
    /// True inside when the whole archive is marked.
    Crc(bool, Vec<Finder<'static>>),
    Version(u16, u16),
    Inside(Inside, Finder<'q>),
    Either(Vec<Check<'q>>),
    Const(bool),
}

impl<'q> Check<'q> {
    fn new(t: &'q Test, title: &str) -> Self {
        match t {
            Test::Any(s) => Self::Any(Finder::new(s.as_bytes())),
            Test::Name(s) => Self::Name(Finder::new(s.as_bytes())),
            Test::Dir(s) => Self::Dir(Finder::new(s.as_bytes())),
            Test::Ext(v) => Self::Ext(v),
            Test::Larger(n) => Self::Larger(*n),
            Test::Smaller(n) => Self::Smaller(*n),
            Test::Crc => Self::Crc(
                CRC_MARKS.iter().any(|m| title.contains(m)),
                CRC_MARKS.iter().map(|m| Finder::new(*m)).collect(),
            ),
            Test::Version(a, b) => Self::Version(*a, *b),
            Test::Text(s) => Self::Inside(Inside::Text, Finder::new(s.as_bytes())),
            Test::Inside(p, s) => Self::Inside(*p, Finder::new(s.as_bytes())),
            Test::Either(v) => Self::Either(v.iter().map(|t| Self::new(t, title)).collect()),
            // Only reached inside Either: on their own, archives are sorted out before.
            Test::Arc(s) => Self::Const(title.contains(&**s)),
        }
    }
    fn matches(&self, a: &Archive, ix: &ArcIndex, i: usize) -> bool {
        let size = || raw_size(a, ix.files[i]);
        match self {
            Self::Any(f) => f.find(ix.path(i).as_bytes()).is_some(),
            Self::Name(f) => f.find(ix.name(i).as_bytes()).is_some(),
            Self::Dir(f) => {
                f.find(&ix.text.as_bytes()[ix.starts[i] as usize..ix.names[i] as usize]).is_some()
            }
            Self::Ext(v) => v.iter().any(|e| e == ext_of(ix.name(i))),
            Self::Larger(n) => size() > *n,
            Self::Smaller(n) => size() < *n,
            Self::Crc(all, marks) => {
                let path = ix.path(i).as_bytes();
                *all || a.files[ix.files[i] as usize].format > OLD_FORMAT
                    || marks.iter().any(|m| m.find(path).is_some())
            }
            Self::Version(from, to) => (*from..=*to).contains(&a.files[ix.files[i] as usize].format),
            Self::Inside(p, f) => {
                p.ext().contains(&ext_of(ix.name(i)))
                    && file_text(a, ix.files[i], *p).is_some_and(|t| f.find(t.as_bytes()).is_some())
            }
            Self::Either(v) => v.iter().any(|c| c.matches(a, ix, i)),
            Self::Const(b) => *b,
        }
    }
}

/// Unpacked size, or the packed size as long as the real one isn't known.
fn raw_size(a: &Archive, file: u32) -> u64 {
    let f = &a.files[file as usize];
    f.info.map_or_else(|| f.packed(), |i| i.raw as u64)
}

/// Packed size as a part of the real size (1.0 = not compressed).
pub fn ratio(a: &Archive, file: u32) -> Option<f64> {
    let i = a.files[file as usize].info?;
    (i.raw > 0).then(|| i.stored as f64 / i.raw as f64)
}

fn sort_hits(hits: &mut [(u32, u32)], open: &[Opened], col: Column, up: bool) {
    let get = |h: &(u32, u32)| (&open[h.0 as usize], h.1 as usize);
    let dir = |o: Ordering| if up { o } else { o.reverse() };
    // Stable sorts: equal rows stay in archive and path order.
    match col {
        Column::Name => hits.par_sort_by(|x, y| {
            let ((a, i), (b, j)) = (get(x), get(y));
            dir(a.index.name(i).cmp(b.index.name(j)))
        }),
        Column::Path => hits.par_sort_by(|x, y| {
            let ((a, i), (b, j)) = (get(x), get(y));
            dir(a.index.path(i).cmp(b.index.path(j)))
        }),
        Column::Ext => hits.par_sort_by(|x, y| {
            let ((a, i), (b, j)) = (get(x), get(y));
            dir(ext_of(a.index.name(i)).cmp(ext_of(b.index.name(j))))
        }),
        Column::Archive => hits.par_sort_by(|x, y| {
            dir(get(x).0.arc.title.to_lowercase().cmp(&get(y).0.arc.title.to_lowercase()))
        }),
        Column::Size | Column::Packed | Column::Ratio => {
            let key = |h: &(u32, u32)| {
                let (o, i) = get(h);
                let file = o.index.files[i];
                match col {
                    Column::Size => raw_size(&o.arc, file) as f64,
                    Column::Packed => o.arc.files[file as usize].packed() as f64,
                    _ => ratio(&o.arc, file).unwrap_or(f64::MAX),
                }
            };
            hits.par_sort_by(|x, y| dir(key(x).total_cmp(&key(y))));
        }
    }
}

/// Find many files by name in one pass. The names must be lowercase.
pub fn find_names(open: &[Opened], names: &std::collections::HashSet<String>) -> Vec<(String, Row)> {
    let look = |o: &Opened| -> Vec<(String, Row)> {
        let files = o.arc.files.iter().enumerate().filter(|(_, f)| f.alive);
        files
            .filter_map(|(i, f)| {
                let ext = f.ext();
                if !["menu", "mod", "kcmenu"].iter().any(|e| ext.eq_ignore_ascii_case(e)) {
                    return None;
                }
                let name = f.name.to_lowercase();
                names.contains(&name).then_some((name, Row { arc: o.arc.uid, file: i as u32 }))
            })
            .collect()
    };
    open.par_iter().flat_map_iter(look).collect()
}

/// The words of a query without any special ones; None if there are such.
pub fn plain_words(s: &str) -> Option<Vec<String>> {
    let words = split_words(&s.to_lowercase());
    let special = |w: &String| w.starts_with('-') || w.contains(':');
    (!words.is_empty() && !words.iter().any(special)).then_some(words)
}

/// Split at spaces; "quoted parts" stay together.
fn split_words(s: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted) = (vec![], String::new(), false);
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => out.push(std::mem::take(&mut word)),
            c => word.push(c),
        }
    }
    out.push(word);
    out.retain(|w| !w.is_empty());
    out
}

/// "2104", ">2100" or "<2001". Files without a known version never match.
fn parse_version(v: &str) -> Option<Test> {
    let n = |s: &str| s.parse::<u16>().ok();
    Some(match v.as_bytes().first()? {
        b'>' => Test::Version(n(&v[1..])?.saturating_add(1), u16::MAX),
        b'<' => Test::Version(1, n(&v[1..])?.saturating_sub(1)),
        _ => Test::Version(n(v)?.max(1), n(v)?),
    })
}

fn parse_size(v: &str) -> Option<Test> {
    let (less, v) = match v.strip_prefix('<') {
        Some(v) => (true, v),
        None => (false, v.trim_start_matches('>')),
    };
    let v = v.trim_end_matches('b');
    let (num, unit) = match v.char_indices().last()? {
        (i, 'k') => (&v[..i], 1u64 << 10),
        (i, 'm') => (&v[..i], 1 << 20),
        (i, 'g') => (&v[..i], 1 << 30),
        _ => (v, 1),
    };
    let n = (num.parse::<f64>().ok().filter(|n| *n >= 0.0)? * unit as f64) as u64;
    Some(if less { Test::Smaller(n) } else { Test::Larger(n) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arc::{Block, encode_block};

    fn sample() -> Vec<Opened> {
        let mut out = vec![];
        for (uid, title, files) in [
            (1, "parts.arc", &["tex/body001.tex", "tex/face.tex", "menu/body001.menu", "readme"][..]),
            (2, "voice.arc", &["v/body.ogg", "v/基本.ks"][..]),
        ] {
            let mut a = Archive::new_empty(uid, title);
            for (n, f) in files.iter().enumerate() {
                let (d, name) = f.rsplit_once('/').unwrap_or(("", f));
                let d = a.ensure_dir(0, d).unwrap();
                let data = vec![b'x'; (n + 1) * 1000];
                a.put_file(d, name, Block::from(encode_block(&data, false).unwrap())).unwrap();
            }
            out.push(Opened::new(a));
        }
        out
    }
    fn find(q: &str, chips: &[&str], scope: Scope) -> Vec<String> {
        let open = sample();
        let rows = Query::parse(q, chips).run(&open, scope, None);
        rows.iter().map(|r| open[r.arc as usize - 1].arc.file_path(r.file)).collect()
    }

    #[test]
    fn queries() {
        let all = Scope::All;
        assert_eq!(find("", &[], all).len(), 6);
        assert_eq!(find("BODY", &[], all), ["menu/body001.menu", "tex/body001.tex", "v/body.ogg"]);
        assert_eq!(find("ext:tex body", &[], all), ["tex/body001.tex"]);
        assert_eq!(find("ext:.tex,ogg", &[], all).len(), 3);
        assert_eq!(find("body", &["menu", "ogg"], all), ["menu/body001.menu", "v/body.ogg"]);
        assert_eq!(find("body -ext:tex", &[], all).len(), 2);
        assert_eq!(find("arc:voice", &[], all).len(), 2);
        assert_eq!(find("-arc:voice -tex", &[], all), ["readme", "menu/body001.menu"]);
        assert_eq!(find("path:menu", &[], all), ["menu/body001.menu"]);
        assert_eq!(find("tex\\face", &[], all), ["tex/face.tex"]);
        assert_eq!(find("size:>2k", &[], all), ["readme", "menu/body001.menu"]);
        assert_eq!(find("基本", &[], all), ["v/基本.ks"]);
        assert_eq!(find("\"no such\"", &[], all).len(), 0);
        assert_eq!(find("ext:", &[], all).len(), 6);
        assert_eq!(find("body", &[], Scope::Archive(2)), ["v/body.ogg"]);
        assert_eq!(find("body", &[], Scope::Dir(1, 1)), ["tex/body001.tex"]);
    }

    #[test]
    fn new_body() {
        let model = |v: i32| {
            let mut b = b"\x0aCM3D2_MESH".to_vec();
            b.extend(v.to_le_bytes());
            Block::from(encode_block(&b.repeat(9), true).unwrap())
        };
        let mut a = Archive::new_empty(1, "parts.arc");
        for (name, v) in [("old.model", 2001), ("crc_a.model", 2104), ("unmarked.model", 2102), ("crx_b.model", 0)] {
            a.put_file(0, name, model(v)).unwrap();
        }
        let mut b = Archive::new_empty(2, "parts_gp003d.arc");
        b.put_file(0, "dress.model", model(2001)).unwrap();
        let open = [Opened::new(a), Opened::new(b)];
        let find = |q: Query| -> Vec<String> {
            let rows = q.run(&open, Scope::All, None);
            rows.iter().map(|r| open[r.arc as usize - 1].arc.file_path(r.file)).collect()
        };
        let all = ["crc_a.model", "crx_b.model", "unmarked.model", "dress.model"];
        assert_eq!(find(Query::parse("is:crc", &[])), all);
        assert_eq!(find(Query::parse("", &["model"]).crc_only()), all);
        assert_eq!(find(Query::parse("-is:crc", &[])), ["old.model"]);
        assert_eq!(find(Query::parse("ver:>2102", &[])), ["crc_a.model"]);
        assert_eq!(find(Query::parse("ver:<2102", &[])), ["old.model", "dress.model"]);
        assert_eq!(find(Query::parse("ver:2102", &[])), ["unmarked.model"]);
    }

    #[test]
    fn text_inside() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("*top\r\n灯りを、ひとつ落とす。\r\n");
        let mut a = Archive::new_empty(90, "script.arc");
        for (name, data) in [
            ("a.ks", sjis.to_vec()),
            ("b.ks", "@talk\r\nI Turn Off One Light.\r\n".as_bytes().to_vec()),
            ("c.txt", b"nothing here".to_vec()),
            ("d.tex", "ひとつ落とす".as_bytes().to_vec()),
        ] {
            a.put_file(0, name, Block::from(encode_block(&data, true).unwrap())).unwrap();
        }
        let open = [Opened::new(a)];
        let find = |q: &str| -> Vec<String> {
            let rows = Query::parse(q, &[]).run(&open, Scope::All, None);
            rows.iter().map(|r| open[0].arc.file_path(r.file)).collect()
        };
        assert_eq!(find("text:ひとつ落とす"), ["a.ks"]);
        assert_eq!(find("text:\"turn off one light\""), ["b.ks"]);
        assert_eq!(find("text:light name:a"), Vec::<String>::new());
        assert_eq!(find("-text:light ext:ks"), ["a.ks"]);
        assert_eq!(find("text:"), ["a.ks", "b.ks", "c.txt", "d.tex"]);
    }

    #[test]
    fn buttons() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("*L72|\r\n@talk\r\n灯りを、ひとつ落とす。\r\n");
        let mut a = Archive::new_empty(91, "script.arc");
        for (name, data) in [
            ("c3_rs_unlock.ks", sjis.to_vec()),
            ("d3_rs_unlock.ks", sjis.to_vec()),
            ("light.ks", b"I turn off one light.".to_vec()),
            ("off.txt", b"turn one light off".to_vec()),
        ] {
            a.put_file(0, name, Block::from(encode_block(&data, true).unwrap())).unwrap();
        }
        let open = [Opened::new(a)];
        let find = |q: &str, fields: &[Field], exact: bool| -> (Vec<String>, bool) {
            let (q, problem) = Query::parse_with(q, &[], fields, exact);
            let rows = q.run(&open, Scope::All, None);
            (rows.iter().map(|r| open[0].arc.file_path(r.file)).collect(), problem.is_some())
        };
        use Field::*;
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // One button takes it all.
        assert_eq!(find("ひとつ落とす", &[Text], false).0, s(&["c3_rs_unlock.ks", "d3_rs_unlock.ks"]));
        // Several: in any of them.
        assert_eq!(find("light", &[Name, Text], false).0, s(&["light.ks", "off.txt"]));
        // Parts with |, one per button from left to right.
        assert_eq!(find("c3_rs | 灯りを、ひとつ", &[Path, Text], false), (s(&["c3_rs_unlock.ks"]), false));
        assert_eq!(find("-c3_rs | 灯りを", &[Path, Text], false).0, s(&["d3_rs_unlock.ks"]));
        assert_eq!(find("unlock | -灯り", &[Name, Text], false).0, Vec::<String>::new());
        assert!(find("a | b | c", &[Path, Text], false).1);
        // Exact keeps the spaces.
        assert_eq!(find("turn off one light", &[Text], false).0, s(&["light.ks", "off.txt"]));
        assert_eq!(find("turn off one light", &[Text], true).0, s(&["light.ks"]));
        // Typed filters still work next to the buttons.
        assert_eq!(find("light ext:txt", &[Text], false).0, s(&["off.txt"]));
        assert_eq!(find("script", &[Arc], false).0.len(), 4);
        // Without buttons nothing changes.
        assert_eq!(find("unlock", &[], false).0, s(&["c3_rs_unlock.ks", "d3_rs_unlock.ks"]));
    }

    #[test]
    fn menus_and_presets() {
        use crate::menu::{BREAK, Menu};
        let menu = |name: &str, desc: &str, model: &str| {
            let commands = vec![vec!["additem".into(), model.into(), "wear".into()], vec!["end".into()]];
            let m = Menu { version: 1000, path: "a".into(), name: name.into(), category: "wear".into(), description: desc.into(), commands };
            Block::from(encode_block(&m.to_bytes(), true).unwrap())
        };
        let mut a = Archive::new_empty(92, "parts.arc");
        a.put_file(0, "dress219_wear.menu", menu("ダンスアイドルトップス・黒", &format!("アイドルの{BREAK}トップス"), "Dress219_wear.model")).unwrap();
        a.put_file(0, "dress001_wear.menu", menu("Blue Dress", "plain", "dress001.model")).unwrap();
        let p = crate::preset::tests::sample(2000, "dress219_wear.menu");
        a.put_file(0, "secretary.preset", Block::from(encode_block(&p, false).unwrap())).unwrap();
        let p = crate::preset::tests::sample(2000, "other.menu");
        a.put_file(0, "other.preset", Block::from(encode_block(&p, false).unwrap())).unwrap();
        let open = [Opened::new(a)];
        let find = |q: &str, chips: &[&str], fields: &[Field]| -> Vec<String> {
            let rows = Query::parse_with(q, chips, fields, false).0.run(&open, Scope::All, None);
            rows.iter().map(|r| open[0].arc.file_path(r.file)).collect()
        };
        use Field::*;
        assert_eq!(find("ダンスアイドル", &["menu"], &[Item]), ["dress219_wear.menu"]);
        assert_eq!(find("blue", &["menu"], &[Item]), ["dress001_wear.menu"]);
        assert_eq!(find("トップス", &["menu"], &[Desc]), ["dress219_wear.menu"]);
        assert_eq!(find("dress219_wear.model", &["menu"], &[Uses]), ["dress219_wear.menu"]);
        assert_eq!(find("dress | -219", &["menu"], &[Name, Uses]), ["dress001_wear.menu"]);
        assert_eq!(find("dress219", &["preset"], &[Wears]), ["secretary.preset"]);
        assert_eq!(find("-dress219", &["preset"], &[Wears]), ["other.preset"]);
    }

    #[test]
    fn by_name() {
        let open = sample();
        let path = |r: Row| open[r.arc as usize - 1].arc.file_path(r.file);
        assert_eq!(find_by_name(&open, 2, "Face.tex").map(path).unwrap(), "tex/face.tex");
        assert!(find_by_name(&open, 1, "ace.tex").is_none());
    }

    #[test]
    fn sorting() {
        let open = sample();
        let names = |c, up| -> Vec<String> {
            let rows = Query::default().run(&open, Scope::All, Some((c, up)));
            rows.iter()
                .map(|r| open[r.arc as usize - 1].arc.files[r.file as usize].name.to_string())
                .collect()
        };
        assert_eq!(names(Column::Name, true)[0], "body.ogg");
        assert_eq!(names(Column::Size, false)[0], "readme");
        assert_eq!(names(Column::Ext, true)[0], "readme");
        assert_eq!(names(Column::Archive, false)[0], "body.ogg");
    }
}
