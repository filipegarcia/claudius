//! CC 2.1.354's MEMORY.md load limit and saved memories in the prompt
//! audit: `tests/unit/cc-parity-2.1.354-memory-limit.test.ts` and the
//! `auditWorkspacePrompts` part of
//! `tests/unit/cc-parity-2.1.354-prompt-audit-memory.test.ts`.
//!
//! Its own binary: the settings reads behind `isAutoMemoryEnabledFor` go
//! through `homedir()`, pinned once per process with
//! `paths::set_home_override`. Every test uses its own project dir.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use claudius_core::auto_memory::{
    self, MEMORY_INDEX_MAX_LINES, MEMORY_INDEX_READ_LIMIT_BYTES, auto_memory_dir,
    count_memory_index_lines, memory_index_limit_reason, memory_index_load_status,
};
use claudius_core::auto_memory_enabled::is_auto_memory_enabled_for;
use claudius_core::config_file_problems::{
    ConfigFileKind, ConfigFileWorkspace, ProblemSet, config_file_checks, list_config_file_problems,
    memory_index_problem,
};
use claudius_core::paths;
use claudius_core::prompt_audit::{self, Pattern, SourceKind};

/// The pinned home (a temp dir kept for the whole run).
fn home() -> &'static str {
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        let dir = std::fs::canonicalize(dir).unwrap();
        assert!(paths::set_home_override(dir.clone()));
        dir.to_string_lossy().into_owned()
    })
}

/// A fresh project dir (removed on drop).
fn project() -> (tempfile::TempDir, String) {
    home();
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    (dir, path)
}

fn write_index(project: &str, bytes: &[u8]) {
    write_memory(project, "MEMORY.md", bytes);
}

fn write_memory(project: &str, name: &str, bytes: &[u8]) {
    let dir = auto_memory_dir(home(), project);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(Path::new(&dir).join(name), bytes).unwrap();
}

fn write_settings(project: &str, file: &str, json: &str) {
    let dir = Path::new(project).join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), json).unwrap();
}

fn index_lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("- [m{i}](m{i}.md) \u{2014} note {i}\n"))
        .collect()
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

fn no_env() -> HashMap<String, String> {
    HashMap::new()
}

fn ws(project: &str) -> ConfigFileWorkspace {
    ConfigFileWorkspace {
        id: "ws1".into(),
        name: "Proj".into(),
        root_path: project.into(),
        project: true,
    }
}

// ───────────────────────────── load status ─────────────────────────────

#[test]
fn limits_are_200_lines_and_25000_bytes() {
    assert_eq!(MEMORY_INDEX_MAX_LINES, 200);
    assert_eq!(MEMORY_INDEX_READ_LIMIT_BYTES, 25_000);
}

#[test]
fn counts_lines_like_wc_l() {
    assert_eq!(count_memory_index_lines(""), 0);
    assert_eq!(count_memory_index_lines("a"), 1);
    assert_eq!(count_memory_index_lines("a\n"), 1);
    assert_eq!(count_memory_index_lines("a\nb"), 2);
}

#[test]
fn no_index_is_none() {
    let (_d, p) = project();
    assert_eq!(memory_index_load_status(home(), &p).unwrap(), None);
}

#[test]
fn exactly_200_lines_is_not_over() {
    let (_d, p) = project();
    write_index(&p, index_lines(200).as_bytes());
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert_eq!((s.lines, s.over_lines, s.over_bytes), (200, false, false));
    assert_eq!(memory_index_limit_reason(Some(&s)), None);
}

#[test]
fn over_the_line_limit() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert_eq!((s.lines, s.over_lines, s.over_bytes), (240, true, false));
    assert_eq!(
        memory_index_limit_reason(Some(&s)).unwrap(),
        "MEMORY.md is 240 lines \u{2014} only the first 200 load. Move detail into topic files and keep MEMORY.md a short index."
    );
}

#[test]
fn over_the_byte_limit_in_few_lines() {
    let (_d, p) = project();
    write_index(
        &p,
        format!("- [big](big.md) \u{2014} {}\n", "x".repeat(26_000)).as_bytes(),
    );
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert!(!s.over_lines);
    assert!(s.over_bytes);
    assert!(
        memory_index_limit_reason(Some(&s))
            .unwrap()
            .starts_with("MEMORY.md is 26.1KB \u{2014} only the first 25KB load.")
    );
}

#[test]
fn just_over_25000_bytes_never_reads_as_25kb() {
    let (_d, p) = project();
    let line = "- [a](a.md) \u{2014} ";
    write_index(
        &p,
        format!("{line}{}", "x".repeat(25_001 - line.len())).as_bytes(),
    );
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert_eq!(s.bytes, 25_001);
    assert!(
        memory_index_limit_reason(Some(&s))
            .unwrap()
            .starts_with("MEMORY.md is 25.1KB \u{2014} only the first 25KB load.")
    );
}

#[test]
fn both_limits_join_in_one_reason() {
    let (_d, p) = project();
    write_index(
        &p,
        format!("{}{}\n", index_lines(250), "z".repeat(26_000)).as_bytes(),
    );
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert_eq!(
        memory_index_limit_reason(Some(&s)).unwrap(),
        format!(
            "MEMORY.md is 251 lines \u{2014} only the first 200 load; MEMORY.md is {}KB \u{2014} only the first 25KB load. Move detail into topic files and keep MEMORY.md a short index.",
            (s.bytes.div_ceil(100)) as f64 / 10.0
        )
    );
}

#[test]
fn front_matter_and_html_comments_dont_count() {
    let (_d, p) = project();
    write_index(
        &p,
        format!(
            "---\nnote: hand-edited\n---\n<!--\n{}-->\n{}",
            "c\n".repeat(400),
            index_lines(10)
        )
        .as_bytes(),
    );
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert!(!s.over_lines);
    assert!(!s.over_bytes);
    // The comment's own line break is left behind, as the engine measures it.
    assert_eq!(s.lines, 11);
}

#[test]
fn a_utf16le_index_is_measured_by_its_text() {
    let (_d, p) = project();
    let text = index_lines(150);
    write_index(&p, &utf16le(&text));
    let s = memory_index_load_status(home(), &p).unwrap().unwrap();
    assert_eq!(s.lines, 150);
    assert_eq!(s.bytes, text.len());
}

#[test]
fn append_refuses_at_25kb_but_not_at_200_plus_lines() {
    let (_d, p) = project();
    write_index(&p, index_lines(260).as_bytes());
    assert!(
        auto_memory::append_memory_index(home(), &p, "more.md", "More", "past the line limit")
            .unwrap()
            .is_ok()
    );
    let index = Path::new(&auto_memory_dir(home(), &p)).join("MEMORY.md");
    let before = std::fs::read_to_string(&index).unwrap();
    let pad = format!(
        "- [pad](pad.md) \u{2014} {}\n",
        "x".repeat(25_000 - before.len() - 40)
    );
    write_index(&p, format!("{before}{pad}").as_bytes());
    let refused =
        auto_memory::append_memory_index(home(), &p, "over.md", "Over", "pushes it past 25KB")
            .unwrap()
            .unwrap_err();
    assert_eq!(refused.status, 413);
}

// ───────────────────────── the config-file problem ─────────────────────────

#[test]
fn one_memory_problem_per_project_workspace() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    let env = no_env();
    let problems = list_config_file_problems(home(), &[ws(&p)], Some(&env), ProblemSet::All);
    let mem: Vec<_> = problems
        .iter()
        .filter(|x| x.kind == ConfigFileKind::Memory)
        .collect();
    assert_eq!(mem.len(), 1);
    let json = mem[0].to_json();
    assert_eq!(json["kind"], "memory");
    assert_eq!(json["scope"], "project");
    assert_eq!(json["name"], "MEMORY.md");
    assert_eq!(
        json["path"],
        format!("{}/MEMORY.md", auto_memory_dir(home(), &p)).as_str()
    );
    assert_eq!(
        json["workspace"],
        serde_json::json!({"id": "ws1", "name": "Proj"})
    );
    assert_eq!(json["projectRoot"], p.as_str());
    assert!(
        mem[0]
            .reason
            .contains("MEMORY.md is 240 lines \u{2014} only the first 200 load")
    );

    let checks = config_file_checks(&problems);
    let row = checks
        .iter()
        .find(|c| c.id == "config-file:memory:ws1")
        .unwrap()
        .to_json();
    assert_eq!(row["label"], "MEMORY.md over its load limit \u{2014} Proj");
    assert_eq!(row["status"], "warn");
    assert_eq!(
        row["link"],
        serde_json::json!({"href": "/ws1/memory", "label": "Open Memory"})
    );
    assert_eq!(row["category"], "config-files");
    // Doesn't mislabel itself as a broken agent/skill, nor hide their ok row.
    assert!(
        checks
            .iter()
            .any(|c| c.id == "config-file:agents-skills" && c.status == "ok")
    );
}

#[test]
fn memory_only_returns_just_the_memory_problem() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    let env = no_env();
    let problems = list_config_file_problems(home(), &[ws(&p)], Some(&env), ProblemSet::MemoryOnly);
    let kinds: Vec<_> = problems.iter().map(|x| x.kind).collect();
    assert_eq!(kinds, [ConfigFileKind::Memory]);
}

#[test]
fn skipped_for_a_customization_workspace() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    let custom = ConfigFileWorkspace {
        project: false,
        ..ws(&p)
    };
    assert_eq!(memory_index_problem(home(), &custom, &no_env()), None);
}

#[test]
fn project_settings_turn_it_off_and_local_true_wins() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    write_settings(&p, "settings.json", r#"{"autoMemoryEnabled":false}"#);
    assert_eq!(is_auto_memory_enabled_for(&p, &no_env()), Ok(false));
    assert_eq!(memory_index_problem(home(), &ws(&p), &no_env()), None);
    write_settings(&p, "settings.local.json", r#"{"autoMemoryEnabled":true}"#);
    assert_eq!(is_auto_memory_enabled_for(&p, &no_env()), Ok(true));
    assert!(memory_index_problem(home(), &ws(&p), &no_env()).is_some());
}

#[test]
fn a_local_auto_memory_directory_skips_it_a_project_one_does_not() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    write_settings(
        &p,
        "settings.local.json",
        r#"{"autoMemoryDirectory":"/tmp/elsewhere"}"#,
    );
    assert_eq!(is_auto_memory_enabled_for(&p, &no_env()), Ok(true));
    assert_eq!(memory_index_problem(home(), &ws(&p), &no_env()), None);

    let (_d2, q) = project();
    write_index(&q, index_lines(240).as_bytes());
    write_settings(
        &q,
        "settings.json",
        r#"{"autoMemoryDirectory":"/tmp/elsewhere"}"#,
    );
    assert!(memory_index_problem(home(), &ws(&q), &no_env()).is_some());
}

#[test]
fn skipped_when_claude_code_disable_auto_memory_is_set() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    let off = HashMap::from([("CLAUDE_CODE_DISABLE_AUTO_MEMORY".to_owned(), "1".to_owned())]);
    assert_eq!(is_auto_memory_enabled_for(&p, &off), Ok(false));
    assert_eq!(memory_index_problem(home(), &ws(&p), &off), None);
    let zero = HashMap::from([("CLAUDE_CODE_DISABLE_AUTO_MEMORY".to_owned(), "0".to_owned())]);
    assert_eq!(is_auto_memory_enabled_for(&p, &zero), Ok(true));
}

#[test]
fn a_null_project_settings_file_throws_unless_local_decides() {
    let (_d, p) = project();
    write_index(&p, index_lines(240).as_bytes());
    write_settings(&p, "settings.json", "null");
    assert!(is_auto_memory_enabled_for(&p, &no_env()).is_err());
    // Anything on the way that throws: no problem.
    assert_eq!(memory_index_problem(home(), &ws(&p), &no_env()), None);
    write_settings(&p, "settings.local.json", r#"{"autoMemoryEnabled":true}"#);
    assert_eq!(is_auto_memory_enabled_for(&p, &no_env()), Ok(true));
}

// ─────────────────────── saved memories in the audit ───────────────────────

fn audit_project() -> (tempfile::TempDir, String) {
    let (d, p) = project();
    write_memory(
        &p,
        "MEMORY.md",
        "- [Style](style.md) \u{2014} how to write\n".as_bytes(),
    );
    write_memory(
        &p,
        "style.md",
        b"---\nname: Style\ndescription: how to write\ntype: feedback\n---\n\nBe terse. Sacrifice grammar for concision.\n",
    );
    (d, p)
}

#[test]
fn audits_memory_files_as_memory_sources() {
    let (_d, p) = audit_project();
    let report = prompt_audit::audit_workspace_prompts(home(), &p).unwrap();
    assert!(report.had_sources);
    let f: Vec<_> = report
        .findings
        .iter()
        .filter(|x| x.found.pattern == Pattern::WritingStyle)
        .collect();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].source.kind, SourceKind::Memory);
    assert_eq!(f[0].source.name, "style.md");
    // Stale-path checks stay CLAUDE.md-only.
    assert!(report.stale_paths.is_empty());
}

#[test]
fn reads_a_utf16le_memory_with_its_encoding() {
    let (_d, p) = audit_project();
    write_memory(
        &p,
        "u16.md",
        &utf16le(
            "---\nname: U16\ndescription: d\ntype: user\n---\n\nYou are a helpful AI assistant.\n",
        ),
    );
    let report = prompt_audit::audit_workspace_prompts(home(), &p).unwrap();
    assert!(
        report
            .findings
            .iter()
            .any(|x| x.source.name == "u16.md" && x.found.pattern == Pattern::LegacyPersona)
    );
}

#[test]
fn skips_memories_when_auto_memory_is_off() {
    let (_d, p) = audit_project();
    write_settings(&p, "settings.local.json", r#"{"autoMemoryEnabled":false}"#);
    let report = prompt_audit::audit_workspace_prompts(home(), &p).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|x| x.source.kind == SourceKind::Memory)
    );
    assert!(!report.had_sources);
}
