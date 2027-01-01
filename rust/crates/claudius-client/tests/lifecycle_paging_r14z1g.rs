//! Parity tests for R14z1g: lifecycle and paging in `claudius-client`:
//!
//! 1. Split-view mount options `pane` / `restoreLastActive` / `context`,
//!    `paneBoot`, and `isSessionUrlPath` URL-writer guard (`a109c7bc`).
//! 2. `openTabsUrl` scoped to the chat's workspace/customization and
//!    `workspaceId` on session create (`4d2c5d62`).
//! 3. Nav-intent sequence (`mark_navigating` / `nav_intent_seq` /
//!    `ClientEnv::nav_intent_seq`), so a slash command that navigates isn't
//!    undone by the 500 ms `?session=` URL writer (`7840b6aa` / `265e4aca`).
//! 4. `fetchOlderPage` for `load_older`, `jump_to_uuid`, and the
//!    `task_snapshot` orphan hunt (`43aee03b` U01o, `ccb6ce7b` U01r).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use claudius_client::boot_guard::{BOOT_MARKER_KEY, TabStorage};
use claudius_client::effect::{Action, Effect, FetchOutcome, FetchRequest, TimerId};
use claudius_client::lifecycle::{
    ChatContextKind, ChatContextRef, Mount, PaneBoot, is_chat_window_path, is_session_url_path,
    open_tabs_url,
};
use claudius_client::state::ChatState;
use claudius_client::{ClientEnv, DisplayBlock, DisplayMessage, FixedEnv, Role};
use indexmap::IndexSet;
use serde_json::{Value, json};

const NOW: f64 = 1_000_000.0;

fn ok(body: &str) -> FetchOutcome {
    FetchOutcome::Response {
        status: 200,
        body: body.into(),
    }
}

fn fetches(fx: &[Effect]) -> Vec<FetchRequest> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Fetch(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

fn url_writer_timer(fx: &[Effect]) -> Option<TimerId> {
    fx.iter().find_map(|e| match e {
        Effect::SetTimer {
            id,
            ms,
            repeat: false,
        } if (*ms - 500.0).abs() < f64::EPSILON => Some(*id),
        _ => None,
    })
}

fn has_session_bound_event(fx: &[Effect]) -> bool {
    fx.iter()
        .any(|e| matches!(e, Effect::WindowEvent { name, .. } if name == "claudius:session-bound"))
}

fn has_replace_url(fx: &[Effect]) -> Option<&str> {
    fx.iter().find_map(|e| match e {
        Effect::ReplaceUrl { url } => Some(url.as_str()),
        _ => None,
    })
}

fn raw_user_msg(uuid: &str, text: &str) -> Value {
    json!({
        "type": "user",
        "uuid": uuid,
        "message": { "role": "user", "content": text }
    })
}

fn raw_assistant_tool_msg(uuid: &str, msg_id: &str, tool_use_id: &str, name: &str) -> Value {
    json!({
        "type": "assistant",
        "uuid": uuid,
        "message": {
            "id": msg_id,
            "role": "assistant",
            "content": [
                {
                    "type": "tool_use",
                    "id": tool_use_id,
                    "name": name,
                    "input": { "description": "worker" }
                }
            ]
        }
    })
}

// ---------------------------------------------------------------------------
// 1. Split-view pane, restoreLastActive, isSessionUrlPath (`a109c7bc`)
// ---------------------------------------------------------------------------

#[test]
fn split_pane_boots_into_session_ignoring_url_boot_guard_url_writer_and_session_bound() {
    let mut env = FixedEnv::new(NOW);
    // Plant a crash-loop boot marker for `sess-pane` — a normal page boot would
    // skip it, but a split-view pane must NOT consult or trip the boot guard.
    let marker = json!({ "id": "sess-pane", "at": NOW - 10.0, "load": 7.0 }).to_string();
    env.storage.set_item(BOOT_MARKER_KEY, &marker).unwrap();

    let mut s = ChatState::new("tab-split");
    s.pathname = Some("/wks_0af".into());
    s.pane = Some(PaneBoot {
        session_id: Some("sess-pane".into()),
    });

    // URL carries ?new=1, ?session=main, ?at=u1, ?prompt=hi — all belong to the
    // main chat and must be completely ignored by the split pane.
    let fx = s.mount(
        Mount {
            href: "http://localhost/wks_0af?new=1&session=main&at=u1&prompt=hi",
            page_load: NOW - 5.0,
        },
        &mut env,
    );

    assert!(s.is_pane());
    // Must not strip URL params.
    assert_eq!(has_replace_url(&fx), None);
    // Must not skip via boot guard.
    assert_eq!(s.skipped_boot, None);

    // Must NOT fetch /api/sessions/open-tabs; goes straight to POST /api/sessions.
    let reqs = fetches(&fx);
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method, reqs[0].url.as_str()),
        ("POST", "/api/sessions")
    );
    assert_eq!(reqs[0].body.as_deref(), Some(r#"{"resume":"sess-pane"}"#));

    // Settle create: binds `sess-pane`, but NEVER broadcasts
    // `claudius:session-bound` and NEVER arms the 500 ms URL writer.
    let fx = s.fetch_settled(reqs[0].id, ok(r#"{"id":"sess-pane"}"#), &mut env);
    assert_eq!(s.session_id.as_deref(), Some("sess-pane"));
    assert!(!has_session_bound_event(&fx));
    assert_eq!(url_writer_timer(&fx), None);
    assert_eq!(s.prompt_seed, None);

    // Even if `s.pane` is cleared after mount, `paneBoot` stays frozen at mount.
    s.pane = None;
    assert!(s.is_pane());
    let fx_path = s.set_pathname(Some("/wks_0af/chat"), &mut env);
    assert_eq!(url_writer_timer(&fx_path), None);
}

#[test]
fn split_pane_with_null_session_creates_fresh_and_uses_workspace_context() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-split-new");
    s.pathname = Some("/wks_1234".into());
    s.pane = Some(PaneBoot { session_id: None });
    s.context = Some(ChatContextRef {
        kind: ChatContextKind::Workspace,
        id: "wks_1234".into(),
    });

    let fx = s.mount(
        Mount {
            href: "http://localhost/wks_1234?session=main-sess",
            page_load: NOW - 5.0,
        },
        &mut env,
    );

    let reqs = fetches(&fx);
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method, reqs[0].url.as_str()),
        ("POST", "/api/sessions")
    );
    let body: Value = serde_json::from_str(reqs[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(body, json!({ "workspaceId": "wks_1234" }));
}

#[test]
fn restore_last_active_false_skips_open_tabs_and_detached_window_writes_session_url() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-win");
    s.pathname = Some("/wks_0af/chat".into());
    s.restore_last_active = false;

    // No ?session= in URL, restoreLastActive: false -> skips open-tabs, creates fresh.
    let fx = s.mount(
        Mount {
            href: "http://localhost/wks_0af/chat",
            page_load: NOW - 5.0,
        },
        &mut env,
    );
    let reqs = fetches(&fx);
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method, reqs[0].url.as_str()),
        ("POST", "/api/sessions")
    );
    assert_eq!(reqs[0].body.as_deref(), Some("{}"));

    // Unlike a split pane, the detached chat window IS a session URL path and
    // DOES emit `claudius:session-bound` and DOES write `?session=`.
    let fx = s.fetch_settled(reqs[0].id, ok(r#"{"id":"win-sess"}"#), &mut env);
    assert!(has_session_bound_event(&fx));
    let timer = url_writer_timer(&fx).expect("detached window must arm URL writer");
    let fx_timer = s.timer_fired(timer, &mut env);
    assert_eq!(
        has_replace_url(&fx_timer),
        Some("http://localhost/wks_0af/chat?session=win-sess")
    );
}

#[test]
fn is_chat_window_path_and_is_session_url_path_match_ts_rules() {
    for (path, window, session_url) in [
        ("/", false, true),
        ("/wks_0af", false, true),
        ("/wks_0af/", false, true),
        ("/customize/cust_9a/chat", false, true),
        ("/customize/cust_9a/chat/", false, true),
        ("/wks_0af/chat", true, true),
        ("/wks_0af/chat/", true, true),
        ("/customize/cust_9a/chat/window", true, true),
        ("/customize/cust_9a/chat/window/", true, true),
        ("/wks_0af/git", false, false),
        ("/wks_0af/chat/extra", false, false),
        ("/customize/cust_9a/chat/window/extra", false, false),
        ("/wks_UPPER/chat", false, false),
        ("/customize/cust_UPPER/chat/window", false, false),
        ("/settings", false, false),
        ("", false, false),
    ] {
        assert_eq!(
            is_chat_window_path(path),
            window,
            "is_chat_window_path({path})"
        );
        assert_eq!(
            is_session_url_path(path),
            session_url,
            "is_session_url_path({path})"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. openTabsUrl & workspaceId on create (`4d2c5d62`)
// ---------------------------------------------------------------------------

#[test]
fn open_tabs_url_scopes_by_context_kind_and_encodes_id() {
    assert_eq!(open_tabs_url(None), "/api/sessions/open-tabs");
    assert_eq!(
        open_tabs_url(Some(&ChatContextRef {
            kind: ChatContextKind::Workspace,
            id: String::new(),
        })),
        "/api/sessions/open-tabs"
    );
    assert_eq!(
        open_tabs_url(Some(&ChatContextRef {
            kind: ChatContextKind::Workspace,
            id: "wks_ab12".into(),
        })),
        "/api/sessions/open-tabs?workspaceId=wks_ab12"
    );
    assert_eq!(
        open_tabs_url(Some(&ChatContextRef {
            kind: ChatContextKind::Customization,
            id: "cust_cd34".into(),
        })),
        "/api/sessions/open-tabs?customizationId=cust_cd34"
    );
    assert_eq!(
        open_tabs_url(Some(&ChatContextRef {
            kind: ChatContextKind::Workspace,
            id: "a b&c".into(),
        })),
        "/api/sessions/open-tabs?workspaceId=a%20b%26c"
    );
}

#[test]
fn boot_scopes_open_tabs_and_create_sends_workspace_id_unless_cwd_is_explicit() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-wks");
    s.context = Some(ChatContextRef {
        kind: ChatContextKind::Workspace,
        id: "wks_cafe".into(),
    });

    // Empty-URL boot fetches scoped open-tabs.
    let fx = s.mount(
        Mount {
            href: "http://localhost/wks_cafe",
            page_load: NOW - 5.0,
        },
        &mut env,
    );
    let open_tabs_req = fetches(&fx).pop().unwrap();
    assert_eq!(
        open_tabs_req.url,
        "/api/sessions/open-tabs?workspaceId=wks_cafe"
    );

    // No activeId -> fresh create sends workspaceId.
    let fx = s.fetch_settled(open_tabs_req.id, ok("{}"), &mut env);
    let create_req = fetches(&fx).pop().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(create_req.body.as_deref().unwrap()).unwrap(),
        json!({ "workspaceId": "wks_cafe" })
    );

    // Explicit cwd (`create_session_at`) takes precedence: no workspaceId.
    let fx = s.create_session_at("/tmp/explicit", &mut env);
    let at_req = fetches(&fx).pop().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(at_req.body.as_deref().unwrap()).unwrap(),
        json!({ "cwd": "/tmp/explicit" })
    );

    // `create_new_session_with_draft` without default_cwd gets workspaceId.
    let fx = s.create_new_session_with_draft("hello draft", &mut env);
    let draft_req = fetches(&fx).pop().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(draft_req.body.as_deref().unwrap()).unwrap(),
        json!({ "initialDraftText": "hello draft", "workspaceId": "wks_cafe" })
    );

    // Explicit `default_cwd` takes precedence over workspaceId.
    s.default_cwd = Some("/tmp/default".into());
    let fx = s.create_new_session(&mut env);
    let def_req = fetches(&fx).pop().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(def_req.body.as_deref().unwrap()).unwrap(),
        json!({ "cwd": "/tmp/default" })
    );

    // Customization context scopes open-tabs to customizationId and does NOT
    // attach workspaceId on create.
    let mut c = ChatState::new("tab-cust");
    c.context = Some(ChatContextRef {
        kind: ChatContextKind::Customization,
        id: "cust_beef".into(),
    });
    let fx = c.mount(
        Mount {
            href: "http://localhost/customize/cust_beef/chat",
            page_load: NOW - 5.0,
        },
        &mut env,
    );
    let cust_tabs = fetches(&fx).pop().unwrap();
    assert_eq!(
        cust_tabs.url,
        "/api/sessions/open-tabs?customizationId=cust_beef"
    );
    let fx = c.fetch_settled(cust_tabs.id, ok("{}"), &mut env);
    let cust_create = fetches(&fx).pop().unwrap();
    assert_eq!(cust_create.body.as_deref(), Some("{}"));
}

// ---------------------------------------------------------------------------
// 3. Nav-intent sequence (`7840b6aa` / `265e4aca`)
// ---------------------------------------------------------------------------

#[test]
fn mark_navigating_during_url_writer_wait_cancels_replace_state() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-nav");
    s.pathname = Some("/wks_0af".into());

    // A navigation intent BEFORE the session binds must NOT cancel a later bind's write.
    assert_eq!(s.nav_intent_seq(), 0);
    assert_eq!(s.mark_navigating(), 1);
    assert_eq!(s.nav_intent_seq(), 1);

    let fx = s.mount(
        Mount {
            href: "http://localhost/wks_0af?session=s1",
            page_load: NOW - 5.0,
        },
        &mut env,
    );
    let post = fetches(&fx).pop().unwrap();
    let fx = s.fetch_settled(post.id, ok(r#"{"id":"s2"}"#), &mut env);
    let timer = url_writer_timer(&fx).expect("URL writer timer armed");

    // Simulate a slash command (`/usage`) calling router.push inside the 500 ms window.
    assert_eq!(s.mark_navigating(), 2);
    let fx_fired = s.timer_fired(timer, &mut env);
    assert_eq!(has_replace_url(&fx_fired), None);

    // A subsequent bind WITHOUT a new nav intent DOES write `?session=`.
    let wake = fetches(&s.switch_session("s3", &mut env)).pop().unwrap();
    let fx = s.fetch_settled(wake.id, ok("{}"), &mut env);
    let timer2 = url_writer_timer(&fx).expect("second URL writer timer armed");
    let fx_fired2 = s.timer_fired(timer2, &mut env);
    assert_eq!(
        has_replace_url(&fx_fired2),
        Some("http://localhost/wks_0af?session=s3")
    );
}

struct SharedNavEnv {
    inner: FixedEnv,
    nav_seq: Arc<AtomicU64>,
}

impl ClientEnv for SharedNavEnv {
    fn now_ms(&mut self) -> f64 {
        self.inner.now_ms()
    }
    fn random_uuid(&mut self) -> String {
        self.inner.random_uuid()
    }
    fn nav_intent_seq(&self) -> u64 {
        self.nav_seq.load(Ordering::Relaxed)
    }
}

#[test]
fn env_nav_intent_seq_bump_during_wait_also_cancels_url_write() {
    let nav_seq = Arc::new(AtomicU64::new(10));
    let mut env = SharedNavEnv {
        inner: FixedEnv::new(NOW),
        nav_seq: nav_seq.clone(),
    };
    let mut s = ChatState::new("tab-shared-nav");
    s.pathname = Some("/".into());
    let fx = s.mount(
        Mount {
            href: "http://localhost/?session=a",
            page_load: NOW - 5.0,
        },
        &mut env,
    );
    let post = fetches(&fx).pop().unwrap();
    let fx = s.fetch_settled(post.id, ok(r#"{"id":"b"}"#), &mut env);
    let timer = url_writer_timer(&fx).expect("URL writer timer armed");

    // Host router bumps shared nav_intent_seq before the 500 ms timer fires.
    nav_seq.fetch_add(1, Ordering::Relaxed);
    let fx_fired = s.timer_fired(timer, &mut env);
    assert_eq!(has_replace_url(&fx_fired), None);
}

// ---------------------------------------------------------------------------
// 4. `fetchOlderPage` for `load_older`, `jump_to_uuid`, and task orphan hunt
//    (`43aee03b` U01o, `ccb6ce7b` U01r)
// ---------------------------------------------------------------------------

#[test]
fn jump_to_uuid_pages_multiple_cursors_once_each_using_folded_sdk_uuid() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-jump");
    s.session_id = Some("sess-1".into());
    s.has_more_above = Some(Value::Bool(true));

    // Seed an assistant bubble whose primary uuid is `msg_tail` and whose first
    // folded SDK wrapper uuid is `sdk_tail_0` — `before=` must use `sdk_tail_0`.
    let mut head = DisplayMessage::new("msg_tail", Role::Assistant, vec![]);
    let mut folded = IndexSet::new();
    folded.insert("sdk_tail_0".into());
    folded.insert("sdk_tail_1".into());
    head.folded_sdk_uuids = Some(folded);
    s.messages.push(Arc::new(head));

    // Target `u-page2` lives two pages up.
    let fx1 = s.jump_to_uuid("u-page2", &mut env);
    let req1 = fetches(&fx1).pop().expect("page 1 fetch");
    assert_eq!(
        req1.url,
        "/api/sessions/sess-1/transcript?before=sdk_tail_0&limit=50"
    );

    // Page 1 returns `u-page1` with `hasMore: true` -> must immediately advance
    // cursor to `u-page1` (never re-fetching `sdk_tail_0`).
    let page1 = json!({
        "messages": [raw_user_msg("u-page1", "page 1")],
        "hasMore": true,
    })
    .to_string();
    let fx2 = s.fetch_settled(req1.id, ok(&page1), &mut env);
    let req2 = fetches(&fx2).pop().expect("page 2 fetch");
    assert_eq!(
        req2.url,
        "/api/sessions/sess-1/transcript?before=u-page1&limit=50"
    );

    // Page 2 returns `u-page2` -> resolves immediately with `"u-page2"` and
    // stops fetching.
    let page2 = json!({
        "messages": [raw_user_msg("u-page2", "found me")],
        "hasMore": true,
    })
    .to_string();
    let fx3 = s.fetch_settled(req2.id, ok(&page2), &mut env);
    assert!(fetches(&fx3).is_empty());
    assert_eq!(
        fx3,
        vec![Effect::ActionResolved {
            action: Action::JumpToUuid {
                target: "u-page2".into(),
            },
            outcome: json!("u-page2"),
        }]
    );
}

#[test]
fn task_orphan_hunt_pages_once_per_cursor_and_recovers_on_unreadable_page() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-hunt");
    s.session_id = Some("sess-hunt".into());
    s.has_more_above = Some(Value::Bool(true));
    s.messages.push(Arc::new(DisplayMessage::new(
        "u-latest",
        Role::User,
        vec![],
    )));

    // Two orphaned tasks: `tu-found` is on page 1, `tu-gone` was compacted away
    // and will hit an HTTP 400 on page 2.
    let snap = json!({
        "type": "task_snapshot",
        "tasks": [
            {
                "toolUseId": "tu-found",
                "status": "completed",
                "taskType": "local_agent",
                "description": "first agent",
                "summary": "done 1"
            },
            {
                "toolUseId": "tu-gone",
                "status": "failed",
                "taskType": "local_workflow",
                "workflowName": "nightly",
                "summary": "boom"
            }
        ]
    })
    .to_string();
    let fx1 = s.on_message(&snap, &mut env);
    let req1 = fetches(&fx1).pop().expect("orphan hunt page 1");
    assert_eq!(
        req1.url,
        "/api/sessions/sess-hunt/transcript?before=u-latest&limit=50"
    );

    // Page 1 contains `tu-found` (under assistant msg `msg_p1` with SDK uuid
    // `sdk_p1`), with `hasMore: true`. Hunt must advance cursor to `sdk_p1` for
    // the still-unlinked `tu-gone`.
    let page1 = json!({
        "messages": [raw_assistant_tool_msg("sdk_p1", "msg_p1", "tu-found", "Agent")],
        "hasMore": true,
    })
    .to_string();
    let fx2 = s.fetch_settled(req1.id, ok(&page1), &mut env);
    let req2 = fetches(&fx2).pop().expect("orphan hunt page 2");
    assert_eq!(
        req2.url,
        "/api/sessions/sess-hunt/transcript?before=sdk_p1&limit=50"
    );

    // Page 2 returns 400 (cursor not found): clears `has_more_above` and
    // synthesizes a stand-in `Workflow` bubble ONLY for `tu-gone` (not `tu-found`).
    let fx3 = s.fetch_settled(
        req2.id,
        FetchOutcome::Response {
            status: 400,
            body: r#"{"error":"before uuid not found"}"#.into(),
        },
        &mut env,
    );
    assert!(fetches(&fx3).is_empty());
    assert_eq!(s.has_more_above, Some(Value::Bool(false)));

    let recovered: Vec<&DisplayMessage> = s
        .messages
        .iter()
        .map(|m| m.as_ref())
        .filter(|m| m.uuid.starts_with("recovered-task-"))
        .collect();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].uuid, "recovered-task-tu-gone");
    match &recovered[0].blocks[0] {
        DisplayBlock::ToolUse {
            id,
            name,
            input,
            result,
            ..
        } => {
            assert_eq!(id, "tu-gone");
            assert_eq!(name, "Workflow");
            assert_eq!(input, &json!({ "name": "nightly" }));
            let r = result.as_ref().expect("failed task has result");
            assert_eq!(r.content, "boom");
            assert_eq!(r.is_error, Some(true));
        }
        other => panic!("expected ToolUse, got {other:?}"),
    }
}

/// GF510: the workspace of a chat in a git worktree, which only the Rust
/// server names, reaches the session list, live or only on disk.
#[test]
fn the_session_list_keeps_the_workspace_of_a_worktree_chat() {
    let mut env = FixedEnv::new(NOW);
    let mut s = ChatState::new("tab-worktree");
    let fx = s.refresh_session_list(&mut env);
    for r in fetches(&fx) {
        let body = if r.url.starts_with("/api/sessions/all") {
            r#"{"sessions":[{"sessionId":"disk","cwd":"/t","workspaceRoot":"/w"},{"sessionId":"own","cwd":"/w"}]}"#
        } else {
            r#"[{"id":"live","cwd":"/t","workspaceRoot":"/w"}]"#
        };
        s.fetch_settled(r.id, ok(body), &mut env);
    }
    let root = |id: &str| {
        let row = s.sessions.iter().find(|r| r["id"] == id).unwrap();
        row.get("workspaceRoot").cloned()
    };
    assert_eq!(root("disk"), Some(json!("/w")));
    assert_eq!(root("live"), Some(json!("/w")));
    assert_eq!(root("own"), None);
}
