//! U19f1: the Self-update card's tinted buttons and coloured status text
//! on the light themes. The TS's `ElectronUpdaterSettings` gives them a
//! dark theme's pale steps (`text-emerald-100` on `bg-emerald-500/15`,
//! `text-amber-200`, `text-red-300`), close to the light themes' surfaces,
//! and now their `light-theme:` 800 steps beside them; the emerald button's
//! border goes solid there too. The card picks the same steps
//! ([`tinted_look`], [`Tone::Steps`]). The drawn pixels are
//! `focus_ring_pixels.rs`'s.

use std::path::Path;

use claudius_gpui_theme::ThemeName;
use claudius_self_update::UpdaterStatus;
use claudius_theme::color::{contrast, over, with_opacity};
use claudius_theme::{Rgba, Theme, tailwind};
use claudius_updater::card::{self, ButtonKind, Tone, tinted_look};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a ported step"))
}

/// The classes the card's model follows are the TSX's (L258-292,
/// L339-377).
#[test]
fn the_tsx_card_has_the_light_theme_steps() {
    let tsx = read("components/updater/UpdaterSettingsSection.tsx");
    let card = &tsx[tsx
        .find("function ElectronUpdaterSettings")
        .expect("the card")..];
    let card = &card[..card.find("\nfunction ElectronStatusIcon").expect("its end")];
    let emerald = "border-emerald-500/40 bg-emerald-500/15 px-2 py-1 text-emerald-100 \
                   hover:bg-emerald-500/25 light-theme:border-emerald-500 light-theme:text-emerald-800\"";
    assert_eq!(card.matches(emerald).count(), 3);
    let amber = "border-amber-500/40 bg-amber-500/15 px-2 py-1 text-amber-100 \
                 hover:bg-amber-500/25 light-theme:text-amber-800\"";
    assert_eq!(card.matches(amber).count(), 1);
    let text = &tsx[tsx.find("function ElectronStatusText").expect("the text")..];
    for class in [
        "\"font-medium text-emerald-300 light-theme:text-emerald-800\"",
        "\"text-red-300 light-theme:text-red-800\"",
    ] {
        assert_eq!(text.matches(class).count(), 1, "{class}");
    }
    let amber_text = "\"font-medium text-amber-200 light-theme:text-amber-800\"";
    assert_eq!(text.matches(amber_text).count(), 2);
    // Every pale step in the card and its text has its light step.
    for pale in [
        "text-emerald-100",
        "text-amber-100",
        "text-emerald-300",
        "text-amber-200",
        "text-red-300",
    ] {
        for src in [card, &text[..text.find("\n}\n").unwrap_or(text.len())]] {
            for (i, _) in src.match_indices(pale) {
                let rest = &src[i..];
                let class = &rest[..rest.find('"').unwrap_or(rest.len())];
                assert!(class.contains("light-theme:text-"), "{class}");
            }
        }
    }
}

#[test]
fn the_buttons_take_the_light_steps() {
    for theme in ThemeName::ALL {
        let light = theme.is_light();
        let e = tinted_look(ButtonKind::Emerald, theme).expect("tinted");
        let want = if light {
            [
                ("emerald-500", 100.),
                ("emerald-500", 15.),
                ("emerald-500", 25.),
                ("emerald-800", 100.),
            ]
        } else {
            [
                ("emerald-500", 40.),
                ("emerald-500", 15.),
                ("emerald-500", 25.),
                ("emerald-100", 100.),
            ]
        };
        assert_eq!(e, want, "{theme:?}");
        let a = tinted_look(ButtonKind::Amber, theme).expect("tinted");
        let label = if light { "amber-800" } else { "amber-100" };
        assert_eq!(
            a,
            [
                ("amber-500", 40.),
                ("amber-500", 15.),
                ("amber-500", 25.),
                (label, 100.),
            ],
            "{theme:?}"
        );
        assert_eq!(tinted_look(ButtonKind::Plain, theme), None);
    }
}

/// The status texts' coloured spans, as their tone resolves in `theme`.
fn status_steps(theme: ThemeName) -> Vec<&'static str> {
    let msg = String::from("x");
    [
        UpdaterStatus::Downloaded {
            version: "1.0".into(),
        },
        UpdaterStatus::Error {
            message: msg.clone(),
        },
        UpdaterStatus::BlockedAppManagement {
            message: msg.clone(),
        },
        UpdaterStatus::FeedUnavailable { message: msg },
    ]
    .iter()
    .flat_map(|s| card::status_text(s).spans)
    .filter(|s| matches!(s.tone, Tone::Steps(..)))
    .filter_map(|s| card::tone_step(s.tone, theme))
    .collect()
}

#[test]
fn the_status_text_takes_the_light_steps() {
    for theme in ThemeName::ALL {
        let want = if theme.is_light() {
            ["emerald-800", "red-800", "amber-800", "amber-800"]
        } else {
            ["emerald-300", "red-300", "amber-200", "amber-200"]
        };
        assert_eq!(status_steps(theme), want, "{theme:?}");
    }
}

/// Each label and coloured text on what it sits on: the status row
/// (`bg-[var(--panel)]/40`) on the card (`bg-[var(--panel)]/40`) on the
/// page, then the button's fill. WCAG contrast in hundredths, floored:
/// `(theme, emerald label, hovered, amber label, hovered, the four status
/// spans)`. 4.5:1 or more on the light themes now (about 1:1 to 1.6:1
/// before), and the dark themes' pixels are as before.
#[test]
fn every_label_reads_on_every_theme() {
    let want: [(ThemeName, [u32; 8]); 7] = [
        (
            ThemeName::Dark,
            [1348, 1099, 1335, 1063, 1251, 988, 1523, 1523],
        ),
        (ThemeName::Light, [648, 589, 625, 579, 746, 824, 702, 702]),
        (
            ThemeName::Midnight,
            [1385, 1130, 1388, 1109, 1276, 1008, 1553, 1553],
        ),
        (ThemeName::Paper, [608, 556, 588, 548, 695, 768, 654, 654]),
        (
            ThemeName::Tui,
            [1485, 1216, 1476, 1181, 1332, 1052, 1621, 1621],
        ),
        (
            ThemeName::TuiLight,
            [647, 589, 625, 579, 745, 824, 701, 701],
        ),
        (
            ThemeName::Synthwave,
            [1312, 1079, 1287, 1031, 1199, 947, 1460, 1460],
        ),
    ];
    let floor2 = |x: f64| (x * 100.).floor() as u32;
    let mut got = Vec::new();
    for theme in ThemeName::ALL {
        let p = Theme::of(theme).palette;
        let row = over(
            with_opacity(p.panel, 40.),
            over(with_opacity(p.panel, 40.), p.background),
        );
        let mut cells = Vec::new();
        for kind in [ButtonKind::Emerald, ButtonKind::Amber] {
            let [_, (bg, bp), (hv, hp), (text, _)] = tinted_look(kind, theme).expect("tinted");
            let text = step(text);
            cells.push(floor2(contrast(
                text,
                over(with_opacity(step(bg), bp), row),
            )));
            cells.push(floor2(contrast(
                text,
                over(with_opacity(step(hv), hp), row),
            )));
        }
        for s in status_steps(theme) {
            cells.push(floor2(contrast(step(s), row)));
        }
        got.push((theme, <[u32; 8]>::try_from(cells).expect("8 cells")));
    }
    assert_eq!(got, want);
    for (theme, cells) in got {
        let bar = if theme.is_light() { 450 } else { 700 };
        assert!(cells.iter().all(|c| *c >= bar), "{theme:?}: {cells:?}");
    }
}
