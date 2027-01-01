//! A restored tab's messages come from the server in this process as they
//! are (GP28), and every page shares one server (GP25). One test: one world
//! per process.

// The fake CLI and its process control are Unix only.
#![cfg(unix)]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use claudius_app::chat::read_transcript;
use claudius_core::paths;
use claudius_server::ROUTERS_BUILT;
use claudius_transport::{CookieJar, Request};
use serde_json::{Value, json};
use world::world;

fn entry(id: &str, n: usize, parent: Option<usize>, text: &str) -> Value {
    let role = if n.is_multiple_of(2) {
        "user"
    } else {
        "assistant"
    };
    let content = match role {
        "user" => json!(text),
        _ => json!([{ "type": "text", "text": text }, { "type": "tool_use", "id": format!("t{n}"),
            "name": "Read", "input": { "offset": 1.5, "limit": 20, "big": 1e21, "text": "\u{e9} \u{1f600}" } }]),
    };
    let uuid = |n: usize| format!("00000000-0000-4000-8000-{n:012}");
    json!({
        "type": role, "uuid": uuid(n), "parentUuid": parent.map(uuid), "sessionId": id,
        "timestamp": format!("2026-12-06T10:{:02}:00.000Z", n % 60), "cwd": "/w",
        "message": { "id": format!("m{n}"), "type": "message", "role": role, "content": content,
            "usage": { "input_tokens": 1, "output_tokens": 2 } },
    })
}

fn write(dir: &str, id: &str, lines: &[Value]) {
    let dir = paths::sdk_projects_dir().join(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
}

#[test]
fn a_restored_chat_is_handed_over_as_the_route_answers_it() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let rt = w.backend.handle();

    let built = ROUTERS_BUILT.load(Ordering::Relaxed);
    let jars = [(); 24].map(|()| Arc::new(CookieJar::new()));
    let begun = Instant::now();
    let pages = jars.clone().map(|jar| w.backend.transport(jar));
    eprintln!("24 pages: {:?}", begun.elapsed());
    let built = ROUTERS_BUILT.load(Ordering::Relaxed) - built;
    eprintln!("routers built for them: {built}");
    let ws = &w.workspaces[0].id;
    let choose = Request::post(format!("/api/workspaces/{ws}/select")).json("{}");
    rt.block_on(pages[0].fetch(choose)).unwrap();
    assert!(
        jars[0].header().is_some(),
        "the first page has its workspace's cookie"
    );
    assert!(jars[1].header().is_none(), "the second has none of it");
    assert_eq!(built, 0);

    let id = |n: u32| format!("a28a0000-0000-4000-8000-{n:012}");
    let chat = |id: &str, n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| entry(id, i, i.checked_sub(1), &format!("text {i} ").repeat(200)))
            .collect()
    };
    write("-w", &id(1), &chat(&id(1), 2000));
    let mut compacted = chat(&id(2), 6);
    compacted.push(json!({
        "type": "system", "subtype": "compact_boundary", "parentUuid": null,
        "logicalParentUuid": "00000000-0000-4000-8000-000000000005", "sessionId": id(2),
        "uuid": "00000000-0000-4000-8000-000000000006", "content": "Conversation compacted",
        "timestamp": "2026-12-06T10:10:00.000Z",
        "compactMetadata": { "trigger": "auto", "preTokens": 1000, "postTokens": 10 },
    }));
    compacted.push(entry(&id(2), 8, Some(6), "after"));
    write("-w", &id(2), &compacted);
    let mut forked = chat(&id(3), 4);
    for line in &mut forked {
        line["forkedFrom"] = json!({ "sessionId": id(1), "messageUuid": line["uuid"] });
    }
    write("-w", &id(3), &forked);
    let mut moved = chat(&id(4), 4);
    moved.push(json!({ "type": "relocated", "relocatedCwd": "/new", "sessionId": id(4) }));
    write("-new", &id(4), &moved);
    // A line nobody can read, and no chat at all.
    write("-w", &id(5), &[entry(&id(5), 0, None, "one"), Value::Null]);

    for n in 1..=6 {
        let id = id(n);
        let route = async {
            let url = format!("/api/sessions/transcript/{id}");
            let res = pages[1].fetch(Request::get(url)).await.unwrap();
            res.read_json().unwrap()["messages"].take()
        };
        let begun = Instant::now();
        let by_route = rt.block_on(route);
        let route_time = begun.elapsed();
        let begun = Instant::now();
        let direct = rt.block_on(read_transcript(&pages[2], &id));
        eprintln!(
            "chat {n}: {route_time:?} by the route, {:?} read",
            begun.elapsed()
        );
        let by_route = by_route.as_array().unwrap();
        assert_eq!(&direct, by_route, "chat {n}");
        assert_eq!(direct.is_empty(), n == 6, "chat {n}");
    }
    let handed = rt.block_on(pages[2].transcript(&id(1)));
    assert_eq!(handed.map(|m| m.len()), Some(2000), "not through JSON");
}
