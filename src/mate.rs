//! `.mate` materials: which shader a part is drawn with, and its textures, colours and numbers.
//!
//! Layout (after MeidoSerialization's mate.go, checked on the game's own files):
//! "CM3D2_MATERIAL", i32 version, name, then the material: name, shader name, shader file,
//! and properties until the string "end". A property is its type, its name and a value:
//!
//! | type        | value                                                              |
//! |-------------|--------------------------------------------------------------------|
//! | tex         | "tex2d" / "cube": texture name, path, offset x y, scale x y;       |
//! |             | "texRT": two strings; "null": nothing                              |
//! | col, vec    | four f32                                                           |
//! | f, range    | one f32                                                            |
//! | tex_offset, tex_scale | two f32                                                  |
//! | keyword     | i32 count, then count times: keyword, bool                         |
//!
//! Strings have a 7-bit encoded length in front. Reading and writing again gives the same
//! bytes: numbers keep their bits, booleans their byte, and anything after "end" is kept.

use crate::menu::put;
use crate::tex::Reader;

pub const SIGNATURE: &str = "CM3D2_MATERIAL";

#[derive(Clone, Debug, PartialEq)]
pub struct Mate {
    pub version: i32,
    pub name: String,
    pub material: String,
    pub shader: String,
    pub shader_file: String,
    pub props: Vec<Prop>,
    /// Bytes after "end", kept as they are.
    pub rest: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub name: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `cube` is true for a cube map, which is stored like a 2D texture.
    Tex { cube: bool, file: String, path: String, offset: [f32; 2], scale: [f32; 2] },
    TexRt(String, String),
    TexNull,
    Col([f32; 4]),
    Vec([f32; 4]),
    F(f32),
    Range(f32),
    TexOffset([f32; 2]),
    TexScale([f32; 2]),
    /// The byte of each flag as stored, normally 0 or 1.
    Keyword(Vec<(String, u8)>),
}

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Tex { .. } | Value::TexRt(..) | Value::TexNull => "tex",
            Value::Col(_) => "col",
            Value::Vec(_) => "vec",
            Value::F(_) => "f",
            Value::Range(_) => "range",
            Value::TexOffset(_) => "tex_offset",
            Value::TexScale(_) => "tex_scale",
            Value::Keyword(_) => "keyword",
        }
    }
}

fn pair(r: &mut Reader) -> Option<[f32; 2]> {
    Some([r.f32()?, r.f32()?])
}
fn four(r: &mut Reader) -> Option<[f32; 4]> {
    Some([r.f32()?, r.f32()?, r.f32()?, r.f32()?])
}

pub fn parse_mate(b: &[u8]) -> Option<Mate> {
    let mut r = Reader::new(b);
    if r.string()? != SIGNATURE {
        return None;
    }
    let version = r.i32()?;
    let (name, material, shader, shader_file) = (r.string()?, r.string()?, r.string()?, r.string()?);
    let mut props = vec![];
    loop {
        let kind = r.string()?;
        if kind == "end" {
            break;
        }
        let name = r.string()?;
        let value = match kind.as_str() {
            "tex" => match r.string()?.as_str() {
                sub @ ("tex2d" | "cube") => Value::Tex {
                    cube: sub == "cube",
                    file: r.string()?,
                    path: r.string()?,
                    offset: pair(&mut r)?,
                    scale: pair(&mut r)?,
                },
                "texRT" => Value::TexRt(r.string()?, r.string()?),
                "null" => Value::TexNull,
                _ => return None,
            },
            "col" => Value::Col(four(&mut r)?),
            "vec" => Value::Vec(four(&mut r)?),
            "f" => Value::F(r.f32()?),
            "range" => Value::Range(r.f32()?),
            "tex_offset" => Value::TexOffset(pair(&mut r)?),
            "tex_scale" => Value::TexScale(pair(&mut r)?),
            "keyword" => {
                let n = usize::try_from(r.i32()?).ok()?;
                // Each keyword takes at least two bytes: a count beyond that is broken.
                if n > (b.len() - r.p) / 2 {
                    return None;
                }
                let mut keys = Vec::with_capacity(n);
                for _ in 0..n {
                    keys.push((r.string()?, r.bytes(1)?[0]));
                }
                Value::Keyword(keys)
            }
            _ => return None,
        };
        props.push(Prop { name, value });
    }
    Some(Mate { version, name, material, shader, shader_file, props, rest: b[r.p..].to_vec() })
}

impl Mate {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![];
        put(&mut out, SIGNATURE);
        out.extend(self.version.to_le_bytes());
        for s in [&self.name, &self.material, &self.shader, &self.shader_file] {
            put(&mut out, s);
        }
        let floats = |out: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|f| out.extend(f.to_le_bytes()));
        for p in &self.props {
            put(&mut out, p.value.kind());
            put(&mut out, &p.name);
            match &p.value {
                Value::Tex { cube, file, path, offset, scale } => {
                    put(&mut out, if *cube { "cube" } else { "tex2d" });
                    put(&mut out, file);
                    put(&mut out, path);
                    floats(&mut out, offset);
                    floats(&mut out, scale);
                }
                Value::TexRt(a, b) => {
                    put(&mut out, "texRT");
                    put(&mut out, a);
                    put(&mut out, b);
                }
                Value::TexNull => put(&mut out, "null"),
                Value::Col(v) | Value::Vec(v) => floats(&mut out, v),
                Value::F(f) | Value::Range(f) => floats(&mut out, &[*f]),
                Value::TexOffset(v) | Value::TexScale(v) => floats(&mut out, v),
                Value::Keyword(keys) => {
                    out.extend((keys.len() as i32).to_le_bytes());
                    for (k, on) in keys {
                        put(&mut out, k);
                        out.push(*on);
                    }
                }
            }
        }
        put(&mut out, "end");
        out.extend_from_slice(&self.rest);
        out
    }

    /// The texture files the material names, without ".tex".
    pub fn textures(&self) -> impl Iterator<Item = &str> {
        self.props.iter().filter_map(|p| match &p.value {
            Value::Tex { file, .. } if !file.is_empty() => Some(file.as_str()),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> Mate {
        Mate {
            version: 1000,
            name: "dress_body".into(),
            material: "dress_body".into(),
            shader: "CM3D2/Toony_Lighted_Outline".into(),
            shader_file: "toony_lighted_outline".into(),
            props: vec![
                Prop {
                    name: "_MainTex".into(),
                    value: Value::Tex { cube: false, file: "dress_body".into(), path: "assets/texture/dress_body.png".into(), offset: [0.0, 0.0], scale: [1.0, 1.0] },
                },
                Prop { name: "_ToonRamp".into(), value: Value::TexNull },
                Prop { name: "_RenderTex".into(), value: Value::TexRt(String::new(), String::new()) },
                Prop { name: "_Color".into(), value: Value::Col([1.0, 0.5, 0.25, 1.0]) },
                Prop { name: "_ShadowColor".into(), value: Value::Vec([0.1, 0.2, 0.3, 0.4]) },
                Prop { name: "_Shininess".into(), value: Value::F(f32::from_bits(0x7FC0_1234)) },
                Prop { name: "_Cutoff".into(), value: Value::Range(0.5) },
                Prop { name: "_MainTex".into(), value: Value::TexOffset([0.25, 0.5]) },
                Prop { name: "_MainTex".into(), value: Value::TexScale([2.0, 2.0]) },
                Prop { name: "keys".into(), value: Value::Keyword(vec![("_ALPHATEST_ON".into(), 1), ("_EMISSION".into(), 0)]) },
            ],
            rest: vec![],
        }
    }

    #[test]
    fn round_trip() {
        let m = sample();
        let b = m.to_bytes();
        let back = parse_mate(&b).unwrap();
        // NaN != NaN, so compare the bytes; they must come back the same.
        assert_eq!(back.to_bytes(), b);
        assert_eq!(back.props.len(), m.props.len());
        assert_eq!(m.textures().collect::<Vec<_>>(), ["dress_body"]);
        // Junk after "end" is kept, a cut file is refused.
        let junk = [&b[..], b"xyz"].concat();
        assert_eq!(parse_mate(&junk).unwrap().to_bytes(), junk);
        for n in 0..b.len() {
            assert!(parse_mate(&b[..n]).is_none(), "{n}");
        }
    }
}
