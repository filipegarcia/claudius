//! The names and texts of Claude Code that this code compares with, checked
//! against the SDK: one it renames fails here instead of quietly matching
//! nothing (GF491).
//!
//! `claudius_agent::SDK_VERSION` and [`CHECKED_ON`] must agree, so a new SDK
//! fails everywhere until the lists were run against it: install it, set
//! `CHECKED_ON`, and run this file. The message subtypes come from
//! `rust/scripts/sdk-snapshot.json`; the rest needs the SDK and its CLI in a
//! `node_modules` above this folder, and is left out where there is none (CI).

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use claudius_core::session::RESTRICTED_MODE_DISALLOWED_TOOLS;
use serde_json::Value;

/// The SDK the lists below were last run against.
const CHECKED_ON: &str = "0.3.358";

/// Words the CLI has: tools, kinds of task, denial kinds.
const WORDS: &[&str] = &[
    "Agent",
    "AskUserQuestion",
    "Bash",
    "CronCreate",
    "CronDelete",
    "Edit",
    "ExitPlanMode",
    "ExitWorktree",
    "Glob",
    "Grep",
    "Monitor",
    "MultiEdit",
    "NotebookEdit",
    "PowerShell",
    "Read",
    "ScheduleWakeup",
    "SendMessage",
    "Skill",
    "Task",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
    "WebFetch",
    "WebSearch",
    "Workflow",
    "Write",
    "automode-blocked",
    "in_process_teammate",
    "local_agent",
    "local_bash",
    "local_workflow",
    "permission-rule",
    "remote_agent",
    "user-rejected",
];

/// Words we still compare with and the CLI no longer has, and why. One that
/// is back fails too.
const GONE: &[(&str, &str)] = &[
    ("BashOutput", "older transcripts; the viewer as in the TS"),
    ("KillBash", "older transcripts; now `TaskStop`"),
    ("NotebookRead", "older transcripts; now `Read`"),
    ("ProposeGoal", "as in the TS; now `SetGoal`"),
    (
        "local_monitor",
        "as in the TS; now `monitor_mcp`, `monitor_ws`",
    ),
];

/// Parts of the CLI's results and prompts that we look for, wherever they are.
const TEXTS: &[&str] = &[
    "Auto-expires after ",
    "Could not compact",
    "No response requested.",
    "Not fetched: ",
    // A tool, but the CLI has its name only next to another string.
    "RemoteTrigger",
    "REDIRECT DETECTED:",
    "Scheduled one-shot task",
    "Scheduled recurring job",
    "Task #",
    "The report follows:",
    "The server returned HTTP ",
    "This session is being continued from a previous conversation",
    "[Request interrupted by user",
    "[Subagent hand-back]",
    "(forked execution",
    "created successfully",
    UNTYPED,
    "running in background with ID: ",
];

/// Lines of `sdk.d.ts` whose values we match. A new status fails as well: it
/// needs a place in `claudius_client::task_status`.
const TYPES: &[&str] = &[
    "status: 'completed' | 'failed' | 'stopped';",
    "status?: 'pending' | 'running' | 'completed' | 'failed' | 'killed' | 'paused';",
    "reason?: 'worker_restart' | 'unfinished_at_resume';",
];

/// Tools and the type of `sdk-tools.d.ts` that has their input. Most of these
/// names are also plain English, so the CLI has the word whatever its tool is
/// called; a type can keep an old name, so neither check is enough alone.
/// `MultiEdit`, `Skill`, `SendMessage`, `Task`, `TaskOutput`, `ToolSearch` and
/// `PowerShell` have no type: a rename of `Skill` or `Task` isn't noticed.
const INPUTS: &[(&str, &str)] = &[
    ("Agent", "AgentInput"),
    ("AskUserQuestion", "AskUserQuestionInput"),
    ("Bash", "BashInput"),
    ("CronCreate", "CronCreateInput"),
    ("CronDelete", "CronDeleteInput"),
    ("Edit", "FileEditInput"),
    ("ExitPlanMode", "ExitPlanModeInput"),
    ("ExitWorktree", "ExitWorktreeInput"),
    ("Glob", "GlobInput"),
    ("Grep", "GrepInput"),
    ("Monitor", "MonitorInput"),
    ("NotebookEdit", "NotebookEditInput"),
    ("Read", "FileReadInput"),
    ("ScheduleWakeup", "ScheduleWakeupInput"),
    ("TaskCreate", "TaskCreateInput"),
    ("TaskGet", "TaskGetInput"),
    ("TaskList", "TaskListInput"),
    ("TaskStop", "TaskStopInput"),
    ("TaskUpdate", "TaskUpdateInput"),
    ("TodoWrite", "TodoWriteInput"),
    ("WebFetch", "WebFetchInput"),
    ("WebSearch", "WebSearchInput"),
    ("Workflow", "WorkflowInput"),
    ("Write", "FileWriteInput"),
];

/// A subtype we handle that the SDK's types don't have (the CLI's text does).
const UNTYPED: &str = "model_fallback";

/// The `system` subtypes we handle.
const SUBTYPES: &[&str] = &[
    "api_retry",
    "background_tasks_changed",
    "commands_changed",
    "compact_boundary",
    "elicitation_complete",
    "hook_response",
    "hook_started",
    "init",
    "local_command_output",
    "permission_denied",
    "session_state_changed",
    "session_writes_lost",
    "status",
    "task_notification",
    "task_progress",
    "task_started",
    "task_updated",
    "worker_shutting_down",
];

fn rust_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_names_were_checked_on_this_sdk() {
    assert_eq!(
        CHECKED_ON,
        claudius_agent::SDK_VERSION,
        "install the new SDK, set CHECKED_ON and run this file"
    );
    let file = rust_dir().join("scripts/sdk-snapshot.json");
    let snapshot: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let has: HashSet<&str> = snapshot["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let gone: Vec<_> = SUBTYPES
        .iter()
        .filter(|s| !has.contains(format!("system/{s}").as_str()))
        .collect();
    assert!(gone.is_empty(), "the SDK has no message {gone:?}");
    assert!(!has.contains(format!("system/{UNTYPED}").as_str()));
    for tool in RESTRICTED_MODE_DISALLOWED_TOOLS {
        let known = WORDS.contains(&tool) || GONE.iter().any(|(g, _)| *g == tool);
        assert!(known, "{tool} isn't checked against the CLI");
    }
}

/// The `@anthropic-ai` folder above this one whose SDK is ours.
fn installed() -> Option<PathBuf> {
    let here = rust_dir().canonicalize().unwrap();
    here.ancestors()
        .map(|dir| dir.join("node_modules/@anthropic-ai"))
        .find(|at| {
            let package = std::fs::read(at.join("claude-agent-sdk/package.json"));
            let package = package
                .ok()
                .and_then(|p| serde_json::from_slice::<Value>(&p).ok());
            package.is_some_and(|p| p["version"] == claudius_agent::SDK_VERSION)
        })
}

/// Which of `words` (as whole words) and `texts` the file has. It is read
/// once, a part at a time.
fn found_in(file: &Path, words: &[&str], texts: &[&str]) -> HashSet<String> {
    const PART: usize = 8 << 20;
    /// More than the longest name.
    const KEPT: usize = 256;
    let any = |names: &[&str]| {
        let mut names: Vec<String> = names.iter().map(|n| regex::escape(n)).collect();
        // `TaskStop` before `Task`.
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        names.join("|")
    };
    let find = regex::bytes::Regex::new(&format!("{}|{}", any(texts), any(words))).unwrap();
    let in_word =
        |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || b"_-".contains(b));
    let mut file = std::fs::File::open(file).unwrap();
    let (mut found, mut buf) = (HashSet::new(), Vec::new());
    let (wanted, start) = (words.len() + texts.len(), Instant::now());
    let mut first = true;
    loop {
        let read = (&mut file).take(PART as u64).read_to_end(&mut buf).unwrap();
        for m in find.find_iter(&buf) {
            // Cut off at an edge: the part before or after this one has it.
            if (m.start() == 0 && !first) || (m.end() == buf.len() && read > 0) {
                continue;
            }
            let name = std::str::from_utf8(m.as_bytes()).unwrap();
            let before = m.start().checked_sub(1).and_then(|i| buf.get(i));
            let whole = !in_word(before) && !in_word(buf.get(m.end()));
            if (whole || texts.contains(&name)) && !found.contains(name) {
                found.insert(name.to_owned());
            }
        }
        if read == 0 || found.len() == wanted {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(300), "too slow");
        first = false;
        buf.drain(..buf.len().saturating_sub(KEPT));
    }
}

#[test]
fn the_installed_cli_has_the_names_we_compare_with() {
    let Some(at) = installed() else {
        eprintln!("no SDK {} here: not checked", claudius_agent::SDK_VERSION);
        return;
    };
    let types = std::fs::read_to_string(at.join("claude-agent-sdk/sdk.d.ts")).unwrap();
    for line in TYPES {
        assert!(types.contains(line), "sdk.d.ts no longer says {line}");
    }
    let tools = std::fs::read_to_string(at.join("claude-agent-sdk/sdk-tools.d.ts")).unwrap();
    for (tool, input) in INPUTS {
        let has = tools.contains(&format!("export interface {input} "));
        assert!(has && WORDS.contains(tool), "no {input}, for {tool}");
    }
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    let cli = at.join(format!("claude-agent-sdk-{os}-{arch}"));
    let package = std::fs::read(cli.join("package.json")).unwrap_or_default();
    let package: Value = serde_json::from_slice(&package).unwrap_or_default();
    if package["version"] != claudius_agent::SDK_VERSION {
        eprintln!("its CLI isn't here: not checked");
        return;
    }
    let old: Vec<&str> = GONE.iter().map(|(name, _)| *name).collect();
    let words = [WORDS, &old].concat();
    let found = found_in(&cli.join("claude"), &words, TEXTS);
    let missing: Vec<_> = WORDS
        .iter()
        .chain(TEXTS)
        .filter(|n| !found.contains(**n))
        .collect();
    assert!(
        missing.is_empty(),
        "the CLI has no {missing:?}: follow the rename, or list it in GONE with the reason"
    );
    let back: Vec<_> = old.iter().filter(|n| found.contains(**n)).collect();
    assert!(back.is_empty(), "the CLI has {back:?}: take it out of GONE");
}

#[test]
fn a_name_counts_as_a_whole_word_also_across_two_parts() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cli");
    let mut bytes = vec![b'.'; (8 << 20) - 4];
    bytes.extend(b"TaskStop\0KillBashes\0 a text here");
    std::fs::write(&file, bytes).unwrap();
    let found = found_in(
        &file,
        &["Task", "TaskStop", "KillBash"],
        &["text he", "not"],
    );
    let want: HashSet<String> = ["TaskStop", "text he"].map(str::to_owned).into();
    assert_eq!(found, want);
}
