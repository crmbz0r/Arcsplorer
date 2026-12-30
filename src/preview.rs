//! Turns a file's bytes into something that can be shown.

use crate::kces;
use crate::menu::{Menu, parse_menu};
use crate::model::{Model, parse_model};
use crate::tex::{Reader, decode_pixels, format_name, parse_tex};

pub const HEX_BYTES: usize = 4096;
/// Text beyond this is cut off in the preview.
pub const TEXT_BYTES: usize = 512 << 10;
/// Pictures are shrunk to this side length at most.
pub const MAX_SIDE: u32 = 2048;

pub struct Picture {
    pub rgba: Vec<u8>,
    pub shown: [usize; 2],
    pub full: [u32; 2],
}

pub enum Content {
    Empty,
    Picture(Picture),
    Text { text: String, cut: bool },
    Hex(Vec<u8>),
    /// With the first bytes of the file, for those who want to see them.
    Model(Box<Model>, Vec<u8>),
    Menu(Box<Menu>, Vec<u8>, Option<Picture>),
    /// The whole file, and its picture.
    Preset(Vec<u8>, Option<Picture>),
}

pub struct Preview {
    /// Facts found inside the file: header, version, texture size...
    pub facts: Vec<(&'static str, String)>,
    pub content: Content,
}

/// How much of a file its preview needs.
pub fn bytes_needed(ext: &str) -> u64 {
    match ext {
        "tex" | "png" | "jpg" | "jpeg" | "model" => 512 << 20,
        "preset" => 64 << 20,
        "ogg" | "opus" | "wav" | "anm" | "psk" => 64 << 10,
        _ => TEXT_BYTES as u64 + 4,
    }
}

pub fn build(ext: &str, data: &[u8], full_len: u64) -> Preview {
    let mut facts = vec![];
    if data.is_empty() {
        return Preview { facts, content: Content::Empty };
    }
    if ext == "tex" {
        if let Some(t) = parse_tex(data) {
            facts.push(("Header", "CM3D2_TEX".into()));
            facts.push(("Version", t.version.to_string()));
            facts.push(("Source path", t.path.clone()));
            if !t.rects.is_empty() {
                facts.push(("Atlas areas", t.rects.len().to_string()));
            }
            if let Some((w, h, f)) = t.size {
                facts.push(("Declared size", format!("{w} x {h}")));
                facts.push(("Pixel format", format!("{} ({f})", format_name(f))));
            }
            let pic = match picture_kind(t.payload) {
                Some(kind) => {
                    facts.push(("Payload", kind.into()));
                    decode_picture(t.payload)
                }
                None => t.size.and_then(|(w, h, f)| {
                    facts.push(("Payload", "raw pixels".into()));
                    let px = decode_pixels(w, h, f, t.payload)?;
                    shrink(image::RgbaImage::from_raw(w, h, px)?)
                }),
            };
            if let Some(p) = pic {
                facts.push(("Picture", format!("{} x {}", p.full[0], p.full[1])));
                return Preview { facts, content: Content::Picture(p) };
            }
            facts.push(("Note", "this texture can't be shown as a picture".into()));
        }
        return Preview { facts, content: hex(data) };
    }
    if let Some(kind) = picture_kind(data) {
        facts.push(("Format", kind.into()));
        if let Some(p) = decode_picture(data) {
            facts.push(("Picture", format!("{} x {}", p.full[0], p.full[1])));
            return Preview { facts, content: Content::Picture(p) };
        }
    }
    if ext == "menu"
        && let Some(m) = parse_menu(data)
    {
        facts.push(("Header", "CM3D2_MENU".into()));
        facts.push(("Version", m.version.to_string()));
        let head = data[..data.len().min(HEX_BYTES)].to_vec();
        return Preview { facts, content: Content::Menu(Box::new(m), head, None) };
    }
    if ext == "preset"
        && data.len() as u64 == full_len
        && let Some(p) = crate::preset::parse_preset(data)
    {
        facts.push(("Header", "CM3D2_PRESET".into()));
        facts.push(("Version", p.version.to_string()));
        let picture = decode_picture(&data[p.picture]);
        return Preview { facts, content: Content::Preset(data.to_vec(), picture) };
    }
    if ext == "preset"
        && let Some(k) = kces::parse(data)
    {
        facts.push(("Format", "CR EditSystem preset".into()));
        facts.push(("Parts", k.parts.len().to_string()));
        let picture = k.picture.clone().and_then(|p| decode_picture(&data[p]));
        return Preview { facts, content: Content::Preset(data.to_vec(), picture) };
    }
    let game_header = read_game_header(data, &mut facts);
    if ext == "model" {
        match parse_model(data) {
            Ok(m) if !m.indices.is_empty() => {
                facts.push(("Triangles", (m.indices.len() / 3).to_string()));
                facts.push(("Vertices", m.vertices.len().to_string()));
                facts.push(("Bones", m.bones.to_string()));
                facts.push(("Materials", m.materials.len().to_string()));
                let head = data[..data.len().min(HEX_BYTES)].to_vec();
                return Preview { facts, content: Content::Model(Box::new(m), head) };
            }
            Ok(_) => facts.push(("Note", "this model has no visible parts".into())),
            Err(e) => facts.push(("Note", format!("unknown kind of model, no 3D view (stopped at: {e})"))),
        }
    }
    if data.starts_with(b"OggS") {
        let opus = data.windows(8).take(200).any(|w| w == b"OpusHead");
        facts.push(("Format", if opus { "Opus sound" } else { "Ogg Vorbis sound" }.into()));
    } else if data.starts_with(b"UnityFS") || data.starts_with(b"UnityWeb") {
        facts.push(("Format", "Unity asset bundle".into()));
    }
    if !game_header {
        let cut = full_len > data.len() as u64 || data.len() > TEXT_BYTES;
        if let Some((text, encoding)) = decode_text(&data[..data.len().min(TEXT_BYTES)], cut) {
            facts.push(("Text encoding", encoding.into()));
            let text = text.replace("\r\n", "\n");
            return Preview { facts, content: Content::Text { text, cut } };
        }
        if ext == "nei" {
            facts.push(("Note", "encrypted table - shown as bytes".into()));
        }
    }
    Preview { facts, content: hex(data) }
}

fn hex(data: &[u8]) -> Content {
    Content::Hex(data[..data.len().min(HEX_BYTES)].to_vec())
}

/// "CM3D2_MENU", "CM3D2_MESH", "CM3D2_ANIM"... followed by a version number.
fn read_game_header(data: &[u8], facts: &mut Vec<(&'static str, String)>) -> bool {
    let mut r = Reader::new(data);
    let Some(name) = r.string().filter(|s| s.starts_with("CM3D2") && s.is_ascii()) else {
        return false;
    };
    let Some(version) = r.i32() else { return false };
    facts.push(("Header", name.clone()));
    facts.push(("Version", version.to_string()));
    let labels: &[&str] = match &*name {
        "CM3D2_MENU" => &["Source path", "Item name", "Category", "Description"],
        "CM3D2_MATERIAL" => &["Material", "Material name", "Shader", "Shader file"],
        "CM3D2_MESH" => &["Model name", "Base bone"],
        _ => &[],
    };
    for label in labels {
        match r.string() {
            Some(s) if !s.is_empty() => facts.push((label, s)),
            Some(_) => {}
            None => break,
        }
    }
    true
}

fn picture_kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("PNG")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("JPEG")
    } else {
        None
    }
}

fn decode_picture(b: &[u8]) -> Option<Picture> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(1 << 30);
    r.limits(limits);
    shrink(r.decode().ok()?.into_rgba8())
}

fn shrink(img: image::RgbaImage) -> Option<Picture> {
    let full = [img.width(), img.height()];
    let img = if full[0].max(full[1]) > MAX_SIDE {
        let k = MAX_SIDE as f64 / full[0].max(full[1]) as f64;
        let side = |v: u32| ((v as f64 * k) as u32).max(1);
        image::imageops::thumbnail(&img, side(full[0]), side(full[1]))
    } else {
        img
    };
    let shown = [img.width() as usize, img.height() as usize];
    Some(Picture { rgba: img.into_raw(), shown, full })
}

/// Decode plain text; None when the bytes don't look like text.
/// `cut` allows a broken character at the very end.
pub fn decode_text(b: &[u8], cut: bool) -> Option<(String, &'static str)> {
    use encoding_rs::{SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE};
    for (bom, enc, name) in [
        (&b"\xEF\xBB\xBF"[..], UTF_8, "UTF-8"),
        (b"\xFF\xFE", UTF_16LE, "UTF-16"),
        (b"\xFE\xFF", UTF_16BE, "UTF-16"),
    ] {
        if let Some(rest) = b.strip_prefix(bom) {
            return Some((enc.decode_without_bom_handling(rest).0.into_owned(), name));
        }
    }
    // Control characters other than tab, line breaks and form feed mean binary.
    if b.iter().any(|c| *c < 0x20 && !matches!(c, 9 | 10 | 12 | 13) || *c == 0x7F) {
        return None;
    }
    let mut decoder = UTF_8.new_decoder_without_bom_handling();
    let mut s = String::with_capacity(b.len() * 3 + 16);
    if let (encoding_rs::DecoderResult::InputEmpty, _) =
        decoder.decode_to_string_without_replacement(b, &mut s, !cut)
    {
        return Some((s, "UTF-8"));
    }
    let mut decoder = SHIFT_JIS.new_decoder_without_bom_handling();
    s.clear();
    s.reserve(decoder.max_utf8_buffer_length(b.len()).unwrap_or(0));
    match decoder.decode_to_string_without_replacement(b, &mut s, !cut) {
        (encoding_rs::DecoderResult::InputEmpty, _) => Some((s, "Shift-JIS")),
        _ => None,
    }
}

/// Fetch the textures of a model. `find` returns a file's bytes by its name.
pub fn add_textures(m: &mut Model, find: impl Fn(&str) -> Option<Vec<u8>>) -> usize {
    let mut found = 0;
    for (i, part) in m.materials.iter().enumerate() {
        let Some(name) = &part.texture else { continue };
        if let Some(data) = find(name)
            && let Content::Picture(p) = build("tex", &data, data.len() as u64).content
        {
            m.textures[i] = Some(p);
            found += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_encodings() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("*top\r\n基本的な情報");
        assert_eq!(decode_text(&sjis, false).unwrap(), ("*top\r\n基本的な情報".into(), "Shift-JIS"));
        let utf8 = "*top 基本".as_bytes();
        assert_eq!(decode_text(utf8, false).unwrap().1, "UTF-8");
        assert_eq!(decode_text(&utf8[..utf8.len() - 1], true).unwrap().1, "UTF-8");
        assert!(decode_text(b"ab\x00\x01", false).is_none());
    }

    #[test]
    fn preset_of_another_game() {
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::new(3, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let v = kces::tests::sample(&png.into_inner());
        let p = build("preset", &v, v.len() as u64);
        assert!(matches!(p.content, Content::Preset(_, Some(Picture { full: [3, 2], .. }))));
    }

    #[test]
    fn menu_facts() {
        let mut v = b"\x0aCM3D2_MENU".to_vec();
        v.extend(1000i32.to_le_bytes());
        for s in ["a/b.menu", "Dress", "wear", "Nice"] {
            v.push(s.len() as u8);
            v.extend(s.as_bytes());
        }
        let p = build("menu", &v, v.len() as u64);
        assert!(p.facts.contains(&("Item name", "Dress".into())));
        assert!(matches!(p.content, Content::Hex(_)));
    }
}
