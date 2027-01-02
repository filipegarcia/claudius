//! The preview's italics as Chromium draws them (U08l): the upright Geist,
//! slanted.
//!
//! The React UI loads Geist upright only (`claudius-gpui-theme`'s fonts),
//! so for `font-style: italic`, `<em>` and `<i>` Chromium synthesizes an
//! oblique: Skia skews the upright glyphs by a quarter of their height
//! (`SkFont::setSkewX(-1/4)` in Blink's font platform data, measured here
//! as 0.25 px across per px up on Geist), about the baseline, leaving the
//! advances alone. gpui can't: CoreText matches `FontStyle::Italic` among
//! the faces a family has, and Geist's are all upright, so the upright one
//! draws; `rasterize_glyph` draws with the font's own matrix and no skew,
//! and a glyph's paint goes through `paint_glyph` with a unit transform
//! (the scene's primitives are private).
//!
//! So the slant goes into the font: [`synthesize`] rewrites an upright
//! TrueType face with every outline point moved `x += SKEW * y` (composite
//! offsets the same), the bounds and side bearings that follow, the
//! italic bits and angle, the hinting dropped (its instructions address
//! the upright points), and a family of its own ([`SANS`], [`MONO`]), so
//! nothing outside the preview changes. [`register`] adds the eight
//! bundled faces, slanted, to an app's text system once; the preview asks
//! for them where a run is italic. Advances, kerning and shaping are the
//! upright face's, as in Chromium; nothing is read from disk (the bytes
//! are the ones `claudius-gpui-theme` bundles).

use std::borrow::Cow;
use std::sync::OnceLock;

use gpui_kit::{App, Global};

/// Chromium's synthetic oblique: the x shift per unit of height.
pub const SKEW: f32 = 0.25;
/// The slanted sans family (Geist, skewed).
pub const SANS: &str = "Claudius Preview Oblique";
/// The slanted mono family (Geist Mono, skewed).
pub const MONO: &str = "Claudius Preview Oblique Mono";

/// Why a face couldn't be slanted.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// A table is missing, short or malformed.
    Malformed(&'static str),
    /// A skewed coordinate leaves the 16-bit range.
    Overflow,
}

fn malformed<T>(what: &'static str) -> Result<T, Error> {
    Err(Error::Malformed(what))
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, Error> {
    match b.get(at..at + 2) {
        Some(s) => Ok(u16::from_be_bytes([s[0], s[1]])),
        None => malformed("short read"),
    }
}

fn i16_at(b: &[u8], at: usize) -> Result<i16, Error> {
    u16_at(b, at).map(|v| v as i16)
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, Error> {
    match b.get(at..at + 4) {
        Some(s) => Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]])),
        None => malformed("short read"),
    }
}

fn put_u16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_be_bytes());
}

fn put_i16(b: &mut [u8], at: usize, v: i16) {
    put_u16(b, at, v as u16);
}

fn to_i16(v: i32) -> Result<i16, Error> {
    i16::try_from(v).map_err(|_| Error::Overflow)
}

/// `x` slanted at height `y` (font units, y up, about the baseline).
fn skew(x: i32, y: i32) -> i32 {
    x + (SKEW * y as f32).round() as i32
}

/// A face's tables by tag, borrowed from the file.
struct Tables<'a> {
    tables: Vec<([u8; 4], &'a [u8])>,
}

impl<'a> Tables<'a> {
    fn parse(file: &'a [u8]) -> Result<Tables<'a>, Error> {
        let version = u32_at(file, 0)?;
        if version != 0x0001_0000 && version != u32::from_be_bytes(*b"true") {
            return malformed("not a TrueType face");
        }
        let n = usize::from(u16_at(file, 4)?);
        let mut tables = Vec::with_capacity(n);
        for i in 0..n {
            let rec = 12 + 16 * i;
            let tag: [u8; 4] = match file.get(rec..rec + 4) {
                Some(t) => [t[0], t[1], t[2], t[3]],
                None => return malformed("table directory"),
            };
            let offset = u32_at(file, rec + 8)? as usize;
            let len = u32_at(file, rec + 12)? as usize;
            let Some(data) = offset
                .checked_add(len)
                .and_then(|end| file.get(offset..end))
            else {
                return malformed("table out of the file");
            };
            tables.push((tag, data));
        }
        Ok(Tables { tables })
    }

    fn get(&self, tag: &[u8; 4]) -> Result<&'a [u8], Error> {
        match self.tables.iter().find(|(t, _)| t == tag) {
            Some((_, d)) => Ok(d),
            None => malformed("a required table is missing"),
        }
    }
}

/// One glyph rewritten: its bytes and its new horizontal bounds.
struct Glyph {
    data: Vec<u8>,
    /// `(old xMin, new xMin, new xMax)`, `None` for an empty glyph.
    x: Option<(i32, i32, i32)>,
}

/// A simple glyph's contour ends, point flags and absolute coordinates.
struct Outline {
    ends: Vec<u16>,
    flags: Vec<u8>,
    xs: Vec<i32>,
    ys: Vec<i32>,
}

/// Decodes a simple glyph (`contours` > 0 contours, or none).
fn read_simple(g: &[u8], contours: usize) -> Result<Outline, Error> {
    let mut at = 10;
    let mut ends = Vec::with_capacity(contours);
    for _ in 0..contours {
        ends.push(u16_at(g, at)?);
        at += 2;
    }
    let points = ends.last().map_or(0, |e| usize::from(*e) + 1);
    let insn = usize::from(u16_at(g, at)?);
    at += 2 + insn;
    let mut flags = Vec::with_capacity(points);
    while flags.len() < points {
        let Some(&f) = g.get(at) else {
            return malformed("glyph flags");
        };
        at += 1;
        flags.push(f);
        if f & 0x08 != 0 {
            let Some(&n) = g.get(at) else {
                return malformed("glyph flags");
            };
            at += 1;
            for _ in 0..n {
                flags.push(f);
            }
        }
    }
    flags.truncate(points);
    let mut read_axis = |short: u8, same: u8| -> Result<Vec<i32>, Error> {
        let mut v = 0i32;
        let mut out = Vec::with_capacity(points);
        for f in &flags {
            if f & short != 0 {
                let Some(&d) = g.get(at) else {
                    return malformed("glyph coordinates");
                };
                at += 1;
                v += if f & same != 0 {
                    i32::from(d)
                } else {
                    -i32::from(d)
                };
            } else if f & same == 0 {
                v += i32::from(i16_at(g, at)?);
                at += 2;
            }
            out.push(v);
        }
        Ok(out)
    };
    let xs = read_axis(0x02, 0x10)?;
    let ys = read_axis(0x04, 0x20)?;
    Ok(Outline {
        ends,
        flags,
        xs,
        ys,
    })
}

/// A simple glyph (contours) with its points slanted, its instructions
/// dropped, the points written plainly (16-bit deltas, no repeats).
fn simple_glyph(g: &[u8], contours: usize) -> Result<Glyph, Error> {
    let x_min = i32::from(i16_at(g, 2)?);
    let Outline {
        ends,
        flags,
        xs,
        ys,
    } = read_simple(g, contours)?;
    let points = xs.len();
    let xs: Vec<i32> = xs.iter().zip(&ys).map(|(x, y)| skew(*x, *y)).collect();
    let (nx0, nx1) = xs
        .iter()
        .fold((i32::MAX, i32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
    let (nx0, nx1) = if points == 0 {
        (x_min, x_min)
    } else {
        (nx0, nx1)
    };
    let mut out = Vec::with_capacity(12 + 2 * contours + 5 * points);
    out.extend_from_slice(&g[0..2]);
    out.extend_from_slice(&to_i16(nx0)?.to_be_bytes());
    out.extend_from_slice(&g[4..6]);
    out.extend_from_slice(&to_i16(nx1)?.to_be_bytes());
    out.extend_from_slice(&g[8..10]);
    for e in &ends {
        out.extend_from_slice(&e.to_be_bytes());
    }
    out.extend_from_slice(&0u16.to_be_bytes());
    for (i, f) in flags.iter().enumerate() {
        // On-curve, and the first point's overlap bit; 16-bit deltas.
        let keep = if i == 0 { 0x41 } else { 0x01 };
        out.push(f & keep);
    }
    for axis in [&xs, &ys] {
        let mut prev = 0;
        for v in axis.iter() {
            out.extend_from_slice(&to_i16(v - prev)?.to_be_bytes());
            prev = *v;
        }
    }
    Ok(Glyph {
        data: out,
        x: Some((x_min, nx0, nx1)),
    })
}

/// A composite glyph with its components' offsets slanted (point-matched
/// components follow their points), written with 16-bit arguments and no
/// instructions. Its bounds slant as a box: the skewed outline stays
/// inside.
fn composite_glyph(g: &[u8]) -> Result<Glyph, Error> {
    let (x_min, y_min, x_max, y_max) = (
        i32::from(i16_at(g, 2)?),
        i32::from(i16_at(g, 4)?),
        i32::from(i16_at(g, 6)?),
        i32::from(i16_at(g, 8)?),
    );
    let (nx0, nx1) = (skew(x_min, y_min), skew(x_max, y_max));
    let mut out = Vec::with_capacity(g.len() + 16);
    out.extend_from_slice(&g[0..2]);
    out.extend_from_slice(&to_i16(nx0)?.to_be_bytes());
    out.extend_from_slice(&g[4..6]);
    out.extend_from_slice(&to_i16(nx1)?.to_be_bytes());
    out.extend_from_slice(&g[8..10]);
    let mut at = 10;
    loop {
        let flags = u16_at(g, at)?;
        let glyph = u16_at(g, at + 2)?;
        at += 4;
        let words = flags & 0x0001 != 0;
        let xy = flags & 0x0002 != 0;
        let (a1, a2) = match (words, xy) {
            (true, true) => (i32::from(i16_at(g, at)?), i32::from(i16_at(g, at + 2)?)),
            (true, false) => (i32::from(u16_at(g, at)?), i32::from(u16_at(g, at + 2)?)),
            (false, true) => match g.get(at..at + 2) {
                Some(s) => (i32::from(s[0] as i8), i32::from(s[1] as i8)),
                None => return malformed("component arguments"),
            },
            (false, false) => match g.get(at..at + 2) {
                Some(s) => (i32::from(s[0]), i32::from(s[1])),
                None => return malformed("component arguments"),
            },
        };
        at += if words { 4 } else { 2 };
        let scale = if flags & 0x0008 != 0 {
            2
        } else if flags & 0x0040 != 0 {
            4
        } else if flags & 0x0080 != 0 {
            8
        } else {
            0
        };
        let Some(scale_bytes) = g.get(at..at + scale) else {
            return malformed("component scale");
        };
        at += scale;
        // Words always; no instructions.
        let new_flags = (flags | 0x0001) & !0x0100;
        out.extend_from_slice(&new_flags.to_be_bytes());
        out.extend_from_slice(&glyph.to_be_bytes());
        if xy {
            out.extend_from_slice(&to_i16(skew(a1, a2))?.to_be_bytes());
            out.extend_from_slice(&to_i16(a2)?.to_be_bytes());
        } else {
            out.extend_from_slice(&(a1 as u16).to_be_bytes());
            out.extend_from_slice(&(a2 as u16).to_be_bytes());
        }
        out.extend_from_slice(scale_bytes);
        if flags & 0x0020 == 0 {
            break;
        }
    }
    Ok(Glyph {
        data: out,
        x: Some((x_min, nx0, nx1)),
    })
}

fn glyph(g: &[u8]) -> Result<Glyph, Error> {
    if g.is_empty() {
        return Ok(Glyph {
            data: Vec::new(),
            x: None,
        });
    }
    let contours = i16_at(g, 0)?;
    if contours >= 0 {
        simple_glyph(g, contours as usize)
    } else {
        composite_glyph(g)
    }
}

/// A name table with the slanted face's names (Windows, English, UTF-16).
fn name_table(family: &str, style: &str) -> Vec<u8> {
    let ps = format!("{}-{}", family.replace(' ', ""), style.replace(' ', ""));
    let full = format!("{family} {style}");
    let names: [(u16, &str); 7] = [
        (1, family),
        (2, style),
        (3, &ps),
        (4, &full),
        (6, &ps),
        (16, family),
        (17, style),
    ];
    let mut strings = Vec::new();
    let mut records = Vec::new();
    for (id, s) in names {
        let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        records.push((id, bytes.len() as u16, strings.len() as u16));
        strings.extend(bytes);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(records.len() as u16).to_be_bytes());
    out.extend_from_slice(&(6 + 12 * records.len() as u16).to_be_bytes());
    for (id, len, offset) in records {
        for v in [3u16, 1, 0x0409, id, len, offset] {
            out.extend_from_slice(&v.to_be_bytes());
        }
    }
    out.extend(strings);
    out
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(w))
    })
}

/// The upright TrueType face `file` slanted as Chromium's synthetic
/// oblique, named `family` / `style` (e.g. "Medium Italic").
pub fn synthesize(file: &[u8], family: &str, style: &str) -> Result<Vec<u8>, Error> {
    let t = Tables::parse(file)?;
    let head = t.get(b"head")?;
    let maxp = t.get(b"maxp")?;
    let hhea = t.get(b"hhea")?;
    let hmtx = t.get(b"hmtx")?;
    let loca = t.get(b"loca")?;
    let glyf = t.get(b"glyf")?;
    if head.len() < 54 || maxp.len() < 6 || hhea.len() < 36 {
        return malformed("head, maxp or hhea");
    }
    let glyphs = usize::from(u16_at(maxp, 4)?);
    let long = i16_at(head, 50)? != 0;
    let offset = |i: usize| -> Result<usize, Error> {
        if long {
            u32_at(loca, 4 * i).map(|v| v as usize)
        } else {
            u16_at(loca, 2 * i).map(|v| 2 * usize::from(v))
        }
    };
    // The glyphs, slanted, and a long loca for them.
    let mut new_glyf = Vec::with_capacity(glyf.len() * 2);
    let mut new_loca = Vec::with_capacity(4 * (glyphs + 1));
    let mut xs = Vec::with_capacity(glyphs);
    for i in 0..glyphs {
        let (a, b) = (offset(i)?, offset(i + 1)?);
        let Some(g) = glyf.get(a..b.max(a)) else {
            return malformed("glyph out of glyf");
        };
        let g = glyph(g)?;
        new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
        new_glyf.extend_from_slice(&g.data);
        while new_glyf.len() % 4 != 0 {
            new_glyf.push(0);
        }
        xs.push(g.x);
    }
    new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
    // The side bearings follow the bounds (the origin, xMin - lsb, stays).
    let metrics = usize::from(u16_at(hhea, 34)?);
    let mut new_hmtx = hmtx.to_vec();
    let mut advance = 0i32;
    let (mut min_lsb, mut min_rsb, mut max_extent) = (i32::MAX, i32::MAX, i32::MIN);
    let (mut fx0, mut fx1) = (i32::MAX, i32::MIN);
    for (i, x) in xs.iter().enumerate() {
        let lsb_at = if i < metrics {
            advance = i32::from(u16_at(hmtx, 4 * i)?);
            4 * i + 2
        } else {
            4 * metrics + 2 * (i - metrics)
        };
        let Some((old_x0, x0, x1)) = *x else {
            continue;
        };
        let lsb = i32::from(i16_at(hmtx, lsb_at)?) + (x0 - old_x0);
        if lsb_at + 2 > new_hmtx.len() {
            return malformed("hmtx");
        }
        put_i16(&mut new_hmtx, lsb_at, to_i16(lsb)?);
        let extent = lsb + (x1 - x0);
        min_lsb = min_lsb.min(lsb);
        min_rsb = min_rsb.min(advance - extent);
        max_extent = max_extent.max(extent);
        fx0 = fx0.min(x0);
        fx1 = fx1.max(x1);
    }
    let mut new_head = head.to_vec();
    put_u16(&mut new_head, 8, 0);
    put_u16(&mut new_head, 8 + 2, 0);
    if fx0 <= fx1 {
        put_i16(&mut new_head, 36, to_i16(fx0)?);
        put_i16(&mut new_head, 40, to_i16(fx1)?);
    }
    // macStyle italic; a long loca.
    let mac_style = u16_at(head, 44)? | 0x0002;
    put_u16(&mut new_head, 44, mac_style);
    put_i16(&mut new_head, 50, 1);
    let mut new_hhea = hhea.to_vec();
    if min_lsb <= max_extent {
        put_i16(&mut new_hhea, 12, to_i16(min_lsb)?);
        put_i16(&mut new_hhea, 14, to_i16(min_rsb)?);
        put_i16(&mut new_hhea, 16, to_i16(max_extent)?);
    }
    // The caret slants with the glyphs: rise 1, run 1/4.
    put_i16(&mut new_hhea, 18, 1000);
    put_i16(&mut new_hhea, 20, (1000.0 * SKEW) as i16);
    let mut new_maxp = maxp.to_vec();
    if new_maxp.len() >= 28 {
        put_u16(&mut new_maxp, 26, 0);
    }
    let mut new_os2 = t.get(b"OS/2")?.to_vec();
    if new_os2.len() < 64 {
        return malformed("OS/2");
    }
    // ITALIC on, REGULAR off.
    let selection = (u16_at(&new_os2, 62)? & !0x0040) | 0x0001;
    put_u16(&mut new_os2, 62, selection);
    let mut new_post = t.get(b"post")?.to_vec();
    if new_post.len() < 8 {
        return malformed("post");
    }
    let angle = -SKEW.atan().to_degrees();
    new_post[4..8].copy_from_slice(&((angle * 65536.0).round() as i32).to_be_bytes());
    let name = name_table(family, style);

    // Every other table as it was, but the upright hinting's.
    let mut out_tables: Vec<([u8; 4], Cow<[u8]>)> = Vec::new();
    for (tag, data) in &t.tables {
        let replaced: Option<Vec<u8>> = match tag {
            b"glyf" => Some(std::mem::take(&mut new_glyf)),
            b"loca" => Some(std::mem::take(&mut new_loca)),
            b"head" => Some(std::mem::take(&mut new_head)),
            b"hhea" => Some(std::mem::take(&mut new_hhea)),
            b"hmtx" => Some(std::mem::take(&mut new_hmtx)),
            b"maxp" => Some(std::mem::take(&mut new_maxp)),
            b"OS/2" => Some(std::mem::take(&mut new_os2)),
            b"post" => Some(std::mem::take(&mut new_post)),
            b"name" => Some(name.clone()),
            b"fpgm" | b"prep" | b"cvt " | b"DSIG" | b"hdmx" | b"LTSH" | b"VDMX" => continue,
            _ => None,
        };
        out_tables.push((*tag, replaced.map_or(Cow::Borrowed(*data), Cow::Owned)));
    }
    out_tables.sort_by_key(|t| t.0);
    let n = out_tables.len() as u16;
    let mut pow = 1u16;
    let mut log = 0u16;
    while pow * 2 <= n {
        pow *= 2;
        log += 1;
    }
    let mut out = Vec::with_capacity(file.len() + glyf.len());
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for v in [n, pow * 16, log, n * 16 - pow * 16] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut offset = 12 + 16 * usize::from(n);
    let mut head_at = None;
    for (tag, data) in &out_tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_at = Some(offset);
        }
        offset += data.len().div_ceil(4) * 4;
    }
    for (_, data) in &out_tables {
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let Some(head_at) = head_at else {
        return malformed("head");
    };
    let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
    Ok(out)
}

/// The bundled faces, slanted (computed once per process; `None` if one
/// couldn't be).
pub fn faces() -> Option<&'static [Vec<u8>]> {
    static FACES: OnceLock<Option<Vec<Vec<u8>>>> = OnceLock::new();
    FACES
        .get_or_init(|| {
            use claudius_gpui_theme::fonts::{FILES, MONO as UPRIGHT_MONO};
            FILES
                .iter()
                .map(|f| {
                    let family = if f.family == UPRIGHT_MONO { MONO } else { SANS };
                    let style = match f.weight.0 as u32 {
                        500 => "Medium Italic",
                        600 => "SemiBold Italic",
                        700 => "Bold Italic",
                        _ => "Italic",
                    };
                    synthesize(f.data, family, style).ok()
                })
                .collect()
        })
        .as_deref()
}

/// The faces are in this app's text system.
struct Registered(bool);

impl Global for Registered {}

/// Adds the slanted faces to `cx`'s text system (once); whether the
/// preview may ask for [`SANS`] / [`MONO`].
pub fn register(cx: &mut App) -> bool {
    if let Some(r) = cx.try_global::<Registered>() {
        return r.0;
    }
    let ok = faces().is_some_and(|faces| {
        let fonts = faces.iter().map(|f| Cow::Borrowed(f.as_slice())).collect();
        cx.text_system().add_fonts(fonts).is_ok()
    });
    cx.set_global(Registered(ok));
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use claudius_gpui_theme::fonts::FILES;

    /// Glyph `id`'s bytes in `file`.
    fn glyph_bytes(file: &[u8], id: usize) -> &[u8] {
        let t = Tables::parse(file).unwrap();
        let (head, loca, glyf) = (
            t.get(b"head").unwrap(),
            t.get(b"loca").unwrap(),
            t.get(b"glyf").unwrap(),
        );
        let long = i16_at(head, 50).unwrap() != 0;
        let off = |i: usize| {
            if long {
                u32_at(loca, 4 * i).unwrap() as usize
            } else {
                2 * usize::from(u16_at(loca, 2 * i).unwrap())
            }
        };
        &glyf[off(id)..off(id + 1)]
    }

    /// A simple glyph's points.
    fn points(file: &[u8], id: usize) -> Vec<(i32, i32)> {
        let g = glyph_bytes(file, id);
        let contours = i16_at(g, 0).unwrap();
        assert!(contours > 0, "a simple glyph");
        let o = read_simple(g, contours as usize).unwrap();
        o.xs.into_iter().zip(o.ys).collect()
    }

    /// The glyph id of `c` in a format-4 cmap (enough for ASCII).
    fn glyph_of(file: &[u8], c: char) -> usize {
        let t = Tables::parse(file).unwrap();
        let cmap = t.get(b"cmap").unwrap();
        let n = usize::from(u16_at(cmap, 2).unwrap());
        let sub = (0..n)
            .map(|i| u32_at(cmap, 4 + 8 * i + 4).unwrap() as usize)
            .find(|o| u16_at(cmap, *o).unwrap() == 4)
            .unwrap();
        let segs = usize::from(u16_at(cmap, sub + 6).unwrap()) / 2;
        let code = c as u16;
        for s in 0..segs {
            let end = u16_at(cmap, sub + 14 + 2 * s).unwrap();
            let start = u16_at(cmap, sub + 16 + 2 * segs + 2 * s).unwrap();
            if (start..=end).contains(&code) {
                let delta = u16_at(cmap, sub + 16 + 4 * segs + 2 * s).unwrap();
                let ro_at = sub + 16 + 6 * segs + 2 * s;
                let ro = usize::from(u16_at(cmap, ro_at).unwrap());
                if ro == 0 {
                    return usize::from(code.wrapping_add(delta));
                }
                let gi = u16_at(cmap, ro_at + ro + 2 * usize::from(code - start)).unwrap();
                return usize::from(gi.wrapping_add(delta));
            }
        }
        panic!("{c} unmapped")
    }

    #[test]
    fn chromium_s_synthetic_oblique_skews_x_by_a_quarter_of_y() {
        // Blink's `setSkewX(-1/4)` in Skia's y-down space: x += y / 4 up.
        assert_eq!(skew(100, 0), 100);
        assert_eq!(skew(100, 700), 275);
        assert_eq!(skew(0, -200), -50);
    }

    #[test]
    fn every_bundled_face_slants_and_keeps_its_metrics() {
        for f in &FILES {
            let slanted = synthesize(f.data, SANS, "Italic").unwrap();
            let (up, it) = (
                Tables::parse(f.data).unwrap(),
                Tables::parse(&slanted).unwrap(),
            );
            // The same glyphs, advances, shaping and cmap.
            for tag in [b"cmap", b"GSUB", b"GPOS", b"GDEF"] {
                assert_eq!(up.get(tag).unwrap(), it.get(tag).unwrap(), "{}", f.file);
            }
            assert_eq!(
                u16_at(up.get(b"maxp").unwrap(), 4),
                u16_at(it.get(b"maxp").unwrap(), 4)
            );
            let (uh, ih) = (up.get(b"hmtx").unwrap(), it.get(b"hmtx").unwrap());
            assert_eq!(uh.len(), ih.len());
            assert_eq!(u16_at(uh, 4 * 36), u16_at(ih, 4 * 36), "an advance");
            // Each side bearing moves with its glyph's box (hmtx's lsb is
            // the box's left edge from the origin).
            let metrics = usize::from(u16_at(up.get(b"hhea").unwrap(), 34).unwrap());
            let glyphs = usize::from(u16_at(up.get(b"maxp").unwrap(), 4).unwrap());
            let lsb = |h: &[u8], i: usize| {
                let at = if i < metrics {
                    4 * i + 2
                } else {
                    4 * metrics + 2 * (i - metrics)
                };
                i32::from(i16_at(h, at).unwrap())
            };
            let mut moved = 0;
            for i in 0..glyphs {
                let (ug, ig) = (glyph_bytes(f.data, i), glyph_bytes(&slanted, i));
                if ug.is_empty() {
                    continue;
                }
                let (ux, ix) = (
                    i32::from(i16_at(ug, 2).unwrap()),
                    i32::from(i16_at(ig, 2).unwrap()),
                );
                assert_eq!(lsb(uh, i) - ux, lsb(ih, i) - ix, "{} glyph {i}", f.file);
                moved += usize::from(ux != ix);
            }
            assert!(moved > glyphs / 4, "{moved} of {glyphs}");
            // The upright hinting is gone.
            assert!(it.get(b"fpgm").is_err() && it.get(b"prep").is_err());
            // The italic bits and angle (atan 1/4 = 14.04 degrees).
            let os2 = it.get(b"OS/2").unwrap();
            assert_eq!(u16_at(os2, 62).unwrap() & 0x41, 0x01);
            assert_eq!(u16_at(it.get(b"head").unwrap(), 44).unwrap() & 2, 2);
            let angle = u32_at(it.get(b"post").unwrap(), 4).unwrap() as i32 as f32 / 65536.0;
            assert!((angle + 14.036).abs() < 0.01, "{angle}");
            // The file's checksum holds (CoreText reads it as a face below).
            assert_eq!(checksum(&slanted), 0xB1B0_AFBA, "{}", f.file);
        }
    }

    #[test]
    fn an_upright_stem_leans_right_by_a_quarter_of_its_height() {
        let f = &FILES[0];
        let slanted = synthesize(f.data, SANS, "Italic").unwrap();
        let l = glyph_of(f.data, 'l');
        let up = points(f.data, l);
        let it = points(&slanted, l);
        assert_eq!(up.len(), it.len());
        for ((ux, uy), (ix, iy)) in up.iter().zip(&it) {
            assert_eq!(uy, iy);
            assert_eq!(*ix, skew(*ux, *uy));
        }
        // The stem's top is a quarter of the ascender to the right of its
        // foot.
        let top = it.iter().max_by_key(|p| p.1).unwrap();
        let foot = it.iter().filter(|p| p.1 == 0).min_by_key(|p| p.0).unwrap();
        let up_foot = up.iter().filter(|p| p.1 == 0).min_by_key(|p| p.0).unwrap();
        assert_eq!(foot.0, up_foot.0, "the baseline stays");
        assert!(
            top.0 - foot.0 >= (SKEW * top.1 as f32) as i32 - 2,
            "{top:?} {foot:?}"
        );
    }

    #[test]
    fn a_composite_glyph_moves_its_parts_with_their_height() {
        // `é`: the accent's offset is up, so it shifts right.
        let f = &FILES[0];
        let e = glyph_of(f.data, '\u{e9}');
        let g = glyph_bytes(f.data, e);
        assert!(i16_at(g, 0).unwrap() < 0, "é is a composite");
        let c = composite_glyph(g).unwrap();
        // Each component: flags, glyph, then 16-bit (dx, dy) in the output.
        let mut at = 10;
        let mut src = 10;
        loop {
            let flags = u16_at(g, src).unwrap();
            let words = flags & 1 != 0;
            let (dx, dy) = if words {
                (
                    i32::from(i16_at(g, src + 4).unwrap()),
                    i32::from(i16_at(g, src + 6).unwrap()),
                )
            } else {
                (i32::from(g[src + 4] as i8), i32::from(g[src + 5] as i8))
            };
            assert_eq!(u16_at(&c.data, at).unwrap() & 1, 1, "word arguments");
            assert_eq!(i32::from(i16_at(&c.data, at + 4).unwrap()), skew(dx, dy));
            assert_eq!(i32::from(i16_at(&c.data, at + 6).unwrap()), dy);
            src += 4 + if words { 4 } else { 2 };
            at += 8;
            if flags & 0x20 == 0 {
                break;
            }
        }
    }

    #[test]
    fn a_broken_face_is_refused_not_read_past() {
        assert_eq!(
            synthesize(b"not a font", SANS, "Italic"),
            Err(Error::Malformed("not a TrueType face"))
        );
        let mut cut = FILES[0].data.to_vec();
        cut.truncate(2000);
        assert!(synthesize(&cut, SANS, "Italic").is_err());
        assert!(synthesize(&[], SANS, "Italic").is_err());
    }

    #[test]
    fn the_names_are_the_new_family_s() {
        let n = name_table("Fam Ily", "Bold Italic");
        let count = usize::from(u16_at(&n, 2).unwrap());
        let base = usize::from(u16_at(&n, 4).unwrap());
        let get = |id: u16| -> String {
            (0..count)
                .find(|i| u16_at(&n, 6 + 12 * i + 6).unwrap() == id)
                .map(|i| {
                    let len = usize::from(u16_at(&n, 6 + 12 * i + 8).unwrap());
                    let off = usize::from(u16_at(&n, 6 + 12 * i + 10).unwrap());
                    let u: Vec<u16> = n[base + off..base + off + len]
                        .chunks(2)
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    String::from_utf16(&u).unwrap()
                })
                .unwrap()
        };
        assert_eq!(get(1), "Fam Ily");
        assert_eq!(get(16), "Fam Ily");
        assert_eq!(get(17), "Bold Italic");
        assert_eq!(get(6), "FamIly-BoldItalic");
        assert_eq!(get(4), "Fam Ily Bold Italic");
    }
}
