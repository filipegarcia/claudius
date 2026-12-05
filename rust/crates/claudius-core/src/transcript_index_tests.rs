//! Differential tests: the indexed pipeline against
//! `transcript::reference_session_messages` (the `Value` pipeline it
//! replaces), compared as `JSON.stringify` text.

use super::*;
use crate::transcript;

#[path = "../tests/common_transcript/mod.rs"]
mod synth;

fn stringify(v: Vec<Value>) -> String {
    js::stringify(&Value::Array(v))
}

/// Both pipelines over `bytes` (decoded as the file reader decodes them),
/// with and without system messages; `Err` names the first difference.
fn same(bytes: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(bytes);
    let plan = plan(bytes);
    for include_system in [true, false] {
        let want = stringify(transcript::reference_session_messages(
            &text,
            include_system,
        ));
        let from_bytes = stringify(messages(&plan, bytes, include_system));
        let from_text = stringify(messages_from_text(&text, include_system));
        if from_bytes != want || from_text != want {
            return Err(format!(
                "include_system={include_system}\n  reference: {want}\n  indexed:   {from_bytes}\n  from text: {from_text}"
            ));
        }
    }
    Ok(())
}

fn golden() -> Value {
    serde_json::from_str(include_str!(
        "../tests/fixtures/session_messages_golden.json"
    ))
    .unwrap()
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_goldens_transcripts_agree() {
    let fx = golden();
    let mut n = 0;
    for case in fx["cases"].as_array().unwrap() {
        same(case["transcript"].as_str().unwrap().as_bytes())
            .unwrap_or_else(|e| panic!("{}: {e}", case["name"]));
        n += 1;
    }
    for f in fx["files"].as_array().unwrap() {
        for key in ["hex", "targetHex"] {
            if let Some(hex) = f[key].as_str() {
                same(&unhex(hex)).unwrap_or_else(|e| panic!("{}: {e}", f["name"]));
                n += 1;
            }
        }
    }
    assert!(n >= 25, "{n}");
}

#[test]
fn random_transcripts_agree() {
    // Several thousand small transcripts of random structure: shared uuids,
    // cycles, forks, odd field types, duplicate keys, broken lines.
    let mut nonempty = 0;
    for seed in 0..2500u64 {
        let bytes = synth::chaos(seed);
        same(&bytes).unwrap_or_else(|e| {
            panic!(
                "seed {seed}: {e}\n--- transcript ---\n{}",
                String::from_utf8_lossy(&bytes)
            )
        });
        nonempty += usize::from(!plan(&bytes).items.is_empty());
    }
    // Most produce messages, so the chain logic is exercised.
    assert!(nonempty > 1200, "{nonempty}");
}

#[test]
fn realistic_transcripts_agree() {
    for (seed, segments) in [(1, 1), (2, 3), (3, 6)] {
        let mut shape = synth::Shape::new(seed, 1_000_000, segments);
        shape.result_bytes = 400;
        let mut bytes = Vec::new();
        synth::realistic(&shape, &mut bytes).unwrap();
        same(&bytes).unwrap_or_else(|e| panic!("seed {seed}: {}", &e[..e.len().min(2000)]));
        assert!(plan(&bytes).items.len() > 10, "seed {seed}");
    }
}

/// One line per JSON value, `\n`-joined.
fn jsonl(lines: &[Value]) -> String {
    lines
        .iter()
        .map(|l| l.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn edge_shapes_agree() {
    let u = |id: &str, parent: Value, extra: Value| {
        let mut m = json_obj(
            json!({"type": "user", "uuid": id, "parentUuid": parent, "timestamp": "t", "message": {"role": "user", "content": id}}),
        );
        if let Value::Object(e) = extra {
            m.extend(e);
        }
        Value::Object(m)
    };
    let a = |id: &str, parent: &str, msg: &str| json!({"type": "assistant", "uuid": id, "parentUuid": parent, "message": {"id": msg, "content": [{"type": "text", "text": id}]}});
    // A fork: two children of one parent; the later branch wins.
    let fork = jsonl(&[
        u("u1", Value::Null, json!({})),
        a("a1", "u1", "m1"),
        u("u2", json!("a1"), json!({})),
        a("a2", "u2", "m2"),
        u("u3", json!("a1"), json!({})),
        a("a3", "u3", "m3"),
    ]);
    // Sidechain entries and a team member are left out.
    let side = jsonl(&[
        u("u1", Value::Null, json!({})),
        u(
            "s1",
            Value::Null,
            json!({"isSidechain": true, "agentId": "x"}),
        ),
        a("a1", "u1", "m1"),
        u("t1", json!("a1"), json!({"teamName": "t"})),
    ]);
    // A compaction with a preserved segment, and one with preserved messages.
    let compact = jsonl(&[
        u("u1", Value::Null, json!({})),
        a("a1", "u1", "m1"),
        u("u2", json!("a1"), json!({})),
        json!({"type": "system", "subtype": "compact_boundary", "uuid": "b1", "parentUuid": null, "compactMetadata": {"preservedSegment": {"headUuid": "u2", "anchorUuid": "s1", "tailUuid": "u2"}}}),
        u("s1", json!("b1"), json!({"isCompactSummary": true})),
        a("a2", "s1", "m2"),
        json!({"type": "system", "subtype": "compact_boundary", "uuid": "b2", "parentUuid": null, "compactMetadata": {"preservedMessages": {"uuids": ["a2"], "anchorUuid": "s2"}}}),
        u("s2", json!("b2"), json!({"isCompactSummary": true})),
        a("a3", "s2", "m3"),
    ]);
    // Broken lines, a BOM, CRLF, blank and control-led lines.
    let messy = format!(
        "\u{feff}{}\r\n{{\"type\":\"user\",\"uuid\":\"x\"\n\n\x01  {}\r\nnot json\n{}",
        u("u0", Value::Null, json!({})),
        u("u1", Value::Null, json!({})),
        a("a1", "u1", "m1")
    );
    for (name, text) in [
        ("fork", fork),
        ("side", side),
        ("compact", compact),
        ("messy", messy),
    ] {
        same(text.as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

fn json_obj(v: Value) -> Obj {
    v.as_object().unwrap().clone()
}

use serde_json::json;

#[test]
fn a_plan_rebuilds_only_from_its_own_line() {
    let text = jsonl(&[
        json!({"type": "user", "uuid": "u1", "parentUuid": null, "message": {"content": "hi"}}),
        json!({"type": "assistant", "uuid": "a1", "parentUuid": "u1", "message": {"id": "m", "content": []}}),
    ]);
    let p = plan(text.as_bytes());
    assert_eq!(p.items.len(), 2);
    assert_eq!((p.uuid(0), p.uuid(1)), ("u1", "a1"));
    // Another line, or a line that no longer parses, is refused.
    let other = r#"{"type":"user","uuid":"zz","message":{"content":"hi"}}"#;
    assert!(p.message(0, other).is_none());
    assert!(p.message(0, "{\"type\":").is_none());
    assert!(p.message(0, "[1]").is_none());
    let first = text.lines().next().unwrap();
    assert_eq!(
        p.message(0, first).unwrap(),
        transcript::reference_session_messages(&text, true)[0]
    );
}

#[test]
fn lines_are_split_and_trimmed_like_the_sdk() {
    let src = b"\x01 a\n\n  \nb\r\n\x0b\x0cc";
    let got: Vec<&[u8]> = lines(src).map(|(s, e)| &src[s..e]).collect();
    assert_eq!(got, [&b"a"[..], b"b\r", b"c"]);
    assert_eq!(lines(b"").count(), 0);
    assert_eq!(lines(b"\n\n").count(), 0);
    assert_eq!(lines(b"x").collect::<Vec<_>>(), [(0, 1)]);
}

#[test]
fn a_record_stays_small() {
    // One per entry line: a 107 MB transcript has about 50 000.
    assert!(
        std::mem::size_of::<Rec>() <= 256,
        "{}",
        std::mem::size_of::<Rec>()
    );
}
