//! CC 2.1.314 — "[Cloud sessions] Fixed the permission mode picker staying
//! on Auto after a running … session refused the switch; it now shows the
//! mode in use and tells you" (R14s), on real sessions against the scripted
//! fake CLI, replaying `fixtures/permission_mode_switch_golden.json`
//! (recorded from the real TS `Session` against the same fake CLI by
//! `rust/scripts/permission-mode-switch-golden.mjs`): a refused switch rolls
//! back (only its own write), broadcasts `mode_changed` with the mode in use
//! and reports `{mode, refused: {requested, reason}}`; switches run one at a
//! time in call order; the plan re-entry / auto-exit reminders are queued
//! only once the engine took the switch; a closed transport (or a session
//! that died under the switch) isn't a refusal; a host leaving auto
//! raises no notice when the engine refused to leave; and (R14s2, CC
//! 2.1.299's `autoCheckedModel`) a switch into auto re-checks a model that
//! changed under it (a `set_model` landing in its catalog lookup or its
//! engine round trip, or the model the SDK resolved) and leaves auto from
//! inside the switch, not through the chain it holds (that would deadlock:
//! the switch timeout below catches it). Each case compares
//! what every switch resolved to, the `mode_changed` / `model_changed` /
//! `advisor_disabled_on_model_change` events, the mode afterwards, the `set_permission_mode` requests the CLI
//! read, the user messages it read (where the reminders ride) and the
//! session row's state bag. Plus the ports of the TS unit tests'
//! ordering checks the fixture can't show.

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_agent::js;
use claudius_core::session::{
    PermissionModeRefusal, PlanDecision, RuntimeOptions, SendOptions, Session, SessionOptions,
    SetPermissionModeResult, Subscription,
};
use claudius_core::session_manager::SessionManager;
use claudius_core::{db, now_ms, paths, sessions_db};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};

struct Env {
    root: tempfile::TempDir,
    home: PathBuf,
    fake: PathBuf,
}

/// One isolated `$HOME` + config dir per test binary, and the fake CLI built.
fn env() -> &'static Env {
    static E: OnceLock<Env> = OnceLock::new();
    E.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("config");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert!(paths::set_home_override(home.clone()));
        assert!(paths::set_config_dir_override(config));
        Env {
            root,
            home,
            fake: test_bins::fake_claude(),
        }
    })
}

fn fixture() -> &'static Value {
    static F: OnceLock<Value> = OnceLock::new();
    F.get_or_init(|| {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/permission_mode_switch_golden.json");
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    })
}

/// The user settings, the manager and the case's cwd are shared state:
/// cases (and the tests below) run one at a time.
fn serial() -> &'static tokio::sync::Mutex<()> {
    static M: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    M.get_or_init(|| tokio::sync::Mutex::new(()))
}

const DEADLINE: Duration = Duration::from_secs(30);

struct Case {
    mgr: Arc<SessionManager>,
    cwd: String,
    log: PathBuf,
    _dir: tempfile::TempDir,
}

/// A manager whose sessions run the fake CLI with `script`, in a fresh cwd,
/// and the user settings.json written as `settings` (pretty, as TS writes
/// it).
fn case(script: &str, settings: &Value) -> Case {
    let e = env();
    std::fs::write(
        e.home.join(".claude/settings.json"),
        format!("{}\n", serde_json::to_string_pretty(settings).unwrap()),
    )
    .unwrap();
    let dir = tempfile::tempdir_in(e.root.path()).unwrap();
    let cwd = dir.path().canonicalize().unwrap().display().to_string();
    let log = dir.path().join("stdin.log");
    let mut envmap: HashMap<String, String> = HashMap::new();
    envmap.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
    envmap.insert("FAKE_CLAUDE_LOG".into(), log.display().to_string());
    envmap.insert("FAKE_CLAUDE_SCRIPT".into(), script.to_owned());
    let mgr = Arc::new(SessionManager::default());
    *mgr.runtime.lock().unwrap() = RuntimeOptions {
        claude_bin: Some(e.fake.clone()),
        env_override: Some(envmap),
    };
    Case {
        mgr,
        cwd,
        log,
        _dir: dir,
    }
}

impl Case {
    /// The session started in `opts`, its CLI up: the log shows the
    /// `initialize` and the init's `effort_applied` is in (as the recorder
    /// waits), then 100 ms for a session starting in auto to check its
    /// model on the side. With `hold` (the script holds the `initialize`
    /// reply), only the first.
    async fn started(&self, opts: SessionOptions, hold: bool) -> (Arc<Session>, Subscription) {
        let s = self
            .mgr
            .create(SessionOptions {
                cwd: Some(self.cwd.clone()),
                ..opts
            })
            .await
            .expect("create");
        let mut sub = s.subscribe(None, None);
        if !hold {
            until(&mut sub, |e| e["type"] == "effort_applied").await;
        }
        eventually(|| self.read().contains("\"subtype\":\"initialize\"")).await;
        if !hold {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        (s, sub)
    }

    /// The `model` the user settings.json names, if it parses.
    fn persisted_model(&self) -> Option<Value> {
        let text = std::fs::read_to_string(env().home.join(".claude/settings.json")).ok()?;
        serde_json::from_str::<Value>(&text)
            .ok()?
            .get("model")
            .cloned()
    }

    fn read(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// The stdin lines the CLI read, parsed.
    fn lines(&self) -> Vec<Value> {
        self.read()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// The modes of the `set_permission_mode` requests the CLI read.
    fn requests(&self) -> Vec<Value> {
        self.lines()
            .into_iter()
            .filter(|m| {
                m["type"] == "control_request" && m["request"]["subtype"] == "set_permission_mode"
            })
            .map(|m| m["request"]["mode"].clone())
            .collect()
    }

    /// The session row's `state` text, read through the handle that wrote
    /// it, then that handle closed.
    fn row(&self, id: &str) -> Option<String> {
        let row = db::cached_db(&self.cwd, db::Mode::ReadWrite).and_then(|d| {
            d.with(|conn| {
                conn.query_row("SELECT state FROM sessions WHERE id = ?", [id], |r| {
                    r.get::<_, Option<String>>(0)
                })
                .optional()
            })
            .unwrap()
            .flatten()
        });
        db::close_db(&self.cwd);
        row
    }
}

async fn until(sub: &mut Subscription, pred: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = tokio::time::timeout(DEADLINE, sub.recv())
            .await
            .unwrap_or_else(|_| panic!("event timeout after {seen:#?}"))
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

/// A `permissionModeAt` taken in `t0..=t1` reads "$NOW" (the recorder's
/// `unstampRow`).
fn unstamp_row(text: Option<String>, t0: i64, t1: i64) -> Option<String> {
    let text = text?;
    let Ok(Value::Object(mut bag)) = js::json_parse(&text) else {
        return Some(text);
    };
    match bag.get("permissionModeAt").and_then(Value::as_f64) {
        Some(at) if at >= t0 as f64 && at <= t1 as f64 => {
            bag.insert("permissionModeAt".into(), json!("$NOW"));
            Some(js::stringify(&Value::Object(bag)))
        }
        _ => Some(text),
    }
}

fn is_result(e: &Value) -> bool {
    e["type"] == "sdk" && e["message"]["type"] == "result"
}

/// One recorded case, replayed: what the recorder recorded, as Rust gets it.
async fn replay(c: &Value) -> Value {
    let name = c["name"].as_str().unwrap();
    let id = c["id"].as_str().unwrap();
    let f = case(c["script"].as_str().unwrap(), &c["settings"]);
    if let Some(plan) = c["priorPlan"].as_str() {
        let mut patch = Map::new();
        patch.insert("priorPlan".into(), json!(plan));
        sessions_db::merge_session_state(&f.cwd, id, patch).unwrap();
    }
    let options = &c["options"];
    let t0 = now_ms();
    let (s, mut sub) = f
        .started(
            SessionOptions {
                id: Some(id.into()),
                permission_mode: Some(c["start"].as_str().unwrap().into()),
                restricted_mode: options["restrictedMode"].as_bool(),
                model: options["model"].as_str().map(str::to_owned),
                ..Default::default()
            },
            c["hold"] == true,
        )
        .await;
    let mark = s.buffer_snapshot().len();
    let mut pending = vec![];
    let mut results = vec![];
    let mut models = vec![];
    let mut plan_request = String::new();
    for op in c["ops"].as_array().unwrap() {
        let arg = &op[1];
        match op[0].as_str().unwrap() {
            "switch" => pending.push(s.try_set_permission_mode(arg.as_str().unwrap(), false)),
            "await" => {
                for p in pending.drain(..) {
                    let r = tokio::time::timeout(DEADLINE, p)
                        .await
                        .unwrap_or_else(|_| panic!("{name}: switch timeout"))
                        .unwrap();
                    results.push(r.to_json());
                }
            }
            "sent" => {
                let n = arg.as_u64().unwrap() as usize;
                eventually(|| f.requests().len() >= n).await;
            }
            "plan" => {
                s.send_input("plan:go", &[], SendOptions::default());
                let ev = until(&mut sub, |e| e["type"] == "plan_approval_request")
                    .await
                    .pop()
                    .unwrap();
                plan_request = ev["requestId"].as_str().unwrap().to_owned();
            }
            "acceptPlan" => {
                assert!(
                    s.resolve_plan(
                        &plan_request,
                        PlanDecision::Accept {
                            edited_plan: None,
                            mode: None,
                        }
                    )
                    .await
                );
            }
            "model" => {
                s.set_model(arg.as_str().map(str::to_owned), "picker")
                    .await
                    .unwrap();
            }
            "modelStart" => {
                let s = s.clone();
                let model = arg.as_str().map(str::to_owned);
                models.push(tokio::spawn(
                    async move { s.set_model(model, "picker").await },
                ));
            }
            "modelAwait" => {
                for m in models.drain(..) {
                    tokio::time::timeout(DEADLINE, m)
                        .await
                        .unwrap_or_else(|_| panic!("{name}: model switch timeout"))
                        .unwrap()
                        .unwrap();
                }
            }
            "persisted" => {
                eventually(|| f.persisted_model().as_ref() == Some(arg)).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            "gate" => {
                std::fs::write(Path::new(&f.cwd).join(arg.as_str().unwrap()), "").unwrap();
            }
            "sleep" => {
                tokio::time::sleep(Duration::from_millis(arg.as_u64().unwrap())).await;
            }
            "event" => {
                eventually(|| {
                    s.buffer_snapshot()[mark..]
                        .iter()
                        .any(|e| e["type"] == *arg)
                })
                .await;
            }
            "prompt" => {
                s.send_input(arg.as_str().unwrap(), &[], SendOptions::default());
                until(&mut sub, is_result).await;
            }
            o => panic!("unknown op {o}"),
        }
    }
    assert!(pending.is_empty(), "{name}: a switch was never awaited");
    assert!(
        models.is_empty(),
        "{name}: a model switch was never awaited"
    );
    let t1 = now_ms();
    let events: Vec<Value> = s.buffer_snapshot()[mark..]
        .iter()
        .filter(|e| {
            e["type"] == "mode_changed"
                || e["type"] == "model_changed"
                || e["type"] == "advisor_disabled_on_model_change"
        })
        .cloned()
        .collect();
    let prompts: Vec<Value> = f
        .lines()
        .into_iter()
        .filter(|m| m["type"] == "user")
        .map(|m| m["message"]["content"].clone())
        .collect();
    let out = json!({
        "results": results,
        "events": events,
        "mode": s.permission_mode(),
        "requests": f.requests(),
        "prompts": prompts,
        "row": unstamp_row(f.row(id), t0, t1),
    });
    f.mgr.remove(&s.id).await;
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switches_match_ts() {
    let _serial = serial().lock().await;
    let cases = fixture()["cases"].as_array().unwrap();
    assert!(cases.len() >= 43, "{}", cases.len());
    let mut refused = 0;
    for c in cases {
        let got = replay(c).await;
        // CC 2.1.352 (a9ce20e3): `permissionModeRecord` now always writes
        // `permissionModeUserPicked` (false for programmatic switches).
        let want_row = match c["row"].as_str() {
            Some(s)
                if s.contains(r#""permissionModeAt":"$NOW""#)
                    && !s.contains("permissionModeUserPicked") =>
            {
                Value::String(s.replacen(
                    r#""permissionModeAt":"$NOW""#,
                    r#""permissionModeAt":"$NOW","permissionModeUserPicked":false"#,
                    1,
                ))
            }
            _ => c["row"].clone(),
        };
        let want = json!({
            "results": c["results"],
            "events": c["events"],
            "mode": c["mode"],
            "requests": c["requests"],
            "prompts": c["prompts"],
            "row": want_row,
        });
        assert_eq!(got, want, "{}", c["name"]);
        refused += c["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r.get("refused").is_some())
            .count();
    }
    // The fixture does exercise refusals (and a stable reason text).
    assert!(refused >= 12, "{refused}");
    assert_eq!(
        fixture()["refusal"],
        "set_permission_mode:bypassPermissions rejected \u{2014} disabled by settings"
    );
}

/// The TS unit test's ordering check, which the fixture only shows through
/// its outcome: while the first switch waits on the engine, the second
/// hasn't reached it; the second applies once the first was refused and
/// rolled back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_switch_waits_for_the_one_before_it() {
    let _serial = serial().lock().await;
    let script = json!({"control": {"set_permission_mode": {"$sequence": [
        {"$before": [{"$wait_file": "gate"}], "$error": "refused"},
        {"$response": {}},
    ]}}});
    let f = case(&script.to_string(), &json!({"feedbackSurveyRate": 0}));
    let (s, _sub) = f
        .started(
            SessionOptions {
                id: Some("r14s-wait".into()),
                ..Default::default()
            },
            false,
        )
        .await;
    let first = s.try_set_permission_mode("bypassPermissions", false);
    let second = tokio::spawn(s.try_set_permission_mode("acceptEdits", false));
    // The CLI holds the first one's reply on the gate: by the time it has
    // read the first request (the gate blocks it before it reads more), the
    // second switch has had every chance to write its own.
    eventually(|| f.requests().len() == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!second.is_finished());
    assert_eq!(s.permission_mode(), "bypassPermissions");
    std::fs::write(Path::new(&f.cwd).join("gate"), "").unwrap();
    let first = tokio::time::timeout(DEADLINE, first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first,
        SetPermissionModeResult {
            mode: "default".into(),
            refused: Some(PermissionModeRefusal {
                requested: "bypassPermissions".into(),
                reason: "refused".into(),
            }),
            substituted: None,
        }
    );
    let second = tokio::time::timeout(DEADLINE, second)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(second.mode, "acceptEdits");
    assert_eq!(second.refused, None);
    assert_eq!(
        f.requests(),
        [json!("bypassPermissions"), json!("acceptEdits")]
    );
    let modes: Vec<Value> = s
        .buffer_snapshot()
        .into_iter()
        .filter(|e| e["type"] == "mode_changed")
        .map(|e| e["mode"].clone())
        .collect();
    assert_eq!(modes, [json!("default"), json!("acceptEdits")]);
    f.mgr.remove(&s.id).await;
}

/// A switch keeps its place in the chain from the call, not from the first
/// poll, and runs to the end even when its caller goes away (an HTTP client
/// hanging up), as a TS promise does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_switch_runs_to_the_end_without_its_caller() {
    let _serial = serial().lock().await;
    let script = json!({"control": {"set_permission_mode": {"$sequence": [
        {"$before": [{"$wait_file": "gate"}], "$error": "refused"},
        {"$response": {}},
    ]}}});
    let f = case(&script.to_string(), &json!({"feedbackSurveyRate": 0}));
    let (s, _sub) = f
        .started(
            SessionOptions {
                id: Some("r14s-dropped".into()),
                ..Default::default()
            },
            false,
        )
        .await;
    // Called first, polled never.
    let first = s.try_set_permission_mode("plan", false);
    let second = s.try_set_permission_mode("acceptEdits", false);
    eventually(|| f.requests().len() == 1).await;
    assert_eq!(f.requests(), [json!("plan")]);
    drop(first);
    std::fs::write(Path::new(&f.cwd).join("gate"), "").unwrap();
    let second = tokio::time::timeout(DEADLINE, second)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.mode, "acceptEdits");
    // The dropped one still rolled back (and said so) before the next ran.
    let modes: Vec<Value> = s
        .buffer_snapshot()
        .into_iter()
        .filter(|e| e["type"] == "mode_changed")
        .map(|e| e["mode"].clone())
        .collect();
    assert_eq!(modes, [json!("default"), json!("acceptEdits")]);
    f.mgr.remove(&s.id).await;
}

/// Without a CLI there's no engine to refuse: the switch applies.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_switch_without_a_query_applies() {
    let _serial = serial().lock().await;
    let f = case("{}", &json!({"feedbackSurveyRate": 0}));
    let s = Session::new(SessionOptions {
        id: Some("r14s-noquery".into()),
        cwd: Some(f.cwd.clone()),
        ..Default::default()
    })
    .unwrap();
    let r = s.try_set_permission_mode("plan", false).await.unwrap();
    assert_eq!(r.to_json(), json!({"mode": "plan"}));
    assert_eq!(s.permission_mode(), "plan");
}

#[test]
fn the_result_prints_as_ts_builds_it() {
    let ok = SetPermissionModeResult {
        mode: "plan".into(),
        refused: None,
        substituted: None,
    };
    assert_eq!(js::stringify(&ok.to_json()), r#"{"mode":"plan"}"#);
    let refused = SetPermissionModeResult {
        mode: "default".into(),
        refused: Some(PermissionModeRefusal {
            requested: "auto".into(),
            reason: "no".into(),
        }),
        substituted: None,
    };
    assert_eq!(
        js::stringify(&refused.to_json()),
        r#"{"mode":"default","refused":{"requested":"auto","reason":"no"}}"#
    );
}
