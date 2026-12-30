//! `.preset` files: a maid's clothes, body and colours, with a picture.
//!
//! Only the fields listed here are understood. Changes are cut into the original
//! bytes, so everything else in the file stays exactly as it was.

use std::ops::Range;

use memchr::memmem;

use crate::tex::Reader;

pub const KINDS: [&str; 3] = ["Clothes", "Body", "Both"];
/// The kinds, and what else the list of presets can be narrowed down to.
pub const GROUPS: [&str; 4] = ["Clothes", "Body", "Both", "CR EditSystem"];
/// Position of the kind: header string and version come first.
const KIND_AT: usize = 17;
const PART: &[u8] = b"\x0bCM3D2_MPROP";
const COLOURS: &[u8] = b"\x0fCM3D2_MULTI_COL";
/// Older files have no names here, only this order.
const COLOUR_NAMES: [&str; 10] = [
    "EYE_L", "EYE_R", "HAIR", "EYE_BROW", "UNDER_HAIR", "SKIN", "NIPPLE", "HAIR_OUTLINE", "SKIN_OUTLINE", "EYE_WHITE",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub kind: i32,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    /// The .menu or .mod file worn in this place.
    pub file: String,
    value_at: usize,
    /// A second copy of the value, if it is the same.
    copy_at: Option<usize>,
    /// The file name with its length, and the checksum after it.
    file_at: Range<usize>,
}

impl Part {
    /// Something to wear, as opposed to a slider.
    pub fn is_item(&self) -> bool {
        self.kind == 3 || !self.file.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Colour {
    pub name: String,
    pub used: bool,
    /// Hue, saturation, brightness, contrast, shadow amount, then the same four of the shadow.
    pub values: [i32; 9],
    at: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub version: i32,
    pub kind: i32,
    pub picture: Range<usize>,
    pub parts: Vec<Part>,
    pub colours: Vec<Colour>,
}

/// Place in `GROUPS`, from the first bytes of the file.
pub fn kind_of(b: &[u8]) -> Option<usize> {
    if crate::kces::is_kces(b) {
        return Some(3);
    }
    let b = b.strip_prefix(b"\x0cCM3D2_PRESET")?;
    let k = i32::from_le_bytes(b.get(KIND_AT - 13..KIND_AT - 9)?.try_into().ok()?);
    usize::try_from(k).ok().filter(|k| *k < KINDS.len())
}

/// The checksum of file names: a string hash of the lowercase name.
fn checksum(name: &str) -> i32 {
    name.to_lowercase().encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

pub fn parse_preset(b: &[u8]) -> Option<Preset> {
    let mut r = Reader::new(b);
    if r.string()? != "CM3D2_PRESET" {
        return None;
    }
    let version = r.i32()?;
    let kind = r.i32()?;
    let len: usize = r.i32()?.try_into().ok()?;
    let picture = r.p..r.p.checked_add(len)?;
    r.bytes(len)?;
    if r.string()? != "CM3D2_MPROP_LIST" {
        return None;
    }
    r.i32()?;
    let count: usize = r.i32()?.try_into().ok()?;

    // Newer entries end with lists we don't know, so go from marker to marker.
    let body = r.p;
    let starts: Vec<usize> = memmem::find_iter(&b[body..], PART).map(|p| body + p).collect();
    if starts.len() != count {
        return None;
    }
    let mut parts = Vec::with_capacity(count);
    for at in &starts {
        let mut r = Reader { b, p: at + PART.len() };
        let version = r.i32()?;
        r.i32()?;
        let name = r.string()?;
        let kind = r.i32()?;
        r.i32()?;
        let value_at = r.p;
        let value = r.i32()?;
        let mut copy_at = None;
        if version >= 101 {
            copy_at = Some(r.p);
            if r.i32()? != value {
                copy_at = None;
            }
        }
        r.i32()?;
        let file_start = r.p;
        let file = r.string()?;
        let file_at = file_start..r.p;
        r.i32()?;
        r.bytes(1)?;
        let (max, min) = (r.i32()?, r.i32()?);
        parts.push(Part { name, kind, value, min, max, file, value_at, copy_at, file_at });
    }

    let mut colours = vec![];
    let from = starts.last().copied().unwrap_or(body);
    if let Some(p) = memmem::find(&b[from..], COLOURS) {
        let mut r = Reader { b, p: from + p + COLOURS.len() };
        r.i32()?;
        for i in 0..r.i32()?.clamp(0, 64) as usize {
            // Version 1200 and later have names, but some converted files don't. What
            // follows is either a name's length or a yes/no byte.
            let name = match *b.get(r.p)? > 1 {
                true => r.string()?,
                false => COLOUR_NAMES.get(i).copied().unwrap_or("?").to_owned(),
            };
            let at = r.p;
            let used = r.bytes(1)?[0] != 0;
            let mut values = [0; 9];
            for v in &mut values {
                *v = r.i32()?;
            }
            colours.push(Colour { name, used, values, at });
        }
    }
    Some(Preset { version, kind, picture, parts, colours })
}

impl Preset {
    /// The parts of a CR EditSystem preset, to be shown the same way. Changes to
    /// those go through `kces::Editor`.
    pub fn of_kces(parts: &[crate::kces::Part]) -> Self {
        let part = |p: &crate::kces::Part| Part {
            name: p.name.clone(),
            kind: match &*p.kind {
                "Object" | "Texture" => 3,
                "None" | "Folder" => 0,
                _ => 1,
            },
            value: p.value,
            min: p.min,
            max: p.max,
            file: p.file.clone(),
            value_at: 0,
            copy_at: None,
            file_at: 0..0,
        };
        Self { version: 0, kind: 0, picture: 0..0, parts: parts.iter().map(part).collect(), colours: vec![] }
    }
}

fn write(b: &mut [u8], at: usize, v: i32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

impl Preset {
    pub fn set_kind(&self, b: &mut [u8], kind: i32) {
        write(b, KIND_AT, kind);
    }
    pub fn set_value(&self, b: &mut [u8], part: usize, v: i32) {
        let p = &self.parts[part];
        write(b, p.value_at, v);
        if let Some(at) = p.copy_at {
            write(b, at, v);
        }
    }
    /// Moves everything behind it: parse again afterwards.
    pub fn set_file(&self, b: &mut Vec<u8>, part: usize, file: &str) {
        let p = &self.parts[part];
        let mut new = vec![];
        crate::menu::put(&mut new, file);
        new.extend(checksum(file).to_le_bytes());
        b.splice(p.file_at.start..p.file_at.end + 4, new);
    }
    pub fn set_colour(&self, b: &mut [u8], colour: usize, used: bool, values: [i32; 9]) {
        let at = self.colours[colour].at;
        b[at] = used as u8;
        for (i, v) in values.into_iter().enumerate() {
            write(b, at + 1 + i * 4, v);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::menu::put;

    /// One item, one slider, one colour, and bytes nobody understands.
    pub fn sample(version: i32, file: &str) -> Vec<u8> {
        let mut v = vec![];
        put(&mut v, "CM3D2_PRESET");
        for n in [version, 2, 3] {
            v.extend(n.to_le_bytes());
        }
        v.extend(b"png");
        put(&mut v, "CM3D2_MPROP_LIST");
        for n in [version, 2] {
            v.extend(n.to_le_bytes());
        }
        for (name, kind, value, file, max) in [("wear", 3i32, 0i32, file, 0i32), ("MuneL", 1, 50, "", 130)] {
            if version >= 4 {
                put(&mut v, name);
            }
            put(&mut v, "CM3D2_MPROP");
            for n in [version, 7] {
                v.extend(n.to_le_bytes());
            }
            put(&mut v, name);
            for n in [kind, 10, value] {
                v.extend(n.to_le_bytes());
            }
            if version >= 101 {
                v.extend(value.to_le_bytes());
            }
            v.extend(0i32.to_le_bytes());
            put(&mut v, file);
            v.extend(checksum(file).to_le_bytes());
            v.push(1);
            for n in [max, 0] {
                v.extend(n.to_le_bytes());
            }
            if version >= 200 {
                v.extend([1, 2, 3, 4, 5]);
            }
        }
        put(&mut v, "CM3D2_MULTI_COL");
        for n in [version, 1] {
            v.extend(n.to_le_bytes());
        }
        if version >= 1200 {
            put(&mut v, "HAIR");
        }
        v.push(1);
        for n in 1..=9i32 {
            v.extend(n.to_le_bytes());
        }
        v.extend(b"the rest");
        v
    }

    #[test]
    fn reading_and_changing() {
        for version in [3, 100, 216, 21702] {
            let old = sample(version, "Dress001_wear_i_.menu");
            let mut b = old.clone();
            let p = parse_preset(&b).unwrap();
            assert_eq!((kind_of(&b), &b[p.picture.clone()]), (Some(2), &b"png"[..]));
            assert_eq!((p.parts[1].value, p.parts[1].max), (50, 130));
            let hair = if version >= 1200 { "HAIR" } else { "EYE_L" };
            assert_eq!((&*p.colours[0].name, p.colours[0].values[8]), (hair, 9));

            p.set_value(&mut b, 1, 99);
            p.set_colour(&mut b, 0, false, [5; 9]);
            p.set_kind(&mut b, 1);
            p.set_file(&mut b, 0, "x.menu");
            let q = parse_preset(&b).unwrap();
            assert_eq!((&*q.parts[0].file, q.parts[1].value, q.kind), ("x.menu", 99, 1));
            assert_eq!((q.colours[0].used, q.colours[0].values), (false, [5; 9]));
            assert!(b.ends_with(b"the rest"));
            // And all the way back.
            q.set_value(&mut b, 1, 50);
            q.set_colour(&mut b, 0, true, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
            q.set_kind(&mut b, 2);
            q.set_file(&mut b, 0, "Dress001_wear_i_.menu");
            assert!(b == old);
            for n in 0..old.len() - 60 {
                let _ = parse_preset(&old[..n]);
            }
        }
    }
}
