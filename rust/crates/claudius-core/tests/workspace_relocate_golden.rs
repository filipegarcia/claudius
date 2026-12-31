//! `workspace_relocate.rs` (G09), replayed against what
//! `rust/scripts/workspace-relocate-golden.mjs` recorded from the real
//! `lib/server/workspace-relocate.ts` (`tests/fixtures/workspace_relocate_golden.json`,
//! its `core` scenarios): each scenario's setup ops and calls in order on a
//! fresh world (a temp root with `$ROOT/home` as the home dir), checking
//! each call's result or thrown error (name, message) as JSON text, and
//! every watched path it changed (kind, mode, UTF-8 text or bytes, symlink
//! target, and a `.claudius.db` as a dump of its tables). A scenario that
//! needs enforced permissions runs only where a `chmod 0` directory is
//! unreadable. Where the TS outcome follows the order a folder lists its
//! entries in, the want is the one for this disk's order ([`want_here`]).
//!
//! The route groups of the same fixture replay on the real binary in
//! `claudius-server/tests/workspace_relocate.rs`.
#![cfg(unix)]

#[path = "common_wsrel/mod.rs"]
mod common_wsrel;

use std::collections::BTreeMap;
use std::path::PathBuf;

use claudius_core::db;
use claudius_core::workspace_relocate as reloc;
use claudius_core::{js_string, paths};
use common_wsrel::{World, changes, perm_enforced, runs_here, str_of};
use serde_json::{Value, json};

/// "sidecar shapes"' S8: a sidecar holding `a.txt` and the FIFO `pipe`,
/// merged into a folder already in the new project dir.
const S8_OLD: &str = "home/.claude/projects/-wsrel-side-old/aaaaaaa8-0000-4000-8000-000000000008";
const S8_NEW: &str = "home/.claude/projects/-wsrel-side-new/aaaaaaa8-0000-4000-8000-000000000008";

/// A recorded call's `changes`, as the TS leaves them on this disk.
///
/// Node's `fs.cp` (`copyDir`) copies a folder's entries in the order
/// `opendir` reads them (unsorted, where `fs.readdir` goes through libuv's
/// `scandir`, which sorts) and stops at the first one it can't copy. In
/// "sidecar shapes" the copy of S8's sidecar fails on the FIFO. The
/// recording's APFS volume lists `pipe` before `a.txt` (APFS keeps a
/// folder's entries in name-hash order, case-sensitive or not), so nothing
/// was copied first. ext4 (hash order, seeded per filesystem: CI's ubuntu
/// runner) or HFS+ (name order) can list `a.txt` first, and then the TS
/// copies it into the new sidecar before failing: the recorder with its
/// root on an HFS+ image records exactly that one entry more. The port's
/// copy walks the same `read_dir` order, so the want follows this disk's.
///
/// Called before the call runs: it reads the tree and the listing the
/// call's copy will walk.
fn want_here(w: &World, name: &str, args: &[Value], want: &Value) -> Value {
    let merges_s8 = name == "sidecar shapes"
        && *args
            == [
                json!("relocate"),
                json!("/wsrel/side/old"),
                json!("/wsrel/side/new"),
            ];
    if !merges_s8 {
        return want.clone();
    }
    let listed: Vec<String> = std::fs::read_dir(w.path(S8_OLD))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    copied_before_fifo(want, &w.snapshot(&[]), &listed)
}

/// `want` with S8's new sidecar holding the files `copyDir` reaches before
/// the FIFO when its folder lists `listed` (each as the copy leaves it: the
/// source's text and mode), and none of the others.
fn copied_before_fifo(want: &Value, before: &BTreeMap<String, Value>, listed: &[String]) -> Value {
    let entry = |n: &str| {
        before
            .get(&format!("{S8_OLD}/{n}"))
            .unwrap_or_else(|| panic!("S8's sidecar lists {n}, not in the snapshot"))
    };
    let fifo = listed
        .iter()
        .position(|n| entry(n)["kind"] == "fifo")
        .expect("S8's sidecar holds a FIFO");
    let copies = |n: &String| format!("{S8_NEW}/{n}");
    for n in listed {
        // Only a merge into an empty folder is modelled.
        assert!(
            !before.contains_key(&copies(n)),
            "{n} is already in S8's new sidecar"
        );
    }
    let mut out: Vec<Value> = want
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| !listed.iter().any(|n| c[0] == copies(n)))
        .cloned()
        .collect();
    for n in &listed[..fifo] {
        assert_eq!(entry(n)["kind"], "file", "{n}: only files are modelled");
        out.push(json!([copies(n), entry(n)]));
    }
    out.sort_by(|a, b| {
        str_of(&a[0])
            .encode_utf16()
            .cmp(str_of(&b[0]).encode_utf16())
    });
    Value::Array(out)
}

/// One recorded call: its result, or what it threw as `{name, message}`.
fn call(w: &World, args: &[Value]) -> (&'static str, Value) {
    let arg = |i: usize| w.abs(str_of(&args[i]));
    let got = match str_of(&args[0]) {
        "list" => {
            // `{live: [...]}`: the recorder's `isLive`; `{live: null}` is
            // `{}` (opts without `isLive`), and no third argument at all is
            // the plain call.
            let live: Option<Vec<String>> = args.get(2).map(|o| {
                o["live"]
                    .as_array()
                    .map(|a| a.iter().map(|v| str_of(v).to_owned()).collect())
                    .unwrap_or_default()
            });
            let is_live = move |id: &str| live.as_ref().is_some_and(|l| l.iter().any(|x| x == id));
            // `{live: null}` is the TS `{}`: no `isLive`, so no filter —
            // the same as no third argument at all.
            let opts: Option<&dyn Fn(&str) -> bool> = match args.get(2) {
                Some(o) if !o["live"].is_null() => Some(&is_live),
                _ => None,
            };
            reloc::list_workspace_session_ids(&arg(1), opts)
                .map(|ids| Value::Array(ids.iter().map(reloc::SessionKey::to_json).collect()))
        }
        "relocate" => {
            reloc::relocate_workspace_sessions(&arg(1), &arg(2)).map(|r| Value::Object(r.to_json()))
        }
        other => panic!("unknown call {other}"),
    };
    match got {
        Ok(v) => ("result", w.deep_rel(&v)),
        Err(t) => (
            "threw",
            json!({"name": t.name(), "message": w.rel(t.message())}),
        ),
    }
}

/// Every root a scenario's calls and `sql` ops name: their cached DB
/// handles are closed around it (the recorder's `closeAll()`).
fn roots_of(w: &World, sc: &Value) -> Vec<String> {
    let mut roots = Vec::new();
    for st in sc["steps"].as_array().unwrap() {
        if let Some(args) = st["call"].as_array() {
            // The call's roots; a `list`'s third argument is its options.
            roots.extend(args[1..].iter().filter_map(Value::as_str).map(|a| w.abs(a)));
        }
        for op in st["setup"].as_array().into_iter().flatten() {
            if let Some(r) = op["root"].as_str() {
                roots.push(w.abs(r));
            }
        }
    }
    roots
}

/// The replay, in one test: `homedir()` can be pinned only once per binary.
#[test]
fn core_scenarios_match_the_ts() {
    // The recorder ran under umask 022.
    unsafe { libc::umask(0o022) };
    let w = World::new();
    assert!(paths::set_home_override(PathBuf::from(format!(
        "{}/home",
        w.root
    ))));
    let perm = perm_enforced();
    let fx = common_wsrel::fixture();
    let (mut ran, mut calls) = (0, 0);
    for sc in fx["core"].as_array().unwrap() {
        if !runs_here(sc, perm) {
            continue;
        }
        let name = str_of(&sc["name"]);
        let roots = roots_of(&w, sc);
        for r in &roots {
            db::close_db(r);
        }
        w.build(&[]);
        let mut prev = w.snapshot(&[]);
        for (i, st) in sc["steps"].as_array().unwrap().iter().enumerate() {
            if let Some(ops) = st["setup"].as_array() {
                for op in ops {
                    w.apply(op);
                }
                continue;
            }
            let args = st["call"].as_array().unwrap();
            let want_changes = want_here(&w, name, args, &st["changes"]);
            let memories = w.memories();
            let (key, got) = call(&w, args);
            w.memory_as_recorded(&memories);
            let want = st
                .get(key)
                .unwrap_or_else(|| panic!("{name} #{i} {args:?}: got {key} {got}, want {st}"));
            // As JSON text: `JSON.stringify` prints 2**53 as an integer.
            let (got, want) = (js_string::stringify(&got), js_string::stringify(want));
            assert_eq!(got, want, "{name} #{i} {args:?}: {key} differs");
            let cur = w.snapshot(&[]);
            let ch = changes(&prev, &cur);
            assert_eq!(
                ch,
                want_changes,
                "{name} #{i} {args:?}: changes differ\n got: {}\nwant: {}",
                serde_json::to_string_pretty(&ch).unwrap(),
                serde_json::to_string_pretty(&want_changes).unwrap()
            );
            prev = cur;
            calls += 1;
        }
        for r in &roots {
            db::close_db(r);
        }
        ran += 1;
    }
    assert!(
        ran >= 14 && calls >= 60,
        "only {ran} scenarios ({calls} calls) ran"
    );
    eprintln!("{ran} scenarios, {calls} calls replayed");
}

/// [`copied_before_fifo`] on both listing orders of S8's sidecar (no disk:
/// the replay above sees only the order its own disk gives). APFS's,
/// `pipe` first, gives the recording back. `a.txt` first (CI's ext4, an
/// HFS+ image) adds its copy to the new sidecar, right after the moved
/// transcript, as CI's ubuntu run and the TS recorded on HFS+ both left
/// it. A recording made on such a disk, replayed on APFS, drops it again.
#[test]
fn the_fifo_merge_follows_the_listing_order() {
    let fx = common_wsrel::fixture();
    let sc = fx["core"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "sidecar shapes")
        .unwrap();
    let st = sc["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s.get("call").is_some())
        .unwrap();
    let want = &st["changes"];
    let a_txt = json!({"kind": "file", "mode": 420, "text": "a\n"});
    let before = BTreeMap::from([
        (format!("{S8_OLD}/a.txt"), a_txt.clone()),
        (
            format!("{S8_OLD}/pipe"),
            json!({"kind": "fifo", "mode": 420}),
        ),
    ]);
    let order = |names: [&str; 2]| names.map(str::to_owned);

    let apfs = copied_before_fifo(want, &before, &order(["pipe", "a.txt"]));
    assert_eq!(apfs, *want);

    let name_order = copied_before_fifo(want, &before, &order(["a.txt", "pipe"]));
    let mut expected = want.as_array().unwrap().clone();
    let transcript = expected
        .iter()
        .position(|c| c[0] == format!("{S8_NEW}.jsonl"))
        .unwrap();
    expected.insert(transcript + 1, json!([format!("{S8_NEW}/a.txt"), a_txt]));
    assert_eq!(name_order, Value::Array(expected));

    let back = copied_before_fifo(&name_order, &before, &order(["pipe", "a.txt"]));
    assert_eq!(back, *want);
}
