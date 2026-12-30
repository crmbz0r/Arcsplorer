//! `.menu` files: what the game's clothing editor offers, and how it is put on.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc as Shared;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;

use crate::arc::{Archive, FileNode};
use crate::search::{Opened, Row};
use crate::tex::Reader;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Menu {
    pub version: i32,
    pub path: String,
    pub name: String,
    pub category: String,
    /// Line breaks are written as "《改行》" in the file.
    pub description: String,
    /// The commands, each with its arguments.
    pub commands: Vec<Vec<String>>,
}

pub const BREAK: &str = "《改行》";

pub fn parse_menu(b: &[u8]) -> Option<Menu> {
    let mut r = Reader::new(b);
    if r.string()? != "CM3D2_MENU" {
        return None;
    }
    let mut m = Menu {
        version: r.i32()?,
        path: r.string()?,
        name: r.string()?,
        category: r.string()?,
        description: r.string()?,
        commands: vec![],
    };
    let len: usize = r.i32()?.try_into().ok()?;
    let mut r = Reader::new(r.bytes(len)?);
    loop {
        let n = r.bytes(1)?[0];
        if n == 0 {
            return Some(m);
        }
        m.commands.push((0..n).map(|_| r.string()).collect::<Option<_>>()?);
    }
}

pub fn put(out: &mut Vec<u8>, s: &str) {
    let mut n = s.len();
    while n > 0x7F {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
    out.extend_from_slice(s.as_bytes());
}

impl Menu {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![];
        put(&mut out, "CM3D2_MENU");
        out.extend(self.version.to_le_bytes());
        for s in [&self.path, &self.name, &self.category, &self.description] {
            put(&mut out, s);
        }
        let mut body = vec![];
        for c in self.commands.iter().filter(|c| !c.is_empty()) {
            let n = c.len().min(255);
            body.push(n as u8);
            c[..n].iter().for_each(|s| put(&mut body, s));
        }
        body.push(0);
        out.extend((body.len() as i32).to_le_bytes());
        out.extend(body);
        out
    }

    /// First argument of the first command of that name.
    pub fn value(&self, command: &str) -> Option<&str> {
        let c = self.commands.iter().find(|c| c[0].eq_ignore_ascii_case(command))?;
        c.get(1).map(String::as_str)
    }
    /// File name of the icon.
    pub fn icon(&self) -> Option<&str> {
        self.value("icons").or_else(|| self.value("icon")).filter(|s| !s.is_empty())
    }
}

// ---------------------------------------------------------------- items

/// What the item browser shows about one menu file.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub file: u32,
    pub name: String,
    pub category: String,
    /// The icon's texture.
    pub icon: Option<Row>,
    icon_name: Option<String>,
}

/// The items of one archive, with the state of the archive they were read from.
pub struct ArcItems {
    pub arc: Shared<Archive>,
    pub items: Shared<HashMap<u32, Item>>,
}

pub type Items = HashMap<u32, Shared<ArcItems>>;

/// Read all menus. Whatever didn't change since `old` isn't read again.
pub fn read_items(open: &[Opened], old: &Items, cancel: &AtomicBool, done: &AtomicU64) -> Items {
    let is_menu = |f: &FileNode| f.alive && f.ext().eq_ignore_ascii_case("menu");
    let fresh = |o: &Opened| -> HashMap<u32, Item> {
        let before = old.get(&o.arc.uid);
        let known = |i: u32| {
            let b = before?;
            let f = b.arc.files.get(i as usize)?;
            f.data.same_as(&o.arc.files[i as usize].data).then(|| b.items.get(&i).cloned())?
        };
        let list: Vec<u32> =
            (0..o.arc.files.len() as u32).filter(|i| is_menu(&o.arc.files[*i as usize])).collect();
        let read = |i: &u32| -> Option<(u32, Item)> {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            done.fetch_add(1, Ordering::Relaxed);
            if let Some(item) = known(*i) {
                return Some((*i, item));
            }
            let m = parse_menu(&o.arc.read_file(*i, 4 << 20).ok()?.1)?;
            let icon_name = m.icon().map(str::to_lowercase);
            let (name, category) = (m.name, m.category.to_lowercase());
            Some((*i, Item { file: *i, name, category, icon: None, icon_name }))
        };
        list.par_iter().filter_map(read).collect()
    };
    let mut all: Vec<(&Opened, HashMap<u32, Item>)> = open.par_iter().map(|o| (o, fresh(o))).collect();

    // One pass over all files finds all icons.
    let wanted: HashSet<&str> =
        all.iter().flat_map(|(_, m)| m.values().filter_map(|i| i.icon_name.as_deref())).collect();
    let hits: Vec<(String, Row)> = open
        .par_iter()
        .flat_map_iter(|o| {
            let wanted = &wanted;
            o.arc.files.iter().enumerate().filter(|(_, f)| f.alive).filter_map(move |(i, f)| {
                if !f.ext().eq_ignore_ascii_case("tex") {
                    return None;
                }
                let name = f.name.to_lowercase();
                wanted.contains(&*name).then_some((name, Row { arc: o.arc.uid, file: i as u32 }))
            })
        })
        .collect();
    let mut places: HashMap<String, Vec<Row>> = HashMap::new();
    for (n, r) in hits {
        places.entry(n).or_default().push(r);
    }
    all.par_iter_mut().for_each(|(o, m)| {
        for i in m.values_mut() {
            let list = i.icon_name.as_ref().and_then(|n| places.get(n));
            // An icon in the same archive is the right one if there are several.
            i.icon = list.and_then(|l| l.iter().find(|r| r.arc == o.arc.uid).or(l.first())).copied();
        }
    });
    all.into_iter()
        .map(|(o, m)| (o.arc.uid, Shared::new(ArcItems { arc: o.arc.clone(), items: Shared::new(m) })))
        .collect()
}

/// Result of a search among the items.
pub struct Found {
    pub rows: Vec<Row>,
    /// Category and number of matches in it, sorted by name.
    pub categories: Vec<(String, usize)>,
}

/// `rows`: menus that match by file name; `words`: plain search words that may
/// match the item name instead.
pub fn find_items(
    items: &Items,
    menus: &[Row],
    by_file: &HashSet<Row>,
    words: Option<&[String]>,
    category: Option<&str>,
    without_icon: bool,
) -> Found {
    let get = |r: &Row| items.get(&r.arc).and_then(|a| a.items.get(&r.file));
    let hits: Vec<(Row, &Item)> = menus
        .par_iter()
        .filter_map(|r| get(r).map(|i| (*r, i)))
        .filter(|(_, i)| without_icon || i.icon_name.is_some())
        .filter(|(r, i)| {
            by_file.contains(r)
                || words.is_some_and(|w| {
                    let name = i.name.to_lowercase();
                    w.iter().all(|w| name.contains(&**w))
                })
        })
        .collect();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, i) in &hits {
        *count.entry(&i.category).or_default() += 1;
    }
    let categories = count.into_iter().map(|(c, n)| (c.to_owned(), n)).collect();
    let rows = hits.into_iter().filter(|(_, i)| category.is_none_or(|c| c == i.category)).map(|h| h.0);
    Found { rows: rows.collect(), categories }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arc::encode_block;

    fn menu(name: &str, category: &str, icon: Option<&str>) -> Menu {
        let mut commands = vec![vec!["name".into(), name.into()], vec!["end".into()]];
        if let Some(i) = icon {
            commands.push(vec!["icons".into(), i.into()]);
        }
        Menu { version: 1000, path: "a".into(), name: name.into(), category: category.into(), description: "x".repeat(200), commands }
    }

    #[test]
    fn there_and_back() {
        let m = menu("ドレス", "wear", Some("i.tex"));
        let b = m.to_bytes();
        assert_eq!(parse_menu(&b).unwrap(), m);
        // Left-overs behind the end, as some mods have them, are ignored.
        assert_eq!(parse_menu(&[&b[..], b"junk"].concat()).unwrap(), m);
        for n in 0..b.len() {
            assert!(parse_menu(&b[..n]).is_none(), "{n}");
        }
    }

    #[test]
    fn items() {
        let put = |a: &mut Archive, n: &str, b: Vec<u8>| {
            a.put_file(0, n, encode_block(&b, true).unwrap().into()).unwrap().0
        };
        let (mut a, mut b) = (Archive::new_empty(1, "a.arc"), Archive::new_empty(2, "b.arc"));
        put(&mut a, "one.menu", menu("Red Dress", "Wear", Some("I.tex")).to_bytes());
        put(&mut a, "two.menu", menu("Shoes", "shoes", None).to_bytes());
        put(&mut a, "bad.menu", b"nonsense".to_vec());
        put(&mut b, "three.menu", menu("Hat", "wear", Some("i.tex")).to_bytes());
        let icon = put(&mut b, "i.tex", vec![1]);
        let open = [Opened::new(a), Opened::new(b)];
        let (no, n) = (AtomicBool::new(false), AtomicU64::new(0));
        let items = read_items(&open, &Items::new(), &no, &n);
        assert_eq!(items[&1].items[&0].icon, Some(Row { arc: 2, file: icon }));

        let menus: Vec<Row> = [(1, 0), (1, 1), (1, 2), (2, 0)].map(|(arc, file)| Row { arc, file }).to_vec();
        let find = |by_file: &[Row], word: Option<&str>, cat, bare| {
            let words = word.map(|w| vec![w.to_owned()]);
            let f = find_items(&items, &menus, &by_file.iter().copied().collect(), words.as_deref(), cat, bare);
            (f.rows, f.categories)
        };
        let all = find(&menus, None, None, true);
        assert_eq!(all.0.len(), 3);
        assert_eq!(all.1, [("shoes".into(), 1), ("wear".into(), 2)]);
        assert_eq!(find(&menus, None, Some("wear"), true).0, [menus[0], menus[3]]);
        assert_eq!(find(&menus, None, None, false).0, [menus[0], menus[3]]);
        assert_eq!(find(&[], Some("dress"), None, true).0, [menus[0]]);

        // After an edit only the changed menu is read again.
        let mut a = (*open[0].arc).clone();
        put(&mut a, "one.menu", menu("Blue Dress", "wear", None).to_bytes());
        let again = read_items(&[Opened::new(a), open[1].clone()], &items, &no, &n);
        assert_eq!(again[&1].items[&0].name, "Blue Dress");
        assert_eq!(again[&1].items[&1], items[&1].items[&1]);
    }
}
