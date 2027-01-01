//! What a chat accepted survives a CLI that can't start or is replaced: its
//! messages (GF673, GF894), the output of `!` commands (GF690), and what an
//! existing chat saves (GF674). In each of these the TS loses it.
#![cfg(unix)]

#[path = "support/chat.rs"]
mod chat;

use std::sync::atomic::Ordering;

use chat::Chat;
use claudius_core::queue_db;
use claudius_core::session::{SessionOptions, TurnStatus};
use serde_json::{Value, json};

/// A CLI that exits before it has come up. The fake one sends its init at
/// once, the real one with a turn: not here.
fn dies_on_boot() -> Value {
    json!({"init": {"subtype": "booting"}, "control": {"initialize": {"$no_reply": true, "$emit": [{"$delay_ms": 300}, {"$exit": 3}]}}})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_that_cant_start_costs_no_message() {
    let c = Chat::new();
    c.enqueue(&["a", "b", "c"]);
    c.no_cli();
    c.open().await;
    assert_eq!(c.queued(), ["a", "b", "c"], "opening the chat");
    for text in ["1", "2", "3"] {
        let (status, body) = c.send(text).await;
        assert_eq!((status, &body["queued"]), (200, &json!(true)), "{body}");
    }
    // The restarts allowed in a row are used up: refused, so the box keeps it.
    assert_eq!(c.send("4").await.0, 503);
    assert_eq!(c.queued(), ["a", "b", "c", "1", "2", "3"]);

    c.cli(&json!({}));
    c.later.store(10 * 60_000, Ordering::SeqCst);
    assert_eq!(c.send("4").await.0, 200);
    c.until("seven turns", |c| c.read().len() >= 7 && c.is_idle())
        .await;
    assert_eq!(c.read(), ["a", "b", "c", "1", "2", "3", "4"]);
    assert_eq!(c.queued(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_without_a_cli_is_refused() {
    let c = Chat::new();
    c.no_cli();
    c.open().await;
    let (status, body) = c.send("hello").await;
    assert_eq!(status, 503, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("native binary not found"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_that_dies_on_boot_gives_its_messages_back() {
    let c = Chat::new();
    c.enqueue(&["b"]);
    c.cli(&dies_on_boot());
    c.open().await;
    c.until("the first CLI's end", Chat::is_dead).await;
    assert_eq!(c.queued(), ["b"], "the queue's head is back");
    assert_eq!(c.send("c").await.1["queued"], true);
    c.until("the second CLI's end", Chat::is_dead).await;
    assert_eq!(c.queued(), ["b", "c"]);
    c.cli(&json!({}));
    c.send("d").await;
    c.until("three turns", |c| c.read().len() >= 3 && c.is_idle())
        .await;
    assert_eq!(c.read(), ["b", "c", "d"]);
}

/// Sent straight to the CLI, so it never was a queue row.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_to_a_dying_cli_waits_in_the_queue() {
    let c = Chat::new();
    c.cli(&dies_on_boot());
    c.open().await;
    let (status, body) = c.send("hello").await;
    assert_eq!((status, &body["queued"]), (200, &json!(false)));
    c.until("the CLI's end", Chat::is_dead).await;
    assert_eq!(c.queued(), ["hello"]);
    let rows = queue_db::list_queue(&c.cwd(), &c.id);
    assert_eq!(rows[0].uuid, body["uuid"], "under its own id");
}

/// It had started, so the message may be what ends it: no loop.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_cli_died_of_isnt_sent_again_by_itself() {
    let c = Chat::new();
    let booting = json!({"init": {"subtype": "booting"}});
    c.cli(&booting);
    c.open().await;
    c.send("exit:3").await;
    c.until("the CLI's end", Chat::is_dead).await;
    assert_eq!(c.queued(), ["exit:3"]);
    c.mgr.remove(&c.id).await;
    c.open().await;
    let (_, body) = c.send("other").await;
    assert_eq!(body["queued"], false);
    // Its success may have sent the held one by now.
    c.until("its turn", |c| c.read().len() >= 2).await;
    assert_eq!(c.read()[..2], ["exit:3", "other"]);
}

/// The CLI had written the message to the transcript before it died.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_in_the_transcript_isnt_sent_again() {
    let c = Chat::new();
    c.cli(&dies_on_boot());
    c.open().await;
    let (_, body) = c.send("hello").await;
    let file = claudius_core::sessions_store::transcript_file(&c.id, None).unwrap();
    let mut text = std::fs::read_to_string(&file).unwrap();
    text += &format!(
        "{}\n",
        json!({"type": "user", "uuid": body["uuid"], "parentUuid": "u0",
        "sessionId": c.id, "message": {"role": "user", "content": "hello"}})
    );
    std::fs::write(&file, text).unwrap();
    c.until("the CLI's end", Chat::is_dead).await;
    assert_eq!(c.queued(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_folder_refuses_messages_until_its_back() {
    let c = Chat::new();
    let away = c.root().join("moved");
    std::fs::rename(c.cwd(), &away).unwrap();
    let s = c
        .mgr
        .create(SessionOptions {
            resume: Some(c.id.clone()),
            cwd: Some(c.root().join("proj").display().to_string()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(s.status(), TurnStatus::Idle);
    // More often than a CLI that keeps exiting would be restarted.
    for _ in 0..5 {
        let (status, body) = c.send("hello").await;
        assert_eq!(status, 503, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("doesn't exist"), "{error}");
    }
    // Nothing runs, so the chat can be moved.
    drop(c.mgr.hold(&c.id).await.expect("not busy"));
    std::fs::rename(&away, c.root().join("proj")).unwrap();
    c.open().await;
    assert_eq!(c.send("hello").await.0, 200);
    c.until("the turn", |c| c.read() == ["hello"]).await;
}

/// The same chat instance, still open, once the folder is back.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_message_starts_a_chat_whose_folder_is_back() {
    let c = Chat::new();
    let (proj, away) = (c.root().join("proj"), c.root().join("moved"));
    std::fs::rename(&proj, &away).unwrap();
    let opts = SessionOptions {
        resume: Some(c.id.clone()),
        cwd: Some(proj.display().to_string()),
        ..Default::default()
    };
    c.mgr.create(opts).await.unwrap();
    for _ in 0..4 {
        assert_eq!(c.send("no").await.0, 503);
    }
    std::fs::rename(&away, &proj).unwrap();
    assert_eq!(c.send("yes").await.0, 200);
    c.until("the turn", |c| c.read() == ["yes"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_existing_chat_is_saved_in_an_ephemeral_workspace() {
    let c = Chat::with(json!({"persistSession": false}));
    c.open().await;
    c.until("the CLI", |c| c.root().join("argv").exists()).await;
    assert!(!c.argv().contains("session-persistence"), "{}", c.argv());
    // A new one stays unsaved.
    let (_, new) = c.post("/api/sessions", json!({"cwd": c.cwd()})).await;
    c.until("its CLI", |c| {
        c.argv().contains(new["id"].as_str().unwrap())
    })
    .await;
    assert!(c.argv().contains("session-persistence"), "{}", c.argv());
}

#[tokio::test(flavor = "multi_thread")]
async fn bash_output_outlives_the_cli_until_a_message_carries_it() {
    let c = Chat::new();
    c.open().await;
    for (n, how) in ["cleanup", "crash", "account"].into_iter().enumerate() {
        let path = format!("/api/sessions/{}/bash", c.id);
        let (status, _) = c
            .post(&path, json!({"command": format!("echo {how}")}))
            .await;
        assert_eq!(status, 200);
        let has = |text: &String| text.contains(&format!("<bash-stdout>{how}"));
        // Twice: what wasn't sent yet has to survive every replacement.
        for _ in 0..2 {
            match how {
                "cleanup" => {
                    c.mgr.remove(&c.id).await;
                    c.open().await;
                }
                "crash" => {
                    c.until("a live CLI", |c| c.mgr.get(&c.id).unwrap().came_up_live())
                        .await;
                    let pid = std::fs::read_to_string(c.root().join("pid")).unwrap();
                    std::process::Command::new("kill")
                        .args(["-KILL", pid.trim()])
                        .status()
                        .unwrap();
                    c.until("its end", Chat::is_dead).await;
                    c.mgr.restart_if_dead(&c.id, false).await.ok().unwrap();
                }
                _ => c.mgr.restart_in_place(&c.id).await.unwrap(),
            }
            assert_eq!(
                c.shown().iter().filter(|t| has(t)).count(),
                1,
                "{how}: shown"
            );
        }
        c.send(&format!("why {how}?")).await;
        c.until("the turn", |c| c.read().len() == 2 * n + 1 && c.is_idle())
            .await;
        assert!(has(c.read().last().unwrap()), "{how}: {:?}", c.read());
        // Taken: a new process doesn't bring it back.
        c.mgr.remove(&c.id).await;
        c.open().await;
        c.send("and now?").await;
        c.until("the next turn", |c| {
            c.read().len() == 2 * n + 2 && c.is_idle()
        })
        .await;
        assert_eq!(c.read().last().unwrap(), "and now?", "{how}");
    }
}
