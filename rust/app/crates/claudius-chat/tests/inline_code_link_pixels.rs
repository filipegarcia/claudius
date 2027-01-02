//! U21p11: a reply's inline-code file link is gpui-base's inline code chip
//! with the TS link's colors (`Markdown.tsx` `InlineCode`: the
//! `INLINE_CODE_CLASS` chip plus `text-[var(--accent)] underline-offset-2
//! hover:underline`). The same reply is drawn without a workspace (plain
//! code, gpui-base's chip) and with one (the link), and the frames are read
//! pixel by pixel from gpui's headless Metal renderer (no window on screen),
//! as `math_ink_pixels.rs` reads its rules:
//!
//! - the `--panel-2` box is where gpui-base's is, to the device pixel;
//! - its text is the accent, where the plain chip's is not;
//! - an underline in the accent shows under the text only while the pointer
//!   is over it; U21p11b: where Chromium draws `underline-offset-2` (2 px
//!   under the baseline rounded to a whole px, 1 px thick at this size:
//!   `inline_code_view::underline`, replayed against Chromium in
//!   `inline_code_link_golden.rs`), not where GPUI's text underline sits.
//!
//! `INLINE_CODE_LINK_SHOTS=<dir>` also writes the three frames as PNGs.
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_chat::TranscriptView;
use claudius_chat::cards::FileLink;
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script;
use claudius_chat::view::inline_code_view;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_theme::Theme as Tokens;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
    MouseMoveEvent, Pixels, PlatformInput, WindowBounds, WindowOptions, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (900., 600.);
const LINK: &str = "inline-code-link:README.md:84";

fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            // GF817: CI can ask for the pixels.
            let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
            assert!(!required, "no Metal renderer: {e}");
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

/// One frame: RGBA, row by row, at `scale` device px per window px.
struct Frame {
    raw: Vec<u8>,
    width: u32,
    scale: f32,
}

type Rgb = [u8; 3];

impl Frame {
    fn px(&self, x: u32, y: u32) -> Rgb {
        let i = ((y * self.width + x) * 4) as usize;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// The device pixels of `area` (window px) within `tol` of `c`, as a
    /// device-px box `(x0, y0, x1, y1)` (inclusive), and their count.
    fn extent(
        &self,
        area: Bounds<Pixels>,
        c: Rgb,
        tol: u8,
    ) -> Option<((u32, u32, u32, u32), usize)> {
        let d = |v: Pixels| (f32::from(v) * self.scale) as u32;
        let (x0, y0) = (d(area.origin.x), d(area.origin.y));
        let (x1, y1) = (
            d(area.origin.x + area.size.width),
            d(area.origin.y + area.size.height),
        );
        let mut out: Option<(u32, u32, u32, u32)> = None;
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if close(self.px(x, y), c, tol) {
                    n += 1;
                    out = Some(match out {
                        None => (x, y, x, y),
                        Some((a, b, cc, dd)) => (a.min(x), b.min(y), cc.max(x), dd.max(y)),
                    });
                }
            }
        }
        out.map(|b| (b, n))
    }
}

impl Frame {
    /// The device rows of `area` (window px) where `self` has at least `min`
    /// pixels within `tol` of `c` that `before` hasn't: what a hover added.
    fn rows_added(
        &self,
        before: &Frame,
        area: Bounds<Pixels>,
        c: Rgb,
        tol: u8,
        min: usize,
    ) -> Vec<u32> {
        let d = |v: Pixels| (f32::from(v) * self.scale) as u32;
        let (x0, y0) = (d(area.origin.x), d(area.origin.y));
        let (x1, y1) = (
            d(area.origin.x + area.size.width),
            d(area.origin.y + area.size.height),
        );
        (y0..y1)
            .filter(|&y| {
                (x0..x1)
                    .filter(|&x| close(self.px(x, y), c, tol) && !close(before.px(x, y), c, tol))
                    .count()
                    >= min
            })
            .collect()
    }
}

fn close(a: Rgb, b: Rgb, tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

fn rgb(c: claudius_theme::Rgba) -> Rgb {
    let byte = |v: f32| (v * 255.).round() as u8;
    let h = gpui::Rgba::from(claudius_gpui_theme::hsla(c));
    [byte(h.r), byte(h.g), byte(h.b)]
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
}

impl Stage {
    fn open() -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Light, cx);
        });
        probe::enable();
        let src = FixtureTranscripts::new();
        let reply = "It's covered in `README.md:84` and the rest of that section.";
        src.insert("s", &script::turn("s", DEMO_START_MS, "Where?", reply));
        let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
        let (handle, view): (AnyWindowHandle, Entity<TranscriptView>) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(WINDOW.0), px(WINDOW.1)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|cx| {
                            let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
                            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                            v
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle, view };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the window");
        }
        self.cx.run_until_parked();
    }

    fn link_workspace(&mut self) {
        let view = self.view.clone();
        self.cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.set_file_link(
                    Some(FileLink {
                        workspace_id: "ws1".into(),
                        cwd: CARDS_ROOT.into(),
                    }),
                    cx,
                )
            })
        });
        self.draw();
    }

    fn hover(&mut self, at: gpui::Point<Pixels>) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: at,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window");
        self.draw();
    }

    fn frame(&mut self, name: &str) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        if let Ok(dir) = std::env::var("INLINE_CODE_LINK_SHOTS") {
            image
                .save(std::path::Path::new(&dir).join(format!("{name}.png")))
                .expect("the PNG");
        }
        let width = image.width();
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// Where GPUI puts the chip text's baseline under its top, and the
    /// text's width: the code font at 0.875 of the 14 px reply text, one
    /// line as tall as its ascent and descent (gpui-pre's `line_baseline`).
    fn chip_text(&mut self) -> (Pixels, Pixels) {
        self.cx
            .update_window(self.handle, |_, window, _| {
                let font = gpui::Font {
                    family: claudius_gpui_theme::fonts::MONO.into(),
                    ..gpui::Font::default()
                };
                let text: gpui::SharedString = "README.md:84".into();
                let run = gpui::TextRun {
                    len: text.len(),
                    font,
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text, px(14. * 0.875), &[run], None);
                let (a, d) = (line.ascent, line.descent);
                ((a + d + a.round() - d.round()) / 2., line.width())
            })
            .expect("the window")
    }

    /// The link chip's bounds: the probe's record of the drawn element.
    fn chip(&mut self) -> Option<Bounds<Pixels>> {
        self.cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    .find(|s| s.path.last().is_some_and(|id| id == LINK))
                    .and_then(|s| s.bounds)
            })
            .expect("the window")
    }
}

#[test]
fn the_link_is_gpui_bases_code_chip_in_the_accent_underlined_on_hover() {
    if !metal() {
        return;
    }
    let p = Tokens::of(ThemeName::Light).palette;
    let (panel_2, accent) = (rgb(p.panel_2), rgb(p.accent));
    let mut stage = Stage::open();
    assert_eq!(stage.chip(), None, "no workspace: plain code");
    let plain = stage.frame("plain");
    stage.link_workspace();
    let chip = stage.chip().expect("the link is drawn");
    let linked = stage.frame("linked");
    // Around the chip, a few px each side: the box both frames draw.
    let area = Bounds {
        origin: chip.origin - point(px(6.), px(6.)),
        size: chip.size + size(px(12.), px(12.)),
    };
    let (plain_box, _) = plain
        .extent(area, panel_2, 2)
        .expect("the plain chip's box");
    let (link_box, _) = linked.extent(area, panel_2, 2).expect("the link's box");
    let near = |a: u32, b: u32| a.abs_diff(b) <= 1;
    assert!(
        near(plain_box.0, link_box.0)
            && near(plain_box.1, link_box.1)
            && near(plain_box.2, link_box.2)
            && near(plain_box.3, link_box.3),
        "gpui-base's chip {plain_box:?}, the link's {link_box:?} (device px, chip {chip:?})"
    );
    // The text: the accent in the link, none of it in the plain chip.
    let ink = |f: &Frame| f.extent(area, accent, 40).map_or(0, |(_, n)| n);
    let (plain_accent, link_accent) = (ink(&plain), ink(&linked));
    assert_eq!(plain_accent, 0, "the plain chip's text is not the accent");
    assert!(
        link_accent > 40,
        "the link's text is the accent: {link_accent} px"
    );
    // Hovered: an accent underline below the glyphs, across the text.
    let (_, glyphs) = linked.extent(area, accent, 40).unwrap();
    stage.hover(chip.center());
    let hovered = stage.frame("hovered");
    let (hover_box, hover_px) = hovered.extent(area, accent, 40).expect("the accent");
    let (link_ink, _) = linked.extent(area, accent, 40).unwrap();
    assert!(
        hover_px > glyphs + 20,
        "hovered adds the underline: {hover_px} px of accent, {glyphs} before"
    );
    assert!(
        hover_box.3 >= link_ink.3,
        "the underline is at or below the glyphs"
    );
    // U21p11b: the line `underline-offset-2` draws, under the text: its
    // top 2 px under the baseline rounded to a whole px (the TS link is
    // 11.9 px, so 1 px thick), from the text's start to its end.
    let (baseline, text_width) = stage.chip_text();
    let (top, thickness) = inline_code_view::underline(chip.origin.y + baseline, 14. * 0.85);
    let added = hovered.rows_added(
        &linked,
        area,
        accent,
        40,
        (f32::from(text_width) * 0.8) as usize,
    );
    let s = hovered.scale;
    let want: Vec<u32> =
        ((f32::from(top) * s) as u32..(f32::from(top + thickness) * s) as u32).collect();
    assert_eq!(
        added, want,
        "the underline's device rows (baseline {:?} under the chip at {chip:?})",
        baseline
    );
    assert_eq!(thickness, px(1.));
    // The pointer gone, so is the underline.
    stage.hover(point(px(5.), px(5.)));
    let away = stage.frame("away");
    assert_eq!(away.extent(area, accent, 40).map(|(_, n)| n), Some(glyphs));
}

#[test]
fn find_paints_only_the_matching_glyphs_inside_a_file_link() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    stage.link_workspace();
    let chip = stage.chip().expect("link chip");
    let yellow = [255, 225, 77];
    let mut find = |query: Option<&str>| {
        let view = stage.view.clone();
        stage.cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.set_find_highlight(
                    query.map(|q| claudius_chat::FindHighlight::literal(q, true, None, 0)),
                    cx,
                );
            });
        });
        stage.draw();
        assert_eq!(stage.chip(), Some(chip));
        stage
            .frame(query.unwrap_or("clear"))
            .extent(chip, yellow, 3)
    };
    let (left, _) = find(Some("READ")).expect("prefix highlighted");
    let (right, _) = find(Some("84")).expect("line number highlighted");
    assert!(left.2 < right.0, "disjoint hits {left:?} {right:?}");
    assert_eq!(find(None), None);
}
