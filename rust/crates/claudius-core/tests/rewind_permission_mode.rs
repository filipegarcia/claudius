//! CC 2.1.354 — "Changed /rewind to keep the current permission mode when
//! you pick a prompt from before a resume or /branch; a plan mode prompt
//! still turns plan mode on", "[VSCode] Fixed plan mode being lost on a
//! rewind or fork" and "… rewind or fork just after /compact losing skills
//! and /goal". Port of the TS
//! `tests/unit/cc-parity-2.1.354-rewind-permission-mode.test.ts`.
//!
//! A rewind forks the session up to the chosen prompt and resumes the fork;
//! the fresh fork id has no live session and no mode record, so the resume
//! only saw the truncated transcript. `POST /api/sessions/fork` now records
//! the mode to keep ([`SessionManager::carry_rewind_permission_mode`]) and
//! copies a still-active goal ([`SessionManager::carry_fork_goal`]). Each
//! test runs the route's sequence (the transcript fork, the worktree
//! inherit, then both carries) and resumes the fork the way `POST
//! /api/sessions` does ([`SessionManager::resume_permission_mode`]). A live
//! source is a real session on the fake CLI.

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_core::permission_mode_record::permission_mode_record;
use claudius_core::session::{RuntimeOptions, Session, SessionOptions, Subscription};
use claudius_core::session_manager::{
    SessionManager, last_recorded_permission_mode_at, permission_mode_state_cwd,
};
use claudius_core::sessions_db::{self, GoalEndedBy};
use claudius_core::sessions_store::{self, ForkOptions};
use claudius_core::{fork_worktrees, now_ms, paths};
use serde_json::{Value, json};

/// The TS test's source id, made unique per test: the tests share one
/// `$HOME`, and a reaped source's cwd (and a worktree source's index entry)
/// is looked up by id across every project dir.
fn next_src() -> String {
    static N: AtomicUsize = AtomicUsize::new(354);
    format!(
        "11111111-2222-3333-4444-{:012}",
        N.fetch_add(1, Ordering::Relaxed)
    )
}
// Prompt / reply uuids, in transcript order: u1 → u2 → u3.
const U1: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const A1: &str = "aaaaaaaa-0000-4000-8000-000000000002";
const U2: &str = "aaaaaaaa-0000-4000-8000-000000000003";
const A2: &str = "aaaaaaaa-0000-4000-8000-000000000004";
const U3: &str = "aaaaaaaa-0000-4000-8000-000000000005";
const A3: &str = "aaaaaaaa-0000-4000-8000-000000000006";

struct Env {
    _root: tempfile::TempDir,
    fake: PathBuf,
}

/// One `$HOME` per test binary whose `.claude` is also the CLI config dir,
/// as the TS test points `CLAUDE_CONFIG_DIR` at it: the SDK's transcript
/// and Claudius's per-project DB share `projects/<encoded cwd>`.
fn env() -> &'static Env {
    static E: OnceLock<Env> = OnceLock::new();
    E.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().canonicalize().unwrap().join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        assert!(paths::set_home_override(home.clone()));
        assert!(paths::set_config_dir_override(home.join(".claude")));
        Env {
            _root: root,
            fake: test_bins::fake_claude(),
        }
    })
}

/// A manager whose sessions run the fake CLI, and a fresh project dir. Each
/// test has its own cwd, so its DB and transcripts are its own.
struct Fixture {
    mgr: Arc<SessionManager>,
    cwd: tempfile::TempDir,
    src: String,
}

fn fixture() -> Fixture {
    let e = env();
    let cwd = tempfile::tempdir().unwrap();
    let mut envmap: HashMap<String, String> = HashMap::new();
    envmap.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
    let mgr = Arc::new(SessionManager::default());
    *mgr.runtime.lock().unwrap() = RuntimeOptions {
        claude_bin: Some(e.fake.clone()),
        env_override: Some(envmap),
    };
    Fixture {
        mgr,
        cwd,
        src: next_src(),
    }
}

const DEADLINE: Duration = Duration::from_secs(60);

async fn until(sub: &mut Subscription, pred: impl Fn(&Value) -> bool) {
    loop {
        let ev = tokio::time::timeout(DEADLINE, sub.recv())
            .await
            .expect("event timeout")
            .expect("stream closed");
        if pred(&ev) {
            return;
        }
    }
}

impl Fixture {
    fn cwd(&self) -> String {
        self.cwd
            .path()
            .canonicalize()
            .unwrap()
            .display()
            .to_string()
    }

    /// A source transcript whose prompts were stamped `modes` (default →
    /// plan → auto unless given), an hour ago.
    fn transcript(&self, id: &str, cwd: &str, modes: &[&str]) {
        let t0 = now_ms() - 3_600_000;
        let iso = |ms: i64| {
            chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let ids = [[U1, A1], [U2, A2], [U3, A3]];
        let mut rows = Vec::new();
        let mut parent = Value::Null;
        for (i, mode) in modes.iter().enumerate() {
            let [u, a] = ids[i];
            let at = t0 + i as i64 * 60_000;
            rows.push(json!({
                "sessionId": id, "cwd": cwd, "isSidechain": false, "userType": "external",
                "version": "2.1.354", "type": "user", "uuid": u, "parentUuid": parent,
                "permissionMode": mode, "timestamp": iso(at),
                "message": {"role": "user", "content": format!("prompt {}", i + 1)},
            }));
            rows.push(json!({
                "sessionId": id, "cwd": cwd, "isSidechain": false, "userType": "external",
                "version": "2.1.354", "type": "assistant", "uuid": a, "parentUuid": u,
                "timestamp": iso(at + 1_000),
                "message": {"id": format!("msg_{}", i + 1), "role": "assistant",
                            "model": "claude-sonnet-4-6", "type": "message",
                            "content": [{"type": "text", "text": format!("reply {}", i + 1)}],
                            "stop_reason": "end_turn",
                            "usage": {"input_tokens": 10, "output_tokens": 10}},
            }));
            parent = json!(a);
        }
        let dir = paths::project_root(cwd);
        std::fs::create_dir_all(&dir).unwrap();
        let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
        std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
    }

    fn default_transcript(&self) {
        self.transcript(&self.src, &self.cwd(), &["default", "plan", "auto"]);
    }

    /// The source live in `mode`, its CLI up.
    async fn live(&self, mode: &str, cwd: &str) -> Arc<Session> {
        let s = self
            .mgr
            .create(SessionOptions {
                id: Some(self.src.clone()),
                cwd: Some(cwd.into()),
                permission_mode: Some(mode.into()),
                ..Default::default()
            })
            .await
            .expect("create");
        let mut sub = s.subscribe(None, None);
        until(&mut sub, |e| e["type"] == "tips").await;
        assert_eq!(s.permission_mode(), mode);
        s
    }

    /// `POST /api/sessions/fork` without a worktree: the transcript fork,
    /// the worktree inherit, then the mode and goal carries.
    fn fork(&self, up_to: Option<&str>, dir: &str) -> String {
        let id = sessions_store::fork(
            &self.src,
            &ForkOptions {
                up_to_message_id: up_to.map(str::to_owned),
                title: None,
                dir: Some(dir.to_owned()),
            },
        )
        .expect("fork");
        fork_worktrees::inherit_fork_worktree(&self.src, &id);
        self.mgr
            .carry_rewind_permission_mode(&self.src, &id, up_to.is_some());
        self.mgr.carry_fork_goal(&self.src, &id);
        id
    }

    /// Rewind the source to `up_to`, then resume the fork as `POST /api/sessions`
    /// does.
    fn rewind_and_resume(&self, up_to: &str, workspace_default: &str) -> Option<String> {
        let fork = self.fork(Some(up_to), &self.cwd());
        self.mgr
            .resume_permission_mode(&fork, &self.cwd(), Some(workspace_default.into()))
    }

    /// A mode switch on the source, as `Session::set_permission_mode`
    /// records it.
    fn record_source_switch(&self, mode: &str, user_picked: bool, cwd: &str) {
        sessions_db::merge_session_state(
            cwd,
            &self.src,
            permission_mode_record(mode, now_ms(), user_picked),
        )
        .unwrap();
    }

    async fn done(self) {
        if let Some(s) = self.mgr.get(&self.src) {
            self.mgr.remove(&s.id).await;
        }
    }
}

#[tokio::test]
async fn the_fork_keeps_the_chosen_prompts_stamp_and_nothing_carried_writes_no_record() {
    let f = fixture();
    f.default_transcript();
    f.live("auto", &f.cwd()).await;
    let fork = f.fork(Some(U1), &f.cwd());
    let stamp = last_recorded_permission_mode_at(&fork, &f.cwd()).unwrap();
    assert_eq!(stamp.mode, "default");
    assert!(stamp.at.is_some());
    assert!(!sessions_db::get_session_state(&f.cwd(), &fork).contains_key("permissionMode"));
    f.done().await;
}

#[tokio::test]
async fn a_plan_stamped_chosen_prompt_turns_plan_on() {
    // From a source now in Manual…
    let f = fixture();
    f.default_transcript();
    f.live("default", &f.cwd()).await;
    f.record_source_switch("default", true, &f.cwd());
    assert_eq!(f.rewind_and_resume(U2, "auto").as_deref(), Some("plan"));
    f.done().await;
    // … and from one now in auto.
    let f = fixture();
    f.default_transcript();
    f.live("auto", &f.cwd()).await;
    assert_eq!(f.rewind_and_resume(U2, "auto").as_deref(), Some("plan"));
    f.done().await;
}

#[tokio::test]
async fn a_source_in_plan_rewound_to_a_pre_plan_prompt_stays_in_plan() {
    let f = fixture();
    f.default_transcript();
    f.live("plan", &f.cwd()).await;
    assert_eq!(f.rewind_and_resume(U1, "auto").as_deref(), Some("plan"));
    f.done().await;
}

#[tokio::test]
async fn a_reaped_source_whose_plan_is_only_in_its_record_still_carries_plan() {
    let f = fixture();
    f.default_transcript();
    f.record_source_switch("plan", true, &f.cwd());
    assert_eq!(f.rewind_and_resume(U1, "auto").as_deref(), Some("plan"));
}

#[tokio::test]
async fn a_user_picked_manual_source_with_an_auto_default_stays_manual() {
    let f = fixture();
    f.default_transcript();
    f.live("default", &f.cwd()).await;
    f.record_source_switch("default", true, &f.cwd());
    // U3 is stamped auto: without the carried record the fork resumed in auto.
    assert_eq!(f.rewind_and_resume(U3, "auto").as_deref(), Some("default"));
    assert_eq!(f.rewind_and_resume(U1, "auto").as_deref(), Some("default"));
    f.done().await;
    // A reaped source with that record too.
    let f = fixture();
    f.default_transcript();
    f.record_source_switch("default", true, &f.cwd());
    assert_eq!(f.rewind_and_resume(U3, "auto").as_deref(), Some("default"));
}

#[tokio::test]
async fn a_narrower_workspace_default_still_wins_over_a_carried_manual() {
    let f = fixture();
    f.default_transcript();
    f.live("default", &f.cwd()).await;
    f.record_source_switch("default", true, &f.cwd());
    let fork = f.fork(Some(U3), &f.cwd());
    assert_eq!(
        f.mgr
            .resume_permission_mode(&fork, &f.cwd(), Some("dontAsk".into()))
            .as_deref(),
        Some("dontAsk")
    );
    f.done().await;
}

#[tokio::test]
async fn a_source_in_auto_or_bypass_yields_to_the_default() {
    let f = fixture();
    f.default_transcript();
    f.live("auto", &f.cwd()).await;
    assert_eq!(
        f.rewind_and_resume(U1, "acceptEdits").as_deref(),
        Some("acceptEdits")
    );
    assert_eq!(
        f.rewind_and_resume(U3, "acceptEdits").as_deref(),
        Some("acceptEdits")
    );
    f.done().await;
    // One the user picked stays where it asks more than the default.
    for (mode, want) in [
        ("acceptEdits", "acceptEdits"),
        ("bypassPermissions", "auto"),
    ] {
        let f = fixture();
        f.default_transcript();
        f.live(mode, &f.cwd()).await;
        f.record_source_switch(mode, true, &f.cwd());
        assert_eq!(
            f.rewind_and_resume(U1, "auto").as_deref(),
            Some(want),
            "{mode}"
        );
        f.done().await;
    }
}

#[tokio::test]
async fn a_host_forced_default_yields_to_the_default() {
    let f = fixture();
    f.default_transcript();
    f.live("default", &f.cwd()).await;
    f.record_source_switch("default", false, &f.cwd());
    assert_eq!(f.rewind_and_resume(U3, "auto").as_deref(), Some("auto"));
    f.done().await;
}

#[tokio::test]
async fn leaving_plan_in_the_fork_afterwards_is_not_overridden() {
    let f = fixture();
    f.default_transcript();
    f.live("auto", &f.cwd()).await;
    let fork = f.fork(Some(U2), &f.cwd());
    let resume = || {
        f.mgr
            .resume_permission_mode(&fork, &f.cwd(), Some("auto".into()))
    };
    assert_eq!(resume().as_deref(), Some("plan"));
    // The user switches the resumed fork out of plan before sending anything.
    tokio::time::sleep(Duration::from_millis(5)).await;
    sessions_db::merge_session_state(
        &f.cwd(),
        &fork,
        permission_mode_record("acceptEdits", now_ms(), true),
    )
    .unwrap();
    assert_eq!(resume().as_deref(), Some("acceptEdits"));
    f.done().await;
}

#[tokio::test]
async fn a_plain_fork_keeps_plan_and_a_manual_picked_after_the_last_prompt() {
    let f = fixture();
    f.default_transcript();
    f.live("plan", &f.cwd()).await;
    let fork = f.fork(None, &f.cwd());
    assert_eq!(
        f.mgr
            .resume_permission_mode(&fork, &f.cwd(), Some("auto".into()))
            .as_deref(),
        Some("plan")
    );
    f.done().await;
    // The last prompt was sent in plan, then the user picked Manual and sent
    // nothing: the plan-stamp override is for a rewind's chosen prompt only.
    let f = fixture();
    f.transcript(&f.src, &f.cwd(), &["default", "auto", "plan"]);
    f.live("default", &f.cwd()).await;
    f.record_source_switch("default", true, &f.cwd());
    let fork = f.fork(None, &f.cwd());
    assert_eq!(
        f.mgr
            .resume_permission_mode(&fork, &f.cwd(), Some("auto".into()))
            .as_deref(),
        Some("default")
    );
    f.done().await;
}

#[tokio::test]
async fn a_plain_fork_of_a_source_in_auto_writes_no_mode_record() {
    let f = fixture();
    f.default_transcript();
    f.live("auto", &f.cwd()).await;
    let fork = f.fork(None, &f.cwd());
    assert!(!sessions_db::get_session_state(&f.cwd(), &fork).contains_key("permissionMode"));
    f.done().await;
}

#[tokio::test]
async fn a_rewind_or_fork_carries_a_still_active_goal_not_an_ended_one() {
    let f = fixture();
    f.default_transcript();
    f.live("auto", &f.cwd()).await;
    sessions_db::set_session_goal(&f.cwd(), &f.src, "Ship the billing refactor").unwrap();
    let rewound = f.fork(Some(U1), &f.cwd());
    assert_eq!(
        sessions_db::get_session_goal(&f.cwd(), &rewound)
            .goal
            .as_deref(),
        Some("Ship the billing refactor")
    );
    let forked = f.fork(None, &f.cwd());
    let g = sessions_db::get_session_goal(&f.cwd(), &forked);
    assert!(!g.achieved);
    assert_eq!(g.goal.as_deref(), Some("Ship the billing refactor"));

    sessions_db::set_goal_achieved(&f.cwd(), &f.src, "done", GoalEndedBy::Achieved).unwrap();
    let after_end = f.fork(None, &f.cwd());
    assert_eq!(
        sessions_db::get_session_goal(&f.cwd(), &after_end).goal,
        None
    );
    // One its own limit ended isn't carried either.
    sessions_db::set_session_goal(&f.cwd(), &f.src, "Try it or stop after 3 turns").unwrap();
    sessions_db::set_goal_achieved(&f.cwd(), &f.src, "stopped", GoalEndedBy::Limit).unwrap();
    let after_limit = f.fork(None, &f.cwd());
    assert_eq!(
        sessions_db::get_session_goal(&f.cwd(), &after_limit).goal,
        None
    );
    f.done().await;
}

#[tokio::test]
async fn a_worktree_source_keys_the_record_by_the_worktree_cwd_the_resume_reads() {
    let f = fixture();
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "t@t.co"]);
    git(&["config", "user.name", "T"]);
    std::fs::write(repo.path().join("README.md"), "hi\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);
    let repo_cwd = repo.path().canonicalize().unwrap().display().to_string();

    f.transcript(&f.src, &repo_cwd, &["default", "plan", "auto"]);
    let wt_cwd = match fork_worktrees::create_fork_worktree(&repo_cwd, &f.src).await {
        Ok(fork_worktrees::ForkWorktree::Created(info)) => {
            info.to_json()["path"].as_str().unwrap().to_owned()
        }
        other => panic!("no worktree: {other:?}"),
    };
    assert_ne!(wt_cwd, repo_cwd);

    // The live source runs in its worktree and recorded the Manual pick there.
    f.live("default", &wt_cwd).await;
    f.record_source_switch("default", true, &wt_cwd);
    let fork = f.fork(Some(U3), &repo_cwd);
    // `POST /api/sessions` resumes the rewound fork under the inherited worktree.
    assert_eq!(
        permission_mode_state_cwd(&fork).as_deref(),
        Some(wt_cwd.as_str())
    );
    assert_eq!(
        f.mgr
            .resume_permission_mode(&fork, &wt_cwd, Some("auto".into()))
            .as_deref(),
        Some("default")
    );
    if let Some(s) = f.mgr.get(&f.src) {
        f.mgr.remove(&s.id).await;
    }

    // A plan-stamped chosen prompt also lands under the worktree key, though
    // the fork's JSONL sits in the source repo's project dir.
    f.live("auto", &wt_cwd).await;
    f.record_source_switch("auto", true, &wt_cwd);
    let plan_fork = f.fork(Some(U2), &repo_cwd);
    assert_eq!(
        f.mgr
            .resume_permission_mode(&plan_fork, &wt_cwd, Some("auto".into()))
            .as_deref(),
        Some("plan")
    );
    f.done().await;
    // The worktree's own cleanup is the fork-worktree tests'; drop the dir.
    let _ = std::fs::remove_dir_all(&wt_cwd);
}
