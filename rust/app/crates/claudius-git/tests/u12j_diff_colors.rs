//! U12j: the `DiffViewer`'s row colors (`rowClass`, DiffViewer.tsx:116) in
//! each of the seven themes, as chosen ([`diff_row_colors`]) and as drawn
//! (the pixels of an offscreen frame).
//!
//! The TS gives the `+` and `-` rows `bg-emerald-500/10 text-emerald-100
//! light-theme:text-emerald-800` and `bg-red-500/10 text-red-100
//! light-theme:text-red-800` (U12j1). Before, without the variant, the
//! pale steps were a dark theme's colors on every theme: 1.00:1 to 1.08:1
//! on the three light themes' rows. Now the light themes take the 800
//! steps, 6.16:1 or more, and the dark themes keep their pixels. The
//! viewer mirrors the TS; [`TS_FAULT`], the themes the TS drew unreadable,
//! is empty since.

use std::path::Path;

use claudius_git::diff::{Line, parse_unified_diff};
use claudius_git::view::diff_row_colors;
use claudius_gpui_theme::ThemeName;
use claudius_theme::color::{contrast, luminance, over};
use claudius_theme::{Rgba, Theme};

/// Every kind of row: 4 meta, the hunk, a context row, a `-`, two `+`, two
/// context rows.
const DIFF: &str = "diff --git a/lib/server/git.ts b/lib/server/git.ts\nindex 3f2a1c0..9b8e7d1 100644\n--- a/lib/server/git.ts\n+++ b/lib/server/git.ts\n@@ -12,4 +12,5 @@ export async function gitStatus(root: string) {\n   const args = [\"status\", \"--porcelain=v1\", \"-z\"];\n-  const out = await run(\"git\", args, { cwd: root });\n+  // One full-repository status per refresh.\n+  const out = await run(\"git\", args, { cwd: root, timeoutMs: 15_000 });\n   return parsePorcelain(out);\n }\n";

/// The themes whose `+` / `-` text the TS draws unreadable: light, paper
/// and tui-light until U12j1 gave the rows their `light-theme:` steps. A
/// theme that reads badly must be on it, and one that reads well off it.
const TS_FAULT: [ThemeName; 0] = [];

fn rgb8(c: Rgba) -> [u8; 3] {
    let [r, g, b, _] = c.to_rgba8();
    [r, g, b]
}

fn line(kind: &str) -> Line {
    parse_unified_diff(DIFF)
        .into_iter()
        .find(|l| l.kind() == kind)
        .unwrap_or_else(|| panic!("no {kind} row"))
}

/// A row's background as the eye sees it (over the viewer's
/// `bg-[var(--background)]`) and its text color (the body's
/// `--foreground` where the row has no class).
fn seen(kind: &str, theme: ThemeName) -> (Rgba, Rgba) {
    let p = Theme::of(theme).palette;
    let (bg, fg) = diff_row_colors(&line(kind), theme);
    (
        bg.map_or(p.background, |bg| over(bg, p.background)),
        fg.unwrap_or(p.foreground),
    )
}

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The classes this file's numbers were taken from are still the TSX's:
/// each tinted row's pale step and its `light-theme:` 800 step, the variant
/// globals.css declares over the light themes. When this fails the TS's
/// diff colors moved: port them to `diff_row_colors` and redo the tables
/// below.
#[test]
fn the_tsx_still_has_its_row_classes() {
    let tsx = read("components/git/DiffViewer.tsx");
    let row_class = &tsx[tsx.find("function rowClass").expect("rowClass")..];
    let row_class = &row_class[..row_class.find("\n}\n").expect("its end")];
    let returns: Vec<&str> = row_class
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("return "))
        .collect();
    assert_eq!(
        returns,
        [
            r#"return cn("bg-emerald-500/10 text-emerald-100 light-theme:text-emerald-800");"#,
            r#"return cn("bg-red-500/10 text-red-100 light-theme:text-red-800");"#,
            r#"return "bg-[var(--panel-2)]/60 text-[var(--muted)]";"#,
            r#"return "text-[var(--muted)]";"#,
            r#"return "";"#,
        ]
    );
    // No other per-theme variant (Tailwind's `dark:`, a `data-theme`
    // selector) in the viewer, and no stylesheet rule restyling these
    // utilities: `light-theme:` is the variant over the light themes
    // (claudius-theme's `light_variant` test pins its themes).
    assert!(!tsx.contains("dark:") && !tsx.contains("data-theme"));
    let css = read("app/globals.css");
    assert!(css.contains("@custom-variant light-theme ("));
    for needle in [".text-emerald-", ".text-red-", ".bg-emerald-", ".bg-red-"] {
        assert!(!css.contains(needle), "globals.css restyles {needle}");
    }
}

/// The chosen colors are those classes, in every theme: the Tailwind
/// steps as Chromium paints them (the text's 800 step on the light
/// themes, its pale step on the dark ones), and the palette's `--panel-2`
/// / `--muted` for the hunk and meta rows.
#[test]
fn the_rows_are_the_tsx_classes_in_every_theme() {
    for theme in ThemeName::ALL {
        let p = Theme::of(theme).palette;
        let (bg, fg) = diff_row_colors(&line("add"), theme);
        // bg-emerald-500/10: `oklch(69.6% 0.17 162.48)`, #00bc7d, at 10%.
        let bg = bg.expect("the + row's background");
        assert_eq!(rgb8(bg), [0x00, 0xbc, 0x7d], "{theme:?}");
        assert!((bg.a - 0.1).abs() < 1e-6, "{theme:?}: {}", bg.a);
        // text-emerald-100: `oklch(95% 0.052 163.051)`; on the light
        // themes light-theme:text-emerald-800, `oklch(43.2% 0.095 166.913)`.
        let want = if theme.is_light() {
            [0x00, 0x60, 0x45]
        } else {
            [0xd0, 0xfa, 0xe5]
        };
        assert_eq!(fg.map(rgb8), Some(want), "{theme:?}");

        let (bg, fg) = diff_row_colors(&line("del"), theme);
        // bg-red-500/10: `oklch(63.7% 0.237 25.331)`, #fb2c36, at 10%.
        let bg = bg.expect("the - row's background");
        assert_eq!(rgb8(bg), [0xfb, 0x2c, 0x36], "{theme:?}");
        assert!((bg.a - 0.1).abs() < 1e-6, "{theme:?}: {}", bg.a);
        // text-red-100: `oklch(93.6% 0.032 17.717)`; on the light themes
        // light-theme:text-red-800, `oklch(44.4% 0.177 26.899)`.
        let want = if theme.is_light() {
            [0x9f, 0x07, 0x12]
        } else {
            [0xff, 0xe2, 0xe2]
        };
        assert_eq!(fg.map(rgb8), Some(want), "{theme:?}");

        let (bg, fg) = diff_row_colors(&line("hunk"), theme);
        let bg = bg.expect("the hunk row's background");
        assert_eq!(rgb8(bg), rgb8(p.panel_2), "{theme:?}");
        assert!((bg.a - 0.6).abs() < 1e-6, "{theme:?}: {}", bg.a);
        assert_eq!(fg, Some(p.muted), "{theme:?}");

        assert_eq!(
            diff_row_colors(&line("meta"), theme),
            (None, Some(p.muted)),
            "{theme:?}"
        );
        assert_eq!(
            diff_row_colors(&line("ctx"), theme),
            (None, None),
            "{theme:?}"
        );
    }
}

/// What those classes come to on each theme's `--background`
/// (`globals.css` L10-83): the row as seen, its text, and the WCAG
/// contrast between them in hundredths, floored (1543 is 15.43:1). The
/// light rows were 100 to 108 (1.00:1 to 1.08:1) with the pale steps.
#[test]
fn the_seen_colors_and_their_contrast_per_theme() {
    // (theme, + row, + contrast, - row, - contrast)
    let want = [
        (ThemeName::Dark, "#0a1d17", 1543, "#230e10", 1504),
        (ThemeName::Light, "#e1f4ed", 662, "#fae5e6", 696),
        (ThemeName::Midnight, "#061b1e", 1563, "#1f0c17", 1526),
        (ThemeName::Paper, "#ddecdc", 616, "#f6ddd5", 648),
        (ThemeName::Tui, "#00130c", 1685, "#190405", 1618),
        (ThemeName::TuiLight, "#e1f4eb", 661, "#fae5e4", 695),
        (ThemeName::Synthwave, "#121b33", 1504, "#2b0c2c", 1440),
    ];
    let floor2 = |x: f64| (x * 100.).floor() as u32;
    let mut got = Vec::new();
    for theme in ThemeName::ALL {
        let (add_bg, add_fg) = seen("add", theme);
        let (del_bg, del_fg) = seen("del", theme);
        let h = |c: Rgba| {
            let [r, g, b] = rgb8(c);
            format!("#{r:02x}{g:02x}{b:02x}")
        };
        got.push((
            theme,
            h(add_bg),
            floor2(contrast(add_fg, add_bg)),
            h(del_bg),
            floor2(contrast(del_fg, del_bg)),
        ));
    }
    let want: Vec<_> = want
        .into_iter()
        .map(|(t, a, ac, d, dc)| (t, a.to_string(), ac, d.to_string(), dc))
        .collect();
    assert_eq!(got, want);
}

/// The fault, as a ratchet: on [`TS_FAULT`]'s themes the `+` / `-` text
/// would be under 1.5:1 on its row; on the light themes it is at least
/// 4.5:1 (WCAG's bar for text) and on the dark ones over 7:1. The context
/// rows are fine everywhere.
#[test]
fn the_light_themes_are_the_ts_fault_and_the_dark_ones_read_well() {
    for theme in ThemeName::ALL {
        for kind in ["add", "del"] {
            let (bg, fg) = seen(kind, theme);
            let c = contrast(fg, bg);
            if TS_FAULT.contains(&theme) {
                assert!(
                    c < 1.5,
                    "{theme:?} {kind}: {c:.2}:1 reads now: take it off TS_FAULT"
                );
            } else if theme.is_light() {
                assert!(c >= 4.5, "{theme:?} {kind}: {c:.2}:1");
            } else {
                assert!(c >= 7.0, "{theme:?} {kind}: {c:.2}:1");
            }
        }
        for kind in ["ctx", "meta", "hunk"] {
            let (bg, fg) = seen(kind, theme);
            let c = contrast(fg, bg);
            assert!(c >= 3.0, "{theme:?} {kind}: {c:.2}:1");
        }
    }
    // The palette's own light themes are the variant's, so a new one
    // can't be missed.
    for theme in ThemeName::ALL {
        let light = luminance(Theme::of(theme).palette.background) > 0.5;
        assert_eq!(theme.is_light(), light, "{theme:?}");
    }
}

/// The drawn frame has those colors: each row's background (the last
/// pixel of its scanlines) and, on the `+` / `-` rows, the text's own
/// color where a glyph covers a whole pixel. Skipped without Metal.
#[cfg(target_os = "macos")]
#[test]
fn the_drawn_rows_have_the_chosen_colors() {
    use std::sync::Arc;

    use claudius_gpui_theme::icons::IconAssets;
    use gpui::{
        AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement, ParentElement as _,
        Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Viewer(ThemeName);
    impl Render for Viewer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(claudius_git::view::diff_viewer(DIFF, false, self.0))
        }
    }

    if let Err(e) = MetalHeadlessRenderer::new() {
        // GF817: CI can ask for the pixels.
        let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
        assert!(!required, "no Metal renderer: {e}");
        eprintln!("no Metal renderer ({e}): skipped");
        return;
    }
    const WIDTH: f32 = 760.;
    const ROW: f32 = 20.;
    let kinds: Vec<&str> = parse_unified_diff(DIFF).iter().map(Line::kind).collect();
    assert_eq!(
        kinds,
        [
            "meta", "meta", "meta", "meta", "hunk", "ctx", "del", "add", "add", "ctx", "ctx"
        ]
    );
    for theme in ThemeName::ALL {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let (handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(WIDTH), px(240.)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| cx.new(|_| Viewer(theme)),
                )
            })
            .expect("the window");
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("the window");
        }
        let frame = cx.capture_screenshot(handle).expect("a screenshot");
        let scale = frame.width() as f32 / WIDTH;
        let near =
            |a: [u8; 3], b: [u8; 3], by: u8| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= by);
        let pixel = |x: u32, y: u32| {
            let p = frame.get_pixel(x, y).0;
            [p[0], p[1], p[2]]
        };
        for (i, kind) in kinds.iter().enumerate() {
            let (bg, fg) = seen(kind, theme);
            let (bg, fg) = (rgb8(bg), rgb8(fg));
            let top = (i as f32 * ROW * scale) as u32;
            let bottom = ((i + 1) as f32 * ROW * scale) as u32;
            // The row's background, to its right end. The 8-bit alpha
            // (26/255 for 10%) moves a channel by at most 1.
            for y in [top + 1, (top + bottom) / 2, bottom - 2] {
                let got = pixel(frame.width() - 2, y);
                assert!(
                    near(got, bg, 2),
                    "{theme:?} row {i} ({kind}) background: {got:?}, want {bg:?}"
                );
            }
            if !matches!(*kind, "add" | "del") {
                continue;
            }
            // Its text, right of the gutters and the prefix (muted): the
            // pixel farthest from the background is a glyph's core.
            let dist = |p: [u8; 3]| -> u32 {
                p.iter()
                    .zip(bg)
                    .map(|(x, y)| u32::from(x.abs_diff(y)))
                    .sum()
            };
            let from = (96. * scale) as u32;
            let core = (top..bottom)
                .flat_map(|y| (from..frame.width()).map(move |x| (x, y)))
                .map(|(x, y)| pixel(x, y))
                .max_by_key(|p| dist(*p))
                .expect("a pixel");
            assert!(dist(core) > 0, "{theme:?} row {i} ({kind}): no text drawn");
            assert!(
                near(core, fg, 6),
                "{theme:?} row {i} ({kind}) text: {core:?}, want {fg:?}"
            );
        }
    }
}
