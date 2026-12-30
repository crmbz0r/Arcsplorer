//! Presets of CR EditSystem (KCES2) and CRC 3D 3.
//!
//! A container with a picture and the maid's data, packed as MessagePack with LZ4.
//! Worked out from the person's own crc3d3_save_tool; the code here is ours. Only the
//! changed fields are replaced, everything around them stays as it was.

use std::borrow::Cow;
use std::ops::Range;

use memchr::memmem;

use crate::tex::Reader;

const SIGNATURE: &[u8] = &[0xBB, 0xC3, 0xAA, 0x9A, 0xA6, 0x4D, 0xAD];
const FOOTER: &[u8] = &[0xED, 0xFB, 0xAA, 0x55];
const PART: &[u8] = b"\x0aGP03_MPROP";
/// Nothing in a preset comes near this; a damaged size must not eat the memory.
const MOST: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Part {
    pub name: String,
    pub kind: String,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub file: String,
    /// Colour variants, sub items and textures.
    pub more: Vec<String>,
    value_at: usize,
    /// The working copy of the value is the same.
    same: bool,
    /// First copy of the file's hash.
    hash_at: usize,
    /// Yes/no byte, file name and second copy of the hash.
    file_at: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Kces {
    pub picture: Option<Range<usize>>,
    pub parts: Vec<Part>,
}

pub fn is_kces(b: &[u8]) -> bool {
    b.starts_with(SIGNATURE)
}

// ------------------------------------------------------------ MessagePack

enum Value {
    Int(i64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Ext(i8, Vec<u8>),
    Other,
}

struct Pack<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Pack<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn num(&mut self, n: usize) -> Option<u64> {
        Some(self.take(n)?.iter().fold(0, |v, b| v << 8 | *b as u64))
    }
    fn signed(&mut self, n: usize) -> Option<i64> {
        let shift = 64 - 8 * n as u32;
        Some((self.num(n)? << shift) as i64 >> shift)
    }
    fn value(&mut self, depth: u32) -> Option<Value> {
        let t = self.num(1)? as u8;
        let len = |s: &mut Self, first: u8| s.num(1 << (t - first)).map(|n| n as usize);
        Some(match t {
            0..=0x7F => Value::Int(t as i64),
            0xE0..=0xFF => Value::Int(t as i8 as i64),
            0x80..=0x8F => self.map(t as usize & 15, depth)?,
            0x90..=0x9F => self.list(t as usize & 15, depth)?,
            0xA0..=0xBF => self.text(t as usize & 31)?,
            0xC4..=0xC6 => {
                let n = len(self, 0xC4)?;
                Value::Bytes(self.take(n)?.to_vec())
            }
            0xC7..=0xC9 => {
                let n = len(self, 0xC7)?;
                self.ext(n)?
            }
            0xCA | 0xCB => {
                self.take(if t == 0xCA { 4 } else { 8 })?;
                Value::Other
            }
            0xCC..=0xCF => Value::Int(self.num(1 << (t - 0xCC))? as i64),
            0xD0..=0xD3 => Value::Int(self.signed(1 << (t - 0xD0))?),
            0xD4..=0xD8 => self.ext(1 << (t - 0xD4))?,
            0xD9..=0xDB => {
                let n = len(self, 0xD9)?;
                self.text(n)?
            }
            0xDC | 0xDD => {
                let n = self.num(if t == 0xDC { 2 } else { 4 })? as usize;
                self.list(n, depth)?
            }
            0xDE | 0xDF => {
                let n = self.num(if t == 0xDE { 2 } else { 4 })? as usize;
                self.map(n, depth)?
            }
            0xC0..=0xC3 => Value::Other,
        })
    }
    fn text(&mut self, n: usize) -> Option<Value> {
        Some(Value::Text(String::from_utf8_lossy(self.take(n)?).into_owned()))
    }
    fn ext(&mut self, n: usize) -> Option<Value> {
        let kind = self.num(1)? as i8;
        Some(Value::Ext(kind, self.take(n)?.to_vec()))
    }
    fn list(&mut self, n: usize, depth: u32) -> Option<Value> {
        // Every entry takes a byte at least, so the count can be checked first.
        if depth > 40 || n > self.b.len() - self.p {
            return None;
        }
        (0..n).map(|_| self.value(depth + 1)).collect::<Option<_>>().map(Value::List)
    }
    fn map(&mut self, n: usize, depth: u32) -> Option<Value> {
        if depth > 40 || n > self.b.len() - self.p {
            return None;
        }
        for _ in 0..n * 2 {
            self.value(depth + 1)?;
        }
        Some(Value::Other)
    }
}

/// The bytes of a value, unpacked if it is compressed (types 98 and 99).
fn plain(b: &[u8]) -> Option<Cow<'_, [u8]>> {
    let v = Pack { b, p: 0 }.value(0)?;
    let block = |b: &[u8], n: i64| {
        let n = usize::try_from(n).ok().filter(|n| *n <= MOST)?;
        lz4_flex::block::decompress(b, n).ok().filter(|o| o.len() == n)
    };
    let int = |p: &mut Pack| match p.value(0)? {
        Value::Int(n) => Some(n),
        _ => None,
    };
    Some(Cow::Owned(match &v {
        Value::Ext(99, b) => {
            let mut p = Pack { b, p: 0 };
            let n = int(&mut p)?;
            block(&b[p.p..], n)?
        }
        Value::List(l) => match l.first() {
            Some(Value::Ext(98, sizes)) => {
                let mut p = Pack { b: sizes, p: 0 };
                let mut out = vec![];
                for part in &l[1..] {
                    let (n, Value::Bytes(part)) = (int(&mut p)?, part) else { return None };
                    out.extend(block(part, n)?);
                    if out.len() > MOST {
                        return None;
                    }
                }
                out
            }
            _ => return Some(Cow::Borrowed(b)),
        },
        _ => return Some(Cow::Borrowed(b)),
    }))
}

/// Every entry of the list or map at `at`: its key (the position, in a list) and
/// where its value lies.
fn entries(b: &[u8], at: usize) -> Option<Vec<(Value, Range<usize>)>> {
    let mut r = Pack { b, p: at };
    let t = r.num(1)? as usize;
    let (map, n) = match t {
        0x80..=0x8F => (true, t & 15),
        0x90..=0x9F => (false, t & 15),
        0xDC | 0xDD => (false, r.num(if t == 0xDC { 2 } else { 4 })? as usize),
        0xDE | 0xDF => (true, r.num(if t == 0xDE { 2 } else { 4 })? as usize),
        _ => return None,
    };
    if n > b.len() - r.p {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let key = if map { r.value(0)? } else { Value::Int(i as i64) };
        let start = r.p;
        r.value(0)?;
        out.push((key, start..r.p));
    }
    Some(out)
}

/// Objects are written as lists or as maps with numbers for keys.
fn field(b: &[u8], at: usize, i: i64) -> Option<Range<usize>> {
    entries(b, at)?.into_iter().find(|(k, _)| matches!(k, Value::Int(n) if *n == i)).map(|e| e.1)
}

fn put_number(out: &mut Vec<u8>, n: usize) {
    match n {
        0..=0x7F => out.push(n as u8),
        0x80..=0xFF => out.extend([0xCC, n as u8]),
        0x100..=0xFFFF => {
            out.push(0xCD);
            out.extend((n as u16).to_be_bytes());
        }
        _ => {
            out.push(0xCE);
            out.extend((n as u32).to_be_bytes());
        }
    }
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.push(0xC6);
    out.extend((b.len() as u32).to_be_bytes());
    out.extend(b);
}

/// Compress the way the game does: the sizes of all blocks, then the blocks.
fn pack(plain: &[u8]) -> Vec<u8> {
    // Few enough blocks for the short form of their sizes.
    let blocks: Vec<&[u8]> = plain.chunks((128 << 10).max(plain.len() / 40 + 1)).collect();
    let mut sizes = vec![];
    blocks.iter().for_each(|b| put_number(&mut sizes, b.len()));
    let mut out = vec![0xDC];
    out.extend((blocks.len() as u16 + 1).to_be_bytes());
    out.extend([0xC7, sizes.len() as u8, 98]);
    out.extend(sizes);
    blocks.iter().for_each(|b| put_bytes(&mut out, &lz4_flex::block::compress(b)));
    out
}

// -------------------------------------------------------------- container

struct Stored {
    name: String,
    at: Range<usize>,
    /// Where the index holds its position and its size.
    position: Range<usize>,
    size: Range<usize>,
}

struct Index {
    /// Place of the packed index in the container.
    at: Range<usize>,
    plain: Vec<u8>,
    files: Vec<Stored>,
}

fn index(b: &[u8]) -> Option<Index> {
    let at = match b.get(7)? {
        0xFF => {
            let end = b.strip_suffix(FOOTER)?.len().checked_sub(8)?;
            let n = i64::from_le_bytes(b[end..end + 8].try_into().ok()?);
            end.checked_sub(usize::try_from(n).ok()?)?..end
        }
        0x8E => {
            let end = b.len().checked_sub(4)?;
            let n = i32::from_le_bytes(b[end..].try_into().ok()?);
            end.checked_sub(usize::try_from(n).ok()?)?..end
        }
        _ => return None,
    };
    let plain = plain(&b[at.clone()])?.into_owned();
    let mut files = vec![];
    walk(&plain, 0, b.len(), 0, &mut files)?;
    Some(Index { at, plain, files })
}

fn walk(b: &[u8], dir: usize, size: usize, depth: u32, out: &mut Vec<Stored>) -> Option<()> {
    if depth > 40 {
        return None;
    }
    let list = |i| field(b, dir, i).and_then(|f| entries(b, f.start)).unwrap_or_default();
    for (_, d) in list(1) {
        walk(b, d.start, size, depth + 1, out)?;
    }
    for (name, f) in list(2) {
        let Value::Text(name) = name else { return None };
        let number = |r: &Range<usize>| match (Pack { b, p: r.start }).value(0)? {
            Value::Int(n) => usize::try_from(n).ok(),
            _ => None,
        };
        let (position, length) = (field(b, f.start, 0)?, field(b, f.start, 1)?);
        let at = number(&position)?;
        let at = at..at.checked_add(number(&length)?)?;
        if at.end > size {
            return None;
        }
        out.push(Stored { name, at, position, size: length });
    }
    Some(())
}

// ------------------------------------------------------------------ parts

const MAID: &str = "maiddata";

/// The unpacked maid data, and where the list of parts lies in it.
fn maid(b: &[u8], index: &Index) -> Option<(Vec<u8>, Range<usize>)> {
    let f = index.files.iter().find(|f| f.name.starts_with(MAID))?;
    let plain = plain(&b[f.at.clone()])?.into_owned();
    let at = field(&plain, 0, 1)?;
    Some((plain, at))
}

fn read(b: &[u8]) -> Option<(Kces, Vec<u8>)> {
    if !is_kces(b) {
        return None;
    }
    let index = index(b)?;
    let picture = index.files.iter().find(|f| f.name.starts_with("thumbnail")).map(|f| f.at.clone());
    let (plain, at) = maid(b, &index)?;
    let Value::Bytes(list) = (Pack { b: &plain, p: at.start }).value(0)? else { return None };
    Some((Kces { picture, parts: parts(&list)? }, list))
}

pub fn parse(b: &[u8]) -> Option<Kces> {
    read(b).map(|k| k.0)
}

/// Put a changed list of parts into the container.
fn replace(b: &[u8], list: &[u8]) -> Option<Vec<u8>> {
    let mut index = index(b)?;
    let (mut data, at) = maid(b, &index)?;
    let mut new = vec![];
    put_bytes(&mut new, list);
    data.splice(at, new);
    let data = pack(&data);
    let old = index.files.iter().find(|f| f.name.starts_with(MAID))?.at.clone();
    if old.end > index.at.start {
        return None;
    }
    // What lies behind the maid data moves along with its end.
    let moved = |p: usize| p - old.end + old.start + data.len();
    let mut numbers = vec![];
    for f in &index.files {
        if f.at == old {
            numbers.push((f.size.clone(), data.len()));
        } else if f.at.start >= old.end {
            numbers.push((f.position.clone(), moved(f.at.start)));
        } else if f.at.end > old.start {
            return None;
        }
    }
    numbers.sort_by_key(|n| std::cmp::Reverse(n.0.start));
    for (at, n) in numbers {
        let mut new = vec![];
        put_number(&mut new, n);
        index.plain.splice(at, new);
    }
    let packed = pack(&index.plain);
    let mut out = b[..old.start].to_vec();
    out.extend(&data);
    out.extend(&b[old.end..index.at.start]);
    out.extend(&packed);
    if b[7] == 0xFF {
        out.extend((packed.len() as i64).to_le_bytes());
        out.extend(FOOTER);
    } else {
        out.extend((packed.len() as i32).to_le_bytes());
    }
    Some(out)
}

/// The hash the game keeps next to a file name. Colours and other details saved for
/// an item carry it too; the game drops them once it no longer matches.
fn hash(name: &str) -> u64 {
    let step = |h: u64, b: u8| (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    if name.is_empty() { 0 } else { name.to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325, step) }
}

/// A preset that is being changed.
pub struct Editor {
    file: Vec<u8>,
    list: Vec<u8>,
    pub parts: Vec<Part>,
}

impl Editor {
    pub fn new(file: &[u8]) -> Option<Self> {
        let (k, list) = read(file)?;
        Some(Self { file: file.to_vec(), list, parts: k.parts })
    }
    pub fn set_value(&mut self, part: usize, v: i32) {
        let p = &mut self.parts[part];
        self.list[p.value_at..p.value_at + 4].copy_from_slice(&v.to_le_bytes());
        if p.same {
            self.list[p.value_at + 4..p.value_at + 8].copy_from_slice(&v.to_le_bytes());
        }
        p.value = v;
    }
    pub fn set_file(&mut self, part: usize, file: &str) -> Option<()> {
        let p = &self.parts[part];
        let hash = hash(file).to_le_bytes();
        let mut list = self.list.clone();
        list[p.hash_at..p.hash_at + 8].copy_from_slice(&hash);
        let mut new = vec![!file.is_empty() as u8];
        if !file.is_empty() {
            crate::menu::put(&mut new, file);
        }
        new.extend(hash);
        list.splice(p.file_at.clone(), new);
        self.parts = parts(&list).filter(|l| l.len() == self.parts.len() && l[part].file == file)?;
        self.list = list;
        Some(())
    }
    /// The whole file with all changes, read back once to be sure of it.
    pub fn save(&self) -> Option<Vec<u8>> {
        let new = replace(&self.file, &self.list)?;
        read(&new).filter(|(k, list)| *list == self.list && k.parts == self.parts)?;
        Some(new)
    }
}

/// Records are found by their marker, as their ends hold optional data.
fn parts(b: &[u8]) -> Option<Vec<Part>> {
    let mut r = Reader::new(b);
    if r.string()? != "GP03_MPROP_LIST" {
        return None;
    }
    r.i32()?;
    let count = r.i32()?;
    let body = r.p;
    let starts: Vec<usize> = memmem::find_iter(&b[body..], PART).map(|p| body + p).collect();
    if starts.len() != usize::try_from(count).ok()? {
        return None;
    }
    let part = |(i, at): (usize, &usize)| part(&b[..starts.get(i + 1).copied().unwrap_or(b.len())], *at);
    starts.iter().enumerate().map(part).collect()
}

fn part(b: &[u8], at: usize) -> Option<Part> {
    let mut r = Reader { b, p: at + PART.len() };
    let optional = |r: &mut Reader| -> Option<String> {
        if r.bytes(1)?[0] != 0 { r.string() } else { Some(String::new()) }
    };
    let version = r.i32()?;
    let name = r.string()?;
    r.i32()?;
    let value_at = r.p;
    let value = r.i32()?;
    let same = r.i32()? == value;
    let hash_at = r.p;
    r.bytes(8 + 1)?;
    let (max, min) = (r.i32()?, r.i32()?);
    let mut more = vec![];
    for _ in 0..r.i32()? {
        r.string()?;
        if version >= 2002 {
            r.i32()?;
        }
        for _ in 0..r.i32()? {
            r.string()?;
            r.bytes(8 + 4)?;
            optional(&mut r)?;
            optional(&mut r)?;
            let v = optional(&mut r)?;
            if is_file(&v) {
                more.push(v);
            }
        }
    }
    r.i32()?;
    let kind = r.string()?;
    r.string()?;
    let start = r.p;
    let file = optional(&mut r)?;
    r.bytes(8)?;
    let file_at = start..r.p;
    // What follows isn't known in detail: pick out everything that is a file name.
    let mut p = r.p;
    while p < b.len() {
        let n = b[p] as usize;
        let text = (5..0x80).contains(&n).then(|| b.get(p + 1..p + 1 + n)).flatten();
        match text.and_then(|t| std::str::from_utf8(t).ok()).filter(|t| is_file(t)) {
            Some(t) => {
                more.push(t.to_owned());
                p += 1 + n;
            }
            None => p += 1,
        }
    }
    let mut seen = std::collections::HashSet::from([file.to_lowercase()]);
    more.retain(|f| seen.insert(f.to_lowercase()));
    Some(Part { name, kind, value, min, max, file, more, value_at, same, hash_at, file_at })
}

fn is_file(s: &str) -> bool {
    const KNOWN: [&str; 19] = [
        "menu", "kcmenu", "mod", "model", "tex", "png", "jpg", "mate", "pmat", "anm", "psk", "phy", "col",
        "preset", "nei", "neimp", "ks", "asset", "prefab",
    ];
    let Some((stem, ext)) = s.rsplit_once('.') else { return false };
    !stem.is_empty()
        && KNOWN.iter().any(|k| ext.eq_ignore_ascii_case(k))
        && !s.contains(|c: char| c.is_control() || "\\/:*?\"<>|".contains(c))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::menu::put;

    pub fn sample(picture: &[u8]) -> Vec<u8> {
        let ints = |v: &mut Vec<u8>, l: &[i32]| l.iter().for_each(|n| v.extend(n.to_le_bytes()));
        let mut list = vec![];
        put(&mut list, "GP03_MPROP_LIST");
        ints(&mut list, &[2002, 2]);
        for (name, file) in [("wear", "dress001.menu"), ("MuneL", "")] {
            put(&mut list, name);
            put(&mut list, "GP03_MPROP");
            ints(&mut list, &[2002]);
            put(&mut list, name);
            ints(&mut list, &[0, 42, 42]);
            list.extend(hash(file).to_le_bytes());
            list.push(0);
            ints(&mut list, &[100, 0, 0, 7]);
            put(&mut list, "Menu");
            put(&mut list, "None");
            list.push(!file.is_empty() as u8);
            if !file.is_empty() {
                put(&mut list, file);
            }
            list.extend(hash(file).to_le_bytes());
            if !file.is_empty() {
                list.extend([0, 0, 9]);
                put(&mut list, "colour_red.tex");
            }
            list.extend([0; 12]);
        }
        let mut maid = vec![0x93, 1];
        put_bytes(&mut maid, &list);
        maid.push(0xC0);
        let maid = pack(&maid);

        let mut v = SIGNATURE.to_vec();
        v.extend([0xFF, 1, 0, 10, 0, 1, 0, 0, 0, 0]);
        let mut index = vec![0x93, 1, 0x80, 0x83];
        for (name, data) in [("thumbnail", picture), ("maiddata", &maid), ("meta", b"about")] {
            index.push(0xA0 | name.len() as u8);
            index.extend(name.as_bytes());
            index.push(0x92);
            for n in [v.len(), data.len()] {
                index.push(0xCE);
                index.extend((n as u32).to_be_bytes());
            }
            v.extend(data);
        }
        v.extend(b"left over");
        let index = pack(&index);
        v.extend(&index);
        v.extend((index.len() as i64).to_le_bytes());
        v.extend(FOOTER);
        v
    }

    #[test]
    fn reading() {
        let b = sample(b"picture");
        let k = parse(&b).unwrap();
        assert_eq!(&b[k.picture.unwrap()], b"picture");
        let wear = &k.parts[0];
        assert_eq!((&*wear.name, &*wear.file, &wear.more[..]), ("wear", "dress001.menu", &["colour_red.tex".to_owned()][..]));
        assert_eq!((k.parts[1].value, &*k.parts[1].file), (42, ""));
        // Damaged files are refused, not a crash.
        for i in 0..b.len() {
            assert!(parse(&b[..i]).is_none());
            let mut c = b.clone();
            c[i] ^= 0xFF;
            let _ = parse(&c);
        }
    }

    #[test]
    fn changing() {
        let b = sample(b"picture");
        let mut e = Editor::new(&b).unwrap();
        assert_eq!(parse(&e.save().unwrap()), parse(&b));
        e.set_file(0, "a_much_longer_dress_with_\u{30EA}\u{30DC}\u{30F3}.menu").unwrap();
        e.set_value(1, 77);
        let new = e.save().unwrap();
        let k = parse(&new).unwrap();
        assert_eq!(&new[k.picture.clone().unwrap()], b"picture");
        assert_eq!((&k.parts[0].file, k.parts[1].value), (&e.parts[0].file, 77));
        let at = |n: &str| index(&new).unwrap().files.into_iter().find(|f| f.name == n).unwrap().at;
        assert_eq!(&new[at("meta")], b"about");
        assert!(new[at("meta").end..].starts_with(b"left over"));
        // Taking it back gives the same content again, and a place can be emptied.
        let mut e = Editor::new(&new).unwrap();
        e.set_file(0, "dress001.menu").unwrap();
        e.set_value(1, 42);
        assert_eq!(e.list, Editor::new(&b).unwrap().list);
        e.set_file(0, "").unwrap();
        assert_eq!(parse(&e.save().unwrap()).unwrap().parts[0].file, "");
        assert_eq!(hash("A.menu"), hash("a.MENU"));
    }
}
