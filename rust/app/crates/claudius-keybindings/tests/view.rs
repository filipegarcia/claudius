//! The Keybindings page in a headless window (`TestAppContext`, CoreText)
//! over the fixture: the read on mount and "loading…", the rows and their
//! key warnings, the empty, no-file and error states, Add and Remove (the
//! inputs follow their index), typing (a warning comes and goes), real keystrokes, the raw JSON (Add off, a
//! bad draft's error), Save ("Saving…", the PUT, the re-read, a refusal),
//! the Chat link, and mounting per workspace. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_keybindings::KeybindingsData;
use claudius_keybindings::data::Reply;
use claudius_keybindings::fixture::{
    Call, DEMO_PATH, FixtureKeybindingsData, Gate, demo_file, flat_file,
};
use claudius_keybindings::page::KeybindingsPage;
use claudius_keybindings::types::Field;
use claudius_keybindings::view::{KeybindingsEvent, KeybindingsScreen};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const WS: &str = "ws-1";

struct Ui {
    screen: Entity<KeybindingsScreen>,
    data: FixtureKeybindingsData,
    events: Arc<Mutex<Vec<KeybindingsEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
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

fn open(app: &mut TestAppContext, data: FixtureKeybindingsData) -> Ui {
    let kb: Arc<dyn KeybindingsData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| KeybindingsScreen::new(kb, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1400.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &KeybindingsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(WS.into()), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&KeybindingsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen(
        &mut self,
        f: impl FnOnce(&mut KeybindingsScreen, &mut gpui::Window, &mut gpui::Context<KeybindingsScreen>),
    ) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| f(s, window, cx));
        });
        self.settle();
    }

    fn type_into(&mut self, i: usize, field: Field, text: &str) {
        let text = text.to_owned();
        self.screen(move |s, w, cx| s.type_into(i, field, &text, w, cx));
    }

    fn input(&mut self, i: usize, field: Field) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).input_text(i, field, cx))
    }

    fn writes(&self) -> Vec<serde_json::Value> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Write { data } => Some(data),
                Call::Read => None,
            })
            .collect()
    }

    fn reads(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| **c == Call::Read)
            .count()
    }
}

#[test]
fn mounting_reads_the_file_and_shows_the_rows_with_their_warnings() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    assert_eq!(ui.data.calls(), [Call::Read]);
    ui.page(|p| {
        assert!(!p.loading && p.exists);
        assert_eq!(p.path, DEMO_PATH);
        assert_eq!(p.total(), 5);
    });
    for k in [
        "keybindings-header",
        "keybindings-chat-link",
        "keybindings-count",
        "keybindings-toggle-raw",
        "keybindings-add",
        "keybindings-save",
        "keybindings-path",
        "keybinding-row-0",
        "keybinding-row-4",
        "keybinding-context-1",
        "keybinding-key-1",
        "keybinding-command-1",
        "keybinding-remove-1",
        // "ctrl+ m" and "ctrl + x ctrl+e".
        "keybinding-key-warning-2-0",
        "keybinding-key-warning-4-0",
    ] {
        assert!(ui.drawn(k), "{k}");
    }
    for k in [
        "keybindings-loading",
        "keybindings-error",
        "keybindings-no-file",
        "keybindings-empty",
        "keybindings-raw",
        "keybinding-row-5",
        "keybinding-key-warning-0-0",
        "keybinding-key-warning-2-1",
        "keybindings-notice-0",
    ] {
        assert!(!ui.drawn(k), "{k}");
    }
    // The inputs hold what the bindings show.
    assert_eq!(ui.input(1, Field::Key).as_deref(), Some("ctrl+k ctrl+c"));
    assert_eq!(ui.input(3, Field::Context).as_deref(), Some("Global"));
    assert_eq!(ui.input(3, Field::Command).as_deref(), Some("null"));
}

#[test]
fn loading_shows_until_the_read_lands_with_no_file_meanwhile() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    data.hold(Gate::Read);
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("keybindings-loading"));
    // `exists` starts false.
    assert!(ui.drawn("keybindings-no-file"));
    assert!(!ui.drawn("keybindings-empty"), "nothing was read yet");
    ui.data.release(Gate::Read);
    ui.settle();
    assert!(!ui.drawn("keybindings-loading"));
    assert!(!ui.drawn("keybindings-no-file"));
    assert!(ui.drawn("keybinding-row-0"));
}

#[test]
fn no_file_yet_shows_the_empty_list() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::empty());
    assert!(ui.drawn("keybindings-no-file"));
    assert!(ui.drawn("keybindings-empty"));
    assert!(!ui.drawn("keybinding-row-0"));
    ui.page(|p| assert_eq!(p.total(), 0));
}

#[test]
fn a_failed_read_shows_its_error() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    data.fail_read(Some("HTTP 500"));
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("keybindings-error"));
    ui.page(|p| {
        assert_eq!(p.error.as_deref(), Some("HTTP 500"));
        assert!(!p.loading);
        assert_eq!(p.path, "");
        assert!(!p.can_add() && !p.can_save());
    });
    assert!(ui.drawn("keybindings-no-file"));
    assert!(!ui.drawn("keybindings-empty"));
    // Once the file is put right, it reads again from here.
    ui.data.fail_read(None);
    ui.click("keybindings-read-again");
    assert!(ui.drawn("keybinding-row-4") && !ui.drawn("keybindings-read-again"));
}

#[test]
fn add_appends_a_row_and_remove_shifts_the_inputs_up() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    ui.page(|p| assert!(!p.can_save()));
    ui.click("keybindings-add");
    assert!(ui.drawn("keybinding-row-5"));
    assert_eq!(ui.input(5, Field::Key).as_deref(), Some("ctrl+shift+p"));
    assert_eq!(ui.input(5, Field::Command).as_deref(), Some(""));
    ui.page(|p| {
        assert!(p.dirty && p.can_save());
        assert_eq!(p.total(), 6);
    });

    ui.click("keybinding-remove-0");
    ui.page(|p| assert_eq!(p.total(), 5));
    assert!(!ui.drawn("keybinding-row-5"));
    // Row 0's inputs now hold what was row 1 (React's `key={i}`).
    assert_eq!(ui.input(0, Field::Key).as_deref(), Some("ctrl+k ctrl+c"));
    assert_eq!(
        ui.input(0, Field::Command).as_deref(),
        Some("command:clear")
    );
    assert_eq!(ui.input(4, Field::Key).as_deref(), Some("ctrl+shift+p"));
}

#[test]
fn a_key_warning_follows_the_typing() {
    let mut app = app();
    let data = FixtureKeybindingsData::with_file(json!({
        "bindings": [{"context": "Chat", "bindings": {"ctrl+ k": "chat:clearInput", " ": "chat:submit"}}]
    }));
    let mut ui = open(&mut app, data);
    // Only "ctrl+ k" warns; the lone space is the space key (the e2e's
    // cc-parity-2.1.293 case).
    assert!(ui.drawn("keybinding-key-warning-0-0"));
    assert!(!ui.drawn("keybinding-key-warning-1-0"));
    ui.page(|p| {
        assert_eq!(
            p.warnings(0),
            ["\"ctrl+ k\" has a space next to \"+\" \u{2014} write it as \"ctrl+k\"."]
        )
    });
    ui.type_into(0, Field::Key, "ctrl+k");
    assert!(!ui.drawn("keybinding-key-warning-0-0"));
    ui.type_into(1, Field::Key, "ctrl + x");
    assert!(ui.drawn("keybinding-key-warning-1-0"));
    ui.page(|p| assert!(p.dirty));
}

/// GF266: the web page's list shows its notice, and Save converts it.
#[test]
fn a_flat_list_shows_its_notice_until_it_is_saved() {
    let mut app = app();
    let data = FixtureKeybindingsData::with_file(flat_file());
    let mut ui = open(&mut app, data);
    assert!(ui.drawn("keybindings-notice-1"));
    assert_eq!(ui.input(1, Field::Key).as_deref(), Some("ctrl+k ctrl+c"));
    ui.click("keybindings-save");
    assert!(!ui.drawn("keybindings-notice-0"));
    let file = ui.data.file().unwrap();
    assert_eq!(file["bindings"][0]["bindings"]["ctrl+s"], "submit");
}

#[test]
fn real_keystrokes_reach_the_binding() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    ui.click("keybinding-command-0");
    ui.cx.simulate_keystrokes("cmd-a");
    ui.cx.simulate_input("interrupt");
    ui.settle();
    ui.page(|p| {
        assert_eq!(p.text(0, Field::Command), "interrupt");
        assert!(p.dirty);
    });
}

#[test]
fn save_sends_the_form_shows_saving_and_rereads() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    data.hold(Gate::Write);
    let mut ui = open(&mut app, data);
    ui.type_into(0, Field::Key, "ctrl+t");
    ui.click("keybindings-save");
    ui.page(|p| {
        assert!(p.saving);
        assert_eq!(p.save_label(), "Saving\u{2026}");
    });
    let mut want = demo_file();
    want["bindings"][0]["bindings"] = json!({
        "ctrl+t": "chat:submit", "ctrl+k ctrl+c": "command:clear", "ctrl+ m": "chat:modelPicker"
    });
    assert_eq!(ui.writes(), [want.clone()]);
    // Disabled while saving.
    ui.click("keybindings-save");
    assert_eq!(ui.writes().len(), 1);
    ui.data.release(Gate::Write);
    ui.settle();
    assert_eq!(ui.reads(), 2);
    ui.page(|p| {
        assert!(!p.saving && !p.dirty && !p.loading);
        assert_eq!(p.text(0, Field::Key), "ctrl+t");
    });
    assert_eq!(ui.data.file(), Some(want));
    // Not dirty: Save does nothing.
    ui.click("keybindings-save");
    assert_eq!(ui.writes().len(), 1);
}

#[test]
fn a_refused_save_shows_its_status() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    data.set_write_reply(Some(Reply::Failed("500".into())));
    let mut ui = open(&mut app, data);
    ui.click("keybindings-add");
    ui.type_into(5, Field::Command, "chat:newline");
    ui.click("keybindings-save");
    assert!(ui.drawn("keybindings-error"));
    ui.page(|p| {
        assert_eq!(p.error.as_deref(), Some("save failed: 500"));
        assert!(!p.saving && p.dirty);
    });
    assert_eq!(ui.reads(), 1);
}

#[test]
fn the_raw_json_edits_and_saves_the_whole_file() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    ui.click("keybindings-toggle-raw");
    assert!(ui.drawn("keybindings-raw"));
    assert!(!ui.drawn("keybinding-row-0"));
    let raw = ui.cx.read(|cx| ui.screen.read(cx).raw_text(cx));
    assert_eq!(
        raw,
        Some(claudius_core::js_string::stringify_pretty(&demo_file()))
    );
    ui.page(|p| assert_eq!(p.toggle_label(), "Form"));
    // Add is off.
    ui.click("keybindings-add");
    ui.page(|p| assert_eq!(p.total(), 5));

    // A draft that doesn't parse: the error, nothing sent.
    ui.screen(|s, w, cx| s.type_raw("{", w, cx));
    ui.click("keybindings-save");
    assert!(ui.drawn("keybindings-error"));
    ui.page(|p| {
        assert_eq!(
            p.error.as_deref(),
            Some("raw JSON: Expected property name or '}' in JSON at position 1 (line 1 column 2)")
        );
        assert!(!p.saving);
    });
    assert!(ui.writes().is_empty());

    ui.screen(|s, w, cx| {
        s.type_raw(
            "{\"bindings\": [{\"context\": \"Global\", \"bindings\": {\"ctrl+q\": \"app:exit\"}}]}",
            w,
            cx,
        )
    });
    ui.click("keybindings-save");
    let want = json!({"bindings": [{"context": "Global", "bindings": {"ctrl+q": "app:exit"}}]});
    assert_eq!(ui.writes(), std::slice::from_ref(&want));
    // The re-read clears the error and resets the draft.
    ui.page(|p| {
        assert_eq!(p.error, None);
        assert!(!p.dirty && p.show_raw);
        assert_eq!(p.total(), 1);
    });
    let raw = ui.cx.read(|cx| ui.screen.read(cx).raw_text(cx));
    assert_eq!(raw, Some(claudius_core::js_string::stringify_pretty(&want)));
    // Back to the form: the re-read's one row.
    ui.click("keybindings-toggle-raw");
    assert!(ui.drawn("keybinding-row-0"));
    assert!(!ui.drawn("keybinding-row-1"));
    assert_eq!(ui.input(0, Field::Key).as_deref(), Some("ctrl+q"));
}

#[test]
fn the_chat_link_navigates_home() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    ui.click("keybindings-chat-link");
    assert_eq!(
        *ui.events.lock().unwrap(),
        [KeybindingsEvent::Navigate("/".into())]
    );
}

#[test]
fn leaving_unmounts_and_another_workspace_remounts() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    let mut ui = open(&mut app, data);
    ui.type_into(0, Field::Key, "ctrl+t");
    // The same workspace again: nothing changes.
    ui.screen(|s, _, cx| s.sync(Some(WS.into()), ThemeName::Dark, cx));
    assert_eq!(ui.reads(), 1);
    ui.page(|p| assert!(p.dirty));
    // Another one: a new page and read.
    ui.screen(|s, _, cx| s.sync(Some("ws-2".into()), ThemeName::Dark, cx));
    assert_eq!(ui.reads(), 2);
    ui.page(|p| {
        assert!(!p.dirty);
        assert_eq!(p.text(0, Field::Key), "ctrl+s");
    });
    assert_eq!(ui.input(0, Field::Key).as_deref(), Some("ctrl+s"));
    // The first one is back with its text, over a new read (GF375).
    ui.screen(|s, _, cx| s.sync(Some(WS.into()), ThemeName::Dark, cx));
    assert_eq!(ui.reads(), 3);
    assert_eq!(ui.input(0, Field::Key).as_deref(), Some("ctrl+t"));
    ui.page(|p| assert!(p.dirty && p.can_save() && !p.changed));
    // Off the route: unmounted; a read held over the unmount is dropped.
    ui.data.hold(Gate::Read);
    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    let screen = ui.screen.clone();
    assert!(ui.cx.read(|cx| screen.read(cx).page().is_none()));
    assert!(!ui.drawn("keybindings-header"));
    ui.screen(|s, _, cx| s.sync(Some(WS.into()), ThemeName::Dark, cx));
    ui.screen(|s, _, cx| s.sync(None, ThemeName::Dark, cx));
    ui.data.release(Gate::Read);
    ui.settle();
    assert!(ui.cx.read(|cx| screen.read(cx).page().is_none()));
}

#[test]
fn a_reply_of_an_earlier_mount_is_dropped() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    let mut ui = open(&mut app, data);
    ui.data.hold(Gate::Write);
    ui.click("keybindings-add");
    ui.type_into(5, Field::Command, "chat:newline");
    ui.click("keybindings-save");
    ui.page(|p| assert!(p.saving));
    // Another workspace remounts the page while the save is out.
    ui.screen(|s, _, cx| s.sync(Some("ws-2".into()), ThemeName::Dark, cx));
    assert_eq!(ui.reads(), 2);
    ui.data.release(Gate::Write);
    ui.settle();
    // The old save's answer neither re-reads nor reaches the new page.
    assert_eq!(ui.reads(), 2);
    ui.page(|p| {
        assert!(!p.saving && !p.dirty && !p.loading);
        assert_eq!(p.total(), 5);
    });
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: a row's fields are the TS's `px-2 py-1.5 font-mono text-xs`
/// boxes (page.tsx:169-185): 30 px, the text 9 px in on a 16 px line 7 px
/// down; not gpui-component's 32 px input on a 20 px line spilling out of
/// its frame.
#[test]
fn a_row_s_fields_are_the_ts_s_boxes() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    for sel in [
        "keybinding-context-1",
        "keybinding-key-1",
        "keybinding-command-1",
    ] {
        ui.assert_text_box(sel, 30., 9., 7., 16.);
    }
}

/// GF586: `grid-cols-1 sm:grid-cols-[...]`: under 640 px the fields stack,
/// each as wide as the card.
#[test]
fn a_row_s_fields_stack_below_640_px() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    for (w, stacked) in [(640., false), (556., true)] {
        ui.cx.simulate_resize(size(px(w), px(1400.)));
        ui.settle();
        let key = ui.cx.debug_bounds("keybinding-key-0").unwrap();
        let command = ui.cx.debug_bounds("keybinding-command-0").unwrap();
        assert_eq!(command.top() >= key.bottom(), stacked, "{w}");
        if stacked {
            assert!(command.size.width > px(400.), "{command:?}");
            assert_eq!(command.size.width, key.size.width);
            assert_eq!(command.size.height, px(30.));
        }
    }
}
