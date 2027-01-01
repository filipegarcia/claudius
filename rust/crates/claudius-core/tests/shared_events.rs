//! GF880: what a tab that connects to a long chat costs, and what each
//! event costs per tab, in bytes allocated. A tab is sent the chat's own
//! events, not copies of them.
#![cfg(unix)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

use claudius_core::paths;
use claudius_core::session::{Session, SessionOptions};
use serde_json::json;

/// Counts the bytes this thread allocates.
struct Counting;

thread_local!(static BYTES: Cell<u64> = const { Cell::new(0) });

fn count(n: usize) {
    let _ = BYTES.try_with(|b| b.set(b.get() + n as u64));
}

// SAFETY: every call goes to `System` as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count(n.saturating_sub(l.size()));
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn allocated<T>(what: &str, f: impl FnOnce() -> T) -> (T, u64) {
    let (from, at) = (BYTES.get(), Instant::now());
    let out = f();
    let n = BYTES.get() - from;
    eprintln!("{what}: {n} bytes, {:?}", at.elapsed());
    (out, n)
}

fn row(i: usize, size: usize) -> String {
    let parent = i.checked_sub(1).map(|p| format!("r{p}"));
    let text = "x".repeat(size);
    let line = json!({"type": "user", "uuid": format!("r{i}"), "parentUuid": parent,
        "timestamp": "2036-01-01T00:00:00.000Z", "message": {"role": "user", "content": text}});
    format!("{line}\n")
}

/// 30 MB of events: just under what a chat keeps.
#[tokio::test]
async fn a_tab_is_sent_the_chats_own_events() {
    const ROWS: usize = 750;
    const SIZE: usize = 40_000;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(paths::set_home_override(root.clone()));
    assert!(paths::set_config_dir_override(root.join(".claude")));
    let cwd = root.join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let cwd = cwd.display().to_string();
    let projects = root.join(".claude/projects");
    let dir = projects.join(paths::sdk_project_dir_name(&cwd));
    std::fs::create_dir_all(&dir).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let file = dir.join(format!("{id}.jsonl"));
    let text: String = (0..ROWS).map(|i| row(i, SIZE)).collect();
    std::fs::write(&file, text).unwrap();
    let s = Session::new(SessionOptions {
        id: Some(id),
        cwd: Some(cwd),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(s.resync_from_disk(), ROWS);

    let (_short, short) = allocated("tail=20", || s.subscribe(Some(20), None));
    let (_first, first) = allocated("every event", || s.subscribe(None, None));
    let (_second, second) = allocated("every event again", || s.subscribe(None, None));

    // One message of 1 MB, sent to three tabs.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap();
    std::io::Write::write_all(&mut f, row(ROWS, 1 << 20).as_bytes()).unwrap();
    let (_, sent) = allocated("1 MB to three tabs", || {
        assert_eq!(s.resync_from_disk(), 1);
    });
    drop((_short, _first, _second));
    tokio::task::yield_now().await;
    std::io::Write::write_all(&mut f, row(ROWS + 1, 1 << 20).as_bytes()).unwrap();
    let (_, alone) = allocated("1 MB to no tab", || {
        assert_eq!(s.resync_from_disk(), 1);
    });

    assert!(short < 1 << 20, "{short}");
    assert!(first < 1 << 20 && second < 1 << 20, "{first} {second}");
    assert!(sent < alone + (1 << 20), "{sent} {alone}");
}
