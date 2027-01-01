//! What a chat says about itself: whether Claude is at work (GF676, GF588),
//! where the chat lives (GF786) and which to-do is which (GF483). The TS has
//! each of these wrong.
#![cfg(unix)]

#[path = "support/chat.rs"]
mod chat;

use std::time::Duration;

use chat::Chat;
use claudius_core::session::{Subscription, TurnStatus};
use claudius_core::session_locks;
use serde_json::{Value, json};

fn tool(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null, "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
}

fn answer(id: &str, text: &str) -> Value {
    json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user",
        "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}})
}

fn ok_result(queued: u32) -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok",
        "queued_turn_count": queued})
}

fn drain(sub: &mut Subscription) -> Vec<Value> {
    std::iter::from_fn(|| sub.rx.try_recv().ok()).collect()
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

/// What the CLI really answers is a sentence, which no client reads.
#[tokio::test(flavor = "multi_thread")]
async fn todos_get_their_real_ids_at_once() {
    let c = Chat::new();
    let mut steps = vec![];
    for n in 1..=3 {
        let (id, text) = (
            format!("toolu_{n}"),
            format!("Task #{n} created successfully: t{n}"),
        );
        steps.push(tool(&id, "TaskCreate", json!({"subject": format!("t{n}")})));
        steps.push(answer(&id, &text));
    }
    for n in 1..=3 {
        let input = json!({"taskId": n.to_string(), "status": "completed"});
        steps.push(tool(&format!("done_{n}"), "TaskUpdate", input));
    }
    c.cli(&json!({"turns": [{"steps": steps}]}));
    c.open().await;
    let mut sub = c.mgr.get(&c.id).unwrap().subscribe(None, None);
    c.send("go").await;
    c.until("the turn", |c| c.read().len() == 1 && c.is_idle())
        .await;
    let events = drain(&mut sub);
    let is_update = |e: &Value| e["message"]["message"]["content"][0]["name"] == "TaskUpdate";
    let first = events.iter().position(is_update).unwrap();
    let snapshots = of_type(&events[..first], "session_snapshot");
    let todos = &snapshots.last().expect("a list before the updates")["todos"];
    let want = [1, 2, 3]
        .map(|n| json!({"id": n.to_string(), "content": format!("t{n}"), "status": "pending"}));
    assert_eq!(todos, &json!(want));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cd_leaves_the_chat_where_it_is() {
    let c = Chat::new();
    let (root, sub_folder) = (c.cwd(), format!("{}/src", c.cwd()));
    let init = json!({"type": "system", "subtype": "init", "cwd": sub_folder, "model": "fake-model",
        "slash_commands": [], "agents": [], "skills": []});
    c.cli(&json!({"turns": [{"steps": [init, {"$text": "hi"}]}]}));
    c.open().await;
    let session = c.mgr.get(&c.id).unwrap();
    let mut sub = session.subscribe(None, None);
    c.send("go").await;
    c.until("the turn", |c| c.read().len() == 1 && c.is_idle())
        .await;
    let events = drain(&mut sub);
    let inits: Vec<_> = events
        .iter()
        .filter(|e| e["message"]["subtype"] == "init")
        .map(|e| e["message"]["cwd"].clone())
        .collect();
    assert_eq!(inits, [json!(root), json!(root)]);
    let moved = of_type(&events, "cwd_changed");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["cwd"], json!(sub_folder), "the badge still knows");
    // After a reload.
    let events = drain(&mut session.subscribe(Some(1), None));
    let snapshot = of_type(&events, "session_snapshot")[0];
    assert_eq!(snapshot["init"]["cwd"], json!(root));
    let moved = of_type(&events, "cwd_changed");
    assert_eq!(moved.last().unwrap()["cwd"], json!(sub_folder));
}

#[tokio::test(flavor = "multi_thread")]
async fn records_from_disk_leave_the_chat_idle() {
    let c = Chat::new();
    c.open().await;
    let session = c.mgr.get(&c.id).unwrap();
    let mut open_tab = session.subscribe(None, None);
    drain(&mut open_tab);
    let file = claudius_core::sessions_store::transcript_file(&c.id, None).unwrap();
    let mut text = std::fs::read_to_string(&file).unwrap();
    text += &format!(
        "{}\n",
        json!({"type": "assistant", "uuid": "a0", "parentUuid": "u0",
        "sessionId": c.id, "cwd": c.cwd(), "timestamp": "2026-12-30T10:00:05.000Z",
        "message": {"role": "assistant", "content": [{"type": "text", "text": "old"}]}})
    );
    std::fs::write(&file, text).unwrap();
    session.resync();
    // The folder's watcher may have been first.
    let mut events = vec![];
    c.until_mut("the record and a status", || {
        events.extend(drain(&mut open_tab));
        let record = events.iter().position(|e| e["message"]["uuid"] == "a0");
        record.is_some_and(|at| !of_type(&events[at..], "turn_status").is_empty())
    })
    .await;
    assert_eq!(
        of_type(&events, "turn_status").last().unwrap()["status"],
        "idle"
    );
}

/// A loop's turn, say: nobody sent anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_the_cli_starts_counts_and_leaves_held_messages() {
    let c = Chat::new();
    let stopped = json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
    c.cli(&json!({"turns": [{"match": "go", "steps": [
        {"$text": "working"}, {"$serve": "interrupt"}, stopped,
        {"$wait_file": "loop"}, {"$text": "the loop"}, {"$wait_file": "end"}, ok_result(0),
        {"$wait_file": "again"}, {"$text": "the loop again"}, {"$wait_file": "end2"}]}]}));
    c.open().await;
    c.send("go").await;
    assert_eq!(c.send("held").await.1["queued"], true);
    assert_eq!(c.post(&c.path("interrupt"), json!({})).await.0, 200);
    c.until("the Stop", Chat::is_idle).await;

    c.touch("loop");
    let session = c.mgr.get(&c.id).unwrap();
    c.until("the loop's turn", |_| {
        session.status() == TurnStatus::Running
    })
    .await;
    assert_eq!(c.delete().await, 409);
    c.touch("end");
    c.until("its end", Chat::is_idle).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(c.queued(), ["held"]);

    c.touch("again");
    c.until("the next turn", |_| session.status() == TurnStatus::Running)
        .await;
    assert_eq!(c.send("mine").await.1["queued"], true);
    c.touch("end2");
    // Sent after the Stop: it goes next, and its turn ends the hold.
    c.until("both", |c| c.read().len() == 3 && c.is_idle())
        .await;
    assert_eq!(c.read(), ["go", "mine", "held"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queue_waits_for_a_message_sent_ahead_of_it() {
    let c = Chat::new();
    c.cli(&json!({"turns": [
        {"match": "go", "steps": [{"$text": "one"}, {"$wait_file": "end"}], "result": ok_result(1)},
        {"match": "B", "steps": [{"$text": "two"}, {"$wait_file": "end2"}], "result": ok_result(0)},
    ]}));
    c.open().await;
    c.send("go").await;
    c.send("A").await;
    let (_, b) = c.send("B").await;
    let now = format!("queue/{}/send-now", b["uuid"].as_str().unwrap());
    assert_eq!(c.post(&c.path(&now), json!({})).await.0, 200);
    c.touch("end");
    let session = c.mgr.get(&c.id).unwrap();
    c.until("B's turn", |c| {
        c.read().len() == 2 && session.status() == TurnStatus::Running
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(c.queued(), ["A"]);
    c.touch("end2");
    c.until("A's turn", |c| c.read().len() == 3 && c.is_idle())
        .await;
    // B carries the reminder that it came in mid-turn.
    let read = c.read();
    assert!(read[1].ends_with("B"), "{read:?}");
    assert_eq!(read[2], "A");
}

/// GF542, GF543: a failed turn keeps the queue, and the next message starts a
/// turn, whose success sends it.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_keeps_the_queue_for_the_next_message() {
    for failed in [
        json!({"type": "result", "subtype": "error_max_turns", "is_error": true}),
        json!({"type": "result", "subtype": "success", "is_error": true, "result": "limit"}),
    ] {
        let c = Chat::new();
        c.cli(&json!({"turns": [
            {"match": "go", "steps": [{"$text": "working"}, {"$wait_file": "end"}, failed], "result": false},
        ]}));
        c.open().await;
        c.send("go").await;
        for text in ["B", "C"] {
            assert_eq!(c.send(text).await.1["queued"], true);
        }
        c.touch("end");
        c.until("the failure", Chat::is_idle).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(c.queued(), ["B", "C"]);
        assert_eq!(c.read(), ["go"]);
        assert_eq!(c.send("D").await.1["queued"], false);
        c.until("the rest", |c| c.read().len() == 4 && c.is_idle())
            .await;
        assert_eq!(c.read(), ["go", "D", "B", "C"]);
    }
}

/// Queued after the Stop, so the Stop isn't about it.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_queued_after_a_stop_goes_when_the_turn_ends() {
    let c = Chat::new();
    let stopped = json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
    c.cli(&json!({"turns": [{"match": "go", "steps": [
        {"$text": "working"}, {"$serve": "interrupt"}, {"$wait_file": "end"}, stopped],
        "result": false}]}));
    c.open().await;
    c.send("go").await;
    c.until("the turn", |c| c.read().len() == 1).await;
    assert_eq!(c.post(&c.path("interrupt"), json!({})).await.0, 200);
    assert_eq!(c.send("after").await.1["queued"], true);
    c.touch("end");
    c.until("its turn", |c| c.read().len() == 2 && c.is_idle())
        .await;
    assert_eq!(c.read(), ["go", "after"]);
}

/// GF430: a move to another account, a recovery and a Stop of the whole chat
/// each leave no tab on a session that is gone.
#[tokio::test(flavor = "multi_thread")]
async fn tabs_leave_a_chat_that_was_replaced() {
    async fn ends(tab: &mut Subscription) -> Vec<Value> {
        let mut events = vec![];
        let all = async {
            while let Some(e) = tab.recv().await {
                events.push(e);
            }
        };
        let all = tokio::time::timeout(Duration::from_secs(20), all);
        all.await.expect("the stream ends");
        events
    }
    let c = Chat::new();
    c.open().await;
    let tab = |c: &Chat| c.mgr.get(&c.id).unwrap().subscribe(None, None);
    let mut old = tab(&c);
    c.mgr.restart_in_place(&c.id).await.unwrap();
    ends(&mut old).await;
    let mut old = tab(&c);
    c.mgr
        .recover_in_place(&c.id, "u0", "again", &[])
        .await
        .unwrap();
    ends(&mut old).await;
    // The tab that connects again gets the reply.
    let mut new = tab(&c);
    c.until("the reply", |c| c.read() == ["again"] && c.is_idle())
        .await;
    assert!(
        drain(&mut new)
            .iter()
            .any(|e| { e["message"]["message"]["content"][0]["text"] == "echo:again" })
    );
    // One whose new process doesn't come up says why.
    // Another Claudius has the chat (process 1 always runs).
    let lock = format!("{}/{}.json", session_locks::session_locks_dir(), c.id);
    let host = session_locks::self_identity().host;
    let theirs = json!({"pid": 1, "pidStartedAt": null, "host": host, "takenAt": 1});
    std::fs::write(&lock, theirs.to_string()).unwrap();
    let failed = c.mgr.restart_in_place(&c.id).await;
    std::fs::remove_file(&lock).unwrap();
    assert!(failed.is_err());
    let events = ends(&mut new).await;
    let error = of_type(&events, "error")[0]["message"].as_str().unwrap();
    assert!(
        error.starts_with("The chat couldn't be started again: "),
        "{error}"
    );
    c.open().await;
    let mut deleted = tab(&c);
    assert_eq!(c.delete().await, 200);
    ends(&mut deleted).await;
}

/// GF441: they end with the chat's process.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_with_background_agents_stays() {
    let c = Chat::new();
    let agent = json!({"type": "system", "subtype": "task_started", "task_id": "t1",
        "tool_use_id": "toolu_1", "task_type": "local_agent", "is_backgrounded": true});
    c.cli(&json!({"turns": [{"steps": [agent, {"$text": "started"}]}]}));
    c.open().await;
    c.send("go").await;
    c.until("the turn", |c| c.read().len() == 1 && c.is_idle())
        .await;
    let session = c.mgr.get(&c.id).unwrap();
    assert!(session.has_live_background_agents());
    let (status, body) = c.post(&c.path("account"), json!({})).await;
    assert_eq!(status, 409, "{body}");
    assert!(body["error"].as_str().unwrap().contains("still working"));
    let (status, body) = c.post(&c.path("restart"), json!({})).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(c.delete().await, 409);
    assert!(c.mgr.hold(&c.id).await.is_err());
    assert!(std::sync::Arc::ptr_eq(&session, &c.mgr.get(&c.id).unwrap()));
}

/// GF683: "Restart" gives the chat a new process and keeps the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_gives_the_chat_a_new_process() {
    let c = Chat::new();
    let gone = "/api/sessions/99999999-9999-4999-8999-999999999999/restart";
    assert_eq!(c.post(gone, json!({})).await.0, 404);
    c.open().await;
    let before = c.mgr.get(&c.id).unwrap();
    let (status, body) = c.post(&c.path("restart"), json!({})).await;
    assert_eq!((status, body), (200, json!({"ok": true})));
    let after = c.mgr.get(&c.id).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&before, &after));
    c.send("again").await;
    c.until("the turn", |c| c.read().len() == 1 && c.is_idle())
        .await;
}

/// GF589, GF1035: a terminal on the same transcript has loops of its own.
/// GF691: a wake-up ends with the process that armed it.
#[tokio::test(flavor = "multi_thread")]
async fn a_loop_belongs_to_the_process_that_armed_it() {
    let c = Chat::new();
    let wake = |id: &str, prompt: &str| {
        tool(
            id,
            "ScheduleWakeup",
            json!({"delaySeconds": 3600, "prompt": prompt}),
        )
    };
    c.cli(&json!({"turns": [
        {"match": "go", "steps": [wake("toolu_ours", "/loop ours")]},
        {"match": "stop", "steps": [tool("toolu_stop", "ScheduleWakeup", json!({"stop": true}))]},
    ]}));
    c.open().await;
    c.send("go").await;
    c.until("the turn", |c| c.read().len() == 1 && c.is_idle())
        .await;
    let session = c.mgr.get(&c.id).unwrap();
    let file = claudius_core::sessions_store::transcript_file(&c.id, None).unwrap();
    let write = |records: Vec<Value>| {
        let mut text = std::fs::read_to_string(&file).unwrap();
        let mut parent = text
            .lines()
            .last()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["uuid"].clone());
        for (n, mut r) in records.into_iter().enumerate() {
            let uuid = json!(format!("t{n}-{}", text.len()));
            r["uuid"] = uuid.clone();
            r["parentUuid"] = parent.replace(uuid).unwrap();
            r["sessionId"] = json!(c.id);
            r["cwd"] = json!(c.cwd());
            let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            r["timestamp"] = json!(at);
            text += &format!("{r}\n");
        }
        std::fs::write(&file, text).unwrap();
        session.resync();
    };
    let armed = || session.has_armed_loops(claudius_core::now_ms());
    let shown = |id: &str| {
        let loops = session.scheduled_loops();
        let l = loops.iter().find(|l| l.id == id);
        l.map(|l| (l.cancelled, l.inherited))
    };
    write(vec![
        wake("toolu_term", "/loop term"),
        tool(
            "toolu_cron",
            "CronCreate",
            json!({"cron": "0 9 * * *", "prompt": "x"}),
        ),
        answer("toolu_cron", "Scheduled recurring job abc (At 09:00)."),
    ]);
    c.until("the terminal's loops", |_| shown("abc").is_some())
        .await;
    assert_eq!(shown("toolu_ours"), Some((false, false)));
    assert_eq!(shown("toolu_term"), Some((false, true)));
    assert_eq!(shown("abc"), Some((false, true)));
    write(vec![tool(
        "toolu_ts",
        "ScheduleWakeup",
        json!({"stop": true}),
    )]);
    c.until("the terminal's stop", |_| {
        shown("toolu_term") != Some((false, true))
    })
    .await;
    assert_eq!(shown("toolu_ours"), Some((false, false)));
    assert!(armed());
    c.send("stop").await;
    c.until("the stop", |c| c.read().len() == 2 && c.is_idle())
        .await;
    assert!(!armed(), "the terminal's cron needs no process of ours");

    // In the transcript our wake-up looks the same.
    write(vec![wake("toolu_last", "/loop watch the build")]);
    c.mgr.restart_in_place(&c.id).await.unwrap();
    let s = c.mgr.get(&c.id).unwrap();
    let loops = s.scheduled_loops();
    assert!(
        loops.iter().all(|l| l.cancelled || l.id == "abc"),
        "{loops:?}"
    );
    let events = s.buffer_snapshot();
    assert_eq!(of_type(&events, "loop_wakeups_cancelled").len(), 1);
    let notice = events
        .iter()
        .find(|e| e["message"]["uuid"] == "loop-stopped-toolu_last");
    let text = notice.unwrap()["message"]["content"].as_str().unwrap();
    assert!(text.ends_with("send: /loop watch the build"), "{text}");
}

/// GF1075: a real CLI sends its `init` with the first turn only.
#[tokio::test(flavor = "multi_thread")]
async fn a_tab_knows_the_commands_before_the_first_turn() {
    let c = Chat::new();
    let commands = json!([{"name": "deploy", "description": "", "argumentHint": ""}]);
    c.cli(&json!({"init": false, "initialize": {"commands": commands}}));
    c.open().await;
    let session = c.mgr.get(&c.id).unwrap();
    let is_list = |e: &&Value| e["message"]["subtype"] == "commands_changed";
    let (mut early, mut got) = (session.subscribe(None, None), vec![]);
    c.until_mut("the commands", || {
        got.extend(drain(&mut early));
        got.iter().any(|e| is_list(&e))
    })
    .await;
    let list = got.iter().find(is_list).unwrap();
    assert_eq!(list["message"]["commands"], commands);
    let late = drain(&mut session.subscribe(Some(1), None));
    assert_eq!(late.iter().filter(is_list).count(), 1);
    // One the CLI sends itself is newer.
    let changed = json!([{"name": "deploy"}, {"name": "new"}]);
    let of_cli = json!({"type": "system", "subtype": "commands_changed", "commands": changed});
    session.broadcast(json!({"type": "sdk", "message": of_cli}));
    let late = drain(&mut session.subscribe(None, None));
    let last = late.iter().rfind(is_list).unwrap();
    assert_eq!(last["message"]["commands"], changed);
}
