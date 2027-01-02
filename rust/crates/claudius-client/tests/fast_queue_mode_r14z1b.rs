//! Main's 2026-12-20 `useSession` changes to the toggles and the queue
//! (R14z1b):
//!
//! - `fastMode` is `effectiveFastMode(fastMode, fastModeState,
//!   fastAwaitingEngine)` (CC 2.1.341, ec86d4b2): a toggle shows until the
//!   engine reports a `fast_mode_state`, then the engine's state does, and a
//!   switch to a model without fast mode turns the toggle off;
//! - `queue:updated` rows carry `heldByStop` (CC 2.1.352, a3739636);
//! - `setPermissionMode`'s ok reply with `substituted` raises the notice as
//!   `kind: "substituted"` (SDK 0.3.332, aec70022);
//! - `enqueue` posts `outgoingPromptText(text)` (CC 2.1.347 / 2.1.348,
//!   449d59d3), keeping the first line's indent.
//!
//! The tables of `outgoingPromptText` and `effectiveFastMode` results were
//! printed by the TS at c0758cfa (node 22, `--experimental-transform-types`).

use claudius_client::FixedEnv;
use claudius_client::effect::{Effect, FetchOutcome, FetchRequest};
use claudius_client::shared::{effective_fast_mode, outgoing_prompt_text};
use claudius_client::state::ChatState;
use serde_json::{Value, json};

const NOW: f64 = 1_763_300_000_000.0;

fn bound() -> (ChatState, FixedEnv) {
    let mut s = ChatState::new("tab-1");
    s.session_id = Some("sess-1".into());
    (s, FixedEnv::new(NOW))
}

fn feed(s: &mut ChatState, env: &mut FixedEnv, ev: Value) {
    s.on_message(&ev.to_string(), env);
}

fn fetches(fx: &[Effect]) -> Vec<FetchRequest> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Fetch(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

fn shown(s: &ChatState) -> Value {
    s.snapshot()["fastMode"].clone()
}

#[test]
fn effective_fast_mode_is_the_ts_table() {
    // (intent, engine state, awaiting engine) -> shown.
    let table = [
        (false, json!(null), false, false),
        (false, json!(null), true, false),
        (false, json!("on"), false, true),
        (false, json!("on"), true, false),
        (false, json!("off"), false, false),
        (false, json!("off"), true, false),
        (false, json!("cooldown"), false, false),
        (false, json!("cooldown"), true, false),
        (false, json!("weird"), false, false),
        (false, json!("weird"), true, false),
        (true, json!(null), false, true),
        (true, json!(null), true, true),
        (true, json!("on"), false, true),
        (true, json!("on"), true, true),
        (true, json!("off"), false, false),
        (true, json!("off"), true, true),
        (true, json!("cooldown"), false, true),
        (true, json!("cooldown"), true, true),
        (true, json!("weird"), false, false),
        (true, json!("weird"), true, true),
    ];
    for (intent, state, awaiting, want) in table {
        assert_eq!(
            effective_fast_mode(intent, &state, awaiting),
            want,
            "{intent} {state} {awaiting}"
        );
    }
}

fn result(state: &str) -> Value {
    json!({ "type": "sdk", "message": { "type": "result", "subtype": "success",
        "uuid": format!("r-{state}"), "fast_mode_state": state } })
}

#[test]
fn the_toggle_shows_until_the_engine_answers() {
    let (mut s, mut env) = bound();
    s.set_fast(true, &mut env);
    assert_eq!(shown(&s), true);
    // The engine refused it (the plan, or the model): the badge says off.
    feed(&mut s, &mut env, result("off"));
    assert_eq!(shown(&s), false);
    assert!(s.fast_mode, "the cell keeps the click");
    // A cooldown is still on while the user wants it.
    feed(&mut s, &mut env, result("cooldown"));
    assert_eq!(shown(&s), true);
    // A new click shows at once, whatever the engine said last.
    s.set_fast(false, &mut env);
    assert_eq!(shown(&s), false);
    feed(&mut s, &mut env, result("on"));
    assert_eq!(shown(&s), true);
    // An init's state is the engine's too, but doesn't end the wait.
    s.set_fast(false, &mut env);
    feed(
        &mut s,
        &mut env,
        json!({ "type": "sdk", "message": { "type": "system", "subtype": "init",
            "uuid": "i1", "fast_mode_state": "on" } }),
    );
    assert_eq!(shown(&s), false);
}

#[test]
fn fast_mode_on_from_the_engine_shows_without_a_click() {
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        json!({ "type": "sdk", "message": { "type": "system", "subtype": "init",
            "uuid": "i1", "fast_mode_state": "on" } }),
    );
    assert_eq!(shown(&s), true);
}

#[test]
fn a_model_without_fast_mode_turns_the_toggle_off() {
    let (mut s, mut env) = bound();
    s.set_fast(true, &mut env);
    // `fastModeNowSupported: false`, with or without a model.
    feed(
        &mut s,
        &mut env,
        json!({ "type": "model_changed", "fastModeNowSupported": false }),
    );
    assert!(!s.fast_mode);
    assert_eq!(shown(&s), false);
    s.set_fast(true, &mut env);
    feed(
        &mut s,
        &mut env,
        json!({ "type": "model_changed", "model": "opus", "fastModeNowSupported": true }),
    );
    assert!(s.fast_mode);
}

#[test]
fn a_held_row_says_so() {
    let (mut s, mut env) = bound();
    feed(
        &mut s,
        &mut env,
        json!({ "type": "queue:updated", "queue": [
            { "uuid": "q1", "text": "a", "heldByStop": true },
            { "uuid": "q2", "text": "b", "heldByStop": false },
            { "uuid": "q3", "text": "c", "heldByStop": 1 },
        ] }),
    );
    assert_eq!(
        s.snapshot()["queue"],
        json!([
            { "id": "q1", "text": "a", "heldByStop": true },
            { "id": "q2", "text": "b" },
            { "id": "q3", "text": "c", "heldByStop": true },
        ])
    );
}

/// `setPermissionMode("plan")`, answered with `status` and `body`.
fn mode_reply(status: u16, body: Value) -> ChatState {
    let (mut s, mut env) = bound();
    let fx = s.set_permission_mode("plan", &mut env);
    let [req] = &fetches(&fx)[..] else {
        panic!("{fx:?}");
    };
    let outcome = FetchOutcome::Response {
        status,
        body: body.to_string(),
    };
    s.fetch_settled(req.id, outcome, &mut env);
    s
}

#[test]
fn a_substituted_mode_raises_the_notice_as_such() {
    let s = mode_reply(
        200,
        json!({ "ok": true, "mode": "default", "substituted": { "requested": "plan" } }),
    );
    assert_eq!(s.permission_mode, Some(json!("default")));
    let n = &s.mode_change_refused_notice;
    assert_eq!(n["kind"], "substituted");
    assert_eq!(n["requested"], "plan");
    assert_eq!(n["mode"], "default");
    assert_eq!(n["reason"], "");
    // A plain ok leaves the pick alone.
    let s = mode_reply(200, json!({ "ok": true, "mode": "plan" }));
    assert_eq!(s.permission_mode, Some(json!("plan")));
    assert_eq!(s.mode_change_refused_notice, Value::Null);
    // `substituted` without `requested`: the mode asked for.
    let s = mode_reply(200, json!({ "mode": "default", "substituted": {} }));
    assert_eq!(s.mode_change_refused_notice["requested"], "plan");
    // Another status is a failure: the mode before, and why.
    let s = mode_reply(500, json!({ "mode": "plan", "substituted": {} }));
    assert_eq!(s.permission_mode, Some(json!("default")));
    let n = &s.mode_change_refused_notice;
    assert_eq!(n.get("kind"), None);
    assert_eq!(n["requested"], "plan");
    assert_eq!(n["reason"], "HTTP 500");
    // A 409 is still a refusal, with no `kind`.
    let s = mode_reply(
        409,
        json!({ "mode": "default", "refused": { "requested": "auto", "reason": "r" } }),
    );
    let n = &s.mode_change_refused_notice;
    assert_eq!(n.get("kind"), None);
    assert_eq!(n["requested"], "auto");
    assert_eq!(n["reason"], "r");
}

#[test]
fn outgoing_prompt_text_is_the_ts_table() {
    let table = [
        ("    const x = 1;\n    y()", "    const x = 1;\n    y()"),
        ("\n\n  \n    indented\n  ", "    indented"),
        ("  // comment\n  code()", "  // comment\n  code()"),
        ("  /compact  ", "/compact"),
        ("  /", "  /"),
        ("/ x", "/ x"),
        ("//comment\n  code", "//comment\n  code"),
        ("  /* block */ x", "  /* block */ x"),
        ("/*x", "/*x"),
        (" !ls -la ", "!ls -la"),
        ("[Image #1] \nnext line", "[Image #1]\nnext line"),
        ("[Image #12]\t \r\nnext", "[Image #12]\r\nnext"),
        ("[Image #1]  tail", "[Image #1]  tail"),
        ("[Image #]  \nx", "[Image #]  \nx"),
        ("[Image #1][Image #2]  \nx", "[Image #1][Image #2]\nx"),
        ("a [Image #3]   \n\n b", "a [Image #3]\n\n b"),
        (" \t\r\n\t  \r\nx\t\n", "x"),
        ("\u{3000}text\u{3000}", "\u{3000}text"),
        ("\u{a0}/cmd", "/cmd"),
        ("/\u{a0}x", "/\u{a0}x"),
        ("", ""),
        ("   ", ""),
        ("x\r\n", "x"),
    ];
    for (input, want) in table {
        assert_eq!(outgoing_prompt_text(input), want, "{input:?}");
    }
}

#[test]
fn a_staged_message_keeps_its_first_lines_indent() {
    let (mut s, mut env) = bound();
    let fx = s.enqueue("\n    const x = 1;\n    y()\n", None, &mut env);
    let [req] = &fetches(&fx)[..] else {
        panic!("{fx:?}");
    };
    assert_eq!(req.url, "/api/sessions/sess-1/input");
    assert_eq!(
        req.body.as_deref(),
        Some(r#"{"text":"    const x = 1;\n    y()","forceQueue":true}"#)
    );
    // A command is still trimmed whole.
    let fx = s.enqueue("  /compact  ", None, &mut env);
    assert_eq!(
        fetches(&fx)[0].body.as_deref(),
        Some(r#"{"text":"/compact","forceQueue":true}"#)
    );
}
