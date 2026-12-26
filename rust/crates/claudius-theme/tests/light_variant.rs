//! U12j1: globals.css's `light-theme:` variant, and the steps the tinted
//! panels take under it.
//!
//! A tinted panel's text (`text-red-100` on `bg-red-500/10`, …) is a dark
//! theme's colour: on the three light palettes it sits at about 1:1 on its
//! tint. Each such site in the TS adds the 800 step of its hue under the
//! variant (`text-red-100 light-theme:text-red-800`), and the native views
//! pick the same with [`ThemeName::light_theme`]. This file pins the
//! variant's themes to [`ThemeName::is_light`] and checks the decision's
//! bar: 4.5:1 or more on every light surface, under every tint the sites
//! use. The 800 step clears it everywhere but under two hovered controls'
//! own fills, which take the 900 step.

use claudius_theme::color::{self, Rgba, contrast, over};
use claudius_theme::{Theme, ThemeName, tailwind};

fn read(rel: &str) -> String {
    let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a ported Tailwind step"))
}

/// The `data-theme` ids `@custom-variant light-theme (…)` names, in order,
/// or why it isn't the shape the native side models.
fn variant_themes(css: &str) -> Result<Vec<String>, String> {
    let head = "@custom-variant light-theme (";
    let at = css.find(head).ok_or("no `@custom-variant light-theme`")?;
    let body = &css[at + head.len()..];
    let body = &body[..body.find(");").ok_or("unterminated")?];
    let list = body
        .strip_prefix("&:where(")
        .and_then(|l| l.strip_suffix(')'))
        .ok_or_else(|| format!("not `&:where(…)`: {body:?}"))?;
    list.split(", ")
        .map(|sel| {
            sel.strip_prefix("[data-theme=\"")
                .and_then(|s| s.strip_suffix("\"] *"))
                .map(str::to_owned)
                .ok_or_else(|| format!("not `[data-theme=\"…\"] *`: {sel:?}"))
        })
        .collect()
}

fn light_ids() -> Vec<String> {
    ThemeName::ALL
        .iter()
        .filter(|t| t.is_light())
        .map(|t| t.id().to_owned())
        .collect()
}

#[test]
fn globals_css_declares_the_variant_over_the_light_themes() {
    let css = read("../../../app/globals.css");
    assert_eq!(css.matches("@custom-variant light-theme").count(), 1);
    assert_eq!(variant_themes(&css), Ok(light_ids()));
    // The light themes are the palettes `is_dark` leaves out, and the
    // light ones by their background.
    for t in ThemeName::ALL {
        assert_eq!(t.is_light(), !t.is_dark(), "{t:?}");
        let bright = color::luminance(Theme::of(t).palette.background) > 0.5;
        assert_eq!(t.is_light(), bright, "{t:?}");
        assert_eq!(
            t.light_theme("red-100", "red-800"),
            if bright { "red-800" } else { "red-100" }
        );
    }
}

#[test]
fn the_variant_check_catches_changes() {
    let css = read("../../../app/globals.css");
    for (from, to) in [
        ("[data-theme=\"paper\"] *, ", ""),
        (
            "[data-theme=\"tui-light\"] *)",
            "[data-theme=\"tui-light\"] *, [data-theme=\"midnight\"] *)",
        ),
        ("(&:where(", "(&:is("),
        ("[data-theme=\"light\"] *", "[data-theme=\"light\"]"),
        ("@custom-variant light-theme", "@custom-variant light"),
    ] {
        assert_eq!(css.matches(from).count(), 1, "{from:?}");
        let changed = css.replacen(from, to, 1);
        assert_ne!(
            variant_themes(&changed),
            Ok(light_ids()),
            "editing {from:?} went unnoticed"
        );
    }
}

/// A backdrop: its layers (`("red-500", 10.)` is `bg-red-500/10`; a
/// control's own fill goes on top of its panel's tint) over a surface.
type Layers = &'static [(&'static str, f64)];

fn backdrop(layers: Layers, surface: Rgba) -> Rgba {
    layers.iter().fold(surface, |under, (name, pct)| {
        over(color::with_opacity(step(name), *pct), under)
    })
}

/// Each light palette's surfaces a panel can sit on.
fn surfaces(t: ThemeName) -> [Rgba; 3] {
    let p = Theme::of(t).palette;
    [p.background, p.panel, p.panel_2]
}

/// The lowest contrast of `text` on a backdrop across `themes`' surfaces,
/// in hundredths, floored.
fn worst(text: Rgba, layers: Layers, themes: &[ThemeName]) -> u32 {
    let mut min = f64::INFINITY;
    for t in themes {
        for s in surfaces(*t) {
            min = min.min(contrast(text, backdrop(layers, s)));
        }
    }
    (min * 100.).floor() as u32
}

fn light() -> Vec<ThemeName> {
    ThemeName::ALL
        .into_iter()
        .filter(|t| t.is_light())
        .collect()
}

fn dark() -> Vec<ThemeName> {
    ThemeName::ALL.into_iter().filter(|t| t.is_dark()).collect()
}

const E10: Layers = &[("emerald-500", 10.)];
const R10: Layers = &[("red-500", 10.)];
const A10: Layers = &[("amber-500", 10.)];

/// Where the sites' text sits, and the step each takes on the light
/// themes: `(what, light step, backdrop, its worst contrast)`. Worst over
/// the light themes' `--background`, `--panel` and `--panel-2`, at full
/// strength (a span the TS dims with `opacity-*` is dimmer on every theme).
const SITES: [(&str, &str, Layers, u32); 14] = [
    // DiffViewer's `+` row, FastModeNoticePanel (positive),
    // ImportHealDialog's "Settings restored.".
    ("emerald tint", "emerald-800", E10, 571),
    // The updater card's emerald buttons, and hovered.
    (
        "emerald button",
        "emerald-800",
        &[("emerald-500", 15.)],
        548,
    ),
    (
        "emerald button:hover",
        "emerald-800",
        &[("emerald-500", 25.)],
        506,
    ),
    // "Update ready: Claudius …", on the card.
    ("emerald text", "emerald-800", &[], 620),
    // DiffViewer's `-` row, AuthFailedPanel, ContextOverlay's exceeded
    // banner, RateLimitHitPanel (and its links and Cancel, which inherit
    // it), RateLimitPill (rejected), ImportHealDialog's error.
    ("red tint", "red-800", R10, 601),
    // AuthFailedPanel's "Open accounts" (`bg-red-500/20`, hovered `/30`):
    // the 800 step is under 4.5:1 hovered, so the link takes the 900.
    (
        "open accounts",
        "red-900",
        &[("red-500", 10.), ("red-500", 20.)],
        566,
    ),
    (
        "open accounts:hover",
        "red-900",
        &[("red-500", 10.), ("red-500", 30.)],
        502,
    ),
    // "Updater error: …", on the card.
    ("red text", "red-800", &[], 685),
    // FastModeNoticePanel (negative), RateLimitPill (warning),
    // OpusHighDemandPanel.
    ("amber tint", "amber-800", A10, 549),
    // OpusHighDemandPanel's `/model` (`bg-amber-500/15`).
    (
        "amber code",
        "amber-800",
        &[("amber-500", 10.), ("amber-500", 15.)],
        506,
    ),
    // RateLimitPill's chips (`bg-current/10`, hovered `/20`): the 800 step
    // is under 4.5:1 hovered, so they take the 900.
    (
        "amber chip",
        "amber-900",
        &[("amber-500", 10.), ("amber-900", 10.)],
        599,
    ),
    (
        "amber chip:hover",
        "amber-900",
        &[("amber-500", 10.), ("amber-900", 20.)],
        508,
    ),
    // The updater card's amber button, hovered.
    (
        "amber button:hover",
        "amber-800",
        &[("amber-500", 25.)],
        501,
    ),
    // "macOS blocked the update." / "Update check couldn't complete.".
    ("amber text", "amber-800", &[], 583),
];

/// Every site's light step reads at 4.5:1 or more. The 800 step does
/// everywhere but on two hovered controls, where the 900 does.
#[test]
fn every_site_reads_on_the_light_themes() {
    let got: Vec<(&str, &str, u32)> = SITES
        .iter()
        .map(|(what, s, layers, _)| (*what, *s, worst(step(s), layers, &light())))
        .collect();
    let want: Vec<(&str, &str, u32)> = SITES.iter().map(|(w, s, _, c)| (*w, *s, *c)).collect();
    assert_eq!(got, want);
    for (what, _, _, c) in SITES {
        assert!(c >= 450, "{what}: {c}");
    }
    // The 900 step only where the 800 one falls short, in one of the
    // control's states (`open accounts` and `open accounts:hover`).
    for (what, s, _, _) in SITES.iter().filter(|s| s.1.ends_with("-900")) {
        let control = what.split(':').next().unwrap_or(what);
        let s800 = s.replace("-900", "-800");
        let c800 = SITES
            .iter()
            .filter(|(w, ..)| w.split(':').next() == Some(control))
            .map(|(_, _, layers, _)| worst(step(&s800), layers, &light()))
            .min();
        assert!(c800 < Some(450), "{what}: {s800} reads ({c800:?})");
    }
}

/// What the variant fixes: each pale base class the sites write is under
/// 2:1 on its light backdrop (WCAG asks 4.5:1), and over 8:1 on the dark
/// themes, whose pixels stay as they were.
#[test]
fn the_base_classes_only_read_on_the_dark_themes() {
    // (base step, its backdrop, worst light, worst dark)
    let want: [(&str, Layers, u32, u32); 10] = [
        ("emerald-100", E10, 100, 1220),
        ("emerald-100", &[("emerald-500", 15.)], 101, 1124),
        ("emerald-200", E10, 101, 1081),
        ("emerald-300", &[], 124, 1041),
        ("red-100", R10, 100, 1190),
        ("red-200", R10, 103, 1002),
        ("red-300", &[], 157, 822),
        ("amber-100", A10, 101, 1212),
        ("amber-100", &[("amber-500", 15.)], 100, 1102),
        ("amber-200", A10, 100, 1082),
    ];
    let got: Vec<(&str, Layers, u32, u32)> = want
        .iter()
        .map(|(base, layers, _, _)| {
            (
                *base,
                *layers,
                worst(step(base), layers, &light()),
                worst(step(base), layers, &dark()),
            )
        })
        .collect();
    assert_eq!(got, want);
    assert!(got.iter().all(|(_, _, l, d)| *l < 200 && *d >= 800));
}
