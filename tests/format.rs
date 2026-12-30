//! Writer and reader against each other, on made-up archives.

use std::collections::HashSet;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc as Shared;
use std::sync::atomic::{AtomicBool, AtomicU64};

use arcsplorer::arc::*;
use arcsplorer::transfer::{self, Compress, Existing, Layout};

const NO: AtomicBool = AtomicBool::new(false);
const ZERO: AtomicU64 = AtomicU64::new(0);

/// An empty folder of its own for each test, removed at the end.
struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("arcsplorer-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn noise(n: usize) -> Vec<u8> {
    let mut x = 0x1234_5678_9abc_def1u64;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn contents() -> Vec<(&'static str, Vec<u8>, bool)> {
    vec![
        ("script/a/b/deep.ks", "*top\r\n@call\r\n".repeat(500).into_bytes(), true),
        ("script/a/empty.txt", vec![], true),
        ("script/empty_stored.txt", vec![], false),
        ("sound/voice.ogg", noise(70_000), false),
        ("sound/noise.bin", noise(5_000), true), // zlib doesn't help: stored
        ("root.txt", b"at the top".to_vec(), false),
        ("menu/\u{57fa}\u{672c}.menu", vec![7; 3000], true),
    ]
}

fn sample() -> Archive {
    let mut a = Archive::new_empty(1, "sample.arc");
    for (path, data, zip) in contents() {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let d = a.ensure_dir(0, dir).unwrap();
        a.put_file(d, name, encode_block(&data, zip).unwrap().into()).unwrap();
    }
    a.ensure_dir(0, "nothing/here").unwrap();
    a
}

fn check_contents(a: &Archive) {
    assert_eq!(a.files.iter().filter(|f| f.alive).count(), contents().len());
    for (path, data, _) in contents() {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let f = a.child_file(a.find_dir(dir).unwrap(), name).unwrap();
        assert_eq!(a.read_file(f, u64::MAX).unwrap().1, data, "{path}");
        assert_eq!(a.file_path(f), path);
    }
}

fn bytes(a: &Archive) -> Vec<u8> {
    let mut c = Cursor::new(vec![]);
    a.write_to(&mut c, &NO, &ZERO).unwrap();
    c.into_inner()
}

#[test]
fn hashes() {
    // Zero bytes leave the FNV basis; folding: 84222325 ^ cbf29ce4 = 4fd0bfc1.
    assert_eq!(hash_utf16(""), 0xcbf2_9ce4_4fd0_bfc1);
    assert_eq!(hash_utf8(""), 0xcbf2_9ce4_4fd0_bfc1);
    // FNV-1a 64 of "foobar" is the published 85944171f73967e8.
    assert_eq!(hash_utf8("foobar"), 0x8594_4171_72ad_2699);
    assert_eq!(hash_utf8("FooBar"), hash_utf8("foobar"));
    assert_eq!(hash_utf16("Body001.TEX"), hash_utf16("body001.tex"));
    // Only A-Z is lowered.
    assert_ne!(hash_utf16("\u{c4}"), hash_utf16("\u{e4}"));
}

#[test]
fn round_trip() {
    let t = Temp::new("round");
    let p = t.at("sample.arc");
    sample().save(&p, false, &NO, &ZERO).unwrap();
    assert!(!t.at("sample.arc.tmp").exists());
    let a = Archive::open(&p, 2).unwrap();
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
    assert_eq!(a.version(), DEFAULT_VERSION);
    assert!(a.find_dir("nothing/here").is_some());
    check_contents(&a);

    // Methods, sizes and the 12-byte form of empty files.
    let mut infos = a.read_infos(&NO).unwrap();
    infos.sort_by_key(|i| i.0);
    assert_eq!(infos.len(), contents().len());
    for (i, info, _) in infos {
        let f = &a.files[i as usize];
        assert_eq!(f.span, info.encoded_len(), "{}", f.name);
        let want = match &*f.name {
            "deep.ks" | "\u{57fa}\u{672c}.menu" => 1,
            _ => 0,
        };
        assert_eq!(info.method, want, "{}", f.name);
        if f.name.contains("empty") {
            assert_eq!((info.raw, f.span), (0, 12));
        }
    }
}

#[test]
fn unmodified_archive_is_reproduced_exactly() {
    let t = Temp::new("same");
    let p = t.at("sample.arc");
    sample().save(&p, false, &NO, &ZERO).unwrap();
    let original = std::fs::read(&p).unwrap();
    assert_eq!(bytes(&Archive::open(&p, 2).unwrap()), original);
}

/// The game's archives differ from the editor's in three ways: leftover bytes in
/// the folder records, data in another order, and unknown chunks may appear.
#[test]
fn oddities_survive() {
    let t = Temp::new("odd");
    let p = t.at("odd.arc");
    let mut a = sample();
    a.header[8..12].copy_from_slice(&1001u32.to_le_bytes());
    a.extra_chunks.push((7, Shared::new(b"mystery".to_vec())));
    for (i, d) in a.dirs.iter_mut().enumerate() {
        (d.pad16, d.pad8) = (i as u32 * 77, i as u32 * 99);
    }
    let ordered = bytes(&a);

    // Rewrite the data in reverse order and point the tables at it.
    std::fs::write(&p, &ordered).unwrap();
    let src = Archive::open(&p, 1).unwrap();
    let mut data = vec![];
    let mut offsets = std::collections::HashMap::new();
    for i in src.files_in_tree_order().into_iter().rev() {
        let f = &src.files[i as usize];
        let at = (DATA_START + f.offset().unwrap()) as usize;
        offsets.insert(i, data.len() as u64);
        data.extend_from_slice(&ordered[at..at + f.span as usize]);
    }
    let mut odd = ordered[..28].to_vec();
    odd.extend(&data);
    for (kind, body) in raw_chunks(&p).unwrap() {
        let body = match kind {
            0 => src.encode_tree(false, &offsets),
            1 => src.encode_tree(true, &offsets),
            _ => body,
        };
        odd.extend(kind.to_le_bytes());
        odd.extend((body.len() as u64).to_le_bytes());
        odd.extend(body);
    }
    std::fs::write(&p, &odd).unwrap();

    let a = Archive::open(&p, 2).unwrap();
    assert_eq!(a.version(), [1001, 4, 2]);
    assert!(a.warnings.iter().any(|w| w.contains("1001")));
    check_contents(&a);
    assert!(bytes(&a) == odd, "the copy differs");
}

#[test]
fn editing() {
    let t = Temp::new("edit");
    let p = t.at("e.arc");
    sample().save(&p, false, &NO, &ZERO).unwrap();
    let mut a = Archive::open(&p, 1).unwrap();
    let sound = a.find_dir("sound").unwrap();
    let voice = a.child_file(sound, "voice.ogg").unwrap();
    let untouched = a.child_file(0, "root.txt").unwrap();

    // Replace (any case), add, rename, delete, new folder.
    let (i, replaced) = a.put_file(sound, "VOICE.OGG", encode_block(b"new", false).unwrap().into()).unwrap();
    assert_eq!((i, replaced), (voice, true));
    let up = a.add_dir(0, "Extra").unwrap();
    assert!(a.add_dir(0, "extra").is_err());
    a.put_file(up, "X.Txt", encode_block(b"hi", true).unwrap().into()).unwrap();
    a.rename_file(untouched, "Renamed.txt").unwrap();
    a.rename_dir(sound, "audio").unwrap();
    assert!(a.rename_file(untouched, "a/b").is_err());
    let gone = a.find_dir("script/a").unwrap();
    a.delete_dir(gone);
    assert!(a.dirty);

    a.save(&p, true, &NO, &ZERO).unwrap();
    let b = a.reopened(&p).unwrap();
    let mut paths: Vec<_> = b.files_in_tree_order().iter().map(|i| b.file_path(*i)).collect();
    paths.sort();
    assert_eq!(
        paths,
        ["audio/noise.bin", "audio/voice.ogg", "extra/x.txt", "menu/\u{57fa}\u{672c}.menu", "renamed.txt", "script/empty_stored.txt"]
    );
    let f = b.child_file(b.find_dir("audio").unwrap(), "voice.ogg").unwrap();
    assert_eq!(b.read_file(f, 99).unwrap().1, b"new");
    // The backup is the archive as it was.
    check_contents(&Archive::open(&t.at("e.arc.bak"), 3).unwrap());
}

#[test]
fn a_failed_save_leaves_the_original_alone() {
    let t = Temp::new("fail");
    let p = t.at("f.arc");
    sample().save(&p, false, &NO, &ZERO).unwrap();
    let a = Archive::open(&p, 1).unwrap();
    let before = std::fs::read(&p).unwrap();

    let r = a.save(&p, true, &AtomicBool::new(true), &ZERO);
    assert!(matches!(r, Err(ArcError::Cancelled)));
    assert_eq!(std::fs::read(&p).unwrap(), before);
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 1, "nothing is left behind");

    // The file was changed by somebody else: refuse instead of mixing the two.
    std::fs::write(&p, [&before[..], b"x"].concat()).unwrap();
    assert!(matches!(a.save(&p, false, &NO, &ZERO), Err(ArcError::Changed(_))));
}

#[test]
fn damaged_files_are_refused_without_a_crash() {
    let t = Temp::new("bad");
    let p = t.at("b.arc");
    let good = bytes(&sample());
    let footer = 28 + u64::from_le_bytes(good[20..28].try_into().unwrap()) as usize;
    std::fs::write(&p, b"warp\xe8\x03\0\0").unwrap();
    assert!(matches!(Archive::open(&p, 1), Err(ArcError::Corrupt(_))));
    std::fs::write(&p, b"hello").unwrap();
    assert!(matches!(Archive::open(&p, 1), Err(ArcError::NotArc)));
    for cut in (footer..good.len()).step_by(37) {
        std::fs::write(&p, &good[..cut]).unwrap();
        let _ = Archive::open(&p, 1);
    }
    for at in (footer..good.len()).step_by(3) {
        let mut b = good.clone();
        b[at] ^= 0xFF;
        std::fs::write(&p, &b).unwrap();
        if let Ok(a) = Archive::open(&p, 1) {
            for i in 0..a.files.len() as u32 {
                let _ = a.read_file(i, 1 << 20);
            }
        }
    }
}

#[test]
fn export_and_import() {
    let t = Temp::new("transfer");
    let (a, b) = (Shared::new(sample()), Shared::new({
        let mut b = sample();
        b.uid = 2;
        b
    }));
    let items: Vec<_> = [&a, &b]
        .into_iter()
        .flat_map(|a| a.files_in_tree_order().into_iter().map(move |i| (a.clone(), i)))
        .collect();
    let n = items.len();
    let out = t.at("out");
    let r = transfer::export(&items, &out, Layout::Keep, Existing::Rename, false, &NO, &ZERO);
    assert_eq!((r.done, r.errors.len()), (n, 0));
    // Same-named archives stay apart.
    for root in ["sample", "sample_2"] {
        for (path, data, _) in contents() {
            assert_eq!(std::fs::read(out.join(root).join(path)).unwrap(), data);
        }
    }
    let r = transfer::export(&items, &out, Layout::Keep, Existing::Skip, false, &NO, &ZERO);
    assert_eq!((r.done, r.skipped), (0, n));
    let r = transfer::export(&items, &out, Layout::Keep, Existing::Overwrite, false, &NO, &ZERO);
    assert_eq!(r.done, n);

    let flat = t.at("flat");
    transfer::export(&items, &flat, Layout::Flat, Existing::Rename, false, &NO, &ZERO);
    let names: HashSet<String> = std::fs::read_dir(&flat)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), n);
    assert!(names.contains("voice.ogg") && names.contains("voice_2.ogg"));

    // And back in again.
    let (files, errors) = transfer::collect(&[out.join("sample")], true);
    assert!(errors.is_empty());
    let (blocks, errors) = transfer::load(files, Compress::Auto, &NO, &ZERO).unwrap();
    assert!(errors.is_empty());
    let mut c = Archive::new_empty(3, "back.arc");
    for (f, block) in blocks {
        let d = c.ensure_dir(0, &f.dir).unwrap();
        c.put_file(d, &f.name, block).unwrap();
    }
    check_contents(&c);
}

#[test]
fn spooled_blocks() {
    let spool = Shared::new(Spool::new().unwrap());
    let mut a = Archive::new_empty(1, "s.arc");
    let (x, y) = (noise(300_000), b"text ".repeat(9000));
    let first = spool.add(&encode_block(&x, false).unwrap()).unwrap();
    a.put_file(0, "x", first).unwrap();
    a.put_file(0, "y", spool.add(&encode_block(&y, true).unwrap()).unwrap()).unwrap();
    let t = Temp::new("spool");
    a.save(&t.at("s.arc"), false, &NO, &ZERO).unwrap();
    let b = Archive::open(&t.at("s.arc"), 1).unwrap();
    assert_eq!(b.read_file(b.child_file(0, "x").unwrap(), u64::MAX).unwrap().1, x);
    assert_eq!(b.read_file(b.child_file(0, "y").unwrap(), u64::MAX).unwrap().1, y);
}

#[test]
fn folders_like_archives() {
    let t = Temp::new("folder");
    let root = t.at("Mod");
    std::fs::create_dir_all(root.join("My Dress/tex")).unwrap();
    std::fs::write(root.join("My Dress/A.menu"), "menu").unwrap();
    std::fs::write(root.join("My Dress/tex/B.tex"), noise(5000)).unwrap();
    std::fs::write(root.join("read me.txt"), "text ".repeat(100)).unwrap();

    let mut a = Archive::open_folder(&root, 1, &NO).unwrap();
    assert_eq!((&*a.title, a.files.len()), ("Mod", 3));
    let dir = a.find_dir("my dress").unwrap();
    let menu = a.child_file(dir, "a.MENU").unwrap();
    assert_eq!(a.file_path(menu), "My Dress/A.menu");
    assert_eq!(a.read_file(menu, 99).unwrap().1, b"menu");

    // Only what changed is written, and the spelling stays.
    a.put_file(dir, "a.menu", encode_block(b"changed", true).unwrap().into()).unwrap();
    let new = a.ensure_dir(0, "New Stuff").unwrap();
    a.put_file(new, "C.txt", encode_block(b"new", false).unwrap().into()).unwrap();
    let old = std::fs::metadata(root.join("My Dress/tex/B.tex")).unwrap().modified().unwrap();
    a.save_folder(true, &NO, &ZERO).unwrap();
    assert_eq!(std::fs::read(root.join("My Dress/A.menu")).unwrap(), b"changed");
    assert_eq!(std::fs::read(root.join("My Dress/A.menu.bak")).unwrap(), b"menu");
    assert_eq!(std::fs::read(root.join("New Stuff/C.txt")).unwrap(), b"new");
    assert_eq!(std::fs::metadata(root.join("My Dress/tex/B.tex")).unwrap().modified().unwrap(), old);
    let names: Vec<_> = std::fs::read_dir(root.join("My Dress")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 3, "{names:?}");

    // Packed into an archive.
    let p = t.at("packed.arc");
    Archive::open_folder(&root, 1, &NO).unwrap().save(&p, false, &NO, &ZERO).unwrap();
    let b = Archive::open(&p, 2).unwrap();
    let f = b.child_file(b.find_dir("my dress/tex").unwrap(), "b.tex").unwrap();
    assert_eq!(b.file_path(f), "my dress/tex/b.tex");
    assert_eq!(b.read_file(f, u64::MAX).unwrap().1, noise(5000));
}
