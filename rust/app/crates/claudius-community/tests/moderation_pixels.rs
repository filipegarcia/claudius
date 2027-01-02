//! A message's moderation buttons as they are drawn (U22k7): an admin's
//! Pin, Ban and Delete hide until the pointer is over the message
//! (Message.tsx:130, `opacity-0 group-hover:opacity-100`), an already
//! pinned message's Pin shows at `opacity-30` (:137), and one the keyboard
//! focuses shows by itself, with its ring. Read back pixel by pixel from
//! gpui's headless Metal renderer (no window on screen), over the demo
//! fixture. Skipped without Metal.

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
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseMoveEvent, Pixels, PlatformInput, Point, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::json;

const THEME: ThemeName = ThemeName::Dark;
/// Tall enough for every message of the demo's room.
const SIZE: (f32, f32) = (1100., 1400.);
/// 2026-12-06 16:00 UTC.
const NOW: f64 = 1_796_572_800_000.;
/// The admin's Tab stops up to the first message's Pin: 3 rooms, the DM
/// "+", 2 conversations, "Disconnect", "change", the bell, the shield, the
/// message's nickname, its Pin.
const TABS_TO_PIN: usize = 12;
const BUTTONS: [&str; 3] = ["pin", "ban", "delete"];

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
    data: FixtureCommunityData,
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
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

/// What is drawn of an 18 px moderation button.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Drawn {
    /// Nothing: every pixel is the bubble's own surface.
    Hidden,
    /// Its icon, at full strength.
    Icon,
    /// Its icon at about a third (`opacity-30`).
    Faint,
    /// Its icon inside the focus ring.
    Ringed,
}

/// linus, an admin, opted in, over the demo's "general".
fn stage() -> Stage {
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
    fixture.set_admin(true);
    let data: Arc<dyn CommunityData> = Arc::new(fixture.clone());
    let local = Local {
        consent: Some(Consent::Yes),
        nick: Some("linus".into()),
        ..Local::default()
    };
    let (handle, screen): (AnyWindowHandle, Entity<CommunityScreen>) = cx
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
    let mut stage = Stage {
        cx,
        handle,
        data: fixture,
    };
    stage.draw();
    // The message box has the focus on arrival (U22k5b); the Tabs below
    // are counted from nothing focused.
    stage
        .cx
        .update_window(stage.handle, |_, window, cx| window.blur(cx))
        .expect("the window");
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

    /// `n` Tabs from the page's arrival, as the keyboard sends them.
    /// Nothing is focused at first, and gpui-kit binds Tab below a focused
    /// element: the first step is what its Tab runs.
    fn tab(&mut self, n: usize) {
        let keystroke = Keystroke::parse("tab").expect("a key");
        for _ in 0..n {
            let unfocused = self
                .cx
                .update_window(self.handle, |_, window, cx| {
                    let none = window.focused(cx).is_none();
                    if none {
                        window.focus_next(cx);
                    }
                    none
                })
                .expect("the window");
            if !unfocused {
                self.event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }));
                self.event(PlatformInput::KeyUp(KeyUpEvent {
                    keystroke: keystroke.clone(),
                }));
            }
            self.draw();
        }
    }

    fn pointer(&mut self, position: Point<Pixels>) {
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        }));
        self.draw();
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
            .bounds
            .unwrap_or_else(|| panic!("{id} has no bounds"))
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

    /// What the frame shows of a message's Pin, Ban and Delete.
    fn buttons(&mut self, message: &str) -> [Drawn; 3] {
        let boxes = BUTTONS.map(|b| self.bounds(&format!("community-{b}-{message}")));
        let f = self.frame();
        boxes.map(|b| drawn(&f, b))
    }

    /// A point of the message's bubble that is on none of its buttons.
    fn over(&mut self, message: &str) -> Point<Pixels> {
        let pin = self.bounds(&format!("community-pin-{message}"));
        point(pin.left() - px(8.), pin.center().y)
    }
}

fn drawn(f: &Frame, b: Bounds<Pixels>) -> Drawn {
    // `p-0.5` around a 14 px icon.
    assert_eq!(b.size, size(px(18.), px(18.)));
    let (x0, y0) = (f32::from(b.left()), f32::from(b.top()));
    // The bubble's surface, in the gap before the button.
    let surface = f.at(x0 - 3., y0 + 9.);
    let from_surface = |x: f32, y: f32| off(f.at(x0 + x, y0 + y), surface);
    // The icon, inside the ring's 2 px.
    let (mut icon, mut strongest) = (0, 0);
    for y in 2..16 {
        for x in 2..16 {
            let d = from_surface(x as f32, y as f32);
            icon += usize::from(d > 12);
            strongest = strongest.max(d);
        }
    }
    // The ring: the middle of each edge, 2 px deep.
    let ring = [
        (0., 9.),
        (1., 9.),
        (17., 9.),
        (16., 9.),
        (9., 0.),
        (9., 17.),
    ]
    .iter()
    .filter(|(x, y)| off(f.at(x0 + x, y0 + y), accent()) <= 3)
    .count();
    let edge = (0..18)
        .filter(|i| from_surface(*i as f32, 0.) > 12 || from_surface(0., *i as f32) > 12)
        .count();
    match (icon, ring, edge) {
        (0, 0, 0) => Drawn::Hidden,
        (n, 0, 0) if n >= 8 && strongest >= 70 => Drawn::Icon,
        (n, 0, 0) if n >= 8 && strongest < 50 => Drawn::Faint,
        (n, 6, _) if n >= 8 => Drawn::Ringed,
        other => {
            panic!("a button drawn in part: (icon, ring, edge) = {other:?}, strongest {strongest}")
        }
    }
}

use Drawn::{Faint, Hidden, Icon, Ringed};

#[test]
fn the_moderation_buttons_hide_until_the_keyboard_focuses_one() {
    if !metal() {
        return;
    }
    let mut s = stage();
    assert_eq!(s.buttons("m1"), [Hidden; 3], "as the page shows");
    assert_eq!(s.buttons("m2"), [Hidden; 3]);
    // The message's nickname: its buttons stay hidden.
    s.tab(TABS_TO_PIN - 1);
    assert_eq!(s.buttons("m1"), [Hidden; 3]);
    // Each button in turn shows by itself, with the ring.
    s.tab(1);
    assert_eq!(s.buttons("m1"), [Ringed, Hidden, Hidden]);
    s.tab(1);
    assert_eq!(s.buttons("m1"), [Hidden, Ringed, Hidden]);
    s.tab(1);
    assert_eq!(s.buttons("m1"), [Hidden, Hidden, Ringed]);
    assert_eq!(s.buttons("m2"), [Hidden; 3]);
    // On to the next message's nickname: hidden again.
    s.tab(1);
    assert_eq!(s.buttons("m1"), [Hidden; 3]);
}

#[test]
fn the_pointer_over_a_message_shows_its_buttons() {
    if !metal() {
        return;
    }
    let mut s = stage();
    let over = s.over("m1");
    s.pointer(over);
    assert_eq!(s.buttons("m1"), [Icon; 3]);
    assert_eq!(s.buttons("m2"), [Hidden; 3], "that message's only");
    s.pointer(point(px(20.), px(1380.)));
    assert_eq!(s.buttons("m1"), [Hidden; 3]);

    // Message.tsx:137: an already pinned message's Pin is `opacity-30`
    // under the pointer; its Ban and Delete are whole.
    s.data.push_frame(
        "general",
        json!({"type": "message_pinned", "roomSlug": "general", "id": "m2"}),
    );
    s.draw();
    assert_eq!(s.buttons("m2"), [Hidden; 3]);
    let over = s.over("m2");
    s.pointer(over);
    assert_eq!(s.buttons("m2"), [Faint, Icon, Icon]);
    // It is disabled, so Tab passes it: after m1's Delete, Tab visits m2's
    // nickname, m2's link (U22k1), and then m2's Ban. (The pinned banner above
    // the list adds two stops before the messages: its nickname and its Unpin.)
    s.pointer(point(px(20.), px(1380.)));
    s.tab(2 + TABS_TO_PIN + 2);
    assert_eq!(s.buttons("m1"), [Hidden, Hidden, Ringed]);
    s.tab(3);
    assert_eq!(s.buttons("m2"), [Hidden, Ringed, Hidden]);
}
