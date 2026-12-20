//! Ties the port to one SDK version. `rust/scripts/sdk-diff.sh` compares the
//! installed SDK with `rust/scripts/sdk-snapshot.json`; this keeps that
//! snapshot, `claudius_agent::SDK_VERSION` and every SDK-recorded fixture on
//! the same version. It also makes every env rule in the snapshot a decision:
//! either mirrored by `Options::to_env` / `Query`, or listed in
//! [`NOT_MIRRORED`] with the reason. A rule that `--update` adds after an SDK
//! bump fails here until it's classified.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// Env variables the SDK's `query()` / `ProcessTransport` touch that the Rust
/// host mirrors (`Options::to_env`, `Query::spawn`).
const MIRRORED: &[&str] = &[
    "BUN_CRASH_REPORT_URL",
    "BUN_ENABLE_CRASH_REPORTING",
    "CLAUDE_AGENT_SDK_DISABLE_MCP_MANIFESTS",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES",
    "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS",
    "CLAUDE_CODE_QUESTION_EXTENDED",
    "CLAUDE_CODE_QUESTION_OPTIONAL_DESCRIPTIONS",
    "CLAUDE_CODE_QUESTION_PREVIEW_FORMAT",
    "CLAUDE_CODE_SDK_READS_SESSION_STATE",
    "DEBUG",
    "DEBUG_CLAUDE_AGENT_SDK",
    "NODE_OPTIONS",
];

/// Env variables the SDK touches that the Rust host doesn't, and why.
const NOT_MIRRORED: &[(&str, &str)] = &[
    (
        "CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH",
        "set only with the undeclared `getOAuthToken` callback, which Claudius doesn't pass",
    ),
    (
        "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH",
        "set only with the undeclared `getHostAuthToken` callback, which Claudius doesn't pass",
    ),
    (
        "CLAUDE_CONFIG_DIR",
        "set from `query()`'s internal `resumeConfigDir` parameter, not from an option",
    ),
    (
        "CLAUDE_CODE_SDK_READS_STARTUP_MARKS",
        "set only under `query()`'s internal `readsStartupMarks` parameter, which only \
         `startup()` / `prewarm()` pass (`startupMarkReached()` then decorates their \
         initialize-timeout error). A plain `query()`, Claudius's only entry point, leaves \
         it unset, as the golden wire fixtures show",
    ),
    (
        "CLAUDE_SECURESTORAGE_CONFIG_DIR",
        "set beside `CLAUDE_CONFIG_DIR` from `resumeConfigDir` (on every platform since \
         0.3.352; Windows only before)",
    ),
    (
        "TRACEPARENT",
        "OpenTelemetry context propagation; a no-op without a registered tracer, and the Rust host has none",
    ),
    (
        "TRACESTATE",
        "OpenTelemetry context propagation, as `TRACEPARENT`",
    ),
];

fn rust_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn snapshot() -> Value {
    let raw = std::fs::read_to_string(rust_dir().join("scripts/sdk-snapshot.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn snapshot_is_on_sdk_version() {
    assert_eq!(
        snapshot()["sdkVersion"],
        claudius_agent::SDK_VERSION,
        "rust/scripts/sdk-snapshot.json is from another SDK; run rust/scripts/sdk-diff.sh"
    );
}

/// Fixtures still recorded on an older SDK, with the task that owns the
/// re-record. Their recorders read the current `lib/` as well as the SDK, so
/// re-recording them on this SDK would bake in TS drift another task is
/// porting. A fixture that is no longer stale fails too, so the list can't
/// rot.
const PENDING_RERECORD: &[(&str, &str)] = &[
    // SDK 0.3.352 (R14z2): `claudius-agent`'s own fixtures, behind the Query /
    // transport changes the host still has to port (`reader_golden`: the
    // model-less reset's `"parent_tool_use_id" in msg` and an unterminated
    // last line; the other three recorders' extraction anchors moved).
    ("reader_golden.json", "R14z2b1"),
    ("redact_golden.json", "R14z2b1"),
    ("run_end_golden.json", "R14z2b1"),
    ("sandbox_merge.json", "R14z2b1"),
    // SDK 0.3.352 (R14z2): `claudius-core`'s, recorded through the merged TS.
    ("agents_golden.json", "R14z2c"),
    ("dead_session_golden.json", "R14z2c"),
    ("effort_golden.json", "R14z2c"),
    ("feedback_golden.json", "R14z2c"),
    ("feedback_survey_golden.json", "R14z2c"),
    ("fork_golden.json", "R14z2c"),
    ("list_sessions_golden.json", "R14z2c"),
    ("managed_model_policy_golden.json", "R14z2c"),
    ("managed_settings_golden.json", "R14z2c"),
    ("mcp_delta_golden.json", "R14z2c"),
    ("mcp_notices_golden.json", "R14z2c"),
    ("permission_mode_switch_golden.json", "R14z2c"),
    ("rewind_golden.json", "R14z2c"),
    ("schedule_routes_golden.json", "R14z2c"),
    ("session_account_golden.json", "R14z2c"),
    ("session_input_golden.json", "R14z2c"),
    ("session_messages_golden.json", "R14z2c"),
    ("session_notifications_golden.json", "R14z2c"),
    ("session_stream_golden.json", "R14z2c"),
    ("user_rejected_golden.json", "R14z2c"),
    ("worktrees_fork_golden.json", "R14z2c"),
    // SDK 0.3.352 (R14z2): `claudius-server`'s, recorded through the merged TS.
    ("accounts_routes_golden.json", "R14z2c"),
    ("schedule_stream_golden.json", "R14z2c"),
    ("session_create_golden.json", "R14z2c"),
    ("session_init_golden.json", "R14z2c"),
    ("session_model_golden.json", "R14z2c"),
    ("sessions_all_golden.json", "R14z2c"),
];

/// Fixtures whose committed bytes are behind the TS on purpose, with the task
/// that ports the change (T05b). A PR changed TS a recorder reads (a cc-parity
/// run, say), porting it in Rust is real work beyond that PR, so the fixture
/// keeps the bytes the Rust code still answers. Unlike a [`PENDING_RERECORD`]
/// fixture, it is on the current SDK, or carries no SDK stamp: only the TS
/// moved. `rust/scripts/rerecord-goldens.mjs` still runs its recorder: it
/// reports the fixture's drift (or the recorder's failure, when all it writes
/// is deferred) as deferred and puts the committed bytes back, and it fails
/// once the fixture re-records with no drift, so a ported entry can't linger.
/// Here each entry must name a fixture under `rust/crates` or
/// `rust/app/crates`, on this SDK when it's stamped, in neither list twice,
/// with an open `rust/TODO.md` task, as both lists' entries must.
const PENDING_TS_RERECORD: &[(&str, &str)] = &[
    ("e2e_streams_golden.json", "R14z1"),
    // Recorded on 0.3.352 from the merged TS with two of its changes taken
    // out: CC 2.1.345's `modelPicker` curation (0db862e9) and CC 2.1.331's
    // BOM / blank `settings.json` read (1917ea96).
    ("models_golden.json", "R14z2e"),
];

/// The SDK a fixture was recorded from: its `sdkVersion`, else its
/// `recordedWith.sdk`.
fn recorded_sdk(doc: &serde_json::Map<String, Value>) -> Option<&Value> {
    doc.get("sdkVersion")
        .or_else(|| doc.get("recordedWith").and_then(|r| r.get("sdk")))
}

#[test]
fn the_sdk_a_fixture_names() {
    let read = |v: Value| recorded_sdk(v.as_object().unwrap()).cloned();
    assert_eq!(
        read(serde_json::json!({"sdkVersion": "1"})),
        Some("1".into())
    );
    assert_eq!(
        read(serde_json::json!({"recordedWith": {"sdk": "2", "git": "x"}})),
        Some("2".into())
    );
    assert_eq!(
        read(serde_json::json!({"sdkVersion": "1", "recordedWith": {"sdk": "2"}})),
        Some("1".into())
    );
    assert_eq!(
        read(serde_json::json!({"recordedWith": {"git": "x"}})),
        None
    );
}

/// Every fixture recorded from the SDK (a top-level `sdkVersion`, or
/// `recordedWith.sdk` as `worktrees_fork_golden.json` keeps it) must come
/// from the mirrored version; re-record the stale ones after a bump, or list
/// them in [`PENDING_RERECORD`] with the task that will.
///
/// A fixture `serde_json` can't parse is skipped, not failed, so a lone
/// surrogate escape in test data hides it from this check:
/// `scheduler_golden.json` (`\ud800`) and R04's `session_callbacks_golden.json`
/// (`\ud800`, and a hook-ask reason capped through an astral pair) are
/// invisible here. Both are on 0.3.327 (the second re-recorded by R14n,
/// with CC 2.1.317's `permissionModeAt` stamp normalised to `"$NOW"`), and
/// their recorders are part of R14z2's re-record.
#[test]
fn recorded_fixtures_are_on_sdk_version() {
    let mut stale = Vec::new();
    let mut seen = 0;
    let crates = rust_dir().join("crates");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|e| e.unwrap().path().join("tests/fixtures"))
        .filter(|p| p.is_dir())
        .collect();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Ok(Value::Object(doc)) =
                serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap())
            else {
                continue;
            };
            if let Some(version) = recorded_sdk(&doc) {
                seen += 1;
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if version != claudius_agent::SDK_VERSION {
                    stale.push((name, format!("{} ({version})", path.display())));
                }
            }
        }
    }
    let unexplained: Vec<&str> = stale
        .iter()
        .filter(|(name, _)| !PENDING_RERECORD.iter().any(|(f, _)| f == name))
        .map(|(_, shown)| shown.as_str())
        .collect();
    assert!(
        unexplained.is_empty(),
        "fixtures from another SDK, and not listed in PENDING_RERECORD:\n{}",
        unexplained.join("\n")
    );
    // An entry whose fixture is current (or gone) is stale itself.
    let rotted: Vec<&str> = PENDING_RERECORD
        .iter()
        .filter(|(f, _)| !stale.iter().any(|(name, _)| name == f))
        .map(|(f, _)| *f)
        .collect();
    assert!(
        rotted.is_empty(),
        "PENDING_RERECORD entries whose fixture is no longer stale: {rotted:?}"
    );
    assert!(seen >= 7, "found only {seen} recorded fixtures");
}

/// A `rust/TODO.md` task id: a capital letter, two digits, then lower-case
/// letters and digits (`R14m`, `T05b`, `U07c3a`).
fn is_task_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_uppercase()
        && b[1].is_ascii_digit()
        && b[2].is_ascii_digit()
        && b[3..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// The state box of every task heading in `rust/TODO.md`:
/// `  - [~] **T05b** ...` is `("T05b", '~')`.
fn task_states(todo: &str) -> Vec<(&str, char)> {
    todo.lines()
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix("- [")?;
            let mut chars = rest.chars();
            let state = chars.next()?;
            let (id, _) = chars.as_str().strip_prefix("] **")?.split_once("**")?;
            Some((id, state))
        })
        .collect()
}

/// A deferral list's entries whose task isn't an open `rust/TODO.md` task: no
/// task id, a task the file doesn't have, or one it has only done (`[x]`) or
/// dropped (`[-]`).
fn deferral_task_problems(list: &str, entries: &[(&str, &str)], todo: &str) -> Vec<String> {
    let states = task_states(todo);
    let mut out = Vec::new();
    for (fixture, task) in entries {
        if !is_task_id(task) {
            out.push(format!(
                "{list}: {fixture} names {task:?}, not a rust/TODO.md task id"
            ));
            continue;
        }
        let mine: Vec<char> = states
            .iter()
            .filter(|(id, _)| id == task)
            .map(|(_, state)| *state)
            .collect();
        if mine.is_empty() {
            out.push(format!(
                "{list}: {fixture}'s task {task} isn't in rust/TODO.md"
            ));
        } else if mine.iter().all(|s| matches!(s, 'x' | '-')) {
            out.push(format!(
                "{list}: {fixture}'s task {task} is closed in rust/TODO.md; re-record the \
                 fixture and drop the entry, or name the task that took it over"
            ));
        }
    }
    out
}

/// A fixture file, with the SDK it says it was recorded from.
struct Fixture {
    name: String,
    sdk: Option<String>,
}

/// Every file under `tests/fixtures` in both workspaces.
fn all_fixtures() -> Vec<Fixture> {
    let mut dirs = Vec::new();
    for base in ["crates", "app/crates"] {
        let Ok(crates) = std::fs::read_dir(rust_dir().join(base)) else {
            continue;
        };
        for krate in crates {
            let dir = krate.unwrap().path().join("tests/fixtures");
            if dir.is_dir() {
                dirs.push(dir);
            }
        }
    }
    let mut out = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let sdk = if path.extension().is_some_and(|e| e == "json") {
                std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .and_then(|doc| {
                        let version = recorded_sdk(doc.as_object()?)?;
                        Some(
                            version
                                .as_str()
                                .map_or_else(|| version.to_string(), str::to_owned),
                        )
                    })
            } else {
                None
            };
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            out.push(Fixture { name, sdk });
        }
    }
    out
}

/// What's wrong with [`PENDING_TS_RERECORD`]-style entries: a fixture listed
/// twice, also listed as SDK-stale, missing, or recorded on another SDK
/// (that one is SDK drift, [`PENDING_RERECORD`]'s).
fn ts_deferral_problems(
    entries: &[(&str, &str)],
    sdk_stale: &[(&str, &str)],
    fixtures: &[Fixture],
    sdk: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (name, task)) in entries.iter().enumerate() {
        if entries[..i].iter().any(|(n, _)| n == name) {
            out.push(format!("{name} ({task}) is listed twice"));
        }
        if sdk_stale.iter().any(|(n, _)| n == name) {
            out.push(format!(
                "{name} ({task}) is in PENDING_RERECORD too; an SDK-stale fixture belongs \
                 there only"
            ));
        }
        let found: Vec<&Fixture> = fixtures.iter().filter(|f| f.name == *name).collect();
        if found.is_empty() {
            out.push(format!(
                "{name} ({task}): no such fixture under rust/crates or rust/app/crates"
            ));
        }
        for version in found.iter().filter_map(|f| f.sdk.as_deref()) {
            if version != sdk {
                out.push(format!(
                    "{name} ({task}) is recorded on SDK {version}, not {sdk}: list it in \
                     PENDING_RERECORD instead"
                ));
            }
        }
    }
    out
}

#[test]
fn deferral_entries_name_open_tasks() {
    let todo = std::fs::read_to_string(rust_dir().join("TODO.md")).unwrap();
    let mut problems = deferral_task_problems("PENDING_RERECORD", PENDING_RERECORD, &todo);
    problems.extend(deferral_task_problems(
        "PENDING_TS_RERECORD",
        PENDING_TS_RERECORD,
        &todo,
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn ts_deferrals_name_current_fixtures() {
    let problems = ts_deferral_problems(
        PENDING_TS_RERECORD,
        PENDING_RERECORD,
        &all_fixtures(),
        claudius_agent::SDK_VERSION,
    );
    assert!(
        problems.is_empty(),
        "PENDING_TS_RERECORD:\n{}",
        problems.join("\n")
    );
}

#[test]
fn a_deferral_needs_an_open_task() {
    for id in ["R14m", "T05b", "U07c3a", "R14k2", "U23"] {
        assert!(is_task_id(id), "{id}");
    }
    for id in [
        "", "R1", "r14m", "R1a", "R14M", "R14-m", "TODO", "soon", "R14m ",
    ] {
        assert!(!is_task_id(id), "{id:?}");
    }
    let todo = "\
- [x] **T05a** done
  - [~] **T05b** (agent) in flight
    - [ ] **T05c** open
- [-] **T06** dropped
- [!] **T07** blocked
- [?] **T09** a question
- [x] **T10** done once
  - [ ] **T10** reopened
Not a heading: **T11**
- [ ] T12 without the stars
";
    assert_eq!(
        task_states(todo),
        [
            ("T05a", 'x'),
            ("T05b", '~'),
            ("T05c", ' '),
            ("T06", '-'),
            ("T07", '!'),
            ("T09", '?'),
            ("T10", 'x'),
            ("T10", ' '),
        ]
    );
    let open = [
        ("a.json", "T05b"),
        ("b.json", "T05c"),
        ("c.json", "T07"),
        ("d.json", "T09"),
        ("e.json", "T10"),
    ];
    assert_eq!(
        deferral_task_problems("L", &open, todo),
        Vec::<String>::new()
    );
    let bad = [
        ("a.json", ""),
        ("b.json", "soon"),
        ("c.json", "T05a"),
        ("d.json", "T06"),
        ("e.json", "T11"),
        ("f.json", "T12"),
    ];
    assert_eq!(
        deferral_task_problems("L", &bad, todo),
        [
            "L: a.json names \"\", not a rust/TODO.md task id",
            "L: b.json names \"soon\", not a rust/TODO.md task id",
            "L: c.json's task T05a is closed in rust/TODO.md; re-record the fixture and drop \
             the entry, or name the task that took it over",
            "L: d.json's task T06 is closed in rust/TODO.md; re-record the fixture and drop \
             the entry, or name the task that took it over",
            "L: e.json's task T11 isn't in rust/TODO.md",
            "L: f.json's task T12 isn't in rust/TODO.md",
        ]
    );
}

#[test]
fn a_ts_deferral_names_a_current_fixture() {
    let fixture = |name: &str, sdk: Option<&str>| Fixture {
        name: name.into(),
        sdk: sdk.map(Into::into),
    };
    let fixtures = [
        fixture("now_golden.json", Some("9.9.9")),
        fixture("plain_golden.json", None),
        fixture("old_golden.json", Some("9.9.8")),
        fixture("stale_golden.json", Some("9.9.8")),
        fixture("twice_golden.json", Some("9.9.9")),
        fixture("twice_golden.json", Some("9.9.8")),
    ];
    let sdk_stale = [("stale_golden.json", "T01")];
    assert_eq!(
        ts_deferral_problems(
            &[("now_golden.json", "T02"), ("plain_golden.json", "T03")],
            &sdk_stale,
            &fixtures,
            "9.9.9"
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        ts_deferral_problems(
            &[
                ("gone_golden.json", "T02"),
                ("old_golden.json", "T03"),
                ("stale_golden.json", "T04"),
                ("now_golden.json", "T05"),
                ("now_golden.json", "T06"),
                ("twice_golden.json", "T07"),
            ],
            &sdk_stale,
            &fixtures,
            "9.9.9"
        ),
        [
            "gone_golden.json (T02): no such fixture under rust/crates or rust/app/crates",
            "old_golden.json (T03) is recorded on SDK 9.9.8, not 9.9.9: list it in \
             PENDING_RERECORD instead",
            "stale_golden.json (T04) is in PENDING_RERECORD too; an SDK-stale fixture belongs \
             there only",
            "stale_golden.json (T04) is recorded on SDK 9.9.8, not 9.9.9: list it in \
             PENDING_RERECORD instead",
            "now_golden.json (T06) is listed twice",
            "twice_golden.json (T07) is recorded on SDK 9.9.8, not 9.9.9: list it in \
             PENDING_RERECORD instead",
        ]
    );
    // The fixture index reads both workspaces, nested directories and the
    // SDK stamps.
    let all = all_fixtures();
    // A golden wire case: `golden_wire.rs` keeps those on this SDK.
    let minimal = all.iter().find(|f| f.name == "minimal.json").unwrap();
    assert_eq!(minimal.sdk.as_deref(), Some(claudius_agent::SDK_VERSION));
    assert!(
        all.iter()
            .any(|f| f.name == "composer_dispatch_golden.json" && f.sdk.is_none())
    );
}

#[test]
fn every_snapshot_env_rule_is_classified() {
    let snap = snapshot();
    let mut names: Vec<&str> = snap["env"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|rules| rules.as_object().unwrap().keys().map(String::as_str))
        .collect();
    names.sort_unstable();
    names.dedup();
    let unclassified: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| !MIRRORED.contains(n) && !NOT_MIRRORED.iter().any(|(k, _)| k == n))
        .collect();
    assert!(
        unclassified.is_empty(),
        "env rules neither mirrored nor explained: {unclassified:?}"
    );
    // Entries for variables the SDK no longer touches are stale.
    let stale: Vec<&str> = MIRRORED
        .iter()
        .copied()
        .chain(NOT_MIRRORED.iter().map(|(k, _)| *k))
        .filter(|k| !names.contains(k))
        .collect();
    assert!(
        stale.is_empty(),
        "classified but not in the snapshot: {stale:?}"
    );
}
