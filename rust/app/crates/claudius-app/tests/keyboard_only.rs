//! GA103: a chat used with the keyboard alone, through the real shell over
//! the engine in this process (a temporary HOME, the fake CLI): send a
//! message, answer each kind of card, open and close each overlay. After
//! every step the control that has the focus is the expected one. Every
//! wrong one is listed at the end. macOS (the CoreText text system). One
//! test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::Tree;
use claudius_app::data::ShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::pane::PaneId;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::view::frame::CONTEXT;
use gpui::{
    AppContext as _, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, ListOffset,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

struct Page {
    shell: Entity<Shell>,
    cx: VisualTestContext,
    wrong: Vec<String>,
}

impl Page {
    fn settle(&mut self) {
        for _ in 0..2 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn wait(&mut self, what: &str, mut f: impl FnMut(&mut Page) -> bool) {
        let t0 = Instant::now();
        loop {
            self.settle();
            if f(self) {
                return;
            }
            if t0.elapsed() > LIMIT {
                let (focus, wrong) = (self.focus(), self.wrong.join("\n"));
                let overlay = self.overlay();
                let box_text = self.cx.read(|cx| {
                    let c = self.shell.read(cx).composer();
                    c.map(|c| c.read(cx).model().value().to_owned())
                });
                panic!(
                    "timed out waiting for {what}; focus: {focus}; overlay: {overlay:?}; \
                     message box: {box_text:?}\n{wrong}"
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Keys pressed and let go: a focused button is clicked on the release.
    fn keys(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            let keystroke = Keystroke::parse(key).expect("a key");
            self.cx.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            self.cx.simulate_event(KeyUpEvent { keystroke });
            self.settle();
        }
    }

    /// The role and name of the control with the focus, as a screen reader
    /// says it.
    fn focus(&mut self) -> String {
        let tree = self
            .cx
            .update(|window, _| Tree::of(window))
            .expect("a tree");
        let id = tree.focus();
        let Some(node) = tree.node(id) else {
            return "nothing".into();
        };
        let own = node.label().map(str::to_owned);
        let name = own.unwrap_or_else(|| {
            let inside = tree.descendants(id).into_iter();
            let texts = inside.filter_map(|d| {
                let d = tree.node(d)?;
                Some(d.label().or(d.value())?.to_owned())
            });
            texts.collect::<Vec<_>>().join(" ")
        });
        format!("{:?} {name}", node.role())
    }

    fn box_focused(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|window, cx| {
            let c = shell.read(cx).composer().expect("the composer");
            c.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    fn check(&mut self, step: &str, right: bool) {
        if !right {
            let focus = self.focus();
            self.wrong.push(format!("{step}: the focus is on {focus}"));
        }
    }

    /// The message box gets the focus back, without a key.
    fn back_in_the_box(&mut self, step: &str) {
        let t0 = Instant::now();
        while !self.box_focused() && t0.elapsed() < Duration::from_secs(2) {
            self.settle();
            std::thread::sleep(Duration::from_millis(20));
        }
        let right = self.box_focused();
        self.check(step, right);
        if !right {
            self.back_to_the_box();
        }
    }

    fn back_to_the_box(&mut self) {
        let shell = self.shell.clone();
        self.cx.update(|window, cx| {
            let c = shell.read(cx).composer().unwrap();
            let f = c.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        self.settle();
    }

    fn says(&mut self, text: &str) -> bool {
        let shell = &self.shell;
        let chat = |cx: &gpui::App| shell.read(cx).live_chat().unwrap().state();
        let state = self.cx.read(chat);
        !state.pending && format!("{:?}", state.messages).contains(text)
    }

    fn send(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
        self.keys("enter");
    }

    /// A card that opens leaves the focus, and so what is being typed, in
    /// the message box.
    fn opens(&mut self, card: &str, selector: &'static str) {
        self.wait(card, |p| p.drawn(selector));
        let right = self.box_focused();
        self.check(&format!("{card} opens"), right);
    }

    /// From the message box one Tab is enough to get to the card that waits,
    /// and Shift+Tab comes back to the box.
    fn at_hand(&mut self, card: &str, first: &str) {
        for (key, want) in [
            ("tab", first),
            ("shift-tab", "MultilineTextInput Message Claudius"),
        ] {
            self.keys(key);
            let right = self.focus().starts_with(want);
            self.check(&format!("{card}, {key}"), right);
        }
    }

    /// Tab until the control named `name` has the focus.
    fn tab_to(&mut self, step: &str, name: &str) -> bool {
        let mut passed = vec![];
        for _ in 0..12 {
            let focus = self.focus();
            if focus.contains(name) {
                return true;
            }
            passed.push(focus);
            self.keys("tab");
        }
        self.wrong
            .push(format!("{step}: Tab didn't reach {name:?}: {passed:?}"));
        false
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn overlay(&mut self) -> Option<OverlayKind> {
        self.cx.read(|cx| self.shell.read(cx).overlay_kind())
    }

    /// The open overlay holds the focus through Tab and Shift+Tab, and
    /// Escape closes it.
    fn overlay_keys(&mut self, name: &str) {
        for key in ["", "tab", "tab", "shift-tab"] {
            if !key.is_empty() {
                self.keys(key);
            }
            let inside = self
                .cx
                .update(|window, _| window.context_stack().iter().any(|c| c.contains(CONTEXT)));
            self.check(&format!("{name}, {key:?}"), inside);
        }
        self.keys("escape");
        if self.overlay().is_some() {
            self.wrong.push(format!("{name}: Escape left it open"));
            let shell = self.shell.clone();
            self.cx.update(|window, cx| {
                shell.update(cx, |s, cx| s.close_overlay(window, cx));
            });
        }
        self.back_in_the_box(&format!("{name}, closed"));
    }
}

#[test]
fn a_chat_works_with_the_keyboard_alone() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    // Under gpui-kit's `Root`, as the app's window is: it has the Tab key.
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let look = Appearance::Fixed(ThemeName::Dark);
                cx.new(|cx| Shell::with_store(data, look, store, window, cx))
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, &app);
    let mut p = Page {
        shell,
        cx,
        wrong: vec![],
    };
    p.cx.simulate_resize(size(px(1440.), px(900.)));
    // Focus listeners run in the active window.
    p.cx.update(|window, _| window.activate_window());
    p.wait("the chat", |p| {
        p.cx.read(|cx| {
            let s = p.shell.read(cx);
            let state = s.live_chat().map(|c| c.state());
            let id = state.filter(|s| s.ready && !s.pending);
            let id = id.and_then(|s| s.session_id.clone());
            let bound = s
                .composer()
                .map(|c| c.read(cx).model().session_id().map(str::to_owned));
            id.is_some() && bound == Some(id)
        })
    });
    assert!(p.cx.simulate_a11y_activation());
    p.settle();
    p.back_in_the_box("the chat opens");

    p.send("hello");
    p.wait("the answer", |p| p.says("echo:hello"));
    p.back_in_the_box("a message sent");

    // A permission card, allowed and denied.
    for (button, answer) in [
        ("Allow once", "permission:allow"),
        ("Deny", "permission:deny"),
    ] {
        p.send("tool: ls");
        p.opens("the permission card", "permission-modal");
        p.at_hand("the permission card", "Button Tool input");
        if p.tab_to("the permission card", button) {
            p.keys("enter");
        }
        // Deny asks why first, and that box gets the focus.
        if button == "Deny" {
            let focus = p.focus();
            p.check("Deny\u{2026}", focus.contains("Optional feedback"));
            if p.tab_to("the reason", "Deny without feedback") {
                p.keys("enter");
            }
        }
        p.wait(answer, |p| p.says(answer) && !p.drawn("permission-modal"));
        p.back_in_the_box(answer);
    }

    // A question: an option by its arrow keys, then sent.
    p.send("ask: now");
    p.opens("the question", "ask-question");
    p.at_hand("the question", "RadioButton A");
    // Once Tab went on, Shift+Tab goes back through the card's own order.
    p.keys("tab tab shift-tab shift-tab");
    let focus = p.focus();
    p.check("back through the question", focus == "Button Cancel");
    // The question scrolled out of sight.
    p.back_to_the_box();
    p.cx.simulate_resize(size(px(1440.), px(500.)));
    let shell = p.shell.clone();
    p.cx.update(|_, cx| {
        let chat = shell.read(cx).pane_transcript(PaneId::Main, cx);
        chat.expect("the transcript").update(cx, |v, cx| {
            v.list_state().scroll_to(ListOffset::default());
            cx.notify();
        });
    });
    p.settle();
    let hidden = !p.drawn("ask-option-0");
    p.check("the question is out of sight", hidden);
    p.keys("tab");
    let focus = p.focus();
    let right = focus == "RadioButton A a 1" && p.drawn("ask-option-0");
    p.check("a question out of sight", right);
    p.cx.simulate_resize(size(px(1440.), px(900.)));
    p.back_to_the_box();
    // Tab goes on from the card through the box to the rest of the window.
    p.keys("tab");
    for _ in 0..8 {
        if p.box_focused() {
            break;
        }
        p.keys("tab");
    }
    p.keys("tab");
    let focus = p.focus();
    p.check("past the question", focus == "Button Hide Activity panel");
    p.keys("shift-tab");
    // Tab in a list moves the line, card or not.
    p.cx.simulate_input("- a");
    p.keys("tab");
    let in_box = p.box_focused();
    p.check("Tab in a list", in_box);
    p.keys("cmd-a backspace");
    if p.tab_to("the question", "RadioButton B") {
        p.keys("enter");
    }
    if p.drawn("ask-question") && p.tab_to("the question, answered", "Submit") {
        p.keys("enter");
    }
    p.wait("the question's answer", |p| p.says("ask:allow"));
    p.back_in_the_box("the question answered");

    // A plan.
    p.send("plan: now");
    p.opens("the plan", "plan-overlay-panel");
    p.at_hand("the plan", "Button Minimize");
    if p.tab_to("the plan", "Accept") {
        p.keys("enter");
    }
    p.wait("the plan's answer", |p| p.says("plan:allow"));
    p.back_in_the_box("the plan accepted");

    // An MCP server's form.
    let form = json!({"steps": [
        {"$control": {"subtype": "elicitation", "mcp_server_name": "linear",
            "message": "Details?", "mode": "form", "requested_schema": {
                "type": "object", "required": ["title"],
                "properties": {"title": {"type": "string", "title": "Title"}}}}},
        {"$text": "form answered"},
    ]});
    // Put there at once: typed, each of its keys is a frame.
    let shell = p.shell.clone();
    p.cx.update(|window, cx| {
        let c = shell.read(cx).composer().unwrap();
        c.update(cx, |c, cx| c.inject(&format!("script:{form}"), window, cx));
    });
    p.send("");
    p.opens("the form", "mcp-elicitation-modal");
    p.at_hand("the form", "TextInput Title");
    if p.tab_to("the form", "Title") {
        p.cx.simulate_input("a title");
        p.settle();
    }
    if p.tab_to("the form, filled in", "Submit") {
        p.keys("enter");
    }
    p.wait("the form's answer", |p| {
        p.says("form answered") && !p.drawn("mcp-elicitation-modal")
    });
    assert!(w.stdin_log().contains("a title"), "the form's answer");
    p.back_in_the_box("the form answered");

    // The overlays: the window's own by their keys, the chat's by name.
    p.keys("cmd-k");
    assert_eq!(p.overlay(), Some(OverlayKind::Palette));
    p.overlay_keys("the palette");
    p.keys("cmd-/");
    assert_eq!(p.overlay(), Some(OverlayKind::Cheatsheet));
    p.overlay_keys("the cheatsheet");
    for (command, kind) in [
        ("/help", OverlayKind::Help),
        ("/context", OverlayKind::Context),
        ("/skills", OverlayKind::Skills),
        ("/diff", OverlayKind::Diff),
        ("/status", OverlayKind::Status),
        ("/rename", OverlayKind::Rename),
        ("/worktrees", OverlayKind::Worktrees),
        ("/output-style", OverlayKind::OutputStyle),
        ("/mobile", OverlayKind::Mobile),
        ("/cost", OverlayKind::Cost),
    ] {
        p.send(command);
        // The first Enter may pick the command from the menu.
        if p.overlay().is_none() {
            p.keys("enter");
        }
        p.wait(command, |p| p.overlay() == Some(kind));
        p.overlay_keys(command);
    }

    assert!(p.wrong.is_empty(), "\n{}", p.wrong.join("\n"));
    w.shutdown();
}
