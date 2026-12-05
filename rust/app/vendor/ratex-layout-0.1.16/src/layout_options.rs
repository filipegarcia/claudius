use ratex_font::{get_global_metrics, MathConstants};
use ratex_types::color::Color;
use ratex_types::math_style::MathStyle;

/// Metrics of a glyph the KaTeX fonts lack, in em, as the host's fallback font draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FallbackGlyphMetrics {
    pub width: f64,
    pub height: f64,
    pub depth: f64,
}

/// Layout options passed through the layout tree.
#[derive(Debug, Clone)]
pub struct LayoutOptions {
    pub style: MathStyle,
    pub color: Color,
    /// When set (e.g. in align/aligned), cap relation spacing to this many mu for consistency.
    pub align_relation_spacing: Option<f64>,
    /// When inside \\left...\\right, the stretch height for \\middle delimiters (second pass only).
    pub leftright_delim_height: Option<f64>,
    /// Extra horizontal kern between glyphs (em), e.g. for custom text tracking.
    pub inter_glyph_kern_em: f64,
    /// Explicit TeX sizing multiplier currently in force (`1.0` for `\normalsize`).
    ///
    /// This is layout state propagated through `\tiny` ... `\Huge`; callers
    /// should normally leave it at its default.
    pub explicit_size_multiplier: f64,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            style: MathStyle::Display,
            color: Color::BLACK,
            align_relation_spacing: None,
            leftright_delim_height: None,
            inter_glyph_kern_em: 0.0,
            explicit_size_multiplier: 1.0,
        }
    }
}

/// KaTeX `sizeMultipliers`: the font size of sizes 1–11 (`\tiny` … `\Huge`,
/// 6 is `\normalsize`) in em of `\normalsize`.
const SIZE_MULTIPLIERS: [f64; 11] = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.2, 1.44, 1.728, 2.074, 2.488];

/// KaTeX `sizeStyleMap`: the size of the script and scriptscript styles for
/// each text size 1–11 (TeX's `\scriptfont` / `\scriptscriptfont` sizes).
const SCRIPT_SIZES: [[usize; 2]; 11] = [
    [1, 1],
    [1, 1],
    [1, 1],
    [2, 1],
    [2, 1],
    [3, 1],
    [4, 2],
    [6, 3],
    [7, 6],
    [8, 7],
    [10, 9],
];

impl LayoutOptions {
    /// KaTeX `options.textSize`: the size (1–11) `explicit_size_multiplier`
    /// names, `None` for a multiplier outside KaTeX's table.
    fn text_size(&self) -> Option<usize> {
        SIZE_MULTIPLIERS
            .iter()
            .position(|&m| (m - self.explicit_size_multiplier).abs() < 1e-9)
            .map(|i| i + 1)
    }

    /// KaTeX `sizeAtStyle(textSize, style)`: the size (1–11) `style` is set
    /// at under the current sizing command, so script under `\large` is
    /// size 4 (0.8), not 0.7 × 1.2.
    pub fn size_at(&self, style: MathStyle) -> Option<usize> {
        let text = self.text_size()?;
        Some(match style.size_index() {
            0 => text,
            i => SCRIPT_SIZES[text - 1][i - 1],
        })
    }

    /// KaTeX `getGlobalMetrics(size)`: the sigma table of `style` at its
    /// size (text from size 5, script at 3–4, scriptscript below), so
    /// `\tiny` text uses the scriptscript constants and `\Large` script the
    /// text ones.
    pub fn metrics_at(&self, style: MathStyle) -> &'static MathConstants {
        match self.size_at(style) {
            Some(size) if size >= 5 => get_global_metrics(0),
            Some(size) if size >= 3 => get_global_metrics(1),
            Some(_) => get_global_metrics(2),
            None => get_global_metrics(style.size_index()),
        }
    }

    /// KaTeX `options.sizeMultiplier` for `style`: its font size in em of
    /// `\normalsize` text, sizing commands included.
    pub fn size_multiplier_at(&self, style: MathStyle) -> f64 {
        match self.size_at(style) {
            Some(size) => SIZE_MULTIPLIERS[size - 1],
            None => style.size_multiplier() * self.explicit_size_multiplier,
        }
    }

    pub fn metrics(&self) -> &'static MathConstants {
        self.metrics_at(self.style)
    }

    /// KaTeX `options.sizeMultiplier`: the current font size in em of
    /// `\normalsize` text (the style's and any sizing command's).
    pub fn size_multiplier(&self) -> f64 {
        self.size_multiplier_at(self.style)
    }

    pub fn with_style(&self, style: MathStyle) -> Self {
        Self {
            style,
            color: self.color,
            align_relation_spacing: self.align_relation_spacing,
            leftright_delim_height: self.leftright_delim_height,
            inter_glyph_kern_em: self.inter_glyph_kern_em,
            explicit_size_multiplier: self.explicit_size_multiplier,
        }
    }

    pub fn with_color(&self, color: Color) -> Self {
        Self {
            style: self.style,
            color,
            align_relation_spacing: self.align_relation_spacing,
            leftright_delim_height: self.leftright_delim_height,
            inter_glyph_kern_em: self.inter_glyph_kern_em,
            explicit_size_multiplier: self.explicit_size_multiplier,
        }
    }

    pub fn with_inter_glyph_kern(&self, em: f64) -> Self {
        Self {
            inter_glyph_kern_em: em,
            ..self.clone()
        }
    }

    pub(crate) fn with_explicit_size_multiplier(&self, multiplier: f64) -> Self {
        Self {
            explicit_size_multiplier: multiplier,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_inter_glyph_kern_option_survives_option_derivation() {
        let options = LayoutOptions::default()
            .with_inter_glyph_kern(0.02)
            .with_style(MathStyle::Script)
            .with_color(Color::new(0.1, 0.2, 0.3, 1.0));

        assert_eq!(options.inter_glyph_kern_em, 0.02);
        assert_eq!(options.explicit_size_multiplier, 1.0);
    }

    fn sized(style: MathStyle, multiplier: f64) -> LayoutOptions {
        LayoutOptions::default()
            .with_style(style)
            .with_explicit_size_multiplier(multiplier)
    }

    /// KaTeX `sizeAtStyle` / `sizeStyleMap`: the script and scriptscript
    /// sizes of each text size, and `sizeMultipliers` for them.
    #[test]
    fn size_at_style_follows_the_size_style_map() {
        let cases = [
            // (text size multiplier, style, size, sizeMultiplier)
            (1.0, MathStyle::Display, 6, 1.0),
            (1.0, MathStyle::TextCramped, 6, 1.0),
            (1.0, MathStyle::Script, 3, 0.7),
            (1.0, MathStyle::ScriptScriptCramped, 1, 0.5),
            (1.2, MathStyle::Text, 7, 1.2),
            (1.2, MathStyle::ScriptCramped, 4, 0.8),
            (1.2, MathStyle::ScriptScript, 2, 0.6),
            (1.44, MathStyle::Script, 6, 1.0),
            (1.728, MathStyle::ScriptScript, 6, 1.0),
            (2.074, MathStyle::Script, 8, 1.44),
            (2.488, MathStyle::Script, 10, 2.074),
            (2.488, MathStyle::ScriptScript, 9, 1.728),
            (0.9, MathStyle::Script, 2, 0.6),
            (0.8, MathStyle::Script, 2, 0.6),
            (0.7, MathStyle::Script, 1, 0.5),
            (0.5, MathStyle::Text, 1, 0.5),
        ];
        for (multiplier, style, size, size_multiplier) in cases {
            let options = sized(style, multiplier);
            assert_eq!(options.size_at(style), Some(size), "{multiplier} {style:?}");
            assert_eq!(
                options.size_multiplier(),
                size_multiplier,
                "{multiplier} {style:?}"
            );
        }
        // A multiplier outside KaTeX's table scales the style's own.
        let odd = sized(MathStyle::Script, 1.1);
        assert_eq!(odd.size_at(MathStyle::Script), None);
        assert!((odd.size_multiplier() - 0.77).abs() < 1e-12);
        assert_eq!(odd.metrics().quad, get_global_metrics(1).quad);
    }

    /// KaTeX `getGlobalMetrics(size)`: the text constants from size 5, the
    /// script ones at sizes 3-4, the scriptscript ones below.
    #[test]
    fn get_global_metrics_follows_the_size() {
        let quad = |style: MathStyle, multiplier: f64| sized(style, multiplier).metrics().quad;
        assert_eq!(quad(MathStyle::Text, 1.0), 1.0);
        assert_eq!(quad(MathStyle::Script, 1.0), 1.171);
        assert_eq!(quad(MathStyle::ScriptScript, 1.0), 1.472);
        assert_eq!(quad(MathStyle::Text, 0.9), 1.0);
        assert_eq!(quad(MathStyle::Text, 0.8), 1.171);
        assert_eq!(quad(MathStyle::Text, 0.7), 1.171);
        assert_eq!(quad(MathStyle::Text, 0.6), 1.472);
        assert_eq!(quad(MathStyle::Script, 1.2), 1.171);
        assert_eq!(quad(MathStyle::Script, 1.44), 1.0);
        assert_eq!(quad(MathStyle::ScriptScript, 1.44), 1.171);
        assert_eq!(quad(MathStyle::ScriptScript, 2.074), 1.0);
        let options = sized(MathStyle::Text, 1.2);
        assert_eq!(options.metrics_at(MathStyle::Script).quad, 1.171);
        assert!((options.size_multiplier_at(MathStyle::Script) - 0.8).abs() < 1e-12);
    }
}
