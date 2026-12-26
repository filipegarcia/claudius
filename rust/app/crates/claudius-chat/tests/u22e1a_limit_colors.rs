//! U22e1a: the limit panels' text on the light themes. `RateLimitHitPanel`
//! (red), `RateLimitPill` (red when rejected, amber when warning) and
//! `OpusHighDemandPanel` (amber) wrote a dark theme's pale step on a `/10`
//! tint, about 1:1 on the light themes; the TS now adds the 800 step under
//! `light-theme:`, and the pill's "Slow your burn:" chips the 900 step (the
//! 800 one is under 4.5:1 on their hovered `bg-current/20`). The links,
//! Cancel and the `/model` code inherit their panel's. The views pick the
//! same steps through [`rate_limit`]'s functions.

use std::path::Path;

use claudius_chat::rate_limit;
use claudius_chat::rows::RateTone;
use claudius_gpui_theme::ThemeName;
use claudius_theme::color::{contrast, over, with_opacity};
use claudius_theme::{Rgba, Theme, tailwind};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a ported step"))
}

/// The classes the functions follow are the TSX's.
#[test]
fn the_tsx_panels_have_the_light_theme_steps() {
    let hit = read("components/chat/RateLimitHitPanel.tsx");
    assert!(hit.contains(
        "\"my-1 rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-[11px] \
         leading-5 text-red-200 light-theme:text-red-800\""
    ));
    let opus = read("components/chat/OpusHighDemandPanel.tsx");
    assert!(opus.contains(
        "\"my-1 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[11px] \
         leading-5 text-amber-200 light-theme:text-amber-800\""
    ));
    let pill = read("components/chat/SystemPill.tsx");
    let pill = &pill[pill.find("function RateLimitPill(").expect("RateLimitPill")..];
    let pill = &pill[..pill.find("\n}\n").expect("its end")];
    for tone in [
        "\"border-red-500/30 bg-red-500/10 text-red-200 light-theme:text-red-800\"",
        "\"border-amber-500/30 bg-amber-500/10 text-amber-200 light-theme:text-amber-800\"",
        "\"border-[var(--border)] bg-[var(--panel)]/40 text-[var(--muted)]\"",
    ] {
        assert_eq!(pill.matches(tone).count(), 1, "{tone}");
    }
    let chip = "\"rounded border border-current/30 bg-current/10 px-1.5 py-0.5 font-medium \
                hover:bg-current/20 light-theme:text-amber-900\"";
    assert_eq!(pill.matches(chip).count(), 3);
    // The links and Cancel set no colour of their own: they inherit.
    for src in [hit.as_str(), pill] {
        for (i, _) in src.match_indices("underline underline-offset-2") {
            let rest = &src[i..];
            let class = &rest[..rest.find('"').unwrap_or(rest.len())];
            assert!(!class.contains("text-"), "{class}");
        }
    }
}

#[test]
fn the_panels_take_the_light_steps() {
    for theme in ThemeName::ALL {
        let light = theme.is_light();
        let pick = |dark: &'static str, lit: &'static str| if light { lit } else { dark };
        assert_eq!(
            rate_limit::hit_panel_text(theme),
            pick("red-200", "red-800")
        );
        assert_eq!(
            rate_limit::opus_high_demand_text(theme),
            pick("amber-200", "amber-800")
        );
        assert_eq!(
            rate_limit::pill_text(RateTone::Rejected, theme),
            Some(pick("red-200", "red-800"))
        );
        assert_eq!(
            rate_limit::pill_text(RateTone::Warning, theme),
            Some(pick("amber-200", "amber-800"))
        );
        assert_eq!(rate_limit::pill_text(RateTone::Plain, theme), None);
        assert_eq!(
            rate_limit::pill_chip_text(theme),
            light.then_some("amber-900")
        );
    }
}

/// `layers` (a Tailwind step at a %, bottom first) over `under`.
fn tinted(layers: &[(&str, f64)], under: Rgba) -> Rgba {
    layers
        .iter()
        .fold(under, |u, (s, pct)| over(with_opacity(step(s), *pct), u))
}

/// Each panel's text on its tint over the chat's `--background`, WCAG
/// contrast in hundredths, floored: `(theme, [hit, pill rejected, pill
/// warning, chip, chip hovered, opus, opus /model])`. The light themes'
/// were about 1:1 with the pale steps; now 4.5:1 or more. The dark
/// themes' pixels are as before.
#[test]
fn the_limit_colour_table() {
    let want: [(ThemeName, [u32; 7]); 7] = [
        (ThemeName::Dark, [1267, 1267, 1382, 1070, 787, 1382, 1041]),
        (ThemeName::Light, [696, 696, 633, 686, 578, 633, 572]),
        (
            ThemeName::Midnight,
            [1285, 1285, 1409, 1096, 806, 1409, 1068],
        ),
        (ThemeName::Paper, [648, 648, 591, 643, 543, 591, 539]),
        (ThemeName::Tui, [1363, 1363, 1514, 1207, 889, 1514, 1167]),
        (ThemeName::TuiLight, [695, 695, 632, 685, 577, 632, 572]),
        (
            ThemeName::Synthwave,
            [1213, 1213, 1337, 1036, 765, 1337, 1011],
        ),
    ];
    let floor2 = |x: f64| (x * 100.).floor() as u32;
    let mut got = Vec::new();
    for theme in ThemeName::ALL {
        let bg = Theme::of(theme).palette.background;
        let red = tinted(&[("red-500", 10.)], bg);
        let amber = tinted(&[("amber-500", 10.)], bg);
        let warn = rate_limit::pill_text(RateTone::Warning, theme).expect("amber");
        let chip = rate_limit::pill_chip_text(theme).unwrap_or(warn);
        let opus = rate_limit::opus_high_demand_text(theme);
        let cells = [
            contrast(step(rate_limit::hit_panel_text(theme)), red),
            contrast(
                step(rate_limit::pill_text(RateTone::Rejected, theme).expect("red")),
                red,
            ),
            contrast(step(warn), amber),
            contrast(step(chip), tinted(&[(chip, 10.)], amber)),
            contrast(step(chip), tinted(&[(chip, 20.)], amber)),
            contrast(step(opus), amber),
            contrast(step(opus), tinted(&[("amber-500", 15.)], amber)),
        ]
        .map(floor2);
        got.push((theme, cells));
    }
    assert_eq!(got, want);
    for (theme, cells) in got {
        let bar = if theme.is_light() { 450 } else { 700 };
        assert!(cells.iter().all(|c| *c >= bar), "{theme:?}: {cells:?}");
    }
}
