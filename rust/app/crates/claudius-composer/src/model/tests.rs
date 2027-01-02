//! The composer's rules, one test each, named after the TS behavior.

use super::*;
use crate::cleared::MemSessionStorage;
use crate::rules::SentPrompt;
use std::sync::Arc;

fn view(pending: bool) -> SessionView {
    SessionView {
        session_id: Some("s1".into()),
        ready: true,
        pending,
        ..SessionView::default()
    }
}

fn ok(body: &str) -> FetchOutcome {
    FetchOutcome::Response {
        status: 200,
        body: body.into(),
    }
}

fn reqs(outs: &[Out]) -> Vec<&FetchRequest> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Fetch(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn calls(outs: &[Out]) -> Vec<&SessionCall> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Call { call, .. } => Some(call),
            _ => None,
        })
        .collect()
}

fn token(outs: &[Out]) -> u64 {
    outs.iter()
        .find_map(|o| match o {
            Out::Call { token: Some(t), .. } => Some(*t),
            _ => None,
        })
        .expect("a tokened call")
}

fn timer(outs: &[Out]) -> TimerId {
    outs.iter()
        .find_map(|o| match o {
            Out::SetTimer { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a timer")
}

/// Bound to `id` with its draft seeded to `text` and no color.
fn seeded_to(id: &str, text: &str) -> Composer {
    let mut c = Composer::new();
    seed(&mut c, id, text);
    c
}

fn seed(c: &mut Composer, id: &str, text: &str) -> Vec<Out> {
    let outs = c.bind(Some(id));
    let r = reqs(&outs);
    let seed_id = r
        .iter()
        .find(|r| r.url.ends_with("/prompt-draft") && r.method == "GET")
        .map(|r| r.id);
    let color_id = r
        .iter()
        .find(|r| r.url.ends_with("/prompt-color"))
        .map(|r| r.id);
    let mut all = outs.clone();
    if let Some(s) = seed_id {
        all.extend(c.fetch_settled(s, &ok(&json!({"text": text, "images": []}).to_string())));
    }
    if let Some(col) = color_id {
        all.extend(c.fetch_settled(col, &ok(r#"{"color":null}"#)));
    }
    all
}

fn seeded() -> Composer {
    seeded_to("s1", "")
}

fn typed(c: &mut Composer, text: &str) -> Vec<Out> {
    c.edited(text, text.len(), false)
}

fn press(c: &mut Composer, k: Key, v: &SessionView) -> KeyOutcome {
    let n = c.value().len();
    c.key(&k, Selection { start: n, end: n }, v, 10_000.0, false)
}

fn enter() -> Key {
    Key::named("Enter")
}

fn with(key: &str, f: impl FnOnce(&mut Key)) -> Key {
    let mut k = Key::named(key);
    f(&mut k);
    k
}

fn sent_text(outs: &[Out]) -> Option<String> {
    calls(outs).into_iter().find_map(|c| match c {
        SessionCall::Send { text, .. } => Some(text.clone()),
        _ => None,
    })
}

// ------------------------------------------------------------ drafts

#[test]
fn bind_seeds_the_draft_then_loads_the_color() {
    let mut c = Composer::new();
    let outs = c.bind(Some("s1"));
    let r = reqs(&outs);
    // ... and the slash picker's command list (`useSdkCommands`).
    assert_eq!(r.len(), 3);
    assert_eq!(
        (r[2].method, r[2].url.as_str()),
        ("GET", "/api/sessions/s1/commands")
    );
    assert_eq!(
        (r[0].method, r[0].url.as_str()),
        ("GET", "/api/sessions/s1/prompt-draft")
    );
    assert_eq!(
        (r[1].method, r[1].url.as_str()),
        ("GET", "/api/sessions/s1/prompt-color")
    );
    let rev = c.text_rev();
    c.fetch_settled(r[0].id, &ok(r#"{"text":"saved","images":[]}"#));
    assert_eq!(c.value(), "saved");
    assert!(c.text_rev() > rev);
    c.fetch_settled(r[1].id, &ok(r#"{"color":"red"}"#));
    assert_eq!(c.prompt_color(), Some(PromptColor::Red));
}

#[test]
fn bind_to_the_same_session_is_a_no_op() {
    let mut c = seeded();
    assert!(c.bind(Some("s1")).is_empty());
}

#[test]
fn seed_does_not_clobber_typing_that_beat_it() {
    let mut c = Composer::new();
    let outs = c.bind(Some("s1"));
    typed(&mut c, "mine");
    c.fetch_settled(reqs(&outs)[0].id, &ok(r#"{"text":"old"}"#));
    assert_eq!(c.value(), "mine");
    // ... and the session counts as seeded: the next edit saves.
    let outs = typed(&mut c, "mine!");
    assert!(
        outs.iter()
            .any(|o| matches!(o, Out::SetTimer { ms, .. } if *ms == DRAFT_SAVE_MS))
    );
}

#[test]
fn seed_failure_still_opens_saving() {
    let mut c = Composer::new();
    let outs = c.bind(Some("s1"));
    c.fetch_settled(reqs(&outs)[0].id, &FetchOutcome::Failed("down".into()));
    assert_eq!(c.value(), "");
    assert!(c.has_pending_draft() || !typed(&mut c, "x").is_empty());
    assert!(c.has_pending_draft());
}

#[test]
fn late_seed_for_a_session_switched_away_is_dropped() {
    let mut c = Composer::new();
    let a = c.bind(Some("a"));
    c.bind(Some("b"));
    let outs = c.fetch_settled(reqs(&a)[0].id, &ok(r#"{"text":"from a"}"#));
    assert!(outs.is_empty());
    assert_eq!(c.value(), "");
}

#[test]
fn debounced_save_puts_the_draft_after_500ms() {
    let mut c = seeded();
    let outs = typed(&mut c, "hello");
    let t = timer(&outs);
    assert!(c.has_pending_draft());
    let outs = c.timer_fired(t);
    let r = reqs(&outs);
    assert_eq!(
        (r[0].method, r[0].url.as_str()),
        ("PUT", "/api/sessions/s1/prompt-draft")
    );
    assert_eq!(
        r[0].body.as_deref(),
        Some(r#"{"text":"hello","images":[]}"#)
    );
    assert_eq!(r[0].headers, vec![("Content-Type", "application/json")]);
    assert!(!c.has_pending_draft());
}

#[test]
fn each_edit_restarts_the_save_debounce() {
    let mut c = seeded();
    let first = timer(&typed(&mut c, "a"));
    let outs = typed(&mut c, "ab");
    assert!(outs.contains(&Out::ClearTimer { id: first }));
    assert!(c.timer_fired(first).is_empty());
}

#[test]
fn seed_guard_keeps_an_untouched_empty_draft_from_echoing() {
    let mut c = Composer::new();
    let outs = seed(&mut c, "s1", "");
    assert!(!outs.iter().any(|o| matches!(o, Out::SetTimer { .. })));
}

#[test]
fn switching_sessions_flushes_the_pending_draft_to_its_own_session() {
    let mut c = seeded_to("a", "");
    typed(&mut c, "unsaved");
    let outs = c.bind(Some("b"));
    let r = reqs(&outs);
    assert_eq!(
        (r[0].method, r[0].url.as_str()),
        ("PUT", "/api/sessions/a/prompt-draft")
    );
    assert_eq!(
        r[0].body.as_deref(),
        Some(r#"{"text":"unsaved","images":[]}"#)
    );
    assert_eq!(r[1].url, "/api/sessions/b/prompt-draft");
    // The old text is not saved under the new session.
    assert!(!outs.iter().any(|o| matches!(o, Out::SetTimer { .. })));
}

/// GF420: the box is the chat's. What was written in one is never in front of
/// another, nor sent there by an Enter that waited for a menu.
#[test]
fn another_chat_starts_with_an_empty_box() {
    let saved = |outs: &[Out]| {
        outs.iter().find_map(|o| match o {
            Out::SaveToDraft { session, text, .. } => Some((session.clone(), text.clone())),
            _ => None,
        })
    };
    let mut c = seeded_to("a", "");
    typed(&mut c, "for a");
    let rev = c.text_rev();
    assert_eq!(saved(&c.bind(Some("b"))), None, "the flush has it");
    assert_eq!((c.value(), c.images().len()), ("", 0));
    assert_ne!(c.text_rev(), rev, "the editor takes the empty text");

    // Written before b's draft landed: no save had it.
    typed(&mut c, "for b");
    let outs = c.bind(Some("a"));
    assert_eq!(saved(&outs), Some(("b".into(), "for b".into())));
    assert_eq!(c.value(), "");

    // Through no chat at all, as while a tab wakes.
    let mut c = seeded_to("a", "");
    typed(&mut c, "for a");
    c.bind(None);
    assert_eq!(c.value(), "for a");
    c.bind(Some("a"));
    assert_eq!(c.value(), "for a", "the same chat again");
    assert_eq!(saved(&c.bind(None)), None, "its draft has it already");
    c.bind(Some("b"));
    assert_eq!(c.value(), "");

    // Written while there was none: the next chat's.
    c.bind(None);
    typed(&mut c, "for the next");
    c.bind(Some("c"));
    assert_eq!(c.value(), "for the next");
    let outs = c.bind(Some("a"));
    assert_eq!(saved(&outs), Some(("c".into(), "for the next".into())));
}

#[test]
fn unmount_flushes_with_keepalive_when_unloading() {
    let mut c = seeded();
    typed(&mut c, "bye");
    let outs = c.unmount(true);
    assert_eq!(reqs(&outs)[0].method, "PUT");
    assert!(!c.has_pending_draft());
}

#[test]
fn injection_before_the_first_seed_counts_as_typed() {
    let mut c = Composer::new();
    c.inject("prefill", vec![], false);
    let outs = c.bind(Some("s1"));
    c.fetch_settled(reqs(&outs)[0].id, &ok(r#"{"text":""}"#));
    assert_eq!(c.value(), "prefill");
}

// ------------------------------------------------------------- keys

#[test]
fn enter_sends_the_trimmed_prompt_and_clears_the_box() {
    let mut c = seeded();
    // CC 2.1.347: the first line keeps its indent, the end is trimmed.
    typed(&mut c, "  hi there \n");
    let o = press(&mut c, enter(), &view(false));
    assert!(o.handled);
    assert_eq!(sent_text(&o.out).as_deref(), Some("  hi there"));
    let Some(SessionCall::Send { opts, .. }) = calls(&o.out).first().copied() else {
        panic!("a send")
    };
    assert!(opts.reports_failure_inline && !opts.from_suggestion);
    assert_eq!(c.value(), "");
    // The draft row goes with it.
    assert!(reqs(&o.out).iter().any(|r| r.method == "DELETE"));
    assert!(!c.has_pending_draft());
}

#[test]
fn shift_enter_falls_through_to_a_newline() {
    let mut c = seeded();
    typed(&mut c, "line");
    let o = press(&mut c, with("Enter", |k| k.shift = true), &view(false));
    assert!(!o.handled);
    assert!(o.out.is_empty());
    assert_eq!(c.value(), "line");
}

#[test]
fn enter_while_a_turn_runs_still_sends_and_the_session_queues_it() {
    let mut c = seeded();
    typed(&mut c, "follow-up");
    let o = press(&mut c, enter(), &view(true));
    assert_eq!(sent_text(&o.out).as_deref(), Some("follow-up"));
}

#[test]
fn enter_on_an_empty_box_sends_the_first_queued_message_now() {
    let mut c = seeded();
    let mut v = view(true);
    v.queue = vec![
        QueuedRow {
            id: "q1".into(),
            text: "first".into(),
            held_by_stop: false,
        },
        QueuedRow {
            id: "q2".into(),
            text: "second".into(),
            held_by_stop: false,
        },
    ];
    let o = press(&mut c, enter(), &v);
    assert!(o.handled);
    assert_eq!(
        calls(&o.out),
        vec![&SessionCall::SendQueuedNow { qid: "q1".into() }]
    );
}

#[test]
fn enter_on_an_empty_box_with_no_queue_sends_nothing() {
    let mut c = seeded();
    let o = press(&mut c, enter(), &view(false));
    assert!(o.handled);
    assert!(calls(&o.out).is_empty());
}

#[test]
fn enter_continues_a_list_item() {
    let mut c = seeded();
    typed(&mut c, "- one");
    let o = press(&mut c, enter(), &view(false));
    assert!(o.handled);
    assert!(calls(&o.out).is_empty());
    assert_eq!(c.value(), "- one\n- ");
    assert_eq!(c.caret(), c.value().len());
    // Enter on the empty item clears its marker.
    press(&mut c, enter(), &view(false));
    assert_eq!(c.value(), "- one\n");
}

#[test]
fn shift_enter_also_continues_a_list() {
    let mut c = seeded();
    typed(&mut c, "1. a");
    let o = press(&mut c, with("Enter", |k| k.shift = true), &view(false));
    assert!(o.handled);
    assert_eq!(c.value(), "1. a\n2. ");
}

#[test]
fn ctrl_enter_sends_every_queued_message_now() {
    let mut c = seeded();
    typed(&mut c, "draft");
    let o = press(&mut c, with("Enter", |k| k.ctrl = true), &view(true));
    assert!(o.handled);
    assert_eq!(calls(&o.out), vec![&SessionCall::SendAllQueuedNow]);
    assert_eq!(c.value(), "draft");
}

#[test]
fn ctrl_c_interrupts_a_running_turn() {
    let mut c = seeded();
    typed(&mut c, "keep");
    let k = with("c", |k| {
        k.ctrl = true;
        k.code = "KeyC".into();
    });
    let o = press(&mut c, k, &view(true));
    assert!(o.handled);
    assert_eq!(calls(&o.out), vec![&SessionCall::Interrupt]);
    assert_eq!(c.value(), "keep");
}

#[test]
fn ctrl_c_when_idle_clears_and_up_restores() {
    let mut c = seeded();
    typed(&mut c, "oops");
    let k = with("c", |k| k.ctrl = true);
    let o = press(&mut c, k, &view(false));
    assert!(o.handled);
    assert_eq!(c.value(), "");
    assert!(reqs(&o.out).iter().any(|r| r.method == "DELETE"));
    let o = press(&mut c, Key::named("ArrowUp"), &view(false));
    assert!(o.handled);
    assert_eq!(c.value(), "oops");
}

#[test]
fn ctrl_c_with_a_selection_is_left_to_copy() {
    let mut c = seeded();
    typed(&mut c, "copy me");
    let o = c.key(
        &with("c", |k| k.ctrl = true),
        Selection { start: 0, end: 4 },
        &view(false),
        0.0,
        false,
    );
    assert!(!o.handled);
    assert_eq!(c.value(), "copy me");
}

#[test]
fn double_escape_clears_within_500ms() {
    let mut c = seeded();
    typed(&mut c, "draft");
    let v = view(false);
    let esc = Key::named("Escape");
    let sel = Selection { start: 5, end: 5 };
    assert!(!c.key(&esc, sel, &v, 1_000.0, false).handled);
    assert!(!c.key(&esc, sel, &v, 1_600.0, false).handled);
    assert_eq!(c.value(), "draft");
    assert!(c.key(&esc, sel, &v, 1_800.0, false).handled);
    assert_eq!(c.value(), "");
}

#[test]
fn the_first_escape_is_never_a_double() {
    // U07m: `lastEscapeRef = useRef(0)` (PromptInput.tsx:420) against
    // `performance.now()`, the page's clock: the first Escape is never
    // within 500 ms of 0. On a clock starting with the view, at 0 ms and
    // at 499 ms.
    for start in [0.0, 1.0, 499.0] {
        let mut c = seeded();
        typed(&mut c, "draft");
        let v = view(false);
        let esc = Key::named("Escape");
        let sel = Selection { start: 5, end: 5 };
        assert!(!c.key(&esc, sel, &v, start, false).handled, "{start}");
        assert_eq!(c.value(), "draft");
        // The second within 500 ms is.
        assert!(c.key(&esc, sel, &v, start + 499.0, false).handled);
        assert_eq!(c.value(), "");
        // After a double (:1454), the next press needs another pair, even
        // at once.
        typed(&mut c, "again");
        assert!(!c.key(&esc, sel, &v, start + 499.0, false).handled);
        assert_eq!(c.value(), "again");
        assert!(c.key(&esc, sel, &v, start + 500.0, false).handled);
        assert_eq!(c.value(), "");
    }
}

#[test]
fn a_clear_remembers_the_old_session_over_a_remount() {
    // Clear closes the only tab: the page draws no box until the new
    // session's tab is there, and the next box is a new one.
    let mut c = Composer::new();
    c.set_session_storage(Arc::new(MemSessionStorage::default()));
    c.bind(Some("s1"));
    let t = token(&c.clear_session());
    c.remount();
    c.call_resolved(t, Some(json!("s2")), 0.0);
    assert_eq!(c.cleared_from("s2").as_deref(), Some("s1"));
}

#[test]
fn a_remount_drops_the_old_mounts_replies_and_keeps_the_window_storage() {
    // U07n: a reply to a request the old PromptInput made lands on an
    // unmounted component (its state setter does nothing); the
    // `cleared:<id>` keys are the window's `sessionStorage`, which outlives
    // the page.
    let storage = Arc::new(MemSessionStorage::default());
    storage.set_item(&crate::cleared::cleared_key("s1"), "s0");
    let mut c = Composer::new();
    c.set_session_storage(storage.clone());
    let seed_get = |outs: &[Out]| {
        reqs(outs)
            .iter()
            .find(|r| r.url.ends_with("/prompt-draft") && r.method == "GET")
            .map(|r| r.id)
            .expect("the seed")
    };
    let old = seed_get(&c.bind(Some("s1")));
    let rev = c.text_rev();
    c.remount();
    assert_ne!(c.text_rev(), rev, "the editor takes the empty text");
    let new = seed_get(&c.bind(Some("s1")));
    assert_ne!(old, new);
    c.fetch_settled(old, &ok(r#"{"text":"stale","images":[]}"#));
    assert_eq!(c.value(), "", "the old mount's seed lands nowhere");
    c.fetch_settled(new, &ok(r#"{"text":"fresh","images":[]}"#));
    assert_eq!(c.value(), "fresh");
    assert_eq!(c.cleared_from("s1").as_deref(), Some("s0"));
}

#[test]
fn keys_during_ime_composition_are_left_to_the_ime() {
    let mut c = seeded();
    typed(&mut c, "x");
    let o = c.key(
        &enter(),
        Selection { start: 1, end: 1 },
        &view(false),
        0.0,
        true,
    );
    assert_eq!(o, KeyOutcome::default());
}

#[test]
fn tab_outside_a_list_moves_focus() {
    let mut c = seeded();
    typed(&mut c, "plain");
    let o = press(&mut c, Key::named("Tab"), &view(false));
    assert_eq!((o.handled, o.move_focus), (true, Some(true)));
    let o = press(&mut c, with("Tab", |k| k.shift = true), &view(false));
    assert_eq!(o.move_focus, Some(false));
}

#[test]
fn shift_tab_on_an_empty_box_is_the_pages() {
    // ChatSurface.tsx:1201: the page cycles the permission mode and its
    // `preventDefault` keeps the focus; the box leaves the key alone.
    let mut c = seeded();
    let o = press(&mut c, with("Tab", |k| k.shift = true), &view(false));
    assert_eq!(o, KeyOutcome::default());
    // A plain Tab, or Shift+Tab with a modifier, is still the box's.
    let o = press(&mut c, Key::named("Tab"), &view(false));
    assert_eq!(o.move_focus, Some(true));
    let o = press(
        &mut c,
        with("Tab", |k| {
            k.shift = true;
            k.alt = true;
        }),
        &view(false),
    );
    assert_eq!(o.move_focus, Some(false));
}

#[test]
fn tab_indents_and_shift_tab_outdents_a_list_item() {
    let mut c = seeded();
    typed(&mut c, "- a");
    press(&mut c, Key::named("Tab"), &view(false));
    assert_eq!(c.value(), "  - a");
    assert_eq!(c.caret(), 5);
    press(&mut c, with("Tab", |k| k.shift = true), &view(false));
    assert_eq!(c.value(), "- a");
    assert_eq!(c.caret(), 3);
}

// --------------------------------------------------------- history

fn history_view(prompts: &[&str]) -> SessionView {
    SessionView {
        sent: prompts
            .iter()
            .map(|t| SentPrompt {
                text: (*t).into(),
                at: None,
                images: Vec::new(),
            })
            .collect(),
        ..view(false)
    }
}

#[test]
fn cmd_up_recalls_history_and_cmd_down_returns_to_the_draft() {
    let mut c = seeded();
    let v = history_view(&["first", "second"]);
    typed(&mut c, "wip");
    let up = with("ArrowUp", |k| k.meta = true);
    let down = with("ArrowDown", |k| k.meta = true);
    assert!(press(&mut c, up.clone(), &v).handled);
    assert_eq!(c.value(), "second");
    press(&mut c, up.clone(), &v);
    assert_eq!(c.value(), "first");
    // At the oldest: still taken, nothing moves.
    assert!(press(&mut c, up, &v).handled);
    assert_eq!(c.value(), "first");
    press(&mut c, down.clone(), &v);
    assert_eq!(c.value(), "second");
    press(&mut c, down.clone(), &v);
    assert_eq!(c.value(), "wip");
    assert!(!press(&mut c, down, &v).handled);
}

#[test]
fn ctrl_up_recalls_history_too() {
    let mut c = seeded();
    let v = history_view(&["only"]);
    assert!(press(&mut c, with("ArrowUp", |k| k.ctrl = true), &v).handled);
    assert_eq!(c.value(), "only");
}

#[test]
fn history_recall_skips_the_entry_the_draft_already_holds() {
    let mut c = seeded();
    let v = history_view(&["a", "b"]);
    typed(&mut c, "b");
    press(&mut c, with("ArrowUp", |k| k.meta = true), &v);
    assert_eq!(c.value(), "a");
}

#[test]
fn history_with_nothing_sent_lets_the_key_through() {
    let mut c = seeded();
    assert!(!press(&mut c, with("ArrowUp", |k| k.meta = true), &view(false)).handled);
}

#[test]
fn typing_preserves_history_walk_and_unsent_draft() {
    // CC 2.1.332: editing a recalled prompt no longer loses the unsent draft
    // or drops out of history browsing.
    let mut c = seeded();
    let v = history_view(&["a", "b"]);
    typed(&mut c, "my draft");
    press(&mut c, with("ArrowUp", |k| k.meta = true), &v);
    assert_eq!(c.value(), "b");
    typed(&mut c, "b!");
    // Walking older goes to "a", and walking back down sees the edit "b!", then "my draft".
    press(&mut c, with("ArrowUp", |k| k.meta = true), &v);
    assert_eq!(c.value(), "a");
    press(&mut c, with("ArrowDown", |k| k.meta = true), &v);
    assert_eq!(c.value(), "b!");
    press(&mut c, with("ArrowDown", |k| k.meta = true), &v);
    assert_eq!(c.value(), "my draft");
}

#[test]
fn plain_up_with_no_stash_is_the_editor_s() {
    let mut c = seeded();
    assert!(!press(&mut c, Key::named("ArrowUp"), &view(false)).handled);
}

#[test]
fn a_switch_drops_the_cleared_draft_stash() {
    let mut c = seeded_to("a", "");
    typed(&mut c, "x");
    press(&mut c, with("c", |k| k.ctrl = true), &view(false));
    seed(&mut c, "b", "");
    assert!(!press(&mut c, Key::named("ArrowUp"), &view(false)).handled);
}

/// GF756: the draft under a recalled prompt, or under a lifted message, is
/// kept whatever happens to what took its place.
#[test]
fn a_draft_another_text_took_the_place_of_comes_back() {
    let v = history_view(&["a", "b"]);
    let cmd_up = || with("ArrowUp", |k| k.meta = true);
    let up = |c: &mut Composer| press(c, Key::named("ArrowUp"), &v).handled;
    let browsed = || {
        let mut c = seeded();
        typed(&mut c, "mine");
        press(&mut c, cmd_up(), &v);
        assert_eq!(c.value(), "b");
        c
    };
    // Sent as it was, or edited first.
    for edit in [None, Some("b!")] {
        let mut c = browsed();
        if let Some(t) = edit {
            typed(&mut c, t);
        }
        c.submit(&v);
        assert!(up(&mut c));
        assert_eq!(c.value(), "mine");
    }
    // Cleared, and deleted by hand.
    let mut c = browsed();
    press(&mut c, with("c", |k| k.ctrl = true), &v);
    assert!(up(&mut c));
    assert_eq!(c.value(), "mine");
    let mut c = browsed();
    typed(&mut c, "");
    assert!(up(&mut c));
    assert_eq!(c.value(), "mine");
    // Two messages lifted one after the other.
    let mut c = seeded();
    typed(&mut c, "mine");
    c.inject("one", Vec::new(), true);
    c.inject("two", Vec::new(), true);
    c.submit(&v);
    assert!(up(&mut c));
    assert_eq!(c.value(), "one");
    c.submit(&v);
    assert!(up(&mut c));
    assert_eq!(c.value(), "mine");
    // Leaving the session puts it in the saved draft, sent or cleared.
    for clear in [false, true] {
        let mut c = browsed();
        if clear {
            press(&mut c, with("c", |k| k.ctrl = true), &v);
        } else {
            c.submit(&v);
        }
        let outs = c.bind(Some("other"));
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::SaveToDraft { text, .. } if text == "mine")),
            "cleared: {clear}"
        );
    }
}

// ------------------------------------------------------------- send

#[test]
fn send_converts_bullets_to_markdown_on_the_wire() {
    let mut c = seeded();
    typed(&mut c, "\u{2022} a\n\u{2022} b");
    let o = press(&mut c, enter(), &view(false));
    // The last line is a list item: Enter continues it instead.
    assert!(calls(&o.out).is_empty());
    let outs = c.submit(&view(false));
    // Trimmed first: the last marker lost its space, so it stays a glyph.
    assert_eq!(sent_text(&outs).as_deref(), Some("* a\n* b\n\u{2022}"));
}

#[test]
fn star_space_at_a_line_start_becomes_a_bullet() {
    let mut c = seeded();
    typed(&mut c, "*");
    let rev = c.text_rev();
    c.edited("* ", 2, false);
    assert_eq!(c.value(), "\u{2022} ");
    assert_eq!(c.caret(), "\u{2022} ".len());
    assert!(c.text_rev() > rev);
    // Not mid-line.
    typed(&mut c, "x *");
    c.edited("x * ", 4, false);
    assert_eq!(c.value(), "x * ");
}

#[test]
fn send_disabled_blocks_submit() {
    let mut c = seeded();
    typed(&mut c, "x");
    let v = SessionView {
        send_disabled: true,
        ..view(false)
    };
    assert!(c.submit(&v).is_empty());
    assert!(c.send_button_disabled(&v));
    assert_eq!(c.value(), "x");
}

#[test]
fn send_button_disabled_on_a_blank_box_or_before_ready() {
    let mut c = seeded();
    assert!(c.send_button_disabled(&view(false)));
    typed(&mut c, "  ");
    assert!(c.send_button_disabled(&view(false)));
    typed(&mut c, "x");
    assert!(!c.send_button_disabled(&view(false)));
    let starting = SessionView {
        ready: false,
        ..view(false)
    };
    assert!(c.send_button_disabled(&starting));
    assert!(c.input_disabled(&starting));
}

#[test]
fn invisible_characters_are_stripped_and_noted() {
    let mut c = seeded();
    typed(&mut c, "hi\u{200b}");
    let outs = c.submit(&view(false));
    assert_eq!(sent_text(&outs).as_deref(), Some("hi"));
    assert_eq!(
        c.invisible_notice(),
        Some("Removed 1 hidden character from your prompt")
    );
    let notice = outs
        .iter()
        .find_map(|o| match o {
            Out::SetTimer { id, ms } if *ms == NOTICE_MS => Some(*id),
            _ => None,
        })
        .unwrap();
    c.timer_fired(notice);
    assert_eq!(c.invisible_notice(), None);
}

#[test]
fn bidi_controls_hold_the_send_for_review() {
    let mut c = seeded();
    typed(&mut c, "a\u{202e}b");
    let outs = c.submit(&view(false));
    assert!(calls(&outs).is_empty());
    assert_eq!(c.value(), "ab");
    assert!(outs.contains(&Out::Notice(
        "Removed 1 hidden character from your prompt \u{2014} review and press Send again.".into()
    )));
}

#[test]
fn undelivered_send_returns_to_an_empty_box() {
    let mut c = seeded();
    typed(&mut c, "lost");
    let outs = c.submit(&view(false));
    c.call_resolved(
        token(&outs),
        Some(json!({"ok": false, "error": "network"})),
        0.0,
    );
    assert_eq!(c.value(), "lost");
    assert_eq!(
        c.send_failed_notice(),
        Some("Couldn't reach Claudius \u{2014} your message is back in the box.")
    );
    // Typing clears the notice.
    typed(&mut c, "lost!");
    assert_eq!(c.send_failed_notice(), None);
}

#[test]
fn undelivered_send_is_stashed_when_the_box_was_reused() {
    let mut c = seeded();
    typed(&mut c, "lost");
    let outs = c.submit(&view(false));
    typed(&mut c, "new text");
    c.call_resolved(token(&outs), None, 0.0);
    assert_eq!(c.value(), "new text");
    assert_eq!(
        c.send_failed_notice(),
        Some("Message not sent \u{2014} press \u{2191} in an empty box to get it back.")
    );
    c.edited("", 0, false);
    assert!(press(&mut c, Key::named("ArrowUp"), &view(false)).handled);
    assert_eq!(c.value(), "lost");
}

#[test]
fn undelivered_send_from_another_session_merges_into_its_draft() {
    let mut c = seeded_to("a", "");
    typed(&mut c, "for a");
    let outs = c.submit(&view(false));
    seed(&mut c, "b", "");
    let outs = c.call_resolved(token(&outs), Some(json!(false)), 0.0);
    let [
        Out::SaveToDraft {
            session,
            text,
            images,
        },
    ] = &outs[..]
    else {
        panic!("{outs:?}");
    };
    assert_eq!(session, "a");
    let body = |read| rules::undelivered_draft_body(&read, text, images);
    assert_eq!(
        body(ok(r#"{"text":"draft a","images":[]}"#)),
        r#"{"text":"draft a\nfor a","images":[]}"#
    );
    // A read that failed: the message alone.
    let alone = r#"{"text":"for a","images":[]}"#;
    assert_eq!(body(FetchOutcome::Failed("offline".into())), alone);
    assert_eq!(c.value(), "");
}

/// The text of a composer's box, then what it saves to `s1`'s draft when
/// the page goes away.
fn left_behind(c: &mut Composer) -> (String, Vec<String>) {
    let value = c.value().to_owned();
    let saved = c
        .remount()
        .into_iter()
        .filter_map(|o| match o {
            Out::SaveToDraft { session, text, .. } => Some(format!("{session}: {text}")),
            _ => None,
        })
        .collect();
    (value, saved)
}

/// Three messages of the session on screen come back: the first refills the
/// box, the others wait behind \u{2191} together, in order.
#[test]
fn several_undelivered_sends_are_all_kept() {
    let mut c = seeded();
    let tokens: Vec<u64> = ["one", "two", "three"]
        .map(|text| {
            typed(&mut c, text);
            token(&c.submit(&view(false)))
        })
        .to_vec();
    for t in tokens {
        c.call_resolved(t, None, 0.0);
    }
    assert_eq!(c.value(), "one");
    let mut kept = c.clone();
    kept.edited("", 0, false);
    assert!(press(&mut kept, Key::named("ArrowUp"), &view(false)).handled);
    assert_eq!(kept.value(), "two\nthree");
    let (value, saved) = left_behind(&mut c);
    assert_eq!(
        (value.as_str(), &saved[..]),
        ("one", &["s1: two\nthree".to_owned()][..])
    );
}

/// A message on its way when the page goes away comes back after the
/// composer mounted again, before or after its session's draft landed.
#[test]
fn an_undelivered_send_outlives_the_page() {
    let mut c = seeded();
    typed(&mut c, "lost");
    let sent = token(&c.submit(&view(false)));
    c.remount();
    // On no page yet: into the draft.
    let mut away = c.clone();
    let outs = away.call_resolved(sent, None, 0.0);
    assert!(
        matches!(&outs[..], [Out::SaveToDraft { session, text, .. }] if session == "s1" && text == "lost"),
        "{outs:?}"
    );
    // Back on the session, its draft still on the way: joined in the box.
    let outs = c.bind(Some("s1"));
    let read = reqs(&outs)
        .into_iter()
        .find(|r| r.url.ends_with("/prompt-draft"))
        .expect("the draft's read")
        .id;
    c.call_resolved(sent, None, 0.0);
    assert_eq!(c.value(), "");
    let mut left = c.clone();
    c.fetch_settled(read, &ok(r#"{"text":"draft","images":[]}"#));
    assert_eq!(c.value(), "draft\nlost");
    // Gone again before it landed: into the draft.
    assert_eq!(left_behind(&mut left).1, ["s1: lost"]);
}

/// A queued message lifted into the box after a switch goes to its own
/// session's draft: its row is gone from the queue.
#[test]
fn a_lifted_message_goes_back_to_its_own_session() {
    let mut c = seeded_to("a", "");
    let lift = token(&c.queue_edit("q1"));
    seed(&mut c, "b", "");
    let outs = c.call_resolved(lift, Some(json!({"text": "queued on a"})), 0.0);
    assert!(
        matches!(&outs[..], [Out::SaveToDraft { session, text, .. }] if session == "a" && text == "queued on a"),
        "{outs:?}"
    );
    assert_eq!(c.value(), "");
}

#[test]
fn delivered_send_leaves_the_box_alone() {
    let mut c = seeded();
    typed(&mut c, "ok");
    let outs = c.submit(&view(false));
    c.call_resolved(token(&outs), Some(json!({"ok": true})), 0.0);
    assert_eq!(c.value(), "");
    assert_eq!(c.send_failed_notice(), None);
}

// -------------------------------------------------------------- bash

#[test]
fn bang_prefix_is_bash_mode() {
    let mut c = seeded();
    typed(&mut c, "!ls");
    assert!(c.is_bash_mode());
    assert_eq!(c.hint(), None);
}

#[test]
fn bash_submit_posts_the_command_and_disables_the_box() {
    let mut c = seeded_to("s/1", "");
    typed(&mut c, "! ls -la ");
    let outs = c.submit(&view(false));
    assert!(calls(&outs).is_empty());
    let post = reqs(&outs)
        .into_iter()
        .find(|r| r.method == "POST")
        .unwrap();
    assert_eq!(post.url, "/api/sessions/s%2F1/bash");
    assert_eq!(post.body.as_deref(), Some(r#"{"command":"ls -la"}"#));
    // The draft row goes with the command.
    assert!(
        reqs(&outs)
            .iter()
            .any(|r| r.method == "DELETE" && r.url == "/api/sessions/s/1/prompt-draft")
    );
    assert!(c.bash_running());
    assert!(c.input_disabled(&view(false)));
    assert_eq!(c.value(), "");
    let id = post.id;
    c.fetch_settled(id, &ok(r#"{"exitCode":0}"#));
    assert!(!c.bash_running());
}

/// GF757: a command that got no answer is back in the box with its pictures,
/// and isn't run again by itself.
#[test]
fn a_bash_command_that_is_lost_comes_back() {
    let mut c = seeded();
    typed(&mut c, "!sudo ls [Image #1]");
    let shot = claudius_client::AttachedImage {
        id: "i".into(),
        ordinal: 1.,
        data: "AA==".into(),
        media_type: "image/png".into(),
    };
    c.images = vec![shot.clone()];
    c.submit(&view(false));
    let outs = c.sudo_submit("hunter2");
    let post = (reqs(&outs).into_iter().find(|r| r.method == "POST")).unwrap();
    let outs = c.fetch_settled(post.id, &FetchOutcome::Failed("gone".into()));
    assert!(reqs(&outs).iter().all(|r| r.method != "POST"));
    assert_eq!(c.value(), "!sudo ls [Image #1]");
    assert_eq!(c.images, [shot]);
    assert!(!c.bash_running());
    assert_eq!(c.send_failed_notice(), Some(rules::BASH_LOST));
    // One the session refuses too, without the warning.
    let mut c = seeded();
    typed(&mut c, "!ls");
    let outs = c.submit(&view(false));
    let post = (reqs(&outs).into_iter().find(|r| r.method == "POST")).unwrap();
    let refused = FetchOutcome::Response {
        status: 404,
        body: "{}".into(),
    };
    c.fetch_settled(post.id, &refused);
    assert_eq!(c.value(), "!ls");
    assert_eq!(c.send_failed_notice(), Some(rules::BASH_REFUSED));
}

/// GF720: a refused prompt's pictures come with it, numbered on from the
/// draft's.
#[test]
fn a_retried_prompt_brings_its_pictures() {
    let shot = |data: &str| claudius_client::AttachedImage {
        id: data.into(),
        ordinal: 1.,
        data: data.into(),
        media_type: "image/png".into(),
    };
    let mut c = seeded();
    c.inject_keep_draft("see [Image #1]", vec![shot("a")], true);
    assert_eq!(c.value(), "see [Image #1]");
    assert_eq!(c.images, [shot("a")]);
    c.inject_keep_draft("and [Image #1]", vec![shot("b")], true);
    assert!(c.value().contains("see [Image #1]"), "{}", c.value());
    assert!(c.value().ends_with("and [Image #2]"), "{}", c.value());
    assert_eq!(c.images[1].ordinal, 2.);
    assert_eq!(&*c.images[1].data, "b");
}

#[test]
fn bash_sudo_asks_for_the_password_first() {
    let mut c = seeded();
    typed(&mut c, "!sudo whoami");
    let outs = c.submit(&view(false));
    assert!(reqs(&outs).iter().all(|r| r.method != "POST"));
    assert_eq!(c.sudo_prompt(), Some("sudo whoami"));
    assert_eq!(c.value(), "!sudo whoami");
    assert!(c.sudo_submit("").is_empty());
    let outs = c.sudo_submit("hunter2");
    let post = reqs(&outs)
        .into_iter()
        .find(|r| r.method == "POST")
        .unwrap();
    assert_eq!(
        post.body.as_deref(),
        Some(r#"{"command":"sudo whoami","sudoPassword":"hunter2"}"#)
    );
    assert_eq!(c.sudo_prompt(), None);
}

#[test]
fn the_password_card_closes_with_its_session() {
    for next in [Some("s2"), None] {
        let mut c = seeded();
        typed(&mut c, "!sudo whoami");
        c.submit(&view(false));
        assert!(c.sudo_prompt().is_some());
        c.bind(next);
        assert_eq!(c.sudo_prompt(), None);
        assert!(c.sudo_submit("hunter2").is_empty());
    }
}

#[test]
fn bash_sudo_cancel_keeps_the_command() {
    let mut c = seeded();
    typed(&mut c, "!sudo ls");
    c.submit(&view(false));
    c.sudo_cancel();
    assert_eq!(c.sudo_prompt(), None);
    assert_eq!(c.value(), "!sudo ls");
}

#[test]
fn bash_with_an_empty_command_does_nothing() {
    let mut c = seeded();
    typed(&mut c, "!   ");
    assert!(reqs(&c.submit(&view(false))).is_empty());
    assert!(!c.bash_running());
}

// ------------------------------------------------------ queue strip

#[test]
fn queue_strip_actions_call_the_session() {
    let mut c = seeded();
    assert_eq!(
        calls(&c.queue_move("q", -1.0)),
        vec![&SessionCall::ReorderQueued {
            qid: "q".into(),
            dir: -1.0
        }]
    );
    assert_eq!(
        calls(&c.queue_send_now("q")),
        vec![&SessionCall::SendQueuedNow { qid: "q".into() }]
    );
    assert_eq!(
        calls(&c.queue_send_all()),
        vec![&SessionCall::SendAllQueuedNow]
    );
    assert_eq!(
        calls(&c.queue_remove("q")),
        vec![&SessionCall::CancelQueued { qid: "q".into() }]
    );
    assert_eq!(calls(&c.interrupt()), vec![&SessionCall::Interrupt]);
}

#[test]
fn queue_edit_lifts_the_message_into_the_box_and_history() {
    let mut c = seeded();
    typed(&mut c, "wip");
    let outs = c.queue_edit("q1");
    assert_eq!(
        calls(&outs),
        vec![&SessionCall::EditQueued { qid: "q1".into() }]
    );
    c.call_resolved(token(&outs), Some(json!({"text": "lifted"})), 5.0);
    assert_eq!(c.value(), "lifted");
    assert_eq!(c.history(&view(false)), vec!["lifted".to_owned()]);
    // The replaced draft is one ↑ away once the box is empty.
    c.edited("", 0, false);
    assert!(press(&mut c, Key::named("ArrowUp"), &view(false)).handled);
    assert_eq!(c.value(), "wip");
}

#[test]
fn queue_edit_of_a_message_already_gone_changes_nothing() {
    let mut c = seeded();
    typed(&mut c, "wip");
    let outs = c.queue_edit("q1");
    c.call_resolved(token(&outs), Some(Value::Null), 5.0);
    assert_eq!(c.value(), "wip");
}

#[test]
fn suggestion_pick_sends_from_suggestion_and_leaves_the_box() {
    let mut c = seeded();
    typed(&mut c, "mine");
    let outs = c.pick_suggestion("Run the tests");
    let Some(SessionCall::Send { text, opts, .. }) = calls(&outs).first().copied() else {
        panic!("a send")
    };
    assert_eq!(text, "Run the tests");
    assert!(opts.from_suggestion);
    assert_eq!(c.value(), "mine");
}

/// GF342.
#[test]
fn a_send_from_the_page_leaves_the_boxs_images_there() {
    for compact in [false, true] {
        let mut c = seeded();
        let img = AttachedImage {
            id: "i".into(),
            ordinal: 1.0,
            data: "AAAA".into(),
            media_type: "image/png".into(),
        };
        c.inject("see [Image #1] ", vec![img], false);
        let outs = match compact {
            true => c.send_from_page("/compact"),
            false => c.pick_suggestion("Run the tests"),
        };
        let Some(SessionCall::Send { images, .. }) = calls(&outs).first().copied() else {
            panic!("a send")
        };
        assert!(images.is_empty(), "compact: {compact}");
        assert_eq!(c.images().len(), 1);
        assert_eq!(c.value(), "see [Image #1] ");
    }
}

// -------------------------------------------------------- the rest

#[test]
fn keyword_hint_can_be_ignored_and_undone() {
    let mut c = seeded();
    typed(&mut c, "run a workflow");
    assert_eq!(c.hint().map(|h| h.1), Some(rules::HintState::Active));
    c.dismiss_hint();
    assert_eq!(c.hint().map(|h| h.1), Some(rules::HintState::Ignored));
    c.restore_hint();
    assert_eq!(c.hint().map(|h| h.1), Some(rules::HintState::Active));
    c.dismiss_hint();
    c.submit(&view(false));
    typed(&mut c, "another workflow");
    assert_eq!(c.hint().map(|h| h.1), Some(rules::HintState::Active));
}

#[test]
fn prompt_color_is_per_session() {
    let mut c = seeded_to("a", "");
    c.set_prompt_color(Some(PromptColor::Blue));
    assert_eq!(c.prompt_color(), Some(PromptColor::Blue));
    seed(&mut c, "b", "");
    assert_eq!(c.prompt_color(), None);
}

#[test]
fn deleting_an_image_token_drops_its_image() {
    let mut c = seeded();
    let img = AttachedImage {
        id: "i".into(),
        ordinal: 1.0,
        data: "AAAA".into(),
        media_type: "image/png".into(),
    };
    c.inject("see [Image #1] here", vec![img], false);
    assert_eq!(c.images().len(), 1);
    c.edited("see [Image #1 here", 13, false);
    assert!(c.images().is_empty());
    assert_eq!(c.value(), "see ");
}

#[test]
fn session_view_reads_the_chat_state() {
    let mut s = ChatState::new("tab");
    s.session_id = Some("x".into());
    s.ready = true;
    s.pending = true;
    s.queue = vec![json!({"id": "q", "text": "later", "flags": {}})];
    s.sdk_queued_turns = json!(2);
    s.prompt_suggestions = vec!["next?".into()];
    let v = SessionView::of(&s);
    assert_eq!(v.session_id.as_deref(), Some("x"));
    assert!(v.ready && v.pending && !v.send_disabled);
    assert_eq!(
        v.queue,
        vec![QueuedRow {
            id: "q".into(),
            text: "later".into(),
            held_by_stop: false,
        }]
    );
    assert_eq!(v.sdk_queued_turns, 2.0);
    assert_eq!(v.suggestions, vec!["next?".to_owned()]);
}

/// `/plan <text>` sends the text once the session is in plan mode; else it
/// is back in the box, and after a tab switch in its session's draft.
#[test]
fn plan_with_text_sends_it_once_the_mode_is_on() {
    const TYPED: &str = "/plan write the tests first";
    let ask = |c: &mut Composer| {
        typed(c, TYPED);
        let outs = c.submit(&view(false));
        assert_eq!(calls(&outs), [&SessionCall::EnterPlan]);
        assert_eq!(c.value(), "");
        outs.iter()
            .find_map(|o| match o {
                Out::Call { token, .. } => *token,
                _ => None,
            })
            .expect("it waits for the answer")
    };
    let mut c = seeded();
    let token = ask(&mut c);
    let outs = c.call_resolved(token, Some(json!({ "ok": true })), 0.0);
    assert!(matches!(
        calls(&outs)[..],
        [SessionCall::Send { text, .. }] if text == "write the tests first"
    ));
    let mut c = seeded();
    let token = ask(&mut c);
    let no = json!({ "ok": false, "error": "offline" });
    let outs = c.call_resolved(token, Some(no), 0.0);
    assert!(calls(&outs).is_empty());
    assert_eq!(c.value(), TYPED);
    // At a quit it isn't sent, whatever the answer.
    let mut c = seeded();
    let token = ask(&mut c);
    for answer in [
        None,
        Some(json!({ "ok": true })),
        Some(json!({ "ok": false })),
    ] {
        let (_, what) = c.outgoing(token).unwrap();
        let (text, _) = what.to_save(answer.as_ref()).expect("kept");
        assert_eq!(text, TYPED);
    }
    c.remount();
    let outs = c.call_resolved(token, Some(json!({ "ok": true })), 0.0);
    assert!(calls(&outs).is_empty());
    assert!(
        outs.iter().any(|o| matches!(o, Out::SaveToDraft { .. })),
        "{outs:?}"
    );
}

// ------------------------------------------------------------ U07c

fn send_call(outs: &[Out]) -> (String, Vec<AttachedImage>, claudius_client::queue::SendOpts) {
    calls(outs)
        .into_iter()
        .find_map(|c| match c {
            SessionCall::Send { text, images, opts } => {
                Some((text.clone(), images.clone(), opts.clone()))
            }
            _ => None,
        })
        .expect("a send")
}

/// Pastes `text` at the end of the box as the editor does when the model
/// leaves the paste to it (or inserts what the model hands back).
fn paste(c: &mut Composer, text: &str) -> PasteOutcome {
    let n = c.value().len();
    let o = c.paste_text(text, Selection { start: n, end: n });
    let landed = o.insert.clone().unwrap_or_else(|| text.to_owned());
    let next = format!("{}{landed}", c.value());
    let at = next.len();
    c.edited(&next, at, false);
    o
}

fn big_paste() -> String {
    "line one\nline two\nline three\nline four".to_owned()
}

fn image(data: &str) -> Incoming {
    Incoming::Image {
        path: None,
        name: "shot.png".into(),
        media_type: "image/png".into(),
        size: data.len() as u64,
        data: Some(data.into()),
    }
}

fn env() -> claudius_client::env::FixedEnv {
    claudius_client::env::FixedEnv::new(0.0)
}

#[test]
fn a_large_paste_goes_out_as_an_inline_paste() {
    let mut c = seeded();
    typed(&mut c, "see: ");
    let o = paste(&mut c, &big_paste());
    assert_eq!(o.insert, None, "a clean paste is the editor's");
    assert_eq!(
        c.paste_ranges(),
        &[PasteRange {
            start: 5,
            end: 5 + big_paste().len()
        }]
    );
    let o = press(&mut c, enter(), &view(false));
    let (text, _, opts) = send_call(&o.out);
    assert_eq!(text, format!("see: {}", big_paste()));
    assert_eq!(opts.inline_pastes, vec![big_paste()]);
    assert!(c.paste_ranges().is_empty(), "the send resets the ranges");
}

#[test]
fn a_small_paste_is_typed_text() {
    let mut c = seeded();
    paste(&mut c, "two\nlines");
    assert!(c.paste_ranges().is_empty());
    let o = press(&mut c, enter(), &view(false));
    assert!(send_call(&o.out).2.inline_pastes.is_empty());
}

#[test]
fn an_edit_inside_a_paste_cuts_it_in_two() {
    let mut c = seeded();
    paste(&mut c, &big_paste());
    // Type `X` after "line one".
    let v = c.value().to_owned();
    let next = format!("{}X{}", &v[..8], &v[8..]);
    c.edited(&next, 9, false);
    assert_eq!(
        c.paste_ranges(),
        &[
            PasteRange { start: 0, end: 8 },
            PasteRange {
                start: 9,
                end: big_paste().len() + 1
            }
        ]
    );
    let o = press(&mut c, enter(), &view(false));
    // Two pieces, not touching: each goes, trimmed.
    assert_eq!(
        send_call(&o.out).2.inline_pastes,
        vec![
            "line one".to_owned(),
            "\nline two\nline three\nline four".trim().to_owned()
        ]
    );
}

#[test]
fn a_paste_with_hidden_characters_is_taken_over_cleaned() {
    let mut c = seeded();
    let o = paste(&mut c, "a\u{200b}b");
    assert_eq!(o.insert.as_deref(), Some("ab"));
    assert_eq!(c.value(), "ab");
    assert_eq!(c.invisible_notice(), Some("Removed 1 hidden character"));
    assert!(o.out.iter().any(|o| matches!(o, Out::SetTimer { .. })));
}

#[test]
fn a_crlf_paste_lands_with_lf_line_breaks_and_is_marked() {
    let mut c = seeded();
    let o = paste(&mut c, "a\r\nb\r\nc\r\nd");
    assert_eq!(o.insert.as_deref(), Some("a\nb\nc\nd"));
    assert_eq!(c.paste_ranges(), &[PasteRange { start: 0, end: 7 }]);
    assert_eq!(c.invisible_notice(), None);
}

#[test]
fn a_cleared_paste_comes_back_marked_with_up() {
    let mut c = seeded();
    paste(&mut c, &big_paste());
    let k = with("c", |k| k.ctrl = true);
    press(&mut c, k, &view(false));
    assert_eq!(c.value(), "");
    assert!(c.paste_ranges().is_empty());
    press(&mut c, Key::named("ArrowUp"), &view(false));
    assert_eq!(c.value(), big_paste());
    let o = press(&mut c, enter(), &view(false));
    assert_eq!(send_call(&o.out).2.inline_pastes, vec![big_paste()]);
}

#[test]
fn an_undelivered_send_comes_back_with_its_paste_ranges() {
    let mut c = seeded();
    paste(&mut c, &big_paste());
    let o = press(&mut c, enter(), &view(false));
    let t = token(&o.out);
    c.call_resolved(t, Some(json!({"ok": false, "error": "network"})), 0.0);
    assert_eq!(c.value(), big_paste());
    assert_eq!(
        c.paste_ranges(),
        &[PasteRange {
            start: 0,
            end: big_paste().len()
        }]
    );
}

#[test]
fn a_slash_command_carries_no_inline_pastes() {
    let mut c = seeded();
    typed(&mut c, "/compact ");
    paste(&mut c, &big_paste());
    let o = press(&mut c, enter(), &view(false));
    let (text, _, opts) = send_call(&o.out);
    assert!(text.starts_with("/compact"));
    assert!(opts.as_slash_command);
    assert!(opts.inline_pastes.is_empty());
}

#[test]
fn attached_images_get_tokens_at_the_caret_in_order() {
    let mut c = seeded();
    typed(&mut c, "hello world");
    let o = c.ingest(vec![image("AAAA"), image("BBBB")], 5, &mut env());
    assert_eq!(c.value(), "hello[Image #1] [Image #2]  world");
    assert_eq!(c.caret(), 5 + "[Image #1] [Image #2] ".len());
    let ords: Vec<f64> = c.images().iter().map(|i| i.ordinal).collect();
    assert_eq!(ords, vec![1.0, 2.0]);
    assert_eq!(c.images()[0].data.as_ref(), "AAAA");
    assert_eq!(c.images()[1].media_type, "image/png");
    assert_ne!(c.images()[0].id, c.images()[1].id);
    // The draft save sees it.
    assert!(o.iter().any(|o| matches!(o, Out::SetTimer { .. })));
}

#[test]
fn an_oversized_image_is_named_and_not_attached() {
    let mut c = seeded();
    let big = Incoming::Image {
        path: None,
        name: "huge.png".into(),
        media_type: "image/png".into(),
        size: intake::MAX_IMAGE_BYTES + 1,
        data: None,
    };
    let o = c.ingest(vec![big, image("AAAA")], 0, &mut env());
    assert_eq!(
        o.first(),
        Some(&Out::Notice(
            "\u{201c}huge.png\u{201d} is too large to attach (max 20 MB).".into()
        ))
    );
    assert_eq!(c.images().len(), 1);
    assert_eq!(c.value(), "[Image #1] ");
}

#[test]
fn an_unreadable_image_is_skipped_quietly() {
    let mut c = seeded();
    let empty = Incoming::Image {
        path: None,
        name: "empty.png".into(),
        media_type: "image/png".into(),
        size: 0,
        data: None,
    };
    let o = c.ingest(vec![empty], 0, &mut env());
    assert!(!o.iter().any(|o| matches!(o, Out::Notice(_))));
    assert!(c.images().is_empty());
    assert_eq!(c.value(), "");
}

#[test]
fn other_files_become_mentions_relative_to_the_workspace() {
    let mut c = seeded();
    let mut v = view(false);
    v.cwd = Some("/w/proj/".into());
    c.observe(&v);
    typed(&mut c, "look at");
    let files = vec![
        Incoming::File {
            path: Some("/w/proj/src/a.rs".into()),
            name: "a.rs".into(),
        },
        Incoming::File {
            path: Some("/tmp/x.txt".into()),
            name: "x.txt".into(),
        },
        Incoming::File {
            path: None,
            name: "y.md".into(),
        },
    ];
    c.ingest(files, 0, &mut env());
    assert_eq!(c.value(), "look at @src/a.rs @/tmp/x.txt @y.md ");
    assert!(c.images().is_empty());
}

#[test]
fn images_and_files_together_tokens_then_mentions() {
    let mut c = seeded();
    let files = vec![
        Incoming::File {
            path: Some("/tmp/x.txt".into()),
            name: "x.txt".into(),
        },
        image("AAAA"),
    ];
    c.ingest(files, 0, &mut env());
    assert_eq!(c.value(), "[Image #1] @/tmp/x.txt ");
    assert_eq!(c.caret(), "[Image #1] ".len());
}

#[test]
fn removing_a_chip_drops_the_image_and_its_token() {
    let mut c = seeded();
    typed(&mut c, "a  b");
    c.ingest(vec![image("AAAA"), image("BBBB")], 2, &mut env());
    assert_eq!(c.value(), "a [Image #1] [Image #2]  b");
    let id = c.images()[0].id.clone();
    let o = c.remove_image(&id);
    assert_eq!(c.value(), "a [Image #2]  b");
    assert_eq!(c.images().len(), 1);
    assert_eq!(c.images()[0].ordinal, 2.0);
    assert!(o.iter().any(|o| matches!(o, Out::SetTimer { .. })));
    // An unknown id does nothing.
    assert!(c.remove_image("nope").is_empty());
    assert_eq!(c.value(), "a [Image #2]  b");
}

#[test]
fn images_go_out_with_the_send_and_the_next_prompt_numbers_from_one() {
    let mut c = seeded();
    typed(&mut c, "what is this");
    c.ingest(vec![image("AAAA")], 0, &mut env());
    let o = press(&mut c, enter(), &view(false));
    let (text, images, _) = send_call(&o.out);
    assert_eq!(text, "[Image #1] what is this");
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].data.as_ref(), "AAAA");
    assert!(c.images().is_empty());
    c.ingest(vec![image("CCCC")], 0, &mut env());
    assert_eq!(c.images()[0].ordinal, 1.0);
}

#[test]
fn an_image_only_send_goes_out_and_skips_slash_routing() {
    let mut c = seeded();
    c.ingest(vec![image("AAAA")], 0, &mut env());
    typed(&mut c, "/compact");
    // The edit dropped the token, so the image went with it.
    assert!(c.images().is_empty());
    let mut c = seeded();
    typed(&mut c, "/compact ");
    c.ingest(vec![image("AAAA")], 9, &mut env());
    let o = press(&mut c, enter(), &view(false));
    let (text, images, opts) = send_call(&o.out);
    assert_eq!(text, "/compact [Image #1]");
    assert_eq!(images.len(), 1);
    assert!(!opts.as_slash_command, "images skip the slash routing");
}

// ------------------------------------------------------------ dictation

fn said(ty: &str, text: &str) -> voice::StreamEvent {
    voice::StreamEvent::Message {
        event_type: "message".into(),
        data: json!({"type": ty, "data": text}).to_string(),
    }
}

fn voice_outs(outs: &[Out]) -> Vec<&voice::VoiceOut> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Voice(v) => Some(v),
            _ => None,
        })
        .collect()
}

/// The mic clicked in `c` (dictation session `v1`) and the upstream ready.
fn dictating(c: &mut Composer) -> Vec<Out> {
    let mut outs = c.toggle_voice("v1".into(), "en");
    outs.extend(c.voice_stream(
        "v1",
        voice::StreamEvent::Message {
            event_type: "ready".into(),
            data: String::new(),
        },
    ));
    outs
}

#[test]
fn the_mic_opens_the_stream_then_asks_for_the_microphone() {
    // toggleVoice (PromptInput.tsx:811) → start() (useVoice.ts:234).
    let mut c = seeded();
    let outs = c.toggle_voice("v1".into(), "en");
    assert_eq!(
        voice_outs(&outs),
        vec![
            &voice::VoiceOut::OpenStream {
                session_id: "v1".into(),
                url: "/api/voice/stream?id=v1&lang=en".into(),
            },
            &voice::VoiceOut::StartCapture {
                session_id: "v1".into()
            },
        ]
    );
    assert!(c.voice().listening());
    c.voice_capture_started("v1");
    // The second click stops: the mic and a close POST, the stream kept
    // for the final transcript; the button stays "listening" until the
    // upstream's close tears down (useVoice.ts:454).
    let outs = c.toggle_voice("v2".into(), "en");
    assert_eq!(
        voice_outs(&outs),
        vec![
            &voice::VoiceOut::StopCapture,
            &voice::VoiceOut::PostClose {
                session_id: "v1".into(),
                url: "/api/voice/close?id=v1".into(),
                drain: true,
            },
        ]
    );
    assert!(c.voice().listening());
    c.voice_stream("v1", said("TranscriptText", "done"));
    assert_eq!(c.value(), "done");
    c.voice_stream(
        "v1",
        voice::StreamEvent::Message {
            event_type: "close".into(),
            data: r#"{"code":1000}"#.into(),
        },
    );
    assert!(!c.voice().listening());
    assert_eq!(c.voice().footer_notice(), None);
}

#[test]
fn a_transcript_joins_the_text_typed_before_the_mic() {
    // PromptInput.tsx:796-806, :813: the box's text is the base; an interim
    // shows after it and a space, a final one is appended to it.
    let mut c = seeded_to("s1", "draft");
    dictating(&mut c);
    assert_eq!(c.dictation_base(), "draft");
    c.voice_stream("v1", said("TranscriptInterim", "hel"));
    assert_eq!(c.value(), "draft hel");
    let outs = c.voice_stream("v1", said("TranscriptText", "hello"));
    assert_eq!(c.value(), "draft hello");
    // The caret at the end, as setting a textarea's value leaves it.
    assert_eq!(c.caret(), "draft hello".len());
    // The debounced draft save follows the write.
    timer(&outs);
    c.voice_stream("v1", said("TranscriptInterim", "wor"));
    assert_eq!(c.value(), "draft hello wor");
    c.voice_stream("v1", said("TranscriptText", "world"));
    assert_eq!(c.value(), "draft hello world");
    assert_eq!(c.dictation_base(), "draft hello world");
}

#[test]
fn dictation_counts_as_typing_so_a_late_seed_does_not_overwrite_it() {
    // PromptInput.tsx:797: "Dictation bypasses the textarea's onChange, so
    // flag activity here too" (the seed skips a box the user typed in,
    // :700).
    let mut c = Composer::new();
    let outs = c.bind(Some("s1"));
    let seed_id = reqs(&outs)
        .iter()
        .find(|r| r.url.ends_with("/prompt-draft"))
        .map(|r| r.id)
        .expect("the seed GET");
    dictating(&mut c);
    c.voice_stream("v1", said("TranscriptText", "spoken"));
    c.fetch_settled(seed_id, &ok(r#"{"text":"saved","images":[]}"#));
    assert_eq!(c.value(), "spoken");
}

#[test]
fn dictation_ends_with_the_chat_it_was_started_in() {
    // GF411: the words said so far are A's draft; B's box and draft are its
    // own, whatever the stream still brings.
    let mut c = seeded_to("a", "typed");
    dictating(&mut c);
    c.voice_stream("v1", said("TranscriptText", "spoken"));
    let outs = seed(&mut c, "b", "for b");
    assert!(!c.voice().listening());
    assert!(voice_outs(&outs).contains(&&voice::VoiceOut::ReleaseCapture));
    let saved: Vec<_> = reqs(&outs)
        .into_iter()
        .filter(|r| r.method != "GET")
        .collect();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert!(saved[0].url.contains("/a/"));
    assert!(saved[0].body.as_deref().unwrap().contains("typed spoken"));
    let late = c.voice_stream("v1", said("TranscriptText", "more"));
    assert!(late.is_empty(), "{late:?}");
    assert_eq!(c.value(), "for b");
    assert_eq!(c.dictation_base(), "");
}

#[test]
fn a_mistyped_command_stays_in_the_box() {
    // GF1076.
    let view = SessionView {
        ready: true,
        ..SessionView::default()
    };
    for text in ["/compct keep the API notes", "/tmp is full, clean it"] {
        let mut c = seeded();
        typed(&mut c, text);
        let outs = c.submit(&view);
        assert_eq!(c.value(), text);
        assert!(
            calls(&outs).is_empty() && reqs(&outs).is_empty(),
            "{outs:?}"
        );
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Notice(n) if n.starts_with("Unknown command")))
        );
    }
    // Another letter case names the one command there is.
    let mut c = seeded();
    typed(&mut c, "/Compact keep the API notes");
    let outs = c.submit(&view);
    assert_eq!(
        sent_text(&outs).as_deref(),
        Some("/compact keep the API notes")
    );
    assert_eq!(c.value(), "");
}

#[test]
fn a_send_stops_dictation_and_keeps_trailing_words() {
    // CC 2.1.335: Send while dictating holds the send, stops the mic keeping
    // the stream open for trailing words, and dispatches once the stream closes.
    let mut c = seeded();
    dictating(&mut c);
    c.voice_capture_started("v1");
    c.voice_stream("v1", said("TranscriptText", "hello"));
    let outs = c.submit(&view(false));
    assert!(sent_text(&outs).is_none(), "held while waiting for tail");
    assert!(c.voice_send_held());
    assert_eq!(
        voice_outs(&outs),
        vec![
            &voice::VoiceOut::StopCapture,
            &voice::VoiceOut::PostClose {
                session_id: "v1".into(),
                url: "/api/voice/close?id=v1".into(),
                drain: true,
            },
        ]
    );
    // Final trailing word arrives before close.
    c.voice_stream("v1", said("TranscriptText", "world"));
    let close_outs = c.voice_stream(
        "v1",
        voice::StreamEvent::Message {
            event_type: "close".into(),
            data: r#"{"code":1000}"#.into(),
        },
    );
    assert_eq!(sent_text(&close_outs).as_deref(), Some("hello world"));
    assert!(!c.voice().listening());
    assert!(!c.voice_send_held());
    assert_eq!(c.dictation_base(), "");
    c.voice_stream("v1", said("TranscriptText", "late"));
    assert_eq!(c.value(), "");
}

#[test]
fn a_send_that_bounces_keeps_dictating() {
    // PromptInput.tsx:1408: a send held for invisible-character review keeps
    // dictating (delivered via transcript since manual typing stops dictation).
    let mut c = seeded();
    dictating(&mut c);
    c.voice_stream("v1", said("TranscriptText", "a\u{200B}\u{202E}b"));
    let outs = c.submit(&view(false));
    assert!(sent_text(&outs).is_none());
    assert!(voice_outs(&outs).is_empty(), "{outs:?}");
    assert!(c.voice().listening());
    // A disabled send changes nothing either (:1345).
    let disabled = SessionView {
        send_disabled: true,
        ..view(false)
    };
    assert!(c.submit(&disabled).is_empty());
    assert!(c.voice().listening());
}

#[test]
fn a_bash_command_stops_dictation_and_so_does_the_sudo_card() {
    // CC 2.1.335: submitting `!` while dictating holds until stream close, then runs bash/sudo.
    let mut c = seeded();
    dictating(&mut c);
    c.voice_stream("v1", said("TranscriptText", "!ls"));
    let outs = c.submit(&view(false));
    assert!(c.voice_send_held());
    assert!(voice_outs(&outs).contains(&&voice::VoiceOut::StopCapture));
    let close_outs = c.voice_stream(
        "v1",
        voice::StreamEvent::Message {
            event_type: "close".into(),
            data: r#"{"code":1000}"#.into(),
        },
    );
    assert!(voice_outs(&close_outs).contains(&&voice::VoiceOut::CloseStream));
    assert!(!c.voice().listening());
    let mut c = seeded();
    dictating(&mut c);
    c.voice_stream("v1", said("TranscriptText", "!sudo ls"));
    c.submit(&view(false));
    let close_outs = c.voice_stream(
        "v1",
        voice::StreamEvent::Message {
            event_type: "close".into(),
            data: r#"{"code":1000}"#.into(),
        },
    );
    assert!(c.sudo_prompt().is_some());
    assert!(voice_outs(&close_outs).contains(&&voice::VoiceOut::CloseStream));
    assert_eq!(c.dictation_base(), "");
}

#[test]
fn submit_dismisses_the_self_stop_notice() {
    // PromptInput.tsx:1033: the notice is about the draft being sent now.
    let mut c = seeded();
    dictating(&mut c);
    c.voice_stream(
        "v1",
        voice::StreamEvent::Message {
            event_type: "close".into(),
            data: r#"{"code":1006,"reason":""}"#.into(),
        },
    );
    assert!(c.voice().footer_notice().is_some());
    typed(&mut c, "hi");
    c.submit(&view(false));
    assert_eq!(c.voice().footer_notice(), None);
}

#[test]
fn a_bounced_send_restored_into_the_box_is_the_next_dictations_base() {
    // :1227-1230: the send failed and its text came back; a dictation
    // started meanwhile appends to the restored message.
    let mut c = seeded();
    typed(&mut c, "hello");
    let outs = c.submit(&view(false));
    let t = token(&outs);
    dictating(&mut c);
    assert_eq!(c.dictation_base(), "");
    c.call_resolved(t, Some(json!({"ok": false, "error": "boom"})), 10_000.0);
    assert_eq!(c.value(), "hello");
    assert_eq!(c.dictation_base(), "hello");
    c.voice_stream("v1", said("TranscriptText", "again"));
    assert_eq!(c.value(), "hello again");
}

#[test]
fn unmount_tears_dictation_down() {
    // useVoice.ts:497: the unmount cleanup; no close POST.
    let mut c = seeded();
    dictating(&mut c);
    let outs = c.unmount(false);
    assert_eq!(
        voice_outs(&outs),
        vec![
            &voice::VoiceOut::ReleaseCapture,
            &voice::VoiceOut::CloseStream
        ]
    );
    assert!(!c.voice().listening());
}

#[test]
fn an_image_at_exactly_the_limit_is_attached() {
    let mut c = seeded();
    let at_limit = Incoming::Image {
        path: None,
        name: "edge.png".into(),
        media_type: "image/png".into(),
        size: intake::MAX_IMAGE_BYTES,
        data: Some("AAAA".into()),
    };
    let o = c.ingest(vec![at_limit], 0, &mut env());
    assert!(!o.iter().any(|o| matches!(o, Out::Notice(_))));
    assert_eq!(c.images().len(), 1);
}

#[test]
fn an_attach_counts_as_typing_so_a_late_seed_keeps_it() {
    let mut c = Composer::new();
    let outs = c.bind(Some("s1"));
    let seed_id = reqs(&outs)
        .iter()
        .find(|r| r.url.ends_with("/prompt-draft") && r.method == "GET")
        .map(|r| r.id)
        .unwrap();
    c.ingest(vec![image("AAAA")], 0, &mut env());
    c.fetch_settled(seed_id, &ok(r#"{"text":"old draft","images":[]}"#));
    assert_eq!(c.value(), "[Image #1] ");
    assert_eq!(c.images().len(), 1);
}

#[test]
fn a_typed_repeat_lands_where_the_caret_says() {
    // `a` + a pasted `a\n\n\n`, then an `a` typed at the very start: the
    // caret puts the edit before the paste, which shifts whole.
    let mut c = seeded();
    typed(&mut c, "a");
    paste(&mut c, "a\n\n\n");
    assert_eq!(c.paste_ranges(), &[PasteRange { start: 1, end: 5 }]);
    c.edited("aaa\n\n\n", 1, false);
    assert_eq!(c.paste_ranges(), &[PasteRange { start: 2, end: 6 }]);
}

#[test]
fn a_model_write_diffs_with_the_caret_at_the_end() {
    // A paste ending in `@x `, then a dropped `x` appended: the browser put
    // the caret at the end setting the value, so the insertion lands after
    // the paste rather than inside it.
    let mut c = seeded();
    let mut v = view(false);
    v.cwd = Some("/w".into());
    c.observe(&v);
    let p = "one\ntwo\nthree\nsee @x ";
    paste(&mut c, p);
    let n = p.len();
    assert_eq!(c.paste_ranges(), &[PasteRange { start: 0, end: n }]);
    c.ingest(
        vec![Incoming::File {
            path: Some("/w/x".into()),
            name: "x".into(),
        }],
        n,
        &mut env(),
    );
    assert_eq!(c.value(), format!("{p}@x "));
    assert_eq!(c.paste_ranges(), &[PasteRange { start: 0, end: n }]);
}

// ------------------------------------ the cleared-from banner (U07j)

fn notices(outs: &[Out]) -> Vec<&str> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Notice(n) => Some(n.as_str()),
            _ => None,
        })
        .collect()
}

fn hosts(outs: &[Out]) -> Vec<&dispatch::Host> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Host(h) => Some(h),
            _ => None,
        })
        .collect()
}

#[test]
fn the_banner_s_rewind_forgets_navigates_and_toasts() {
    // ChatSurface.tsx:2673: setClearedFromSessionId(null), removeItem,
    // router.push(`/?session=${encodeURIComponent(target)}`), the toast.
    let mut c = seeded_to("s2", "");
    c.cleared_from.insert("s2", "old one/1");
    let outs = c.rewind_cleared();
    assert_eq!(
        hosts(&outs),
        [&dispatch::Host::Navigate("/?session=old%20one%2F1".into())]
    );
    assert_eq!(notices(&outs), ["Resuming previous session\u{2026}"]);
    assert_eq!(c.cleared_from("s2"), None);
    // Only the router and the toast: nothing reaches the session.
    assert_eq!(outs.len(), 2, "{outs:?}");
}

#[test]
fn the_banner_s_rewind_with_no_cleared_from_does_nothing() {
    // `if (!clearedFromSessionId) return;`
    let mut c = seeded_to("s2", "");
    c.cleared_from.insert("s3", "s1");
    assert!(c.rewind_cleared().is_empty());
    assert_eq!(
        c.cleared_from("s3").as_deref(),
        Some("s1"),
        "another session's stays"
    );
    // Unbound: no session, no cleared-from.
    let mut c = Composer::new();
    c.cleared_from.insert("s2", "s1");
    assert!(c.rewind_cleared().is_empty());
    assert_eq!(c.cleared_from("s2").as_deref(), Some("s1"));
}

#[test]
fn the_banner_s_dismiss_forgets_the_bound_session_s_only() {
    // ChatSurface.tsx:2683: setClearedFromSessionId(null) and the bound
    // session's key removed; no navigation.
    let mut c = seeded_to("s2", "");
    c.cleared_from.insert("s2", "s1");
    c.cleared_from.insert("s3", "s1");
    c.dismiss_cleared();
    assert_eq!(c.cleared_from("s2"), None);
    assert_eq!(c.cleared_from("s3").as_deref(), Some("s1"));
    let mut unbound = Composer::new();
    unbound.cleared_from.insert("s2", "s1");
    unbound.dismiss_cleared();
    assert_eq!(unbound.cleared_from("s2").as_deref(), Some("s1"));
}

#[test]
fn the_header_s_clear_makes_a_session_that_remembers_this_one() {
    // ChatSurface.tsx:2481: createNewSession().then((newId) => { if (oldId
    // && newId) { setItem(`cleared:${newId}`, oldId); setClearedFrom(oldId) }})
    // with no toast (only `/clear` toasts).
    let mut c = seeded_to("s1", "");
    let outs = c.clear_session();
    assert_eq!(calls(&outs), [&SessionCall::CreateNewSession]);
    assert!(notices(&outs).is_empty());
    let t = token(&outs);
    let more = c.call_resolved(t, Some(json!("s9")), 0.0);
    assert!(notices(&more).is_empty());
    assert_eq!(c.cleared_from("s9").as_deref(), Some("s1"));
    // A create that failed (`null`) remembers nothing.
    let store = Arc::new(MemSessionStorage::default());
    c.set_session_storage(store.clone());
    let outs = c.clear_session();
    c.call_resolved(token(&outs), Some(Value::Null), 0.0);
    assert_eq!(store.items_sorted(), []);
    // Unbound (`oldId` null): the session is still made, nothing remembered.
    let mut c = Composer::new();
    let outs = c.clear_session();
    assert_eq!(calls(&outs), [&SessionCall::CreateNewSession]);
    c.call_resolved(token(&outs), Some(json!("s9")), 0.0);
    assert_eq!(c.cleared_from("s9"), None);
}

#[test]
fn cleared_from_lives_in_the_window_s_storage_under_cleared_id() {
    // U07k: `sessionStorage.setItem(`cleared:${newId}`, oldId)` (:1226,
    // :2499), read on bind (:337), removed on rewind / dismiss (:2678,
    // :2686); a composer made later over the same storage reads it.
    let store = Arc::new(MemSessionStorage::default());
    let mut c = seeded_to("s1", "");
    c.set_session_storage(store.clone());
    let outs = c.clear_session();
    c.call_resolved(token(&outs), Some(json!("s9")), 0.0);
    assert_eq!(store.items_sorted(), [("cleared:s9".into(), "s1".into())]);
    let mut again = seeded_to("s9", "");
    assert_eq!(again.cleared_from("s9"), None, "its own storage is empty");
    again.set_session_storage(store.clone());
    assert_eq!(again.cleared_from("s9").as_deref(), Some("s1"));
    again.dismiss_cleared();
    assert_eq!(store.items_sorted(), []);
    assert_eq!(c.cleared_from("s9"), None, "one storage, both composers");
    // The rewind removes it too.
    store.set_item("cleared:s9", "s1");
    again.rewind_cleared();
    assert_eq!(store.items_sorted(), []);
}

#[test]
fn append_joins_with_newline_unless_empty_or_already_ending_with_newline() {
    // Empty draft: sets directly with no leading newline.
    let mut c = seeded();
    c.append("first selection");
    assert_eq!(c.value(), "first selection");
    assert_eq!(c.caret(), "first selection".len());
    assert!(c.take_focus_request());

    // Non-empty draft without trailing `\n`: inserts a `\n` separator.
    c.append("second selection");
    assert_eq!(c.value(), "first selection\nsecond selection");
    assert_eq!(c.caret(), c.value().len());
    assert!(c.take_focus_request());

    // Draft already ending with `\n`: appends directly without doubling `\n`.
    typed(&mut c, "line one\n");
    c.append("line two");
    assert_eq!(c.value(), "line one\nline two");
    assert_eq!(c.caret(), c.value().len());
}

#[test]
fn append_preserves_images_and_does_not_stash_cleared_draft() {
    let mut c = seeded();
    let img = AttachedImage {
        id: "img-1".into(),
        ordinal: 1.0,
        data: "AA==".into(),
        media_type: "image/png".into(),
    };
    c.inject("see [Image #1]", vec![img.clone()], false);
    c.append("extra context");
    assert_eq!(c.value(), "see [Image #1]\nextra context");
    assert_eq!(c.images().len(), 1);
    assert_eq!(c.images()[0].id, img.id);

    // Append before the first seed still counts as typed (not clobbered by empty seed).
    let mut c = Composer::new();
    c.append("early selection");
    let outs = c.bind(Some("s1"));
    c.fetch_settled(reqs(&outs)[0].id, &ok(r#"{"text":""}"#));
    assert_eq!(c.value(), "early selection");
}

// ------------------------------------------- /goal with an image (CC 2.1.354)

fn goal_image() -> AttachedImage {
    AttachedImage {
        id: "g".into(),
        ordinal: 1.0,
        data: "AAAA".into(),
        media_type: "image/png".into(),
    }
}

/// `/goal match it [Image #1]` submitted with its image: the `setGoal`
/// call's token and the outs.
fn submit_goal_with_image(c: &mut Composer) -> (u64, Vec<Out>) {
    c.inject("/goal match it [Image #1]", vec![goal_image()], false);
    let outs = c.submit(&view(false));
    assert_eq!(
        calls(&outs),
        [&SessionCall::SetGoal {
            text: "match it".into()
        }]
    );
    assert_eq!(c.value(), "");
    assert!(c.images().is_empty());
    (token(&outs), outs)
}

#[test]
fn a_goal_with_an_image_sends_the_image_once_the_goal_is_set() {
    let mut c = seeded();
    let (t, _) = submit_goal_with_image(&mut c);
    let outs = c.call_resolved(t, Some(json!({"ok": true})), 0.0);
    assert!(outs.contains(&Out::Notice("Goal set \u{2014} starting Claude".into())));
    let send = outs
        .iter()
        .find_map(|o| match o {
            Out::Call {
                token: Some(t),
                call: SessionCall::Send { text, images, opts },
            } => Some((*t, text.clone(), images.clone(), opts.clone())),
            _ => None,
        })
        .expect("the send, waited on");
    assert_eq!(send.1, "match it [Image #1]");
    assert_eq!(send.2, vec![goal_image()]);
    assert!(send.3.from_goal && send.3.reports_failure_inline);
    // Undelivered, the prompt and its image go back in the box.
    c.call_resolved(send.0, Some(json!({"ok": false, "error": "network"})), 0.0);
    assert_eq!(c.value(), "/goal match it [Image #1]");
    assert_eq!(c.images(), [goal_image()]);
}

#[test]
fn a_failed_goal_with_an_image_comes_back_to_the_box() {
    let mut c = seeded();
    let (t, _) = submit_goal_with_image(&mut c);
    let outs = c.call_resolved(t, Some(json!({"ok": false, "error": "http 500"})), 0.0);
    assert!(outs.contains(&Out::Notice("Goal failed: http 500".into())));
    assert!(calls(&outs).is_empty(), "no send");
    assert_eq!(c.value(), "/goal match it [Image #1]");
    assert_eq!(c.images(), [goal_image()]);
    assert_eq!(
        c.send_failed_notice(),
        Some("Message not sent \u{2014} it's back in the box.")
    );
}

#[test]
fn a_goal_set_after_a_session_switch_sends_nothing() {
    let mut c = seeded_to("a", "");
    let (t, _) = submit_goal_with_image(&mut c);
    seed(&mut c, "b", "");
    let outs = c.call_resolved(t, Some(json!({"ok": true})), 0.0);
    assert!(
        !calls(&outs)
            .iter()
            .any(|c| matches!(c, SessionCall::Send { .. })),
        "the goal's send is refused once another session is bound"
    );
}

/// GF355: a command menu's reply, and a draft's, with half an emoji.
#[test]
fn half_an_emoji_in_a_reply_is_read() {
    let body = r#"{"commands":[{"name":"ship","description":"go \ud83d"}],"n":1e400}"#;
    let v = ok_json(&ok(body)).unwrap().unwrap();
    assert_eq!(v["commands"][0]["description"], "go \u{fffd}");
    assert_eq!(menus::json_or_empty(body), v);
    assert_eq!(menus::json_or_empty("{"), serde_json::json!({}));
}

#[test]
fn a_held_enter_repeats_line_breaks_and_lists_but_never_sends() {
    // CC 2.1.330; `applyEnter`'s order.
    let held = |shift| {
        with("Enter", |k| {
            k.repeat = true;
            k.shift = shift;
        })
    };
    let mut c = seeded_to("s1", "ship it");
    let o = press(&mut c, held(false), &view(false));
    assert!(o.handled && o.out.is_empty());
    assert_eq!(c.value(), "ship it");
    // Shift+Enter's repeat is the editor's.
    assert!(!press(&mut c, held(true), &view(false)).handled);
    typed(&mut c, "- one");
    for _ in 0..2 {
        assert!(press(&mut c, held(false), &view(false)).handled);
    }
    assert_eq!(c.value(), "- one\n", "a bullet, then the empty one ends it");
}

#[test]
fn clearing_the_box_ends_dictation_and_its_held_send() {
    // `clearInput` (PromptInput.tsx:1258, CC 2.1.335).
    let ctrl_c = || {
        with("c", |k| {
            k.code = "KeyC".into();
            k.ctrl = true;
        })
    };
    for (held, escape) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut c = seeded();
        dictating(&mut c);
        c.voice_capture_started("v1");
        c.voice_stream("v1", said("TranscriptText", "hello"));
        if held {
            c.submit(&view(false));
            assert!(c.voice_send_held());
        }
        let mut outs = Vec::new();
        for _ in 0..(if escape { 2 } else { 1 }) {
            let key = if escape {
                Key::named("Escape")
            } else {
                ctrl_c()
            };
            outs.extend(press(&mut c, key, &view(false)).out);
        }
        assert_eq!(c.value(), "", "held {held}, escape {escape}");
        assert!(!c.voice_send_held());
        outs.extend(c.voice_stream("v1", said("TranscriptText", "world")));
        outs.extend(c.voice_stream(
            "v1",
            voice::StreamEvent::Message {
                event_type: "close".into(),
                data: r#"{"code":1000}"#.into(),
            },
        ));
        assert_eq!(sent_text(&outs), None, "held {held}, escape {escape}");
        assert_eq!(c.value(), "", "held {held}, escape {escape}");
    }
}

/// GF753: "Edit & retry" twice, the second time over an old prompt: the
/// draft with the retried prompt comes back, once, with its pictures.
#[test]
fn a_retry_over_an_old_prompt_brings_the_draft_back() {
    let mut c = seeded();
    let v = history_view(&["a", "/old"]);
    typed(&mut c, "mine");
    let img = AttachedImage {
        id: "i1".into(),
        ordinal: 1.,
        data: "AAAA".into(),
        media_type: "image/png".into(),
    };
    c.inject_keep_draft("refused [Image #1]", vec![img], true);
    let whole = c.value().to_owned();
    assert!(whole.starts_with("mine\n"), "{whole}");
    press(&mut c, with("ArrowUp", |k| k.meta = true), &v);
    assert_eq!(c.value(), "/old");
    assert!(c.images().is_empty());
    c.inject_keep_draft("refused [Image #1]", Vec::new(), true);
    assert_eq!(c.value(), whole);
    assert_eq!(c.images().len(), 1);
    assert_eq!(c.picker().slash_open_start, None);
    // The browsing is over: ↓ has nowhere to go.
    assert!(!press(&mut c, with("ArrowDown", |k| k.meta = true), &v).handled);
}

/// GF75: a file dropped into a `!` command gets one space on each side, and
/// none where whitespace is already there.
#[test]
fn a_drop_into_a_bash_command_adds_only_the_missing_spaces() {
    for (text, caret, want, at) in [
        ("!cat | wc", 4, "!cat /x | wc", 7),
        ("!ls\n", 4, "!ls\n/x ", 7),
        ("!cat", 4, "!cat /x ", 8),
        ("!catwc", 4, "!cat /x wc", 8),
    ] {
        let mut c = seeded();
        typed(&mut c, text);
        let file = Incoming::File {
            path: Some("/x".into()),
            name: "x".into(),
        };
        c.ingest(vec![file], caret, &mut env());
        assert_eq!((c.value(), c.caret()), (want, at), "{text:?}");
    }
}
