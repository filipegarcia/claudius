//! U05x: ultra-compact's run collapse, patched. `collapseTurnsToLastAssistant`
//! (`lib/shared/verbose.ts:158-176`) shows every prompt and, of each run of
//! replies between two prompts, the last one the level's filter left with
//! a block (`filterMessagesByVerbose`, `verbose.ts:126-149`). A patch never
//! touches a prompt, so an edited reply or an appended message re-collapses
//! its own run only, however far back it starts. One test per rule; each
//! checks the patched rows against a fresh build and says which rows were
//! made.

use std::sync::Arc;

use claudius_chat::rows::{Row, RowBuilder, Transcript, Updated, ViewOptions, rows};
use claudius_chat::source::changed_between;
use claudius_chat::verbose::Verbose;
use claudius_client::state::ChatState;
use claudius_client::types::{DisplayBlock, DisplayMessage, Role};
use claudius_client::{SystemEntry, SystemEntryKind};

fn ultra() -> ViewOptions {
    ViewOptions {
        verbose: Verbose::UltraCompact,
        ..ViewOptions::default()
    }
}

/// A prompt, `at` ms in.
fn prompt(uuid: &str, at: f64) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, Role::User, vec![DisplayBlock::text(uuid)]);
    m.created_at = Some(at);
    Arc::new(m)
}

/// A reply with a text block (it survives ultra-compact's filter).
fn said(uuid: &str, at: f64) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, Role::Assistant, vec![DisplayBlock::text(uuid)]);
    m.created_at = Some(at);
    Arc::new(m)
}

/// A reply with only a tool call (ultra-compact's filter drops it).
fn called(uuid: &str, at: f64) -> Arc<DisplayMessage> {
    let tool = DisplayBlock::ToolUse {
        id: format!("toolu_{uuid}"),
        name: "Bash".into(),
        input: serde_json::json!({"command": "ls"}),
        result: None,
        started_at: None,
    };
    let mut m = DisplayMessage::new(uuid, Role::Assistant, vec![tool]);
    m.created_at = Some(at);
    Arc::new(m)
}

fn session(messages: Vec<Arc<DisplayMessage>>) -> ChatState {
    let mut s = ChatState::new("c");
    s.messages = messages;
    s
}

/// The messages with a row, top to bottom.
fn shown(t: &Transcript) -> Vec<String> {
    t.rows
        .iter()
        .filter_map(|r| match r {
            Row::User(u) => Some(u.uuid.clone()),
            Row::Assistant(a) => Some(a.uuid.clone()),
            _ => None,
        })
        .collect()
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

/// `update` with the source's hint at ultra-compact, checked against a
/// fresh build.
fn step(b: &mut RowBuilder, t: &mut Transcript, prev: &ChatState, next: &ChatState) -> Updated {
    let u = b.update(t, next, &ultra(), &changed_between(prev, next));
    assert_eq!(*t, rows(next, &ultra()));
    u
}

fn built(state: &ChatState) -> (RowBuilder, Transcript) {
    let mut b = RowBuilder::default();
    let t = b.build(state, &ultra());
    (b, t)
}

fn add_text(state: &mut ChatState, i: usize, text: &str) {
    Arc::make_mut(&mut state.messages[i])
        .blocks
        .push(DisplayBlock::text(text));
}

/// `lastAssistant = m` (`verbose.ts:172`): a reply that gains its first
/// text block takes its run over, and the reply that showed hides; the
/// other runs keep their rows.
#[test]
fn a_reply_that_gains_text_takes_its_run_over_from_the_one_before() {
    let prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        called("a2", 3.0),
        prompt("u2", 4.0),
        said("a3", 5.0),
    ]);
    let (mut b, mut t) = built(&prev);
    assert_eq!(shown(&t), ["u1", "a1", "u2", "a3"]);
    let kept: Vec<_> = ["u1", "u2", "a3"].map(|u| row_ptr(&t, u)).into();
    let mut next = prev.clone();
    add_text(&mut next, 2, "done");
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(shown(&t), ["u1", "a2", "u2", "a3"]);
    assert_eq!(b.rebuilt(), 1, "a2's row alone");
    assert_eq!(kept, ["u1", "u2", "a3"].map(|u| row_ptr(&t, u)));
}

/// `filterMessagesByVerbose` drops a reply with no block left before the
/// collapse (`verbose.ts:139`), so the run's reply is the last one with
/// text: when the shown one loses its text, the collapse reaches back
/// over the replies without any, to its run's start.
#[test]
fn a_reply_that_loses_its_text_hands_its_run_back_to_the_last_with_text() {
    let prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        called("a2", 3.0),
        called("a3", 4.0),
        said("a4", 5.0),
    ]);
    let (mut b, mut t) = built(&prev);
    assert_eq!(shown(&t), ["u1", "a4"]);
    let mut next = prev.clone();
    Arc::make_mut(&mut next.messages[4]).blocks = called("a4", 5.0).blocks.clone();
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(shown(&t), ["u1", "a1"]);
}

/// An appended reply with text continues the last run and takes it over
/// (`verbose.ts:172`); one without text is dropped first and changes
/// nothing, until its text block starts.
#[test]
fn an_appended_reply_takes_the_last_run_over_once_it_has_text() {
    let prev = session(vec![prompt("u1", 1.0), said("a1", 2.0)]);
    let (mut b, mut t) = built(&prev);
    let u1 = row_ptr(&t, "u1");
    // A reply starting with a tool call: no row.
    let mut next = prev.clone();
    next.messages.push(called("a2", 3.0));
    assert_eq!(step(&mut b, &mut t, &prev, &next), Updated::Rows(vec![]));
    assert_eq!(shown(&t), ["u1", "a1"]);
    // Its text starts: it shows, a1 hides.
    let mut later = next.clone();
    add_text(&mut later, 2, "and so");
    let u = step(&mut b, &mut t, &next, &later);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(shown(&t), ["u1", "a2"]);
    // A third, with text from the start, appended.
    let mut last = later.clone();
    last.messages.push(said("a3", 4.0));
    step(&mut b, &mut t, &later, &last);
    assert_eq!(shown(&t), ["u1", "a3"]);
    assert_eq!(b.rebuilt(), 1);
    assert_eq!(row_ptr(&t, "u1"), u1);
}

/// `if (m.role === "user")` flushes the run (`verbose.ts:162-166`): an
/// appended prompt ends the last run and starts the next, so of messages
/// appended at once the replies before it settle the old run and only the
/// last reply after it shows.
#[test]
fn an_appended_prompt_ends_the_run_and_starts_the_next() {
    let prev = session(vec![prompt("u1", 1.0), said("a1", 2.0)]);
    let (mut b, mut t) = built(&prev);
    let mut next = prev.clone();
    next.messages.extend([
        said("a2", 3.0),
        prompt("u2", 4.0),
        said("a3", 5.0),
        called("a4", 6.0),
        said("a5", 7.0),
        called("a6", 8.0),
    ]);
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(shown(&t), ["u1", "a2", "u2", "a5"]);
    // u2 takes the pin, so u1 is rebuilt too.
    assert_eq!(b.rebuilt(), 4, "a2, u2, a5 and the unpinned u1");
}

/// The collapse is per run: a reply edited in an earlier run (a result
/// landing in it, text it gains) re-collapses that run alone, and every
/// later run keeps its rows.
#[test]
fn an_edit_in_an_earlier_run_changes_that_run_alone() {
    let prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        called("a2", 3.0),
        prompt("u2", 4.0),
        said("a3", 5.0),
        called("a4", 6.0),
        prompt("u3", 7.0),
        said("a5", 8.0),
    ]);
    let (mut b, mut t) = built(&prev);
    assert_eq!(shown(&t), ["u1", "a1", "u2", "a3", "u3", "a5"]);
    let others: Vec<_> = ["u1", "a1", "u2", "u3", "a5"]
        .map(|u| row_ptr(&t, u))
        .into();
    let mut next = prev.clone();
    add_text(&mut next, 5, "found it");
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(shown(&t), ["u1", "a1", "u2", "a4", "u3", "a5"]);
    assert_eq!(b.rebuilt(), 1);
    assert_eq!(
        others,
        ["u1", "a1", "u2", "u3", "a5"].map(|u| row_ptr(&t, u))
    );
    // An edit to a reply that stays hidden makes nothing.
    let mut later = next.clone();
    add_text(&mut later, 4, "more");
    assert!(matches!(
        step(&mut b, &mut t, &next, &later),
        Updated::Rows(ref r) if r.is_empty()
    ));
    assert_eq!(b.rebuilt(), 0);
}

/// A resumed session's prelude: a leading run with no prompt before it
/// collapses too (`verbose.ts:141-145`, "a leading assistant run with no
/// user").
#[test]
fn a_leading_run_without_a_prompt_collapses_too() {
    let prev = session(vec![
        said("a0", 1.0),
        called("a1", 2.0),
        prompt("u1", 3.0),
        said("a2", 4.0),
    ]);
    let (mut b, mut t) = built(&prev);
    assert_eq!(shown(&t), ["a0", "u1", "a2"]);
    let mut next = prev.clone();
    add_text(&mut next, 1, "resumed");
    step(&mut b, &mut t, &prev, &next);
    assert_eq!(shown(&t), ["a1", "u1", "a2"]);
    // And a session that is one run of replies.
    let prev = session(vec![said("b0", 1.0), said("b1", 2.0)]);
    let (mut b, mut t) = built(&prev);
    let mut next = prev.clone();
    next.messages.push(said("b2", 3.0));
    step(&mut b, &mut t, &prev, &next);
    assert_eq!(shown(&t), ["b2"]);
}

/// An edit and an append in the same run, in one change: the run settles
/// on its last reply with text once.
#[test]
fn an_edit_and_an_append_in_one_run_settle_on_its_last_reply() {
    let prev = session(vec![prompt("u1", 1.0), said("a1", 2.0), called("a2", 3.0)]);
    let (mut b, mut t) = built(&prev);
    let mut next = prev.clone();
    add_text(&mut next, 2, "half");
    next.messages.push(said("a3", 4.0));
    step(&mut b, &mut t, &prev, &next);
    assert_eq!(shown(&t), ["u1", "a3"]);
    assert_eq!(b.rebuilt(), 1, "a3 alone: a2 never showed");
    // The edited one, hidden, edited again; then the last loses its text
    // and the run goes back to it.
    let mut later = next.clone();
    add_text(&mut later, 2, " more");
    Arc::make_mut(&mut later.messages[3]).blocks = called("a3", 4.0).blocks.clone();
    step(&mut b, &mut t, &next, &later);
    assert_eq!(shown(&t), ["u1", "a2"]);
}

/// A reply's pills render under it (`MessageList.tsx:716`), so they go
/// with a reply the collapse hides and come with the one it shows.
#[test]
fn the_pills_of_a_reply_go_and_come_with_it() {
    let mut prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        called("a2", 3.0),
        prompt("u2", 4.0),
        said("a3", 5.0),
    ]);
    for (uuid, after) in [("e1", "a1"), ("e2", "a2"), ("e3", "u2")] {
        prev.system_entries
            .push(SystemEntry::new(uuid, after, SystemEntryKind::Info, uuid));
    }
    let (mut b, mut t) = built(&prev);
    let pills = |t: &Transcript| -> Vec<String> {
        t.rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s) => Some(s.uuid.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(pills(&t), ["e1", "e3"]);
    let mut next = prev.clone();
    add_text(&mut next, 2, "now");
    // And a pill for the reply that's about to show, in the same change.
    next.system_entries
        .push(SystemEntry::new("e4", "a2", SystemEntryKind::Info, "e4"));
    step(&mut b, &mut t, &prev, &next);
    assert_eq!(pills(&t), ["e2", "e4", "e3"]);
    // A pill for a reply the collapse hides shows nowhere.
    let mut later = next.clone();
    later
        .system_entries
        .push(SystemEntry::new("e5", "a1", SystemEntryKind::Info, "e5"));
    assert!(matches!(
        step(&mut b, &mut t, &next, &later),
        Updated::Rows(ref r) if r.is_empty()
    ));
}

/// Two runs touched by one change (an edit in an earlier one, an append
/// to the last), each settled; the working row stays last.
#[test]
fn two_runs_touched_at_once_each_settle() {
    let mut prev = session(vec![
        prompt("u1", 1.0),
        said("a1", 2.0),
        called("a2", 3.0),
        prompt("u2", 4.0),
        said("a3", 5.0),
    ]);
    prev.pending = true;
    let (mut b, mut t) = built(&prev);
    let mut next = prev.clone();
    add_text(&mut next, 2, "late");
    next.messages.push(said("a4", 6.0));
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(shown(&t), ["u1", "a2", "u2", "a4"]);
    assert!(matches!(t.rows.last(), Some(Row::Working { .. })));
    assert_eq!(b.rebuilt(), 2);
}

/// The collapse checks the rows it hides are the builder's own, as the
/// rest of the patch does: a transcript the builder didn't make (an equal
/// copy) is built, not patched, even when the change edits no message.
#[test]
fn a_transcript_the_builder_did_not_make_is_built() {
    let prev = session(vec![prompt("u1", 1.0), said("a1", 2.0)]);
    let (mut b, _) = built(&prev);
    let mut theirs = rows(&prev, &ultra());
    let mut next = prev.clone();
    next.messages.push(said("a2", 3.0));
    let u = b.update(&mut theirs, &next, &ultra(), &changed_between(&prev, &next));
    assert!(matches!(u, Updated::Built(_)), "{u:?}");
    assert_eq!(theirs, rows(&next, &ultra()));
}
