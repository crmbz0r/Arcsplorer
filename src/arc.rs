//! Reading and writing `.arc` archives. The format is described in README.md.
//!
//! Only the header and the footer chunks are kept in memory. File data stays on
//! disk and is streamed when it is previewed, exported or saved.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc as Shared;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};

use crate::warp::{self, ArcFile, Bases, Unlocked};

pub const MAGIC: [u8; 8] = [b'w', b'a', b'r', b'c', 0xFF, 0xAA, 0x45, 0xF1];
pub const DEFAULT_VERSION: [u32; 3] = [1000, 4, 2];
/// File data starts here: 20 header bytes + the 8-byte data length.
pub const DATA_START: u64 = 28;
const NODE_HEAD: usize = 0x20;
const MAX_DEPTH: usize = 200;
const NO_PARENT: u32 = u32::MAX;

#[derive(Debug)]
pub enum ArcError {
    Io(io::Error),
    /// A `warp` update whose base archive is missing (or, if `found`, another version).
    Locked { base: String, found: bool },
    /// Saving here would lock these updates, which take their key from the old file.
    Dependents(Vec<String>),
    NotArc,
    Corrupt(String),
    Changed(PathBuf),
    Cancelled,
    Invalid(String),
}

impl std::fmt::Display for ArcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Locked { base, found: false } => {
                write!(f, "locked update - it only opens together with \"{base}\", which was not found")
            }
            Self::Locked { base, .. } => {
                write!(f, "locked update - the \"{base}\" found here is a different version than it needs")
            }
            Self::Dependents(list) => write!(f, "other archives need this one: {}", list.join(", ")),
            Self::NotArc => write!(f, "not an .arc archive"),
            Self::Corrupt(s) => write!(f, "damaged archive: {s}"),
            Self::Changed(p) => write!(
                f,
                "{} was changed by another program since it was opened",
                p.display()
            ),
            Self::Cancelled => write!(f, "cancelled"),
            Self::Invalid(s) => write!(f, "{s}"),
        }
    }
}
impl std::error::Error for ArcError {}
impl From<io::Error> for ArcError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
pub type Result<T> = std::result::Result<T, ArcError>;

fn corrupt<T>(s: impl Into<String>) -> Result<T> {
    Err(ArcError::Corrupt(s.into()))
}

// ---------------------------------------------------------------- hashing

fn fnv_folded(bytes: impl Iterator<Item = u8>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    (h & 0xFFFF_FFFF_0000_0000) | ((h ^ (h >> 32)) & 0xFFFF_FFFF)
}

/// Hash used in chunk 0 and in the name table.
pub fn hash_utf16(name: &str) -> u64 {
    fnv_folded(
        name.encode_utf16()
            .map(|u| if (0x41..=0x5A).contains(&u) { u + 0x20 } else { u })
            .flat_map(u16::to_le_bytes),
    )
}

/// Hash used in chunk 1.
pub fn hash_utf8(name: &str) -> u64 {
    fnv_folded(name.bytes().map(|b| b.to_ascii_lowercase()))
}

// ---------------------------------------------------------------- model

/// Method, raw size and stored size of one encoded block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BlockInfo {
    pub method: u32,
    pub raw: u32,
    pub stored: u32,
}

impl BlockInfo {
    pub fn header_len(&self) -> u64 {
        if self.raw == 0 { 12 } else { 16 }
    }
    pub fn encoded_len(&self) -> u64 {
        self.header_len() + if self.raw == 0 { 0 } else { self.stored as u64 }
    }
    pub fn method_name(&self) -> &'static str {
        match self.method {
            0 => "stored",
            1 => "zlib",
            _ => "unknown",
        }
    }
}

/// Where a file's encoded block currently lives.
#[derive(Clone, Debug)]
pub enum Data {
    /// Untouched, inside the archive on disk (offset relative to the data start).
    Original { offset: u64 },
    /// Added or replaced; the complete encoded block, ready to write.
    New(Block),
    /// A loose file in a folder that is shown like an archive.
    Disk(Shared<Path>),
}

impl Data {
    /// Surely the same contents? (False only means that it isn't known.)
    pub fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Original { offset: a }, Self::Original { offset: b }) => a == b,
            (Self::Disk(a), Self::Disk(b)) => a == b,
            (Self::New(Block::Memory(a)), Self::New(Block::Memory(b))) => Shared::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// An encoded block that isn't part of any archive yet.
#[derive(Clone, Debug)]
pub enum Block {
    Memory(Shared<Vec<u8>>),
    /// Large imports wait in a temporary file instead of in memory.
    Spooled { spool: Shared<Spool>, offset: u64, len: u64 },
}

impl From<Vec<u8>> for Block {
    fn from(v: Vec<u8>) -> Self {
        Self::Memory(Shared::new(v))
    }
}

impl Block {
    pub fn len(&self) -> u64 {
        match self {
            Self::Memory(v) => v.len() as u64,
            Self::Spooled { len, .. } => *len,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn reader(&self) -> Box<dyn Read + '_> {
        match self {
            Self::Memory(v) => Box::new(&v[..]),
            Self::Spooled { spool, offset, len } => Box::new(BufReader::with_capacity(
                1 << 16,
                SpoolReader { spool, pos: *offset, end: offset + len },
            )),
        }
    }
}

/// A temporary file that Windows removes as soon as nothing uses it any more,
/// even after a crash.
#[derive(Debug)]
pub struct Spool {
    file: File,
    end: AtomicU64,
}

impl Spool {
    pub fn new() -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("arcsplorer-{}-{n}.tmp", std::process::id());
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .custom_flags(DELETE_ON_CLOSE)
            .open(std::env::temp_dir().join(name))?;
        Ok(Self { file, end: AtomicU64::new(0) })
    }
    pub fn add(self: &Shared<Self>, block: &[u8]) -> io::Result<Block> {
        use std::os::windows::fs::FileExt;
        let len = block.len() as u64;
        let offset = self.end.fetch_add(len, Ordering::SeqCst);
        let mut done = 0;
        while done < block.len() {
            done += self.file.seek_write(&block[done..], offset + done as u64)?;
        }
        Ok(Block::Spooled { spool: self.clone(), offset, len })
    }
}

struct SpoolReader<'a> {
    spool: &'a Spool,
    pos: u64,
    end: u64,
}

impl Read for SpoolReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::os::windows::fs::FileExt;
        let n = buf.len().min((self.end - self.pos) as usize);
        let n = self.spool.file.seek_read(&mut buf[..n], self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

#[derive(Clone, Debug)]
pub struct FileNode {
    pub name: Box<str>,
    /// False when the name table has no entry and `name` is a `#hash` stand-in.
    pub named: bool,
    pub parent: u32,
    pub h16: u64,
    pub h8: u64,
    pub data: Data,
    /// None until the block header was read.
    pub info: Option<BlockInfo>,
    /// Version of the game's own file format (menu, model, mate); 0 = unknown.
    pub format: u16,
    /// Room the block takes in the file, known from the footer alone.
    pub span: u64,
    pub alive: bool,
}

impl FileNode {
    pub fn ext(&self) -> &str {
        ext_of(&self.name)
    }
    pub fn is_new(&self) -> bool {
        matches!(self.data, Data::New(_))
    }
    /// Packed size: exact when the header was read, otherwise from the footer.
    pub fn packed(&self) -> u64 {
        match self.info {
            Some(i) if i.raw == 0 => 0,
            Some(i) => i.stored as u64,
            None => self.span.saturating_sub(16),
        }
    }
}

/// These start with a "CM3D2_..." string and a version number.
fn has_format(ext: &str) -> bool {
    ["menu", "model", "mate"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

fn format_version(b: &[u8]) -> u16 {
    let mut r = crate::tex::Reader::new(b);
    match r.string() {
        Some(s) if s.starts_with("CM3D2_") => r.i32().and_then(|v| v.try_into().ok()).unwrap_or(0),
        _ => 0,
    }
}

/// Extension without the dot, or "".
pub fn ext_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) => &name[i + 1..],
        None => "",
    }
}

#[derive(Clone, Debug)]
pub struct DirNode {
    pub name: Box<str>,
    pub named: bool,
    pub parent: u32,
    pub h16: u64,
    pub h8: u64,
    /// The last u32 of a node's head. Meant to be 0, but the game's own archives
    /// hold leftover bytes there, so it is kept to reproduce them exactly.
    pub pad16: u32,
    pub pad8: u32,
    pub dirs: Vec<u32>,
    pub files: Vec<u32>,
    pub alive: bool,
}

#[derive(Clone, Debug)]
pub struct Origin {
    pub path: PathBuf,
    pub len: u64,
    pub modified: Option<SystemTime>,
    /// Set for protected updates that could be unlocked.
    pub warp: Option<Unlocked>,
}

impl Origin {
    fn of(path: &Path, f: &File) -> io::Result<Self> {
        let m = f.metadata()?;
        Ok(Self { path: path.to_path_buf(), len: m.len(), modified: m.modified().ok(), warp: None })
    }
    /// Open the source again, refusing if it's no longer the file we parsed.
    pub fn open(&self) -> Result<ArcFile> {
        let f = File::open(&self.path)?;
        let m = f.metadata()?;
        if m.len() != self.len || m.modified().ok() != self.modified {
            return Err(ArcError::Changed(self.path.clone()));
        }
        Ok(ArcFile::new(f, self.warp.clone()))
    }
}

/// The original name table, reused as is while the set of names is unchanged.
#[derive(Clone, Debug)]
struct NameTable {
    encoded: Shared<Vec<u8>>,
    hashes: Shared<HashSet<u64>>,
}

#[derive(Clone, Debug)]
pub struct Archive {
    /// Stable for as long as the archive is open.
    pub uid: u32,
    /// File name shown for an archive that was never saved.
    pub title: String,
    pub origin: Option<Origin>,
    pub header: [u8; 20],
    pub data_len: u64,
    pub dirs: Vec<DirNode>,
    pub files: Vec<FileNode>,
    pub extra_chunks: Vec<(u32, Shared<Vec<u8>>)>,
    names: Option<NameTable>,
    pub warnings: Vec<String>,
    pub dirty: bool,
    /// Not an archive but a folder with loose files, such as the game's Mod folder.
    pub folder: bool,
}

// ---------------------------------------------------------------- reading

struct Cursor<'a> {
    b: &'a [u8],
    p: usize,
}
impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        match self.p.checked_add(N).and_then(|e| self.b.get(self.p..e)) {
            Some(s) => {
                self.p += N;
                Ok(s.try_into().unwrap())
            }
            None => corrupt("a table ends too early"),
        }
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take()?))
    }
}

struct RawNode {
    hash: u64,
    pad: u32,
    dirs: Vec<RawNode>,
    files: Vec<(u64, u64)>,
}

fn parse_node(c: &[u8], at: usize, depth: usize, budget: &mut usize) -> Result<RawNode> {
    if depth > MAX_DEPTH || *budget == 0 {
        return corrupt("the folder tree is nested in an impossible way");
    }
    *budget -= 1;
    let mut r = Cursor { b: c, p: at };
    let (head, item) = (r.u32()?, r.u32()?);
    if head != 0x20 || item != 0x10 {
        return corrupt("unexpected folder record");
    }
    let hash = r.u64()?;
    let (nd, nf, _depth, pad) = (r.u32()? as usize, r.u32()? as usize, r.u32()?, r.u32()?);
    let room = c.len().saturating_sub(r.p) / 16;
    if nd.saturating_add(nf) > room {
        return corrupt("a folder claims more entries than fit");
    }
    let mut kids = Vec::with_capacity(nd);
    for _ in 0..nd {
        kids.push((r.u64()?, r.u64()?));
    }
    let mut files = Vec::with_capacity(nf);
    for _ in 0..nf {
        files.push((r.u64()?, r.u64()?));
    }
    let mut dirs = Vec::with_capacity(nd);
    for (h, off) in kids {
        let pos = usize::try_from(off)
            .ok()
            .filter(|o| *o >= NODE_HEAD)
            .and_then(|o| at.checked_add(o))
            .filter(|p| *p < c.len());
        let Some(pos) = pos else {
            return corrupt("a folder points outside the table");
        };
        let mut n = parse_node(c, pos, depth + 1, budget)?;
        n.hash = h;
        dirs.push(n);
    }
    Ok(RawNode { hash, pad, dirs, files })
}

fn parse_tree(c: &[u8]) -> Result<RawNode> {
    parse_node(c, 0, 0, &mut (c.len() / NODE_HEAD))
}

fn read_block_info(r: &mut impl Read) -> Result<BlockInfo> {
    let mut h = [0u8; 12];
    r.read_exact(&mut h)?;
    let word = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
    let (method, raw) = (word(0), word(8));
    let mut stored = 0;
    if raw != 0 {
        let mut s = [0u8; 4];
        r.read_exact(&mut s)?;
        stored = u32::from_le_bytes(s);
    }
    Ok(BlockInfo { method, raw, stored })
}

/// Decode a whole encoded block, or just its first `limit` bytes.
fn decode_block(r: &mut impl Read, limit: u64) -> Result<(BlockInfo, Vec<u8>)> {
    let info = read_block_info(r)?;
    if info.raw == 0 {
        return Ok((info, Vec::new()));
    }
    let want = limit.min(info.raw as u64);
    // Never trust the size field for the allocation.
    let mut out = Vec::with_capacity(want.min(16 << 20) as usize);
    let src = r.take(info.stored as u64);
    match info.method {
        0 => src.take(want).read_to_end(&mut out)?,
        1 => ZlibDecoder::new(src).take(want).read_to_end(&mut out)?,
        m => return corrupt(format!("unknown compression method {m}")),
    };
    if (out.len() as u64) < want {
        return corrupt("file data ends too early");
    }
    Ok((info, out))
}

/// Build an encoded block. Falls back to "stored" when zlib doesn't help.
pub fn encode_block(raw: &[u8], compress: bool) -> Result<Vec<u8>> {
    let len = u32::try_from(raw.len())
        .map_err(|_| ArcError::Invalid("files of 4 GB and more don't fit in an .arc".into()))?;
    let head = |method: u32, stored: u32, cap: usize| {
        let mut v = Vec::with_capacity(16 + cap);
        for w in [method, 0, len, stored] {
            v.extend_from_slice(&w.to_le_bytes());
        }
        v
    };
    if len == 0 {
        return Ok(vec![0; 12]);
    }
    if compress {
        let mut z = ZlibEncoder::new(head(1, 0, raw.len() / 2), Compression::default());
        z.write_all(raw)?;
        let mut v = z.finish()?;
        let stored = v.len() - 16;
        if stored < raw.len() {
            v[12..16].copy_from_slice(&(stored as u32).to_le_bytes());
            return Ok(v);
        }
    }
    let mut v = head(0, len, raw.len());
    v.extend_from_slice(raw);
    Ok(v)
}

impl Archive {
    pub fn new_empty(uid: u32, title: impl Into<String>) -> Self {
        let mut header = [0u8; 20];
        header[..8].copy_from_slice(&MAGIC);
        for (i, v) in DEFAULT_VERSION.iter().enumerate() {
            header[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        Self {
            uid,
            title: title.into(),
            origin: None,
            header,
            data_len: 0,
            dirs: vec![DirNode {
                name: "".into(),
                named: true,
                parent: NO_PARENT,
                h16: hash_utf16(""),
                h8: hash_utf8(""),
                pad16: 0,
                pad8: 0,
                dirs: vec![],
                files: vec![],
                alive: true,
            }],
            files: vec![],
            extra_chunks: vec![],
            names: None,
            warnings: vec![],
            dirty: false,
            folder: false,
        }
    }

    /// Show a folder on disk as if it were an archive. Nothing is read but names
    /// and sizes. Links aren't followed.
    pub fn open_folder(path: &Path, uid: u32, cancel: &AtomicBool) -> Result<Self> {
        let mut a = Self::new_empty(uid, file_title(path));
        a.folder = true;
        a.origin =
            Some(Origin { path: path.to_path_buf(), len: 0, modified: None, warp: None });
        let mut stack = vec![(0u32, path.to_path_buf(), 0)];
        while let Some((dir, at, depth)) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                return Err(ArcError::Cancelled);
            }
            let list = match std::fs::read_dir(&at) {
                Ok(l) => l,
                Err(e) if dir == 0 => return Err(e.into()),
                Err(e) => {
                    a.warnings.push(format!("{}: {e}", at.display()));
                    continue;
                }
            };
            for e in list.flatten() {
                let (Ok(kind), name) = (e.file_type(), e.file_name()) else { continue };
                // A name that isn't valid text could not be written back.
                let Some(name) = name.to_str() else { continue };
                let (h16, h8) = (hash_utf16(name), hash_utf8(name));
                if kind.is_dir() && depth < MAX_DEPTH {
                    let id = a.dirs.len() as u32;
                    a.dirs.push(DirNode {
                        name: name.into(),
                        named: true,
                        parent: dir,
                        h16,
                        h8,
                        pad16: 0,
                        pad8: 0,
                        dirs: vec![],
                        files: vec![],
                        alive: true,
                    });
                    a.dirs[dir as usize].dirs.push(id);
                    stack.push((id, e.path(), depth + 1));
                } else if kind.is_file() {
                    let len = e.metadata().map_or(0, |m| m.len());
                    let size = len.min(u32::MAX as u64) as u32;
                    let id = a.files.len() as u32;
                    a.files.push(FileNode {
                        name: name.into(),
                        named: true,
                        parent: dir,
                        h16,
                        h8,
                        data: Data::Disk(e.path().into()),
                        info: Some(BlockInfo { method: 0, raw: size, stored: size }),
                        format: 0,
                        span: len,
                        alive: true,
                    });
                    a.dirs[dir as usize].files.push(id);
                    a.data_len += len;
                }
            }
        }
        Ok(a)
    }

    /// Put changed and new files of a folder in their place on disk, each with one
    /// atomic rename. Nothing is ever deleted.
    pub fn save_folder(&self, backup: bool, cancel: &AtomicBool, done: &AtomicU64) -> Result<()> {
        let Some(root) = self.path().filter(|_| self.folder) else {
            return Err(ArcError::Invalid("This is not a folder".into()));
        };
        for (i, f) in self.files.iter().enumerate().filter(|(_, f)| f.alive && f.is_new()) {
            if cancel.load(Ordering::Relaxed) {
                return Err(ArcError::Cancelled);
            }
            let dir = root.join(self.dir_path(f.parent));
            std::fs::create_dir_all(&dir)?;
            let target = dir.join(&*f.name);
            let part = dir.join(format!("{}.arcsplorer-part", f.name));
            let result = (|| -> Result<()> {
                let file = File::options().write(true).create_new(true).open(&part)?;
                let mut w = BufWriter::new(file);
                self.extract_to(i as u32, &mut w, cancel)?;
                let file = w.into_inner().map_err(|e| e.into_error())?;
                file.sync_all()?;
                drop(file);
                if backup && target.exists() {
                    make_backup(&target)?;
                }
                std::fs::rename(&part, &target)?;
                Ok(())
            })();
            if let Err(e) = result {
                if !matches!(&e, ArcError::Io(e) if e.kind() == io::ErrorKind::AlreadyExists) {
                    let _ = std::fs::remove_file(&part);
                }
                return Err(ArcError::Invalid(format!("{}: {e}", target.display())));
            }
            done.fetch_add(f.span, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Read the header and footer of an archive. File data isn't touched.
    pub fn open(path: &Path, uid: u32) -> Result<Self> {
        Self::open_with(path, uid, &Bases::default())
    }

    /// The same, with places to look for the base archives of protected updates.
    pub fn open_with(path: &Path, uid: u32, bases: &Bases) -> Result<Self> {
        let mut file = File::open(path)?;
        let mut origin = Origin::of(path, &file)?;
        let mut size = origin.len;
        let mut magic = [0u8; 4];
        if size >= 4 {
            file.read_exact(&mut magic)?;
        }
        if &magic == b"warp" {
            let layout = warp::read_layout(&mut file).map_err(|e| ArcError::Corrupt(e.to_string()))?;
            let candidates = bases.candidates(path, &layout.base);
            size = layout.len;
            origin.warp = warp::unlock(&mut file, &layout, &candidates);
            if origin.warp.is_none() {
                return Err(ArcError::Locked { base: layout.base, found: !candidates.is_empty() });
            }
        }
        let mut file = ArcFile::new(file, origin.warp.clone());
        file.seek(SeekFrom::Start(0))?;
        let mut r = BufReader::with_capacity(1 << 16, file);
        let mut head = [0u8; 28];
        let mut got = 0;
        while got < head.len() {
            match r.read(&mut head[got..])? {
                0 => break,
                n => got += n,
            }
        }
        if got < 28 || head[..8] != MAGIC {
            return Err(ArcError::NotArc);
        }
        let mut a = Self::new_empty(uid, file_title(path));
        a.header.copy_from_slice(&head[..20]);
        a.data_len = u64::from_le_bytes(head[20..28].try_into().unwrap());
        let footer = DATA_START.checked_add(a.data_len).filter(|f| *f <= size);
        let Some(footer) = footer else {
            return corrupt("the data is longer than the file (incomplete download?)");
        };
        if a.version() != DEFAULT_VERSION {
            a.warnings.push(format!(
                "Unusual archive version {} (expected 1000 / 4 / 2)",
                a.version_text()
            ));
        }

        r.seek(SeekFrom::Start(footer))?;
        let mut pos = footer;
        let mut known: [Option<Vec<u8>>; 4] = [None, None, None, None];
        while pos < size {
            if size - pos < 12 {
                return corrupt("stray bytes after the last table");
            }
            let mut h = [0u8; 12];
            r.read_exact(&mut h)?;
            let kind = u32::from_le_bytes(h[..4].try_into().unwrap());
            let len = u64::from_le_bytes(h[4..].try_into().unwrap());
            pos += 12;
            if len > size - pos {
                return corrupt("a table is longer than the file");
            }
            let mut body = Vec::with_capacity(len as usize);
            r.by_ref().take(len).read_to_end(&mut body)?;
            if body.len() as u64 != len {
                return corrupt("a table ends too early");
            }
            pos += len;
            match kind {
                0 | 1 | 3 if known[kind as usize].is_none() => known[kind as usize] = Some(body),
                _ => a.extra_chunks.push((kind, Shared::new(body))),
            }
        }
        let [t16, t8, _, table] = known;

        // Name table: hash -> name.
        let mut names: HashMap<u64, Box<str>> = HashMap::new();
        if let Some(enc) = table {
            let (_, raw) = decode_block(&mut &enc[..], u64::MAX)?;
            let mut c = Cursor { b: &raw, p: 0 };
            while c.p < raw.len() {
                let h = c.u64()?;
                let n = (c.u32()? as usize).saturating_mul(2);
                let Some(s) = c.p.checked_add(n).and_then(|e| raw.get(c.p..e)) else {
                    return corrupt("the name table ends too early");
                };
                c.p += n;
                let wide: Vec<u16> =
                    s.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                // A name that can't round-trip as text stays a "#hash" entry.
                if let Ok(s) = String::from_utf16(&wide) {
                    names.insert(h, s.into());
                }
            }
            a.names = Some(NameTable {
                hashes: Shared::new(names.keys().copied().collect()),
                encoded: Shared::new(enc),
            });
        } else {
            a.warnings.push("No name table: names are shown as hashes".into());
        }

        let tree16 = t16.as_deref().map(parse_tree).transpose()?;
        let tree8 = t8.as_deref().map(parse_tree).transpose()?;
        match (tree16, tree8) {
            (Some(t), other) => {
                a.build(0, &t, other.as_ref(), &names, 0, false)?;
                if other.is_none() {
                    a.warnings.push("Second folder table missing; it is rebuilt on save".into());
                }
            }
            (None, Some(t)) => {
                a.warnings.push("First folder table missing; using the second one".into());
                // Re-key the names by the hash this tree uses.
                let by8 = names.into_values().map(|n| (hash_utf8(&n), n)).collect();
                a.build(0, &t, None, &by8, 0, true)?;
            }
            (None, None) => return corrupt("no folder table"),
        }
        a.fill_spans();
        a.origin = Some(origin);
        Ok(a)
    }

    /// Turn a parsed tree into nodes. `twin` is the same folder in chunk 1.
    fn build(
        &mut self,
        dir: u32,
        node: &RawNode,
        twin: Option<&RawNode>,
        names: &HashMap<u64, Box<str>>,
        depth: usize,
        utf8: bool,
    ) -> Result<()> {
        let resolve = |h: u64| match names.get(&h) {
            Some(n) => (n.clone(), true),
            None => (format!("#{h:016x}").into(), false),
        };
        {
            let d = &mut self.dirs[dir as usize];
            d.pad16 = node.pad;
            d.pad8 = twin.map_or(0, |t| t.pad);
            if depth == 0 {
                if utf8 { d.h8 = node.hash } else { d.h16 = node.hash }
                if let Some(t) = twin {
                    d.h8 = t.hash;
                }
            }
        }
        let twin_dirs: HashMap<u64, &RawNode> =
            twin.iter().flat_map(|t| t.dirs.iter().map(|d| (d.hash, d))).collect();
        let twin_files: HashMap<u64, u64> =
            twin.iter().flat_map(|t| t.files.iter().copied()).collect();
        // Unnamed entries can still be matched: a file by its offset.
        let by_offset: HashMap<u64, u64> = twin_files.iter().map(|(h, o)| (*o, *h)).collect();
        let hashes = |name: &str, named: bool, h: u64, other: Option<u64>| {
            if utf8 {
                (if named { hash_utf16(name) } else { h }, h)
            } else {
                (h, other.unwrap_or_else(|| if named { hash_utf8(name) } else { h }))
            }
        };

        let mut lost = false;
        for (h, off) in &node.files {
            if off.checked_add(12).is_none_or(|e| e > self.data_len) {
                return corrupt("a file points outside the archive's data");
            }
            let (name, named) = resolve(*h);
            let want = hash_utf8(&name);
            let other = if named && twin_files.contains_key(&want) {
                Some(want)
            } else {
                by_offset.get(off).copied()
            };
            lost |= !named && other.is_none();
            let (h16, h8) = hashes(&name, named, *h, other);
            let id = self.files.len() as u32;
            self.files.push(FileNode {
                name,
                named,
                parent: dir,
                h16,
                h8,
                data: Data::Original { offset: *off },
                info: None,
                format: 0,
                span: 0,
                alive: true,
            });
            self.dirs[dir as usize].files.push(id);
        }
        let named8: HashSet<u64> = node
            .dirs
            .iter()
            .filter_map(|d| names.get(&d.hash).map(|n| hash_utf8(n)))
            .collect();
        let left: Vec<&RawNode> =
            twin_dirs.values().copied().filter(|d| !named8.contains(&d.hash)).collect();
        for sub in &node.dirs {
            let (name, named) = resolve(sub.hash);
            let mut t = if named { twin_dirs.get(&hash_utf8(&name)).copied() } else { None };
            if t.is_none() {
                // An unnamed folder: the one whose contents sit at the same place.
                let key = first_offset(sub);
                let mut fit = left.iter().filter(|d| first_offset(d) == key);
                if let (Some(d), None) = (fit.next(), fit.next()) {
                    t = Some(d);
                }
            }
            lost |= !named && t.is_none();
            let (h16, h8) = hashes(&name, named, sub.hash, t.map(|t| t.hash));
            let id = self.dirs.len() as u32;
            self.dirs.push(DirNode {
                name,
                named,
                parent: dir,
                h16,
                h8,
                pad16: 0,
                pad8: 0,
                dirs: vec![],
                files: vec![],
                alive: true,
            });
            self.dirs[dir as usize].dirs.push(id);
            self.build(id, sub, t, names, depth + 1, utf8)?;
        }
        if lost && !self.warnings.iter().any(|w| w.starts_with(UNMATCHED)) {
            self.warnings.push(format!(
                "{UNMATCHED}: rename them before saving, or the game may not find them"
            ));
        }
        Ok(())
    }

    fn fill_spans(&mut self) {
        let mut offs: Vec<u64> = self.files.iter().filter_map(FileNode::offset).collect();
        offs.sort_unstable();
        offs.dedup();
        for f in &mut self.files {
            if let Data::Original { offset } = f.data {
                let i = offs.partition_point(|o| *o <= offset);
                f.span = offs.get(i).copied().unwrap_or(self.data_len) - offset;
            }
        }
    }

    /// Is there anything for `read_infos` to do?
    pub fn needs_infos(&self) -> bool {
        self.files.iter().any(|f| {
            f.alive && (f.info.is_none() || self.folder && f.format == 0 && has_format(f.ext()))
        })
    }

    /// Read every block header, in disk order. Returns (file index, info, format).
    pub fn read_infos(&self, cancel: &AtomicBool) -> Result<Vec<(u32, BlockInfo, u16)>> {
        if self.folder {
            // Sizes are known; only the format versions are missing.
            let mut out = vec![];
            for (i, f) in self.files.iter().enumerate().filter(|(_, f)| f.alive && f.format == 0) {
                if cancel.load(Ordering::Relaxed) {
                    return Err(ArcError::Cancelled);
                }
                let (Data::Disk(p), Some(info)) = (&f.data, f.info) else { continue };
                if has_format(f.ext()) {
                    let mut b = vec![];
                    let read = File::open(p).and_then(|f| f.take(64).read_to_end(&mut b));
                    out.push((i as u32, info, read.map_or(0, |_| format_version(&b))));
                }
            }
            return Ok(out);
        }
        let mut todo: Vec<(u64, u32)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.alive && f.info.is_none())
            .filter_map(|(i, f)| f.offset().map(|o| (o, i as u32)))
            .collect();
        if todo.is_empty() {
            return Ok(vec![]);
        }
        todo.sort_unstable();
        let Some(origin) = &self.origin else { return Ok(vec![]) };
        // A small buffer: neighbouring tiny files share a read, big ones are skipped over.
        let mut r = BufReader::with_capacity(512, origin.open()?);
        let mut pos = 0u64;
        let mut out = Vec::with_capacity(todo.len());
        for (off, i) in todo {
            if cancel.load(Ordering::Relaxed) {
                return Err(ArcError::Cancelled);
            }
            let at = DATA_START + off;
            r.seek_relative(at as i64 - pos as i64)?;
            let info = read_block_info(&mut r)?;
            pos = at + info.header_len();
            let mut format = 0;
            if has_format(self.files[i as usize].ext()) && info.raw != 0 {
                // The first bytes are mostly in the buffer already.
                let mut start = [0u8; 400];
                let n = (info.stored as usize).min(start.len());
                r.read_exact(&mut start[..n])?;
                pos += n as u64;
                format = match info.method {
                    0 => format_version(&start[..n]),
                    _ => {
                        let mut text = vec![];
                        // It ends in the middle, so an error at the end is expected.
                        let _ = ZlibDecoder::new(&start[..n]).take(64).read_to_end(&mut text);
                        format_version(&text)
                    }
                };
            }
            out.push((i, info, format));
        }
        Ok(out)
    }

    // ------------------------------------------------------------ queries

    pub fn version(&self) -> [u32; 3] {
        [8, 12, 16].map(|i| u32::from_le_bytes(self.header[i..i + 4].try_into().unwrap()))
    }
    pub fn version_text(&self) -> String {
        let v = self.version();
        format!("{} / {} / {}", v[0], v[1], v[2])
    }
    /// The base archive that unlocked this one, if it's a protected update.
    pub fn unlocked_by(&self) -> Option<&Path> {
        self.origin.as_ref()?.warp.as_ref().map(|w| w.base_path.as_path())
    }
    pub fn path(&self) -> Option<&Path> {
        self.origin.as_ref().map(|o| o.path.as_path())
    }
    /// The file name without ".arc", for export folders.
    pub fn stem(&self) -> &str {
        let t = &self.title;
        match t.len().checked_sub(4) {
            Some(i) if t.is_char_boundary(i) && t[i..].eq_ignore_ascii_case(".arc") => &t[..i],
            _ => t,
        }
    }
    /// Folder path without leading or trailing slash; "" for the root.
    pub fn dir_path(&self, mut dir: u32) -> String {
        let mut parts = vec![];
        while dir != 0 && dir != NO_PARENT {
            let d = &self.dirs[dir as usize];
            parts.push(&*d.name);
            dir = d.parent;
        }
        parts.reverse();
        parts.join("/")
    }
    pub fn file_path(&self, file: u32) -> String {
        let f = &self.files[file as usize];
        let d = self.dir_path(f.parent);
        if d.is_empty() { f.name.to_string() } else { format!("{d}/{}", f.name) }
    }
    pub fn find_dir(&self, path: &str) -> Option<u32> {
        let mut at = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            at = self.child_dir(at, part)?;
        }
        Some(at)
    }
    pub fn child_dir(&self, dir: u32, name: &str) -> Option<u32> {
        let same = |i: &&u32| self.dirs[**i as usize].name.eq_ignore_ascii_case(name);
        self.dirs[dir as usize].dirs.iter().find(same).copied()
    }
    pub fn child_file(&self, dir: u32, name: &str) -> Option<u32> {
        let same = |i: &&u32| self.files[**i as usize].name.eq_ignore_ascii_case(name);
        self.dirs[dir as usize].files.iter().find(same).copied()
    }
    pub fn is_inside(&self, mut dir: u32, ancestor: u32) -> bool {
        loop {
            if dir == ancestor {
                return true;
            }
            if dir == 0 || dir == NO_PARENT {
                return false;
            }
            dir = self.dirs[dir as usize].parent;
        }
    }
    /// Every file in the order the original writes them: subfolders first
    /// (ascending hash), then the folder's own files.
    pub fn files_in_tree_order(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.files.len());
        self.collect(0, &mut out);
        out
    }
    fn collect(&self, dir: u32, out: &mut Vec<u32>) {
        for d in self.sorted_dirs(dir, false) {
            self.collect(d, out);
        }
        out.extend(self.sorted_files(dir, false));
    }
    pub fn files_under(&self, dir: u32) -> Vec<u32> {
        let mut out = vec![];
        self.collect(dir, &mut out);
        out
    }
    fn sorted_dirs(&self, dir: u32, utf8: bool) -> Vec<u32> {
        let mut v = self.dirs[dir as usize].dirs.clone();
        v.sort_by_key(|i| {
            let d = &self.dirs[*i as usize];
            if utf8 { d.h8 } else { d.h16 }
        });
        v
    }
    fn sorted_files(&self, dir: u32, utf8: bool) -> Vec<u32> {
        let mut v = self.dirs[dir as usize].files.clone();
        v.sort_by_key(|i| {
            let f = &self.files[*i as usize];
            if utf8 { f.h8 } else { f.h16 }
        });
        v
    }

    /// Decoded contents, or just the first `limit` bytes.
    pub fn read_file(&self, file: u32, limit: u64) -> Result<(BlockInfo, Vec<u8>)> {
        match &self.files[file as usize].data {
            Data::New(b) => decode_block(&mut b.reader(), limit),
            Data::Disk(p) => {
                let f = File::open(p)?;
                let len = f.metadata()?.len().min(u32::MAX as u64) as u32;
                let mut b = Vec::with_capacity((len as u64).min(limit).min(16 << 20) as usize);
                f.take(limit).read_to_end(&mut b)?;
                Ok((BlockInfo { method: 0, raw: len, stored: len }, b))
            }
            Data::Original { offset } => {
                let Some(o) = &self.origin else { return corrupt("no source file") };
                let mut f = BufReader::new(o.open()?);
                f.seek(SeekFrom::Start(DATA_START + offset))?;
                decode_block(&mut f, limit)
            }
        }
    }

    /// Decode straight into `out` without holding the file in memory.
    pub fn extract_to(&self, file: u32, out: &mut impl Write, cancel: &AtomicBool) -> Result<u64> {
        let mut src: Box<dyn Read> = match &self.files[file as usize].data {
            Data::New(b) => b.reader(),
            Data::Disk(p) => return copy(&mut File::open(p)?, out, cancel, None),
            Data::Original { offset } => {
                let Some(o) = &self.origin else { return corrupt("no source file") };
                let mut f = BufReader::with_capacity(1 << 16, o.open()?);
                f.seek(SeekFrom::Start(DATA_START + offset))?;
                Box::new(f)
            }
        };
        let info = read_block_info(&mut src)?;
        if info.raw == 0 {
            return Ok(0);
        }
        let body = src.take(info.stored as u64);
        let want = info.raw as u64;
        let n = match info.method {
            0 => copy(&mut body.take(want), out, cancel, None)?,
            1 => copy(&mut ZlibDecoder::new(body).take(want), out, cancel, None)?,
            m => return corrupt(format!("unknown compression method {m}")),
        };
        if n != want {
            return corrupt("file data ends too early");
        }
        Ok(n)
    }

    // ------------------------------------------------------------ editing

    /// Create the folders of `path` below `dir` and return the last one.
    pub fn ensure_dir(&mut self, dir: u32, path: &str) -> Result<u32> {
        let mut at = dir;
        for part in path.split(['/', '\\']).filter(|p| !p.is_empty()) {
            at = match self.child_dir(at, part) {
                Some(d) => d,
                None => self.add_dir(at, part)?,
            };
        }
        Ok(at)
    }

    pub fn add_dir(&mut self, parent: u32, name: &str) -> Result<u32> {
        let lower = check_name(name)?;
        let name = if self.folder { name.trim().to_owned() } else { lower };
        if self.child_dir(parent, &name).is_some() {
            return Err(ArcError::Invalid(format!("A folder named \"{name}\" already exists here")));
        }
        let id = self.dirs.len() as u32;
        self.dirs.push(DirNode {
            h16: hash_utf16(&name),
            h8: hash_utf8(&name),
            name: name.into(),
            named: true,
            parent,
            pad16: 0,
            pad8: 0,
            dirs: vec![],
            files: vec![],
            alive: true,
        });
        self.dirs[parent as usize].dirs.push(id);
        self.dirty = true;
        Ok(id)
    }

    /// Add a file, or replace the contents if the name exists. True = replaced.
    pub fn put_file(&mut self, dir: u32, name: &str, block: Block) -> Result<(u32, bool)> {
        let lower = check_name(name)?;
        // Archives store lowercase names; in a folder the spelling is kept.
        let name = if self.folder { name.trim().to_owned() } else { lower };
        let info = read_block_info(&mut block.reader())?;
        let span = block.len();
        let format = match has_format(ext_of(&name)) {
            true => decode_block(&mut block.reader(), 64).map_or(0, |(_, b)| format_version(&b)),
            false => 0,
        };
        self.dirty = true;
        if let Some(i) = self.child_file(dir, &name) {
            let f = &mut self.files[i as usize];
            f.data = Data::New(block);
            f.info = Some(info);
            f.format = format;
            f.span = span;
            return Ok((i, true));
        }
        let id = self.files.len() as u32;
        self.files.push(FileNode {
            h16: hash_utf16(&name),
            h8: hash_utf8(&name),
            name: name.into(),
            named: true,
            parent: dir,
            data: Data::New(block),
            info: Some(info),
            format,
            span,
            alive: true,
        });
        self.dirs[dir as usize].files.push(id);
        Ok((id, false))
    }

    pub fn rename_file(&mut self, file: u32, name: &str) -> Result<()> {
        let name = check_name(name)?;
        let parent = self.files[file as usize].parent;
        if self.child_file(parent, &name).is_some_and(|i| i != file) {
            return Err(ArcError::Invalid(format!("A file named \"{name}\" already exists here")));
        }
        let f = &mut self.files[file as usize];
        if *f.name != *name {
            (f.h16, f.h8, f.named) = (hash_utf16(&name), hash_utf8(&name), true);
            f.name = name.into();
            self.dirty = true;
        }
        Ok(())
    }

    pub fn rename_dir(&mut self, dir: u32, name: &str) -> Result<()> {
        let name = check_name(name)?;
        if dir == 0 {
            return Err(ArcError::Invalid("The top folder has no name".into()));
        }
        let parent = self.dirs[dir as usize].parent;
        if self.child_dir(parent, &name).is_some_and(|i| i != dir) {
            return Err(ArcError::Invalid(format!("A folder named \"{name}\" already exists here")));
        }
        let d = &mut self.dirs[dir as usize];
        if *d.name != *name {
            (d.h16, d.h8, d.named) = (hash_utf16(&name), hash_utf8(&name), true);
            d.name = name.into();
            self.dirty = true;
        }
        Ok(())
    }

    pub fn delete_files(&mut self, files: &[u32]) {
        let mut touched: HashSet<u32> = HashSet::new();
        for &i in files {
            let f = &mut self.files[i as usize];
            if f.alive {
                f.alive = false;
                f.data = Data::New(vec![].into());
                touched.insert(f.parent);
            }
        }
        for d in &touched {
            let files = &self.files;
            self.dirs[*d as usize].files.retain(|i| files[*i as usize].alive);
        }
        self.dirty |= !touched.is_empty();
    }

    pub fn delete_dir(&mut self, dir: u32) {
        if dir == 0 || !self.dirs[dir as usize].alive {
            return;
        }
        let files = self.files_under(dir);
        self.delete_files(&files);
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            self.dirs[d as usize].alive = false;
            stack.append(&mut self.dirs[d as usize].dirs);
        }
        let parent = self.dirs[dir as usize].parent;
        self.dirs[parent as usize].dirs.retain(|d| *d != dir);
        self.dirty = true;
    }

    // ------------------------------------------------------------ writing

    /// Order in which data blocks are written. Untouched files keep the order
    /// they have on disk; if that already is tree order, everything is.
    fn data_order(&self) -> Vec<u32> {
        let tree = self.files_in_tree_order();
        let off = |i: &u32| self.files[*i as usize].offset();
        let (mut old, new): (Vec<u32>, Vec<u32>) = tree.iter().partition(|i| off(i).is_some());
        if old.is_sorted_by_key(|i| off(i)) {
            return tree;
        }
        old.sort_by_key(|i| off(i));
        old.extend(new);
        old
    }

    pub fn encode_tree(&self, utf8: bool, offsets: &HashMap<u32, u64>) -> Vec<u8> {
        let mut out = vec![];
        self.encode_node(0, utf8, offsets, &mut vec![], &mut out);
        out
    }

    fn encode_node(
        &self,
        dir: u32,
        utf8: bool,
        offsets: &HashMap<u32, u64>,
        above: &mut Vec<u64>,
        out: &mut Vec<u8>,
    ) {
        let start = out.len();
        let d = &self.dirs[dir as usize];
        let (hash, pad) = if utf8 { (d.h8, d.pad8) } else { (d.h16, d.pad16) };
        let dirs = self.sorted_dirs(dir, utf8);
        let files = self.sorted_files(dir, utf8);
        out.extend_from_slice(&0x20u32.to_le_bytes());
        out.extend_from_slice(&0x10u32.to_le_bytes());
        out.extend_from_slice(&hash.to_le_bytes());
        for n in [dirs.len() as u32, files.len() as u32, above.len() as u32, pad] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        let table = out.len();
        for i in &dirs {
            let d = &self.dirs[*i as usize];
            out.extend_from_slice(&(if utf8 { d.h8 } else { d.h16 }).to_le_bytes());
            out.extend_from_slice(&[0; 8]); // patched below
        }
        for i in &files {
            let f = &self.files[*i as usize];
            out.extend_from_slice(&(if utf8 { f.h8 } else { f.h16 }).to_le_bytes());
            out.extend_from_slice(&offsets[i].to_le_bytes());
        }
        for h in above.iter() {
            out.extend_from_slice(&h.to_le_bytes());
        }
        above.push(hash);
        for (n, i) in dirs.iter().enumerate() {
            let rel = (out.len() - start) as u64;
            let at = table + n * 16 + 8;
            out[at..at + 8].copy_from_slice(&rel.to_le_bytes());
            self.encode_node(*i, utf8, offsets, above, out);
        }
        above.pop();
    }

    fn encode_names(&self) -> Result<Vec<u8>> {
        let mut used: HashMap<u64, &str> = HashMap::new();
        let dirs = self.dirs.iter().filter(|d| d.alive).map(|d| (d.h16, &*d.name, d.named));
        let files = self.files.iter().filter(|f| f.alive).map(|f| (f.h16, &*f.name, f.named));
        for (h, n, named) in dirs.chain(files) {
            if named && used.insert(h, n).is_some_and(|old| !old.eq_ignore_ascii_case(n)) {
                return Err(ArcError::Invalid(format!("\"{n}\" clashes with another name's hash")));
            }
        }
        if let Some(t) = &self.names {
            // The game's own archives leave the root's empty name out.
            let root = hash_utf16("");
            let same = used.keys().all(|h| *h == root || t.hashes.contains(h))
                && t.hashes.iter().all(|h| used.contains_key(h));
            if same {
                return Ok(t.encoded.to_vec());
            }
        }
        let mut list: Vec<_> = used.into_iter().collect();
        list.sort_unstable();
        let mut raw = vec![];
        for (h, n) in list {
            let wide: Vec<u16> = n.to_ascii_lowercase().encode_utf16().collect();
            raw.extend_from_slice(&h.to_le_bytes());
            raw.extend_from_slice(&(wide.len() as u32).to_le_bytes());
            raw.extend(wide.iter().flat_map(|u| u.to_le_bytes()));
        }
        encode_block(&raw, true)
    }

    /// Total bytes of file data a save has to copy, for the progress bar.
    pub fn save_size(&self) -> u64 {
        self.files.iter().filter(|f| f.alive).map(|f| f.span).sum()
    }

    /// Write the complete archive to a stream positioned at 0.
    pub fn write_to<W: Write + Seek>(
        &self,
        w: &mut W,
        cancel: &AtomicBool,
        done: &AtomicU64,
    ) -> Result<()> {
        let mut src = match &self.origin {
            Some(o) if self.files.iter().any(|f| f.alive && f.offset().is_some()) => {
                Some(BufReader::with_capacity(1 << 18, o.open()?))
            }
            _ => None,
        };
        w.write_all(&self.header)?;
        w.write_all(&0u64.to_le_bytes())?;
        let mut pos = 0u64;
        let mut offsets: HashMap<u32, u64> = HashMap::with_capacity(self.files.len());
        // Entries that share one block keep sharing it.
        let mut moved: HashMap<u64, u64> = HashMap::new();
        for i in self.data_order() {
            if cancel.load(Ordering::Relaxed) {
                return Err(ArcError::Cancelled);
            }
            match &self.files[i as usize].data {
                Data::New(b) => {
                    if copy(&mut b.reader(), w, cancel, Some(done))? != b.len() {
                        return corrupt("an imported file could not be read back");
                    }
                    offsets.insert(i, pos);
                    pos += b.len();
                }
                Data::Disk(p) => {
                    // A folder becomes an archive: pack it the way the game does.
                    let raw = std::fs::read(p)?;
                    let name = &self.files[i as usize].name;
                    let zip = crate::transfer::Compress::Auto.applies(name);
                    let b = encode_block(&raw, zip)
                        .map_err(|e| ArcError::Invalid(format!("{}: {e}", p.display())))?;
                    w.write_all(&b)?;
                    offsets.insert(i, pos);
                    pos += b.len() as u64;
                    done.fetch_add(raw.len() as u64, Ordering::Relaxed);
                }
                Data::Original { offset } => {
                    if let Some(p) = moved.get(offset) {
                        offsets.insert(i, *p);
                        continue;
                    }
                    let Some(r) = src.as_mut() else { return corrupt("no source file") };
                    let at = DATA_START + offset;
                    let now = r.stream_position()?;
                    r.seek_relative(at as i64 - now as i64)?;
                    let info = read_block_info(r)?;
                    let mut len = info.encoded_len();
                    // Some of the game's empty files are followed by 4 stray
                    // bytes. Keep such crumbs, so an unedited copy is exact.
                    let room = self.files[i as usize].span;
                    if room > len && room - len <= 16 {
                        len = room;
                    }
                    if offset + len > self.data_len {
                        return corrupt(format!("\"{}\" runs past the data", self.file_path(i)));
                    }
                    r.seek_relative(-(info.header_len() as i64))?;
                    if copy(&mut r.by_ref().take(len), w, cancel, Some(done))? != len {
                        return corrupt("file data ends too early");
                    }
                    moved.insert(*offset, pos);
                    offsets.insert(i, pos);
                    pos += len;
                }
            }
        }
        w.seek(SeekFrom::Start(20))?;
        w.write_all(&pos.to_le_bytes())?;
        w.seek(SeekFrom::Start(DATA_START + pos))?;
        let mut chunk = |kind: u32, body: &[u8]| -> io::Result<()> {
            w.write_all(&kind.to_le_bytes())?;
            w.write_all(&(body.len() as u64).to_le_bytes())?;
            w.write_all(body)
        };
        chunk(0, &self.encode_tree(false, &offsets))?;
        chunk(1, &self.encode_tree(true, &offsets))?;
        chunk(3, &self.encode_names()?)?;
        for (kind, body) in &self.extra_chunks {
            chunk(*kind, body)?;
        }
        w.flush()?;
        Ok(())
    }

    /// Save to `target`: write a temporary file next to it, check it, then swap
    /// it in with one atomic rename. The old file survives any failure.
    pub fn save(
        &self,
        target: &Path,
        backup: bool,
        cancel: &AtomicBool,
        done: &AtomicU64,
    ) -> Result<()> {
        if self.unlocked_by().is_some() && self.path().is_some_and(|p| same_path(p, target)) {
            return Err(ArcError::Invalid(
                "A protected update can't be replaced by an ordinary archive. Save it under another name".into(),
            ));
        }
        let mut tmp = target.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        // Someone else's file of that name is never overwritten.
        let file = File::options().write(true).create_new(true).open(&tmp).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                ArcError::Invalid(format!(
                    "{} already exists (left over from an interrupted save?). Move or delete it, then save again",
                    tmp.display()
                ))
            } else {
                e.into()
            }
        })?;
        let result = (|| -> Result<()> {
            let mut w = BufWriter::with_capacity(1 << 20, file);
            self.write_to(&mut w, cancel, done)?;
            let f = w.into_inner().map_err(|e| e.into_error())?;
            f.sync_all()?;
            drop(f);
            self.verify_saved(&tmp)?;
            if target.exists() {
                // Saving over the source: make sure nobody changed it meanwhile.
                if let Some(o) = self.origin.as_ref().filter(|o| same_path(&o.path, target)) {
                    o.open()?;
                }
                if backup {
                    make_backup(target)?;
                }
            }
            std::fs::rename(&tmp, target)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    /// Read the archive back from where it was saved. Sizes that are already
    /// known are carried over, so they don't have to be read again.
    pub fn reopened(&self, path: &Path) -> Result<Self> {
        let mut back = Self::open(path, self.uid)?;
        let (old, new) = (self.files_in_tree_order(), back.files_in_tree_order());
        if old.len() == new.len() {
            for (o, n) in old.iter().zip(&new) {
                back.files[*n as usize].info = self.files[*o as usize].info;
                back.files[*n as usize].format = self.files[*o as usize].format;
            }
        }
        Ok(back)
    }

    /// Re-open what was just written and compare its file list with ours.
    fn verify_saved(&self, path: &Path) -> Result<()> {
        let back = Self::open(path, self.uid)?;
        let list = |a: &Self| {
            let mut v: Vec<(u64, u64, u64)> = a
                .files_in_tree_order()
                .iter()
                .map(|i| {
                    let f = &a.files[*i as usize];
                    (a.dirs[f.parent as usize].h16, f.h16, f.h8)
                })
                .collect();
            v.sort_unstable();
            v
        };
        if list(self) != list(&back) {
            return corrupt("the check after writing failed; the original was left alone");
        }
        Ok(())
    }
}

const UNMATCHED: &str = "Some entries have no name in either table";

impl FileNode {
    pub fn offset(&self) -> Option<u64> {
        match self.data {
            Data::Original { offset } => Some(offset),
            Data::New(_) | Data::Disk(_) => None,
        }
    }
}

fn first_offset(n: &RawNode) -> Option<u64> {
    let own = n.files.iter().map(|f| f.1).min();
    let sub = n.dirs.iter().filter_map(first_offset).min();
    own.into_iter().chain(sub).min()
}

fn make_backup(target: &Path) -> Result<()> {
    let mut bak = target.as_os_str().to_owned();
    bak.push(".bak");
    let mut next = bak.clone();
    next.push(".new");
    let _ = std::fs::remove_file(&next);
    // A hard link is instant even for huge files; copy where links don't work.
    if std::fs::hard_link(target, &next).is_err() {
        std::fs::copy(target, &next)?;
    }
    std::fs::rename(&next, &bak)?;
    Ok(())
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub fn file_title(p: &Path) -> String {
    p.file_name().map_or_else(|| "archive.arc".into(), |n| n.to_string_lossy().into_owned())
}

/// Names are stored in lowercase; separators can't be part of one.
fn check_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." {
        return Err(ArcError::Invalid("Please enter a name".into()));
    }
    if n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || n.chars().any(char::is_control) {
        return Err(ArcError::Invalid("A name can't contain / \\ : * ? \" < > |".into()));
    }
    Ok(n.to_ascii_lowercase())
}

fn copy(
    r: &mut impl Read,
    w: &mut impl Write,
    cancel: &AtomicBool,
    done: Option<&AtomicU64>,
) -> Result<u64> {
    let mut buf = vec![0u8; 1 << 17];
    let mut total = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ArcError::Cancelled);
        }
        let n = match r.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        w.write_all(&buf[..n])?;
        total += n as u64;
        if let Some(d) = done {
            d.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
}

/// The raw footer chunks of an archive, for checks that compare bytes.
pub fn raw_chunks(path: &Path) -> Result<Vec<(u32, Vec<u8>)>> {
    let mut f = File::open(path)?;
    let mut h = [0u8; 28];
    f.read_exact(&mut h)?;
    let at = DATA_START + u64::from_le_bytes(h[20..28].try_into().unwrap());
    f.seek(SeekFrom::Start(at))?;
    let mut rest = vec![];
    f.read_to_end(&mut rest)?;
    let mut c = Cursor { b: &rest, p: 0 };
    let mut out = vec![];
    while c.p < rest.len() {
        let kind = c.u32()?;
        let len = c.u64()? as usize;
        let Some(body) = c.p.checked_add(len).and_then(|e| rest.get(c.p..e)) else {
            return corrupt("a table is longer than the file");
        };
        c.p += len;
        out.push((kind, body.to_vec()));
    }
    Ok(out)
}
