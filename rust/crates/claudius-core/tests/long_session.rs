//! GP03: a chat that goes on for a long time, on the fake CLI: what it keeps
//! and what a turn costs must not grow with the turns before. Counted in
//! bytes allocated, in the whole process, so the load of the machine doesn't
//! matter.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use claudius_core::paths;
use claudius_core::session::{RuntimeOptions, SendOptions, Session, SessionOptions, Subscription};
use claudius_core::session_manager::SessionManager;
use claudius_core::session_tasks_db::session_task;
use serde_json::{Value, json};

/// Counts the bytes in use and all that were ever asked for.
struct Counting;
static LIVE: AtomicU64 = AtomicU64::new(0);
static EVER: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call goes to `System` as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as u64, Relaxed);
        EVER.fetch_add(l.size() as u64, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as u64, Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        LIVE.fetch_add(n as u64, Relaxed);
        LIVE.fetch_sub(l.size() as u64, Relaxed);
        EVER.fetch_add(n.saturating_sub(l.size()) as u64, Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A subagent's messages in one turn, and the text of each.
const MESSAGES: usize = 8;
const TEXT: usize = 2_000;

fn call(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "assistant", "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": id, "name": name, "input": input}]}})
}

fn result(id: &str) -> Value {
    json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": id, "content": "x".repeat(500)}]}})
}

/// Turn `n`: tools, the to-do list, a loop's next wake-up, a reply in pieces
/// and a subagent with its conversation.
fn turn(n: usize) -> Value {
    let id = |what: &str| format!("toolu_{what}_{n}");
    let (agent, task) = (id("agent"), format!("task-{n}"));
    let mut steps = vec![
        call(
            &id("read"),
            "Read",
            json!({"file_path": format!("/f{}", n % 40)}),
        ),
        result(&id("read")),
        call(&id("bash"), "Bash", json!({"command": "ls"})),
        result(&id("bash")),
        call(
            &id("todo"),
            "TodoWrite",
            json!({"todos": [{"content": "a", "status": "pending"}]}),
        ),
        result(&id("todo")),
        call(
            &id("loop"),
            "ScheduleWakeup",
            json!({"delaySeconds": 60, "prompt": "go on"}),
        ),
        result(&id("loop")),
        call(&agent, "Agent", json!({"prompt": "look"})),
        json!({"type": "system", "subtype": "task_started", "task_id": task,
            "tool_use_id": agent, "description": "look"}),
    ];
    for i in 0..MESSAGES {
        steps.push(json!({"type": "assistant", "parent_tool_use_id": agent, "message":
            {"role": "assistant", "content": [{"type": "text", "text": format!("{i} {}", "y".repeat(TEXT))}]}}));
    }
    steps.extend([
        json!({"type": "system", "subtype": "task_progress", "task_id": task, "summary": "s"}),
        json!({"type": "system", "subtype": "task_updated", "task_id": task,
            "patch": {"status": "completed"}}),
        json!({"type": "system", "subtype": "task_notification", "task_id": task,
            "tool_use_id": agent, "status": "completed", "summary": "done"}),
        result(&agent),
        json!({"type": "stream_event", "event": {"type": "message_start"}}),
        json!({"type": "stream_event", "event": {"type": "content_block_delta"}}),
        json!({"type": "stream_event", "event": {"type": "message_stop"}}),
        json!({"$text": format!("turn {n}")}),
    ]);
    json!({"steps": steps, "result": format!("turn {n}")})
}

/// What an earlier run of a chat said.
fn transcript(rows: usize) -> String {
    let row = |i: usize| {
        let parent = i.checked_sub(1).map(|p| format!("row{p}"));
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        let content = json!([{"type": "text", "text": format!("{i} {}", "z".repeat(1_000))}]);
        let line = json!({"type": role, "uuid": format!("row{i}"), "parentUuid": parent,
            "timestamp": "2036-01-01T00:00:00.000Z",
            "message": {"role": role, "content": content}});
        format!("{line}\n")
    };
    (0..rows).map(row).collect()
}

async fn until(sub: &mut Subscription, pred: impl Fn(&Value) -> bool) {
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(60), sub.recv()).await;
        if pred(&ev.expect("no event in time").expect("the stream ended")) {
            return;
        }
    }
}

async fn turns(s: &Arc<Session>, sub: &mut Subscription, n: usize) {
    for _ in 0..n {
        s.send_input("go", &[], SendOptions::default());
        until(sub, |e| {
            e["type"] == "sdk" && e["message"]["type"] == "result"
        })
        .await;
        until(sub, |e| e["type"] == "turn_status" && e["status"] == "idle").await;
    }
}

/// The bytes in use once what runs on the side has ended.
async fn settled() -> u64 {
    let mut least = u64::MAX;
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        least = least.min(LIVE.load(Relaxed));
    }
    least
}

fn manager(dir: &Path, turns: impl Iterator<Item = usize>) -> Arc<SessionManager> {
    let script = dir.join("script.json");
    let turns: Vec<Value> = turns.map(turn).collect();
    std::fs::write(&script, json!({"turns": turns}).to_string()).unwrap();
    let env = HashMap::from([
        ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
        ("FAKE_CLAUDE_SCRIPT".into(), script.display().to_string()),
    ]);
    let mgr = Arc::new(SessionManager::default());
    *mgr.runtime.lock().unwrap() = RuntimeOptions {
        claude_bin: Some(test_bins::fake_claude()),
        env_override: Some(env),
    };
    mgr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_chat_stays_the_size_of_a_short_one() {
    const PART: usize = 130;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for d in ["home", "config", "work"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    assert!(paths::set_home_override(root.join("home")));
    assert!(paths::set_config_dir_override(root.join("config")));
    let cwd = root.join("work").display().to_string();
    let options = || SessionOptions {
        cwd: Some(cwd.clone()),
        ..Default::default()
    };
    let mgr = manager(&root, 0..4 * PART);

    // One chat that came and went, so that what the process keeps once is there.
    let warm = mgr.create(options()).await.unwrap();
    let mut sub = warm.subscribe(None, None);
    turns(&warm, &mut sub, 5).await;
    let id = warm.id.clone();
    drop((sub, warm));
    mgr.remove(&id).await;
    let before = settled().await;

    let s = mgr.create(options()).await.unwrap();
    let mut sub = s.subscribe(None, None);
    let mut parts = vec![];
    for part in 0..4 {
        let from = EVER.load(Relaxed);
        turns(&s, &mut sub, PART).await;
        let cost = (EVER.load(Relaxed) - from) / PART as u64;
        let held = settled().await.saturating_sub(before);
        eprintln!("part {part}: {cost} bytes a turn, {held} held");
        parts.push((cost, held));
    }

    // The first part fills what has a limit.
    let grown = parts[3].1.saturating_sub(parts[0].1) / (3 * PART) as u64;
    assert!(grown < 2_500, "a turn leaves {grown} bytes behind");
    let (early, late) = (parts[1].0, parts[3].0);
    assert!(
        late < early + early / 10,
        "a turn costs {late} bytes, {early} before"
    );

    // The conversations are all there.
    for n in [0, 2 * PART, 4 * PART - 1] {
        let t = session_task(&cwd, &s.id, &format!("task-{n}")).unwrap();
        assert_eq!(
            (t.status.as_str(), t.inner_messages.len()),
            ("completed", MESSAGES)
        );
    }

    // Tabs that come and go leave nothing.
    let held = settled().await;
    for i in 0..40 {
        let mut tab = s.subscribe(Some(20), Some(format!("tab{i}")));
        until(&mut tab, |e| {
            e["type"] == "queue:updated" || e["type"] == "task_snapshot"
        })
        .await;
    }
    assert_eq!(s.subscriber_count(), 1);
    let left = settled().await.saturating_sub(held);
    eprintln!("40 tabs left {left}");
    assert!(left < 200_000, "40 tabs left {left} bytes");

    // Nor do chats that end, several at once, one of them opened again with
    // what it said.
    let id = s.id.clone();
    drop((sub, s));
    mgr.remove(&id).await;
    let first = settled().await.saturating_sub(before);
    let chat = root
        .join("config/projects")
        .join(paths::sdk_project_dir_name(&cwd));
    std::fs::create_dir_all(&chat).unwrap();
    std::fs::write(chat.join(format!("{id}.jsonl")), transcript(600)).unwrap();
    let mut left = vec![];
    for _ in 0..3 {
        for _ in 0..3 {
            let mut open = vec![];
            for resume in [Some(id.clone()), None, None] {
                let old = resume.is_some();
                let s = mgr
                    .create(SessionOptions {
                        resume,
                        ..options()
                    })
                    .await
                    .unwrap();
                let mut sub = s.subscribe(None, None);
                if old {
                    until(&mut sub, |e| e["message"]["uuid"] == "row599").await;
                }
                turns(&s, &mut sub, 1).await;
                open.push((s, sub));
            }
            for (s, sub) in open {
                let id = s.id.clone();
                drop((s, sub));
                mgr.remove(&id).await;
            }
        }
        left.push(settled().await.saturating_sub(before));
    }
    eprintln!("closed: {first} held, then {left:?}");
    assert!(first < 500_000, "{first}");
    // Each thread keeps what its regexes need, so it grows a little until
    // every thread has run them. What a chat said is 600 KB.
    let grown = left[2].saturating_sub(left[0]) / 18;
    assert!(
        grown < 50_000,
        "a closed chat leaves {grown} bytes: {left:?}"
    );
}
