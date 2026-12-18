//! U05y: a session-wide input rebuilds only the rows that read it. The
//! pin (`MessageList.tsx:672`), the badges (`:699-700`), the live question
//! (`pendingAskToolUseId`, `:708`), the stream dropping
//! (`useStreamDisconnected`, `:175` and `WorkingRow`'s `:808`) and the
//! cards' settings each reach a few rows; a patch (and a build, when
//! something else forces one) remakes those and keeps the rest by
//! pointer. One test per input; each checks the rows against a fresh
//! build.

use std::sync::Arc;

use claudius_chat::cards::FileLink;
use claudius_chat::rows::{Row, RowBuilder, Toggle, Transcript, Updated, ViewOptions, rows};
use claudius_chat::source::{Changed, Parts, changed_between};
use claudius_chat::verbose::Verbose;
use claudius_client::state::{ChatState, Prompt};
use claudius_client::types::{DisplayBlock, DisplayMessage, Role, ToolResult};
use claudius_client::{RateLimitInfo, SystemEntry, SystemEntryKind};
use serde_json::{Value, json};

fn at(mut m: DisplayMessage, ms: f64) -> Arc<DisplayMessage> {
    m.created_at = Some(ms);
    Arc::new(m)
}

fn prompt(uuid: &str, ms: f64) -> Arc<DisplayMessage> {
    at(
        DisplayMessage::new(uuid, Role::User, vec![DisplayBlock::text(uuid)]),
        ms,
    )
}

fn said(uuid: &str, ms: f64) -> Arc<DisplayMessage> {
    at(
        DisplayMessage::new(uuid, Role::Assistant, vec![DisplayBlock::text(uuid)]),
        ms,
    )
}

fn tool(id: &str, name: &str, input: Value, result: Option<&str>) -> DisplayBlock {
    DisplayBlock::ToolUse {
        id: id.into(),
        name: name.into(),
        input,
        result: result.map(|c| ToolResult {
            content: c.into(),
            ..ToolResult::default()
        }),
        started_at: None,
    }
}

/// A reply holding one call.
fn calls(uuid: &str, ms: f64, block: DisplayBlock) -> Arc<DisplayMessage> {
    at(
        DisplayMessage::new(uuid, Role::Assistant, vec![DisplayBlock::text(uuid), block]),
        ms,
    )
}

fn session(messages: Vec<Arc<DisplayMessage>>) -> ChatState {
    let mut s = ChatState::new("i");
    s.replaying = false;
    s.messages = messages;
    s
}

/// The message row of `uuid`, by pointer.
fn row_ptr(t: &Transcript, uuid: &str) -> *const () {
    t.rows
        .iter()
        .find_map(|r| match r {
            Row::User(u) if u.uuid == uuid => Some(Arc::as_ptr(u).cast()),
            Row::Assistant(a) if a.uuid == uuid => Some(Arc::as_ptr(a).cast()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a row for {uuid}"))
}

/// The messages whose row isn't `before`'s own any more.
fn remade(before: &Transcript, after: &Transcript, uuids: &[&str]) -> Vec<String> {
    uuids
        .iter()
        .filter(|u| row_ptr(before, u) != row_ptr(after, u))
        .map(|u| u.to_string())
        .collect()
}

/// Both ways the rows can catch up with `next`: the patch, from the
/// source's hint, and a build (`Changed::Everything`, as when something
/// else forces one); each checked against a fresh build, with the rows
/// each remade.
fn both_ways(
    prev: &ChatState,
    next: &ChatState,
    opts: (&ViewOptions, &ViewOptions),
    uuids: &[&str],
) -> [(Updated, Vec<String>); 2] {
    [changed_between(prev, next), Changed::Everything].map(|hint| {
        let mut b = RowBuilder::default();
        let mut t = b.build(prev, opts.0);
        let before = t.clone();
        let u = b.update(&mut t, next, opts.1, &hint);
        assert_eq!(t, rows(next, opts.1), "{hint:?}");
        (u, remade(&before, &t, uuids))
    })
}

fn patched(u: &Updated) -> bool {
    !matches!(u, Updated::Built(_))
}

/// `fromGoal={!!goalUuids?.has(m.uuid)}` and `suggested=…`
/// (`MessageList.tsx:699-700`; `UserMessage` shows the goal badge over the
/// suggestion's): a badge rebuilds its prompt alone; the source names it
/// as the badges part (U05y1), so the hinted update patches, and the patch
/// still sees a badge a hint doesn't name (it compares the sets).
#[test]
fn a_badge_rebuilds_only_its_prompt() {
    let prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        prompt("u2", 3.0),
        said("a2", 4.0),
    ]);
    let all = ["u1", "a1", "u2", "a2"];
    let opts = ViewOptions::default();
    let mut goal = prev.clone();
    goal.goal_uuids.insert("u1".into());
    let mut both = goal.clone();
    both.suggested_uuids.insert("u1".into());
    let mut suggested = prev.clone();
    suggested.suggested_uuids.insert("u2".into());
    for (name, from, to) in [
        ("a goal", &prev, &goal),
        ("a suggestion under the goal", &goal, &both),
        ("the goal off a suggested prompt", &both, &suggested),
    ] {
        let badges = Changed::Parts(Parts {
            badges: true,
            ..Parts::default()
        });
        assert_eq!(changed_between(from, to), badges, "{name}");
        let [(hinted, made), (built, made_built)] = both_ways(from, to, (&opts, &opts), &all);
        assert!(patched(&hinted), "{name}: {hinted:?}");
        assert!(!patched(&built), "{name}");
        // (Under the goal the suggestion shows no badge, but the row is
        // made again: it read the set that moved.)
        let want: &[&str] = match name {
            "the goal off a suggested prompt" => &["u1", "u2"],
            _ => &["u1"],
        };
        assert_eq!(made, want, "{name}: {hinted:?}");
        assert_eq!(made_built, want, "{name}");
        // In place: no row moved.
        assert!(
            matches!(&hinted, Updated::Rows(r) if r.len() == want.len()),
            "{name}: {hinted:?}"
        );
    }
    // With a hint that names nothing, the patch still sees each badge,
    // and keeps the sets it saw: one patch after another, both badges on
    // and off again.
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    for (name, to, made) in [
        ("a goal", &goal, 1),
        ("a suggestion under the goal", &both, 1),
        ("the goal off a suggested prompt", &suggested, 2),
        ("the suggestion off", &prev, 1),
        ("the goal again", &goal, 1),
        ("the goal off", &prev, 1),
    ] {
        let u = b.update(&mut t, to, &opts, &Changed::Nothing);
        assert!(patched(&u), "{name}: {u:?}");
        assert_eq!(t, rows(to, &opts), "{name}");
        assert_eq!(b.rebuilt(), made, "{name}");
    }
}

/// `isPinnedUser = m.uuid === lastUserUuid` (`MessageList.tsx:672`): only
/// the prompts read the pin, so a build that moves it (an earlier prompt
/// resent later, a rewind) remakes the prompt that leaves it and the one
/// that takes it, not every row.
#[test]
fn the_pin_moving_remakes_the_prompts_it_leaves_and_takes() {
    let prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        prompt("u2", 3.0),
        said("a2", 4.0),
    ]);
    let opts = ViewOptions::default();
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    let before = t.clone();
    // u1 moves past u2 (its time changes, so the source says everything).
    let mut next = prev.clone();
    Arc::make_mut(&mut next.messages[0]).created_at = Some(5.0);
    let u = b.update(&mut t, &next, &opts, &changed_between(&prev, &next));
    assert!(matches!(u, Updated::Built(_)));
    assert_eq!(t, rows(&next, &opts));
    assert_eq!(t.last_user_uuid, "u1");
    assert_eq!(remade(&before, &t, &["u1", "a1", "u2", "a2"]), ["u1", "u2"]);
    assert_eq!(b.rebuilt(), 2);
}

/// `pendingAskToolUseId` (`MessageList.tsx:708`): the live question's
/// call merges into the inline form, so its row hides that block. Only
/// rows with an AskUserQuestion call read which question is live.
#[test]
fn the_live_question_rebuilds_only_the_rows_with_a_question() {
    let ask = |id: &str| tool(id, "AskUserQuestion", json!({"questions": []}), Some("{}"));
    let mut prev = session(vec![
        prompt("u1", 1.0),
        calls("a1", 2.0, ask("q1")),
        said("a2", 3.0),
        calls("a3", 4.0, ask("q2")),
        calls(
            "a4",
            5.0,
            tool("b1", "Bash", json!({"command": "ls"}), Some("ok")),
        ),
    ]);
    prev.pending = true;
    let all = ["u1", "a1", "a2", "a3", "a4"];
    let opts = ViewOptions::default();
    let live = |s: &ChatState, id: &str| {
        let mut s = s.clone();
        s.pending_asks = vec![Prompt(json!({"requestId": "r", "toolUseId": id}))];
        s
    };
    let q1 = live(&prev, "q1");
    let q2 = live(&prev, "q2");
    for (from, to) in [(&prev, &q1), (&q1, &q2), (&q2, &prev)] {
        for (u, made) in both_ways(from, to, (&opts, &opts), &all) {
            assert_eq!(made, ["a1", "a3"], "{u:?}");
        }
    }
    // The working row goes while a question waits (`!pendingAsk`).
    assert!(matches!(
        rows(&prev, &opts).rows.last(),
        Some(Row::Working { .. })
    ));
    assert!(!matches!(
        rows(&q1, &opts).rows.last(),
        Some(Row::Working { .. })
    ));
}

/// `useStreamDisconnected` (`MessageList.tsx:175`): a streaming reply's
/// "streaming…" (`streamingLive`), a running call's dot and a running
/// Task's chip read it, and so does the working row (`:808`); a finished
/// reply doesn't.
#[test]
fn the_stream_dropping_rebuilds_the_live_rows_and_the_working_row() {
    let mut streaming = DisplayMessage::new("a4", Role::Assistant, vec![DisplayBlock::text("so")]);
    streaming.streaming = Some(true);
    let mut prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        calls(
            "a2",
            3.0,
            tool("b1", "Bash", json!({"command": "ls"}), None),
        ),
        calls(
            "a3",
            4.0,
            tool("b2", "Bash", json!({"command": "ls"}), Some("ok")),
        ),
        calls(
            "a5",
            5.0,
            tool("t1", "Task", json!({"description": "look"}), None),
        ),
        calls(
            "a6",
            5.5,
            tool("t2", "Task", json!({"description": "done"}), Some("found")),
        ),
        at(streaming, 6.0),
    ]);
    prev.pending = true;
    prev.stream_status = "live";
    let all = ["u1", "a1", "a2", "a3", "a5", "a6", "a4"];
    let mut down = prev.clone();
    down.stream_status = "reconnecting";
    let opts = ViewOptions::default();
    for (from, to) in [(&prev, &down), (&down, &prev)] {
        let [(u, made), (_, built)] = both_ways(from, to, (&opts, &opts), &all);
        assert_eq!(made, ["a2", "a5", "a4"], "{u:?}");
        assert_eq!(built, ["a2", "a5", "a4"]);
        // The working row, in place.
        let Updated::Rows(rows) = u else {
            panic!("in place: {u:?}");
        };
        assert_eq!(rows.len(), 4, "three replies and the working row");
    }
}

/// `useFileLink` (`ToolCall`'s path, `FileLinkProvider`): only calls with
/// a path read the workspace; `showPreviews` only a finished call on a
/// previewable file under it; the editor only an open call's body with a
/// path (`ToolCallBody`'s "Open in …").
#[test]
fn the_cards_settings_rebuild_only_the_calls_that_show_them() {
    let read =
        |id: &str, path: &str| tool(id, "Read", json!({"file_path": path}), Some("contents"));
    let prev = session(vec![
        prompt("u1", 1.0),
        calls("a1", 2.0, read("r1", "/w/src/main.rs")),
        calls("a2", 3.0, read("r2", "/w/logo.png")),
        calls(
            "a3",
            4.0,
            tool("b1", "Bash", json!({"command": "ls"}), Some("ok")),
        ),
        said("a4", 5.0),
    ]);
    let all = ["u1", "a1", "a2", "a3", "a4"];
    let link = FileLink {
        workspace_id: "w".into(),
        cwd: "/w".into(),
    };
    let base = ViewOptions::default();
    let linked = ViewOptions {
        file_link: Some(link),
        ..base.clone()
    };
    // a1's card open: its body shows the editor link.
    let mut open = linked.clone();
    open.toggled.insert(Toggle::Tool("a1".into(), 1).key());
    let no_previews = ViewOptions {
        show_previews: false,
        ..open.clone()
    };
    let zed = ViewOptions {
        editor: "zed".into(),
        ..open.clone()
    };
    type Case<'a> = (&'a str, &'a ViewOptions, &'a ViewOptions, &'a [&'a str]);
    let cases: [Case; 3] = [
        ("the file link", &base, &linked, &["a1", "a2"]),
        ("previews off", &open, &no_previews, &["a2"]),
        ("another editor", &open, &zed, &["a1"]),
    ];
    for (name, from, to, want) in cases {
        for (o0, o1) in [(from, to), (to, from)] {
            let mut b = RowBuilder::default();
            let mut t = b.build(&prev, o0);
            let before = t.clone();
            let u = b.update(&mut t, &prev, o1, &Changed::Nothing);
            assert!(patched(&u), "{name}: {u:?}");
            assert_eq!(t, rows(&prev, o1), "{name}");
            assert_eq!(remade(&before, &t, &all), *want, "{name}");
        }
    }
}

/// `useWorkflowSizeGuideline` (`WorkflowBlock`'s "size: …"): a Workflow
/// card that hasn't settled shows it; a finished one doesn't.
#[test]
fn the_workflow_size_rebuilds_only_the_live_workflows() {
    let flow =
        |id: &str, result: Option<&str>| tool(id, "Workflow", json!({"script": "steps"}), result);
    let prev = session(vec![
        prompt("u1", 1.0),
        calls("a1", 2.0, flow("w1", Some("{}"))),
        calls("a2", 3.0, flow("w2", None)),
    ]);
    let opts = ViewOptions::default();
    let large = ViewOptions {
        workflow_size: "large".into(),
        ..opts.clone()
    };
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    let before = t.clone();
    assert!(patched(&b.update(&mut t, &prev, &large, &Changed::Nothing)));
    assert_eq!(t, rows(&prev, &large));
    assert_eq!(remade(&before, &t, &["u1", "a1", "a2"]), ["a2"]);
}

/// `shouldShowRateLimitPill` (`SystemPill.tsx`): a warning pill shows from
/// the threshold up, so a new threshold rebuilds the rate-limit pills'
/// runs (one may show or hide) and no message row.
#[test]
fn the_rate_limit_threshold_rebuilds_only_the_rate_limit_pills() {
    let mut prev = session(vec![prompt("u1", 1.0), said("a1", 2.0)]);
    let mut limit = SystemEntry::new("e1", "a1", SystemEntryKind::RateLimit, "limit");
    limit.rate_limit = Some(RateLimitInfo {
        status: Some("allowed_warning".into()),
        utilization: Some(0.6),
        ..RateLimitInfo::default()
    });
    prev.system_entries = vec![
        limit,
        SystemEntry::new("e2", "a1", SystemEntryKind::Info, "note"),
    ];
    let opts = ViewOptions::default();
    let high = ViewOptions {
        rate_limit_warning_pct: 70.0,
        ..opts.clone()
    };
    let pills = |t: &Transcript| -> Vec<String> {
        t.rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s) => Some(s.uuid.clone()),
                _ => None,
            })
            .collect()
    };
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    assert_eq!(pills(&t), ["e1", "e2"]);
    let before = t.clone();
    let u = b.update(&mut t, &prev, &high, &Changed::Nothing);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(t, rows(&prev, &high));
    assert_eq!(pills(&t), ["e2"]);
    assert_eq!(b.rebuilt(), 0);
    assert!(remade(&before, &t, &["u1", "a1"]).is_empty());
    b.update(&mut t, &prev, &opts, &Changed::Nothing);
    assert_eq!(pills(&t), ["e1", "e2"]);
}

/// Options no row reads: `catching_up` (the placeholder's, U01k),
/// `showMessageTimestamps`, the pills' levers and the auto-continue
/// setting (read as the view draws). Over a list they change no row.
#[test]
fn options_no_row_reads_change_nothing() {
    let prev = session(vec![prompt("u1", 1.0), said("a1", 2.0)]);
    let opts = ViewOptions::default();
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    type Change = fn(&mut ViewOptions);
    let changes: [Change; 4] = [
        |o| o.catching_up = true,
        |o| o.show_timestamps = false,
        |o| o.levers.model = Some("opus".into()),
        |o| o.auto_continue = true,
    ];
    for change in changes {
        let mut o = opts.clone();
        change(&mut o);
        assert_eq!(
            b.update(&mut t, &prev, &o, &Changed::Nothing),
            Updated::Rows(vec![])
        );
        assert_eq!(b.rebuilt(), 0);
        assert_eq!(t, rows(&prev, &o));
    }
    // Under a placeholder, "Catching up…" is a build (no message rows).
    let empty = session(Vec::new());
    let mut t = b.build(&empty, &opts);
    let catching = ViewOptions {
        catching_up: true,
        ..opts.clone()
    };
    assert!(matches!(
        b.update(&mut t, &empty, &catching, &Changed::Nothing),
        Updated::Built(_)
    ));
    assert_eq!(t, rows(&empty, &catching));
}

/// The level and the fold size reach every row (which blocks and messages
/// show, every card's default, every long text): a build remakes them
/// all; so does a toggle a build meets (a patch sorts those by owner).
#[test]
fn a_build_after_the_level_the_fold_size_or_a_toggle_remakes_every_row() {
    let prev = session(vec![prompt("u1", 1.0), said("a1", 2.0), said("a2", 3.0)]);
    let opts = ViewOptions::default();
    let mut toggled = opts.clone();
    toggled.toggled.insert(Toggle::Peer("nobody".into()).key());
    for o in [
        ViewOptions {
            verbose: Verbose::Compact,
            ..opts.clone()
        },
        ViewOptions {
            fold_bytes: 10,
            ..opts.clone()
        },
        toggled,
    ] {
        let mut b = RowBuilder::default();
        let mut t = b.build(&prev, &opts);
        b.update(&mut t, &prev, &o, &Changed::Everything);
        assert_eq!(t, rows(&prev, &o));
        assert_eq!(b.rebuilt(), 3, "{o:?}");
    }
}

/// `useState(defaultOpen ?? !result)` runs at mount (`ProposeGoalBlock`,
/// `WorkflowBlock`): a card first seen running stays open after its
/// result (`opened_live`). A build that meets a new `opened_live` remakes
/// the card that reads it, as it does for a toggle.
#[test]
fn a_build_after_a_card_first_seen_running_remakes_it() {
    let goal = tool(
        "g1",
        "ProposeGoal",
        json!({ "condition": "done" }),
        Some("{\"condition\":\"done\"}"),
    );
    let prev = session(vec![prompt("u1", 1.0), calls("a1", 2.0, goal)]);
    let opts = ViewOptions::default();
    let mut live = opts.clone();
    live.opened_live.insert(Toggle::Tool("a1".into(), 1).key());
    assert_ne!(rows(&prev, &opts), rows(&prev, &live), "the card opens");
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    b.update(&mut t, &prev, &live, &Changed::Everything);
    assert_eq!(t, rows(&prev, &live));
}
