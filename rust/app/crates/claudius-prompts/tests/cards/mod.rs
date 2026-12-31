//! A window with the prompt cards in it, driven by real pointer and key
//! events. It never forces a redraw: what a test sees is what an event led
//! the cards to draw.

#![allow(dead_code)]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::{AskView, PermissionView};
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseMoveEvent,
    ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollEvent, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

pub struct Host {
    pub prompts: ChatPrompts,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this: &mut Host, e: &KeyDownEvent, window, cx| {
                    if this.prompts.key_down(e, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(self.prompts.banner.clone())
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

pub fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

pub struct Ui {
    pub host: Entity<Host>,
    pub cx: VisualTestContext,
    pub sent: Arc<FixturePrompts>,
}

pub fn open(app: &mut TestAppContext, sent: Arc<FixturePrompts>, w: f32, h: f32) -> Ui {
    let target: Arc<dyn PromptTarget> = sent.clone();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    Host {
                        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
                        focus,
                    }
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(w), px(h)));
    cx.run_until_parked();
    let mut ui = Ui { host, cx, sent };
    ui.cx.update(|window, _| window.activate_window());
    // The tree names the focused control ([`Ui::focus_name`]).
    assert!(ui.cx.simulate_a11y_activation());
    ui.cx.run_until_parked();
    ui
}

/// Live at the end of the chat, or reopened over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Live,
    Reopened,
}

pub fn open_ask(
    app: &mut TestAppContext,
    how: Ask,
    questions: &Value,
    w: f32,
    h: f32,
) -> (Ui, Entity<AskView>) {
    let sent = FixturePrompts::new("s1");
    if how == Ask::Live {
        sent.event(json!({
            "type": "ask_user_question",
            "requestId": "a1",
            "toolUseId": "tu1",
            "questions": questions
        }));
    }
    let mut ui = open(app, sent, w, h);
    if how == Ask::Reopened {
        let prompts = ui.cx.read(|cx| ui.host.read(cx).prompts.clone());
        ui.cx.update(|_, cx| {
            prompts.reopen_ask("tu1", &json!({ "questions": questions }), cx);
        });
        ui.cx.run_until_parked();
    }
    let view = ui.cx.read(|cx| {
        let p = &ui.host.read(cx).prompts;
        match how {
            Ask::Live => p.inline.read(cx).view().cloned(),
            Ask::Reopened => p.overlays.read(cx).resurrected().cloned(),
        }
    });
    (ui, view.expect("the question card"))
}

impl Ui {
    pub fn find(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(String::leak(selector.to_owned()))
    }

    #[track_caller]
    pub fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        self.find(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    /// `selector` is drawn wholly inside `frame`.
    pub fn inside(&mut self, selector: &str, frame: &str) -> bool {
        let (b, f) = (self.bounds(selector), self.bounds(frame));
        let slack = px(0.6);
        b.top() >= f.top() - slack
            && b.bottom() <= f.bottom() + slack
            && b.left() >= f.left() - slack
            && b.right() <= f.right() + slack
    }

    pub fn in_window(&mut self, selector: &str) -> bool {
        let b = self.bounds(selector);
        let win = self.cx.update(|w, _| w.viewport_size());
        b.top() >= px(0.)
            && b.left() >= px(0.)
            && b.bottom() <= win.height
            && b.right() <= win.width
    }

    pub fn click_at(&mut self, at: Point<Pixels>) {
        self.hover_at(at);
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    #[track_caller]
    pub fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.click_at(at);
    }

    pub fn hover_at(&mut self, position: Point<Pixels>) {
        self.cx.simulate_event(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        });
        self.cx.run_until_parked();
    }

    pub fn wheel(&mut self, over: &str, x: f32, y: f32) {
        let position = self.bounds(over).center();
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    pub fn key_down(&mut self, key: &'static str, is_held: bool) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        });
        self.cx.run_until_parked();
    }

    pub fn key_up(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        });
        self.cx.run_until_parked();
    }

    /// A key pressed and let go.
    pub fn press(&mut self, key: &'static str) {
        self.key_down(key, false);
        self.key_up(key);
    }

    pub fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    pub fn focused(&mut self, handle: &FocusHandle) -> bool {
        self.cx.update(|window, _| handle.is_focused(window))
    }

    /// Tab until `handle` has the focus.
    #[track_caller]
    pub fn tab_to(&mut self, handle: &FocusHandle) {
        for _ in 0..40 {
            if self.focused(handle) {
                return;
            }
            self.press("tab");
        }
        panic!("Tab never reached the control");
    }

    /// The accessible name of the control with the focus.
    pub fn focus_name(&mut self) -> String {
        let tree = self
            .cx
            .update(|window, _| claudius_a11y::Tree::of(window))
            .expect("a tree");
        tree.node(tree.focus())
            .and_then(|n| n.label())
            .unwrap_or_default()
            .to_owned()
    }

    /// Tab until the control named `name` has the focus.
    #[track_caller]
    pub fn tab_to_name(&mut self, name: &str) {
        let mut seen = Vec::new();
        for _ in 0..40 {
            self.press("tab");
            let now = self.focus_name();
            if now == name {
                return;
            }
            seen.push(now);
        }
        panic!("Tab never reached {name}: {seen:?}");
    }

    /// Tab `n` times.
    pub fn tab(&mut self, n: usize) {
        for _ in 0..n {
            self.press("tab");
        }
    }

    /// What was sent: the last part of the address and the body.
    pub fn posts(&self) -> Vec<(String, Value)> {
        self.sent
            .posts()
            .into_iter()
            .map(|(url, body)| {
                (
                    url.rsplit('/').next().unwrap_or(&url).to_owned(),
                    serde_json::from_str(&body).unwrap_or(Value::Null),
                )
            })
            .collect()
    }

    pub fn permission(&mut self) -> Entity<PermissionView> {
        self.cx.read(|cx| {
            let p = &self.host.read(cx).prompts;
            p.overlays.read(cx).permission().cloned().expect("the card")
        })
    }
}
