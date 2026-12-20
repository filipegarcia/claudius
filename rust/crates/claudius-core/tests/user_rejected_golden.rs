//! CC 2.1.323 "Not run · rejected" (R14x), replayed against the TS
//! recording in `tests/fixtures/user_rejected_golden.json`
//! (`rust/scripts/user-rejected-golden.mjs`): a permission-card deny or a
//! rejected plan records the call's tool-use id (cleared once more than 200
//! are held), and the consume loop re-stamps that call's error tool_result
//! `user-rejected` before the `sdk` broadcast.
//!
//! Each case runs a real session on the fake CLI, whose turn raises the
//! recorded prompts (`$control` can_use_tool) and then streams the CLI's
//! tool_results; the prompts are answered in order through
//! `resolve_permission` / `submit_ask_answer` / `resolve_plan`. It compares
//! what TS recorded:
//! - `live`: the script's `sdk` user messages a subscriber that joined
//!   after `start()` got (the stamp happens before the broadcast);
//! - `late`: the same from the replay a subscriber joining after the turn
//!   gets (the buffered copy is the stamped one);
//! - `tasks`: the subagent messages persisted with their task (the stored
//!   copy);
//! - `prompts`: how many prompts the turn raised.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_agent::js;
use claudius_core::db::{self, Mode};
use claudius_core::paths;
use claudius_core::session::{
    PermissionDecision, PlanDecision, RuntimeOptions, SendOptions, Session, SessionOptions,
    Subscription,
};
use claudius_core::session_manager::SessionManager;
use serde_json::{Map, Value, json};

fn fixture() -> &'static Value {
    static F: OnceLock<Value> = OnceLock::new();
    F.get_or_init(|| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/user_rejected_golden.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    })
}

const PROMPT_TYPES: [&str; 4] = [
    "permission_request",
    "ask_user_question",
    "plan_approval_request",
    "mcp_elicitation_request",
];

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    fake: PathBuf,
    /// The fake CLI behind a gate, so the subscriber joins first.
    gated: PathBuf,
}

/// One isolated `$HOME` + config dir per test binary, with the recorder's
/// user settings.json (no feedback nudge) and the fake CLI built.
fn env() -> &'static Env {
    static E: OnceLock<Env> = OnceLock::new();
    E.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let config = root.join("config");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert!(paths::set_home_override(home.clone()));
        assert!(paths::set_config_dir_override(config));
        std::fs::write(
            home.join(".claude/settings.json"),
            "{\n  \"feedbackSurveyRate\": 0\n}\n",
        )
        .unwrap();
        let gated = root.join("gated-claude");
        std::fs::write(
            &gated,
            "#!/bin/sh\nwhile [ ! -e \"$R14X_GATE\" ]; do sleep 0.005; done\nexec \"$R14X_FAKE\" \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&gated, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        Env {
            _tmp: tmp,
            root,
            fake: test_bins::fake_claude(),
            gated,
        }
    })
}

fn is_prompt(e: &Value) -> bool {
    PROMPT_TYPES.iter().any(|t| e["type"] == *t)
}

/// The recorder's `userMessages`: the script's `sdk` user messages (the
/// session's echo of the prompt carries the session id).
fn user_messages(events: &[Value]) -> Value {
    events
        .iter()
        .filter(|e| {
            e["type"] == "sdk"
                && e["message"]["type"] == "user"
                && e["message"]["session_id"] == "sess-r14x"
        })
        .map(|e| e["message"].clone())
        .collect()
}

fn drain(sub: &mut Subscription, into: &mut Vec<Value>) {
    while let Ok(ev) = sub.rx.try_recv() {
        into.push(ev);
    }
}

async fn wait_for(mut pred: impl FnMut() -> bool, ms: u64) -> bool {
    for _ in 0..ms / 2 {
        if pred() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    pred()
}

/// The recorder's `answer`.
async fn answer(s: &Session, ev: &Value, a: &Value) -> bool {
    let id = ev["requestId"].as_str().unwrap();
    if let Some(d) = a.get("perm") {
        s.resolve_permission(
            id,
            serde_json::from_value::<PermissionDecision>(d.clone()).unwrap(),
        )
    } else if let Some(answers) = a.get("ask") {
        s.submit_ask_answer(id, answers.as_array().unwrap())
    } else if let Some(d) = a.get("plan") {
        s.resolve_plan(
            id,
            serde_json::from_value::<PlanDecision>(d.clone()).unwrap(),
        )
        .await
    } else {
        panic!("unknown answer {a}")
    }
}

/// One case, recorded the way the recorder records it.
async fn run(i: usize, case: &Value) -> Map<String, Value> {
    let e = env();
    let name = case["name"].as_str().unwrap();
    let id = case["id"].as_str().unwrap();
    let cwd = e.root.join("cases").join(i.to_string());
    std::fs::create_dir_all(&cwd).unwrap();
    let cwd_s = cwd.display().to_string();
    let dir = e.root.join("io").join(i.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("stdin.log");
    let gate = dir.join("go");

    let mut options = case["options"].as_object().unwrap().clone();
    options.insert("id".into(), json!(id));
    options.insert("cwd".into(), json!(cwd_s));
    let mut opts: SessionOptions = serde_json::from_value(Value::Object(options))
        .unwrap_or_else(|err| panic!("{name}: options: {err}"));
    opts.runtime = RuntimeOptions {
        claude_bin: Some(e.gated.clone()),
        env_override: Some(HashMap::from([
            ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
            ("R14X_GATE".to_owned(), gate.display().to_string()),
            ("R14X_FAKE".to_owned(), e.fake.display().to_string()),
            (
                "FAKE_CLAUDE_SCRIPT".to_owned(),
                case["script"].as_str().unwrap().to_owned(),
            ),
            ("FAKE_CLAUDE_LOG".to_owned(), log.display().to_string()),
        ])),
    };
    let mgr = Arc::new(SessionManager::default());
    let s = mgr
        .create(opts)
        .await
        .unwrap_or_else(|err| panic!("{name}: create: {err}"));
    let mut sub = s.subscribe(None, None);
    std::fs::write(&gate, "").unwrap();
    let mut live: Vec<Value> = Vec::new();
    let initialized =
        || std::fs::read_to_string(&log).is_ok_and(|l| l.contains("\"subtype\":\"initialize\""));
    assert!(wait_for(initialized, 10_000).await, "{name}: no initialize");
    assert!(
        wait_for(
            || {
                drain(&mut sub, &mut live);
                live.iter().any(|e| e["type"] == "effort_applied")
            },
            10_000
        )
        .await,
        "{name}: no effort_applied"
    );
    s.send_input("go", &[], SendOptions::default());

    let answers = case["answers"].as_array().unwrap();
    let result_in = |live: &[Value]| {
        live.iter()
            .any(|e| e["type"] == "sdk" && e["message"]["type"] == "result")
    };
    let mut k = 0;
    loop {
        let mut prompt = None;
        let ready = wait_for(
            || {
                drain(&mut sub, &mut live);
                prompt = live.iter().filter(|e| is_prompt(e)).nth(k).cloned();
                prompt.is_some() || result_in(&live)
            },
            15_000,
        )
        .await;
        assert!(ready, "{name}: stuck after {k} prompts");
        let Some(ev) = prompt else { break };
        let a = answers
            .get(k)
            .unwrap_or_else(|| panic!("{name}: prompt {k} has no answer"));
        assert!(answer(&s, &ev, a).await, "{name}: answer {k} was refused");
        k += 1;
    }
    // As long as the recorder waits for its fire-and-forget task writes.
    tokio::time::sleep(Duration::from_millis(150)).await;
    drain(&mut sub, &mut live);
    drop(sub);

    let mut late_sub = s.subscribe(None, None);
    let mut late = Vec::new();
    drain(&mut late_sub, &mut late);
    drop(late_sub);
    let tasks: Vec<Value> = db::open_db(&cwd_s, Mode::ReadOnly)
        .unwrap()
        .with(|c| {
            let mut st = c.prepare(
                "SELECT task_id, inner_messages FROM session_tasks WHERE session_id = ? ORDER BY task_id",
            )?;
            let rows = st.query_map([id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap()
        .into_iter()
        .map(|(task_id, inner)| {
            let inner: Vec<Value> = serde_json::from_str(&inner).unwrap();
            let messages: Vec<Value> = inner.into_iter().map(|m| m["message"].clone()).collect();
            json!({"taskId": task_id, "messages": messages})
        })
        .collect();
    s.end().await;

    let mut got = Map::new();
    got.insert("prompts".into(), json!(k));
    got.insert("live".into(), user_messages(&live));
    got.insert("late".into(), user_messages(&late));
    got.insert("tasks".into(), Value::Array(tasks));
    got
}

const FIELDS: [&str; 4] = ["prompts", "live", "late", "tasks"];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn user_rejected_matches_ts() {
    env();
    let cases = fixture()["cases"].as_array().unwrap();
    assert!(cases.len() >= 22, "{} cases", cases.len());
    let mut diffs = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let got = run(i, case).await;
        for field in FIELDS {
            // `JSON.stringify` text on both sides: key order counts.
            let (want, have) = (js::stringify(&case[field]), js::stringify(&got[field]));
            if want != have {
                diffs.push(format!("{name} / {field}:\n  TS:   {want}\n  Rust: {have}"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(env().root.join("cases"));
    assert!(
        diffs.is_empty(),
        "{} differences:\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}

/// The fixture is what the recorder writes: every case's answers match its
/// prompts, and the stamp shows where the TS put it (a guard against a
/// recording that proves nothing).
#[test]
fn fixture_covers_the_cases() {
    let cases = fixture()["cases"].as_array().unwrap();
    let stamped =
        |c: &Value| js::stringify(&c["live"]).contains("\"non_execution_kind\":\"user-rejected\"");
    let by_name = |n: &str| {
        cases
            .iter()
            .find(|c| c["name"] == n)
            .unwrap_or_else(|| panic!("no case {n}"))
    };
    for c in cases {
        assert_eq!(
            c["prompts"].as_u64(),
            Some(c["answers"].as_array().unwrap().len() as u64),
            "{}",
            c["name"]
        );
        assert_eq!(c["live"], c["late"], "{}", c["name"]);
    }
    assert!(stamped(by_name(
        "deny, then the engine's permission-rule result"
    )));
    assert!(stamped(by_name("plan rejected, then its result")));
    assert!(!stamped(by_name("allow, then an error result")));
    assert!(!stamped(by_name("plan accepted, then an error result")));
    assert!(!stamped(by_name("a cancelled question is not a rejection")));
    assert!(by_name("the 202nd deny starts over, a non-string id counting")["prompts"] == 202);
    let task = &by_name("a subagent's denied call, stored with its task")["tasks"][0];
    assert!(js::stringify(task).contains("\"non_execution_kind\":\"user-rejected\""));
}
