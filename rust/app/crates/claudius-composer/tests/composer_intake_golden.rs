//! Replays `tests/fixtures/composer_intake_golden.json`, recorded from the
//! real TS by `rust/scripts/composer-intake-golden.mjs`, through the ports in
//! `claudius_composer::intake` (U07c: images, dropped files, large pastes).

use claudius_agent::js::trim;
use claudius_composer::intake::*;
use claudius_composer::rules::{bullets_to_markdown, strip_invisible_unicode};
use serde_json::{Value, json};

fn fixture() -> Value {
    let text = include_str!("fixtures/composer_intake_golden.json");
    serde_json::from_str(text).expect("fixture parses")
}

/// The recorder's argument encoding: `$repeat`.
fn dec(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(dec).collect()),
        Value::Object(o) if o.len() == 1 && o.contains_key("$repeat") => {
            let r = &o["$repeat"];
            let s = r[0].as_str().unwrap();
            json!(s.repeat(r[1].as_u64().unwrap() as usize))
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), dec(x))).collect()),
        _ => v.clone(),
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("a string: {v}"))
}

fn opt_s(v: &Value) -> Option<&str> {
    (!v.is_null()).then(|| s(v))
}

fn n(v: &Value) -> usize {
    v.as_u64().unwrap_or_else(|| panic!("an offset: {v}")) as usize
}

fn opt_n(v: &Value) -> Option<usize> {
    (!v.is_null()).then(|| n(v))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| s(x).to_owned())
        .collect()
}

fn ranges(v: &Value) -> Vec<PasteRange> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| PasteRange {
            start: n(&r["start"]),
            end: n(&r["end"]),
        })
        .collect()
}

fn enc_ranges(r: &[PasteRange]) -> Value {
    Value::Array(
        r.iter()
            .map(|r| json!({"start": r.start, "end": r.end}))
            .collect(),
    )
}

/// Runs every case of `section` through `f` and compares with the TS.
fn replay(f: &Value, section: &str, run: impl Fn(&[Value]) -> Value) {
    let cases = f[section]
        .as_array()
        .unwrap_or_else(|| panic!("section {section}"));
    assert!(!cases.is_empty(), "{section} has cases");
    for (i, c) in cases.iter().enumerate() {
        let args = dec(&c["args"]);
        let got = run(args.as_array().unwrap());
        assert_eq!(got, c["out"], "{section}[{i}] args {}", c["args"]);
    }
}

#[test]
fn constants_match_the_ts() {
    let f = fixture();
    let c = &f["constants"];
    assert_eq!(c["MAX_IMAGE_BYTES"].as_u64(), Some(MAX_IMAGE_BYTES));
    assert_eq!(
        c["LARGE_PASTE_MIN_CHARS"].as_u64(),
        Some(LARGE_PASTE_MIN_CHARS as u64)
    );
}

#[test]
fn is_large_paste_replays_the_ts() {
    replay(&fixture(), "isLargePaste", |a| {
        json!(is_large_paste(s(&a[0])))
    });
}

#[test]
fn diff_edit_replays_the_ts() {
    replay(&fixture(), "diffEdit", |a| {
        let e = diff_edit(s(&a[0]), s(&a[1]), opt_n(&a[2]));
        json!({"at": e.at, "removed": e.removed, "inserted": e.inserted})
    });
}

#[test]
fn apply_edit_to_ranges_replays_the_ts() {
    replay(&fixture(), "applyEditToRanges", |a| {
        let e = TextEdit {
            at: n(&a[1]["at"]),
            removed: n(&a[1]["removed"]),
            inserted: n(&a[1]["inserted"]),
        };
        enc_ranges(&apply_edit_to_ranges(&ranges(&a[0]), e))
    });
}

#[test]
fn pasted_spans_replays_the_ts() {
    replay(&fixture(), "pastedSpans", |a| {
        json!(pasted_spans(&ranges(&a[0]), s(&a[1])))
    });
}

#[test]
fn inline_pastes_in_text_replays_the_ts() {
    replay(&fixture(), "inlinePastesInText", |a| {
        json!(inline_pastes_in_text(&strings(&a[0]), s(&a[1])))
    });
}

#[test]
fn rebase_ranges_through_strip_replays_the_ts() {
    replay(&fixture(), "rebaseRangesThroughStrip", |a| {
        enc_ranges(&rebase_ranges_through_strip(&ranges(&a[0]), s(&a[1])))
    });
}

#[test]
fn describe_oversized_images_replays_the_ts() {
    replay(&fixture(), "describeOversizedImages", |a| {
        json!(describe_oversized_images(
            &strings(&a[0]),
            a[1].as_u64().unwrap()
        ))
    });
}

#[test]
fn resolve_dropped_path_replays_the_ts() {
    replay(&fixture(), "resolveDroppedPath", |a| {
        json!(resolve_dropped_path(opt_s(&a[0]), s(&a[1]), opt_s(&a[2])))
    });
}

#[test]
fn strip_image_token_replays_the_ts() {
    replay(&fixture(), "stripImageToken", |a| {
        json!(strip_image_token(s(&a[0]), a[1].as_f64().unwrap()))
    });
}

#[test]
fn track_replays_the_layout_effect() {
    replay(&fixture(), "track", |a| {
        let pending = (!a[2].is_null()).then(|| PendingPaste {
            text: s(&a[2]["text"]).to_owned(),
            start: n(&a[2]["start"]),
            end: n(&a[2]["end"]),
        });
        enc_ranges(&track_paste(
            s(&a[0]),
            s(&a[1]),
            pending.as_ref(),
            opt_n(&a[3]),
            &ranges(&a[4]),
        ))
    });
}

#[test]
fn send_replays_submits_inline_pastes() {
    replay(&fixture(), "send", |a| {
        let value = s(&a[1]);
        let strip = strip_invisible_unicode(value);
        let wire = bullets_to_markdown(trim(&strip.cleaned));
        let (sent, pastes) = send_inline_pastes(
            &ranges(&a[0]),
            value,
            &strip.cleaned,
            strip.removed_count,
            &wire,
        );
        json!({"wire": wire, "sentRanges": enc_ranges(&sent), "inlinePastes": pastes})
    });
}

#[test]
fn paste_plan_replays_on_paste() {
    replay(&fixture(), "pastePlan", |a| {
        let p = paste_plan(s(&a[0]));
        json!({"cleaned": p.cleaned, "removedCount": p.removed, "pending": p.pending})
    });
}

#[test]
fn path_mentions_replays_ingest_files() {
    replay(&fixture(), "pathMentions", |a| {
        json!(path_mentions(s(&a[0]), &strings(&a[1])))
    });
}

#[test]
fn image_tokens_replays_ingest_files() {
    replay(&fixture(), "imageTokens", |a| {
        let ords: Vec<f64> = a[0]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o.as_f64().unwrap())
            .collect();
        json!(image_tokens(&ords))
    });
}
