//! `warp` archives: the game's updates. Inside is an ordinary `.arc`, but its
//! first 64 KB are encrypted with a key made from the start of another archive,
//! the one that the update belongs to.
//!
//! ```text
//! "warp", u32 1000
//! u32 length, encrypted name of the other archive
//! u64 length of the ordinary archive
//! u32 length, encrypted start of the ordinary archive
//! the rest of it, as it is
//! ```
//!
//! An encrypted part is AES-128-CBC data followed by 5 bytes that give the IV.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use aes::Aes128;
use aes::cipher::{BlockDecrypt, KeyInit};

/// The key for the name is the same in every file.
const NAME_KEY: [u8; 16] = [
    0x57, 0x79, 0xB9, 0xEC, 0x53, 0xD8, 0x48, 0x9F, 0xA9, 0x13, 0x00, 0xC5, 0x03, 0xB3, 0x56, 0x96,
];
/// How much of the other archive goes into the key.
pub const SEED_LEN: usize = 2048;
const IV_LEN: usize = 5;

fn initial_vector(seed: [u8; IV_LEN]) -> [u8; 16] {
    let last = u32::from_le_bytes([seed[1], seed[2], seed[3], seed[4]]) ^ 0xBFBF_BFBF;
    let mut s = [0x075B_CD15u32, 0x159A_55E5, 0x1F12_3BB5, last];
    for _ in 0..4 {
        let n = s[0] ^ (s[0] << 11);
        let next = n ^ s[3] ^ ((n ^ (s[3] >> 11)) >> 8);
        s = [s[1], s[2], s[3], next];
    }
    words(s)
}

fn words(w: [u32; 4]) -> [u8; 16] {
    let mut out = [0; 16];
    for (o, w) in out.chunks_exact_mut(4).zip(w) {
        o.copy_from_slice(&w.to_le_bytes());
    }
    out
}

fn key_from(seed: &[u8]) -> [u8; 16] {
    let h = crc32fast::hash(seed).swap_bytes();
    let r = h ^ (h << 11);
    let a = h ^ (h >> 19) ^ 0xD9EA_5670;
    let b = a ^ (a >> 19) ^ 0xC7F2_4898;
    let c = b ^ (b >> 19) ^ 0x8E41_5C26;
    let d = c ^ r ^ ((r ^ (c >> 11)) >> 8);
    words([a, b, c, d])
}

/// Decrypt `data` (with its 5 extra bytes) in place. None = wrong length.
fn decrypt(mut data: Vec<u8>, key: &[u8; 16]) -> Option<Vec<u8>> {
    let len = data.len().checked_sub(IV_LEN).filter(|n| n % 16 == 0)?;
    let mut before = initial_vector(data[len..].try_into().ok()?);
    data.truncate(len);
    let aes = Aes128::new(key.into());
    for block in data.chunks_exact_mut(16) {
        let coded: [u8; 16] = (&*block).try_into().ok()?;
        aes.decrypt_block(block.into());
        block.iter_mut().zip(before).for_each(|(b, x)| *b ^= x);
        before = coded;
    }
    Some(data)
}

/// The readable part of a warp file: how it is laid out.
#[derive(Clone, Debug)]
pub struct Layout {
    /// File name of the archive that the key is made from.
    pub base: String,
    /// Length of the ordinary archive inside.
    pub len: u64,
    head_at: u64,
    head_len: u32,
}

pub fn read_layout(f: &mut (impl Read + Seek)) -> io::Result<Layout> {
    let bad = |s: &str| io::Error::new(io::ErrorKind::InvalidData, s.to_owned());
    let size = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(8))?;
    let mut n = [0; 4];
    f.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n);
    if n > 4096 {
        return Err(bad("the name of its base archive is damaged"));
    }
    let mut name = vec![0; n as usize];
    f.read_exact(&mut name)?;
    let name = decrypt(name, &NAME_KEY).ok_or_else(|| bad("the name of its base archive is damaged"))?;
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    let (name, _, _) = encoding_rs::SHIFT_JIS.decode(&name[..end]);
    let mut r = [0; 12];
    f.read_exact(&mut r)?;
    let len = u64::from_le_bytes(r[..8].try_into().unwrap());
    let head_len = u32::from_le_bytes(r[8..].try_into().unwrap());
    let head_at = 8 + 4 + n as u64 + 12;
    // The ordinary archive: the head, without its extra bytes, and the rest.
    let most = size.saturating_sub(head_at + IV_LEN as u64);
    if (head_len as usize) < IV_LEN + 16 || head_at + head_len as u64 > size || len > most {
        return Err(bad("its size doesn't fit (incomplete download?)"));
    }
    // Only ever a plain file name: it must not lead to another folder.
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return Err(bad("the name of its base archive is damaged"));
    }
    Ok(Layout { base: name.into_owned(), len, head_at, head_len })
}

/// A layout with the key that opens it.
#[derive(Clone, Debug)]
pub struct Unlocked {
    pub layout: Layout,
    /// Where the base archive was found.
    pub base_path: PathBuf,
    key: [u8; 16],
}

impl Unlocked {
    fn head(&self, f: &mut File) -> io::Result<Vec<u8>> {
        f.seek(SeekFrom::Start(self.layout.head_at))?;
        let mut b = vec![0; self.layout.head_len as usize];
        f.read_exact(&mut b)?;
        decrypt(b, &self.key).ok_or_else(|| io::ErrorKind::InvalidData.into())
    }
}

/// Try the candidates until one opens the archive.
pub fn unlock(f: &mut File, layout: &Layout, candidates: &[PathBuf]) -> Option<Unlocked> {
    candidates.iter().find_map(|p| {
        let mut seed = vec![];
        File::open(p).ok()?.take(SEED_LEN as u64).read_to_end(&mut seed).ok()?;
        let u = Unlocked { layout: layout.clone(), base_path: p.clone(), key: key_from(&seed) };
        u.head(f).ok()?.starts_with(&crate::arc::MAGIC).then_some(u)
    })
}

/// Reads an archive as if it were an ordinary one, protected or not.
pub struct ArcFile {
    file: File,
    warp: Option<Unlocked>,
    /// The decrypted start, once something in it is needed.
    head: Option<Vec<u8>>,
    pos: u64,
}

impl ArcFile {
    pub fn new(file: File, warp: Option<Unlocked>) -> Self {
        Self { file, warp, head: None, pos: 0 }
    }
}

impl Read for ArcFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(w) = &self.warp else { return self.file.read(buf) };
        let l = &w.layout;
        let room = buf.len().min(l.len.saturating_sub(self.pos) as usize);
        let head_len = (l.head_len as usize - IV_LEN) as u64;
        let n = if self.pos < head_len {
            if self.head.is_none() {
                self.head = Some(w.head(&mut self.file)?);
            }
            let head = self.head.as_deref().unwrap_or_default();
            let part = &head[self.pos as usize..];
            let n = room.min(part.len());
            buf[..n].copy_from_slice(&part[..n]);
            n
        } else {
            // The file position is only right after a seek or a plain read.
            let at = l.head_at + IV_LEN as u64 + self.pos;
            self.file.seek(SeekFrom::Start(at))?;
            self.file.read(&mut buf[..room])?
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for ArcFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let Some(w) = &self.warp else { return self.file.seek(to) };
        let pos = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => w.layout.len.checked_add_signed(d),
        };
        self.pos = pos.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

/// Where archives can be found by name, to look up base archives.
#[derive(Default, Clone)]
pub struct Bases {
    known: HashMap<String, Vec<PathBuf>>,
    /// Data folders of the installed games.
    games: Vec<PathBuf>,
}

/// GameData, GameData_20... inside a game's folder.
fn data_folders(game: &Path) -> Vec<PathBuf> {
    let list = std::fs::read_dir(game).into_iter().flatten().flatten();
    list.filter(|d| d.file_name().to_string_lossy().to_lowercase().starts_with("gamedata"))
        .map(|d| d.path())
        .collect()
}

/// Folders of the installed KISS games, as their installers noted them.
pub fn installed_games() -> Vec<PathBuf> {
    let kiss = winreg::HKCU.open_subkey("Software\\KISS");
    let games = kiss.iter().flat_map(|k| {
        k.enum_keys().flatten().filter_map(|name| {
            k.open_subkey(name).ok()?.get_value::<String, _>("InstallPath").ok()
        })
    });
    let mut out: Vec<PathBuf> = games.filter(|p| !p.is_empty()).map(PathBuf::from).collect();
    out.sort();
    out.dedup();
    out
}

impl Bases {
    /// Also look into the games that are installed. COM3D2 can be linked to CM3D2,
    /// and its updates may then belong to archives over there.
    pub fn with_installed_games() -> Self {
        let mut games: Vec<PathBuf> = installed_games().iter().flat_map(|p| data_folders(p)).collect();
        games.sort();
        games.dedup();
        Self { known: HashMap::new(), games }
    }
    pub fn add(&mut self, p: &Path) {
        if let Some(n) = p.file_name() {
            self.known.entry(n.to_string_lossy().to_lowercase()).or_default().push(p.to_path_buf());
        }
    }
    /// The same folder first, then its neighbours (GameData and GameData_20),
    /// then the installed games, then every other known archive of that name.
    pub fn candidates(&self, warp: &Path, base: &str) -> Vec<PathBuf> {
        let mut out = vec![];
        if let Some(dir) = warp.parent() {
            out.push(dir.join(base));
            out.extend(dir.parent().iter().flat_map(|d| data_folders(d)).map(|d| d.join(base)));
        }
        out.extend(self.games.iter().map(|d| d.join(base)));
        out.retain(|p| p.is_file());
        out.extend(self.known.get(&base.to_lowercase()).into_iter().flatten().cloned());
        let mut seen = std::collections::HashSet::new();
        out.retain(|p| p != warp && seen.insert(p.clone()));
        out
    }
}

/// Names of the updates next to `path` whose key is made from it. If its first
/// bytes change, neither the game nor we can open those any more.
pub fn dependents(path: &Path) -> Vec<String> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return vec![] };
    let name = name.to_string_lossy().to_lowercase();
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(dir.parent().iter().flat_map(|d| data_folders(d)).filter(|d| d != dir));
    let mut out = vec![];
    for e in dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("arc")) {
            continue;
        }
        let base = File::open(&p).ok().and_then(|mut f| {
            let mut m = [0; 4];
            f.read_exact(&mut m).ok()?;
            if &m != b"warp" {
                return None;
            }
            read_layout(&mut f).ok()
        });
        if base.is_some_and(|l| l.base.to_lowercase() == name) {
            out.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arc::{ArcError, Archive, encode_block};
    use aes::cipher::BlockEncrypt;
    use std::sync::atomic::{AtomicBool, AtomicU64};

    fn encrypt(mut data: Vec<u8>, key: &[u8; 16], iv: [u8; IV_LEN]) -> Vec<u8> {
        data.resize(data.len().next_multiple_of(16), 0);
        let mut before = initial_vector(iv);
        let aes = Aes128::new(key.into());
        for b in data.chunks_exact_mut(16) {
            b.iter_mut().zip(before).for_each(|(b, x)| *b ^= x);
            aes.encrypt_block((&mut *b).into());
            before = (&*b).try_into().unwrap();
        }
        data.extend(iv);
        data
    }

    fn protect(plain: &[u8], base_name: &str, base: &[u8]) -> Vec<u8> {
        let name = encrypt(base_name.as_bytes().to_vec(), &NAME_KEY, [1, 2, 3, 4, 5]);
        let cut = plain.len().min(65536);
        let head = encrypt(plain[..cut].to_vec(), &key_from(&base[..base.len().min(SEED_LEN)]), [9, 8, 7, 6, 5]);
        let mut v = b"warp".to_vec();
        v.extend(1000u32.to_le_bytes());
        v.extend((name.len() as u32).to_le_bytes());
        v.extend(name);
        v.extend((plain.len() as u64).to_le_bytes());
        v.extend((head.len() as u32).to_le_bytes());
        v.extend(head);
        v.extend(&plain[cut..]);
        v
    }

    fn archive(sizes: &[usize]) -> Vec<u8> {
        let mut a = Archive::new_empty(1, "x.arc");
        for (i, n) in sizes.iter().enumerate() {
            let data: Vec<u8> = (0..*n).map(|b| (b * 7 + i) as u8).collect();
            a.put_file(0, &format!("f{i}.bin"), encode_block(&data, false).unwrap().into()).unwrap();
        }
        let mut c = io::Cursor::new(vec![]);
        a.write_to(&mut c, &AtomicBool::new(false), &AtomicU64::new(0)).unwrap();
        c.into_inner()
    }

    #[test]
    fn protected_updates() {
        let dir = std::env::temp_dir().join(format!("arcsplorer-warp-{}", std::process::id()));
        let data = dir.join("GameData");
        std::fs::create_dir_all(&data).unwrap();
        let (no, zero) = (AtomicBool::new(false), AtomicU64::new(0));
        let base = archive(&[5000]);
        let up = data.join("up_2.arc");
        // Smaller than the encrypted part, and files on both sides of its end.
        for sizes in [&[100, 30][..], &[40_000, 50_000, 90_000, 5]] {
            let plain = archive(sizes);
            std::fs::write(&up, protect(&plain, "up.arc", &base)).unwrap();
            let _ = std::fs::remove_file(data.join("up.arc"));
            match Archive::open(&up, 1) {
                Err(ArcError::Locked { base, found }) => assert_eq!((&*base, found), ("up.arc", false)),
                r => panic!("{r:?}"),
            }
            std::fs::write(data.join("up.arc"), archive(&[4000])).unwrap();
            assert!(matches!(Archive::open(&up, 1), Err(ArcError::Locked { found: true, .. })));

            std::fs::write(data.join("up.arc"), &base).unwrap();
            let mut a = Archive::open(&up, 1).unwrap();
            assert_eq!(a.unlocked_by(), Some(&*data.join("up.arc")));
            for (i, n) in sizes.iter().enumerate() {
                let f = a.child_file(0, &format!("f{i}.bin")).unwrap();
                let want: Vec<u8> = (0..*n).map(|b| (b * 7 + i) as u8).collect();
                assert!(a.read_file(f, u64::MAX).unwrap().1 == want);
            }
            let mut c = io::Cursor::new(vec![]);
            a.write_to(&mut c, &no, &zero).unwrap();
            assert!(c.into_inner() == plain, "the ordinary archive inside, byte for byte");

            // Never over the protected file, but fine under another name.
            a.dirty = true;
            let before = std::fs::read(&up).unwrap();
            assert!(a.save(&up, false, &no, &zero).is_err());
            assert!(std::fs::read(&up).unwrap() == before);
            a.save(&data.join("free.arc"), false, &no, &zero).unwrap();
            assert!(std::fs::read(data.join("free.arc")).unwrap() == plain);
        }
        assert_eq!(dependents(&data.join("UP.arc")), ["up_2.arc"]);
        assert!(dependents(&data.join("free.arc")).is_empty());

        // Damaged files are refused, not a crash.
        let good = std::fs::read(&up).unwrap();
        for n in (0..90).chain([1000, good.len() - 1]) {
            std::fs::write(&up, &good[..n]).unwrap();
            assert!(Archive::open(&up, 1).is_err(), "{n}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
