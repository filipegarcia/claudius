//! CC 2.1.317 — "Fixed a background session sometimes losing a just-made
//! change of permission mode when it was upgraded or retired" (R14n), on
//! real sessions against the scripted fake CLI: each committed switch lands
//! in the state bag (`permissionMode` + `permissionModeAt`), plan acceptance
//! records `acceptEdits` in the same merge as `priorPlan`, a refused or
//! overtaken switch records nothing, and a revive (no session live) picks
//! the newer of that record and the transcript's last stamp. Port of the TS
//! `tests/unit/cc-parity-2.1.317-permission-mode-revive.test.ts`; the rules
//! themselves are replayed in `permission_mode_record_golden.rs`.

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_core::permission_mode_record::{
    PersistedMode, permission_mode_record, read_permission_mode_record,
};
use claudius_core::session::{
    PlanDecision, RuntimeOptions, SendOptions, Session, SessionOptions, Subscription,
    is_transport_closed_error,
};
use claudius_core::session_manager::SessionManager;
use claudius_core::{now_ms, paths, sessions_db};
use serde_json::{Map, Value, json};

struct Env {
    _root: tempfile::TempDir,
    fake: PathBuf,
}

/// One isolated `$HOME` + config dir per test binary, and the fake CLI built.
fn env() -> &'static Env {
    static E: OnceLock<Env> = OnceLock::new();
    E.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("config");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert!(paths::set_home_override(home));
        assert!(paths::set_config_dir_override(config));
        Env {
            _root: root,
            fake: test_bins::fake_claude(),
        }
    })
}

struct Fixture {
    mgr: Arc<SessionManager>,
    cwd: tempfile::TempDir,
    log: PathBuf,
}

/// A manager whose sessions run the fake CLI, with `script` as its
/// `FAKE_CLAUDE_SCRIPT` when given.
fn fixture(script: Option<Value>) -> Fixture {
    let e = env();
    let cwd = tempfile::tempdir().unwrap();
    let log = cwd.path().join("fake.log");
    let mut envmap: HashMap<String, String> = HashMap::new();
    envmap.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
    envmap.insert("FAKE_CLAUDE_LOG".into(), log.display().to_string());
    if let Some(s) = script {
        envmap.insert("FAKE_CLAUDE_SCRIPT".into(), s.to_string());
    }
    let mgr = Arc::new(SessionManager::default());
    *mgr.runtime.lock().unwrap() = RuntimeOptions {
        claude_bin: Some(e.fake.clone()),
        env_override: Some(envmap),
    };
    Fixture { mgr, cwd, log }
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

    /// A started session in `mode`, its CLI up (the subscriber saw `tips`).
    async fn started(&self, id: &str, mode: &str) -> (Arc<Session>, Subscription) {
        let s = self
            .mgr
            .create(SessionOptions {
                id: Some(id.into()),
                cwd: Some(self.cwd()),
                permission_mode: Some(mode.into()),
                ..Default::default()
            })
            .await
            .expect("create");
        let mut sub = s.subscribe(None, None);
        until(&mut sub, |e| e["type"] == "tips").await;
        (s, sub)
    }

    fn bag(&self, id: &str) -> Map<String, Value> {
        sessions_db::get_session_state(&self.cwd(), id)
    }

    fn record(&self, id: &str) -> Option<PersistedMode> {
        read_permission_mode_record(&self.bag(id))
    }

    /// Whether the CLI has read a `set_permission_mode` request.
    fn switch_sent(&self) -> bool {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .contains("\"subtype\":\"set_permission_mode\"")
    }

    /// `projectRoot(cwd)/<id>.jsonl` with one prompt stamped `at` in `mode`.
    fn transcript(&self, id: &str, mode: &str, at: i64) {
        let dir = paths::project_root(&self.cwd());
        std::fs::create_dir_all(&dir).unwrap();
        let stamp = chrono::DateTime::from_timestamp_millis(at)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let line = json!({"type": "user", "permissionMode": mode, "timestamp": stamp,
                          "message": {"role": "user", "content": "hi"}});
        std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    }
}

const DEADLINE: Duration = Duration::from_secs(60);

async fn until(sub: &mut Subscription, pred: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = tokio::time::timeout(DEADLINE, sub.recv())
            .await
            .expect("event timeout")
            .expect("stream closed");
        let done = pred(&ev);
        seen.push(ev);
        if done {
            return seen;
        }
    }
}

async fn eventually(mut pred: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !pred() {
        assert!(start.elapsed() < DEADLINE, "condition never held");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn assert_recorded(record: Option<PersistedMode>, mode: &str, t0: i64, t1: i64) {
    let r = record.unwrap_or_else(|| panic!("no record, want {mode}"));
    assert_eq!(r.mode, mode);
    assert!(
        r.at >= t0 as f64 && r.at <= t1 as f64,
        "stamp {} not in {t0}..={t1}",
        r.at
    );
}

#[tokio::test]
async fn an_accepted_switch_is_recorded_with_its_time() {
    let f = fixture(None);
    let (s, _sub) = f.started("rev-switch", "default").await;
    let t0 = now_ms();
    s.set_permission_mode("plan", false).await;
    assert_recorded(f.record("rev-switch"), "plan", t0, now_ms());
    // The stamp is an integer, in the patch's key order, as TS writes it.
    let bag = f.bag("rev-switch");
    assert!(bag["permissionModeAt"].is_i64());
    assert_eq!(
        bag.keys().collect::<Vec<_>>(),
        [
            "permissionMode",
            "permissionModeAt",
            "permissionModeUserPicked"
        ]
    );
    // A later switch overwrites it.
    let t0 = now_ms();
    s.set_permission_mode("acceptEdits", false).await;
    assert_recorded(f.record("rev-switch"), "acceptEdits", t0, now_ms());
    f.mgr.remove(&s.id).await;
}

#[tokio::test]
async fn a_switch_without_a_query_is_recorded() {
    let f = fixture(None);
    let s = Session::new(SessionOptions {
        id: Some("rev-noquery".into()),
        cwd: Some(f.cwd()),
        ..Default::default()
    })
    .unwrap();
    let t0 = now_ms();
    s.set_permission_mode("plan", false).await;
    assert_recorded(f.record("rev-noquery"), "plan", t0, now_ms());
}

#[tokio::test]
async fn a_switch_the_engine_refuses_is_not_recorded() {
    let f = fixture(Some(json!({"control": {"set_permission_mode": {
        "$error": "set_permission_mode:bypassPermissions rejected \u{2014} disabled by settings"
    }}})));
    let (s, _sub) = f.started("rev-refused", "default").await;
    s.set_permission_mode("bypassPermissions", false).await;
    assert!(f.switch_sent());
    assert_eq!(f.record("rev-refused"), None);
    assert!(!f.bag("rev-refused").contains_key("permissionMode"));
    f.mgr.remove(&s.id).await;
}

#[tokio::test]
async fn an_error_that_reads_as_a_closed_transport_still_records() {
    // TS keeps the pick (and records it) when the SDK couldn't reach the
    // engine: only an answered refusal is one.
    let f = fixture(Some(json!({"control": {"set_permission_mode": {
        "$error": "Query closed before response received"
    }}})));
    let (s, _sub) = f.started("rev-closed", "default").await;
    let t0 = now_ms();
    s.set_permission_mode("plan", false).await;
    assert!(f.switch_sent());
    assert_recorded(f.record("rev-closed"), "plan", t0, now_ms());
    f.mgr.remove(&s.id).await;
}

#[tokio::test]
async fn a_switch_on_a_dead_session_is_recorded() {
    let f = fixture(None);
    let (s, mut sub) = f.started("rev-dead", "default").await;
    s.send_input("exit:3", &[], SendOptions::default());
    until(&mut sub, |e| e["type"] == "error").await;
    eventually(|| s.is_dead()).await;
    let t0 = now_ms();
    s.set_permission_mode("plan", false).await;
    assert_recorded(f.record("rev-dead"), "plan", t0, now_ms());
    f.mgr.remove(&s.id).await;
}

/// The fake's built-in `plan:` turn asks ExitPlanMode for `1. do it`.
async fn plan_request(s: &Session, sub: &mut Subscription) -> String {
    s.send_input("plan:go", &[], SendOptions::default());
    let ev = until(sub, |e| e["type"] == "plan_approval_request")
        .await
        .pop()
        .unwrap();
    ev["requestId"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn accepting_a_plan_records_accept_edits_with_the_prior_plan() {
    let f = fixture(None);
    let (s, mut sub) = f.started("rev-plan", "plan").await;
    let req = plan_request(&s, &mut sub).await;
    let t0 = now_ms();
    assert!(
        s.resolve_plan(
            &req,
            PlanDecision::Accept {
                edited_plan: Some("2. edited".into()),
                mode: None,
            }
        )
        .await
    );
    let t1 = now_ms();
    assert_eq!(s.permission_mode(), "acceptEdits");
    assert_recorded(f.record("rev-plan"), "acceptEdits", t0, t1);
    // One merge: `priorPlan` first, then the record.
    let bag = f.bag("rev-plan");
    assert_eq!(bag["priorPlan"], "2. edited");
    assert_eq!(
        bag.keys().collect::<Vec<_>>(),
        [
            "priorPlan",
            "permissionMode",
            "permissionModeAt",
            "permissionModeUserPicked"
        ]
    );
    f.mgr.remove(&s.id).await;
}

#[tokio::test]
async fn a_rejected_plan_records_no_mode() {
    let f = fixture(None);
    let (s, mut sub) = f.started("rev-reject", "plan").await;
    let req = plan_request(&s, &mut sub).await;
    assert!(
        s.resolve_plan(&req, PlanDecision::Reject { message: None })
            .await
    );
    assert_eq!(f.bag("rev-reject")["priorPlan"], "1. do it");
    assert_eq!(f.record("rev-reject"), None);
    f.mgr.remove(&s.id).await;
}

#[tokio::test]
async fn a_switch_overtaken_by_plan_acceptance_records_accept_edits() {
    let f = fixture(None);
    let (s, mut sub) = f.started("rev-race", "plan").await;
    let req = plan_request(&s, &mut sub).await;
    // The CLI holds the switch's reply until the plan turn is over (it
    // stashes requests while it waits on the plan answer).
    let switching = {
        let s = s.clone();
        tokio::spawn(async move { s.set_permission_mode("plan", false).await })
    };
    eventually(|| f.switch_sent()).await;
    assert!(
        s.resolve_plan(
            &req,
            PlanDecision::Accept {
                edited_plan: None,
                mode: None,
            }
        )
        .await
    );
    tokio::time::timeout(DEADLINE, switching)
        .await
        .expect("switch timeout")
        .unwrap();
    assert_eq!(s.permission_mode(), "acceptEdits");
    assert_eq!(f.record("rev-race").unwrap().mode, "acceptEdits");
    f.mgr.remove(&s.id).await;
}

#[tokio::test]
async fn a_later_switch_waits_for_the_earlier_one_and_its_record_wins() {
    // CC 2.1.314 chains switches (`permissionModeChain`): a later switch
    // starts once the earlier one settled, so it records last. Here the
    // earlier one waits on a CLI that never answers it, then settles as the
    // CLI exits under it (a closed transport, which isn't a refusal, so it
    // records its pick); the later one then finds the session dead and
    // keeps (and records) its own.
    let f = fixture(Some(json!({"control": {"set_permission_mode": {
        "$no_reply": true, "$emit": [{"$wait_file": "gate"}, {"$exit": 0}],
    }}})));
    let (s, _sub) = f.started("rev-older", "default").await;
    let older = s.try_set_permission_mode("plan", false);
    eventually(|| f.switch_sent()).await;
    let t0 = now_ms();
    let later = tokio::spawn(s.try_set_permission_mode("acceptEdits", false));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!later.is_finished(), "the later switch didn't wait");
    assert_eq!(s.permission_mode(), "plan");
    assert_eq!(f.record("rev-older"), None);
    std::fs::write(f.cwd.path().join("gate"), "").unwrap();
    let older = tokio::time::timeout(DEADLINE, older)
        .await
        .expect("older switch timeout")
        .unwrap();
    assert_eq!(older.mode, "plan");
    assert_eq!(older.refused, None);
    let later = tokio::time::timeout(DEADLINE, later)
        .await
        .expect("later switch timeout")
        .unwrap()
        .unwrap();
    assert_eq!(later.mode, "acceptEdits");
    assert_eq!(later.refused, None);
    assert_recorded(f.record("rev-older"), "acceptEdits", t0, now_ms());
    // The CLI was gone before the later switch's turn came.
    let sent = std::fs::read_to_string(&f.log).unwrap_or_default();
    assert_eq!(
        sent.matches("\"subtype\":\"set_permission_mode\"").count(),
        1
    );
    f.mgr.remove(&s.id).await;
}

#[test]
fn concurrent_merges_keep_each_others_keys() {
    let f = fixture(None);
    let cwd = f.cwd();
    // Warm the handle, so the merges below race on it as in a long-running
    // server.
    sessions_db::merge_session_state(&cwd, "rev-merge", Map::new()).unwrap();
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let cwd = cwd.clone();
            std::thread::spawn(move || {
                for i in 0..40 {
                    let mut patch = Map::new();
                    patch.insert(format!("k{t}_{i}"), json!(i));
                    sessions_db::merge_session_state(&cwd, "rev-merge", patch).unwrap();
                }
            })
        })
        .collect();
    let record = std::thread::spawn({
        let cwd = cwd.clone();
        move || {
            sessions_db::merge_session_state(
                &cwd,
                "rev-merge",
                permission_mode_record("plan", 7, false),
            )
            .unwrap()
        }
    });
    for t in threads {
        t.join().unwrap();
    }
    record.join().unwrap();
    let bag = sessions_db::get_session_state(&cwd, "rev-merge");
    let missing: BTreeSet<String> = (0..8)
        .flat_map(|t| (0..40).map(move |i| format!("k{t}_{i}")))
        .filter(|k| !bag.contains_key(k))
        .collect();
    assert!(
        missing.is_empty(),
        "lost {} keys: {missing:?}",
        missing.len()
    );
    assert_eq!(
        read_permission_mode_record(&bag),
        Some(PersistedMode {
            mode: "plan".into(),
            at: 7.0,
            user_picked: false,
        })
    );
}

#[tokio::test]
async fn a_revive_keeps_a_switch_made_after_the_last_prompt() {
    let f = fixture(None);
    let (s, _sub) = f.started("rev-e2e", "default").await;
    s.set_permission_mode("plan", false).await;
    // Reaped (or the server restarted): the session is no longer live.
    f.mgr.remove(&s.id).await;
    assert!(f.mgr.get("rev-e2e").is_none());
    // The transcript's last prompt ran a minute before the switch.
    f.transcript("rev-e2e", "default", now_ms() - 60_000);
    assert_eq!(
        f.mgr
            .resume_permission_mode("rev-e2e", &f.cwd(), Some("default".into()))
            .as_deref(),
        Some("plan")
    );
    // A prompt after the switch (in default) wins over it.
    f.transcript("rev-e2e", "default", now_ms() + 60_000);
    assert_eq!(
        f.mgr
            .resume_permission_mode("rev-e2e", &f.cwd(), Some("acceptEdits".into()))
            .as_deref(),
        Some("acceptEdits")
    );
}

#[tokio::test]
async fn a_revive_after_an_accepted_plan_leaves_plan() {
    let f = fixture(None);
    let (s, mut sub) = f.started("rev-accepted", "plan").await;
    let req = plan_request(&s, &mut sub).await;
    assert!(
        s.resolve_plan(
            &req,
            PlanDecision::Accept {
                edited_plan: None,
                mode: None,
            }
        )
        .await
    );
    f.mgr.remove(&s.id).await;
    // The last prompt was sent in plan mode, before the acceptance.
    f.transcript("rev-accepted", "plan", now_ms() - 60_000);
    assert_eq!(
        f.mgr
            .resume_permission_mode("rev-accepted", &f.cwd(), Some("default".into()))
            .as_deref(),
        Some("default")
    );
}

#[test]
fn transport_failures_are_not_refusals() {
    for m in [
        "Query closed before response received",
        "ProcessTransport is not ready for writing",
        "transport closed",
        "Claude Code process exited with code 1",
        "Operation aborted",
        "Claude Code process aborted by user",
        "QUERY CLOSED BEFORE RESPONSE",
        "x: Transport Closed: y",
    ] {
        assert!(is_transport_closed_error(m), "{m}");
    }
    for m in [
        "set_permission_mode:bypassPermissions rejected \u{2014} disabled by settings",
        "Claude Code process terminated by signal SIGKILL",
        "abort",
        "transportclosed",
        "process  exited",
        "",
        // `/i` without `u` folds ASCII only: the Kelvin sign isn't a `k`.
        "\u{212A}",
    ] {
        assert!(!is_transport_closed_error(m), "{m}");
    }
}

/// A folder where the database goes: nothing in it can be read or saved.
fn block_database(f: &Fixture) -> PathBuf {
    let db = paths::db_path(&f.cwd());
    std::fs::create_dir_all(&db).unwrap();
    db
}

#[tokio::test]
async fn an_unreadable_record_resumes_in_manual_or_a_narrower_default() {
    let f = fixture(None);
    let id = "rev-unreadable";
    f.transcript(id, "auto", now_ms());
    block_database(&f);
    let resume = |default: Option<&str>| {
        f.mgr
            .resume_permission_mode(id, &f.cwd(), default.map(str::to_owned))
    };
    assert_eq!(resume(Some("auto")).as_deref(), Some("default"));
    assert_eq!(
        resume(Some("bypassPermissions")).as_deref(),
        Some("default")
    );
    assert_eq!(resume(Some("dontAsk")).as_deref(), Some("dontAsk"));
    f.transcript(id, "plan", now_ms());
    assert_eq!(resume(Some("auto")).as_deref(), Some("plan"));
}

#[tokio::test]
async fn a_switch_that_cant_be_saved_is_tried_again_and_said() {
    let f = fixture(None);
    let (s, mut sub) = f.started("rev-save", "auto").await;
    claudius_core::db::close_db(&f.cwd());
    for suffix in ["", "-wal", "-shm"] {
        let file = format!("{}{suffix}", paths::db_path(&f.cwd()).display());
        let _ = std::fs::remove_file(file);
    }
    let blocked = block_database(&f);
    let pick = |mode: &'static str| s.try_set_permission_mode_opts(mode, false, true);
    pick("default").await.unwrap();
    std::fs::remove_dir(&blocked).unwrap();
    eventually(|| f.record("rev-save").is_some()).await;
    let record = f.record("rev-save").unwrap();
    assert_eq!(
        (record.mode.as_str(), record.user_picked),
        ("default", true)
    );

    claudius_core::db::close_db(&f.cwd());
    std::fs::remove_file(paths::db_path(&f.cwd())).unwrap();
    for suffix in ["-wal", "-shm"] {
        let file = format!("{}{suffix}", paths::db_path(&f.cwd()).display());
        let _ = std::fs::remove_file(file);
    }
    block_database(&f);
    pick("dontAsk").await.unwrap();
    until(&mut sub, |e| {
        e["message"]["content"]
            .as_str()
            .is_some_and(|c| c.contains("permission mode couldn't be saved"))
    })
    .await;
    // The chat itself keeps it.
    let kept = f
        .mgr
        .resume_permission_mode("rev-save", &f.cwd(), Some("auto".into()));
    assert_eq!(kept.as_deref(), Some("dontAsk"));
    f.mgr.remove(&s.id).await;
}
