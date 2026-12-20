//! CC 2.1.317's permission-mode record (R14n), replayed against what
//! `rust/scripts/permission-mode-record-golden.mjs` recorded from the real
//! TS (`lib/shared/permission-mode-record.ts`, `lib/server/session-resume.ts`):
//! - `read`: `readPermissionModeRecord` over state bags;
//! - `pick`: `pickRecordedPermissionMode` over every pairing of transcript
//!   stamps (dated, undated, missing) and persisted records (missing,
//!   older, equal, newer);
//! - `transcripts`: `lastRecordedPermissionModeAt` (the last stamp and its
//!   own `timestamp`, `Date.parse` under the fixture's `TZ`);
//! - `resume`: `resumePermissionMode` for a session that isn't live, with a
//!   transcript and a session row holding the state bag as text (malformed,
//!   not an object, a record without a stamp or with a non-number one...),
//!   plus what the two readers gave.
#![cfg(unix)]

use std::path::PathBuf;

use claudius_agent::js;
use claudius_core::db::{self, Mode};
use claudius_core::paths;
use claudius_core::permission_mode_record::{
    PersistedMode, TranscriptMode, pick_recorded_permission_mode, read_permission_mode_record,
};
use claudius_core::session_manager::{
    SessionManager, last_recorded_permission_mode_at, persisted_permission_mode,
};
use claudius_core::{is_safe_id, js_num, js_params};
use serde_json::{Value, json};

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/permission_mode_record_golden.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn transcript_json(t: Option<TranscriptMode>) -> Value {
    t.map_or(
        Value::Null,
        |t| json!({"mode": t.mode, "at": t.at.map_or(Value::Null, js_num)}),
    )
}

fn persisted_json(p: Option<PersistedMode>) -> Value {
    p.map_or(Value::Null, |p| json!({"mode": p.mode, "at": js_num(p.at)}))
}

fn transcript_of(v: &Value) -> Option<TranscriptMode> {
    (!v.is_null()).then(|| TranscriptMode {
        mode: v["mode"].as_str().unwrap().to_owned(),
        at: v["at"].as_f64(),
    })
}

fn persisted_of(v: &Value) -> Option<PersistedMode> {
    (!v.is_null()).then(|| PersistedMode {
        mode: v["mode"].as_str().unwrap().to_owned(),
        at: v["at"].as_f64().unwrap(),
        user_picked: v.get("userPicked") == Some(&Value::Bool(true)),
    })
}

/// `JSON.stringify` text on both sides, so `1e+21` and `0` compare as TS
/// wrote them.
fn same(want: &Value, got: &Value) -> bool {
    js::stringify(want) == js::stringify(got)
}

#[test]
fn replays_the_ts_recording() {
    let fx = fixture();
    // SAFETY: the only test in this binary, before anything reads the zone.
    unsafe { std::env::set_var("TZ", fx["tz"].as_str().unwrap()) };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();
    assert!(paths::set_home_override(root.join("home")));
    assert!(paths::set_config_dir_override(root.join("config")));
    let root_s = root.display().to_string();
    let fill = |s: &str| s.replace("$ROOT", &root_s);
    let mut diffs: Vec<String> = Vec::new();

    for c in fx["read"].as_array().unwrap() {
        let text = c["text"].as_str().unwrap();
        let Ok(Value::Object(bag)) = js::json_parse(text) else {
            panic!("{text}: not an object");
        };
        let got = persisted_json(read_permission_mode_record(&bag));
        if !same(&c["record"], &got) {
            diffs.push(format!("read {text}: want {} got {got}", c["record"]));
        }
    }

    let picks = fx["pick"].as_array().unwrap();
    assert!(picks.len() >= 500, "{} pick cases", picks.len());
    for c in picks {
        let t = transcript_of(&c["transcript"]);
        let p = persisted_of(&c["persisted"]);
        let got = json!(pick_recorded_permission_mode(t.as_ref(), p.as_ref()));
        if got != c["picked"] {
            diffs.push(format!(
                "pick {} / {}: want {} got {got}",
                c["transcript"], c["persisted"], c["picked"]
            ));
        }
    }

    let tcwd = fill("$ROOT/transcripts");
    std::fs::create_dir_all(&tcwd).unwrap();
    std::fs::create_dir_all(paths::project_root(&tcwd)).unwrap();
    for c in fx["transcripts"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        if let Some(text) = c["text"].as_str() {
            std::fs::write(paths::project_root(&tcwd).join(format!("{id}.jsonl")), text).unwrap();
        }
        let got = transcript_json(last_recorded_permission_mode_at(id, &tcwd));
        if !same(&c["at"], &got) {
            diffs.push(format!(
                "transcript {}: want {} got {got}",
                c["label"], c["at"]
            ));
        }
    }

    let mgr = SessionManager::default();
    let scenarios = fx["resume"].as_array().unwrap();
    for (i, c) in scenarios.iter().enumerate() {
        let label = c["label"].as_str().unwrap();
        let id = c["id"].as_str().unwrap();
        let cwd = fill(&format!("$ROOT/resume/{i}"));
        std::fs::create_dir_all(&cwd).unwrap();
        if let Some(text) = c["transcript"].as_str() {
            let dir = paths::project_root(&cwd);
            std::fs::create_dir_all(&dir).unwrap();
            if is_safe_id(id) {
                std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
            }
        }
        if c["noDb"] != true {
            let db = db::open_db(&cwd, Mode::ReadWrite).unwrap();
            db.with(|conn| {
                if let Some(bag) = c.get("bag") {
                    conn.execute(
                        "INSERT INTO sessions(id, cwd, state, created_at, updated_at, last_seen_at)
                         VALUES (?, ?, ?, 0, 0, 0)",
                        js_params![id, cwd, bag.as_str().unwrap()],
                    )?;
                } else if c["defaultRow"] == true {
                    conn.execute(
                        "INSERT INTO sessions(id, cwd, created_at, updated_at, last_seen_at)
                         VALUES (?, ?, 0, 0, 0)",
                        js_params![id, cwd],
                    )?;
                }
                Ok(())
            })
            .unwrap();
            db::close_db(&cwd);
        }
        let results: Vec<Value> = c["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let fallback = r[0].as_str().map(str::to_owned);
                json!([r[0], mgr.resume_permission_mode(id, &cwd, fallback)])
            })
            .collect();
        let got = json!({
            "at": transcript_json(last_recorded_permission_mode_at(id, &cwd)),
            "persisted": persisted_json(persisted_permission_mode(id, &cwd)),
            "results": results,
        });
        let want = json!({"at": c["at"], "persisted": c["persisted"], "results": c["results"]});
        if !same(&want, &got) {
            diffs.push(format!(
                "resume {label}:\n  TS:   {}\n  Rust: {}",
                js::stringify(&want),
                js::stringify(&got)
            ));
        }
        db::close_db(&cwd);
    }
    assert!(
        scenarios.len() >= 30,
        "{} resume scenarios",
        scenarios.len()
    );
    assert!(
        diffs.is_empty(),
        "{} differences:\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}
