//! Replays `fixtures/cleanup_golden.json` (recorded by
//! `rust/scripts/cleanup-golden.mjs` from the real TS SDK) against
//! [`Query`]: the same fake-CLI script and the same steps, and every control
//! request, `initialize` and the message stream must settle the same way
//! once the CLI is gone, dying, or the host aborted (`close()`, the SDK's
//! `abortController.abort()`).
//!
//! Steps (see the recorder): `request` starts `background_tasks`, `settle`
//! waits for it, `init` records `initialization_result()`, `drain` reads the
//! stream to its end, `until_result` up to the first `result`, `next` one
//! message, `abort`, `sleep`; `drain_within` drains and records whether that
//! took at most so many ms; `call` starts `set_permission_mode` /
//! `interrupt_with` (SDK 0.3.352: `{mode}`, the interrupt receipt), `prompt`
//! sends a user message, `tap` records what the CLI read off its stdin
//! (`FAKE_CLAUDE_STDIN_TAP`), summarised. An outcome is `{ok}` or
//! `{error: message}` plus the error's `refusalCause` / `errorCode`; the
//! stream's end is `{ok: null}` or `{error}`. A case with `exe` runs that
//! shell script as the CLI; one with `mcp` passes an external MCP server
//! (sent in `initialize`, so prompts and host requests wait for its reply).
#![cfg(unix)]

#[path = "support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::path::PathBuf;
use std::task::Poll;
use std::time::{Duration, Instant};

use claudius_agent::{AgentError, InterruptOptions, McpServerConfig, Options, Query};
use serde_json::{Map, Value, json};
use tokio::task::JoinHandle;

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cleanup_golden.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// An error as the recorder's `failure()` writes it.
fn failure(e: &AgentError) -> Value {
    let mut m = Map::new();
    m.insert("error".into(), json!(e.to_string()));
    if let Some(c) = e.refusal_cause() {
        m.insert("refusalCause".into(), json!(c));
    }
    if let Some(c) = e.error_code() {
        m.insert("errorCode".into(), json!(c));
    }
    Value::Object(m)
}

fn outcome<T: Into<Value>>(r: Result<T, AgentError>) -> Value {
    match r {
        Ok(v) => json!({"ok": v.into()}),
        Err(e) => failure(&e),
    }
}

/// One stdin line the CLI read, as the recorder's `tapped()` sums it up:
/// `initialize` by name, other control requests whole with their
/// envelope's other keys, prompts by text, anything else by type.
fn tapped(line: &str) -> Value {
    let m: Value = serde_json::from_str(line).unwrap();
    match m["type"].as_str() {
        Some("control_request") => {
            let request = &m["request"];
            let mut o = Map::new();
            o.insert(
                "control_request".into(),
                if request["subtype"] == "initialize" {
                    json!("initialize")
                } else {
                    request.clone()
                },
            );
            for (k, v) in m.as_object().unwrap() {
                if !["type", "request_id", "request"].contains(&k.as_str()) {
                    o.insert(k.clone(), v.clone());
                }
            }
            Value::Object(o)
        }
        Some("user") => {
            let text: String = m["message"]["content"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["text"].as_str().unwrap_or_default())
                .collect();
            json!({"user": text})
        }
        Some(t) => {
            let sub = m["response"]["subtype"].clone();
            json!({t: if sub.is_null() { json!(true) } else { sub }})
        }
        None => panic!("untyped stdin line {line}"),
    }
}

/// Run `fut` up to its first wait, so whatever it writes has been written
/// before the next step, as with the SDK's synchronous `transport.write`;
/// only then hand it to a task. A spawned task alone may run after the next
/// step's write.
async fn start(fut: impl Future<Output = Value> + Send + 'static) -> JoinHandle<Value> {
    let mut fut = Box::pin(fut);
    match poll_fn(|cx| Poll::Ready(fut.as_mut().poll(cx))).await {
        Poll::Ready(v) => tokio::spawn(async move { v }),
        Poll::Pending => tokio::spawn(fut),
    }
}

/// What the recorder captures for one case, from the Rust side.
async fn replay(case: Value, settle: Duration) -> (String, Value) {
    let name = case["name"].as_str().unwrap().to_owned();
    let tmp = tempfile::tempdir().unwrap();
    // A case's own shell-script CLI, or the fake.
    let cli = match case["exe"].as_str() {
        Some(exe) => {
            use std::os::unix::fs::PermissionsExt;
            let cli = tmp.path().join("cli");
            std::fs::write(&cli, exe).unwrap();
            std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
            cli
        }
        None => test_bins::private_copy(env!("CARGO_BIN_EXE_claudius-fake-claude")),
    };
    let tap = tmp.path().join("stdin.tap");
    let mut opts = Options {
        path_to_claude_code_executable: Some(cli),
        cwd: Some(tmp.path().to_path_buf()),
        env: Some(
            [
                ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
                ("HOME".to_owned(), tmp.path().display().to_string()),
                ("FAKE_CLAUDE_SCRIPT".to_owned(), case["script"].to_string()),
                (
                    "FAKE_CLAUDE_STDIN_TAP".to_owned(),
                    tap.display().to_string(),
                ),
            ]
            .into_iter()
            .collect(),
        ),
        ..Default::default()
    };
    if case["mcp"] == true {
        opts.mcp_servers.insert(
            "ext".into(),
            McpServerConfig::External(
                json!({"type": "stdio", "command": "nope-mcp", "args": ["--x"]}),
            ),
        );
    }
    let mut q = match case["mode"].as_str().unwrap() {
        "single" => Query::spawn_prompt("hi", opts).await,
        _ => Query::spawn(opts).await,
    }
    .unwrap_or_else(|e| panic!("{name}: spawn: {e}"));
    let h = q.handle();
    let mut out = Map::new();
    let mut started: HashMap<String, JoinHandle<Value>> = HashMap::new();
    let mut ended = false;
    for step in case["steps"].as_array().unwrap() {
        let op = step[0].as_str().unwrap();
        let arg = &step[1];
        match op {
            "request" => {
                let h = h.clone();
                let task = start(async move { outcome(h.background_tasks(None).await) }).await;
                started.insert(arg.as_str().unwrap().to_owned(), task);
            }
            "call" => {
                let h = h.clone();
                let a = step[3].clone();
                let task = match step[2].as_str().unwrap() {
                    "setPermissionMode" => {
                        let mode = a.as_str().unwrap().to_owned();
                        start(async move {
                            outcome(
                                h.set_permission_mode(&mode)
                                    .await
                                    .map(|m| m.map_or(Value::Null, |m| json!({"mode": m}))),
                            )
                        })
                        .await
                    }
                    "interrupt" => {
                        let opts = InterruptOptions {
                            cancel_queued: a["cancelQueued"] == true,
                            cancel_loop_wakeups: a["cancelLoopWakeups"] == true,
                            interrupted_by: a.get("interruptedBy").cloned(),
                        };
                        start(async move {
                            outcome(h.interrupt_with(&opts).await.map(|r| {
                                r.as_ref()
                                    .map_or(Value::Null, claudius_agent::InterruptReceipt::to_json)
                            }))
                        })
                        .await
                    }
                    m => panic!("{name}: unknown call {m}"),
                };
                started.insert(arg.as_str().unwrap().to_owned(), task);
            }
            "prompt" => {
                let msg = json!({"type": "user",
                    "message": {"role": "user", "content": [{"type": "text", "text": arg}]},
                    "parent_tool_use_id": null, "session_id": ""});
                // A held prompt waits inside the call: drive it to its write
                // (or its queueing) like a request, then let it be.
                let h = h.clone();
                drop(start(async move { outcome(h.send_user_message(&msg).await.map(|()| Value::Null)) }).await);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            "tap" => {
                let lines = std::fs::read_to_string(&tap).unwrap_or_default();
                let got: Vec<Value> = lines
                    .lines()
                    .filter(|l| !l.is_empty())
                    .map(tapped)
                    .collect();
                out.insert("tap".to_owned(), Value::Array(got));
            }
            "settle" => {
                let label = arg.as_str().unwrap();
                let task = started.remove(label).unwrap();
                let got = match tokio::time::timeout(settle, task).await {
                    Ok(r) => r.unwrap(),
                    Err(_) => json!("pending"),
                };
                out.insert(label.to_owned(), got);
            }
            "init" => {
                let got = match tokio::time::timeout(settle, h.initialization_result()).await {
                    Ok(r) => outcome(r.map(|_| "initialized")),
                    Err(_) => json!("pending"),
                };
                out.insert("init".to_owned(), got);
            }
            "drain" | "drain_within" | "until_result" | "next" => {
                let t0 = Instant::now();
                while !ended {
                    match tokio::time::timeout(Duration::from_secs(20), q.next())
                        .await
                        .unwrap_or_else(|_| panic!("{name}: the stream never ended"))
                    {
                        None => {
                            ended = true;
                            out.insert("stream".to_owned(), json!({"ok": null}));
                        }
                        Some(Err(e)) => {
                            ended = true;
                            out.insert("stream".to_owned(), failure(&e));
                        }
                        Some(Ok(m)) => {
                            if op == "next" || (op == "until_result" && m["type"] == "result") {
                                break;
                            }
                        }
                    }
                }
                if op == "drain_within" {
                    let within = t0.elapsed() <= Duration::from_millis(arg.as_u64().unwrap());
                    out.insert("drainedWithin".to_owned(), json!(within));
                }
            }
            "abort" => h.close().await,
            "sleep" => tokio::time::sleep(Duration::from_millis(arg.as_u64().unwrap())).await,
            _ => panic!("{name}: unknown step {op}"),
        }
    }
    h.close().await;
    (name, Value::Object(out))
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_at_and_after_cleanup_settle_like_the_sdk() {
    let fx = fixture();
    let settle = Duration::from_millis(fx["settleMs"].as_u64().unwrap());
    let cases = fx["cases"].as_array().unwrap().clone();
    assert!(cases.len() >= 32, "fixture has only {} cases", cases.len());
    let runs = cases
        .iter()
        .cloned()
        .map(|c| tokio::spawn(replay(c, settle)))
        .collect::<Vec<_>>();
    let mut failures = Vec::new();
    for (run, case) in runs.into_iter().zip(&cases) {
        let (name, got) = run.await.unwrap();
        if got != case["want"] {
            failures.push(format!("{name}\n  sdk:  {}\n  rust: {got}", case["want"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `cli_closed_stdin` many times at once, as the golden runs it among the
/// other cases: a CLI that closed its stdin has no reader left while other
/// CLIs are being spawned, so the second request still finds the transport
/// not ready, as in the SDK. A child forked by a concurrent spawn used to
/// hold the closing CLI's stdin read end until it exec'd, and then that
/// write went into the pipe (the golden failed so under load). A stress
/// test, run by hand (`--ignored`): with spawns one at a time it fails far
/// less often, but on a machine loaded several times over (and only then)
/// one copy in a few hundred still finds its pipe open with no process
/// holding the read end.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "stress test: a rarer race remains under heavy load"]
async fn a_closed_stdin_stays_closed_while_other_clis_spawn() {
    const COPIES: usize = 32;
    let fx = fixture();
    let settle = Duration::from_millis(fx["settleMs"].as_u64().unwrap());
    let case = fx["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "cli_closed_stdin")
        .unwrap()
        .clone();
    let runs = (0..COPIES)
        .map(|_| tokio::spawn(replay(case.clone(), settle)))
        .collect::<Vec<_>>();
    let mut failures = Vec::new();
    for run in runs {
        let (_, got) = run.await.unwrap();
        if got != case["want"] {
            failures.push(got.to_string());
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {COPIES} copies differ from the sdk's {}:\n{}",
        failures.len(),
        case["want"],
        failures.join("\n")
    );
}

/// A CLI that exits at once, before the host's first write or between
/// `initialize` and the prompt (I48). The SDK makes both writes in the tick
/// of the spawn, so it never finds the transport not ready there: the launch
/// goes through, and `initialize` and the stream end with the exit.
#[tokio::test(flavor = "multi_thread")]
async fn a_cli_that_exits_at_once_ends_the_query_with_its_exit() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let cli = tmp.path().join("cli");
    std::fs::write(&cli, "#!/bin/sh\nexit 4\n").unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let runs = (0..200)
        .map(|_| {
            let opts = Options {
                path_to_claude_code_executable: Some(cli.clone()),
                cwd: Some(tmp.path().to_path_buf()),
                env: Some([("PATH".to_owned(), "/usr/bin:/bin".to_owned())].into()),
                ..Default::default()
            };
            tokio::spawn(async move {
                let mut q = match Query::spawn_prompt("hi", opts).await {
                    Ok(q) => q,
                    Err(e) => return format!("spawn: {e}"),
                };
                let init = match q.handle().initialization_result().await {
                    Ok(_) => "initialized".to_owned(),
                    Err(e) => e.to_string(),
                };
                let stream = match q.next().await {
                    Some(Err(e)) => e.to_string(),
                    other => format!("{other:?}"),
                };
                format!("init: {init}; stream: {stream}")
            })
        })
        .collect::<Vec<_>>();
    let mut got = std::collections::BTreeMap::<String, usize>::new();
    for run in runs {
        *got.entry(run.await.unwrap()).or_default() += 1;
    }
    let exit = "Claude Code process exited with code 4";
    let want = [(format!("init: {exit}; stream: {exit}"), 200)].into();
    assert_eq!(got, want);
}
