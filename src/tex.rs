//! CM3D2 `.tex` textures and the DXT1 / DXT5 block formats.

/// Reads the little-endian, length-prefixed data the game's files are made of.
pub struct Reader<'a> {
    pub b: &'a [u8],
    pub p: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    pub fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    pub fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    /// A string with a 7-bit encoded length in front.
    pub fn string(&mut self) -> Option<String> {
        let mut n = 0usize;
        for shift in (0..35).step_by(7) {
            let b = self.bytes(1)?[0];
            n |= ((b & 0x7F) as usize) << shift;
            if b < 0x80 {
                return std::str::from_utf8(self.bytes(n)?).ok().map(str::to_owned);
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tex<'a> {
    pub version: i32,
    pub path: String,
    pub rects: Vec<[f32; 4]>,
    /// Width, height and pixel format; only in version 1010 and later.
    pub size: Option<(u32, u32, i32)>,
    pub payload: &'a [u8],
}

pub fn parse_tex(b: &[u8]) -> Option<Tex<'_>> {
    let mut r = Reader::new(b);
    if r.string()? != "CM3D2_TEX" {
        return None;
    }
    let version = r.i32()?;
    let path = r.string()?;
    let mut rects = vec![];
    if version >= 1011 {
        for _ in 0..r.i32()?.max(0) {
            rects.push([r.f32()?, r.f32()?, r.f32()?, r.f32()?]);
        }
    }
    let size = if version >= 1010 {
        Some((r.i32()?.try_into().ok()?, r.i32()?.try_into().ok()?, r.i32()?))
    } else {
        None
    };
    let len = r.i32()?.try_into().ok()?;
    Some(Tex { version, path, rects, size, payload: r.bytes(len)? })
}

/// The names of the pixel formats the game uses.
pub fn format_name(f: i32) -> &'static str {
    match f {
        1 => "Alpha8",
        3 => "RGB24",
        4 => "RGBA32",
        5 => "ARGB32",
        10 => "DXT1",
        12 => "DXT5",
        _ => "other",
    }
}

fn rgb565(c: u16) -> [u8; 3] {
    let (r, g, b) = ((c >> 11) as u32, ((c >> 5) & 63) as u32, (c & 31) as u32);
    [(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]
}

fn color_block(b: &[u8], always_four: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (a, z) = (rgb565(c0), rgb565(c1));
    let mix = |p: u32, q: u32, d: u32| {
        let m = |i: usize| ((a[i] as u32 * p + z[i] as u32 * q) / d) as u8;
        [m(0), m(1), m(2), 255]
    };
    let pal = if always_four || c0 > c1 {
        [mix(1, 0, 1), mix(0, 1, 1), mix(2, 1, 3), mix(1, 2, 3)]
    } else {
        [mix(1, 0, 1), mix(0, 1, 1), mix(1, 1, 2), [0; 4]]
    };
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| pal[(bits >> (2 * i)) as usize & 3])
}

fn alpha_block(b: &[u8]) -> [u8; 16] {
    let (a, z) = (b[0] as u32, b[1] as u32);
    let mut pal = [a as u8, z as u8, 0, 0, 0, 0, 0, 255];
    if a > z {
        for i in 1..7 {
            pal[i as usize + 1] = (((7 - i) * a + i * z) / 7) as u8;
        }
    } else {
        for i in 1..5 {
            pal[i as usize + 1] = (((5 - i) * a + i * z) / 5) as u8;
        }
    }
    let bits = b[2..8].iter().rev().fold(0u64, |v, x| v << 8 | *x as u64);
    std::array::from_fn(|i| pal[(bits >> (3 * i)) as usize & 7])
}

/// Decode raw pixels to RGBA with the first row on top. None = not supported.
pub fn decode_pixels(w: u32, h: u32, format: i32, data: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    match format {
        10 | 12 => {
            let size = if format == 10 { 8 } else { 16 };
            let across = w.div_ceil(4);
            let data = data.get(..across * h.div_ceil(4) * size)?;
            for (n, b) in data.chunks_exact(size).enumerate() {
                let mut px = color_block(&b[size - 8..], format == 12);
                if format == 12 {
                    for (p, a) in px.iter_mut().zip(alpha_block(b)) {
                        p[3] = a;
                    }
                }
                let (bx, by) = (n % across * 4, n / across * 4);
                for (i, p) in px.iter().enumerate() {
                    let (x, y) = (bx + i % 4, by + i / 4);
                    if x < w && y < h {
                        out[(y * w + x) * 4..][..4].copy_from_slice(p);
                    }
                }
            }
        }
        1 | 3 | 4 | 5 => {
            let size = match format {
                1 => 1,
                3 => 3,
                _ => 4,
            };
            let data = data.get(..w * h * size)?;
            for (o, p) in out.chunks_exact_mut(4).zip(data.chunks_exact(size)) {
                o.copy_from_slice(&match format {
                    1 => [255, 255, 255, p[0]],
                    3 => [p[0], p[1], p[2], 255],
                    4 => [p[0], p[1], p[2], p[3]],
                    _ => [p[1], p[2], p[3], p[0]],
                });
            }
        }
        _ => return None,
    }
    // Raw engine textures start with the bottom row.
    let mut flipped = Vec::with_capacity(out.len());
    for row in out.chunks_exact(w * 4).rev() {
        flipped.extend_from_slice(row);
    }
    Some(flipped)
}

/// The texture as a PNG file in full size.
pub fn to_png(tex: &[u8]) -> Option<Vec<u8>> {
    let t = parse_tex(tex)?;
    if t.payload.starts_with(b"\x89PNG") {
        return Some(t.payload.to_vec());
    }
    let img = match image::load_from_memory(t.payload) {
        Ok(i) => i.into_rgba8(),
        Err(_) => {
            let (w, h, f) = t.size?;
            image::RgbaImage::from_raw(w, h, decode_pixels(w, h, f, t.payload)?)?
        }
    };
    png(&img)
}

fn png(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The same texture file with another picture (PNG or JPEG) in it. Like the
/// original tool, it is stored as PNG with pixel format 5.
pub fn replace_picture(tex: &[u8], picture: &[u8]) -> Result<Vec<u8>, String> {
    let t = parse_tex(tex).ok_or("this .tex file can't be read")?;
    let img = image::load_from_memory(picture).map_err(|e| format!("not a PNG or JPEG picture ({e})"))?;
    let (w, h) = (img.width(), img.height());
    let payload = if picture.starts_with(b"\x89PNG") {
        picture.to_vec()
    } else {
        png(&img.into_rgba8()).ok_or("the picture can't be converted")?
    };
    // Everything up to the size and payload fields stays as it is.
    let tail = 4 + t.payload.len() + if t.size.is_some() { 12 } else { 0 };
    let start = t.payload.as_ptr() as usize - tex.as_ptr() as usize + t.payload.len() - tail;
    let mut out = tex[..start].to_vec();
    if t.size.is_some() {
        for n in [w, h, 5] {
            out.extend(n.to_le_bytes());
        }
    }
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(payload);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(version: i32, middle: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut v = b"\x09CM3D2_TEX".to_vec();
        v.extend(version.to_le_bytes());
        v.extend(b"\x05a.png");
        v.extend(middle);
        v.extend((payload.len() as i32).to_le_bytes());
        v.extend(payload);
        v
    }
    fn le(v: &[i32]) -> Vec<u8> {
        v.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    #[test]
    fn three_versions() {
        let b = tex(1000, &[], b"xyz");
        let t = parse_tex(&b).unwrap();
        assert_eq!((t.size, t.payload, &*t.path), (None, &b"xyz"[..], "a.png"));

        let b = tex(1010, &le(&[8, 4, 12]), b"xyz");
        assert_eq!(parse_tex(&b).unwrap().size, Some((8, 4, 12)));

        let mut mid = le(&[1]);
        for f in [0.0f32, 0.25, 0.5, 1.0] {
            mid.extend(f.to_le_bytes());
        }
        mid.extend(le(&[8, 4, 5]));
        let b = tex(1011, &mid, b"xyz");
        let t = parse_tex(&b).unwrap();
        assert_eq!(t.rects, vec![[0.0, 0.25, 0.5, 1.0]]);
        assert_eq!((t.size, t.payload), (Some((8, 4, 5)), &b"xyz"[..]));
        // Cut-off files are refused, not a crash.
        for n in 0..b.len() {
            assert!(parse_tex(&b[..n]).is_none());
        }
    }

    #[test]
    fn dxt1_red_and_flip() {
        // Two 4x4 blocks above each other: first red, then blue.
        let mut d = vec![0x00, 0xF8, 0, 0, 0, 0, 0, 0];
        d.extend([0x1F, 0x00, 0, 0, 0, 0, 0, 0]);
        let px = decode_pixels(4, 8, 10, &d).unwrap();
        assert_eq!(&px[..4], &[0, 0, 255, 255]);
        assert_eq!(&px[7 * 16..][..4], &[255, 0, 0, 255]);
        assert!(decode_pixels(4, 8, 10, &d[..15]).is_none());
    }

    #[test]
    fn dxt5_alpha() {
        let mut d = vec![200, 100, 0b0000_1000, 0, 0, 0, 0, 0]; // texel 0 = a0, texel 1 = a1
        d.extend([0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0]);
        let px = decode_pixels(4, 4, 12, &d).unwrap();
        let first_row = &px[3 * 16..];
        assert_eq!((first_row[3], first_row[7]), (200, 100));
        assert_eq!(&first_row[..3], &[255, 255, 255]);
    }

    #[test]
    fn swapping_the_picture() {
        let img = image::RgbaImage::from_pixel(6, 3, image::Rgba([9, 8, 7, 255]));
        let new = png(&img).unwrap();
        let mut rect = le(&[1]);
        rect.extend([0u8; 16]);
        for (version, middle) in [
            (1000, vec![]),
            (1010, le(&[4, 4, 12])),
            (1011, [rect, le(&[4, 4, 12])].concat()),
        ] {
            let old = tex(version, &middle, &[0; 16]);
            let b = replace_picture(&old, &new).unwrap();
            let (a, t) = (parse_tex(&old).unwrap(), parse_tex(&b).unwrap());
            assert_eq!((t.version, &t.path, &t.rects), (a.version, &a.path, &a.rects));
            assert_eq!(t.size, (version >= 1010).then_some((6, 3, 5)));
            assert_eq!(t.payload, new);
            assert_eq!(to_png(&b).unwrap(), new);
        }
        assert!(replace_picture(&tex(1000, &[], b"x"), b"no picture").is_err());
        // Raw pixels are converted.
        let dxt = tex(1010, &le(&[4, 4, 10]), &[0, 0xF8, 0, 0, 0, 0, 0, 0]);
        let back = image::load_from_memory(&to_png(&dxt).unwrap()).unwrap().into_rgba8();
        assert_eq!(back.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }
}
