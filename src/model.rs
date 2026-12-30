//! CM3D2 `.model` files: skinned meshes with their materials.

use crate::preview::Picture;
use crate::tex::Reader;

type M = [f32; 16]; // column by column

#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub name: String,
    pub shader: String,
    /// File name of the main texture, with ".tex".
    pub texture: Option<String>,
    pub color: [f32; 4],
    /// Range into `Model::indices`.
    pub start: usize,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

pub struct Model {
    pub version: i32,
    pub name: String,
    pub bones: usize,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub materials: Vec<Material>,
    /// Centre and radius of a ball around everything.
    pub center: [f32; 3],
    pub radius: f32,
    /// One per material; filled in by whoever can look textures up.
    pub textures: Vec<Option<Picture>>,
}

fn mul(a: &M, b: &M) -> M {
    std::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum())
}

fn apply(m: &M, v: [f32; 3], w: f32) -> [f32; 3] {
    std::array::from_fn(|i| m[i] * v[0] + m[4 + i] * v[1] + m[8 + i] * v[2] + m[12 + i] * w)
}

const IDENTITY: M = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

fn transform(p: [f32; 3], q: [f32; 4], s: [f32; 3]) -> M {
    let [x, y, z, w] = q;
    [
        (1. - 2. * (y * y + z * z)) * s[0], 2. * (x * y + z * w) * s[0], 2. * (x * z - y * w) * s[0], 0.,
        2. * (x * y - z * w) * s[1], (1. - 2. * (x * x + z * z)) * s[1], 2. * (y * z + x * w) * s[1], 0.,
        2. * (x * z + y * w) * s[2], 2. * (y * z - x * w) * s[2], (1. - 2. * (x * x + y * y)) * s[2], 0.,
        p[0], p[1], p[2], 1.,
    ]
}

struct R<'a>(Reader<'a>);
impl R<'_> {
    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for o in &mut out {
            *o = self.0.f32()?;
        }
        Some(out)
    }
    /// A count that can't be larger than what is left in the file.
    fn count(&mut self, each: usize) -> Option<usize> {
        let n: usize = self.0.i32()?.try_into().ok()?;
        (n.checked_mul(each)? <= self.0.b.len() - self.0.p).then_some(n)
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.0.bytes(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.0.bytes(2)?.try_into().ok()?))
    }
    fn string(&mut self) -> Option<String> {
        self.0.string()
    }
}

/// None = not a model, or a layout we don't know. `Err` text says where it stopped.
pub fn parse_model(b: &[u8]) -> Result<Model, &'static str> {
    let mut r = R(Reader::new(b));
    if r.string().as_deref() != Some("CM3D2_MESH") {
        return Err("header");
    }
    parse(&mut r).map_err(|e| if e.is_empty() { "unexpected end" } else { e })
}

fn parse(r: &mut R) -> Result<Model, &'static str> {
    let version = r.0.i32().ok_or("version")?;
    let name = r.string().ok_or("name")?;
    let _base = r.string().ok_or("base bone")?;
    let n = r.count(2).ok_or("bone count")?;
    if version >= 2104 {
        r.string().ok_or("shadow mode")?;
    }
    let mut bone_names = Vec::with_capacity(n);
    for _ in 0..n {
        bone_names.push(r.string().ok_or("bone name")?);
        r.byte().ok_or("bone flag")?;
    }
    let mut parents = Vec::with_capacity(n);
    for _ in 0..n {
        parents.push(r.0.i32().ok_or("bone parent")?);
    }
    let mut local = Vec::with_capacity(n);
    for _ in 0..n {
        let p = r.floats::<3>().ok_or("bone place")?;
        let q = r.floats::<4>().ok_or("bone place")?;
        let mut s = [1.0; 3];
        if version >= 2001 && r.byte().ok_or("bone scale")? != 0 {
            s = r.floats::<3>().ok_or("bone scale")?;
        }
        local.push(transform(p, q, s));
    }
    let world: Vec<M> = (0..n)
        .map(|i| {
            let (mut m, mut at, mut steps) = (local[i], parents[i], 0);
            // A bone can't have more ancestors than there are bones.
            while let Some(p) = usize::try_from(at).ok().filter(|p| *p < n && steps < n) {
                m = mul(&local[p], &m);
                at = parents[p];
                steps += 1;
            }
            m
        })
        .collect();

    let verts = r.count(32).ok_or("vertex count")?;
    let parts = r.count(4).ok_or("part count")?;
    let used = r.count(65).ok_or("weight bone count")?;
    let mut skin = Vec::with_capacity(used);
    for _ in 0..used {
        let name = r.string().ok_or("weight bone")?;
        skin.push(bone_names.iter().position(|b| *b == name));
    }
    let mut skin_matrix = Vec::with_capacity(used);
    for bone in &skin {
        let bind = r.floats::<16>().ok_or("bind pose")?;
        skin_matrix.push(bone.map(|b| mul(&world[b], &bind)));
    }
    let mut extra_uv = 0;
    if version >= 2101 {
        for _ in 0..7 {
            extra_uv += (r.byte().ok_or("uv flags")? != 0) as usize;
        }
    }
    let mut vertices = Vec::with_capacity(verts);
    for _ in 0..verts {
        let v = r.floats::<8>().ok_or("vertices")?;
        r.0.bytes(extra_uv * 8).ok_or("more uv")?;
        vertices.push(Vertex {
            pos: [v[0], v[1], v[2]],
            normal: [v[3], v[4], v[5]],
            uv: [v[6], v[7]],
        });
    }
    let tangents = r.count(16).ok_or("tangent count")?;
    r.0.bytes(tangents * 16).ok_or("tangents")?;
    for v in &mut vertices {
        let mut idx = [0usize; 4];
        for i in &mut idx {
            *i = r.u16().ok_or("weights")? as usize;
        }
        let w = r.floats::<4>().ok_or("weights")?;
        let (mut p, mut nn, mut sum) = ([0.0; 3], [0.0; 3], 0.0);
        for (i, w) in idx.iter().zip(w).filter(|(_, w)| *w > 0.0) {
            let m = skin_matrix.get(*i).copied().flatten().unwrap_or(IDENTITY);
            let (a, b) = (apply(&m, v.pos, 1.0), apply(&m, v.normal, 0.0));
            for k in 0..3 {
                p[k] += a[k] * w;
                nn[k] += b[k] * w;
            }
            sum += w;
        }
        if sum > 0.01 {
            v.pos = p.map(|x| x / sum);
            v.normal = nn;
        }
    }
    let mut indices = vec![];
    let mut ranges = vec![];
    for _ in 0..parts {
        let n = r.count(2).ok_or("triangles")?;
        let start = indices.len();
        for _ in 0..n {
            let i = r.u16().ok_or("triangles")? as u32;
            if i as usize >= verts {
                return Err("triangle outside the mesh");
            }
            indices.push(i);
        }
        ranges.push((start, n / 3 * 3));
    }
    let n = r.count(1).ok_or("material count")?;
    let mut materials = vec![];
    for i in 0..n {
        let mut m = read_material(r).ok_or("material")?;
        // Parts beyond the materials aren't drawn by the game either.
        (m.start, m.count) = ranges.get(i).copied().unwrap_or((indices.len(), 0));
        materials.push(m);
    }

    let used = || indices.iter().map(|i| vertices[*i as usize].pos).filter(|p| p.iter().all(|c| c.is_finite()));
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in used() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let center: [f32; 3] = std::array::from_fn(|k| if lo[k] <= hi[k] { (lo[k] + hi[k]) / 2.0 } else { 0.0 });
    let far = |p: [f32; 3]| (0..3).map(|k| (p[k] - center[k]).powi(2)).sum::<f32>().sqrt();
    let radius = used().map(far).fold(0.0, f32::max).max(1e-4);
    let textures = materials.iter().map(|_| None).collect();
    Ok(Model { version, name, bones: n_bones(&bone_names), vertices, indices, materials, center, radius, textures })
}

fn n_bones(b: &[String]) -> usize {
    b.len()
}

/// The words that a line of a material can start with.
const WORDS: [&str; 7] = ["end", "tex", "col", "vec", "f", "range", "keyword"];

/// Newer materials have a yes/no byte in front of their lines, and after a yes the
/// draw order. The version doesn't tell: 2102 exists both ways. So look whether a
/// known word follows where it would have to.
fn has_draw_order(r: &R) -> bool {
    let word_at = |p: usize| {
        Reader { b: r.0.b, p }.string().is_some_and(|w| WORDS.contains(&&*w))
    };
    match r.0.b.get(r.0.p) {
        Some(0) => word_at(r.0.p + 1),
        Some(1) => word_at(r.0.p + 5),
        _ => false,
    }
}

fn read_material(r: &mut R) -> Option<Material> {
    let name = r.string()?;
    let shader = r.string()?;
    let _file = r.string()?;
    if has_draw_order(r) && r.byte()? != 0 {
        r.0.f32()?;
    }
    let mut m = Material { name, shader, texture: None, color: [1.0; 4], start: 0, count: 0 };
    loop {
        match r.string()?.as_str() {
            "end" => return Some(m),
            "tex" => {
                let slot = r.string()?;
                match r.string()?.as_str() {
                    "null" => {}
                    "tex2d" | "cube" => {
                        let file = r.string()?;
                        r.string()?;
                        r.floats::<4>()?;
                        if slot == "_MainTex" {
                            m.texture = Some(file.to_lowercase() + ".tex");
                        }
                    }
                    "texRT" => {
                        r.string()?;
                        r.string()?;
                    }
                    _ => return None,
                }
            }
            kind @ ("col" | "vec") => {
                let slot = r.string()?;
                let v = r.floats::<4>()?;
                if kind == "col" && slot == "_Color" {
                    m.color = v;
                }
            }
            "f" | "range" => {
                r.string()?;
                r.0.f32()?;
            }
            "keyword" => {
                r.string()?;
                for _ in 0..r.count(2)? {
                    r.string()?;
                    r.byte()?;
                }
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &mut Vec<u8>, t: &str) {
        v.push(t.len() as u8);
        v.extend(t.as_bytes());
    }
    fn i(v: &mut Vec<u8>, n: i32) {
        v.extend(n.to_le_bytes());
    }
    fn f(v: &mut Vec<u8>, n: &[f32]) {
        n.iter().for_each(|n| v.extend(n.to_le_bytes()));
    }

    /// One triangle, hanging on a bone that sits 10 above its parent.
    fn sample(version: i32) -> Vec<u8> {
        sample_with(version, if version >= 2103 { Some(Some(3000.0)) } else { None })
    }

    /// `order`: None = no draw order field, Some(None) = it says no.
    fn sample_with(version: i32, order: Option<Option<f32>>) -> Vec<u8> {
        let mut v = vec![];
        s(&mut v, "CM3D2_MESH");
        i(&mut v, version);
        s(&mut v, "thing");
        s(&mut v, "root");
        i(&mut v, 2);
        if version >= 2104 {
            s(&mut v, "On");
        }
        for b in ["root", "tip"] {
            s(&mut v, b);
            v.push(0);
        }
        i(&mut v, -1);
        i(&mut v, 0);
        for y in [0.0, 10.0] {
            f(&mut v, &[0.0, y, 0.0, 0.0, 0.0, 0.0, 1.0]);
            if version >= 2001 {
                v.push(0);
            }
        }
        for n in [3, 1, 1] {
            i(&mut v, n);
        }
        s(&mut v, "tip");
        f(&mut v, &IDENTITY);
        if version >= 2101 {
            v.extend([1, 0, 0, 0, 0, 0, 0]);
        }
        for p in [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]] {
            f(&mut v, &[p[0], p[1], 0.0, 0.0, 0.0, 1.0, 0.5, 0.25]);
            if version >= 2101 {
                f(&mut v, &[0.0, 0.0]);
            }
        }
        i(&mut v, 0);
        for _ in 0..3 {
            v.extend([0; 8]);
            f(&mut v, &[1.0, 0.0, 0.0, 0.0]);
        }
        i(&mut v, 3);
        v.extend([0, 0, 1, 0, 2, 0]);
        i(&mut v, 1);
        for t in ["mat", "CM3D2/Toony_Lighted_Trans", "file"] {
            s(&mut v, t);
        }
        if let Some(order) = order {
            v.push(order.is_some() as u8);
            order.iter().for_each(|o| f(&mut v, &[*o]));
        }
        // "f" has the length 1, which must not be taken for a yes.
        s(&mut v, "f");
        s(&mut v, "_Cutoff");
        f(&mut v, &[0.5]);
        for t in ["tex", "_MainTex", "tex2d", "Cloth", "path"] {
            s(&mut v, t);
        }
        f(&mut v, &[0.0, 0.0, 1.0, 1.0]);
        s(&mut v, "col");
        s(&mut v, "_Color");
        f(&mut v, &[1.0, 0.5, 0.25, 1.0]);
        if version >= 2103 {
            s(&mut v, "range");
            s(&mut v, "_Shininess");
            f(&mut v, &[0.1]);
            s(&mut v, "keyword");
            s(&mut v, "dummy");
            i(&mut v, 0);
        }
        s(&mut v, "end");
        s(&mut v, "end");
        v
    }

    #[test]
    fn all_versions() {
        for version in [1000, 2001, 2102, 2103, 2104] {
            let b = sample(version);
            let m = parse_model(&b).unwrap_or_else(|e| panic!("{version}: {e}"));
            assert_eq!((m.version, m.bones, &m.indices[..]), (version, 2, &[0, 1, 2][..]));
            assert_eq!(m.vertices[1].pos, [2.0, 10.0, 0.0]);
            assert_eq!(m.center, [1.0, 11.0, 0.0]);
            let p = &m.materials[0];
            assert_eq!((p.texture.as_deref(), p.color[1], p.count), (Some("cloth.tex"), 0.5, 3));
            // Cut-off files are refused, not a crash.
            for n in 0..b.len() - 5 {
                assert!(parse_model(&b[..n]).is_err(), "{version} {n}");
            }
        }
    }

    #[test]
    fn draw_order_with_and_without() {
        // The last one looks like the word "f" by chance.
        let odd = f32::from_le_bytes([b'f', 3, 0, 0x45]);
        for version in [2102, 2103, 2104] {
            for order in [None, Some(None), Some(Some(3021.0)), Some(Some(odd))] {
                let m = parse_model(&sample_with(version, order)).unwrap();
                assert_eq!(m.materials[0].texture.as_deref(), Some("cloth.tex"), "{version} {order:?}");
            }
        }
    }

    #[test]
    fn indices_stay_inside() {
        let mut b = sample(1000);
        let at = b.windows(6).position(|w| w == [0, 0, 1, 0, 2, 0]).unwrap();
        b[at + 4] = 3;
        assert!(parse_model(&b).is_err());
    }
}
