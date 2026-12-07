//! `rust/parity/native-ui-status.md` must stay in sync with the Playwright
//! specs, the native tests and `rust/TODO.md` (U21c): the native UI's
//! `route_coverage.rs`.
//!
//! The check fails when:
//! - a `tests/e2e/*.spec.ts` has no row, or more than one;
//! - a row names a spec that is gone;
//! - a named native test file doesn't exist, has no tests, or has no `fn` the
//!   row names after `::`;
//! - a `rust/app/crates/*/tests/flow_*.rs` isn't named by any row;
//! - a status isn't `ported` / `covered` / `partial` / `gap` / `todo:<id>` /
//!   `backend` / `web-only`;
//! - a `todo:<id>` isn't an open item (`[ ]`, `[~]`, `[?]` or `[!]`) in
//!   `rust/TODO.md`;
//! - a `ported` row names no `flow_*.rs`, or a `covered` / `partial` row names
//!   no native test;
//! - a row isn't `` | `spec` | `test`; `test` | `status` | H/M/L | note | ``.
//!
//! The specs come from `<repo>/tests/e2e`, or from `NATIVE_UI_STATUS_SPECS`.
//! Par clones have no `tests/`: without the variable the check is skipped, and
//! says so on stderr. A par clone's `rust/TODO.md` can lag the main tree's;
//! `NATIVE_UI_STATUS_TODO` points the check at another copy.
//!
//! Everything below is plain functions over strings and paths (no gpui, no
//! claudius-app types), and it reads nothing outside the repo except the two
//! directories those variables name.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const DOC: &str = "rust/parity/native-ui-status.md";
const TODO: &str = "rust/TODO.md";
const APP_CRATES: &str = "rust/app/crates";
const ROOT_CRATES: &str = "rust/crates/";
const STATUSES: [&str; 6] = ["ported", "covered", "partial", "gap", "backend", "web-only"];
const OPEN: [char; 4] = [' ', '~', '?', '!'];

/// One table row of the doc.
#[derive(Debug)]
struct Row {
    line: usize,
    spec: String,
    tests: Vec<String>,
    status: String,
}

/// The doc's rows, and a problem for each table line that isn't a row.
fn parse_doc(doc: &str) -> (Vec<Row>, Vec<String>) {
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    for (i, raw) in doc.lines().enumerate() {
        let line = i + 1;
        let text = raw.trim();
        if !text.starts_with('|') || text.starts_with("| spec |") || text.starts_with("|---") {
            continue;
        }
        match parse_row(text) {
            Ok((spec, tests, status)) => rows.push(Row {
                line,
                spec,
                tests,
                status,
            }),
            Err(why) => problems.push(format!("line {line}: {why}")),
        }
    }
    (rows, problems)
}

/// `` | `spec` | `a`; `b` | `status` | H | note | `` → (spec, tests, status).
fn parse_row(text: &str) -> Result<(String, Vec<String>, String), String> {
    let inner = text
        .strip_prefix('|')
        .and_then(|t| t.strip_suffix('|'))
        .ok_or("a row starts and ends with `|`")?;
    let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
    let [spec, tests, status, value, _note] = cells[..] else {
        return Err(format!("{} cells, not 5", cells.len()));
    };
    let spec = ticked(spec).ok_or_else(|| format!("spec `{spec}` isn't in backticks"))?;
    let status = ticked(status).ok_or_else(|| format!("status `{status}` isn't in backticks"))?;
    if !matches!(value, "H" | "M" | "L") {
        return Err(format!("value `{value}` isn't H, M or L"));
    }
    let tests = if tests.is_empty() {
        Vec::new()
    } else {
        tests
            .split("; ")
            .map(|t| {
                ticked(t)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("native test `{t}` isn't in backticks"))
            })
            .collect::<Result<_, _>>()?
    };
    Ok((spec.to_owned(), tests, status.to_owned()))
}

/// The text inside one pair of backticks.
fn ticked(cell: &str) -> Option<&str> {
    let inner = cell.strip_prefix('`')?.strip_suffix('`')?;
    (!inner.contains('`')).then_some(inner)
}

/// Each `- [c] **ID**` item of TODO.md and its state.
fn todo_items(todo: &str) -> BTreeMap<String, char> {
    let mut items = BTreeMap::new();
    for line in todo.lines() {
        let Some(rest) = line.trim_start().strip_prefix("- [") else {
            continue;
        };
        let mut chars = rest.chars();
        let (Some(state), Some(']')) = (chars.next(), chars.next()) else {
            continue;
        };
        let Some(rest) = chars.as_str().strip_prefix(" **") else {
            continue;
        };
        let Some(end) = rest.find("**") else {
            continue;
        };
        let id = rest[..end].trim_end_matches(':');
        if is_word(id) {
            items.insert(id.to_owned(), state);
        }
    }
    items
}

fn is_word(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What's wrong with a row's status, if anything.
fn status_problem(status: &str, todo: &BTreeMap<String, char>) -> Option<String> {
    if let Some(id) = status.strip_prefix("todo:") {
        return match todo.get(id) {
            None => Some(format!("`todo:{id}`: no item **{id}** in rust/TODO.md")),
            Some(state) if OPEN.contains(state) => None,
            Some(state) => Some(format!(
                "`todo:{id}`: **{id}** is [{state}] in rust/TODO.md, not open"
            )),
        };
    }
    (!STATUSES.contains(&status)).then(|| {
        format!(
            "status `{status}` isn't ported, covered, partial, gap, todo:<id>, backend or web-only"
        )
    })
}

/// A row's `crate/tests/file.rs[::fn]` as a path under the repo and the fn.
/// Paths are relative to `rust/app/crates/`, or to the repo when they start
/// with `rust/crates/`; only `claudius-*/{tests,src}/…/*.rs` is accepted, so
/// a row can't make the check read outside the crates.
fn test_path<'a>(repo: &Path, entry: &'a str) -> Result<(PathBuf, Option<&'a str>), String> {
    let (file, func) = match entry.split_once("::") {
        Some((file, func)) if is_word(func) => (file, Some(func)),
        Some(_) => return Err(format!("`{entry}`: the fn after `::` isn't a name")),
        None => (entry, None),
    };
    let (base, rel) = match file.strip_prefix(ROOT_CRATES) {
        Some(rel) => (repo.join("rust/crates"), rel),
        None => (repo.join(APP_CRATES), file),
    };
    let parts: Vec<&str> = rel.split('/').collect();
    let well_formed = parts.len() >= 3
        && parts[0].starts_with("claudius-")
        && matches!(parts[1], "tests" | "src")
        && parts
            .last()
            .and_then(|f| f.strip_suffix(".rs"))
            .is_some_and(is_word)
        && parts[..parts.len() - 1].iter().all(|p| {
            p.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        });
    if !well_formed {
        return Err(format!(
            "`{entry}` isn't `claudius-*/tests/*.rs` (or `src/…`, or under `rust/crates/`)"
        ));
    }
    Ok((base.join(rel), func))
}

/// Whether a source file holds a test.
fn has_tests(src: &str) -> bool {
    src.lines().map(str::trim_start).any(|l| {
        l.starts_with("#[test]") || l.starts_with("#[gpui::test") || l.starts_with("#[tokio::test")
    })
}

/// `name` for each `name.spec.ts` directly in `dir`.
fn spec_names(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            Some(name.strip_suffix(".spec.ts")?.to_owned())
        })
        .collect()
}

/// `crate/tests/flow_x.rs` for each flow test under the app crates.
fn flow_tests(crates: &Path) -> BTreeSet<String> {
    let mut flows = BTreeSet::new();
    let Ok(dirs) = std::fs::read_dir(crates) else {
        return flows;
    };
    for krate in dirs.flatten() {
        let name = krate.file_name().to_string_lossy().into_owned();
        let Ok(tests) = std::fs::read_dir(krate.path().join("tests")) else {
            continue;
        };
        for t in tests.flatten() {
            let file = t.file_name().to_string_lossy().into_owned();
            if file.starts_with("flow_") && file.ends_with(".rs") {
                flows.insert(format!("{name}/tests/{file}"));
            }
        }
    }
    flows
}

/// Every problem with the doc, in doc order, then the specs with no row and
/// the flow tests no row names.
fn check(repo: &Path, specs: &Path, doc: &str, todo: &str) -> Vec<String> {
    let (rows, mut problems) = parse_doc(doc);
    let todo = todo_items(todo);
    let specs = spec_names(specs);
    let flows = flow_tests(&repo.join(APP_CRATES));
    let mut lines_of: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut named: Vec<&str> = Vec::new();

    for row in &rows {
        let at = format!("line {} (`{}`)", row.line, row.spec);
        lines_of
            .entry(row.spec.as_str())
            .or_default()
            .push(row.line);
        if !specs.contains(&row.spec) {
            problems.push(format!("{at}: no tests/e2e/{}.spec.ts", row.spec));
        }
        if let Some(why) = status_problem(&row.status, &todo) {
            problems.push(format!("{at}: {why}"));
        }
        for entry in &row.tests {
            let (path, func) = match test_path(repo, entry) {
                Ok(found) => found,
                Err(why) => {
                    problems.push(format!("{at}: {why}"));
                    continue;
                }
            };
            let Ok(src) = std::fs::read_to_string(&path) else {
                problems.push(format!("{at}: `{entry}` doesn't exist"));
                continue;
            };
            if !has_tests(&src) {
                problems.push(format!("{at}: `{entry}` has no tests"));
            }
            if let Some(func) = func
                && !src.contains(&format!("fn {func}("))
            {
                problems.push(format!("{at}: `{entry}`: no `fn {func}(` in the file"));
            }
            named.push(entry.split("::").next().unwrap_or(entry));
        }
        let names_flow = row.tests.iter().any(|t| {
            let file = t.split("::").next().unwrap_or(t);
            flows.contains(file)
        });
        match row.status.as_str() {
            "ported" if !names_flow => {
                problems.push(format!("{at}: `ported` names no tests/flow_*.rs"));
            }
            "covered" | "partial" if row.tests.is_empty() => {
                problems.push(format!("{at}: `{}` names no native test", row.status));
            }
            _ => {}
        }
    }
    for (spec, lines) in &lines_of {
        if lines.len() > 1 {
            problems.push(format!(
                "`{spec}` has {} rows: lines {lines:?}",
                lines.len()
            ));
        }
    }
    for spec in &specs {
        if !lines_of.contains_key(spec.as_str()) {
            problems.push(format!("tests/e2e/{spec}.spec.ts has no row"));
        }
    }
    for flow in &flows {
        if !named.contains(&flow.as_str()) {
            problems.push(format!("rust/app/crates/{flow} isn't named by any row"));
        }
    }
    problems
}

/// "covered 167 · gap 46 · …" over the rows.
fn summary(doc: &str) -> String {
    let (rows, _) = parse_doc(doc);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &rows {
        let status = if row.status.starts_with("todo:") {
            "todo"
        } else {
            row.status.as_str()
        };
        *counts.entry(status).or_default() += 1;
    }
    let parts: Vec<String> = counts.iter().map(|(s, n)| format!("{s} {n}")).collect();
    format!("{} rows: {}", rows.len(), parts.join(" · "))
}

/// The specs dir: `NATIVE_UI_STATUS_SPECS` if set (it must exist), else
/// `<repo>/tests/e2e`, or `None` (skip) when the repo has no specs.
fn specs_dir(repo: &Path, env: Option<OsString>) -> Result<Option<PathBuf>, String> {
    match env {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.is_dir() {
                Ok(Some(dir))
            } else {
                Err(format!(
                    "NATIVE_UI_STATUS_SPECS={}: no such directory",
                    dir.display()
                ))
            }
        }
        None => {
            let dir = repo.join("tests/e2e");
            Ok(dir.is_dir().then_some(dir))
        }
    }
}

fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    root.canonicalize().unwrap_or(root)
}

#[test]
fn native_ui_status_is_current() {
    let repo = repo_root();
    let specs = match specs_dir(&repo, std::env::var_os("NATIVE_UI_STATUS_SPECS")) {
        Ok(Some(dir)) => dir,
        Ok(None) => {
            eprintln!(
                "native_ui_status: SKIPPED, no Playwright specs at {}/tests/e2e (a par clone?). \
                 Set NATIVE_UI_STATUS_SPECS=<dir of *.spec.ts> to check {DOC}.",
                repo.display()
            );
            return;
        }
        Err(why) => panic!("{why}"),
    };
    let doc = std::fs::read_to_string(repo.join(DOC)).expect("read the status doc");
    let todo_path = std::env::var_os("NATIVE_UI_STATUS_TODO")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join(TODO));
    let todo = std::fs::read_to_string(&todo_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", todo_path.display()));
    let problems = check(&repo, &specs, &doc, &todo);
    assert!(
        problems.is_empty(),
        "{DOC} is out of date ({} problems; specs from {}, TODO from {}):\n{}",
        problems.len(),
        specs.display(),
        todo_path.display(),
        problems.join("\n")
    );
    eprintln!("native_ui_status: {}", summary(&doc));
}

// The checker over a temp tree: a passing tree, then one change per failure.

const PASSING_DOC: &str = "\
# Native UI parity

Some prose with a | pipe that isn't a row.

| spec | native test(s) | status | value | note |
|---|---|---|---|---|
| `alpha` | `claudius-x/tests/flow_chat.rs::flows` | `ported` | H |  |
| `beta` | `claudius-x/tests/view.rs::shows_it`; `claudius-x/src/model/tests.rs`; `rust/crates/claudius-client/tests/golden.rs` | `covered` | M | a note |
| `gamma` |  | `todo:U1a` | L |  |
| `delta` |  | `web-only` | L | dev page |
| `epsilon` | `claudius-x/tests/view.rs` | `gap` | L | half of it |
| `eta` |  | `backend` | M |  |
";

const PASSING_TODO: &str = "\
- [ ] **U1** open
  - [~] **U1a** started
  - [?] **U1b:** asked
- [!] **U1c** blocked
- [x] **U2** done
- [-] **U3** dropped
- [ ] **U4 two words** not an id
";

/// Write the temp repo for `doc` plus `extra` files, run the check.
fn run(doc: &str, todo: &str, extra: &[(&str, &str)]) -> Vec<String> {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    let mut files: Vec<(&str, &str)> = vec![
        ("tests/e2e/alpha.spec.ts", "test()"),
        ("tests/e2e/beta.spec.ts", "test()"),
        ("tests/e2e/gamma.spec.ts", "test()"),
        ("tests/e2e/delta.spec.ts", "test()"),
        ("tests/e2e/epsilon.spec.ts", "test()"),
        ("tests/e2e/eta.spec.ts", "test()"),
        ("tests/e2e/global-setup.ts", "setup"),
        (
            "tests/e2e/helpers/mock.spec.ts",
            "nested: not a spec of its own",
        ),
        (
            "rust/app/crates/claudius-x/tests/flow_chat.rs",
            "#[gpui::test]\nasync fn flows(cx: &mut TestAppContext) {}\n",
        ),
        (
            "rust/app/crates/claudius-x/tests/view.rs",
            "#[test]\nfn shows_it() {}\n",
        ),
        (
            "rust/app/crates/claudius-x/src/model/tests.rs",
            "    #[tokio::test]\n    async fn in_source() {}\n",
        ),
        (
            "rust/app/crates/claudius-x/src/lib.rs",
            "#[cfg(test)]\nmod tests;\npub fn shows_it() {}\n",
        ),
        (
            "rust/crates/claudius-client/tests/golden.rs",
            "#[test]\nfn replays() {}\n",
        ),
        (
            "rust/app/crates/claudius-y/tests/rules.rs",
            "#[test]\nfn r() {}\n",
        ),
    ];
    files.extend_from_slice(extra);
    for (rel, body) in files {
        let path = r.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    check(r, &r.join("tests/e2e"), doc, todo)
}

/// The one problem `doc` (the passing doc with `from` → `to`) has.
fn one_problem(from: &str, to: &str) -> String {
    assert!(PASSING_DOC.contains(from), "{from}");
    let problems = run(&PASSING_DOC.replacen(from, to, 1), PASSING_TODO, &[]);
    assert_eq!(problems.len(), 1, "{from} → {to}: {problems:#?}");
    problems.into_iter().next().unwrap()
}

#[test]
fn a_passing_tree_has_no_problems() {
    assert_eq!(run(PASSING_DOC, PASSING_TODO, &[]), Vec::<String>::new());
    assert_eq!(
        summary(PASSING_DOC),
        "6 rows: backend 1 · covered 1 · gap 1 · ported 1 · todo 1 · web-only 1"
    );
}

#[test]
fn every_open_todo_state_passes_and_closed_ones_fail() {
    for id in ["U1", "U1a", "U1b", "U1c"] {
        let p = run(
            &PASSING_DOC.replace("todo:U1a", &format!("todo:{id}")),
            PASSING_TODO,
            &[],
        );
        assert!(p.is_empty(), "{id}: {p:?}");
    }
    let p = one_problem("todo:U1a", "todo:U2");
    assert_eq!(
        p,
        "line 9 (`gamma`): `todo:U2`: **U2** is [x] in rust/TODO.md, not open"
    );
    let p = one_problem("todo:U1a", "todo:U3");
    assert!(
        p.ends_with("**U3** is [-] in rust/TODO.md, not open"),
        "{p}"
    );
    let p = one_problem("todo:U1a", "todo:U9");
    assert_eq!(
        p,
        "line 9 (`gamma`): `todo:U9`: no item **U9** in rust/TODO.md"
    );
    let p = one_problem("todo:U1a", "todo:U4 two words");
    assert!(
        p.ends_with("no item **U4 two words** in rust/TODO.md"),
        "{p}"
    );
    let p = one_problem("todo:U1a", "todo:");
    assert!(p.ends_with("`todo:`: no item **** in rust/TODO.md"), "{p}");
}

#[test]
fn a_spec_with_no_row_or_two_rows_fails() {
    let p = one_problem("| `delta` |  | `web-only` | L | dev page |\n", "");
    assert_eq!(p, "tests/e2e/delta.spec.ts has no row");
    let p = one_problem(
        "| `delta` |  | `web-only` | L | dev page |\n",
        "| `delta` |  | `web-only` | L | dev page |\n| `delta` |  | `gap` | L |  |\n",
    );
    assert_eq!(p, "`delta` has 2 rows: lines [10, 11]");
}

#[test]
fn a_row_for_a_spec_that_is_gone_fails() {
    let p = one_problem(
        "| `epsilon` |",
        "| `zeta` |  | `gap` | M |  |\n| `epsilon` |",
    );
    assert_eq!(p, "line 11 (`zeta`): no tests/e2e/zeta.spec.ts");
}

#[test]
fn a_missing_test_file_a_file_with_no_tests_or_a_missing_fn_fails() {
    let p = one_problem(
        "`claudius-x/tests/view.rs::shows_it`",
        "`claudius-x/tests/nope.rs::shows_it`",
    );
    assert_eq!(
        p,
        "line 8 (`beta`): `claudius-x/tests/nope.rs::shows_it` doesn't exist"
    );
    let p = one_problem("`claudius-x/src/model/tests.rs`", "`claudius-x/src/lib.rs`");
    assert_eq!(p, "line 8 (`beta`): `claudius-x/src/lib.rs` has no tests");
    let p = one_problem("view.rs::shows_it", "view.rs::shows");
    assert_eq!(
        p,
        "line 8 (`beta`): `claudius-x/tests/view.rs::shows`: no `fn shows(` in the file"
    );
    let p = one_problem(
        "`rust/crates/claudius-client/tests/golden.rs`",
        "`rust/crates/claudius-client/tests/gone.rs`",
    );
    assert!(
        p.ends_with("`rust/crates/claudius-client/tests/gone.rs` doesn't exist"),
        "{p}"
    );
}

#[test]
fn a_test_name_outside_the_crates_is_refused() {
    for bad in [
        "../../../etc/passwd.rs",
        "claudius-x/../../../x/tests/a.rs",
        "/abs/claudius-x/tests/a.rs",
        "claudius-x/benches/a.rs",
        "other/tests/a.rs",
        "claudius-x/tests/a.txt",
        "claudius-x/tests/view.rs::",
        "claudius-x/tests/view.rs::a b",
        "rust/crates/../app/tests/a.rs",
        "claudius-x/tests/../../../../etc/a.rs",
        "claudius-x.rs",
        "claudius-x/tests/x.y.rs",
        "claudius-x/tests/a b.rs",
        "claudius-x/tests/view",
    ] {
        let p = one_problem("`claudius-x/tests/view.rs::shows_it`", &format!("`{bad}`"));
        assert!(
            p.starts_with("line 8 (`beta`): `") && p.contains("isn't"),
            "{bad}: {p}"
        );
    }
}

#[test]
fn an_unnamed_flow_test_fails() {
    let flow = "rust/app/crates/claudius-y/tests/flow_orphan.rs";
    let p = run(PASSING_DOC, PASSING_TODO, &[(flow, "#[test]\nfn f() {}\n")]);
    assert_eq!(p, vec![format!("{flow} isn't named by any row")]);
    // Named by a `gap` row is enough.
    let doc = PASSING_DOC.replace(
        "| `epsilon` | `claudius-x/tests/view.rs` |",
        "| `epsilon` | `claudius-y/tests/flow_orphan.rs` |",
    );
    let p = run(&doc, PASSING_TODO, &[(flow, "#[test]\nfn f() {}\n")]);
    assert_eq!(p, Vec::<String>::new());
    // Not a flow test: `flow` without the underscore, or not under tests/.
    let p = run(
        PASSING_DOC,
        PASSING_TODO,
        &[
            (
                "rust/app/crates/claudius-y/tests/flows.rs",
                "#[test]\nfn f() {}\n",
            ),
            (
                "rust/app/crates/claudius-y/src/flow_x.rs",
                "#[test]\nfn f() {}\n",
            ),
            (
                "rust/app/crates/claudius-y/tests/flow_notes.md",
                "#[test]\n",
            ),
        ],
    );
    assert_eq!(p, Vec::<String>::new());
}

#[test]
fn an_unknown_status_fails() {
    let p = one_problem("`covered`", "`coverd`");
    assert_eq!(
        p,
        "line 8 (`beta`): status `coverd` isn't ported, covered, partial, gap, todo:<id>, backend or web-only"
    );
    let p = one_problem("`web-only`", "`web only`");
    assert!(p.contains("status `web only` isn't"), "{p}");
}

#[test]
fn ported_needs_a_flow_test_and_covered_needs_a_test() {
    // The flow test moves to the `gap` row, so it is still named.
    let doc = PASSING_DOC
        .replacen(
            "`claudius-x/tests/flow_chat.rs::flows`",
            "`claudius-x/tests/view.rs`",
            1,
        )
        .replacen(
            "| `epsilon` | `claudius-x/tests/view.rs` |",
            "| `epsilon` | `claudius-x/tests/flow_chat.rs` |",
            1,
        );
    let p = run(&doc, PASSING_TODO, &[]);
    assert_eq!(
        p,
        vec!["line 7 (`alpha`): `ported` names no tests/flow_*.rs"]
    );
    let p = one_problem(
        "`claudius-x/tests/view.rs::shows_it`; `claudius-x/src/model/tests.rs`; `rust/crates/claudius-client/tests/golden.rs`",
        "",
    );
    assert_eq!(p, "line 8 (`beta`): `covered` names no native test");
    let p = one_problem(
        "| `epsilon` | `claudius-x/tests/view.rs` | `gap` |",
        "| `epsilon` |  | `partial` |",
    );
    assert_eq!(p, "line 11 (`epsilon`): `partial` names no native test");
}

#[test]
fn a_malformed_row_fails() {
    for (from, to, why) in [
        (
            "| L | dev page |",
            "| X | dev page |",
            "value `X` isn't H, M or L",
        ),
        ("| L | dev page |", "| L | dev | page |", "6 cells, not 5"),
        (
            "| `delta` |",
            "| delta |",
            "spec `delta` isn't in backticks",
        ),
        (
            "`web-only`",
            "web-only",
            "status `web-only` isn't in backticks",
        ),
        (
            "`claudius-x/src/model/tests.rs`; ",
            "claudius-x/src/model/tests.rs; ",
            "native test `claudius-x/src/model/tests.rs` isn't in backticks",
        ),
        (
            "`claudius-x/src/model/tests.rs`; ",
            "`claudius-x/src/model/tests.rs`, ",
            "isn't in backticks",
        ),
        (
            "dev page |\n",
            "dev page\n",
            "a row starts and ends with `|`",
        ),
        (
            "| `epsilon` | `claudius-x/tests/view.rs` |",
            "| `epsilon` | x |",
            "native test `x` isn't in backticks",
        ),
    ] {
        let doc = PASSING_DOC.replacen(from, to, 1);
        let p = run(&doc, PASSING_TODO, &[]);
        assert!(
            p.iter().any(|m| m.starts_with("line ") && m.contains(why)),
            "{from} → {to}: {p:#?}"
        );
    }
}

#[test]
fn the_specs_dir_comes_from_the_repo_or_the_variable() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    // No tests/e2e and no variable: skip.
    assert_eq!(specs_dir(r, None), Ok(None));
    // The variable wins, and must name a directory.
    let other = r.join("specs");
    std::fs::create_dir_all(&other).unwrap();
    assert_eq!(
        specs_dir(r, Some(other.clone().into())),
        Ok(Some(other.clone()))
    );
    let gone = r.join("gone");
    assert_eq!(
        specs_dir(r, Some(gone.clone().into())),
        Err(format!(
            "NATIVE_UI_STATUS_SPECS={}: no such directory",
            gone.display()
        ))
    );
    // The repo's own.
    std::fs::create_dir_all(r.join("tests/e2e")).unwrap();
    assert_eq!(specs_dir(r, None), Ok(Some(r.join("tests/e2e"))));
    assert_eq!(specs_dir(r, Some(other.clone().into())), Ok(Some(other)));
}
