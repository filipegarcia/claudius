//! `writeKeybindings` under concurrent saves (CC 2.1.318 / 2.1.319, main's
//! `d2955de1`): each save writes its own temp file
//! (`.keybindings.json.tmp-<pid>-<n>`, the counter per process) and renames
//! it into place, so overlapping saves never share a temp name, a reader
//! never sees an empty or cut-off file, the last rename wins whole, no temp
//! file is left behind and the file keeps its mode. The single-save cases
//! (EISDIR on the rename, a read-only folder, a symlink written through)
//! are in `skills_hooks_golden`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use claudius_core::keybindings;
use serde_json::{Value, json};

const WRITERS: usize = 8;
const SAVES: usize = 25;
/// Big enough that a truncate-then-write is caught half done.
const PAD: usize = 32 * 1024;

fn body(writer: usize, n: usize) -> Value {
    json!({ "writer": writer, "n": n, "pad": "x".repeat(PAD) })
}

#[test]
fn concurrent_saves_never_tear_or_collide() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().display().to_string();
    let claude = format!("{home}/.claude");
    let file = format!("{claude}/keybindings.json");
    keybindings::write_keybindings(&home, &body(usize::MAX, 0)).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();

    let done = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicUsize::new(0));
    let reader = {
        let (done, reads, file) = (done.clone(), reads.clone(), file.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::Acquire) {
                let text = std::fs::read_to_string(&file).expect("the file is always there");
                let v: Value = serde_json::from_str(&text)
                    .unwrap_or_else(|e| panic!("a torn read ({} bytes): {e}", text.len()));
                assert_eq!(v["pad"].as_str().map(str::len), Some(PAD), "a whole body");
                reads.fetch_add(1, Ordering::Relaxed);
            }
        })
    };
    let writers: Vec<_> = (0..WRITERS)
        .map(|w| {
            let home = home.clone();
            std::thread::spawn(move || {
                for n in 0..SAVES {
                    keybindings::write_keybindings(&home, &body(w, n))
                        .unwrap_or_else(|t| panic!("writer {w} save {n}: {t}"));
                }
            })
        })
        .collect();
    for w in writers {
        w.join().unwrap();
    }
    done.store(true, Ordering::Release);
    reader.join().unwrap();
    assert!(reads.load(Ordering::Relaxed) > 0, "the reader ran");

    // The last rename is some writer's last save, whole.
    let last = keybindings::read_keybindings(&home).unwrap();
    let data = &last["data"];
    assert_eq!(data["n"], json!(SAVES - 1), "{}", data["writer"]);
    assert!(data["writer"].as_u64().unwrap() < WRITERS as u64);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{}\n", serde_json::to_string_pretty(data).unwrap())
    );
    // Every save took the mode of the file it replaced.
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let mut left: Vec<String> = std::fs::read_dir(&claude)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["keybindings.json"], "no temp file left behind");
}

/// GF266: Diagnostics names a file in the web page's flat format, which
/// Claude Code can't read, and not one it can.
#[test]
fn a_flat_file_is_a_problem() {
    use claudius_core::config_file_problems::keybindings_problem;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().to_str().unwrap().to_owned();
    std::fs::create_dir_all(root.path().join(".claude")).unwrap();
    let write = |v| keybindings::write_keybindings(&home, &v).unwrap();
    write(serde_json::json!({"bindings": [{"context": "Chat", "bindings": {"a": null}}]}));
    assert!(keybindings_problem(&home).is_none());
    write(serde_json::json!({"bindings": [{"key": "ctrl+k", "command": "chat:submit"}]}));
    let reason = keybindings_problem(&home).unwrap().reason;
    assert!(reason.contains("old format"), "{reason}");
}
