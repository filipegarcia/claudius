//! Differential tests: the indexed pipeline against
//! `transcript::reference_session_messages` (the `Value` pipeline it
//! replaces), compared as `JSON.stringify` text.

use super::*;
use crate::transcript;

#[path = "../tests/common_transcript/mod.rs"]
pub(crate) mod synth;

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
fn random_chain_ends_agree() {
    let (mut late, mut nonempty) = (0, 0);
    for seed in 0..3000u64 {
        let bytes = synth::chain_ends(seed);
        same(&bytes).unwrap_or_else(|e| {
            panic!(
                "seed {seed}: {e}\n--- transcript ---\n{}",
                String::from_utf8_lossy(&bytes)
            )
        });
        nonempty += usize::from(!plan(&bytes).items.is_empty());
        // The chain doesn't end at the last main-chain end of the file.
        let recs = plan_parsed(&bytes, None).2.recs;
        let last = recs.iter().rposition(|r| r.is_main() && r.is_turn());
        let (n, _, leaf) = resolve_chain(&recs);
        late += usize::from(leaf.map(|l| n.slots[l].rec) != last);
    }
    assert!(nonempty > 2800, "{nonempty}");
    assert!(late > 300, "{late}");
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

/// One JSONL line from `(key, value)` pairs in the order given (keys may
/// repeat: the later value wins, the first place stays).
fn raw_line(pairs: &[(&str, Value)]) -> String {
    let body: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("{}:{v}", json!(k)))
        .collect();
    format!("{{{}}}", body.join(","))
}

/// `pairs` in a random order.
fn shuffled<T>(rng: &mut synth::Rng, mut pairs: Vec<T>) -> Vec<T> {
    for i in (1..pairs.len()).rev() {
        pairs.swap(i, rng.below(i + 1));
    }
    pairs
}

/// A small random transcript in the shapes SDK 0.3.327 reads differently:
/// voice-call talk lines (each way `ep` rewrites one or leaves it), queued
/// commands and absorbed removals sharing a few source and delivery ids,
/// compactions with queued commands on their anchor, preserved uuids that
/// aren't strings, denial kinds on tool results, `voice-call` meta origins.
fn chaos_327(seed: u64) -> Vec<u8> {
    let mut rng = synth::Rng::new(seed);
    let n = rng.range(2, 40);
    let stamps = [
        "2026-01-01T00:00:01Z",
        "2026-01-01T00:00:02Z",
        "2026-01-01T00:00:03Z",
    ];
    let voice = json!({"kind": "voice-call", "callId": "c"});
    let mut seen: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    for i in 0..n {
        let id = if !seen.is_empty() && rng.chance(0.1) {
            rng.pick(&seen).clone()
        } else {
            format!("e{i}")
        };
        let pick_id = |rng: &mut synth::Rng| -> Value {
            match rng.below(8) {
                0 => json!(null),
                1 => json!("missing"),
                _ if seen.is_empty() => json!(null),
                _ => json!(rng.pick(&seen)),
            }
        };
        let parent = if rng.chance(0.6) {
            seen.last().map_or(json!(null), |p| json!(p))
        } else {
            pick_id(&mut rng)
        };
        let mut head = vec![("uuid", json!(id)), ("timestamp", json!(rng.pick(&stamps)))];
        if !rng.chance(0.1) {
            head.insert(1, ("parentUuid", parent));
        }
        if rng.chance(0.05) {
            head.push(("isSidechain", json!(true)));
        }
        let src = |rng: &mut synth::Rng| json!(rng.pick(&["s1", "s2", ""]));
        let line = match rng.below(10) {
            0..=2 => {
                // A voice-call talk line.
                let mut p = head;
                p.push(("type", json!("system")));
                let subtype = if rng.chance(0.9) {
                    "voice_call_talk"
                } else {
                    "voice_call"
                };
                p.push(("subtype", json!(subtype)));
                match rng.below(10) {
                    0 => p.push(("content", json!(["arr"]))),
                    1 => p.push(("content", json!(3))),
                    2 => {}
                    _ => p.push(("content", json!(format!("said {i}")))),
                }
                match rng.below(8) {
                    0 => p.push(("origin", json!({"kind": "human"}))),
                    1 => p.push(("origin", json!([voice.clone()]))),
                    2 => {}
                    _ => p.push(("origin", voice.clone())),
                }
                for (k, v) in [
                    ("level", json!("info")),
                    ("msgV", json!(1)),
                    ("isMeta", json!(true)),
                ] {
                    if rng.chance(0.3) {
                        p.push((k, v));
                    }
                }
                match rng.below(4) {
                    0 => p.push(("blocks", json!([{"type": "text", "text": "b"}]))),
                    1 => p.push(("blocks", json!({"type": "text"}))),
                    _ => {}
                }
                if rng.chance(0.1) {
                    p.push(("message", json!({"role": "system", "content": "old"})));
                }
                let mut cmd = Vec::new();
                for (k, v) in [
                    ("source_uuid", src(&mut rng)),
                    ("delivery_id", json!(rng.pick(&["d1", "d2", ""]))),
                    ("isMeta", json!(true)),
                    ("type", json!("x")),
                    ("prompt", json!("y")),
                    ("origin", json!("z")),
                    ("commandMode", json!("prompt")),
                    ("forwardedIntent", json!({"lineage": "x"})),
                ] {
                    if rng.chance(0.3) {
                        cmd.push((k, v));
                    }
                }
                let cmd: Value = Value::Object(
                    shuffled(&mut rng, cmd)
                        .into_iter()
                        .map(|(k, v)| (k.to_owned(), v))
                        .collect(),
                );
                match rng.below(9) {
                    0..=2 => {}
                    3 => p.push(("fold", json!(null))),
                    4 => p.push(("fold", json!({}))),
                    5 => p.push(("fold", json!({"command": []}))),
                    6 => p.push((
                        "fold",
                        json!({"command": cmd, "teamName": "t", "uuid": "from-fold"}),
                    )),
                    7 => p.push(("fold", json!([{"command": cmd}]))),
                    _ => p.push(("fold", json!({"command": cmd}))),
                }
                let mut p = shuffled(&mut rng, p);
                if rng.chance(0.05) {
                    p.push(("subtype", json!("other")));
                }
                raw_line(&p)
            }
            3 => {
                let mut a = vec![
                    ("type", json!("queued_command")),
                    ("prompt", json!(format!("said {i}"))),
                ];
                if rng.chance(0.6) {
                    a.push(("source_uuid", src(&mut rng)));
                }
                if rng.chance(0.3) {
                    a.push(("delivery_id", json!(rng.pick(&["d1", "d2"]))));
                }
                if rng.chance(0.3) {
                    a.push(("isMeta", json!(true)));
                }
                if rng.chance(0.4) {
                    a.push(("origin", voice.clone()));
                }
                let a = raw_line(&shuffled(&mut rng, a));
                let mut p = head;
                p.push(("type", json!("attachment")));
                p.push(("attachment", serde_json::from_str(&a).unwrap()));
                raw_line(&shuffled(&mut rng, p))
            }
            4 => {
                let mut p = vec![
                    ("type", json!("queue-operation")),
                    ("operation", json!("remove")),
                    ("reason", json!("absorbed_mid_turn")),
                ];
                if rng.chance(0.7) {
                    p.push(("commandUuid", src(&mut rng)));
                }
                if rng.chance(0.4) {
                    p.push(("deliveryId", json!(rng.pick(&["d1", "d2", ""]))));
                }
                raw_line(&p)
            }
            5 => {
                let meta = if rng.chance(0.5) {
                    json!({"preservedSegment": {"headUuid": pick_id(&mut rng), "anchorUuid": pick_id(&mut rng), "tailUuid": pick_id(&mut rng)}})
                } else {
                    let mut uuids: Vec<Value> =
                        (0..rng.range(1, 3)).map(|_| pick_id(&mut rng)).collect();
                    if rng.chance(0.3) {
                        uuids.insert(
                            rng.below(uuids.len() + 1),
                            json!(*rng.pick(&[json!(5), json!(null), json!(["x"])])),
                        );
                    }
                    json!({"preservedMessages": {"uuids": uuids, "anchorUuid": pick_id(&mut rng)}})
                };
                // Now and then no anchor or tail at all (`undefined`).
                let mut meta = meta;
                for k in ["anchorUuid", "tailUuid"] {
                    if rng.chance(0.25)
                        && let Some(Value::Object(inner)) =
                            meta.as_object_mut().and_then(|m| m.values_mut().next())
                    {
                        inner.shift_remove(k);
                    }
                }
                let mut p = head;
                p.push(("type", json!("system")));
                p.push(("subtype", json!("compact_boundary")));
                p.push(("compactMetadata", meta));
                raw_line(&p)
            }
            6 => {
                // A tool result with a denial kind.
                let tool = json!(rng.pick(&["toolu_1", "toolu_2"]));
                let result = json!({"type": "tool_result", "tool_use_id": tool, "is_error": true, "content": "no"});
                let content = match rng.below(6) {
                    0 => json!([result, result]),
                    1 => json!([{"type": "tool_result", "tool_use_id": 5}]),
                    2 => json!("text"),
                    3 => json!([{"type": "text", "text": "t"}, result, null]),
                    _ => json!([result]),
                };
                let mut p = head;
                p.push(("type", json!("user")));
                p.push(("message", json!({"role": "user", "content": content})));
                let kinds = [
                    "user-rejected",
                    "permission-rule",
                    "automode-blocked",
                    "automode-unavailable",
                    "automode-parsing-error",
                    "interrupted",
                    "cancelled",
                    "other",
                ];
                p.push(("toolDenialKind", json!(rng.pick(&kinds))));
                if rng.chance(0.2) {
                    p.push(("toolDenialUnanswered", json!("stream-closed")));
                }
                raw_line(&p)
            }
            7 => {
                let mut p = head;
                p.push(("type", json!("user")));
                p.push((
                    "message",
                    json!({"role": "user", "content": format!("prompt {i}")}),
                ));
                if rng.chance(0.5) {
                    p.push(("isMeta", json!(true)));
                    p.push((
                        "origin",
                        if rng.chance(0.7) {
                            voice.clone()
                        } else {
                            json!({"kind": "human"})
                        },
                    ));
                }
                if rng.chance(0.2) {
                    p.push(("isCompactSummary", json!(true)));
                }
                raw_line(&p)
            }
            _ => {
                let content = if rng.chance(0.3) {
                    json!([{"type": "tool_use", "id": rng.pick(&["toolu_1", "toolu_2"]), "name": "Bash", "input": {}}])
                } else {
                    json!([{"type": "text", "text": "ok"}])
                };
                let mut p = head;
                p.push(("type", json!("assistant")));
                p.push(("message", json!({"id": format!("m{}", rng.below(3)), "role": "assistant", "content": content})));
                raw_line(&p)
            }
        };
        if line.contains("\"uuid\":") && !seen.contains(&id) {
            seen.push(id);
        }
        lines.push(line);
    }
    let mut out = lines.join("\n").into_bytes();
    out.push(b'\n');
    out
}

#[test]
fn random_327_transcripts_agree() {
    let (mut nonempty, mut voice, mut queued, mut meta) = (0, 0, 0, 0);
    for seed in 0..2000u64 {
        let bytes = chaos_327(seed);
        same(&bytes).unwrap_or_else(|e| {
            panic!(
                "seed {seed}: {e}\n--- transcript ---\n{}",
                String::from_utf8_lossy(&bytes)
            )
        });
        let text = String::from_utf8_lossy(&bytes);
        let out = transcript::reference_session_messages(&text, false);
        nonempty += usize::from(!out.is_empty());
        voice += usize::from(out.iter().any(|m| m["origin"]["kind"] == "voice-call"));
        queued += usize::from(out.iter().any(|m| m["isQueuedCommand"] == true));
        meta += usize::from(out.iter().any(|m| m.get("tool_result_meta").is_some()));
    }
    // Most produce messages; many show a rewritten voice-call line, a
    // delivered queued command and a `tool_result_meta`.
    assert!(nonempty > 1700, "{nonempty}");
    assert!(voice > 600, "{voice}");
    assert!(queued > 400, "{queued}");
    assert!(meta > 400, "{meta}");
}

// ---- lines only V8 reads (GF152) ----

fn nested(n: usize) -> String {
    format!("{}1{}", "[".repeat(n), "]".repeat(n))
}

/// JSON values serde_json's own parse refuses and `JSON.parse` reads.
fn odd_values() -> Vec<(&'static str, String)> {
    vec![
        ("half an emoji", r#""x \ud83d y""#.into()),
        ("200 levels", nested(200)),
        ("1e400", "1e400".into()),
        ("100,000 levels", nested(100_000)),
    ]
}

/// The SDK gives `a b c d` for each of these; dropping `b` gave `c d`.
#[test]
fn an_odd_row_keeps_the_history_above_it() {
    for (name, odd) in odd_values() {
        let text = [
            r#"{"type":"user","uuid":"a","parentUuid":null,"message":{"role":"user","content":"1"}}"#.to_owned(),
            format!(r#"{{"type":"assistant","uuid":"b","parentUuid":"a","message":{{"id":"m","role":"assistant","content":[{{"type":"text","text":"x \ud83d y"}},{{"type":"tool_use","id":"t","name":"T","input":{{"v":{odd}}}}}]}}}}"#),
            r#"{"type":"user","uuid":"c","parentUuid":"b","message":{"role":"user","content":"2"}}"#.to_owned(),
            r#"{"type":"assistant","uuid":"d","parentUuid":"c","message":{"id":"n","role":"assistant","content":[]}}"#.to_owned(),
        ]
        .join("\n");
        for got in [
            messages_from_text(&text, false),
            transcript::reference_session_messages(&text, false),
            crate::compacted_history::messages_from_text(&text, false).unwrap(),
        ] {
            let ids: Vec<&str> = got.iter().map(|m| m["uuid"].as_str().unwrap()).collect();
            assert_eq!(ids, ["a", "b", "c", "d"], "{name}");
            let content = &got[1]["message"]["content"];
            assert_eq!(content[0]["text"], "x \u{fffd} y", "{name}");
            let want = js::read(&format!("[[[[[{odd}]]]]]")).unwrap().value;
            assert_eq!(
                content[1]["input"]["v"], want[0][0][0][0][0],
                "{name}: the value itself"
            );
        }
    }
}

/// `bytes` with `"odd": <value>` put first in every object line.
fn with_field(bytes: &[u8], value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        let object = line.starts_with(b"{") && line.len() > 2;
        // Only lines serde_json reads: the rest are dropped or odd already.
        if object && serde_json::from_slice::<Value>(line).is_ok() {
            out.extend_from_slice(format!("{{\"odd\":{value},").as_bytes());
            out.extend_from_slice(&line[1..]);
        } else {
            out.extend_from_slice(line);
        }
        out.push(b'\n');
    }
    out
}

/// The fallback fills every field the strict parse does (`madeBy`,
/// `rowSource` and `wakeupText` among them, which decide the branch): with
/// an odd value in every row, the same rows come back as with a plain one,
/// from both readers and through full history.
#[test]
fn odd_rows_read_like_plain_ones() {
    type Read = fn(&str) -> Vec<Value>;
    let readers: [Read; 3] = [
        |t| messages_from_text(t, true),
        |t| transcript::reference_session_messages(t, true),
        |t| crate::compacted_history::messages_from_text(t, true).unwrap_or_default(),
    ];
    let odd: Vec<_> = odd_values().into_iter().take(3).collect();
    let (mut nonempty, mut fields) = (0, [0; 3]);
    for seed in 0..900u64 {
        let bytes = match seed % 3 {
            0 => synth::chain_ends(seed),
            1 => synth::chaos(seed),
            _ => chaos_327(seed),
        };
        let (name, odd) = &odd[seed as usize / 3 % 3];
        let plain = String::from_utf8(with_field(&bytes, "0")).unwrap_or_default();
        let odd = String::from_utf8(with_field(&bytes, odd)).unwrap_or_default();
        for (n, key) in ["madeBy", "rowSource", "wakeupText"].iter().enumerate() {
            fields[n] += usize::from(plain.contains(&format!("\"{key}\"")));
        }
        for (n, read) in readers.iter().enumerate() {
            let (want, got) = (stringify(read(&plain)), stringify(read(&odd)));
            assert_eq!(got, want, "{name}, seed {seed}, reader {n}\n{plain}");
            nonempty += usize::from(want != "[]");
        }
    }
    assert!(nonempty > 1500, "{nonempty}");
    assert!(fields.iter().all(|n| *n > 20), "{fields:?}");
}

/// Lines that say something to a chat's start, or nearly do, for a session
/// `s-1` whose rows are `u0`, `u1` and so on.
fn telling_lines(rng: &mut synth::Rng) -> Vec<Vec<u8>> {
    let u = format!("u{}", rng.below(12));
    let p = format!("u{}", rng.below(14));
    let n = rng.below(100);
    let from = format!(r#""forkedFrom":{{"sessionId":"src","messageUuid":"m{n}"}}"#);
    let cost = |id: &str| {
        format!(
            r#"{{"type":"cost-state","sessionId":"{id}","totalCostUSD":{n},"totalAPIDuration":1,"modelUsage":{{}}}}"#
        )
    };
    let lines = [
        format!(r#"{{"type":"permission-mode","permissionMode":"plan{n}","sessionId":"s-1"}}"#),
        format!(
            r#"{{"type":"user","uuid":"{u}","parentUuid":"{p}","permissionMode":"m{n}","timestamp":"2026-01-01T00:00:{:02}Z","message":{{"content":"hi"}}}}"#,
            n % 60
        ),
        format!(r#"{{"type":"user","uuid":"{u}","permission\u004dode":"escaped"}}"#),
        format!(r#"{{"type":"user","permissionMode":"first","permissionMode":"last{n}"}}"#),
        r#"{"type":"user","isSidechain":true,"permissionMode":"side"}"#.into(),
        format!(r#"{{"type":"user","isSidechain":1,"permissionMode":"one{n}"}}"#),
        r#"{"type":"assistant","permissionMode":"assistant"}"#.into(),
        r#"{"type":"user","permissionMode":5}"#.into(),
        r#"{"type":"user","message":{"permissionMode":"inner"}}"#.into(),
        "\u{1}{\"type\":\"permission-mode\",\"permissionMode\":\"control\"}".into(),
        "\u{feff}{\"type\":\"permission-mode\",\"permissionMode\":\"marked\"}".into(),
        format!(" \t{{\"type\":\"permission-mode\",\"permissionMode\":\"indented{n}\"}}\r"),
        cost("s-1"),
        cost("other"),
        cost("s-1").replace("\"totalAPIDuration\":1,", ""),
        cost("s-1").replace("cost-state", "cost\\u002dstate"),
        format!(
            r#"{{"type":"assistant","uuid":"{u}","parentUuid":"{p}",{from},"message":{{"content":[]}}}}"#
        ),
        format!(r#"{{"type":"title",{from}}}"#),
        format!(r#"{{"type":"x","uuid":"{u}","forkedFrom":null}}"#),
        format!(r#"{{"type":"x","uuid":"{u}","forkedFrom":{{"sessionId":5}}}}"#),
        format!(r#"{{"type":"file","uuid":"{u}","parentUuid":"{p}"}}"#),
        format!(r#"{{"type":"user","uu\u0069d":"{u}","parentUuid":null}}"#),
        format!(r#"{{"type":"user","uuid":"{u}","parentUuid":"{p}","isSidechain":true}}"#),
        format!(r#"{{"type":"user","uuid":"{u}","parentUuid":"gone","isCompactSummary":true}}"#),
        format!(r#"{{"type":"user","uuid":"{u}","parentUuid":"gone","isCompactSummary":1}}"#),
        format!(
            r#"{{"type":"user","uuid":"{u}","parentUuid":"gone","message":{{"content":"x"}}}}"#
        ),
        format!("\u{2}{{\"type\":\"user\",\"uuid\":\"{u}\",\"parentUuid\":\"gone\"}}"),
        r#"{"type":"user","permissionMode":"torn"#.into(),
        "[1]".into(),
        String::new(),
    ];
    lines.into_iter().map(String::into_bytes).collect()
}

/// The facts of `bytes` as the readers the TS has for each answer them.
fn facts_agree(dir: &std::path::Path, bytes: &[u8]) -> (Facts, usize) {
    let file = dir.join("s-1.jsonl");
    std::fs::write(&file, bytes).unwrap();
    let (planned, facts, _) = plan_parsed(bytes, Some("s-1"));
    let facts = facts.unwrap();
    let text = String::from_utf8_lossy(bytes);
    assert_eq!(facts.mode, crate::session_manager::mode_in(&file), "{text}");
    let lines = crate::jsonl_lines::JsonlLines::new(bytes);
    assert_eq!(
        facts.cost,
        crate::sdk_cost_state::last_in(lines, "s-1"),
        "{text}"
    );
    let forked = crate::fork_lineage::read_forked_from_by_uuid(&file, dir);
    assert_eq!(*facts.forked, forked, "{text}");
    let cut = !planned.items.is_empty()
        && crate::session_manager::transcript_has_missing_parent(
            file.to_str().unwrap(),
            planned.uuid(0),
            Some(dir),
        );
    assert_eq!(facts.cut_above, cut, "{text}");
    (facts, planned.items.len())
}

#[test]
fn one_pass_answers_like_each_reader_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let mut rng = synth::Rng::new(9);
    let mut seen = [0; 4];
    for seed in 0..1500u64 {
        let mut lines: Vec<Vec<u8>> = match seed % 3 {
            0 => synth::chaos(seed),
            1 => synth::chain_ends(seed),
            _ => chaos_327(seed),
        }
        .split(|&b| b == b'\n')
        .map(<[u8]>::to_vec)
        .collect();
        for _ in 0..rng.below(8) {
            let more = telling_lines(&mut rng);
            let at = rng.below(lines.len() + 1);
            lines.insert(at, rng.pick(&more).clone());
        }
        let (facts, _) = facts_agree(tmp.path(), &lines.join(&b'\n'));
        seen[0] += usize::from(facts.mode.is_some());
        seen[1] += usize::from(facts.cost.is_some());
        seen[2] += usize::from(!facts.forked.is_empty());
        seen[3] += usize::from(facts.cut_above);
    }
    assert!(seen.iter().all(|&n| n > 40), "{seen:?}");
    // Read on several threads.
    let mut shape = synth::Shape::new(4, PARALLEL_BYTES + 500_000, 3);
    shape.result_bytes = 400;
    let mut bytes = Vec::new();
    synth::realistic(&shape, &mut bytes).unwrap();
    for _ in 0..40 {
        for line in telling_lines(&mut rng) {
            let from = rng.below(bytes.len() - 10_000);
            let at = from + newline(&bytes[from..]).unwrap();
            let line = [b"\n", &line[..]].concat();
            bytes.splice(at..at, line);
        }
    }
    let (facts, items) = facts_agree(tmp.path(), &bytes);
    assert!(facts.mode.is_some(), "mode");
    assert!(facts.cost.is_some(), "cost");
    assert!(items > 0, "{items}");
}

/// `JsonlLines` fails on a line V8 can't hold, and with it each reader.
#[test]
fn a_line_past_the_string_limit_leaves_no_facts() {
    let mode = r#"{"type":"permission-mode","permissionMode":"plan"}"#;
    let long = format!(r#"{{"type":"title","text":"{}"}}"#, "\u{20ac}".repeat(100));
    let units = js_string::len16(&long);
    let text = format!("{mode}\n{long}\n");
    let facts = |max_units| {
        let want = Want {
            id: "s-1",
            max_units,
        };
        plan_within(text.as_bytes(), Some(want)).1.unwrap()
    };
    assert!(facts(units).mode.is_some());
    assert!(facts(units - 1).mode.is_none());
}
