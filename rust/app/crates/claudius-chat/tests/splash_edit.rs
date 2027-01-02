//! The splash's edit mode (T07b2d1) in a headless GPUI window:
//! `SplashScreen.tsx`'s "Edit dashboard" pencil and its editor (the name
//! field, a field and a trash button per chip, "Add suggestion", Save /
//! Cancel / "Reset to defaults" and the count), laid out where Chromium
//! lays SplashScreen's markup out, named as VoiceOver reads them, and
//! saving through `PUT` / `DELETE /api/splash-examples` as
//! `useSplashExamples` does. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Field, Snapshot};
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::splash::{self, FALLBACK_EXAMPLES, SPLASH_EXAMPLES_URL, SplashSave};
use claudius_chat::view::RowAction;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage};
use claudius_gpui_theme::{ThemeName, fonts};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Pixels, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;

const NOW: f64 = DEMO_START_MS;

/// The four built-in chips, customized (so Reset shows) and named Ada by
/// the account: what the route answers for a workspace that saved them.
const CUSTOMIZED: &str = r#"{"examples":["Check for security vulnerabilities in the latest git commit","Improve test coverage","Find TODO comments in the codebase","Find performance bottlenecks and suggest fixes"],"customized":true,"defaults":["Check for security vulnerabilities in the latest git commit","Improve test coverage","Find TODO comments in the codebase","Find performance bottlenecks and suggest fixes"],"limits":{"maxLen":240,"maxCount":12,"nameMaxLen":60},"displayName":{"override":null,"fallback":"Ada"}}"#;

/// An empty session whose splash `GET` the test answers at once (or not
/// at all), and whose Save / Reset requests it holds until answered.
#[derive(Default)]
struct Source {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    /// The `GET`'s answer; `None`: no server (the built-in chips).
    get: Mutex<Option<String>>,
    /// What each Save / Reset would send, in order.
    sent: Mutex<Vec<FetchRequest>>,
    held: Mutex<VecDeque<oneshot::Sender<FetchOutcome>>>,
    /// Save and Reset fail at once, as with no server.
    offline: Mutex<bool>,
}

impl Source {
    fn with_get(body: &str) -> Arc<Source> {
        let s = Source::default();
        *s.get.lock().unwrap() = Some(body.into());
        Arc::new(s)
    }

    fn answer(&self, outcome: FetchOutcome) {
        let tx = self.held.lock().unwrap().pop_front().expect("a request");
        let _ = tx.send(outcome);
    }

    fn sent(&self) -> Vec<FetchRequest> {
        self.sent.lock().unwrap().clone()
    }

    fn hold(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        if *self.offline.lock().unwrap() {
            return None;
        }
        self.sent.lock().unwrap().push(req);
        let (tx, rx) = oneshot::channel();
        self.held.lock().unwrap().push_back(tx);
        Some(rx)
    }

    fn fill(&self) {
        *self.state.lock().unwrap() = Some({
            let mut s = ChatState::new("tab");
            s.messages = vec![Arc::new(DisplayMessage::new(
                "u1",
                claudius_client::Role::User,
                vec![DisplayBlock::text("hello")],
            ))];
            s
        });
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "tab".into(),
            });
        }
    }
}

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        match &*self.state.lock().unwrap() {
            Some(s) => {
                f(s);
                true
            }
            None => false,
        }
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn splash_examples(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        let body = self.get.lock().unwrap().clone()?;
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(FetchOutcome::Response { status: 200, body });
        Some(rx)
    }

    fn splash_save(&self, save: &SplashSave) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.hold(splash::save_request(save))
    }

    fn splash_reset(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.hold(splash::reset_request())
    }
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
    probe::enable();
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// The view under the app's root text style (`ui.rs`: Geist).
struct Host {
    view: Entity<TranscriptView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .font_family(fonts::SANS)
            .child(self.view.clone())
    }
}

fn open(
    app: &mut TestAppContext,
    src: Arc<dyn TranscriptSource>,
    w: f32,
    h: f32,
) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let (host, cx) = app.add_window_view(|_, cx| {
        let view = cx.new(|cx| {
            let mut v = TranscriptView::new(src, "tab", ThemeName::Dark, cx);
            v.set_now(NOW, cx);
            v
        });
        Host { view }
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    let view = cx.update(|_, cx| host.read(cx).view.clone());
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn sel(prefix: &str, i: usize) -> &'static str {
    format!("{prefix}-{i}").leak()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

/// Tab and Shift-Tab (the app binds them to GPUI's focus moves).
fn tab(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
}

fn back_tab(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus_prev(cx));
    settle(cx);
}

/// The drawn nodes with role `role` and name `name`.
fn named(cx: &mut VisualTestContext, role: Role, name: &str) -> Vec<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.in_tree() && s.role() == Some(role) && s.name() == Some(name))
            .collect()
    })
}

fn button(cx: &mut VisualTestContext, name: &str) -> Snapshot {
    let mut n = named(cx, Role::Button, name);
    assert_eq!(n.len(), 1, "one {name:?} button");
    n.pop().unwrap()
}

fn fields(cx: &mut VisualTestContext) -> Vec<Field> {
    cx.update(|window, _| probe::fields(window))
}

/// The drawn fields' (name, placeholder, value), top to bottom.
fn field_texts(cx: &mut VisualTestContext) -> Vec<(String, String, String)> {
    fields(cx)
        .iter()
        .map(|f| {
            (
                f.name().unwrap_or_default().to_owned(),
                f.placeholder().unwrap_or_default().to_owned(),
                f.value().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// Which splash control has the focus ([`TranscriptView::splash_focused`]).
fn focused(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|window, cx| view.read(cx).splash_focused(window, cx))
}

fn f(p: Pixels) -> f32 {
    f32::from(p)
}

fn rect(b: Bounds<Pixels>) -> [f32; 4] {
    [
        f(b.origin.x),
        f(b.origin.y),
        f(b.size.width),
        f(b.size.height),
    ]
}

/// `got` within a pixel of `want`, each number: GPUI lays a text box out
/// a whole pixel wide (rounded up, so "Your name" is 68 px where Chromium
/// has 67.453) and snaps the block's centering to the half pixel (122.5
/// for 122.75).
fn near(got: Bounds<Pixels>, want: [f32; 4], what: &str) {
    let g = rect(got);
    for k in 0..4 {
        assert!((g[k] - want[k]).abs() <= 1., "{what}: {g:?} vs {want:?}");
    }
}

fn ok(body: &str) -> FetchOutcome {
    FetchOutcome::Response {
        status: 200,
        body: body.into(),
    }
}

fn draft(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
) -> Option<(Vec<String>, String)> {
    cx.update(|_, cx| {
        view.read(cx)
            .splash_draft()
            .map(|d| (d.examples.clone(), d.name.clone()))
    })
}

fn type_into(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    row: Option<usize>,
    text: &str,
) {
    view.update_in(cx, |v, window, cx| v.splash_type(row, text, window, cx));
    settle(cx);
}

#[test]
fn the_pencil_is_named_titled_and_opens_the_editor() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src, 900., 700.);
    // `aria-label` and `title`: the title also describes it.
    let pencil = button(cx, "Edit dashboard");
    assert!(pencil.focusable() && pencil.clickable());
    assert_eq!(pencil.description(), Some("Edit dashboard"));
    let at = bounds(cx, "splash-edit");
    cx.simulate_mouse_move(at.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(cx, "tooltip: Edit dashboard"));
    // No editor until it's pressed.
    assert!(draft(&view, cx).is_none());
    assert!(fields(cx).is_empty());
    click(cx, "splash-edit");
    assert!(!drawn(cx, "splash-edit"));
    assert!(drawn(cx, "splash-name-row"));
    assert_eq!(
        draft(&view, cx),
        Some((
            FALLBACK_EXAMPLES.iter().map(|s| (*s).to_owned()).collect(),
            String::new()
        ))
    );
    // The chips' buttons are fields now.
    assert!(named(cx, Role::Button, FALLBACK_EXAMPLES[0]).is_empty());
}

#[test]
fn the_editor_is_named_as_the_ts() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, src, 900., 700.);
    click(cx, "splash-edit");
    // `<label htmlFor>` names the name field; its placeholder is the
    // fallback name, else "First name". A row's field is named by its
    // placeholder ("Suggestion N"), as Chromium names an unlabelled one.
    let mut want = vec![(
        "Your name".to_owned(),
        "First name".to_owned(),
        String::new(),
    )];
    for (i, chip) in FALLBACK_EXAMPLES.iter().enumerate() {
        let p = format!("Suggestion {}", i + 1);
        want.push((p.clone(), p, (*chip).to_owned()));
    }
    // Top to bottom, then left to right: two columns.
    let got = field_texts(cx);
    assert_eq!(got.len(), 5);
    assert_eq!(got[0], want[0]);
    let mut rows = got[1..].to_vec();
    rows.sort();
    let mut want_rows = want[1..].to_vec();
    want_rows.sort();
    assert_eq!(rows, want_rows);
    for f in fields(cx) {
        assert_eq!(f.role(), Some(Role::TextInput));
    }
    // Each trash button is named by its `title`.
    assert_eq!(named(cx, Role::Button, "Remove suggestion").len(), 4);
    let add = button(cx, "Add suggestion");
    assert!(add.focusable() && add.clickable());
    button(cx, "Save");
    button(cx, "Cancel");
    // Not customized and no name: no Reset.
    assert!(named(cx, Role::Button, "Reset to defaults").is_empty());
    assert!(!drawn(cx, "splash-reset"));
    assert!(drawn(cx, "splash-count"));
}

#[test]
fn reset_shows_when_customized_or_named_and_says_what_it_does() {
    let mut app = app();
    let src = Source::with_get(CUSTOMIZED);
    let (_, cx) = open(&mut app, src, 900., 700.);
    click(cx, "splash-edit");
    let reset = button(cx, "Reset to defaults");
    assert_eq!(
        reset.description(),
        Some("Restore the built-in suggestions and clear your name override")
    );
    // The account's name is the name field's placeholder.
    assert_eq!(field_texts(cx)[0].1, "Ada");
    let at = bounds(cx, "splash-reset");
    cx.simulate_mouse_move(at.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(
        cx,
        "tooltip: Restore the built-in suggestions and clear your name override"
    ));
}

#[test]
fn the_editor_is_laid_out_as_the_ts() {
    let mut app = app();
    let src = Source::with_get(CUSTOMIZED);
    let (_, cx) = open(&mut app, src, 800., 700.);
    click(cx, "splash-edit");
    // Chromium, SplashScreen's edit-mode markup in an 800 x 700 column
    // (Tailwind v4 + preflight, Geist, headless; four rows, Reset shown).
    let checks: [(&'static str, [f32; 4]); 17] = [
        ("splash-mark", [352., 122.75, 96., 120.]),
        ("splash-name-row", [176., 318.75, 448., 46.]),
        ("splash-name-label", [189., 331.75, 67.453, 20.]),
        ("splash-name-field", [264.453, 327.75, 346.547, 28.]),
        ("splash-examples", [32., 376.75, 736., 162.]),
        ("splash-row-0", [32., 376.75, 362., 46.]),
        ("splash-row-1", [406., 376.75, 362., 46.]),
        ("splash-row-2", [32., 434.75, 362., 46.]),
        ("splash-row-3", [406., 434.75, 362., 46.]),
        ("splash-input-0", [45., 383.75, 310., 32.]),
        ("splash-remove-0", [359., 388.75, 22., 22.]),
        ("splash-add", [32., 492.75, 362., 46.]),
        ("splash-toolbar", [250.875, 550.75, 298.25, 26.5]),
        ("splash-save", [250.875, 550.75, 58.734, 26.5]),
        ("splash-cancel", [317.609, 550.75, 68.922, 26.5]),
        ("splash-reset", [394.531, 550.75, 119.844, 26.5]),
        ("splash-count", [526.375, 555.75, 22.75, 16.5]),
    ];
    for (selector, want) in checks {
        near(bounds(cx, selector), want, selector);
    }
    // The box model, exactly: the name row 46 tall (`py-2` around the
    // 28 px field), the rows and "Add suggestion" 46, the toolbar's
    // buttons 26.5 (`py-1` around a 16.5 px line), the 22 px trash
    // buttons centered on their 32 px fields, `gap-3` between rows.
    let h = |cx: &mut VisualTestContext, s: &'static str| f(bounds(cx, s).size.height);
    assert_eq!(h(cx, "splash-name-row"), 46.);
    assert_eq!(h(cx, "splash-name-field"), 28.);
    assert_eq!(h(cx, "splash-input-0"), 32.);
    assert_eq!(h(cx, "splash-add"), 46.);
    for s in [
        "splash-save",
        "splash-cancel",
        "splash-reset",
        "splash-toolbar",
    ] {
        assert_eq!(h(cx, s), 26.5, "{s}");
    }
    let name = bounds(cx, "splash-name-row");
    let grid = bounds(cx, "splash-examples");
    assert_eq!(f(grid.origin.y), f(name.origin.y) + 46. + 12.);
    let bar = bounds(cx, "splash-toolbar");
    assert_eq!(f(bar.origin.y), f(grid.origin.y) + 162. + 12.);
    // The toolbar: `gap-2`, the count's `ml-1`, centered.
    let save = bounds(cx, "splash-save");
    let cancel = bounds(cx, "splash-cancel");
    let reset = bounds(cx, "splash-reset");
    let count = bounds(cx, "splash-count");
    assert_eq!(cancel.origin.x, save.origin.x + save.size.width + px(8.));
    assert_eq!(reset.origin.x, cancel.origin.x + cancel.size.width + px(8.));
    assert_eq!(count.origin.x, reset.origin.x + reset.size.width + px(12.));
    assert_eq!(f(bar.origin.x) * 2. + f(bar.size.width), 800.);
    for i in 1..4 {
        let row = bounds(cx, sel("splash-row", i));
        let input = bounds(cx, sel("splash-input", i));
        let trash = bounds(cx, sel("splash-remove", i));
        assert_eq!(f(input.origin.x), f(row.origin.x) + 13.);
        assert_eq!(f(input.origin.y), f(row.origin.y) + 7.);
        assert_eq!(f(trash.origin.x), f(input.origin.x) + 310. + 4.);
        assert_eq!(f(trash.origin.y), f(row.origin.y) + 12.);
    }
    // The fields are the drawn editors, where their boxes are: the text
    // starts after the input's `px-1`.
    let fs = fields(cx);
    let name_field = bounds(cx, "splash-name-field");
    assert_eq!(fs[0].bounds.origin.x, name_field.origin.x + px(4.));
    assert_eq!(fs[0].bounds.origin.y, name_field.origin.y + px(4.));
    assert_eq!(f(fs[0].bounds.size.height), 20.);
}

#[test]
fn a_narrow_editor_stacks_its_rows_under_a_448_px_name_row() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (_, cx) = open(&mut app, src, 600., 800.);
    click(cx, "splash-edit");
    let name = bounds(cx, "splash-name-row");
    assert_eq!((f(name.origin.x), f(name.size.width)), (76., 448.));
    let grid = bounds(cx, "splash-examples");
    let mut cells: Vec<_> = (0..4).map(|i| bounds(cx, sel("splash-row", i))).collect();
    cells.push(bounds(cx, "splash-add"));
    for (i, c) in cells.iter().enumerate() {
        assert_eq!(c.origin.x, grid.origin.x, "{i}");
        assert_eq!(f(c.size.width), 536., "{i}");
        assert_eq!(f(c.size.height), 46., "{i}");
        if i > 0 {
            assert_eq!(f(c.origin.y), f(cells[i - 1].origin.y) + 46. + 12.);
        }
    }
}

#[test]
fn save_sends_the_trimmed_draft_and_closes_once_it_lands() {
    let mut app = app();
    let src = Source::with_get(CUSTOMIZED);
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    type_into(&view, cx, Some(1), "  Ship it\u{a0} ");
    type_into(&view, cx, Some(2), " \t ");
    type_into(&view, cx, None, " Bo ");
    assert_eq!(
        draft(&view, cx).unwrap(),
        (
            vec![
                FALLBACK_EXAMPLES[0].to_owned(),
                "  Ship it\u{a0} ".to_owned(),
                " \t ".to_owned(),
                FALLBACK_EXAMPLES[3].to_owned(),
            ],
            " Bo ".to_owned()
        )
    );
    click(cx, "splash-save");
    let sent = src.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (
            sent[0].method,
            sent[0].url.as_str(),
            sent[0].headers.as_slice()
        ),
        (
            "PUT",
            SPLASH_EXAMPLES_URL,
            &[("content-type", "application/json")][..]
        )
    );
    // `{ examples, displayName }`: blanks dropped, JS `trim`.
    assert_eq!(
        sent[0].body.as_deref(),
        Some(
            r#"{"examples":["Check for security vulnerabilities in the latest git commit","Ship it","Find performance bottlenecks and suggest fixes"],"displayName":"Bo"}"#
        )
    );
    // While it's on its way: "Saving…", the three buttons disabled and
    // pressing them does nothing.
    assert!(cx.update(|_, cx| view.read(cx).splash_saving()));
    let saving = button(cx, "Saving\u{2026}");
    assert!(saving.disabled());
    assert!(button(cx, "Cancel").disabled());
    assert!(button(cx, "Reset to defaults").disabled());
    click(cx, "splash-save");
    click(cx, "splash-cancel");
    click(cx, "splash-reset");
    assert_eq!(src.sent().len(), 1);
    assert!(draft(&view, cx).is_some(), "Cancel did nothing");
    // It lands: the editor closes over the route's answer.
    src.answer(ok(
        r#"{"examples":["Check for security vulnerabilities in the latest git commit","Ship it","Find performance bottlenecks and suggest fixes"],"customized":true,"displayName":{"override":"Bo","fallback":"Ada"}}"#,
    ));
    settle(cx);
    assert!(draft(&view, cx).is_none());
    assert!(!cx.update(|_, cx| view.read(cx).splash_saving()));
    assert!(drawn(cx, "splash-edit"));
    for label in [FALLBACK_EXAMPLES[0], "Ship it", FALLBACK_EXAMPLES[3]] {
        assert_eq!(named(cx, Role::Button, label).len(), 1, "{label}");
    }
    assert!(!drawn(cx, "splash-example-3"));
    let greeting = splash::greeting_at(Some("Bo"), NOW);
    assert_eq!(named(cx, Role::Heading, &greeting).len(), 1, "{greeting}");
    // Opened again: the saved chips and the override.
    click(cx, "splash-edit");
    assert_eq!(
        draft(&view, cx).unwrap(),
        (
            vec![
                FALLBACK_EXAMPLES[0].to_owned(),
                "Ship it".to_owned(),
                FALLBACK_EXAMPLES[3].to_owned()
            ],
            "Bo".to_owned()
        )
    );
    assert_eq!(field_texts(cx)[0].2, "Bo");
}

#[test]
fn a_failed_save_keeps_the_editor_and_its_draft() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    type_into(&view, cx, Some(0), "Mine");
    let before = draft(&view, cx);
    for outcome in [
        FetchOutcome::Response {
            status: 500,
            body: String::new(),
        },
        FetchOutcome::Failed("Failed to fetch".into()),
        ok("null"),
    ] {
        click(cx, "splash-save");
        src.answer(outcome);
        settle(cx);
        assert_eq!(draft(&view, cx), before);
        assert!(!button(cx, "Save").disabled());
        // The chips behind it are unchanged.
        assert_eq!(
            cx.update(|_, cx| view.read(cx).splash_data().examples.clone()),
            FALLBACK_EXAMPLES
        );
    }
    // No server at all: nothing is sent, and it stays open.
    *src.offline.lock().unwrap() = true;
    click(cx, "splash-save");
    assert_eq!(src.sent().len(), 3);
    assert_eq!(draft(&view, cx), before);
    assert!(!cx.update(|_, cx| view.read(cx).splash_saving()));
}

#[test]
fn reset_puts_the_defaults_in_the_open_editor() {
    let mut app = app();
    let src = Source::with_get(
        r#"{"examples":["Mine"],"customized":true,"defaults":["One","Two"],"limits":{"maxLen":240,"maxCount":12,"nameMaxLen":60},"displayName":{"override":"Bo","fallback":"Ada"}}"#,
    );
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    assert_eq!(
        draft(&view, cx).unwrap(),
        (vec!["Mine".to_owned()], "Bo".to_owned())
    );
    type_into(&view, cx, Some(0), "Edited");
    click(cx, "splash-reset");
    let sent = src.sent();
    assert_eq!(
        (
            sent[0].method,
            sent[0].url.as_str(),
            sent[0].headers.len(),
            &sent[0].body
        ),
        ("DELETE", SPLASH_EXAMPLES_URL, 0, &None)
    );
    // `saving` is shared: the Save button reads "Saving…" too.
    assert!(button(cx, "Saving\u{2026}").disabled());
    src.answer(ok(
        r#"{"examples":["One","Two"],"customized":false,"displayName":{"override":null,"fallback":"Ada"}}"#,
    ));
    settle(cx);
    // Still editing, over the defaults (`setDraft(defaults)`) and no name.
    assert_eq!(
        draft(&view, cx).unwrap(),
        (vec!["One".to_owned(), "Two".to_owned()], String::new())
    );
    let texts = field_texts(cx);
    assert_eq!(texts[0].2, "");
    assert_eq!(
        texts[1..].iter().map(|t| t.2.as_str()).collect::<Vec<_>>(),
        ["One", "Two"]
    );
    // Neither customized nor named now: Reset goes.
    assert!(!drawn(cx, "splash-reset"));
    // The chips behind the editor are the route's.
    assert_eq!(
        cx.update(|_, cx| view.read(cx).splash_data().examples.clone()),
        ["One", "Two"]
    );
    // The focus was on Reset, which went: Shift-Tab goes back to Cancel.
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("cancel"));
    // A workspace switch asks again and keeps the editor's draft.
    type_into(&view, cx, None, "Cy");
    view.update(cx, |v, cx| v.set_workspace_id(Some("w2".into()), cx));
    settle(cx);
    assert_eq!(draft(&view, cx).unwrap().1, "Cy");
}

#[test]
fn a_failed_reset_changes_nothing() {
    let mut app = app();
    let src = Source::with_get(CUSTOMIZED);
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    type_into(&view, cx, Some(0), "Kept");
    let before = draft(&view, cx);
    click(cx, "splash-reset");
    src.answer(FetchOutcome::Response {
        status: 500,
        body: String::new(),
    });
    settle(cx);
    assert_eq!(draft(&view, cx), before);
    assert!(drawn(cx, "splash-reset"));
    assert!(!button(cx, "Reset to defaults").disabled());
    // Reset lost the focus when it went disabled (T07b2d4) and doesn't get
    // it back: Shift-Tab goes on before it, to Cancel.
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("cancel"));
}

#[test]
fn cancel_drops_the_draft() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    type_into(&view, cx, Some(0), "Scratch");
    type_into(&view, cx, None, "Zed");
    click(cx, "splash-remove-3");
    click(cx, "splash-cancel");
    assert!(draft(&view, cx).is_none());
    assert!(src.sent().is_empty());
    assert_eq!(named(cx, Role::Button, FALLBACK_EXAMPLES[0]).len(), 1);
    click(cx, "splash-edit");
    assert_eq!(
        draft(&view, cx).unwrap(),
        (
            FALLBACK_EXAMPLES.iter().map(|s| (*s).to_owned()).collect(),
            String::new()
        )
    );
}

#[test]
fn rows_are_added_up_to_the_limit_and_removed_by_index() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src, 900., 1200.);
    click(cx, "splash-edit");
    let count = || "splash-count";
    assert!(drawn(cx, count()));
    // A blank row named "Suggestion 5"; the count follows the draft.
    click(cx, "splash-add");
    let texts = field_texts(cx);
    assert!(texts.contains(&("Suggestion 5".into(), "Suggestion 5".into(), String::new())));
    assert_eq!(draft(&view, cx).unwrap().0.len(), 5);
    // Up to 12: then "Add suggestion" goes.
    for _ in 5..12 {
        click(cx, "splash-add");
    }
    assert_eq!(draft(&view, cx).unwrap().0.len(), 12);
    assert!(!drawn(cx, "splash-add"));
    assert!(named(cx, Role::Button, "Add suggestion").is_empty());
    // Removing row 1 moves the rows below up a field (`key={i}`); the
    // last field goes.
    click(cx, "splash-remove-1");
    let d = draft(&view, cx).unwrap().0;
    assert_eq!(d.len(), 11);
    assert_eq!(d[0], FALLBACK_EXAMPLES[0]);
    assert_eq!(d[1], FALLBACK_EXAMPLES[2]);
    assert_eq!(d[2], FALLBACK_EXAMPLES[3]);
    assert!(!drawn(cx, "splash-row-11"));
    assert!(drawn(cx, "splash-add"));
    let texts = field_texts(cx);
    assert_eq!(texts.len(), 12);
    let second = texts.iter().find(|t| t.0 == "Suggestion 2").expect("row 2");
    assert_eq!(second.2, FALLBACK_EXAMPLES[2]);
    assert!(texts.iter().all(|t| t.0 != "Suggestion 12"));
}

#[test]
fn typing_is_cut_at_max_length() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src, 900., 700.);
    click(cx, "splash-edit");
    // The name's `maxLength` is 60, a row's 240 (UTF-16 units).
    type_into(&view, cx, None, &"n".repeat(70));
    assert_eq!(draft(&view, cx).unwrap().1, "n".repeat(60));
    assert_eq!(field_texts(cx)[0].2, "n".repeat(60));
    type_into(&view, cx, Some(0), &"\u{1F600}".repeat(130));
    assert_eq!(draft(&view, cx).unwrap().0[0], "\u{1F600}".repeat(120));
    // Typing into a full field adds nothing.
    view.update_in(cx, |v, window, cx| v.splash_type(None, "ab", window, cx));
    settle(cx);
    let name = bounds(cx, "splash-name-field");
    cx.simulate_click(name.center(), Modifiers::default());
    settle(cx);
    cx.simulate_input("xyz");
    settle(cx);
    assert_eq!(draft(&view, cx).unwrap().1, "abxyz");
    type_into(&view, cx, None, &"m".repeat(60));
    cx.simulate_input("q");
    settle(cx);
    assert_eq!(draft(&view, cx).unwrap().1, "m".repeat(60));
}

#[test]
fn the_keyboard_walks_into_the_editor_and_back() {
    let mut app = app();
    let src = Source::with_get(CUSTOMIZED);
    let (view, cx) = open(&mut app, src, 900., 700.);
    // Tab: the four chips, then the pencil.
    for _ in 0..5 {
        tab(cx);
    }
    assert_eq!(focused(&view, cx).as_deref(), Some("edit"));
    press(cx, "enter");
    assert!(draft(&view, cx).is_some());
    // React keeps the pencil's `<button>` for Save: the focus is on Save
    // (Chromium, SplashScreen.tsx: `splash-focus.test.mjs`).
    assert_eq!(focused(&view, cx).as_deref(), Some("save"));
    assert!(!drawn(cx, "splash-focus-anchor"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("cancel"));
    // Enter on Cancel closes it with the focus on it: the focus is where
    // it was, after the pencil (Save's `<button>` is the pencil's now), so
    // Shift-Tab reaches the pencil and Tab goes on past it.
    press(cx, "enter");
    assert!(draft(&view, cx).is_none());
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    assert!(drawn(cx, "splash-focus-anchor"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("edit"));
    assert!(!drawn(cx, "splash-focus-anchor"));
    // Again, then Tab from where Cancel was: past the pencil (nothing
    // follows the splash in this window, so Tab wraps to the first chip,
    // which is no splash control, and Shift-Tab back to the pencil).
    press(cx, "enter");
    assert_eq!(focused(&view, cx).as_deref(), Some("save"));
    tab(cx);
    press(cx, "enter");
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    tab(cx);
    assert_eq!(focused(&view, cx), None);
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("edit"));
    press(cx, "enter");
    assert_eq!(focused(&view, cx).as_deref(), Some("save"));
    // Shift-Tab from Save goes back into the grid: "Add suggestion", then
    // the last row's trash button.
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("remove-3"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("input-3"));
}

#[test]
fn enter_and_escape_in_a_field_do_nothing() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    click(cx, "splash-name-field");
    cx.simulate_input("Al");
    settle(cx);
    press(cx, "enter");
    press(cx, "escape");
    // No form: Enter doesn't save, Escape doesn't cancel.
    assert!(src.sent().is_empty());
    assert_eq!(draft(&view, cx).unwrap().1, "Al");
    assert!(cx.update(|_, cx| view.read(cx).row_actions().is_empty()));
}

#[test]
fn the_label_focuses_its_field_and_the_rows_show_the_focus() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src, 900., 700.);
    click(cx, "splash-edit");
    click(cx, "splash-name-label");
    assert_eq!(focused(&view, cx).as_deref(), Some("name"));
    cx.simulate_input("Jo");
    settle(cx);
    assert_eq!(field_texts(cx)[0].2, "Jo");
    // Tab: from the name field to the first row's field, then its trash.
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("input-0"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("remove-0"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("input-1"));
}

#[test]
fn removing_the_focused_last_row_leaves_the_focus_at_the_grids_end() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src, 900., 700.);
    click(cx, "splash-edit");
    // The press focuses the last row's trash, which goes with its row.
    click(cx, sel("splash-remove", 3));
    assert_eq!(draft(&view, cx).unwrap().0.len(), 3);
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    assert!(drawn(cx, "splash-focus-anchor"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("remove-2"));
    // A trash above the last keeps its focus: its row takes the next value.
    click(cx, sel("splash-remove", 0));
    assert_eq!(focused(&view, cx).as_deref(), Some("remove-0"));
    assert!(!drawn(cx, "splash-focus-anchor"));
    assert_eq!(draft(&view, cx).unwrap().0[0], FALLBACK_EXAMPLES[1]);
    // "Add suggestion" pressed up to the limit goes with the focus on it.
    for _ in 2..11 {
        click(cx, "splash-add");
    }
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    click(cx, "splash-add");
    assert!(!drawn(cx, "splash-add"));
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("save"));
}

#[test]
fn a_save_that_lands_after_the_splash_went_is_dropped() {
    let mut app = app();
    let src = Arc::new(Source::default());
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    click(cx, "splash-save");
    src.fill();
    settle(cx);
    assert!(!drawn(cx, "splash"));
    src.answer(ok(
        r#"{"examples":["late"],"customized":true,"displayName":{"override":null,"fallback":null}}"#,
    ));
    settle(cx);
    assert!(cx.update(|_, cx| view.read(cx).splash_draft().is_none()));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).splash_data().examples.clone()),
        FALLBACK_EXAMPLES
    );
    assert!(cx.update(|_, cx| {
        !view
            .read(cx)
            .row_actions()
            .contains(&RowAction::RunCommand("late".into()))
    }));
}

#[test]
fn the_fixture_saves_and_resets_from_memory() {
    let mut app = app();
    let src = Arc::new(FixtureTranscripts::new());
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    click(cx, "splash-edit");
    type_into(&view, cx, Some(0), "From memory");
    type_into(&view, cx, None, "Ada");
    click(cx, "splash-save");
    assert!(draft(&view, cx).is_none());
    assert_eq!(named(cx, Role::Button, "From memory").len(), 1);
    // The memory outlives the splash: another view over it reads it.
    let (_, cx2) = open(&mut app, src.clone(), 900., 700.);
    assert_eq!(named(cx2, Role::Button, "From memory").len(), 1);
    click(cx2, "splash-edit");
    button(cx2, "Reset to defaults");
    click(cx2, "splash-reset");
    assert!(!drawn(cx2, "splash-reset"));
    click(cx2, "splash-save");
    for chip in FALLBACK_EXAMPLES {
        assert_eq!(named(cx2, Role::Button, chip).len(), 1, "{chip}");
    }
}

/// Save, Cancel and Reset as their `<button disabled>`: marked disabled,
/// neither focusable nor clickable, no node VoiceOver can focus.
fn assert_disabled(cx: &mut VisualTestContext, name: &str) {
    let b = button(cx, name);
    assert!(b.disabled(), "{name} is disabled");
    assert!(!b.focusable() && !b.clickable(), "{name} is out of reach");
}

fn assert_enabled(cx: &mut VisualTestContext, name: &str) {
    let b = button(cx, name);
    assert!(!b.disabled(), "{name} is enabled");
    assert!(b.focusable() && b.clickable(), "{name} is in reach");
}

/// Opens the editor over customized chips (so Reset shows) and walks the
/// keyboard to `control` from the pencil.
fn keyboard_to<'a>(
    app: &'a mut TestAppContext,
    control: &str,
) -> (
    Arc<Source>,
    Entity<TranscriptView>,
    &'a mut VisualTestContext,
) {
    let src = Source::with_get(CUSTOMIZED);
    let (view, cx) = open(app, src.clone(), 900., 700.);
    for _ in 0..5 {
        tab(cx);
    }
    press(cx, "enter");
    while focused(&view, cx).as_deref() != Some(control) {
        tab(cx);
    }
    (src, view, cx)
}

#[test]
fn the_buttons_a_save_disables_leave_the_tab_order() {
    let mut app = app();
    let (src, view, cx) = keyboard_to(&mut app, "save");
    press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).splash_saving()));
    assert_eq!(src.sent().len(), 1);
    // `<button disabled>` (T07b2d4): Chromium blurs the focused Save, and
    // none of the three is focusable or reached by Tab until the save is
    // back.
    for name in ["Saving\u{2026}", "Cancel", "Reset to defaults"] {
        assert_disabled(cx, name);
    }
    assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
    // Enter and Space press nothing now.
    press(cx, "enter");
    press(cx, "space");
    assert_eq!(src.sent().len(), 1);
    // Shift-Tab goes on before Save; Tab from "Add suggestion" skips the
    // three (and wraps to the name field: nothing follows the splash in
    // this window), Shift-Tab from there comes back to "Add suggestion".
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("name"));
    back_tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    // It fails: the three are back in the Tab order.
    src.answer(FetchOutcome::Response {
        status: 500,
        body: String::new(),
    });
    settle(cx);
    for name in ["Save", "Cancel", "Reset to defaults"] {
        assert_enabled(cx, name);
    }
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("save"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("cancel"));
    tab(cx);
    assert_eq!(focused(&view, cx).as_deref(), Some("reset"));
}

#[test]
fn tab_goes_on_from_where_the_disabled_save_is() {
    // Chromium over SplashScreen.tsx (`splash-focus.test.mjs`): the body
    // keeps the focus, and Tab starts from Save, after it or before it,
    // while it's disabled and once it's enabled again.
    for (outcome, step, lands) in [
        (None, "tab", Some("name")),
        (None, "shift-tab", Some("add")),
        (Some(500), "tab", Some("cancel")),
        (Some(500), "shift-tab", Some("add")),
    ] {
        let mut app = app();
        let (src, view, cx) = keyboard_to(&mut app, "save");
        press(cx, "enter");
        if let Some(status) = outcome {
            src.answer(FetchOutcome::Response {
                status,
                body: String::new(),
            });
            settle(cx);
            assert!(draft(&view, cx).is_some());
        }
        // The focus doesn't come back to an enabled Save either.
        assert_eq!(focused(&view, cx).as_deref(), Some("anchor"), "{outcome:?}");
        assert!(drawn(cx, "splash-focus-anchor"));
        if step == "tab" {
            tab(cx);
        } else {
            back_tab(cx);
        }
        assert_eq!(focused(&view, cx).as_deref(), lands, "{outcome:?} {step}");
    }
}

#[test]
fn a_save_that_lands_leaves_the_focus_after_the_pencil() {
    // Save's `<button>` is the pencil's once the editor closes, and the
    // starting point that was on it with it: Shift-Tab reaches the pencil,
    // Tab goes on past it.
    for step in ["tab", "shift-tab"] {
        let mut app = app();
        let (src, view, cx) = keyboard_to(&mut app, "save");
        press(cx, "enter");
        src.answer(ok(
            r#"{"examples":["Mine"],"customized":true,"displayName":{"override":null,"fallback":"Ada"}}"#,
        ));
        settle(cx);
        assert!(draft(&view, cx).is_none());
        assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
        if step == "tab" {
            tab(cx);
            // The first chip (Tab wraps: nothing follows the splash here).
            assert_eq!(focused(&view, cx), None);
        } else {
            back_tab(cx);
            assert_eq!(focused(&view, cx).as_deref(), Some("edit"));
        }
    }
}

#[test]
fn tab_goes_on_from_where_the_disabled_reset_is_or_was() {
    // Reset pressed from the keyboard: Chromium blurs it, Tab goes on after
    // it (past the count) and Shift-Tab before it (to Cancel once that's
    // enabled again), also once Reset went (neither customized nor named).
    let gone = r#"{"examples":["One"],"customized":false,"displayName":{"override":null,"fallback":"Ada"}}"#;
    // `None`: still on its way; `ok("")`: not JSON, so the reset failed.
    for (outcome, stays, step, lands) in [
        (None, true, "tab", "name"),
        (None, true, "shift-tab", "add"),
        (Some(ok("")), true, "tab", "name"),
        (Some(ok("")), true, "shift-tab", "cancel"),
        (Some(ok(gone)), false, "tab", "name"),
        (Some(ok(gone)), false, "shift-tab", "cancel"),
    ] {
        let mut app = app();
        let (src, view, cx) = keyboard_to(&mut app, "reset");
        press(cx, "enter");
        assert_eq!(src.sent()[0].method, "DELETE");
        assert_disabled(cx, "Reset to defaults");
        if let Some(o) = outcome {
            src.answer(o);
            settle(cx);
        }
        assert_eq!(drawn(cx, "splash-reset"), stays);
        assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
        if step == "tab" {
            tab(cx);
        } else {
            back_tab(cx);
        }
        assert_eq!(focused(&view, cx).as_deref(), Some(lands), "{stays} {step}");
    }
}

#[test]
fn a_press_on_a_disabled_button_moves_the_focus_to_where_it_is() {
    // Chromium: a mouse press on a disabled `<button>` takes the focus off
    // the field that had it, and Tab starts from the button.
    for (step, lands) in [("tab", "name"), ("shift-tab", "add")] {
        let mut app = app();
        let src = Source::with_get(CUSTOMIZED);
        let (view, cx) = open(&mut app, src.clone(), 900., 700.);
        click(cx, "splash-edit");
        click(cx, "splash-save");
        click(cx, "splash-input-1");
        assert_eq!(focused(&view, cx).as_deref(), Some("input-1"));
        click(cx, "splash-save");
        assert_eq!(focused(&view, cx).as_deref(), Some("anchor"));
        assert_eq!(src.sent().len(), 1);
        if step == "tab" {
            tab(cx);
        } else {
            back_tab(cx);
        }
        assert_eq!(focused(&view, cx).as_deref(), Some(lands), "{step}");
    }
}

/// The editor under gpui-kit's `Root` (the app's window), so the Tab key
/// goes through `Root`'s binding as in the app.
fn open_rooted(
    app: &mut TestAppContext,
    src: Arc<dyn TranscriptSource>,
) -> (Entity<TranscriptView>, VisualTestContext) {
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(gpui::WindowOptions::default(), cx, |_, cx| {
                let view = cx.new(|cx| {
                    let mut v = TranscriptView::new(src, "tab", ThemeName::Dark, cx);
                    v.set_now(NOW, cx);
                    v
                });
                cx.new(|_| Host { view })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(700.)));
    settle(&mut cx);
    let view = cx.update(|_, cx| host.read(cx).view.clone());
    (view, cx)
}

#[test]
fn a_focus_on_a_disabled_button_keeps_its_place_for_the_tab_key() {
    // T07b2d6e: Save, Cancel and Reset are `clickable_or_disabled`. While a
    // save is out they are no Tab stops, but each keeps its handle, so a
    // focus that reaches one anyway (a programmatic focus, GPUI's focus
    // transfer on a non-left press) stays in its place and the Tab key goes
    // on from there, as from Chromium's starting point; once the save is
    // back each is a stop again.
    let mut app = app();
    let src = Source::with_get(CUSTOMIZED);
    let (view, mut cx) = open_rooted(&mut app, src.clone());
    let cx = &mut cx;
    let keys = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        settle(cx);
    };
    let handle =
        |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx)).expect("a focus");
    // (The Tab key needs a focus under `Root`: none yet.)
    for _ in 0..5 {
        tab(cx);
    }
    assert_eq!(focused(&view, cx).as_deref(), Some("edit"));
    press(cx, "enter");
    assert_eq!(focused(&view, cx).as_deref(), Some("save"));
    let save = handle(cx);
    keys(cx, "tab");
    assert_eq!(focused(&view, cx).as_deref(), Some("cancel"));
    let cancel = handle(cx);
    keys(cx, "tab");
    assert_eq!(focused(&view, cx).as_deref(), Some("reset"));
    let reset = handle(cx);
    keys(cx, "shift-tab shift-tab shift-tab");
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));
    let add = handle(cx);
    keys(cx, "tab");
    press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).splash_saving()));
    for name in ["Saving\u{2026}", "Cancel", "Reset to defaults"] {
        assert_disabled(cx, name);
    }
    let focus = |cx: &mut VisualTestContext, h: &gpui::FocusHandle| {
        cx.update(|window, cx| window.focus(h, cx));
        settle(cx);
    };

    // The Tab key passes the three by, both ways.
    focus(cx, &add);
    keys(cx, "tab");
    assert_eq!(focused(&view, cx).as_deref(), Some("name"));
    keys(cx, "shift-tab");
    assert_eq!(focused(&view, cx).as_deref(), Some("add"));

    // A focus on one of them keeps its place: Tab goes on after it (past
    // the other disabled ones, round to the name field), Shift-Tab before
    // it, and Enter presses nothing.
    for (h, name, after, before) in [
        (&save, "save", "name", "add"),
        (&cancel, "cancel", "name", "add"),
        (&reset, "reset", "name", "add"),
    ] {
        focus(cx, h);
        assert_eq!(focused(&view, cx).as_deref(), Some(name));
        press(cx, "enter");
        assert_eq!(src.sent().len(), 1, "{name} presses nothing");
        keys(cx, "tab");
        assert_eq!(
            focused(&view, cx).as_deref(),
            Some(after),
            "Tab from {name}"
        );
        focus(cx, h);
        keys(cx, "shift-tab");
        assert_eq!(
            focused(&view, cx).as_deref(),
            Some(before),
            "Shift-Tab from {name}"
        );
    }

    // The save fails: the three are stops again, with the handles they had.
    focus(cx, &cancel);
    src.answer(FetchOutcome::Response {
        status: 500,
        body: String::new(),
    });
    settle(cx);
    for name in ["Save", "Cancel", "Reset to defaults"] {
        assert_enabled(cx, name);
    }
    focus(cx, &add);
    for (h, name) in [(&save, "save"), (&cancel, "cancel"), (&reset, "reset")] {
        keys(cx, "tab");
        assert_eq!(focused(&view, cx).as_deref(), Some(name));
        assert_eq!(handle(cx), *h);
    }
}

/// The view between a stop before it and one after it (the page's button
/// before the splash and its composer after, as in `splash-focus.test.mjs`).
struct Between {
    view: Entity<TranscriptView>,
    before: gpui::FocusHandle,
    after: gpui::FocusHandle,
}

impl Render for Between {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let stop = |id: &'static str, h: &gpui::FocusHandle| {
            div()
                .id(id)
                .w(px(40.))
                .h(px(20.))
                .track_focus(&h.clone().tab_stop(true))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(fonts::SANS)
            .child(stop("before", &self.before))
            .child(div().flex_1().flex().child(self.view.clone()))
            .child(stop("after", &self.after))
    }
}

/// T07b2d6b: a field with the focus when a save lands goes with the editor.
/// Chromium keeps its starting point where the field was, before the chips
/// React inserts in the rows' place: Tab goes to the first chip, Shift-Tab
/// to the stop before the splash (`splash-focus.test.mjs`). Before, GPUI's
/// focus went with the field's dropped handle and the Tab key, under
/// `Root`, did nothing.
#[test]
fn a_field_that_goes_when_the_save_lands_leaves_the_focus_before_the_chips() {
    for (field, name) in [("splash-name-field", "name"), ("splash-input-1", "input-1")] {
        for back in [false, true] {
            let app = app();
            let src = Source::with_get(CUSTOMIZED);
            let (handle, between) = app
                .update(|cx| {
                    gpui_kit::open_window(gpui::WindowOptions::default(), cx, |_, cx| {
                        let view = cx.new(|cx| {
                            let mut v =
                                TranscriptView::new(src.clone(), "tab", ThemeName::Dark, cx);
                            v.set_now(NOW, cx);
                            v
                        });
                        cx.new(|cx| Between {
                            view,
                            before: cx.focus_handle(),
                            after: cx.focus_handle(),
                        })
                    })
                })
                .unwrap();
            let mut cx = VisualTestContext::from_window(handle, &app);
            let cx = &mut cx;
            cx.simulate_resize(size(px(900.), px(700.)));
            settle(cx);
            let (view, before) = cx.update(|_, cx| {
                (
                    between.read(cx).view.clone(),
                    between.read(cx).before.clone(),
                )
            });
            click(cx, "splash-edit");
            assert_eq!(focused(&view, cx).as_deref(), Some("save"));
            press(cx, "enter");
            assert!(cx.update(|_, cx| view.read(cx).splash_saving()));
            click(cx, field);
            assert_eq!(focused(&view, cx).as_deref(), Some(name));
            src.answer(ok(
                r#"{"examples":["Mine"],"customized":true,"displayName":{"override":null,"fallback":"Ada"}}"#,
            ));
            settle(cx);
            assert!(draft(&view, cx).is_none());
            cx.simulate_keystrokes(if back { "shift-tab" } else { "tab" });
            settle(cx);
            let got = cx.update(|window, cx| window.focused(cx));
            let want = if back {
                Some(before)
            } else {
                // The first chip's own handle: a middle press gives it the
                // focus without pressing it.
                let at = bounds(cx, "splash-example-0").center();
                cx.simulate_mouse_down(at, gpui::MouseButton::Middle, Modifiers::none());
                cx.simulate_mouse_up(at, gpui::MouseButton::Middle, Modifiers::none());
                settle(cx);
                cx.update(|window, cx| window.focused(cx))
            };
            assert!(want.is_some());
            assert_eq!(got, want, "{field}: back {back}");
        }
    }
}

/// GF772: half an emoji in one suggestion shows as U+FFFD and is saved as it
/// was when another one is edited.
#[test]
fn saving_one_suggestion_keeps_half_an_emoji_in_another() {
    let mut app = app();
    let src = Source::with_get(
        r#"{"examples":["cut \ud83d","two"],"customized":true,"displayName":{"override":"A\ud83d","fallback":null}}"#,
    );
    let (view, cx) = open(&mut app, src.clone(), 900., 700.);
    assert_eq!(named(cx, Role::Button, "cut \u{fffd}").len(), 1);
    click(cx, "splash-edit");
    assert!(field_texts(cx).iter().any(|f| f.2 == "cut \u{fffd}"));
    type_into(&view, cx, Some(1), "three");
    click(cx, "splash-save");
    assert_eq!(
        src.sent()[0].body.as_deref(),
        Some(r#"{"examples":["cut \ud83d","three"],"displayName":"A\ud83d"}"#)
    );
}
