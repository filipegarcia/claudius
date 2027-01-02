//! A chat that is also open in a terminal (GF1033, GF1034).
#![cfg(unix)]

#[path = "support/chat.rs"]
mod chat;

use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chat::Chat;
use claudius_core::session::{Session, Subscription};
use serde_json::{Value, json};

fn live(c: &Chat) -> Arc<Session> {
    c.mgr.get(&c.id).unwrap()
}

/// Whether `a` is still the chat's process.
fn same(c: &Chat, a: &Arc<Session>) -> bool {
    Arc::ptr_eq(a, &live(c))
}

fn write(c: &Chat, by: Option<&str>, records: &[Value]) {
    let file = claudius_core::sessions_store::transcript_file(&c.id, None).unwrap();
    let mut text = std::fs::read_to_string(&file).unwrap();
    for r in records {
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        let mut r = r.clone();
        r["uuid"] = json!(uuid::Uuid::new_v4().to_string());
        let boundary = r["subtype"] == "compact_boundary";
        r["parentUuid"] = if boundary {
            Value::Null
        } else {
            last["uuid"].clone()
        };
        r["sessionId"] = json!(c.id);
        r["cwd"] = json!(c.cwd());
        if let Some(by) = by {
            r["entrypoint"] = json!(by);
        }
        let now = chrono::Utc::now();
        r["timestamp"] = json!(now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        text += &format!("{r}\n");
    }
    std::fs::write(&file, text).unwrap();
}

fn turn() -> [Value; 2] {
    let reply = json!([{"type": "text", "text": "there"}]);
    [
        json!({"type": "user", "message": {"role": "user", "content": "from there"}}),
        json!({"type": "assistant", "message": {"role": "assistant", "content": reply}}),
    ]
}

/// A terminal that has the chat open.
struct Terminal(Child);

impl Terminal {
    fn open(c: &Chat) -> Terminal {
        let t = Terminal(Command::new("sleep").arg("120").spawn().unwrap());
        register(c, t.0.id(), claudius_core::now_ms());
        t
    }

    fn close(mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
        std::mem::forget(self);
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn register(c: &Chat, pid: u32, started_at: i64) {
    let dir = claudius_core::paths::home_dir().join(".claude/sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let record = json!({"pid": pid, "sessionId": c.id, "cwd": c.cwd(), "startedAt": started_at,
        "entrypoint": "cli"});
    std::fs::write(dir.join(format!("{pid}.json")), record.to_string()).unwrap();
}

fn events(sub: &mut Subscription) -> Vec<Value> {
    std::iter::from_fn(|| sub.try_recv().ok()).collect()
}

fn said(c: &Chat, what: &str) -> usize {
    let all = live(c).buffer_snapshot();
    let text = |e: &&Value| {
        let m = &e["message"];
        m["subtype"] == "informational" && m["content"].as_str().unwrap().contains(what)
    };
    all.iter().filter(text).count()
}

async fn sent(c: &Chat, n: usize) {
    c.until("the turn", |c| c.read().len() == n && c.is_idle())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_elsewhere_restarts_the_cli_once() {
    let c = Chat::new();
    c.open().await;
    let first = live(&c);
    c.send("one").await;
    sent(&c, 1).await;
    // What our own CLI writes, and doesn't always show first.
    write(&c, Some("sdk-ts"), &turn());
    c.send("two").await;
    sent(&c, 2).await;
    assert!(same(&c, &first));

    let compact = [
        json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted"}),
        json!({"type": "user", "isCompactSummary": true, "message": {"role": "user", "content": "Before: x"}}),
    ];
    for (n, (by, records)) in [
        (Some("cli"), turn().to_vec()),
        (None, turn().to_vec()),
        (Some("claude-vscode"), compact.to_vec()),
    ]
    .into_iter()
    .enumerate()
    {
        let before = live(&c);
        write(&c, by, &records);
        let (_, answer) = c.send("go on").await;
        assert_eq!(answer["queued"], json!(false));
        let next = live(&c);
        assert!(!Arc::ptr_eq(&before, &next), "{by:?}");
        sent(&c, 3 + 2 * n).await;
        // Its reply is there, so it has written its own argv.
        assert!(c.argv().contains("--resume"));
        c.send("and on").await;
        sent(&c, 4 + 2 * n).await;
        assert!(same(&c, &next), "{by:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_waits_until_the_terminal_closes() {
    let c = Chat::new();
    c.open().await;
    let first = live(&c);
    let terminal = Terminal::open(&c);
    // Nothing happened there yet.
    c.send("one").await;
    sent(&c, 1).await;
    write(&c, Some("cli"), &turn());
    for text in ["two", "three"] {
        let (status, answer) = c.send(text).await;
        assert_eq!((status, &answer["queued"]), (200, &json!(true)));
    }
    assert_eq!(c.queued(), ["two", "three"]);
    assert_eq!(said(&c, "in a terminal, where it is still open"), 1);
    assert!(same(&c, &first));
    assert_eq!(c.read(), ["one"]);
    terminal.close();
    sent(&c, 3).await;
    assert_eq!(c.read(), ["one", "two", "three"]);
    assert!(!same(&c, &first));
}

/// A crash leaves the record, and the pid may be another program's by now.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_left_behind_holds_nothing() {
    let c = Chat::new();
    c.open().await;
    let other = Terminal::open(&c);
    register(&c, other.0.id(), claudius_core::now_ms() - 3_600_000);
    write(&c, Some("cli"), &turn());
    let (_, answer) = c.send("one").await;
    assert_eq!(answer["queued"], json!(false));
    sent(&c, 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn send_now_goes_on_here() {
    let c = Chat::new();
    c.open().await;
    let first = live(&c);
    let _terminal = Terminal::open(&c);
    write(&c, Some("cli"), &turn());
    c.send("one").await;
    assert_eq!(c.queued(), ["one"]);
    let (status, _) = c.post(&c.path("queue/send-all"), json!({})).await;
    assert_eq!(status, 200);
    sent(&c, 1).await;
    assert!(!same(&c, &first));
    assert!(c.queued().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_loop_is_never_ended() {
    let c = Chat::new();
    let wake = json!({"type": "assistant", "parent_tool_use_id": null, "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": "toolu_1", "name": "ScheduleWakeup",
            "input": {"delaySeconds": 3600, "prompt": "/loop x"}}]}});
    c.cli(&json!({"turns": [{"match": "loop", "steps": [wake]}]}));
    c.open().await;
    let first = live(&c);
    c.send("loop").await;
    sent(&c, 1).await;
    write(&c, Some("cli"), &turn());
    let (_, answer) = c.send("two").await;
    assert_eq!(answer["queued"], json!(true));
    assert_eq!(said(&c, "would end the loop or agent"), 1);
    assert!(first.has_armed_loops(claudius_core::now_ms()));
    c.post(&c.path("queue/send-all"), json!({})).await;
    sent(&c, 2).await;
    assert!(same(&c, &first));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_notice_follows_the_terminal() {
    let c = Chat::new();
    c.open().await;
    let session = live(&c);
    // Our own CLI is registered too.
    let file = c.root().join("pid");
    c.until("the CLI", |_| file.exists()).await;
    let pid = std::fs::read_to_string(file).unwrap();
    register(&c, pid.trim().parse().unwrap(), claudius_core::now_ms());
    let mut tab = session.subscribe(None, None);
    let mut seen = vec![];
    let mut next = async |tab: &mut Subscription, n: usize| {
        let since = Instant::now();
        while seen.len() < n && since.elapsed() < Duration::from_millis(6_500) {
            let new = events(tab);
            seen.extend(new.into_iter().filter(|e| e["type"] == "open_elsewhere"));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        seen.clone()
    };
    assert_eq!(next(&mut tab, 1).await, [] as [Value; 0]);
    let terminal = Terminal::open(&c);
    let there = json!({"type": "open_elsewhere",
        "info": {"pid": terminal.0.id(), "name": null, "entrypoint": "cli"}});
    assert_eq!(next(&mut tab, 1).await, std::slice::from_ref(&there));
    let late = events(&mut session.subscribe(None, None));
    assert!(late.contains(&there));
    terminal.close();
    let gone = json!({"type": "open_elsewhere", "info": null});
    assert_eq!(next(&mut tab, 2).await, [there, gone]);
}
