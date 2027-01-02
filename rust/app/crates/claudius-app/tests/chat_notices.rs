//! CC 2.1.354's two chat notices (`OpenElsewhereNotice`,
//! `MemoryIndexLimitNotice`), headless: the strips as headless Chromium
//! lays the TS's markup out (`rust/scripts/chat-notices-chromium.test.mjs`,
//! the numbers below), the open-elsewhere notice over the session it was
//! reported for, and the memory notice over the shell's chat (its check,
//! where it mounts, "Open Memory" and the ×).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_app::chat_notices::{memory_el, memory_problem_url, open_elsewhere_el};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, SessionCall};
use claudius_core::peer_source::{OpenElsewhereInfo, open_elsewhere_notice, open_elsewhere_title};
use claudius_gpui_theme::{ThemeName, fonts};
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyElement, Bounds, Context, Entity, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// open-elsewhere.ts's sentence for a named `cli` session (the Chromium
/// page's).
fn elsewhere() -> OpenElsewhereInfo {
    OpenElsewhereInfo {
        pid: 48213,
        name: Some("billing webhook refactor".into()),
        entrypoint: Some("cli".into()),
    }
}

const MEMORY: &str = "MEMORY.md is 240 lines \u{2014} only the first 200 load. Move detail into topic files and keep MEMORY.md a short index.";

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

/// A strip in a `width` px chat column, on the app's face.
struct Strip {
    width: f32,
    make: fn() -> AnyElement,
}

impl Render for Strip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .font_family(fonts::SANS)
            .child(div().w(px(self.width)).child((self.make)()))
    }
}

fn open_elsewhere() -> AnyElement {
    open_elsewhere_el(Some(&elsewhere()), ThemeName::Dark, |_, _, _| {}).expect("the notice")
}

fn memory() -> AnyElement {
    memory_el(MEMORY, ThemeName::Dark, |_, _, _| {}, |_, _, _| {})
}

/// Each part's box from the strip's top-left: `[x, y, w, h]`.
fn lay(
    width: f32,
    make: fn() -> AnyElement,
    row: &'static str,
    parts: [&'static str; 3],
) -> (Bounds<Pixels>, Vec<Option<[f32; 4]>>) {
    let mut app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let (_, cx) = app.add_window_view(|_, _| Strip { width, make });
    cx.simulate_resize(size(px(1600.), px(900.)));
    settle(cx);
    let r = cx.debug_bounds(row).expect("the strip");
    let rel = |b: Bounds<Pixels>| {
        [
            f32::from(b.origin.x - r.origin.x),
            f32::from(b.origin.y - r.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height),
        ]
    };
    let parts = parts.iter().map(|p| cx.debug_bounds(p).map(rel)).collect();
    (r, parts)
}

fn near(got: [f32; 4], want: [f32; 4], tol: f32, what: &str) {
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() <= tol, "{what}: {got:?}, Chromium {want:?}");
    }
}

#[test]
fn the_open_elsewhere_strip_is_chromium_s() {
    let parts = [
        "open-elsewhere-text",
        "open-elsewhere-dismiss",
        "open-elsewhere-notice",
    ];
    // One line in a 1440 px chat.
    let (row, p) = lay(1440., open_elsewhere, "open-elsewhere-notice", parts);
    assert_eq!(f32::from(row.size.width), 1440.);
    assert_eq!(f32::from(row.size.height), 31.);
    let text = p[0].expect("the sentence");
    near(text, [38., 6.75, 869.15625, 16.5], 1., "the sentence");
    near(p[1].expect("the x"), [1406., 6., 18., 18.], 0., "the x");
    // Two 16.5 px lines in an 880 px one; the x centred beside them.
    let (row, p) = lay(880., open_elsewhere, "open-elsewhere-notice", parts);
    assert_eq!(f32::from(row.size.width), 880.);
    assert_eq!(f32::from(row.size.height), 46.);
    near(
        p[0].expect("the sentence"),
        [38., 6., 800., 33.],
        0.,
        "the sentence",
    );
    near(p[1].expect("the x"), [846., 13.5, 18., 18.], 0., "the x");
}

#[test]
fn the_memory_strip_is_chromium_s() {
    let parts = [
        "memory-index-limit-text",
        "memory-index-limit-open",
        "memory-index-limit-dismiss",
    ];
    for (width, open, x) in [(1440., 1315.5625, 1406.), (880., 755.5625, 846.)] {
        let (row, p) = lay(width, memory, "memory-index-limit-notice", parts);
        assert_eq!(f32::from(row.size.width), width);
        // The 21 px "Open Memory" (a 15 px line, 2 px of padding and the
        // border) sets the strip's height.
        assert_eq!(f32::from(row.size.height), 34., "at {width} px");
        near(
            p[0].expect("the text"),
            [38., 8.25, 655.0781, 16.5],
            1.,
            "the text",
        );
        near(
            p[1].expect("Open Memory"),
            [open, 6., 82.4375, 21.],
            1.,
            "Open Memory",
        );
        near(p[2].expect("the x"), [x, 7.5, 18., 18.], 0., "the x");
    }
}

// ---------------------------------------------------------------------------
// The memory notice over the shell's chat.

/// The fixture composer, whose doctor answers `kind=memory` with
/// `reason`'s problem.
struct Doctor {
    inner: Arc<FixtureComposer>,
    reason: Mutex<Option<String>>,
    asked: Mutex<Vec<String>>,
}

impl ComposerTarget for Doctor {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, f)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.inner.call(session_id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        if !req.url.starts_with("/api/doctor/files?") {
            return self.inner.fetch(req);
        }
        self.asked.lock().unwrap().push(req.url.clone());
        let problems: Vec<Value> = self
            .reason
            .lock()
            .unwrap()
            .iter()
            .map(|r| json!({ "kind": "memory", "reason": r, "projectRoot": "/demo" }))
            .collect();
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(FetchOutcome::Response {
            status: 200,
            body: json!({ "problems": problems }).to_string(),
        });
        rx
    }
}

/// The fixture's sessions with their `sessionId` (the live chat's state has
/// it once the session is attached; the fixture's has none), and the
/// resume's `openElsewhere` when one is set, with the session it was found
/// for (the read one's when `None`).
struct Attached {
    inner: Arc<FixtureTranscripts>,
    attached: bool,
    elsewhere: Option<(OpenElsewhereInfo, Option<&'static str>)>,
}

impl TranscriptSource for Attached {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, &mut |base| {
            let mut s = base.clone();
            s.session_id = self.attached.then(|| session_id.to_owned());
            s.open_elsewhere = self.elsewhere.as_ref().map(|(info, found_for)| {
                (found_for.unwrap_or(session_id).to_owned(), info.clone())
            });
            f(&s);
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

fn open_shell<'a>(
    app: &'a mut TestAppContext,
    reason: Option<&str>,
    attached: bool,
) -> (Entity<Shell>, Arc<Doctor>, &'a mut VisualTestContext) {
    open_shell_with(app, reason, attached, None)
}

fn open_shell_with<'a>(
    app: &'a mut TestAppContext,
    reason: Option<&str>,
    attached: bool,
    elsewhere: Option<(OpenElsewhereInfo, Option<&'static str>)>,
) -> (Entity<Shell>, Arc<Doctor>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let src = FixtureTranscripts::builtin();
    let target = Arc::new(Doctor {
        inner: FixtureComposer::builtin(src.clone(), None),
        reason: Mutex::new(reason.map(str::to_owned)),
        asked: Mutex::new(Vec::new()),
    });
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = Arc::new(Attached {
        inner: src,
        attached,
        elsewhere,
    });
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    let t: Arc<dyn ComposerTarget> = target.clone();
    shell.update(cx, |s, cx| s.set_composer_target(t, cx));
    settle(cx);
    (shell, target, cx)
}

fn workspace(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()
    })
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

#[test]
fn the_memory_notice_shows_the_workspace_s_problem_over_the_chat() {
    let mut app = app();
    let (shell, doctor, cx) = open_shell(&mut app, Some(MEMORY), true);
    let ws = workspace(&shell, cx);
    assert_eq!(
        doctor.asked.lock().unwrap().as_slice(),
        [memory_problem_url(&ws)],
        "one check for the workspace and its session"
    );
    let notice = cx
        .debug_bounds("memory-index-limit-notice")
        .expect("the notice over the chat");
    // Across the chat column, above the conversation's composer.
    let composer = cx
        .debug_bounds("composer-textarea")
        .or_else(|| cx.debug_bounds("composer"));
    if let Some(c) = composer {
        assert!(notice.bottom() <= c.top(), "{notice:?} above {c:?}");
    }
    // Redrawing doesn't ask again.
    settle(cx);
    assert_eq!(doctor.asked.lock().unwrap().len(), 1);

    click(cx, "memory-index-limit-open");
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert_eq!(
        route,
        Route::Workspace {
            id: ws,
            page: WorkspacePage::Memory
        }
    );
}

#[test]
fn the_memory_notice_s_x_hides_it_and_no_problem_shows_nothing() {
    let mut app = app();
    let (_, _, cx) = open_shell(&mut app, Some(MEMORY), true);
    assert!(cx.debug_bounds("memory-index-limit-notice").is_some());
    click(cx, "memory-index-limit-dismiss");
    assert!(cx.debug_bounds("memory-index-limit-notice").is_none());

    let mut app = self::app();
    let (_, doctor, cx) = open_shell(&mut app, None, true);
    assert_eq!(doctor.asked.lock().unwrap().len(), 1);
    assert!(cx.debug_bounds("memory-index-limit-notice").is_none());
}

/// GF222: the dismissal lasts until the page loads anew, as another
/// workspace's does.
#[test]
fn a_dismissed_memory_notice_is_back_after_another_workspace() {
    let mut app = app();
    let (shell, _, cx) = open_shell(&mut app, Some(MEMORY), true);
    let here = workspace(&shell, cx);
    let go = |cx: &mut VisualTestContext, to: Route| {
        shell.update(cx, |s, cx| s.navigate(to, cx));
        settle(cx);
    };
    click(cx, "memory-index-limit-dismiss");
    go(cx, Route::page(&here, WorkspacePage::Memory));
    go(cx, Route::chat(&here));
    assert!(cx.debug_bounds("memory-index-limit-notice").is_none());
    go(cx, Route::chat("wks_7b41e05c92aa"));
    go(cx, Route::chat(&here));
    assert!(cx.debug_bounds("memory-index-limit-notice").is_some());
}

#[test]
fn the_memory_check_waits_for_a_session() {
    // `workspaceId && sessionId ? ... : null`: no session, no check.
    let mut app = app();
    let (_, doctor, cx) = open_shell(&mut app, Some(MEMORY), false);
    assert!(doctor.asked.lock().unwrap().is_empty());
    assert!(cx.debug_bounds("memory-index-limit-notice").is_none());
}

/// `{openElsewhereNotice && <OpenElsewhereNotice …/>}` (ChatSurface.tsx:3615):
/// over the session the resume found open elsewhere, above the memory
/// notice, with open-elsewhere.ts's sentence and the pid in the tooltip;
/// not over another session.
#[test]
fn the_open_elsewhere_notice_shows_over_its_own_session_above_the_memory_notice() {
    claudius_a11y::probe::enable();
    let mut app = app();
    let (_, _, cx) = open_shell_with(&mut app, Some(MEMORY), true, Some((elsewhere(), None)));
    let notice = cx
        .debug_bounds("open-elsewhere-notice")
        .expect("the notice over the chat");
    let memory = cx
        .debug_bounds("memory-index-limit-notice")
        .expect("the memory notice");
    assert_eq!(notice.left(), memory.left());
    assert_eq!(notice.size.width, memory.size.width);
    assert_eq!(notice.bottom(), memory.top(), "stacked, this one first");
    let text = cx.update(|window, _| {
        claudius_a11y::probe::find(window, "open-elsewhere-notice")
            .and_then(|n| n.value().map(str::to_owned))
    });
    assert_eq!(text, Some(open_elsewhere_notice(&elsewhere())));
    assert_eq!(open_elsewhere_title(&elsewhere()), "Open in process 48213");

    // Found for a session that isn't the shown one: no notice.
    let mut app = self::app();
    let (_, _, cx) = open_shell_with(
        &mut app,
        None,
        true,
        Some((elsewhere(), Some("another-session"))),
    );
    assert!(cx.debug_bounds("open-elsewhere-notice").is_none());
}
