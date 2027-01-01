//! A restored tab rests (U23), without GPUI or an engine: which tab a live
//! chat's mount rests on ([`ShellState::restored_tab`]), the URL it wakes
//! at ([`wake_href`]), and the picture of a session's transcript it shows
//! meanwhile ([`rest_picture`]).

use claudius_app::chat::{rest_picture, wake_href};
use claudius_app::data::{LiveStatus, OpenTabs, SessionSummary, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::state::ShellState;
use futures::executor::block_on;
use serde_json::json;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const A: &str = "a23a0000-0000-4000-8000-00000000000a";
const B: &str = "b23b0000-0000-4000-8000-00000000000b";

fn tabs(list: &[&str], active: Option<&str>) -> OpenTabs {
    OpenTabs {
        tabs: list.iter().map(|t| (*t).to_owned()).collect(),
        active_id: active.map(str::to_owned),
        ..OpenTabs::default()
    }
}

fn row(id: &str, status: Option<LiveStatus>) -> SessionSummary {
    SessionSummary {
        id: id.to_owned(),
        cwd: "/w".into(),
        workspace_root: None,
        model: None,
        title: None,
        created_at: 0.,
        status,
        account_id: None,
        account_label: None,
    }
}

/// A live-chat state on W1's chat, W1 loaded with `saved` and `rows`.
fn live(saved: OpenTabs, rows: Vec<SessionSummary>) -> ShellState {
    let data = FixtureShellData::builtin();
    let mut s = ShellState::new();
    s.set_live_chat(true);
    s.workspaces_loaded(block_on(data.workspaces()).unwrap());
    assert_eq!(s.route(), &Route::chat(W1));
    s.workspace_loaded(W1, saved, rows);
    s
}

#[test]
fn a_launch_rests_on_the_saved_tab_the_server_doesnt_hold() {
    // Nothing live: the saved active tab.
    let s = live(tabs(&[A, B], Some(B)), vec![]);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(B));
    // A disk-only row (the chat's merged list) isn't held either.
    let s = live(tabs(&[A, B], Some(A)), vec![row(A, None)]);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(A));
    // Another live session doesn't count.
    let s = live(tabs(&[A, B], Some(A)), vec![row(B, Some(LiveStatus::Idle))]);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(A));
}

#[test]
fn a_held_session_an_explicit_one_or_nothing_saved_boots_as_before() {
    // Held by the server (any live status): resuming it starts no CLI.
    for st in [
        LiveStatus::Idle,
        LiveStatus::Running,
        LiveStatus::NeedsInput,
    ] {
        let s = live(tabs(&[A], Some(A)), vec![row(A, Some(st))]);
        assert_eq!(s.restored_tab(W1), None, "{st:?}");
    }
    // Nothing saved, or an empty active id: the boot makes a new session.
    assert_eq!(live(tabs(&[A], None), vec![]).restored_tab(W1), None);
    assert_eq!(live(tabs(&[A], Some("")), vec![]).restored_tab(W1), None);
    assert_eq!(live(OpenTabs::default(), vec![]).restored_tab(W1), None);
    // `?session=`: the user asked for it (a resume link, the sessions page).
    let mut s = live(tabs(&[A], Some(A)), vec![]);
    s.replace_location(&format!("/{W1}?session={B}"));
    assert_eq!(
        s.route(),
        &Route::Workspace {
            id: W1.into(),
            page: WorkspacePage::Chat {
                session: Some(B.into())
            }
        }
    );
    assert_eq!(s.restored_tab(W1), None);
}

/// GF307: the closed last tab isn't rested on again when the strip can't be
/// read; a saved active tab outside the strip still is.
#[test]
fn a_closed_tab_isnt_rested_on_again() {
    let mut s = live(tabs(&[A], Some(A)), vec![]);
    s.chat_bound(W1, A);
    s.close_tab(A);
    s.navigate(Route::page(W1, WorkspacePage::Git));
    s.navigate(Route::chat(W1));
    s.workspace_loaded_without_tabs(W1, vec![]);
    assert_eq!(s.restored_tab(W1), None);
    let s = live(tabs(&[B], Some(A)), vec![]);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(A));
}

#[test]
fn only_a_loaded_workspace_on_its_chat_rests() {
    let mut s = live(tabs(&[A], Some(A)), vec![]);
    // Another workspace, not loaded.
    assert_eq!(s.restored_tab(W2), None);
    // Off the chat route.
    s.navigate(Route::page(W1, WorkspacePage::Git));
    assert_eq!(s.restored_tab(W1), None);
    s.navigate(Route::chat(W1));
    // Once its strip is read again (each chat mount does, GF145).
    assert_eq!(s.restored_tab(W1), None);
    s.workspace_loaded(W1, tabs(&[A], Some(A)), vec![]);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(A));
    // Not loaded yet.
    let data = FixtureShellData::builtin();
    let mut s = ShellState::new();
    s.set_live_chat(true);
    s.workspaces_loaded(block_on(data.workspaces()).unwrap());
    assert_eq!(s.restored_tab(W1), None);
}

#[test]
fn the_strip_s_bound_tab_wins_over_the_saved_one() {
    // The chat bound B (a tab click while resting, an earlier mount): the
    // next mount's boot resumes B (`activeId` follows the strip).
    let mut s = live(tabs(&[A, B], Some(A)), vec![]);
    s.chat_bound(W1, B);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(B));
    // Once B is live here, nothing rests.
    s.sessions_loaded(W1, vec![row(B, Some(LiveStatus::Running))]);
    assert_eq!(s.restored_tab(W1), None);
    // A held A doesn't matter while B is bound.
    s.sessions_loaded(W1, vec![row(A, Some(LiveStatus::Idle))]);
    assert_eq!(s.restored_tab(W1).as_deref(), Some(B));
}

#[test]
fn a_resting_chat_wakes_at_the_page_with_its_own_query() {
    let origin = "http://localhost";
    assert_eq!(
        wake_href(&format!("{origin}/{W1}"), &format!("session={A}")),
        format!("{origin}/{W1}?session={A}")
    );
    // The page's own query and hash go: `?new=1` alone boots fresh.
    assert_eq!(
        wake_href(&format!("{origin}/{W1}?session={B}&at=u1#x"), "new=1"),
        format!("{origin}/{W1}?new=1")
    );
    assert_eq!(
        wake_href(&format!("{origin}/{W1}#top"), "new=1"),
        format!("{origin}/{W1}?new=1")
    );
}

#[test]
fn the_picture_is_the_replay_of_the_transcript() {
    let messages = vec![
        json!({"type": "user", "uuid": "u1", "session_id": A,
               "timestamp": "2026-12-06T10:00:00.000Z",
               "message": {"role": "user", "content": "what does the parser do"}}),
        json!({"type": "assistant", "uuid": "u2", "session_id": A,
               "message": {"id": "msg_1", "type": "message", "role": "assistant",
                           "model": "claude-fake",
                           "content": [{"type": "text", "text": "It reads the tokens."}],
                           "stop_reason": "end_turn",
                           "usage": {"input_tokens": 1, "output_tokens": 1}}}),
    ];
    let p = rest_picture(A, "tab-1", &messages);
    assert_eq!(p.session_id.as_deref(), Some(A));
    assert_eq!(p.my_tab_id, "tab-1");
    // Replayed, ready and idle: the composer takes input.
    assert!(p.ready && !p.replaying && !p.pending && !p.catching_up);
    assert_eq!(p.messages.len(), 2, "{:?}", p.messages);
    let shown = format!("{:?}", p.messages);
    assert!(shown.contains("what does the parser do"), "{shown}");
    assert!(shown.contains("It reads the tokens."), "{shown}");
    // Nothing to replay: an empty session, still ready.
    let empty = rest_picture(B, "tab-2", &[]);
    assert!(empty.messages.is_empty());
    assert!(empty.ready && !empty.replaying);
    assert_eq!(empty.session_id.as_deref(), Some(B));
}

#[test]
fn is_session_held_distinguishes_live_rows_from_cold_ones() {
    let s = live(
        tabs(&[A, B], Some(A)),
        vec![row(A, None), row(B, Some(LiveStatus::Idle))],
    );
    assert!(!s.is_session_held(W1, A), "disk-only row is not held");
    assert!(s.is_session_held(W1, B), "live row is held");
    assert!(!s.is_session_held(W1, "missing"), "unknown id is not held");
    assert!(!s.is_session_held(W2, B), "other workspace is not loaded");
}
