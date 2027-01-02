//! The colours of the runs in the page's run-styled text, as they are
//! drawn (U16d5). The AdminPanel's "Operates on #…" and "Connected users +
//! posters in #…" notes are muted, but their room name is `font-mono
//! text-[var(--foreground)]` (AdminPanel.tsx:521, :588), while "Community
//! chat not configured"'s `<code className="font-mono">` pieces keep the
//! paragraph's muted (CommunityChat.tsx:208-217). Read back pixel by pixel
//! from gpui's headless Metal renderer (no window on screen), over the demo
//! fixture, in both themes. Skipped without Metal.
//!
//! A glyph's pixel is its run's colour laid over the surface at its
//! coverage, so it is never further from the surface than that colour: a
//! muted run's pixels stay within the muted colour's distance, and only a
//! foreground run's reach past it.
//!
//! Also the members count's weight (U16d4a): it inherits its header's
//! `font-medium` (MembersList.tsx:51), which Geist Mono's advances don't
//! show, so its ink is weighed against the same digits drawn Regular and
//! Medium.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use chrono::FixedOffset;
use claudius_a11y::probe;
use claudius_community::CommunityData;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::Local;
use claudius_community::types::Consent;
use claudius_community::view::CommunityScreen;
use claudius_gpui_theme::tracking::{TRACKING_WIDER, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons::IconAssets};
use claudius_theme::{Rgba, Theme as Tokens};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, FontWeight, HeadlessAppContext, IntoElement,
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels,
    PlatformInput, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

/// Tall enough for the whole AdminPanel.
const SIZE: (f32, f32) = (1440., 1700.);
/// 2026-12-06 16:00 UTC.
const NOW: f64 = 1_796_572_800_000.;
/// The fixture's room, as the notes name it.
const ROOM: &str = "#general";
/// A note's line: `text-[10px]` on the page's `line-height: 1.5` (U16d3).
const LINE: f32 = 15.;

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
    height: usize,
    scale: f32,
}

fn bytes(c: Rgba) -> [u8; 3] {
    let c = gpui::Rgba::from(hsla(c));
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

/// A theme's surface (the panel's and the card's `bg-panel`), its muted
/// text and its foreground.
struct Ink {
    panel: [u8; 3],
    muted: [u8; 3],
    foreground: [u8; 3],
}

impl Ink {
    fn of(theme: ThemeName) -> Ink {
        let p = Tokens::of(theme).palette;
        Ink {
            panel: bytes(p.panel),
            muted: bytes(p.muted),
            foreground: bytes(p.foreground),
        }
    }

    /// How far muted text gets from the surface.
    fn muted_reach(&self) -> u8 {
        off(self.muted, self.panel)
    }

    /// Halfway from muted text's reach to the foreground's: only a
    /// foreground glyph's pixel gets this far.
    fn past_muted(&self) -> u8 {
        let m = self.muted_reach();
        let f = off(self.foreground, self.panel);
        assert!(f > m + 40, "the foreground is further out than muted");
        m + (f - m) / 2
    }
}

/// The page opted in as linus, an admin, over the demo; or, with no server
/// URL, "Community chat not configured".
fn stage(theme: ThemeName, configured: bool) -> Stage {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    probe::enable();
    let fixture = if configured {
        let f = FixtureCommunityData::demo_at(NOW);
        f.set_admin(true);
        f
    } else {
        FixtureCommunityData::empty("")
    };
    let data: Arc<dyn CommunityData> = Arc::new(fixture);
    let local = Local {
        consent: Some(Consent::Yes),
        nick: Some("linus".into()),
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
            s.sync(true, theme, cx)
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

    /// The control `id`, as drawn.
    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
    }

    /// A click on the control `id`.
    fn click(&mut self, id: &str) {
        let at = self.bounds(id).center();
        for down in [true, false] {
            self.event(if down {
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                })
            } else {
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                })
            });
        }
        self.draw();
    }

    /// How wide `text` shapes at 10 px in `family`, as the notes' runs do.
    fn shaped(&mut self, family: &'static str, text: &str) -> f32 {
        let text: gpui::SharedString = text.to_owned().into();
        self.cx
            .update_window(self.handle, |_, window, _| {
                let run = gpui::TextRun {
                    len: text.len(),
                    font: gpui::font(family),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(
                    window
                        .text_system()
                        .shape_line(text.clone(), px(10.), &[run], None)
                        .width(),
                )
            })
            .expect("the window")
    }

    fn frame(&mut self) -> Frame {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("a screenshot");
        let (width, height) = (image.width() as usize, image.height() as usize);
        Frame {
            raw: image.into_raw(),
            width,
            height,
            scale: width as f32 / SIZE.0,
        }
    }
}

/// A box in logical pixels: left, top, right, bottom.
#[derive(Clone, Copy, Debug)]
struct Area(f32, f32, f32, f32);

impl Area {
    fn holds(&self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.2 && y >= self.1 && y < self.3
    }
}

impl Frame {
    /// The furthest any device pixel of `area` is from `surface`, leaving
    /// out those in `skip`.
    fn reach(&self, area: Area, skip: Option<Area>, surface: [u8; 3]) -> u8 {
        let d = |v: f32| (v * self.scale).round() as usize;
        let mut most = 0;
        for y in d(area.1)..d(area.3).min(self.height) {
            for x in d(area.0)..d(area.2).min(self.width) {
                let (lx, ly) = ((x as f32 + 0.5) / self.scale, (y as f32 + 0.5) / self.scale);
                if skip.is_some_and(|s| s.holds(lx, ly)) {
                    continue;
                }
                let i = (y * self.width + x) * 4;
                let p = [self.raw[i], self.raw[i + 1], self.raw[i + 2]];
                most = most.max(off(p, surface));
            }
        }
        most
    }

    /// The rows of `area` (logical, top to bottom) where some pixel is
    /// further than `beyond` from `surface`.
    fn rows_past(&self, area: Area, surface: [u8; 3], beyond: u8) -> Vec<f32> {
        let d = |v: f32| (v * self.scale).round() as usize;
        let mut rows = Vec::new();
        for y in d(area.1)..d(area.3).min(self.height) {
            let past = (d(area.0)..d(area.2).min(self.width)).any(|x| {
                let i = (y * self.width + x) * 4;
                off([self.raw[i], self.raw[i + 1], self.raw[i + 2]], surface) > beyond
            });
            if past {
                rows.push(y as f32 / self.scale);
            }
        }
        rows
    }
}

/// A room note: `lines` lines from `top`, as wide as its section's
/// buttons; its text starts with `before` and the room name.
struct Note {
    name: &'static str,
    area: Area,
    before: &'static str,
}

/// The two room notes of the open panel (U16d3's boxes): "Room ops"'
/// right above Clear (`mb-2`), "Members"' right under its heading row (the
/// refresh button is that row's height, `mb-2` below it).
fn notes(s: &mut Stage) -> [Note; 2] {
    let clear = s.bounds("community-admin-clear");
    let refresh = s.bounds("community-admin-members-refresh");
    let (l, r) = (f32::from(clear.left()), f32::from(clear.right()));
    let ops_bottom = f32::from(clear.top()) - 8.;
    let members_top = f32::from(refresh.bottom()) + 8.;
    [
        Note {
            name: "room ops",
            area: Area(l, ops_bottom - 2. * LINE, r, ops_bottom),
            before: "Operates on ",
        },
        Note {
            name: "members",
            area: Area(l, members_top, r, members_top + 3. * LINE),
            before: "Connected users + posters in ",
        },
    ]
}

/// The room name (AdminPanel.tsx:521, :588) is drawn in the foreground,
/// the rest of both notes in muted, in each theme.
#[test]
fn the_room_notes_name_the_room_in_the_foreground() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let ink = Ink::of(theme);
        let mut s = stage(theme, true);
        s.click("community-admin-toggle");
        let notes = notes(&mut s);
        let frame = s.frame();
        for note in notes {
            let Area(l, t, r, _) = note.area;
            // The room name's run, on the note's first line, after the
            // sans text before it.
            let x0 = l + s.shaped(fonts::SANS, note.before);
            let x1 = x0 + s.shaped(fonts::MONO, ROOM);
            assert!(x1 < r, "{theme:?} {}: the room name wraps", note.name);
            let room = Area(x0, t, x1, t + LINE);
            let name_reach = frame.reach(room, None, ink.panel);
            assert!(
                name_reach > ink.past_muted(),
                "{theme:?} {}: the room name reaches {name_reach}, muted {}",
                note.name,
                ink.muted_reach(),
            );
            let rest_reach = frame.reach(note.area, Some(room), ink.panel);
            assert!(
                rest_reach <= ink.muted_reach() + 2,
                "{theme:?} {}: the note's other text reaches {rest_reach}, past muted {}",
                note.name,
                ink.muted_reach(),
            );
            assert!(
                rest_reach + 24 > ink.muted_reach(),
                "{theme:?} {}: the note's other text isn't drawn ({rest_reach})",
                note.name,
            );
        }
    }
}

/// "Community chat not configured"'s paragraph stays muted, its four
/// `<code className="font-mono">` pieces too (CommunityChat.tsx:208-217):
/// only the title, above it, is drawn in the foreground.
#[test]
fn the_not_configured_code_pieces_stay_muted() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let ink = Ink::of(theme);
        let mut s = stage(theme, false);
        let frame = s.frame();
        let all = Area(0., 0., SIZE.0, SIZE.1);
        // The title's rows: the only foreground on the screen.
        let title = frame.rows_past(all, ink.panel, ink.past_muted());
        assert!(!title.is_empty(), "{theme:?}: no title");
        let title_bottom = title.iter().copied().fold(0., f32::max);
        assert!(
            title.iter().all(|y| title_bottom - y < 20.),
            "{theme:?}: foreground past the title's line: {title:?}"
        );
        // Under it, the paragraph: as far as muted text gets, no further.
        let under = Area(0., title_bottom + 1., SIZE.0, SIZE.1);
        let reach = frame.reach(under, None, ink.panel);
        assert!(
            reach <= ink.muted_reach() + 2,
            "{theme:?}: the paragraph reaches {reach}, past muted {}",
            ink.muted_reach(),
        );
        assert!(
            reach + 24 > ink.muted_reach(),
            "{theme:?}: no paragraph under the title ({reach})"
        );
    }
}

/// The members count's digits on their own, in `weight`: `font-mono
/// text-[10px]` in muted over the panel, spaced as the count is.
struct Digits {
    text: String,
    weight: FontWeight,
    ink: (Rgba, Rgba),
}

impl Render for Digits {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (panel, muted) = self.ink;
        div().size_full().bg(hsla(panel)).p(px(20.)).child(
            div()
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .font_weight(self.weight)
                .text_color(hsla(muted))
                .child(tracked(self.text.clone(), TRACKING_WIDER * 12. / 10.)),
        )
    }
}

/// The digits' window: small, over the panel.
const DIGITS: (f32, f32) = (120., 60.);

impl Stage {
    /// `text` in `weight` in a window of its own, as drawn.
    fn digits(&mut self, theme: ThemeName, text: &str, weight: FontWeight) -> Frame {
        let p = Tokens::of(theme).palette;
        let view = Digits {
            text: text.to_owned(),
            weight,
            ink: (p.panel, p.muted),
        };
        let (handle, _) = self
            .cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(DIGITS.0), px(DIGITS.1)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_window, cx| cx.new(|_| view),
                )
            })
            .expect("the digits' window");
        for _ in 0..2 {
            self.cx.run_until_parked();
            self.cx
                .update_window(handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the digits' window");
        }
        let image = self.cx.capture_screenshot(handle).expect("a screenshot");
        let (width, height) = (image.width() as usize, image.height() as usize);
        Frame {
            raw: image.into_raw(),
            width,
            height,
            scale: width as f32 / DIGITS.0,
        }
    }
}

impl Frame {
    /// The sum over `area`'s device pixels of how far each is from
    /// `surface`: how much ink it holds.
    fn ink(&self, area: Area, surface: [u8; 3]) -> u64 {
        let d = |v: f32| (v * self.scale).round() as usize;
        let mut sum = 0;
        for y in d(area.1)..d(area.3).min(self.height) {
            for x in d(area.0)..d(area.2).min(self.width) {
                let i = (y * self.width + x) * 4;
                sum += u64::from(off(
                    [self.raw[i], self.raw[i + 1], self.raw[i + 2]],
                    surface,
                ));
            }
        }
        sum
    }
}

/// The members count is drawn Medium, as its header's `font-medium`
/// reaches it (MembersList.tsx:51, :56-61): its ink is the Medium digits',
/// not the Regular ones', in each theme (U16d4a).
#[test]
fn the_members_count_is_drawn_in_its_header_s_weight() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let ink = Ink::of(theme);
        let mut s = stage(theme, true);
        // The demo's three members. The count sits at the right of the
        // list's header (`px-3`), right above its scroll area; the header's
        // "Members" ends well left of the 40 px read here.
        let text = "3";
        let list = s.bounds("community-members-scroll");
        let (right, top) = (f32::from(list.right()) - 12., f32::from(list.top()));
        let count = s.frame().ink(
            Area(right - 40., top - 28., right + 2., top - 1.),
            ink.panel,
        );
        let all = Area(0., 0., DIGITS.0, DIGITS.1);
        let regular = s
            .digits(theme, text, FontWeight::NORMAL)
            .ink(all, ink.panel);
        let medium = s
            .digits(theme, text, FontWeight::MEDIUM)
            .ink(all, ink.panel);
        assert!(
            medium > regular + regular / 20,
            "{theme:?}: Medium ({medium}) isn't heavier than Regular ({regular})"
        );
        assert!(
            count.abs_diff(medium) * 3 < count.abs_diff(regular),
            "{theme:?}: the count's ink {count}, Medium {medium}, Regular {regular}"
        );
    }
}
