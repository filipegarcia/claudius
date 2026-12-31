//! `BashViewer.tsx`'s rules (U28a), one test each: `collectBashOutput`,
//! the title's cut, the status, the elapsed time, the id, the empty
//! output, the copy label, the auto-scroll's near-bottom test, and
//! ChatSurface's `liveOpenBash`.

use std::sync::Arc;

use claudius_client::state::ChatState;
use claudius_client::types::{BackgroundBash, DisplayMessage};
use claudius_panels::bash_viewer::{
    self, BashViewerModel, COPIED, COPY, EMPTY, collect_bash_output, copy_label, elapsed, id_label,
    live_bash, near_bottom, shown_output, status, title,
};
use serde_json::{Value, json};

fn bash(id: &str, bash_id: Option<&str>) -> BackgroundBash {
    BackgroundBash {
        tool_use_id: id.into(),
        bash_id: bash_id.map(str::to_owned),
        command: "npm run dev".into(),
        started_at: 1_000_000.,
        killed: None,
        timed_out_after_ms: None,
        ends_with_agent_final_response: None,
    }
}

fn msg(role: &str, blocks: Value) -> Arc<DisplayMessage> {
    Arc::new(
        serde_json::from_value(json!({"uuid": "m", "role": role, "blocks": blocks}))
            .expect("a DisplayMessage"),
    )
}

fn call(id: &str, name: &str, input: Value, result: Option<&str>) -> Value {
    let mut b = json!({"kind": "tool_use", "id": id, "name": name, "input": input});
    if let Some(r) = result {
        b["result"] = json!({"content": r});
    }
    b
}

#[test]
fn output_is_the_launch_result_then_each_matching_bash_output_poll_in_order() {
    let b = bash("toolu_b", Some("bash_7"));
    let messages = vec![
        msg(
            "assistant",
            json!([
                {"kind": "text", "text": "Starting the server."},
                call("toolu_b", "Bash", json!({"command": "npm run dev", "run_in_background": true}), Some("bash_id: bash_7")),
            ]),
        ),
        msg(
            "assistant",
            json!([
                call(
                    "toolu_o1",
                    "BashOutput",
                    json!({"bash_id": "bash_7"}),
                    Some("ready on :3000")
                ),
                // Another shell's poll.
                call(
                    "toolu_o2",
                    "BashOutput",
                    json!({"bash_id": "bash_8"}),
                    Some("other")
                ),
                // Not answered yet.
                call("toolu_o3", "BashOutput", json!({"bash_id": "bash_7"}), None),
            ]),
        ),
        msg(
            "assistant",
            json!([call(
                "toolu_o4",
                "BashOutput",
                json!({"bash_id": "bash_7"}),
                Some("\u{1b}[32mGET\u{1b}[0m / 200")
            )]),
        ),
    ];
    assert_eq!(
        collect_bash_output(&b, &messages),
        "bash_id: bash_7\nready on :3000\nGET / 200"
    );
}

#[test]
fn only_top_level_assistant_tool_calls_count() {
    let b = bash("toolu_b", Some("bash_7"));
    let messages = vec![
        // A user message's blocks are skipped (`m.role !== "assistant"`).
        msg(
            "user",
            json!([call("toolu_b", "Bash", json!({}), Some("from a user row"))]),
        ),
        msg(
            "assistant",
            json!([{"kind": "text", "text": "bash_7"}, {"kind": "thinking", "text": "bash_7"}]),
        ),
    ];
    assert_eq!(collect_bash_output(&b, &messages), "");
}

#[test]
fn without_a_bash_id_only_the_launch_result_counts() {
    let polls = |b: &BackgroundBash| {
        collect_bash_output(
            b,
            &[msg(
                "assistant",
                json!([
                    call("toolu_b", "Bash", json!({}), Some("launched")),
                    call(
                        "toolu_o",
                        "BashOutput",
                        json!({"bash_id": ""}),
                        Some("empty id")
                    ),
                    call("toolu_p", "BashOutput", json!({}), Some("no id")),
                ]),
            )],
        )
    };
    // `bash.bashId && …`: none, or empty, matches no poll.
    assert_eq!(polls(&bash("toolu_b", None)), "launched");
    assert_eq!(polls(&bash("toolu_b", Some(""))), "launched");
}

#[test]
fn a_poll_matches_only_a_string_bash_id_strictly() {
    let b = bash("toolu_b", Some("7"));
    let messages = vec![msg(
        "assistant",
        json!([
            // `7 === "7"` is false.
            call(
                "toolu_n",
                "BashOutput",
                json!({"bash_id": 7}),
                Some("number")
            ),
            call(
                "toolu_s",
                "BashOutput",
                json!({"bash_id": "7"}),
                Some("string")
            ),
            // Only `BashOutput` reads `bash_id`.
            call("toolu_k", "KillBash", json!({"bash_id": "7"}), Some("kill")),
            // An input that isn't an object has no `bash_id`.
            call("toolu_x", "BashOutput", json!("7"), Some("not an object")),
        ]),
    )];
    assert_eq!(collect_bash_output(&b, &messages), "string");
}

#[test]
fn the_launch_result_is_taken_once_even_if_it_is_named_bash_output() {
    // `continue` after the id match: a launching call is never also read
    // as a poll.
    let b = bash("toolu_b", Some("bash_7"));
    let messages = vec![msg(
        "assistant",
        json!([call(
            "toolu_b",
            "BashOutput",
            json!({"bash_id": "bash_7"}),
            Some("once")
        )]),
    )];
    assert_eq!(collect_bash_output(&b, &messages), "once");
}

#[test]
fn empty_results_still_join_as_lines() {
    let b = bash("toolu_b", Some("bash_7"));
    let messages = vec![msg(
        "assistant",
        json!([
            call("toolu_b", "Bash", json!({}), Some("")),
            call(
                "toolu_o",
                "BashOutput",
                json!({"bash_id": "bash_7"}),
                Some("x")
            ),
        ]),
    )];
    assert_eq!(collect_bash_output(&b, &messages), "\nx");
}

#[test]
fn the_title_cuts_the_command_at_64_utf16_units() {
    let exact = "a".repeat(64);
    assert_eq!(title(&exact), exact);
    let long = "b".repeat(65);
    assert_eq!(title(&long), format!("{}\u{2026}", "b".repeat(64)));
    // Units, not chars: 32 emoji are 64 units, kept whole; one more is cut
    // (the slice ends between the 33rd's surrogates, which the TS keeps as
    // a lone surrogate and this port as U+FFFD).
    let emoji = "\u{1F600}".repeat(32);
    assert_eq!(title(&emoji), emoji);
    let cut = title(&format!("x{emoji}"));
    assert!(cut.ends_with('\u{2026}'));
    assert!(cut.starts_with(&format!("x{}", "\u{1F600}".repeat(31))));
    assert_eq!(title(""), "");
}

#[test]
fn the_status_is_killed_or_running() {
    let mut b = bash("t", None);
    assert_eq!(status(&b), "running");
    b.killed = Some(false);
    assert_eq!(status(&b), "running");
    b.killed = Some(true);
    assert_eq!(status(&b), "killed");
}

#[test]
fn the_elapsed_time_is_fmt_elapsed_sec_of_the_seconds_since_start() {
    let b = bash("t", None);
    let at = |ms: f64| elapsed(&b, 1_000_000. + ms);
    assert_eq!(at(0.), "0s");
    assert_eq!(at(59_999.), "59s");
    assert_eq!(at(60_000.), "1m");
    assert_eq!(at(61_500.), "1m 1s");
    assert_eq!(at(3_600_000.), "1h");
    assert_eq!(at(3_660_000.), "1h 1m");
    // Not clamped: a start ahead of the clock floors below zero.
    assert_eq!(at(-1_500.), "-2s");
}

#[test]
fn the_id_shows_once_the_shell_has_one() {
    assert_eq!(id_label(&bash("t", None)), None);
    assert_eq!(id_label(&bash("t", Some(""))), None);
    assert_eq!(
        id_label(&bash("t", Some("bash_7"))).as_deref(),
        Some("id bash_7")
    );
}

#[test]
fn an_empty_output_reads_no_output_captured_yet() {
    assert_eq!(shown_output(""), EMPTY);
    assert_eq!(EMPTY, "(no output captured yet)");
    assert_eq!(shown_output("x"), "x");
    // Whitespace is output (`out || …` tests the empty string only).
    assert_eq!(shown_output(" "), " ");
}

#[test]
fn the_copy_label_flips_after_the_first_copy_and_stays() {
    assert_eq!(copy_label(0), COPY);
    assert_eq!(copy_label(1), COPIED);
    assert_eq!(copy_label(9), COPIED);
    assert_eq!((COPY, COPIED), ("Copy output", "Copied!"));
}

#[test]
fn near_the_bottom_is_under_60_px_from_it() {
    // scrollHeight - scrollTop - clientHeight < 60.
    assert!(near_bottom(1000., 500., 441.));
    assert!(!near_bottom(1000., 500., 440.));
    assert!(near_bottom(300., 0., 300.));
    assert!(!near_bottom(1000., 0., 300.));
}

#[test]
fn the_viewer_follows_the_chat_s_copy_of_the_shell() {
    let opened = bash("toolu_b", None);
    let mut state = ChatState::new("tab-1");
    // Not in the chat (any more): the one the row handed over.
    assert_eq!(live_bash(&opened, &state), opened);
    let mut live = bash("toolu_b", Some("bash_7"));
    live.killed = Some(true);
    state
        .background_bashes
        .insert("toolu_b".into(), live.clone());
    assert_eq!(live_bash(&opened, &state), live);
}

#[test]
fn the_model_puts_it_together() {
    let mut b = bash("toolu_b", Some("bash_7"));
    b.command = "c".repeat(70);
    let messages = vec![msg(
        "assistant",
        json!([call("toolu_b", "Bash", json!({}), Some("hello"))]),
    )];
    let m = BashViewerModel::new(&b, &messages, 1_000_000. + 75_000.);
    assert_eq!(m.tool_use_id, "toolu_b");
    assert_eq!(m.title, format!("{}\u{2026}", "c".repeat(64)));
    assert!(!m.killed);
    assert_eq!(m.status, "running");
    assert_eq!(m.elapsed, "1m 15s");
    assert_eq!(m.id.as_deref(), Some("id bash_7"));
    assert_eq!(m.out, "hello");
    assert_eq!(m.shown(), "hello");
    b.killed = Some(true);
    b.bash_id = None;
    let m = BashViewerModel::new(&b, &[], 1_000_000.);
    assert!(m.killed);
    assert_eq!(m.status, "killed");
    assert_eq!(m.id, None);
    assert_eq!(m.shown(), EMPTY);
    assert_eq!(bash_viewer::WIDTH, 720.);
}
