//! U12j1: the context overlay's "Context window exceeded" banner
//! (ContextOverlay.tsx:199) on the light themes. Its `text-red-100` on
//! `bg-red-500/10` is a dark theme's colour; the TSX adds
//! `light-theme:text-red-800`, and [`exceeded_text`] picks the same.

use std::path::Path;

use claudius_gpui_theme::ThemeName;
use claudius_overlays::view::context::exceeded_text;
use claudius_overlays::view::style::Colors;
use claudius_theme::color::{contrast, over, with_opacity};
use claudius_theme::{Theme, tailwind};

#[test]
fn the_tsx_banner_has_the_light_theme_step() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../components/overlays/ContextOverlay.tsx");
    let tsx = std::fs::read_to_string(&path).expect("ContextOverlay.tsx");
    assert!(tsx.contains(
        "\"flex items-start gap-2 rounded-md border border-red-500/40 bg-red-500/10 px-3 py-2 \
         text-[12px] text-red-100 light-theme:text-red-800\""
    ));
}

/// The banner's text in each theme, and its WCAG contrast on the tint over
/// the overlay's `--panel`, in hundredths, floored. The light themes were
/// 1.00:1 with red-100.
#[test]
fn the_banner_text_per_theme() {
    let want = [
        (ThemeName::Dark, "red-100", 1405),
        (ThemeName::Light, "red-800", 725),
        (ThemeName::Midnight, "red-100", 1457),
        (ThemeName::Paper, "red-800", 681),
        (ThemeName::Tui, "red-100", 1516),
        (ThemeName::TuiLight, "red-800", 725),
        (ThemeName::Synthwave, "red-100", 1331),
    ];
    let red = tailwind::color("red-500").expect("red-500");
    let got: Vec<(ThemeName, &str, u32)> = want
        .iter()
        .map(|(theme, name, _)| {
            let text = exceeded_text(&Colors::of(*theme));
            assert_eq!(Some(text), tailwind::color(name), "{theme:?}");
            let panel = Theme::of(*theme).palette.panel;
            let ratio = contrast(text, over(with_opacity(red, 10.), panel));
            (*theme, *name, (ratio * 100.).floor() as u32)
        })
        .collect();
    assert_eq!(got, want);
    for (theme, _, c) in got {
        let bar = if theme.is_light() { 450 } else { 700 };
        assert!(c >= bar, "{theme:?}: {c}");
    }
}
