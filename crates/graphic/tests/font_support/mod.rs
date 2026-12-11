//! A tiny synthetic TrueType font written to a temporary directory, so the
//! font tests need no game assets. Units per em are 1000; every glyph is a
//! filled rectangle:
//!
//! | char | glyph | box (x0..x1, y0..y1) | advance |
//! |------|-------|----------------------|---------|
//! | none | 0     | 100..500, 0..700     | 600     |
//! | ' '  | 1     | empty                | 400     |
//! | 'A'  | 2     | 100..600, 0..700     | 700     |
//! | 'B'  | 3     | 50..850, 0..700      | 900     |
//! | 'i'  | 4     | 100..200, 0..700     | 300     |
//! | 'g'  | 5     | 100..400, -200..500  | 500     |
//!
//! Ascender 800, descender -200, no line gap.

use framework::cast::*;
use std::path::{Path, PathBuf};

type GlyphBox = Option<(i16, i16, i16, i16)>;

/// (character, glyph index, box, advance) of the synthetic font.
pub const GLYPHS: [(Option<char>, u16, GlyphBox, u16); 6] = [
    (None, 0, Some((100, 0, 500, 700)), 600),
    (Some(' '), 1, None, 400),
    (Some('A'), 2, Some((100, 0, 600, 700)), 700),
    (Some('B'), 3, Some((50, 0, 850, 700)), 900),
    (Some('i'), 4, Some((100, 0, 200, 700)), 300),
    (Some('g'), 5, Some((100, -200, 400, 500)), 500),
];

fn u16be(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn i16be(v: &mut Vec<u8>, x: i16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn u32be(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn glyph_record(b: (i16, i16, i16, i16)) -> Vec<u8> {
    let (x0, y0, x1, y1) = b;
    let mut g = Vec::new();
    i16be(&mut g, 1); // one contour
    for v in [x0, y0, x1, y1] {
        i16be(&mut g, v);
    }
    u16be(&mut g, 3); // last point index
    u16be(&mut g, 0); // no instructions
    g.extend_from_slice(&[1, 1, 1, 1]); // all points on the curve, 16-bit deltas
    for dx in [x0, 0, x1 - x0, 0] {
        i16be(&mut g, dx);
    }
    for dy in [y0, y1 - y0, 0, y0 - y1] {
        i16be(&mut g, dy);
    }
    g
}

fn cmap() -> Vec<u8> {
    let chars: Vec<(u16, u16)> = GLYPHS.iter().filter_map(|g| g.0.map(|c| (c as u16, g.1))).collect();
    let mut segs: Vec<(u16, u16)> = chars.clone();
    segs.sort_unstable();
    let seg_count = segs.len().trunc::<u16>() + 1;
    let mut sub = Vec::new();
    u16be(&mut sub, 4);
    u16be(&mut sub, 16 + 8 * seg_count);
    u16be(&mut sub, 0);
    u16be(&mut sub, seg_count * 2);
    u16be(&mut sub, 0);
    u16be(&mut sub, 0);
    u16be(&mut sub, 0);
    for &(c, _) in &segs {
        u16be(&mut sub, c);
    }
    u16be(&mut sub, 0xFFFF);
    u16be(&mut sub, 0);
    for &(c, _) in &segs {
        u16be(&mut sub, c);
    }
    u16be(&mut sub, 0xFFFF);
    for &(c, g) in &segs {
        u16be(&mut sub, g.wrapping_sub(c));
    }
    u16be(&mut sub, 1);
    for _ in 0..seg_count {
        u16be(&mut sub, 0);
    }
    let mut t = Vec::new();
    u16be(&mut t, 0);
    u16be(&mut t, 1);
    u16be(&mut t, 3);
    u16be(&mut t, 1);
    u32be(&mut t, 12);
    t.extend_from_slice(&sub);
    t
}

fn name_table(family: &str) -> Vec<u8> {
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    let (f, s) = (utf16(family), utf16("Regular"));
    let mut t = Vec::new();
    u16be(&mut t, 0);
    u16be(&mut t, 2);
    u16be(&mut t, 6 + 24);
    for (id, len, off) in [(1u16, f.len(), 0usize), (2, s.len(), f.len())] {
        for v in [3u16, 1, 0x409, id, len.trunc::<u16>(), off.trunc::<u16>()] {
            u16be(&mut t, v);
        }
    }
    t.extend_from_slice(&f);
    t.extend_from_slice(&s);
    t
}

/// The bytes of the synthetic font with the given family name.
pub fn font_bytes(family: &str) -> Vec<u8> {
    let n = GLYPHS.len().trunc::<u16>();
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for g in &GLYPHS {
        u16be(&mut loca, (glyf.len() / 2).trunc::<u16>());
        if let Some(b) = g.2 {
            glyf.extend_from_slice(&glyph_record(b));
        }
    }
    u16be(&mut loca, (glyf.len() / 2).trunc::<u16>());
    let mut head = Vec::new();
    u32be(&mut head, 0x0001_0000);
    u32be(&mut head, 0x0001_0000);
    u32be(&mut head, 0);
    u32be(&mut head, 0x5F0F_3CF5);
    u16be(&mut head, 0);
    u16be(&mut head, 1000);
    head.extend_from_slice(&[0; 16]);
    for v in [50i16, -200, 850, 700] {
        i16be(&mut head, v);
    }
    u16be(&mut head, 0);
    u16be(&mut head, 8);
    i16be(&mut head, 2);
    i16be(&mut head, 0);
    i16be(&mut head, 0);
    let mut hhea = Vec::new();
    u32be(&mut hhea, 0x0001_0000);
    for v in [800i16, -200, 0, 900, 50, 50, 850, 1, 0, 0, 0, 0, 0, 0, 0] {
        i16be(&mut hhea, v);
    }
    u16be(&mut hhea, n);
    let mut hmtx = Vec::new();
    for g in &GLYPHS {
        u16be(&mut hmtx, g.3);
        i16be(&mut hmtx, g.2.map_or(0, |b| b.0));
    }
    let mut maxp = Vec::new();
    u32be(&mut maxp, 0x0001_0000);
    u16be(&mut maxp, n);
    for v in [4u16, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
        u16be(&mut maxp, v);
    }
    let mut post = Vec::new();
    u32be(&mut post, 0x0003_0000);
    post.extend_from_slice(&[0; 28]);
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap()),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name_table(family)),
        (b"post", post),
    ];
    tables.sort_by_key(|t| *t.0);
    let mut out = Vec::new();
    u32be(&mut out, 0x0001_0000);
    u16be(&mut out, tables.len().trunc::<u16>());
    u16be(&mut out, 128);
    u16be(&mut out, 3);
    u16be(&mut out, tables.len().trunc::<u16>() * 16 - 128);
    let mut offset = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        u32be(&mut out, 0);
        u32be(&mut out, offset.trunc::<u32>());
        u32be(&mut out, data.len().trunc::<u32>());
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset = 12 + 16 * tables.len() + body.len();
    }
    out.extend_from_slice(&body);
    out
}

/// Writes the synthetic font into `dir` as `<file>` and returns its path.
pub fn write_font(dir: &Path, file: &str, family: &str) -> PathBuf {
    let p = dir.join(file);
    std::fs::write(&p, font_bytes(family)).unwrap();
    p
}

/// A fresh temporary directory holding `Synth.ttf`; removed on drop.
pub struct FontDir(pub PathBuf);

impl FontDir {
    pub fn new(tag: &str) -> FontDir {
        let d = std::env::temp_dir().join(format!("avenue-synth-font-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        write_font(&d, "Synth.ttf", "Synth");
        FontDir(d)
    }
    pub fn font(&self) -> PathBuf {
        self.0.join("Synth.ttf")
    }
}

impl Drop for FontDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
