//! Game files described once and used both ways: the same description reads a file into a tree
//! of fields and writes the tree back, so reading and writing can't drift apart.
//!
//! Each format is a function over a [`Walk`]. Reading, it pulls values from the bytes and builds
//! the tree; writing, it takes the values from the tree and emits the bytes. Values that decide
//! the shape of the file (signatures, versions, type tags, modes, counts) are marked fixed, so an
//! editor can't break the layout; everything else may be changed. Numbers keep their exact bits.
//!
//! Formats: `.pmat`, `.psk`, `.phy`, `.col`, `.anm`, after MeidoSerialization (BSD-3), checked
//! byte for byte on the game's own files.

use crate::menu::put;
use crate::tex::Reader;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    I32(i32),
    F32(f32),
    U8(u8),
    /// Bytes after the end of what is known, kept as they are.
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Field { label: String, val: Val, fixed: bool },
    Group { label: String, items: Vec<Item>, list: bool },
}

impl Item {
    pub fn label(&self) -> &str {
        match self {
            Item::Field { label, .. } | Item::Group { label, .. } => label,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pmat,
    Psk,
    Phy,
    Col,
    Anm,
}

impl Format {
    pub fn for_ext(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "pmat" => Self::Pmat,
            "psk" => Self::Psk,
            "phy" => Self::Phy,
            "col" => Self::Col,
            "anm" => Self::Anm,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Pmat => "Render order of a material",
            Self::Psk => "Skirt physics (panier)",
            Self::Phy => "Hair and cloth physics",
            Self::Col => "Colliders for physics",
            Self::Anm => "Animation",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub format: Format,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy)]
enum Kind {
    Str,
    I32,
    F32,
    U8,
}

/// One direction of a format description.
trait Walk {
    fn val(&mut self, label: &str, kind: Kind, fixed: bool) -> Option<Val>;
    fn group(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Option<()>) -> Option<()>;
    /// An i32 count, then that many items.
    fn list(&mut self, label: &str, item: &str, f: impl FnMut(&mut Self) -> Option<()>) -> Option<()>;
    /// Items that each start with a tag byte, until the byte `end`.
    fn tagged(&mut self, label: &str, end: u8, f: impl FnMut(&mut Self, u8) -> Option<()>) -> Option<()>;
    /// Is anything left (reading: bytes; writing: items at this level)?
    fn more(&mut self) -> bool;
    /// Whatever follows, kept as it is.
    fn rest(&mut self) -> Option<()>;

    fn str(&mut self, label: &str) -> Option<String> {
        match self.val(label, Kind::Str, false)? {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }
    fn fixed_str(&mut self, label: &str) -> Option<String> {
        match self.val(label, Kind::Str, true)? {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }
    fn i32(&mut self, label: &str) -> Option<i32> {
        match self.val(label, Kind::I32, false)? {
            Val::I32(v) => Some(v),
            _ => None,
        }
    }
    fn fixed_i32(&mut self, label: &str) -> Option<i32> {
        match self.val(label, Kind::I32, true)? {
            Val::I32(v) => Some(v),
            _ => None,
        }
    }
    fn f32(&mut self, label: &str) -> Option<()> {
        self.val(label, Kind::F32, false).map(drop)
    }
    fn u8(&mut self, label: &str) -> Option<u8> {
        match self.val(label, Kind::U8, false)? {
            Val::U8(v) => Some(v),
            _ => None,
        }
    }
    fn floats(&mut self, label: &str, names: &[&str]) -> Option<()> {
        self.group(label, |w| names.iter().try_for_each(|n| w.f32(n)))
    }
    fn vec3(&mut self, label: &str) -> Option<()> {
        self.floats(label, &["x", "y", "z"])
    }
    /// A curve: keyframes of time, value and the two tangents.
    fn curve(&mut self, label: &str) -> Option<()> {
        self.list(label, "key", |w| {
            // The tangents: "in" and "out".
            for n in ["time", "value", "in", "out"] {
                w.f32(n)?;
            }
            Some(())
        })
    }
}

struct Read<'a> {
    r: Reader<'a>,
    stack: Vec<Vec<Item>>,
}

impl Read<'_> {
    fn push(&mut self, item: Item) {
        self.stack.last_mut().expect("a level").push(item);
    }
    fn left(&self) -> usize {
        self.r.b.len() - self.r.p
    }
}

impl Walk for Read<'_> {
    fn val(&mut self, label: &str, kind: Kind, fixed: bool) -> Option<Val> {
        let val = match kind {
            Kind::Str => Val::Str(self.r.string()?),
            Kind::I32 => Val::I32(self.r.i32()?),
            Kind::F32 => Val::F32(self.r.f32()?),
            Kind::U8 => Val::U8(self.r.bytes(1)?[0]),
        };
        self.push(Item::Field { label: label.into(), val: val.clone(), fixed });
        Some(val)
    }
    fn group(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Option<()>) -> Option<()> {
        self.stack.push(vec![]);
        f(self)?;
        let items = self.stack.pop()?;
        self.push(Item::Group { label: label.into(), items, list: false });
        Some(())
    }
    fn list(&mut self, label: &str, item: &str, mut f: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        let n = usize::try_from(self.r.i32()?).ok()?;
        // Every item takes at least a byte: a bigger count is a broken file.
        if n > self.left() {
            return None;
        }
        self.stack.push(vec![]);
        for i in 0..n {
            self.group(&format!("{item} {}", i + 1), &mut f)?;
        }
        let items = self.stack.pop()?;
        self.push(Item::Group { label: label.into(), items, list: true });
        Some(())
    }
    fn tagged(&mut self, label: &str, end: u8, mut f: impl FnMut(&mut Self, u8) -> Option<()>) -> Option<()> {
        self.stack.push(vec![]);
        loop {
            let tag = self.r.bytes(1)?[0];
            if tag == end {
                break;
            }
            self.stack.push(vec![Item::Field { label: "tag".into(), val: Val::U8(tag), fixed: true }]);
            f(self, tag)?;
            let items = self.stack.pop()?;
            let n = self.stack.last().map_or(0, Vec::len) + 1;
            self.push(Item::Group { label: format!("entry {n}"), items, list: false });
        }
        let items = self.stack.pop()?;
        self.push(Item::Group { label: label.into(), items, list: true });
        Some(())
    }
    fn more(&mut self) -> bool {
        self.left() > 0
    }
    fn rest(&mut self) -> Option<()> {
        let left = self.left();
        if left > 0 {
            let b = self.r.bytes(left)?.to_vec();
            self.push(Item::Field { label: "bytes after the end".into(), val: Val::Bytes(b), fixed: true });
        }
        Some(())
    }
}

struct Write<'t> {
    out: Vec<u8>,
    /// The items of each level being written, and how far.
    stack: Vec<(&'t [Item], usize)>,
}

impl<'t> Write<'t> {
    fn next(&mut self) -> Option<&'t Item> {
        let (items, at) = self.stack.last_mut()?;
        let item = items.get(*at)?;
        *at += 1;
        Some(item)
    }
    fn enter(&mut self, f: impl FnOnce(&mut Self) -> Option<()>) -> Option<()> {
        let Item::Group { items, .. } = self.next()? else { return None };
        self.stack.push((items, 0));
        f(self)?;
        let (items, at) = self.stack.pop()?;
        // Everything in the group was used, or the tree doesn't fit the format.
        (at == items.len()).then_some(())
    }
}

impl Walk for Write<'_> {
    fn val(&mut self, _: &str, kind: Kind, _: bool) -> Option<Val> {
        let Item::Field { val, .. } = self.next()? else { return None };
        match (kind, val) {
            (Kind::Str, Val::Str(s)) => put(&mut self.out, s),
            (Kind::I32, Val::I32(v)) => self.out.extend(v.to_le_bytes()),
            (Kind::F32, Val::F32(v)) => self.out.extend(v.to_le_bytes()),
            (Kind::U8, Val::U8(v)) => self.out.push(*v),
            _ => return None,
        }
        Some(val.clone())
    }
    fn group(&mut self, _: &str, f: impl FnOnce(&mut Self) -> Option<()>) -> Option<()> {
        self.enter(f)
    }
    fn list(&mut self, _: &str, _: &str, mut f: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        let (level, at) = *self.stack.last()?;
        let Some(Item::Group { items, .. }) = level.get(at) else { return None };
        self.out.extend((items.len() as i32).to_le_bytes());
        self.enter(|w| {
            for _ in 0..items.len() {
                w.enter(&mut f)?;
            }
            Some(())
        })
    }
    fn tagged(&mut self, _: &str, end: u8, mut f: impl FnMut(&mut Self, u8) -> Option<()>) -> Option<()> {
        let (level, at) = *self.stack.last()?;
        let Some(Item::Group { items, .. }) = level.get(at) else { return None };
        self.enter(|w| {
            for _ in 0..items.len() {
                w.enter(|w| {
                    let Val::U8(tag) = w.val("tag", Kind::U8, true)? else { return None };
                    f(w, tag)
                })?;
            }
            Some(())
        })?;
        self.out.push(end);
        Some(())
    }
    fn more(&mut self) -> bool {
        self.stack.last().is_some_and(|(items, at)| *at < items.len())
    }
    fn rest(&mut self) -> Option<()> {
        if let Some((items, at)) = self.stack.last()
            && let Some(Item::Field { val: Val::Bytes(b), .. }) = items.get(*at)
        {
            self.out.extend_from_slice(b);
            self.next();
        }
        Some(())
    }
}

// ------------------------------------------------------------------ the formats

fn pmat<W: Walk>(w: &mut W) -> Option<()> {
    (w.fixed_str("signature")? == "CM3D2_PMATERIAL").then_some(())?;
    w.fixed_i32("version")?;
    w.i32("hash")?;
    w.str("material name")?;
    w.f32("render queue")?;
    // Not in every file; the game doesn't read it.
    if w.more() {
        w.str("shader")?;
    }
    w.rest()
}

fn psk<W: Walk>(w: &mut W) -> Option<()> {
    w.fixed_str("signature")?;
    let version = w.fixed_i32("version")?;
    w.f32("panier radius")?;
    w.curve("panier radius distribution")?;
    if version >= 217 {
        w.list("radius per bone", "bone", |w| {
            w.str("bone")?;
            w.f32("radius")?;
            w.curve("distribution")
        })?;
    }
    w.f32("panier force")?;
    w.curve("panier force distribution")?;
    for n in ["panier stress force", "stress degree min", "stress degree max", "stress min scale", "scale ease speed", "panier force distance threshold"] {
        w.f32(n)?;
    }
    w.i32("calc time")?;
    w.f32("velocity force rate")?;
    w.curve("velocity force rate distribution")?;
    w.vec3("gravity")?;
    w.curve("gravity distribution")?;
    w.floats("hard values", &["1", "2", "3", "4"])?;
    w.rest()
}

fn phy<W: Walk>(w: &mut W) -> Option<()> {
    w.fixed_str("signature")?;
    w.fixed_i32("version")?;
    w.str("root bone")?;
    for part in ["damping", "elasticity", "stiffness", "inert", "radius"] {
        w.group(part, |w| {
            // 0: one value and a curve, 1: a value per bone, 2: from the bone names.
            if w.fixed_i32("mode")? == 1 {
                w.list("per bone", "bone", |w| {
                    w.str("bone")?;
                    w.f32("value")
                })?;
            }
            w.f32("value")?;
            w.curve("distribution")
        })?;
    }
    w.f32("end length")?;
    w.vec3("end offset")?;
    w.vec3("gravity")?;
    w.vec3("force")?;
    w.str("collider file")?;
    w.i32("colliders count")?;
    w.i32("exclusions count")?;
    w.i32("freeze axis")?;
    w.rest()
}

fn col<W: Walk>(w: &mut W) -> Option<()> {
    w.fixed_str("signature")?;
    w.fixed_i32("version")?;
    w.list("colliders", "collider", |w| {
        let kind = w.fixed_str("type")?;
        if kind == "missing" {
            return Some(());
        }
        if !matches!(kind.as_str(), "dbc" | "dpc" | "dbm") {
            return None;
        }
        w.str("parent")?;
        w.str("name")?;
        w.vec3("local position")?;
        w.floats("local rotation", &["x", "y", "z", "w"])?;
        w.vec3("local scale")?;
        w.i32("direction")?;
        w.vec3("center")?;
        w.i32("bound")?;
        if kind != "dpc" {
            w.f32("radius")?;
            w.f32("height")?;
        }
        if kind == "dbm" {
            w.f32("scale rate mul max")?;
            w.vec3("center rate max")?;
        }
        Some(())
    })?;
    w.rest()
}

fn anm<W: Walk>(w: &mut W) -> Option<()> {
    (w.fixed_str("signature")? == "CM3D2_ANIM").then_some(())?;
    w.fixed_i32("version")?;
    w.tagged("bones and curves", 0, |w, tag| match tag {
        1 => w.str("bone path").map(drop),
        // 100 + the property: rotation x y z w, position x y z.
        100.. => w.curve("keys"),
        _ => None,
    })?;
    if w.more() {
        w.u8("bust left")?;
    }
    if w.more() {
        w.u8("bust right")?;
    }
    w.rest()
}

fn describe<W: Walk>(format: Format, w: &mut W) -> Option<()> {
    match format {
        Format::Pmat => pmat(w),
        Format::Psk => psk(w),
        Format::Phy => phy(w),
        Format::Col => col(w),
        Format::Anm => anm(w),
    }
}

pub fn read(format: Format, b: &[u8]) -> Option<Doc> {
    let mut w = Read { r: Reader::new(b), stack: vec![vec![]] };
    describe(format, &mut w)?;
    Some(Doc { format, items: w.stack.pop()? })
}

impl Doc {
    /// The bytes of the tree, or None if it no longer fits its format.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        let mut w = Write { out: vec![], stack: vec![(&self.items, 0)] };
        describe(self.format, &mut w)?;
        let (items, at) = w.stack.pop()?;
        (at == items.len()).then_some(w.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(out: &mut Vec<u8>, v: &str) {
        put(out, v);
    }
    fn i(out: &mut Vec<u8>, v: i32) {
        out.extend(v.to_le_bytes());
    }
    fn f(out: &mut Vec<u8>, v: f32) {
        out.extend(v.to_le_bytes());
    }

    #[test]
    fn anm_round_trip_and_edit() {
        let mut b = vec![];
        s(&mut b, "CM3D2_ANIM");
        i(&mut b, 1001);
        b.push(1);
        s(&mut b, "Bip01/Bip01 Spine");
        b.push(100);
        i(&mut b, 2);
        for v in [0.0, 1.0, 0.5, 0.5, 1.0, f32::from_bits(0x7FC0_0001), 0.0, 0.0] {
            f(&mut b, v);
        }
        b.push(0);
        b.extend([1, 0]);
        let doc = read(Format::Anm, &b).unwrap();
        assert_eq!(doc.to_bytes().unwrap(), b);
        // Change one value: only its four bytes change.
        let mut d = doc.clone();
        let Item::Group { items, .. } = &mut d.items[2] else { panic!() };
        let Item::Group { items, .. } = &mut items[1] else { panic!() };
        let Item::Group { items, .. } = &mut items[1] else { panic!() };
        let Item::Group { items, .. } = &mut items[0] else { panic!() };
        items[1] = Item::Field { label: "value".into(), val: Val::F32(2.0), fixed: false };
        let changed = d.to_bytes().unwrap();
        assert_eq!(changed.len(), b.len());
        assert_eq!(changed.iter().zip(&b).filter(|(x, y)| x != y).count(), 2);
        for n in 0..b.len() - 2 {
            assert!(read(Format::Anm, &b[..n]).is_none(), "{n}");
        }
    }

    #[test]
    fn pmat_with_and_without_shader() {
        let mut b = vec![];
        s(&mut b, "CM3D2_PMATERIAL");
        i(&mut b, 1000);
        i(&mut b, 12345);
        s(&mut b, "dress");
        f(&mut b, 3000.0);
        let short = b.clone();
        s(&mut b, "CM3D2/Toony");
        for bytes in [short, b] {
            assert_eq!(read(Format::Pmat, &bytes).unwrap().to_bytes().unwrap(), bytes);
        }
    }

    #[test]
    fn col_kinds() {
        let mut b = vec![];
        s(&mut b, "CM3D21_COL");
        i(&mut b, 24102);
        i(&mut b, 2);
        s(&mut b, "dbc");
        s(&mut b, "Bip01");
        s(&mut b, "c1");
        (0..10).for_each(|n| f(&mut b, n as f32));
        i(&mut b, 1);
        (0..3).for_each(|n| f(&mut b, n as f32));
        i(&mut b, 0);
        f(&mut b, 0.1);
        f(&mut b, 0.2);
        s(&mut b, "missing");
        let doc = read(Format::Col, &b).unwrap();
        assert_eq!(doc.to_bytes().unwrap(), b);
        s(&mut b, "zzz");
        let doc = read(Format::Col, &b).unwrap();
        assert_eq!(doc.to_bytes().unwrap(), b, "bytes after the end are kept");
    }
}
