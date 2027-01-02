//! U22e1: the transcript's last plain clicks as VoiceOver and the keyboard
//! meet them, through `claudius-a11y`'s probe in a headless GPUI window.
//!
//! - The lightbox is a modal Dialog named `Image preview <label>` and its X
//!   a Button named "Close" (ImageLightbox.tsx:51-53, :67), the tab stop
//!   after the lightbox's own focus.
//! - The hit panel's "Cancel" is a Button and its links Links
//!   (RateLimitHitPanel.tsx:61-86, :178-185).
//! - The rate-limit pill's links are Links and its chips Buttons, the
//!   threshold chip a Link, each with its `title` as the description
//!   (SystemPill.tsx:155, :719-745, :230).
//! - A prompt's footer: Copy, Restore files and Rewind here are Buttons
//!   named by their text, their `title` the description, tab stops in that
//!   order also while hidden; a disabled one is no tab stop
//!   (UserMessage.tsx:170-212, RewindFilesButton.tsx:112-127).
//! - The Restore files dialog is a modal Dialog whose buttons are Buttons,
//!   the tab stops after the dialog's own focus (RewindFilesButton.tsx:138-142,
//!   :205-298).
//! - The working row's tip: the command and the × are Buttons, the retry
//!   line's status page a Link (SpinnerTip.tsx:105-113, :148-166).
//!
//! Tab is `Window::focus_next` (what gpui-kit's Root binds Tab to), and a
//! key press is GPUI's own keyboard click. The probe cannot say which node
//! has the focus, so each walk presses Enter on every stop and reads what
//! it did. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Snapshot};
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{self, DEMO_START_MS};
use claudius_chat::message_actions::RewindPhase;
use claudius_chat::rate_limit::{Levers, PURCHASE_CREDITS_URL, UPGRADE_PLAN_URL, UPGRADE_TEAM_URL};
use claudius_chat::script::{self, Script, THUMB_PNG_B64};
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::tips::TipContext;
use claudius_chat::view::{PillAction, RowAction};
use claudius_client::api_retry::ApiRetryState;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::{ChatState, Prompt};
use claudius_client::{DisplayBlock, DisplayMessage};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ScrollDelta, ScrollEvent, ScrollSource,
    TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// One session's state, changed by the test, and its requests answered
/// from a queue (held until one is queued).
#[derive(Default)]
struct Source {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    replies: Mutex<VecDeque<FetchOutcome>>,
    held: Mutex<VecDeque<oneshot::Sender<FetchOutcome>>>,
    requests: Mutex<Vec<FetchRequest>>,
}

impl Source {
    fn set(&self, f: impl FnOnce(&mut ChatState)) {
        let mut s = self.state.lock().unwrap();
        f(s.get_or_insert_with(|| ChatState::new("tab")));
        drop(s);
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "tab".into(),
            });
        }
    }

    fn reply(&self, status: u16, body: &str) {
        let outcome = FetchOutcome::Response {
            status,
            body: body.into(),
        };
        match self.held.lock().unwrap().pop_front() {
            Some(tx) => {
                let _ = tx.send(outcome);
            }
            None => self.replies.lock().unwrap().push_back(outcome),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.url.clone())
            .collect()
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

    fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        self.requests.lock().unwrap().push(req);
        let (tx, rx) = oneshot::channel();
        match self.replies.lock().unwrap().pop_front() {
            Some(o) => {
                let _ = tx.send(o);
            }
            None => self.held.lock().unwrap().push_back(tx),
        }
        Some(rx)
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

/// A view over `src`, 900 px wide.
fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v.set_tip_rng(Box::new(|| 0.0));
        v
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view, cx)
}

/// A source showing `script`'s turns, with no session id unless `session`
/// (so a prompt has no Restore files, and Rewind here does nothing).
fn scripted(s: Script, session: bool) -> Arc<Source> {
    let src = Arc::new(Source::default());
    let mut state = fixture::replay("tab", &s.lines());
    state.session_id = session.then(|| "sess-1".to_owned());
    *src.state.lock().unwrap() = Some(state);
    src
}

fn user(uuid: &str, text: &str) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(
        uuid,
        claudius_client::Role::User,
        vec![DisplayBlock::text(text)],
    );
    m.created_at = Some(1_700_000_000_000.0);
    Arc::new(m)
}

fn reply(uuid: &str, text: &str) -> Arc<DisplayMessage> {
    Arc::new(DisplayMessage::new(
        uuid,
        claudius_client::Role::Assistant,
        vec![DisplayBlock::text(text)],
    ))
}

/// A session with one prompt and one reply.
fn one_turn() -> Arc<Source> {
    let src = Arc::new(Source::default());
    src.set(|s| {
        s.session_id = Some("sess-1".into());
        s.messages = vec![user("u1", "hello there"), reply("a1", "hi")];
    });
    src
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

/// Tab: the next tab stop takes the focus.
fn tab(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
}

/// A key's press and release (GPUI clicks on the release).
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

/// The drawn nodes in the tree with role `role` and name `name`.
fn all_named(cx: &mut VisualTestContext, role: Role, name: &str) -> Vec<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.in_tree() && s.role() == Some(role) && s.name() == Some(name))
            .collect()
    })
}

/// The one drawn node with role `role` and name `name`.
fn named(cx: &mut VisualTestContext, role: Role, name: &str) -> Snapshot {
    let mut found = all_named(cx, role, name);
    assert_eq!(found.len(), 1, "one {role:?} named {name:?}: {found:?}");
    found.remove(0)
}

/// The drawn element whose id is `id`.
fn by_id(cx: &mut VisualTestContext, id: &str) -> Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("{id} is drawn and probed"))
}

/// A keyboard control: in the tree, a tab stop (AccessKit's Focus action)
/// with a Click action, not disabled.
fn control(n: &Snapshot) {
    assert!(n.in_tree(), "{:?} is in the tree", n.path);
    assert!(n.focusable(), "{:?} is focusable", n.name());
    assert!(n.clickable(), "{:?} is clickable", n.name());
    assert!(!n.disabled(), "{:?} is enabled", n.name());
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

// ---- the lightbox --------------------------------------------------------

#[test]
fn the_lightbox_is_a_modal_dialog_and_tab_reaches_its_close_button() {
    let mut s = Script::new("tab", DEMO_START_MS);
    s.ready().replay_done();
    s.user_with_image("See ", THUMB_PNG_B64, " please.");
    s.text("msg_1", "Seen.");
    s.result();
    let src = scripted(s, false);
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    assert!(all_named(cx, Role::Button, "Close").is_empty());

    // The first tab stop is the thumbnail; Enter opens its lightbox, which
    // takes the focus.
    tab(cx);
    press(cx, "enter");
    assert_eq!(
        read(&view, cx, |v| v.lightbox()).as_deref(),
        Some("Image #1")
    );
    assert!(cx.update(|window, cx| view.read(cx).lightbox_focus().is_focused(window)));

    // ImageLightbox.tsx:51-53.
    let dialog = by_id(cx, "transcript-lightbox");
    assert!(dialog.in_tree());
    assert_eq!(dialog.role(), Some(Role::Dialog));
    assert_eq!(dialog.name(), Some("Image preview Image #1"));
    assert!(dialog.modal(), "aria-modal");
    // :60-70.
    let close = named(cx, Role::Button, "Close");
    control(&close);
    assert_eq!(
        close.bounds,
        cx.debug_bounds("transcript-lightbox-close"),
        "the X"
    );

    // Tab from the lightbox is the X; Enter closes it.
    tab(cx);
    assert!(
        !cx.update(|window, cx| view.read(cx).lightbox_focus().is_focused(window)),
        "the focus moved on"
    );
    press(cx, "enter");
    assert_eq!(read(&view, cx, |v| v.lightbox()), None);
    assert!(all_named(cx, Role::Button, "Close").is_empty());

    // And Space.
    click(cx, "user-thumb-button");
    assert!(read(&view, cx, |v| v.lightbox()).is_some());
    tab(cx);
    press(cx, "space");
    assert_eq!(read(&view, cx, |v| v.lightbox()), None);
}

// ---- the hit panel and the pill -----------------------------------------

/// Tabs through `stops` tab stops from the top, Enter on each, and returns
/// the pill actions that made, in order.
fn walk_pill_actions(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    stops: usize,
) -> Vec<PillAction> {
    cx.update(|window, cx| window.blur(cx));
    let before = read(view, cx, |v| v.pill_actions().len());
    for _ in 0..stops {
        tab(cx);
        press(cx, "enter");
    }
    read(view, cx, |v| v.pill_actions()[before..].to_vec())
}

/// The tab stops drawn: the nodes in the tree with a Focus action.
fn stops(cx: &mut VisualTestContext) -> Vec<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            // Exclude the outer transcript Region (focusable for U22h2's
            // Shift-F10 / VO-Shift-M context menu, not a Tab stop).
            .filter(|s| s.in_tree() && s.focusable() && s.role() != Some(Role::Region))
            .collect()
    })
}

#[test]
fn the_hit_panels_cancel_is_a_button_and_its_links_are_links() {
    let mut s = Script::new("tab", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Port the panels.");
    s.rate_limit(json!({"status": "rejected", "rateLimitType": "five_hour",
        "resetsAt": DEMO_START_MS / 1000.0 + script::LIMIT_RESET_IN}));
    s.limit_text(
        "msg_L2",
        "You've hit your session limit \u{b7} resets 11:14am (Europe/Lisbon)",
    );
    s.result();
    let src = scripted(s, false);
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 1100.);
    assert!(drawn(cx, "rate-limit-hit-panel"));
    assert!(all_named(cx, Role::Button, "Cancel").is_empty());
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_auto_continue(true, cx)));
    settle(cx);

    // RateLimitHitPanel.tsx:178-185.
    let cancel = named(cx, Role::Button, "Cancel");
    control(&cancel);
    assert_eq!(cancel.bounds, cx.debug_bounds("auto-continue-cancel"));
    // :71-86 (the panel's, and the rejected pill's above it: the same
    // `RateLimitUpgradeLinks`).
    for name in ["Upgrade your plan", "Upgrade to Team plan"] {
        let links = all_named(cx, Role::Link, name);
        assert_eq!(links.len(), 2, "{name}: the pill's and the panel's");
        links.iter().for_each(control);
    }

    // Every tab stop, in the order drawn: the prompt's Copy and Rewind
    // here, the pill's two links, then the panel's Cancel and its links.
    let n = stops(cx).len();
    assert_eq!(n, 7, "{:?}", stops(cx));
    let plan = PillAction::OpenUrl(UPGRADE_PLAN_URL.into());
    let team = PillAction::OpenUrl(UPGRADE_TEAM_URL.into());
    assert_eq!(
        walk_pill_actions(&view, cx, n),
        [
            plan.clone(),
            team.clone(),
            PillAction::CancelAutoContinue,
            plan,
            team
        ]
    );
}

#[test]
fn the_pills_links_are_links_and_its_chips_buttons_with_their_titles() {
    let at = DEMO_START_MS / 1000.0;
    let mut s = Script::new("tab", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go on.");
    s.text("msg_1", "Going.");
    // A soft warning: the chips.
    s.rate_limit(
        json!({"status": "allowed_warning", "rateLimitType": "five_hour", "utilization": 0.82,
            "resetsAt": at + 7200.0, "overageStatus": "allowed"}),
    );
    // A credits wall that overage can pass: "cost settings" and the
    // purchase link.
    s.rate_limit(
        json!({"status": "rejected", "rateLimitType": "seven_day", "resetsAt": at + 6.0 * 86400.0,
            "errorCode": "credits_required", "hasChargeableSavedPaymentMethod": true,
            "overageStatus": "allowed_warning"}),
    );
    s.result();
    let src = scripted(s, false);
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 1100.);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_levers(
                Levers {
                    model: Some("claude-opus-4-5".into()),
                    effort: Some("high".into()),
                    subscription_type: Some("max".into()),
                },
                cx,
            )
        })
    });
    settle(cx);

    // SystemPill.tsx:719-745: two `<button>`s and a `<Link>`, each with
    // its `title`.
    for (role, name, title, selector) in [
        (
            Role::Button,
            "try /model sonnet",
            "Switch this session to Sonnet",
            "rate-limit-try-sonnet",
        ),
        (
            Role::Button,
            "try /effort medium",
            "Step reasoning effort down to medium",
            "rate-limit-try-effort",
        ),
        (
            Role::Link,
            "change the threshold",
            "Change the utilization % at which this warning fires",
            "rate-limit-threshold",
        ),
    ] {
        let chip = named(cx, role, name);
        control(&chip);
        assert_eq!(chip.description(), Some(title), "{name}");
        assert_eq!(chip.bounds, cx.debug_bounds(selector), "{name}");
    }
    // :155 and :230: links named by their text, no description.
    for name in ["cost settings", "Buy credits"] {
        let link = named(cx, Role::Link, name);
        control(&link);
        assert_eq!(link.description(), None, "{name}");
    }

    // Tab order: the prompt's Copy and Rewind here, then the warning's
    // chips, then the wall's two links.
    let n = stops(cx).len();
    assert_eq!(n, 7, "{:?}", stops(cx));
    assert_eq!(
        walk_pill_actions(&view, cx, n),
        [
            PillAction::SwitchToSonnet,
            PillAction::StepEffortDown,
            PillAction::Threshold,
            PillAction::CostSettings,
            PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()),
        ]
    );
}

// ---- a prompt's footer and the Restore files dialog ----------------------

#[test]
fn a_prompts_footer_buttons_are_named_tab_stops_also_while_hidden() {
    let src = one_turn();
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    // Not hovered: drawn at no opacity, and still controls, as the TS's
    // `opacity-0` buttons.
    assert!(drawn(cx, "user-copy-hidden"));
    for (name, title) in [
        ("Copy", "Copy message"),
        (
            "Restore files",
            "Restore files to their state at this message",
        ),
        ("Rewind here", "Fork session at this message"),
    ] {
        let b = named(cx, Role::Button, name);
        control(&b);
        assert_eq!(b.description(), Some(title), "{name}");
    }
    assert_eq!(stops(cx).len(), 3, "{:?}", stops(cx));

    // Tab 1 is Copy: Enter copies, and the button is renamed.
    tab(cx);
    press(cx, "enter");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("hello there")
    );
    let copied = named(cx, Role::Button, "Copied");
    control(&copied);
    assert_eq!(copied.description(), Some("Copy message"));
    assert!(all_named(cx, Role::Button, "Copy").is_empty());
    assert!(src.urls().is_empty(), "Copy asks the server nothing");

    // Tab 3 is Rewind here (past Restore files): Space forks. While the
    // fork is on its way the button is disabled: no tab stop, no click.
    tab(cx);
    tab(cx);
    press(cx, "space");
    assert_eq!(src.urls(), ["/api/sessions/fork"]);
    assert_eq!(
        read(&view, cx, |v| v.forking().map(str::to_owned)),
        Some("u1".into())
    );
    let forking = named(cx, Role::Button, "Forking\u{2026}");
    assert!(forking.disabled(), "disabled={{rewinding}}");
    assert!(!forking.focusable() && !forking.clickable());
    assert_eq!(forking.description(), Some("Fork session at this message"));
    assert_eq!(stops(cx).len(), 2, "Copy and Restore files");
    src.reply(200, r#"{"sessionId":"fork-1"}"#);
    settle(cx);
    control(&named(cx, Role::Button, "Rewind here"));
    assert!(
        read(&view, cx, |v| v.row_actions().to_vec())
            .iter()
            .any(|a| matches!(a, RowAction::Navigate(_)))
    );
}

#[test]
fn restore_files_is_disabled_while_loading_and_its_dialog_is_modal_with_buttons() {
    let src = one_turn();
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    let phase = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        read(view, cx, |v| v.rewind().map(|r| r.phase.clone()))
    };

    // Tab 2 is Restore files: Enter asks for the dry run.
    tab(cx);
    tab(cx);
    press(cx, "enter");
    assert_eq!(phase(&view, cx), Some(RewindPhase::Loading));
    assert_eq!(src.urls(), ["/api/sessions/sess-1/rewind"]);
    // RewindFilesButton.tsx:118: `disabled={phase.kind === "loading"}`.
    let loading = named(cx, Role::Button, "Restore files");
    assert!(loading.disabled());
    assert!(!loading.focusable() && !loading.clickable());
    assert_eq!(stops(cx).len(), 2, "Copy and Rewind here");

    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":3,"deletions":1}}"#,
    );
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    // :138-142: `role="dialog" aria-modal="true"`, unnamed.
    let dialog = by_id(cx, "restore-files-dialog");
    assert!(dialog.in_tree());
    assert_eq!(dialog.role(), Some(Role::Dialog));
    assert!(dialog.modal());
    assert_eq!(dialog.name(), None);
    assert!(!dialog.focusable(), "the dialog is no tab stop");
    // :234-245. The footer's own "Restore files" is behind the dialog.
    let cancel = named(cx, Role::Button, "Cancel");
    control(&cancel);
    assert_eq!(cancel.bounds, cx.debug_bounds("restore-cancel"));
    let confirm: Vec<Snapshot> = all_named(cx, Role::Button, "Restore files")
        .into_iter()
        .filter(|s| s.bounds == cx.debug_bounds("restore-confirm"))
        .collect();
    assert_eq!(confirm.len(), 1);
    control(&confirm[0]);

    // The dialog has the focus (the click moved it): Tab is Cancel.
    tab(cx);
    press(cx, "enter");
    assert_eq!(phase(&view, cx), None, "Cancel closed it");
    assert_eq!(src.urls().len(), 1);

    // Again; this time Tab, Tab is the dialog's Restore files.
    cx.update(|window, cx| window.blur(cx));
    tab(cx);
    tab(cx);
    press(cx, "enter");
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":3,"deletions":1}}"#,
    );
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    tab(cx);
    tab(cx);
    press(cx, "space");
    assert_eq!(phase(&view, cx), Some(RewindPhase::Loading));
    assert_eq!(src.urls().len(), 3, "the real rewind");
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":3,"deletions":1}}"#,
    );
    settle(cx);
    // :276-281: the result's Done.
    assert!(drawn(cx, "restore-files-done"));
    let done = named(cx, Role::Button, "Done");
    control(&done);
    click(cx, "restore-done");
    assert_eq!(phase(&view, cx), None);

    // :205-210, :293-298: an error's Close.
    cx.update(|window, cx| window.blur(cx));
    tab(cx);
    tab(cx);
    press(cx, "enter");
    src.reply(500, r#"{"error":"boom"}"#);
    settle(cx);
    assert!(drawn(cx, "restore-files-error"));
    control(&named(cx, Role::Button, "Close"));
    tab(cx);
    press(cx, "enter");
    assert_eq!(phase(&view, cx), None, "Close closed it");
}

#[test]
fn restore_files_dialog_traps_tab_and_shift_tab_and_restores_focus_on_escape() {
    let src = one_turn();
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    let phase = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        read(view, cx, |v| v.rewind().map(|r| r.phase.clone()))
    };
    let in_dialog = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.read(cx).restore_dialog_has_focus(window, cx))
    };

    // Focus Copy in the transcript behind the dialog, then open Restore files.
    tab(cx);
    let before_open = cx.update(|window, cx| window.focused(cx));
    assert!(before_open.is_some(), "transcript button focused before");
    view.update(cx, |v, cx| v.restore_files("u1", cx));
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":3,"deletions":1}}"#,
    );
    settle(cx);
    assert!(drawn(cx, "restore-files-preview"));
    assert!(in_dialog(&view, cx), "focus moved into the modal");

    // Modal a11y attributes on the card.
    let dialog = by_id(cx, "restore-files-dialog");
    assert_eq!(dialog.role(), Some(Role::Dialog));
    assert!(dialog.modal(), "aria-modal");

    // Tab and Shift-Tab cycle strictly inside the dialog and never escape to
    // the transcript's Copy / Restore files / Rewind here buttons behind it.
    for key in [
        "tab",
        "tab",
        "tab",
        "tab",
        "shift-tab",
        "shift-tab",
        "shift-tab",
    ] {
        cx.simulate_keystrokes(key);
        settle(cx);
        assert!(
            in_dialog(&view, cx),
            "{key}: focus stays trapped in the Restore files modal"
        );
    }

    // After the sequence above (container -> Cancel -> Confirm -> Cancel ->
    // Confirm -> Cancel -> Confirm -> Cancel), focus is on Cancel; Enter
    // closes the dialog without triggering a rewind or copying the prompt.
    press(cx, "enter");
    assert_eq!(phase(&view, cx), None, "Cancel closed the modal");
    assert_eq!(src.urls().len(), 1, "no confirm request sent");
    assert_eq!(
        cx.read_from_clipboard(),
        None,
        "transcript Copy was never triggered"
    );
    assert_eq!(
        cx.update(|window, cx| window.focused(cx)),
        before_open,
        "closing restores focus to the transcript control"
    );

    // Reopen: Shift-Tab from the container wraps to the last stop (Restore
    // files), and clicking inside the card keeps it open while Escape closes
    // it and restores focus.
    view.update(cx, |v, cx| v.restore_files("u1", cx));
    src.reply(
        200,
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":1,"deletions":0}}"#,
    );
    settle(cx);
    assert!(in_dialog(&view, cx));
    let card_b = cx.debug_bounds("restore-files-dialog").unwrap();
    cx.simulate_click(
        card_b.origin + gpui::point(px(8.), px(8.)),
        Modifiers::default(),
    );
    settle(cx);
    assert!(
        drawn(cx, "restore-files-dialog"),
        "clicking inside the card keeps it open"
    );
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(phase(&view, cx), None, "Escape closed the modal");
    assert_eq!(
        cx.update(|window, cx| window.focused(cx)),
        before_open,
        "Escape restores focus"
    );

    // Single-button phase (Error): Tab and Shift-Tab stay on Close.
    view.update(cx, |v, cx| v.restore_files("u1", cx));
    src.reply(500, r#"{"error":"boom"}"#);
    settle(cx);
    assert!(drawn(cx, "restore-files-error"));
    for key in ["tab", "tab", "shift-tab"] {
        cx.simulate_keystrokes(key);
        settle(cx);
        assert!(in_dialog(&view, cx), "{key}: stays on Close");
    }
    press(cx, "enter");
    assert_eq!(phase(&view, cx), None, "Close closed the error modal");
}

// ---- the working row's tip ----------------------------------------------

#[test]
fn the_tips_command_and_dismiss_are_buttons_and_the_status_page_a_link() {
    let src = one_turn();
    src.set(|s| s.session_id = None);
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_tip_context(
                TipContext {
                    open_tabs: 1,
                    startup_count: 50.0,
                    ..TipContext::default()
                },
                cx,
            )
        })
    });
    src.set(|s| s.pending = true);
    settle(cx);
    assert!(drawn(cx, "spinner-tip-command"));

    // SpinnerTip.tsx:148-166.
    let command = named(cx, Role::Button, "/mcp");
    control(&command);
    assert_eq!(command.bounds, cx.debug_bounds("spinner-tip-command"));
    let dismiss = named(cx, Role::Button, "Show this tip less often");
    control(&dismiss);
    assert_eq!(dismiss.bounds, cx.debug_bounds("spinner-tip-dismiss"));

    // The tab stops: the prompt's Copy and Rewind here, the command, the ×.
    assert_eq!(stops(cx).len(), 4, "{:?}", stops(cx));
    let actions = |cx: &mut VisualTestContext| read(&view, cx, |v| v.row_actions().to_vec());
    tab(cx);
    tab(cx);
    tab(cx);
    press(cx, "enter");
    assert_eq!(actions(cx), [RowAction::RunCommand("/mcp".into())]);
    tab(cx);
    press(cx, "space");
    assert_eq!(actions(cx)[1], RowAction::DismissTip("mcp".into()));

    // :105-113: the retry line's link.
    src.set(|s| {
        s.api_retry = Some(ApiRetryState {
            attempt: 2.0,
            max_retries: 10.0,
            retry_delay_ms: 500.0,
            error_status: Some(529.0),
            error: "overloaded".into(),
            no_response: None,
            usage_limit: None,
        });
    });
    settle(cx);
    let link = named(cx, Role::Link, "status.anthropic.com");
    control(&link);
    assert_eq!(link.bounds, cx.debug_bounds("spinner-tip-status-link"));
    assert_eq!(stops(cx).len(), 3, "{:?}", stops(cx));
    cx.update(|window, cx| window.blur(cx));
    let before = actions(cx).len();
    tab(cx);
    tab(cx);
    tab(cx);
    press(cx, "enter");
    assert_eq!(
        actions(cx)[before..],
        [RowAction::OpenUrl("https://status.anthropic.com".into())]
    );
}

// ---- U21p1: a refusal's "Edit & retry" -----------------------------------

/// `MENTION_PROMPT` (cc-parity-2.1.300-recall-no-picker.spec.ts:30).
const MENTION_PROMPT: &str = "explain what this file exports: @lib/foo.ts";

/// The spec's refused prompt and its refusal (:187-205): `u-refused`,
/// then `model_refusal_no_fallback` naming it.
fn refused_prompt() -> Arc<Source> {
    let mut s = Script::new("tab", DEMO_START_MS);
    s.ready();
    s.event(json!({"type": "sdk", "message": {
        "type": "user", "uuid": "u-refused",
        "message": {"role": "user", "content": [{"type": "text", "text": MENTION_PROMPT}]}}}));
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "model_refusal_no_fallback", "uuid": "sys-refusal-300rc",
        "content": "The model declined this request.", "api_refusal_explanation": null,
        "refused_user_message_uuid": "u-refused"}}));
    s.replay_done();
    scripted(s, false)
}

#[test]
fn a_refusals_edit_and_retry_is_a_button_that_asks_for_the_refused_prompt() {
    let src = refused_prompt();
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);

    // SystemPill.tsx:209-218: a Button named by its text, at the end of
    // the refusal's row (`shrink-0`, after the label's `flex-1`).
    let button = named(cx, Role::Button, "Edit & retry");
    control(&button);
    let drawn_at = cx.debug_bounds("model-refusal-edit-retry");
    assert_eq!(button.bounds, drawn_at);
    let b = drawn_at.expect("the button");
    let row = cx.debug_bounds("refusal-pill").expect("the refusal");
    assert!(row.contains(&b.center()), "{b:?} in {row:?}");
    // `px-2` inside the row's `px-2` border box: the button ends 9 px in.
    assert_eq!(row.right() - b.right(), px(9.), "{b:?} in {row:?}");
    assert!(b.left() > row.center().x, "{b:?} in {row:?}");

    // :212: a click asks the host for the prompt as written.
    click(cx, "model-refusal-edit-retry");
    assert_eq!(
        read(&view, cx, |v| v.pill_actions().to_vec()),
        [PillAction::EditAndRetry(MENTION_PROMPT.into(), Vec::new())]
    );
    // And the keyboard: the button is the first tab stop (the refusal is
    // anchored above the prompt), before the prompt's Copy and Rewind here.
    let n = stops(cx).len();
    assert_eq!(n, 3, "{:?}", stops(cx));
    assert_eq!(
        walk_pill_actions(&view, cx, n),
        [PillAction::EditAndRetry(MENTION_PROMPT.into(), Vec::new())]
    );
}

#[test]
fn a_refusal_of_no_prompt_or_of_a_textless_one_asks_for_nothing() {
    let src = refused_prompt();
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    // :209: no `refusedUserMessageUuid` (the refused turn wasn't the
    // user's): no button.
    src.set(|s| s.system_entries[0].refused_user_message_uuid = None);
    settle(cx);
    assert!(drawn(cx, "refusal-pill"));
    assert!(!drawn(cx, "model-refusal-edit-retry"));
    assert!(all_named(cx, Role::Button, "Edit & retry").is_empty());

    // ChatSurface.tsx:2799-2807: a prompt that isn't in the session, or
    // has no text, leaves the composer alone (`if (!text) return`).
    for (uuid, text) in [("u-gone", MENTION_PROMPT), ("u-refused", " \n ")] {
        src.set(|s| {
            s.system_entries[0].refused_user_message_uuid = Some(uuid.into());
            s.messages[0] = user("u-refused", text);
        });
        settle(cx);
        click(cx, "model-refusal-edit-retry");
        assert_eq!(read(&view, cx, |v| v.pill_actions().len()), 0, "{uuid}");
    }
}

// ---- U22e3: the jump pill's pendingAsk variants --------------------------

#[test]
fn jump_pill_switches_to_pending_question_and_jumps_on_click_and_keyboard() {
    let src = Arc::new(Source::default());
    src.set(|s| {
        for i in 0..16 {
            s.messages
                .push(user(&format!("u{i}"), &format!("Prompt {i}.")));
            s.messages.push(reply(
                &format!("a{i}"),
                &format!("Reply {i}.\n\n{}", "Line.\n\n".repeat(4)),
            ));
        }
    });
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 500.);

    let scroll_up = |cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollEvent {
            position: point(px(450.), px(250.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(4000.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        settle(cx);
    };

    // At the bottom: hidden even while a pending ask waits.
    assert!(read(&view, cx, |v| v.following()));
    assert!(!drawn(cx, "jump-to-latest"));
    src.set(|s| {
        s.pending_asks.push(Prompt(json!({
            "requestId": "req-1",
            "toolUseId": "toolu_ask_1",
            "questions": []
        })));
    });
    settle(cx);
    assert!(!drawn(cx, "jump-to-latest"));

    // Clear the pending ask and scroll up: default "Jump to latest" variant.
    src.set(|s| s.pending_asks.clear());
    settle(cx);
    scroll_up(cx);
    assert!(!read(&view, cx, |v| v.following()));
    assert!(drawn(cx, "jump-to-latest"));
    assert!(drawn(cx, "jump-to-latest: Jump to latest"));
    assert!(!drawn(cx, "jump-to-latest: Answer question"));
    assert!(!drawn(cx, "jump-to-latest-pulse"));
    let latest = named(cx, Role::Button, "Jump to latest");
    control(&latest);
    assert_eq!(latest.bounds, cx.debug_bounds("jump-to-latest"));

    // A pending ask arrives while scrolled up (with `pending == false` and no
    // AskUserQuestion row, so no row changes): switches to "Answer question"
    // with the pulsing dot and accessible name "Jump to pending question".
    src.set(|s| {
        s.pending_asks.push(Prompt(json!({
            "requestId": "req-2",
            "toolUseId": "toolu_ask_2",
            "questions": []
        })));
    });
    settle(cx);
    assert!(drawn(cx, "jump-to-latest"));
    assert!(drawn(cx, "jump-to-latest: Answer question"));
    assert!(!drawn(cx, "jump-to-latest: Jump to latest"));
    assert!(drawn(cx, "jump-to-latest-pulse"));
    let pending = named(cx, Role::Button, "Jump to pending question");
    control(&pending);
    assert_eq!(pending.bounds, cx.debug_bounds("jump-to-latest"));

    // Clicking the pending-question pill jumps to the bottom.
    let pill = cx.debug_bounds("jump-to-latest").expect("jump pill");
    cx.simulate_click(pill.center(), Modifiers::default());
    settle(cx);
    assert!(read(&view, cx, |v| v.following()));
    assert!(!drawn(cx, "jump-to-latest"));

    // Enter and Space on the focused pending-question pill also jump to the bottom.
    for key in ["enter", "space"] {
        scroll_up(cx);
        assert!(!read(&view, cx, |v| v.following()));
        let jump_stop = named(cx, Role::Button, "Jump to pending question");
        control(&jump_stop);
        // It is the last stop (Tab goes through the rows below first).
        cx.update(|window, cx| window.blur(cx));
        cx.update(|window, cx| window.focus_prev(cx));
        settle(cx);
        press(cx, key);
        assert!(
            read(&view, cx, |v| v.following()),
            "{key} on pending-question jump pill jumps to tail"
        );
        assert!(!drawn(cx, "jump-to-latest"));
    }

    // Clearing the pending ask while scrolled up switches back to "Jump to latest".
    scroll_up(cx);
    assert!(drawn(cx, "jump-to-latest: Answer question"));
    src.set(|s| s.pending_asks.clear());
    settle(cx);
    assert!(drawn(cx, "jump-to-latest: Jump to latest"));
    assert!(!drawn(cx, "jump-to-latest: Answer question"));
    assert!(!drawn(cx, "jump-to-latest-pulse"));
    let back = named(cx, Role::Button, "Jump to latest");
    control(&back);
    assert_eq!(back.bounds, cx.debug_bounds("jump-to-latest"));
}

/// How often what pulses or spins moved while the clock ran `ms` in 10 ms
/// steps: a change of the finished picture, for which the view doesn't ask to
/// be drawn (GF836; its counters may, once a second).
fn moves(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, ms: u64) -> usize {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = count.clone();
    let sub = cx.update(|_, cx| {
        cx.observe(view, move |_, _| {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
    });
    let before = cx.update(|window, _| window.live_ticks());
    for _ in 0..ms / 10 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        settle(cx);
    }
    drop(sub);
    let redraws = count.load(std::sync::atomic::Ordering::SeqCst);
    assert!(redraws <= 1, "{redraws} redraws in {ms} ms");
    cx.update(|window, _| window.live_ticks()) - before
}

/// U27a1 on the pending-question dot (ported with U22f4 onto HEAD): it moves
/// on the window's one clock, as the cards' pulses do, at most 30 times a
/// second, also when the view is drawn between two moves (a delta, a hover).
#[test]
fn the_jump_pills_pending_dot_moves_on_the_windows_clock() {
    let src = Arc::new(Source::default());
    src.set(|s| {
        for i in 0..16 {
            s.messages
                .push(user(&format!("u{i}"), &format!("Prompt {i}.")));
            s.messages.push(reply(
                &format!("a{i}"),
                &format!("Reply {i}.\n\n{}", "Line.\n\n".repeat(4)),
            ));
        }
    });
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 500.);
    cx.simulate_event(ScrollEvent {
        position: point(px(450.), px(250.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(4000.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    src.set(|s| {
        s.pending_asks.push(Prompt(json!({
            "requestId": "req-1",
            "toolUseId": "toolu_ask_1",
            "questions": []
        })));
    });
    settle(cx);
    assert!(drawn(cx, "jump-to-latest-pulse"));
    assert!(!drawn(cx, "working-row-spinner"), "the dot alone");
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves while the dot pulses");
    // A redraw of the view's own, 5 ms into a frame.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(5));
    view.update(cx, |_, cx| cx.notify());
    settle(cx);
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves after one between frames");
}

/// GF628: the thumbnail has the focus again when its image closes. GF640:
/// an image whose page or tab went is closed, and takes no Escape.
#[test]
fn a_closed_image_gives_the_focus_back_and_a_hidden_chat_closes_it() {
    let mut s = Script::new("tab", DEMO_START_MS);
    s.ready().replay_done();
    s.user_with_image("See ", THUMB_PNG_B64, " please.");
    s.text("msg_1", "Seen.");
    s.result();
    let src = scripted(s, false);
    let mut app = app();
    let (view, cx) = open(&mut app, &src, 700.);
    tab(cx);
    let thumb = cx.update(|window, cx| window.focused(cx)).unwrap();
    press(cx, "enter");
    assert!(read(&view, cx, |v| v.lightbox()).is_some());
    press(cx, "escape");
    assert_eq!(read(&view, cx, |v| v.lightbox()), None);
    assert!(cx.update(|window, _| thumb.is_focused(window)));

    press(cx, "enter");
    assert!(read(&view, cx, |v| v.lightbox()).is_some());
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_shown(false, cx)));
    settle(cx);
    assert_eq!(read(&view, cx, |v| v.lightbox()), None);
}
