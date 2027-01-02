//! The text fields' focus ring as it is drawn (U22k5c1): each of the
//! page's fields is `outline-none focus:ring-2 focus:ring-[var(--accent)]`
//! (NicknameModal.tsx:60, NewDMModal.tsx:91, :108, DMThread.tsx:152,
//! AdminPanel.tsx:388, :450, :477, :488, :494, :546, :677, :684, :764): 2 px
//! of the accent round the field's box while it has the focus, a click's as
//! well as Tab's (`:focus`), and nothing once it hasn't. Read back pixel by
//! pixel from gpui's headless Metal renderer (no window on screen; it is
//! inactive, so no caret is drawn), over the demo fixture. Each frame with
//! a field focused is compared with the same page with nothing focused:
//! what differs, outside the field's editor, must be that ring and only
//! it. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use chrono::FixedOffset;
use claudius_a11y::probe;
use claudius_community::CommunityData;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::Local;
use claudius_community::types::Consent;
use claudius_community::view::CommunityScreen;
use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
use claudius_theme::Theme as Tokens;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, HeadlessAppContext, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point, WindowBounds, WindowOptions, px,
    size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const THEME: ThemeName = ThemeName::Dark;
/// Tall enough for the whole AdminPanel.
const SIZE: (f32, f32) = (1440., 1700.);
/// 2026-12-06 16:00 UTC.
const NOW: f64 = 1_796_572_800_000.;
/// A ring's corners round the box's: what changes there is the ring's.
const CORNER: i32 = 10;

fn now() -> f64 {
    NOW
}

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

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The logical pixel at (`x`, `y`).
    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let p = |v: i32| ((v as f32 + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

fn accent() -> [u8; 3] {
    let c = gpui::Rgba::from(hsla(Tokens::of(THEME).palette.accent));
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// The page opted in, as `nick` (none: the picker), an admin or not.
fn stage(nick: Option<&str>, admin: bool) -> Stage {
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
    let fixture = FixtureCommunityData::demo_at(NOW);
    fixture.set_admin(admin);
    let data: Arc<dyn CommunityData> = Arc::new(fixture);
    let local = Local {
        consent: Some(Consent::Yes),
        nick: nick.map(str::to_owned),
        ..Local::default()
    };
    let (handle, screen) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(SIZE.0), px(SIZE.1)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| CommunityScreen::new(data, local, cx)),
            )
        })
        .expect("the window");
    cx.update(|cx| {
        screen.update(cx, |s, cx| {
            s.set_clock(now, FixedOffset::east_opt(0));
            s.sync(true, THEME, cx)
        })
    });
    let mut stage = Stage { cx, handle };
    stage.draw();
    stage
}

impl Stage {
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

    fn event(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window");
    }

    /// A left click at `at`, as the pointer sends it.
    fn click_at(&mut self, at: Point<Pixels>) {
        self.event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }));
        self.event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        }));
        self.draw();
    }

    /// A click on the control `id`.
    fn click(&mut self, id: &str) {
        let at = self
            .cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
            .center();
        self.click_at(at);
    }

    /// Nothing focused.
    fn blur(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| window.blur(cx))
            .expect("the window");
        self.draw();
    }

    /// The editor of the field named `name` (its `aria-label` or
    /// placeholder), as drawn.
    fn editor(&mut self, name: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::field(window, name))
            .expect("the window")
            .unwrap_or_else(|| panic!("no field {name:?} is drawn"))
            .bounds
    }

    /// A click into the field named `name`.
    fn click_field(&mut self, name: &str) {
        let at = self.editor(name).center();
        self.click_at(at);
    }

    fn frame(&mut self) -> Frame {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("a screenshot");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / SIZE.0,
        }
    }
}

/// The logical pixels that differ between `a` and `b`, outside `skip` (an
/// editor: a caret or a selection may be drawn in it).
fn changed(a: &Frame, b: &Frame, skip: Bounds<Pixels>) -> Vec<(i32, i32)> {
    let (l, t) = (f32::from(skip.left()), f32::from(skip.top()));
    let (r, bo) = (f32::from(skip.right()), f32::from(skip.bottom()));
    let mut out = Vec::new();
    for y in 0..SIZE.1 as i32 {
        for x in 0..SIZE.0 as i32 {
            let (fx, fy) = (x as f32, y as f32);
            if fx >= l && fx < r && fy >= t && fy < bo {
                continue;
            }
            if off(a.at(x, y), b.at(x, y)) > 3 {
                out.push((x, y));
            }
        }
    }
    out
}

/// The box a ring was drawn round, from the pixels `changed` found with
/// the ring on `on`: they must be 2 px of the accent round a box that
/// holds `editor`, and nothing else (but where the ring rounds the box's
/// corners). Its origin and size.
#[track_caller]
fn ringed_box(on: &Frame, px_: &[(i32, i32)], editor: Bounds<Pixels>) -> ((i32, i32), (i32, i32)) {
    assert!(!px_.is_empty(), "no ring is drawn");
    let l = px_.iter().map(|p| p.0).min().unwrap();
    let r = px_.iter().map(|p| p.0).max().unwrap();
    let t = px_.iter().map(|p| p.1).min().unwrap();
    let b = px_.iter().map(|p| p.1).max().unwrap();
    for &(x, y) in px_ {
        let band = x <= l + 1 || x >= r - 1 || y <= t + 1 || y >= b - 1;
        let corner = (x - l).min(r - x) < CORNER && (y - t).min(b - y) < CORNER;
        assert!(
            band || corner,
            "({x}, {y}) changed inside the ring ({l}, {t})-({r}, {b})"
        );
    }
    let (mx, my) = ((l + r) / 2, (t + b) / 2);
    for (x, y) in [
        (l, my),
        (l + 1, my),
        (r - 1, my),
        (r, my),
        (mx, t),
        (mx, t + 1),
        (mx, b - 1),
        (mx, b),
    ] {
        assert!(
            off(on.at(x, y), accent()) <= 3,
            "({x}, {y}) is {:?}, not the accent",
            on.at(x, y)
        );
    }
    // 2 px wide, not 3: just inside it is the box's own border.
    for (x, y) in [(l + 2, my), (r - 2, my), (mx, t + 2), (mx, b - 2)] {
        assert!(
            off(on.at(x, y), accent()) > 12,
            "({x}, {y}): a ring wider than 2 px"
        );
    }
    let (bl, bt, br, bb) = (l + 2, t + 2, r - 1, b - 1);
    assert!(
        (bl as f32) < f32::from(editor.left())
            && (bt as f32) < f32::from(editor.top())
            && (br as f32) > f32::from(editor.right())
            && (bb as f32) > f32::from(editor.bottom()),
        "the ring's box ({bl}, {bt})-({br}, {bb}) doesn't hold the editor {editor:?}"
    );
    ((bl, bt), (br - bl, bb - bt))
}

/// With `name` focused (`on`) against nothing focused (`none`): the ring
/// round its box, which is returned.
#[track_caller]
fn ring_of(s: &mut Stage, name: &str, on: &Frame, none: &Frame) -> ((i32, i32), (i32, i32)) {
    let editor = s.editor(name);
    let px_ = changed(none, on, editor);
    ringed_box(on, &px_, editor)
}

/// Nothing differs from `none`, outside `name`'s editor.
#[track_caller]
fn no_ring(s: &mut Stage, name: &str, none: &Frame) {
    let editor = s.editor(name);
    let now = s.frame();
    let px_ = changed(none, &now, editor);
    assert!(px_.is_empty(), "{name}: {} pixels changed", px_.len());
}

/// The nickname picker's field (NicknameModal.tsx:60): ringed as it
/// arrives (its `autoFocus`), not once blurred, and again on a click.
#[test]
fn the_nickname_field_is_ringed_while_it_has_the_focus() {
    if !metal() {
        return;
    }
    let mut s = stage(None, false);
    let name = "e.g. ada-lovelace";
    let arrived = s.frame();
    s.blur();
    let none = s.frame();
    let (_, arrived_box) = ring_of(&mut s, name, &arrived, &none);
    s.click_field(name);
    let clicked = s.frame();
    let (_, clicked_box) = ring_of(&mut s, name, &clicked, &none);
    assert_eq!(arrived_box, clicked_box);
    s.blur();
    no_ring(&mut s, name, &none);
}

/// The New DM modal's "To" and "Message" (NewDMModal.tsx:91, :108): "To"
/// ringed as the modal opens (`autoFocus`), "Message" alone once clicked,
/// neither once blurred.
#[test]
fn the_new_dm_fields_are_ringed_one_at_a_time() {
    if !metal() {
        return;
    }
    let mut s = stage(Some("linus"), false);
    s.blur();
    s.click("community-dm-new");
    let to = s.frame();
    s.blur();
    let none = s.frame();
    let (to_at, _) = ring_of(&mut s, "nickname", &to, &none);
    s.click_field("Say hi\u{2026}");
    let body = s.frame();
    let (body_at, _) = ring_of(&mut s, "Say hi\u{2026}", &body, &none);
    assert!(body_at.1 > to_at.1, "the Message box is under To");
    s.blur();
    no_ring(&mut s, "nickname", &none);
}

/// The DM thread's box (DMThread.tsx:152).
#[test]
fn the_dm_box_is_ringed_while_it_has_the_focus() {
    if !metal() {
        return;
    }
    let mut s = stage(Some("linus"), false);
    s.click("community-dm-conv-grace");
    s.blur();
    let none = s.frame();
    let name = "Message @grace\u{2026}";
    s.click_field(name);
    let on = s.frame();
    ring_of(&mut s, name, &on, &none);
    s.blur();
    no_ring(&mut s, name, &none);
}

/// The AdminPanel's nine fields, each clicked in turn: each ringed alone
/// round its own box (U16d1's 26 px, the ban value's 28 against its
/// select, the announcement's 58, the keep field's 80 px), none once
/// blurred.
#[test]
fn each_admin_field_is_ringed_alone_while_it_has_the_focus() {
    if !metal() {
        return;
    }
    let mut s = stage(Some("linus"), true);
    s.blur();
    s.click("community-admin-toggle");
    s.blur();
    let none = s.frame();
    let mut seen = Vec::new();
    for (name, w, h) in [
        ("reason shown to users (optional)", 327, 26),
        ("Announcement\u{2026}", 327, 58),
        ("slug (e.g. announcements)", 327, 26),
        ("display name (e.g. #announcements)", 327, 26),
        ("description (optional)", 327, 26),
        ("keep most-recent N messages", 80, 26),
        ("alice", 265, 28),
        ("reason (optional)", 327, 26),
        ("word or phrase", 293, 26),
    ] {
        s.click_field(name);
        let on = s.frame();
        let (at, size) = ring_of(&mut s, name, &on, &none);
        assert_eq!(size, (w, h), "{name}'s box");
        seen.push(at);
        s.blur();
        no_ring(&mut s, name, &none);
    }
    // Nine boxes, top to bottom (the keep field and the ban value share
    // their rows with a button and a select, not with another field).
    for pair in seen.windows(2) {
        assert!(pair[1].1 > pair[0].1, "{seen:?}");
    }
}
