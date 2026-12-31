//! U21fx: view tests for two fixes the flow ports asked for, on the fixture
//! shell in a headless GPUI window.
//!
//! - The Settings page scrolls by wheel inside the shell (U21g2): the shell
//!   scrolls its page (`screen`, `overflow_y_scroll`), and GPUI measures
//!   what a scroller holds from its direct children's boxes, so the page's
//!   root has to be as tall as its content.
//! - The workspace tiles' number chips carry the TS test id (U21h2,
//!   `workspace-shortcut-number-<id>`, WorkspaceSwitcher.tsx:475), on the
//!   first nine tiles only, each on its own tile.
//!
//! - Ctrl+Enter is ⌘Enter in a text box, as the boxes' "⌘/Ctrl+Enter"
//!   says (GF332).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts;
use claudius_gpui_theme::ThemeName;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_settings::{Scope, SettingsData};
use claudius_ui_driver::Drive as _;
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers, Pixels, Render, ScrollDelta,
    ScrollEvent, ScrollSource, Subscription, TestAppContext, TouchPhase, VisualTestContext, Window,
    WindowOptions, point, px, size,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use serde_json::json;

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

/// The fixture shell under gpui-kit's `Root` (the page's inputs need it),
/// 1440 x 900.
fn open(app: &mut TestAppContext, data: Arc<dyn ShellData>) -> (Entity<Shell>, VisualTestContext) {
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.settle();
    (shell, cx)
}

/// A wheel scroll with the pointer at the middle of `over`: a negative `dy`
/// moves the content up (toward the page's end).
fn wheel(cx: &mut VisualTestContext, over: Bounds<Pixels>, dy: f32) {
    cx.simulate_event(ScrollEvent {
        position: over.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.settle();
}

/// The last field of the catalog's last group but one: far below the fold.
const FAR_FIELD: &str = "catalog-field-skipAutoPermissionPrompt";

#[test]
fn the_settings_page_scrolls_by_wheel_inside_the_shell() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, Arc::new(FixtureShellData::builtin()));
    let cx = &mut cx;
    let settings: Arc<dyn SettingsData> = Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, json!({ "model": "opus" })),
        (Scope::Project, json!({})),
        (Scope::Local, json!({})),
    ])));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_settings_data(settings, "/launch/dir".into(), cx);
        })
    });
    cx.settle();
    cx.update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    cx.settle();

    let screen = cx.bounds("screen");
    let top = cx.bounds("settings-search");
    let far = cx.bounds(FAR_FIELD);
    assert!(
        top.bottom() < screen.bottom(),
        "the search box is in view: {top:?} in {screen:?}"
    );
    assert!(
        far.top() > screen.bottom(),
        "the field starts below the fold: {far:?} under {screen:?}"
    );

    // A wheel event over the page moves its content by the event's delta.
    wheel(cx, screen, -400.);
    assert_eq!(
        cx.bounds(FAR_FIELD).top(),
        far.top() - px(400.),
        "400 px of wheel move the page 400 px"
    );
    assert_eq!(cx.bounds("settings-search").top(), top.top() - px(400.));
    // The scroller itself stays where it is.
    assert_eq!(cx.bounds("screen"), screen);

    // To the field: it is in view, so a click can reach it.
    let rest = far.bottom() - px(400.) - screen.bottom() + px(40.);
    wheel(cx, screen, -f32::from(rest));
    let shown = cx.bounds(FAR_FIELD);
    assert!(
        shown.top() >= screen.top() && shown.bottom() <= screen.bottom(),
        "the field is in view: {shown:?} in {screen:?}"
    );

    // Past the end the page stops with its last pixel at the fold, and
    // back up it stops where it started.
    wheel(cx, screen, -1_000_000.);
    let end = cx.bounds(FAR_FIELD);
    wheel(cx, screen, -500.);
    assert_eq!(cx.bounds(FAR_FIELD), end, "the end holds");
    assert!(end.top() < shown.top(), "the page went on past the field");
    wheel(cx, screen, 1_000_000.);
    assert_eq!(cx.bounds(FAR_FIELD), far);
    assert_eq!(cx.bounds("settings-search"), top);
}

/// The builtin fixture with `n` workspaces: its three, then copies of the
/// third under new ids and names.
fn with_workspaces(n: usize) -> FixtureShellData {
    let mut fixture = FixtureShellData::builtin().snapshot();
    let model = fixture.workspaces.workspaces.last().unwrap().clone();
    while fixture.workspaces.workspaces.len() < n {
        let i = fixture.workspaces.workspaces.len();
        let mut w = model.clone();
        w.id = format!("wks_extra{i:02}");
        w.name = format!("Extra {i}");
        w.root_path = format!("/Users/demo/src/extra-{i}");
        fixture.workspaces.workspaces.push(w);
    }
    FixtureShellData::new(fixture)
}

#[test]
fn the_first_nine_workspace_tiles_carry_their_number_chip() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, Arc::new(with_workspaces(11)));
    let cx = &mut cx;
    let ids: Vec<String> = cx.read(|cx| {
        let s = shell.read(cx).state();
        s.workspaces().iter().map(|w| w.id.clone()).collect()
    });
    assert_eq!(ids.len(), 11);
    assert_eq!(cx.count("ws-{n}"), 11, "eleven tiles");

    // `[data-testid^="workspace-shortcut-number-"]`: nine chips, one on
    // each of the first nine tiles (workspace-shortcut-numbers.spec.ts
    // :42-45), none past the ninth (:59).
    let chips: Vec<bool> = ids
        .iter()
        .map(|id| cx.drawn(&shortcuts::workspace_chip_selector(id)))
        .collect();
    assert_eq!(chips.iter().filter(|c| **c).count(), 9);
    assert_eq!(chips[..9], [true; 9]);
    assert_eq!(chips[9..], [false; 2]);
    for (i, id) in ids.iter().take(9).enumerate() {
        // The TS test id, letter for letter.
        let chip = cx.bounds(&format!("workspace-shortcut-number-{id}"));
        let tile = cx.bounds(&format!("ws-{i}"));
        // `absolute -bottom-0.5 -right-0.5 h-3.5 min-w-3.5`: the tile's
        // bottom right corner, 2 px out.
        assert_eq!(chip.bottom(), tile.bottom() + px(2.), "tile {i}");
        assert_eq!(chip.right(), tile.right() + px(2.), "tile {i}");
        assert_eq!(chip.size.height, px(14.), "tile {i}");
        assert!(chip.size.width >= px(14.), "tile {i}");
        // What it says: the tile's place (`{idx + 1}`, :478).
        let text = cx.read(|cx| shortcuts::workspace_chip(i, shortcuts::active(cx)));
        assert_eq!(text, Some((i + 1).to_string()), "tile {i}");
    }
    for i in 9..11 {
        let text = cx.read(|cx| shortcuts::workspace_chip(i, shortcuts::active(cx)));
        assert_eq!(text, None, "tile {i}");
    }
}

/// A text box that keeps the Enters it gets.
struct TextBox {
    input: Entity<InputState>,
    seen: Vec<(bool, bool)>,
    _sub: Subscription,
}

impl Render for TextBox {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Input::new(&self.input)
    }
}

#[test]
fn ctrl_enter_is_command_enter_in_a_text_box() {
    let app = app();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx: &mut Context<TextBox>| {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    input.update(cx, |i, cx| i.focus(window, cx));
                    let _sub = cx.subscribe(&input, |this: &mut TextBox, _, ev, _| {
                        if let InputEvent::PressEnter { secondary, shift } = ev {
                            this.seen.push((*secondary, *shift));
                        }
                    });
                    TextBox {
                        input,
                        seen: Vec::new(),
                        _sub,
                    }
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.settle();
    cx.simulate_keystrokes("enter cmd-enter ctrl-enter");
    cx.settle();
    let seen = cx.read(|cx| view.read(cx).seen.clone());
    assert_eq!(seen, [(false, false), (true, false), (true, false)]);
}
