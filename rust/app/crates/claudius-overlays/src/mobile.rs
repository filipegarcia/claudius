//! The `/mobile` card's rules (`MobileQrOverlay.tsx`, CC 2.1.271): the
//! Claude mobile app page's URL, its QR code as `lib/client/qr.ts` makes it
//! (`qrcode-generator`: type 0, the smallest version that fits; error
//! correction "M"; byte mode over `charCodeAt(i) & 0xff`; the mask with the
//! least `QRUtil.getLostPoint`, scored with the format and version bits
//! blank as its `makeImpl(true, …)` draws them), and the SVG's geometry
//! (`createSvgTag({ cellSize: 5, margin: 2, scalable: true })` drawn at
//! `h-44 w-44`). [`crate::view::mobile::MobileQrOverlayView`] draws it.
//!
//! The encoding itself (bit stream, Reed-Solomon codewords, function
//! patterns, data placement, masks, format bits) is the `qrcode` crate's;
//! only the version pick and the mask score are `qrcode-generator`'s own,
//! so the modules match the TS's bit for bit (`tests/overlays_golden.rs`
//! replays `qrcode-generator`'s matrices).

use qrcode::bits::Bits;
use qrcode::canvas::{Canvas, MaskPattern};
use qrcode::ec::construct_codewords;
use qrcode::{Color, EcLevel, Version};

/// `SLASH_LINKS.mobileApp` (ChatSurface.tsx:214).
pub const URL: &str = "https://claude.com/download";
/// `<Overlay title="Get the Claude mobile app" subtitle="/mobile" width={360}>`.
pub const TITLE: &str = "Get the Claude mobile app";
pub const SUBTITLE: &str = "/mobile";
pub const WIDTH: f32 = 360.;
/// The line over the code (MobileQrOverlay.tsx:23).
pub const HINT: &str = "Scan with your phone's camera to open the Claude mobile app page.";

/// `qrSvgTag(url, 5)`: each module's side in the SVG's units.
pub const CELL: usize = 5;
/// `margin: 2`: the SVG's white edge, in its units (not modules).
pub const MARGIN: usize = 2;
/// `[&>svg]:h-44 [&>svg]:w-44`: the SVG drawn 176 px square.
pub const DRAWN: f32 = 176.;
/// The white card's `p-3` around it.
pub const PAD: f32 = 12.;

/// A QR code's modules, row-major, `true` for dark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrMatrix {
    /// Modules per side (`getModuleCount()`).
    pub size: usize,
    /// The version (`typeNumber`).
    pub version: i16,
    /// The mask pattern picked (0-7).
    pub mask: u8,
    pub dark: Vec<bool>,
}

impl QrMatrix {
    /// `isDark(row, col)`.
    pub fn is_dark(&self, row: usize, col: usize) -> bool {
        self.dark[row * self.size + col]
    }

    /// The SVG's side in its units (`getModuleCount() * cellSize + margin * 2`).
    pub fn svg_size(&self) -> usize {
        self.size * CELL + MARGIN * 2
    }

    /// A module's side and the margin, px, once the SVG is drawn `DRAWN` px
    /// square (`viewBox`, `preserveAspectRatio="xMinYMin meet"`).
    pub fn scale(&self) -> (f32, f32) {
        let unit = DRAWN / self.svg_size() as f32;
        (unit * CELL as f32, unit * MARGIN as f32)
    }

    /// The dark runs of each row as `(row, first col, length)`: the modules
    /// to paint (adjacent ones merged so no seam shows between them).
    pub fn runs(&self) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for row in 0..self.size {
            let mut col = 0;
            while col < self.size {
                if !self.is_dark(row, col) {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < self.size && self.is_dark(row, col) {
                    col += 1;
                }
                out.push((row, start, col - start));
            }
        }
        out
    }
}

const PATTERNS: [MaskPattern; 8] = [
    MaskPattern::Checkerboard,
    MaskPattern::HorizontalLines,
    MaskPattern::VerticalLines,
    MaskPattern::DiagonalLines,
    MaskPattern::LargeCheckerboard,
    MaskPattern::Fields,
    MaskPattern::Diamonds,
    MaskPattern::Meadow,
];

/// `qrSvgTag(text)`'s modules (qr.ts:11-15): `None` past version 40.
pub fn qr(text: &str) -> Option<QrMatrix> {
    // `qrcode.stringToBytes`: each UTF-16 unit's low byte.
    let bytes: Vec<u8> = text.encode_utf16().map(|u| (u & 0xff) as u8).collect();
    let ec_level = EcLevel::M;
    // `make()`'s `typeNumber < 1` loop: the first version whose data
    // capacity holds the mode, length and data bits.
    let (version, data) = (1..=40).find_map(|v| {
        let version = Version::Normal(v);
        let mut bits = Bits::new(version);
        bits.push_byte_data(&bytes).ok()?;
        bits.push_terminator(ec_level).ok()?;
        Some((v, bits.into_bytes()))
    })?;
    let (data, ec) = construct_codewords(&data, Version::Normal(version), ec_level).ok()?;
    let mut base = Canvas::new(Version::Normal(version), ec_level);
    base.draw_all_functional_patterns();
    base.draw_data(&data, &ec);
    let size = usize::try_from(version * 4 + 17).ok()?;
    // `getBestMaskPattern`: the first pattern with the least lost point.
    let mut best: Option<(f64, usize)> = None;
    for (i, p) in PATTERNS.iter().enumerate() {
        let mut c = base.clone();
        c.apply_mask(*p);
        let mut m = colors(c);
        blank_info(&mut m, size, version);
        let lost = lost_point(&m, size);
        if best.is_none_or(|(min, _)| min > lost) {
            best = Some((lost, i));
        }
    }
    let (_, mask) = best?;
    base.apply_mask(PATTERNS[mask]);
    Some(QrMatrix {
        size,
        version,
        mask: u8::try_from(mask).ok()?,
        dark: colors(base),
    })
}

fn colors(c: Canvas) -> Vec<bool> {
    c.into_colors()
        .into_iter()
        .map(|c| c == Color::Dark)
        .collect()
}

/// `makeImpl(true, …)`'s test draw: the format bits (`setupTypeInfo`), its
/// fixed dark module and, from version 7, the version bits
/// (`setupTypeNumber`) all light.
fn blank_info(m: &mut [bool], n: usize, version: i16) {
    let mut off = |row: usize, col: usize| m[row * n + col] = false;
    for i in 0..15 {
        // Vertical, column 8.
        let row = match i {
            0..=5 => i,
            6..=7 => i + 1,
            _ => n - 15 + i,
        };
        off(row, 8);
        // Horizontal, row 8.
        let col = match i {
            0..=7 => n - i - 1,
            8 => 7,
            _ => 14 - i,
        };
        off(8, col);
    }
    off(n - 8, 8);
    if version >= 7 {
        for i in 0..18 {
            off(i / 3, i % 3 + n - 11);
            off(i % 3 + n - 11, i / 3);
        }
    }
}

/// `QRUtil.getLostPoint` (qrcode-generator): its four penalties, in its
/// arithmetic (the dark ratio's term is a float).
fn lost_point(m: &[bool], n: usize) -> f64 {
    let dark = |r: usize, c: usize| m[r * n + c];
    let mut lost = 0u64;
    // LEVEL1: a module like more than 5 of its 8 neighbours.
    for row in 0..n {
        for col in 0..n {
            let d = dark(row, col);
            let mut same = 0u64;
            for r in row.saturating_sub(1)..=(row + 1).min(n - 1) {
                for c in col.saturating_sub(1)..=(col + 1).min(n - 1) {
                    if (r, c) != (row, col) && dark(r, c) == d {
                        same += 1;
                    }
                }
            }
            if same > 5 {
                lost += 3 + same - 5;
            }
        }
    }
    // LEVEL2: 2x2 blocks of one color.
    for row in 0..n - 1 {
        for col in 0..n - 1 {
            let count = [
                dark(row, col),
                dark(row + 1, col),
                dark(row, col + 1),
                dark(row + 1, col + 1),
            ]
            .iter()
            .filter(|d| **d)
            .count();
            if count == 0 || count == 4 {
                lost += 3;
            }
        }
    }
    // LEVEL3: 1:1:3:1:1 finder-like runs, across then down.
    let finder =
        |at: &dyn Fn(usize) -> bool| at(0) && !at(1) && at(2) && at(3) && at(4) && !at(5) && at(6);
    for row in 0..n {
        for col in 0..n - 6 {
            if finder(&|k| dark(row, col + k)) {
                lost += 40;
            }
        }
    }
    for col in 0..n {
        for row in 0..n - 6 {
            if finder(&|k| dark(row + k, col)) {
                lost += 40;
            }
        }
    }
    // LEVEL4: the dark share's distance from half.
    let dark_count = m.iter().filter(|d| **d).count() as f64;
    let nf = n as f64;
    let ratio = (100. * dark_count / nf / nf - 50.).abs() / 5.;
    lost as f64 + ratio * 10.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mobile_url_is_a_version_3_code_drawn_176_px() {
        // 27 bytes: past version 2-M's 26, so version 3 (29 modules).
        let q = qr(URL).unwrap();
        assert_eq!(q.version, 3);
        assert_eq!(q.size, 29);
        assert_eq!(q.dark.len(), 29 * 29);
        assert_eq!(q.svg_size(), 149);
        let (module, margin) = q.scale();
        assert!((module - 176. * 5. / 149.).abs() < 1e-4);
        assert!((margin - 176. * 2. / 149.).abs() < 1e-4);
        // The finder's corner modules.
        assert!(q.is_dark(0, 0) && q.is_dark(0, 28) && q.is_dark(28, 0));
        assert!(!q.is_dark(7, 7));
    }

    #[test]
    fn versions_grow_with_the_byte_count() {
        // Byte capacities at M: v1 14, v2 26, v10 213 (16-bit count).
        assert_eq!(qr(&"a".repeat(14)).unwrap().version, 1);
        assert_eq!(qr(&"a".repeat(15)).unwrap().version, 2);
        assert_eq!(qr(&"a".repeat(26)).unwrap().version, 2);
        assert_eq!(qr(&"a".repeat(213)).unwrap().version, 10);
        assert_eq!(qr("").unwrap().version, 1);
        // Version 40-M holds 2,331 bytes.
        assert_eq!(qr(&"a".repeat(2331)).unwrap().version, 40);
        assert_eq!(qr(&"a".repeat(2332)), None);
        // `charCodeAt & 0xff`: "é" is one byte, "Ā" (U+0100) is 0x00.
        assert_eq!(qr("Ā").unwrap(), qr("\u{0}").unwrap());
    }

    #[test]
    fn runs_merge_adjacent_dark_modules() {
        let q = QrMatrix {
            size: 3,
            version: 1,
            mask: 0,
            dark: vec![true, true, false, false, false, false, true, false, true],
        };
        assert_eq!(q.runs(), [(0, 0, 2), (2, 0, 1), (2, 2, 1)]);
        let total: usize = qr(URL).unwrap().runs().iter().map(|r| r.2).sum();
        assert_eq!(total, qr(URL).unwrap().dark.iter().filter(|d| **d).count());
    }

    #[test]
    fn the_test_draw_blanks_the_format_and_version_bits() {
        // Version 7 (45 modules): 31 format modules (15 + 15 + the fixed
        // dark one) and 36 version modules.
        let n = 45;
        let mut m = vec![true; n * n];
        blank_info(&mut m, n, 7);
        assert_eq!(m.iter().filter(|d| !**d).count(), 31 + 36);
        assert!(!m[(n - 8) * n + 8]);
        assert!(
            !m[8 * n + 7] && m[8 * n + 6],
            "the timing column is skipped"
        );
        assert!(!m[7 * n + 8] && m[6 * n + 8]);
        let mut v6 = vec![true; 41 * 41];
        blank_info(&mut v6, 41, 6);
        assert_eq!(v6.iter().filter(|d| !**d).count(), 31);
    }

    #[test]
    fn lost_point_scores_qrcode_generator_s_four_rules() {
        // All light, 21 modules: LEVEL1 per module (3 + same - 5), LEVEL2
        // every 2x2 block, no finder runs, LEVEL4 a 50% distance.
        // Corners (3 neighbours) and edges (5) aren't over 5.
        let n = 21;
        let m = vec![false; n * n];
        let inner = (n as u64 - 2).pow(2) * (3 + 8 - 5);
        let blocks = (n as u64 - 1).pow(2) * 3;
        assert_eq!(lost_point(&m, n), (inner + blocks) as f64 + 100.);
        // The rules read rows and columns alike: a matrix and its
        // transpose score the same (the URL's code, each mask's).
        let q = qr(URL).unwrap();
        let t: Vec<bool> = (0..q.size * q.size)
            .map(|i| q.dark[(i % q.size) * q.size + i / q.size])
            .collect();
        assert_eq!(lost_point(&q.dark, q.size), lost_point(&t, q.size));
        // A finder-like run (1:1:3:1:1) in row 0 of an otherwise light
        // 7x7, and the same five dark modules out of that pattern: the
        // values `QRUtil.getLostPoint` gives (run under node@22 over the
        // same matrices).
        let mut across = vec![false; 49];
        let mut other = vec![false; 49];
        for k in [0, 2, 3, 4, 6] {
            across[k] = true;
        }
        for k in [0, 1, 3, 4, 6] {
            other[k] = true;
        }
        assert_eq!(lost_point(&across, 7), 345.59183673469386);
        assert_eq!(lost_point(&other, 7), 309.59183673469386);
    }
}
