//! U21p, `cc-parity-2.1.291-chat-surface` :219-238: the `/` picker marks
//! its selected row, and only that row, with the `❯` pointer (CC 2.1.290,
//! `picker-selected-pointer`), and the pointer moves with ↓.
//!
//! The pointer is a glyph in a plain div (`ComposerView::pointer`), which
//! neither a selector nor the drawn-text query reaches, so the frames are
//! read pixel by pixel from gpui's headless Metal renderer (no window on
//! screen), in the manner of `outer_ring_pixels.rs`. Each option row's
//! pointer column (the row's `px-2`, then the 10 px `w-2.5` column) is
//! compared with a reference `❯` drawn the same way (11 px on a 16 px line,
//! the accent) on the selected row's background: the selected row's column
//! holds that glyph, the others' hold nothing.
//!
//! The TS pointer is `aria-hidden` (:231): here it puts no node in the
//! tree, and each option is named by its command alone.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Role, probe};
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
use claudius_theme::Theme as Tokens;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    Keystroke, ParentElement as _, Pixels, Render, Styled as _, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::Focusable as _;

const THEME: ThemeName = ThemeName::Dark;
const WINDOW: (f32, f32) = (900., 700.);
/// Where the reference pointer is drawn (window px).
const REFERENCE: (f32, f32) = (24., 24.);
/// The pointer's column: 10 px wide, a 16 px line (`w-2.5 text-[11px]
/// leading-4`, the TS's `PickerPointer`).
const COLUMN: (f32, f32) = (10., 16.);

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

/// The composer at the bottom of the window, as the chat stacks it (the
/// picker opens above it), and the reference pointer in the top left.
struct Host {
    composer: Entity<ComposerView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Tokens::of(THEME).palette;
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .absolute()
                    .left(px(REFERENCE.0))
                    .top(px(REFERENCE.1))
                    .w(px(COLUMN.0))
                    .h(px(COLUMN.1))
                    .bg(hsla(p.panel_2))
                    .flex()
                    .justify_center()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(hsla(p.accent))
                    .child("\u{276f}"),
            )
            .child(self.composer.clone())
    }
}

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The device pixels of the window rect at `(x, y)`, `COLUMN` big, row
    /// by row.
    fn column(&self, x: f32, y: f32) -> Vec<[u8; 3]> {
        let d = |v: f32| (v * self.scale).round() as usize;
        let (x0, y0) = (d(x), d(y));
        let (w, h) = (d(COLUMN.0), d(COLUMN.1));
        let mut out = Vec::with_capacity(w * h);
        for row in y0..y0 + h {
            for col in x0..x0 + w {
                let i = (row * self.width + col) * 4;
                out.push([self.raw[i], self.raw[i + 1], self.raw[i + 2]]);
            }
        }
        out
    }
}

fn rgb(c: claudius_theme::Rgba) -> [u8; 3] {
    let c = gpui::Rgba::from(hsla(c));
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// Equal within what the renderer's colour conversion rounds off.
fn same(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

/// The pixels of `col` that aren't `bg`: the glyph's ink.
fn ink(col: &[[u8; 3]], bg: [u8; 3]) -> usize {
    col.iter().filter(|p| !same(**p, bg)).count()
}

/// Whether two columns are the same picture.
fn same_picture(a: &[[u8; 3]], b: &[[u8; 3]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(*a, *b))
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<ComposerView>,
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
            claudius_gpui_theme::init(THEME, cx);
        });
        probe::enable();
        let target: Arc<dyn ComposerTarget> =
            FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
        let (handle, host): (AnyWindowHandle, Entity<Host>) = cx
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
                    |window, cx| {
                        let composer = cx.new(|cx| ComposerView::new(target, THEME, window, cx));
                        cx.new(|_| Host { composer })
                    },
                )
            })
            .expect("the window");
        let view = cx.update(|cx| host.read(cx).composer.clone());
        let mut stage = Stage { cx, handle, view };
        let view = stage.view.clone();
        stage
            .cx
            .update_window(stage.handle, |_, window, cx| {
                view.update(cx, |v, cx| v.set_session(Some("s1"), window, cx));
                let focus = view.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            })
            .expect("the window");
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..4 {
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

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// Types `text` into the box, a key at a time.
    fn type_keys(&mut self, keys: &'static str) {
        for k in keys.split(' ') {
            let key = Keystroke::parse(k).expect("a key");
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.dispatch_keystroke(key, cx);
                })
                .expect("the window");
            self.draw();
        }
    }

    /// The picker's options in sight (the list scrolls past `max-h`), top
    /// to bottom: bounds, name, selected.
    fn options(&mut self) -> Vec<(Bounds<Pixels>, String, bool)> {
        let (lists, mut found) = self
            .cx
            .update_window(self.handle, |_, window, _| {
                let all = probe::all(window);
                let lists = all
                    .iter()
                    .filter(|s| s.role() == Some(Role::ListBox))
                    .filter_map(|s| s.bounds)
                    .collect::<Vec<_>>();
                let options = all
                    .iter()
                    .filter(|s| s.role() == Some(Role::ListBoxOption))
                    .map(|s| {
                        (
                            s.bounds.expect("drawn"),
                            s.name().unwrap_or_default().to_owned(),
                            s.selected() == Some(true),
                        )
                    })
                    .collect::<Vec<_>>();
                (lists, options)
            })
            .expect("the window");
        assert_eq!(lists.len(), 1, "one picker: {lists:?}");
        let bottom = f32::from(lists[0].bottom());
        found.retain(|(b, _, _)| column_of(*b).1 + COLUMN.1 <= bottom);
        found.sort_by(|a, b| a.0.origin.y.partial_cmp(&b.0.origin.y).unwrap());
        found
    }

    fn highlighted(&mut self) -> usize {
        let view = self.view.clone();
        match self.cx.update(|cx| view.read(cx).model().menu()) {
            Some(Menu::Slash(m)) => m.hi,
            other => panic!("the slash picker is open: {other:?}"),
        }
    }
}

/// The pointer column of a slash row: `px-2`, then `w-2.5`; the row is
/// `py-1.5 items-start` and the pointer `mt-0.5`.
fn column_of(row: Bounds<Pixels>) -> (f32, f32) {
    (
        f32::from(row.origin.x) + 8.,
        f32::from(row.origin.y) + 6. + 2.,
    )
}

/// Which rows' pointer columns show the reference glyph; the others' are
/// blank (one colour: their background).
fn pointed(f: &Frame, rows: &[(Bounds<Pixels>, String, bool)]) -> Vec<usize> {
    let p = Tokens::of(THEME).palette;
    let reference = f.column(REFERENCE.0, REFERENCE.1);
    assert!(
        ink(&reference, rgb(p.panel_2)) > 0,
        "the reference pointer is drawn"
    );
    let mut with = Vec::new();
    for (i, (b, name, selected)) in rows.iter().enumerate() {
        let (x, y) = column_of(*b);
        let col = f.column(x, y);
        if same_picture(&col, &reference) {
            with.push(i);
        } else {
            assert_eq!(
                ink(&col, col[0]),
                0,
                "row {i} ({name}, selected: {selected}) has something in its pointer column that isn't the pointer"
            );
        }
    }
    with
}

#[test]
fn the_selected_slash_row_alone_starts_with_the_pointer_and_down_moves_it() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    // :222-224: `/co` typed.
    stage.type_keys("/ c o");
    let rows = stage.options();
    assert!(rows.len() >= 2, "{rows:?}");
    assert_eq!(stage.highlighted(), 0);
    // :229-231: one pointer, on the first row; not in its name.
    assert_eq!(pointed(&stage.frame(), &rows), [0]);
    for (_, name, _) in &rows {
        assert!(
            name.starts_with('/') && !name.contains('\u{276f}'),
            "{name}"
        );
    }
    // :234-237: ↓ moves it to the next row, still one.
    stage.type_keys("down");
    assert_eq!(stage.highlighted(), 1);
    let rows = stage.options();
    assert!(rows[1].2, "the second row is selected: {rows:?}");
    assert_eq!(pointed(&stage.frame(), &rows), [1]);
}
