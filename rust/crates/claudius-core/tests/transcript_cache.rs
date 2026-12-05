//! F03: transcript loads through the plan cache
//! ([`claudius_core::transcript_cache`]) answer what the `Value` pipeline
//! (`transcript::reference_session_messages`) answers over the file's bytes
//! as they are at the time of the call: the full list, every page walked
//! back with `before=`, and after the file changes under a cached plan.

mod common_transcript;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use claudius_agent::js;
use claudius_core::transcript;
use claudius_core::transcript_cache::{self, Page};
use serde_json::{Value, json};

/// The reference answer's items (`JSON.stringify` of the array, unbracketed).
fn reference(path: &Path, include_system: bool) -> String {
    let text = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
    let s = js::stringify(&Value::Array(transcript::reference_session_messages(
        &text,
        include_system,
    )));
    s[1..s.len() - 1].to_owned()
}

fn full(path: &Path, include_system: bool) -> String {
    let mut out = String::new();
    transcript_cache::write_all(path, include_system, &mut out).unwrap();
    out
}

fn uuids(items: &str) -> Vec<String> {
    serde_json::from_str::<Vec<Value>>(&format!("[{items}]"))
        .unwrap()
        .iter()
        .map(|m| m["uuid"].as_str().unwrap().to_owned())
        .collect()
}

/// The pages from the end back to the start, as the chat's "load older"
/// asks for them, joined in order.
fn walk(path: &Path, include_system: bool, limit: f64) -> String {
    let mut pages = Vec::new();
    let mut before: Option<String> = None;
    loop {
        let Page::Found { messages, has_more } =
            transcript_cache::page(path, include_system, before.as_deref(), limit).unwrap()
        else {
            panic!("before={before:?} not found");
        };
        let ids = uuids(&messages);
        assert!(ids.len() <= limit.ceil() as usize);
        if !messages.is_empty() {
            pages.push(messages);
        }
        if !has_more {
            break;
        }
        assert!(
            before.as_deref() != Some(ids[0].as_str()),
            "the walk moves back"
        );
        before = Some(ids[0].clone());
    }
    pages.reverse();
    pages.join(",")
}

/// Every way of reading `path` agrees with the reference.
fn check(path: &Path, limits: &[f64]) {
    for include_system in [true, false] {
        let want = reference(path, include_system);
        assert!(
            full(path, include_system) == want,
            "full, system={include_system}"
        );
        let values = transcript_cache::values(path, include_system).unwrap();
        let got = js::stringify(&Value::Array(values));
        assert!(
            got[1..got.len() - 1] == want,
            "values, system={include_system}"
        );
        for &limit in limits {
            assert!(
                walk(path, include_system, limit) == want,
                "pages of {limit}, system={include_system}"
            );
        }
    }
}

fn write_generated(dir: &Path, name: &str, shape: &common_transcript::Shape) -> PathBuf {
    let path = dir.join(name);
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    common_transcript::realistic(shape, &mut out).unwrap();
    drop(out);
    path
}

#[test]
fn pages_add_up_to_the_full_load_on_a_large_file() {
    // Big enough to be read and built on several threads (4 MB, 2 MB of
    // lines returned): one long chain, and one cut by compactions.
    let tmp = tempfile::tempdir().unwrap();
    let mut long = common_transcript::Shape::new(21, 6_000_000, 1);
    long.result_bytes = 1_500;
    let long = write_generated(tmp.path(), "long.jsonl", &long);
    let compacted = write_generated(
        tmp.path(),
        "compacted.jsonl",
        &common_transcript::Shape::new(22, 6_000_000, 5),
    );
    for path in [&long, &compacted] {
        check(path, &[50.0, 7.0, 2.5]);
        assert!(transcript_cache::is_cached(path));
        // Warm, again.
        check(path, &[50.0]);
    }
    assert!(full(&long, true).len() > 2_000_000);
}

#[test]
fn small_random_files_agree_through_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    for seed in 0..150u64 {
        let path = tmp.path().join(format!("{seed}.jsonl"));
        std::fs::write(&path, common_transcript::chaos(seed)).unwrap();
        // Cold, then warm.
        check(&path, &[1.0, 3.0]);
        check(&path, &[2.0]);
    }
}

fn line(v: Value) -> String {
    v.to_string() + "\n"
}

fn user(id: &str, parent: Value, text: &str) -> Value {
    json!({"type": "user", "uuid": id, "parentUuid": parent, "timestamp": "2026-01-01T00:00:00Z", "message": {"role": "user", "content": text}})
}

fn assistant(id: &str, parent: &str, text: &str) -> Value {
    json!({"type": "assistant", "uuid": id, "parentUuid": parent, "message": {"id": format!("m-{id}"), "content": [{"type": "text", "text": text}]}})
}

fn chain(prefix: &str, n: usize, start_parent: Option<&str>) -> String {
    let mut out = String::new();
    let mut parent = start_parent.map(str::to_owned);
    for i in 0..n {
        let id = format!("{prefix}{i:03}");
        let p = parent.as_deref().map_or(Value::Null, |p| json!(p));
        out.push_str(&line(if i % 2 == 0 {
            user(&id, p, &format!("{prefix} {i}"))
        } else {
            assistant(&id, parent.as_deref().unwrap(), &format!("{prefix} {i}"))
        }));
        parent = Some(id);
    }
    out
}

fn set_mtime(path: &Path, t: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

#[test]
fn a_changed_file_is_read_again() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("t.jsonl");
    let base = chain("a", 40, None);
    std::fs::write(&path, &base).unwrap();
    check(&path, &[7.0]);
    assert!(transcript_cache::is_cached(&path));
    assert_eq!(uuids(&full(&path, true)).len(), 40);

    // An append (the CLI writing the next turn).
    let mut more = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut more, chain("b", 6, Some("a039")).as_bytes()).unwrap();
    drop(more);
    check(&path, &[7.0]);
    assert_eq!(uuids(&full(&path, true)).len(), 46);

    // A truncation.
    std::fs::write(&path, chain("a", 10, None)).unwrap();
    check(&path, &[7.0]);
    assert_eq!(uuids(&full(&path, true)).len(), 10);

    // The same size, new content and a new mtime.
    let old = std::fs::read_to_string(&path).unwrap();
    let new = old.replace("a 9", "z 9");
    assert_eq!(old.len(), new.len());
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, &new).unwrap();
    set_mtime(&path, mtime + Duration::from_secs(5));
    check(&path, &[7.0]);
    assert!(full(&path, true).contains("z 9"));

    // The same size and the old mtime put back: the change time still moved.
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, new.replace("z 9", "y 9")).unwrap();
    set_mtime(&path, mtime);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
    check(&path, &[7.0]);
    assert!(full(&path, true).contains("y 9"));

    // Another file of the same size and mtime moved into its place.
    let other = tmp.path().join("other.jsonl");
    std::fs::write(&other, new.replace("z 9", "x 9")).unwrap();
    set_mtime(&other, mtime);
    std::fs::rename(&other, &path).unwrap();
    check(&path, &[7.0]);
    assert!(full(&path, true).contains("x 9"));

    // Gone: the read fails (the routes answer `[]`).
    std::fs::remove_file(&path).unwrap();
    assert!(transcript_cache::values(&path, true).is_err());
    assert!(transcript_cache::page(&path, true, None, 50.0).is_err());
}

#[test]
fn edge_shapes_page_like_they_load() {
    let tmp = tempfile::tempdir().unwrap();
    let u = |id: &str, parent: Value| user(id, parent, id);
    let side = |id: &str, parent: Value| json!({"type": "user", "uuid": id, "parentUuid": parent, "isSidechain": true, "agentId": "ag", "message": {"content": id}});
    let cases: Vec<(&str, String)> = vec![
        (
            "sidechains",
            [
                line(u("u1", Value::Null)),
                line(side("s1", Value::Null)),
                line(assistant("a1", "u1", "x")),
                line(side("s2", json!("s1"))),
                line(u("u2", json!("a1"))),
                line(json!({"type": "progress", "uuid": "p1", "parentUuid": "u2", "data": {"type": "hook_progress"}})),
                line(assistant("a2", "p1", "y")),
            ]
            .concat(),
        ),
        (
            "compact_boundaries",
            [
                chain("o", 6, None),
                line(json!({"type": "system", "subtype": "compact_boundary", "uuid": "b1", "parentUuid": null, "logicalParentUuid": "o005", "compactMetadata": {"preservedSegment": {"headUuid": "o004", "anchorUuid": "s1", "tailUuid": "o005"}}})),
                line(json!({"type": "user", "uuid": "s1", "parentUuid": "b1", "isCompactSummary": true, "isVisibleInTranscriptOnly": true, "message": {"content": "summary"}})),
                chain("n", 5, Some("o005")),
            ]
            .concat(),
        ),
        (
            "broken_lines",
            [
                line(u("u1", Value::Null)),
                "{\"type\":\"assistant\",\"uuid\":\"a1\",\"parentUuid\":\"u1\"\n".to_owned(),
                "not json at all\n".to_owned(),
                line(assistant("a2", "u1", "kept")),
                "{\"type\":\"user\",\"uuid\":\"u9\",\"parentUuid\":\"a2\",\"x\":1e400}\n".to_owned(),
                "{\"type\":\"user\",\"uuid\":\"torn".to_owned(),
            ]
            .concat(),
        ),
        (
            "bom",
            format!(
                "\u{feff}{}{}{}",
                line(u("u0", Value::Null)),
                line(u("u1", Value::Null)),
                line(assistant("a1", "u1", "after a BOM"))
            ),
        ),
        ("crlf", chain("c", 9, None).replace('\n', "\r\n")),
        (
            "fork",
            [
                chain("f", 4, None),
                chain("g", 4, Some("f001")),
                chain("h", 3, Some("f003")),
            ]
            .concat(),
        ),
        ("empty", String::new()),
    ];
    for (name, text) in cases {
        let path = tmp.path().join(format!("{name}.jsonl"));
        std::fs::write(&path, text).unwrap();
        check(&path, &[1.0, 2.0, 50.0]);
        check(&path, &[3.0]);
        let n = uuids(&full(&path, true)).len();
        assert!(name == "empty" || n > 0, "{name}");
    }
    // A `before` that isn't there, and a directory (an unreadable read).
    let path = tmp.path().join("fork.jsonl");
    assert_eq!(
        transcript_cache::page(&path, true, Some("nope"), 5.0).unwrap(),
        Page::BeforeNotFound
    );
    assert!(transcript_cache::values(tmp.path(), true).is_err());
}

#[test]
fn concurrent_cold_loads_share_one_read() {
    let tmp = tempfile::tempdir().unwrap();
    let path = write_generated(
        tmp.path(),
        "c.jsonl",
        &common_transcript::Shape::new(31, 1_500_000, 2),
    );
    let want = reference(&path, true);
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..8).map(|_| s.spawn(|| full(&path, true))).collect();
        for h in hs {
            assert!(h.join().unwrap() == want);
        }
    });
    assert!(transcript_cache::is_cached(&path));
}
