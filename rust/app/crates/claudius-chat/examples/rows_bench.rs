//! The row builder alone, no GPUI (U05t, U05w): what `RowBuilder` keeps
//! between builds and what a reply's events cost it at 10k rows.
//!
//! On the U00a spike's synthetic history (`BENCH_EVENTS`, 22000 ≈ 10k
//! rows), then a prompt and two streamed replies (prose, then thinking, a
//! tool call and text, its result, the turn's end), through
//! [`FixtureTranscripts`] and its change hints:
//!
//! - **memory:** the bytes the builder holds after a build once its
//!   transcript is dropped (its memo of every message and row, and its
//!   text cache), counted by a global allocator;
//! - **full walk:** a build of an unchanged state (`Changed::Everything`:
//!   every message compared with the memo's), `BENCH_WALKS` times;
//! - **per event:** each held-back event's `RowBuilder::update` (thread
//!   CPU), by event, and how many were full builds.
//!
//! `cargo run --release -p claudius-chat --example rows_bench` (from
//! rust/app).

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicIsize, Ordering};

use claudius_chat::TranscriptSource as _;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{RowBuilder, Updated, ViewOptions};
use claudius_chat::script::{self, Script};
use claudius_chat::source::Changed;

/// The heap bytes allocated and not yet freed.
static LIVE: AtomicIsize = AtomicIsize::new(0);

struct Counting;

// SAFETY: every call forwards to `System` with the caller's arguments; the
// counter only reads the layouts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `alloc` / `realloc` with `layout`.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as `GlobalAlloc::realloc` requires, forwarded.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_add(
                new_size as isize - layout.size() as isize,
                Ordering::Relaxed,
            );
        }
        p
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn live() -> isize {
    LIVE.load(Ordering::Relaxed)
}

/// This thread's CPU time, ms.
fn cpu_ms() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as f64 * 1000.0 + ts.tv_nsec as f64 / 1e6
}

fn load() -> String {
    let mut l = [0f64; 3];
    // SAFETY: `l` holds the 3 samples asked for.
    let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
    if n < 3 {
        return "?".into();
    }
    format!("{:.1}/{:.1}/{:.1}", l[0], l[1], l[2])
}

fn stats(mut ms: Vec<f64>) -> String {
    ms.sort_by(f64::total_cmp);
    let at = |p: f64| {
        if ms.is_empty() {
            f64::NAN
        } else {
            ms[((ms.len() - 1) as f64 * p).round() as usize]
        }
    };
    format!(
        "n {}, p50/p95/max {:.3}/{:.3}/{:.3} ms",
        ms.len(),
        at(0.5),
        at(0.95),
        ms.last().copied().unwrap_or(f64::NAN)
    )
}

/// A short name for an event line: its message type, and a stream
/// event's type.
fn label(line: &EventLine) -> String {
    let v: serde_json::Value = serde_json::from_str(&line.data).unwrap_or_default();
    let m = &v["message"];
    let ty = m["type"].as_str().or(v["type"].as_str()).unwrap_or("?");
    match (m["event"]["type"].as_str(), v["status"].as_str()) {
        (Some(ev), _) => format!("{ty}/{ev}"),
        (None, Some(status)) => format!("{ty}/{status}"),
        _ => ty.to_owned(),
    }
}

fn env(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn main() {
    let events = env("BENCH_EVENTS", 22_000);
    let walks = env("BENCH_WALKS", 30);
    let history = script::synthetic("live", events, DEMO_START_MS);
    let mut s = Script::new("live", DEMO_START_MS + 2e9);
    s.user("Show me the change.").running(true);
    let mut history = history;
    history.extend(s.take());
    let prose = "The view keeps one parsed state per text block, and a delta appends to it \
                 instead of parsing the message again. "
        .repeat(4);
    s.stream("msg_bench_1", &script::word_chunks(&prose), 16.0);
    s.stream_blocks(
        "msg_bench_2",
        (
            "toolu_bench",
            "Bash",
            serde_json::json!({"command": "cargo test", "description": "Run the tests"}),
        ),
        "toolu_none",
        6,
    );
    s.tool_result("toolu_bench", "test result: ok. 12 passed", false);
    s.result().running(false);
    let stream = s.lines();
    let labels: Vec<String> = stream.iter().map(label).collect();

    let src = FixtureTranscripts::new();
    src.insert_streaming("live", &history, stream);
    let opts = ViewOptions::default();

    // Memory: what the builder keeps once its transcript is gone.
    let base = live();
    let mut b = RowBuilder::default();
    let mut t = None;
    let mut messages = 0;
    src.read("live", &mut |state| {
        messages = state.messages.len();
        t = Some(b.build(state, &opts));
    });
    let t = t.expect("the session");
    let rows = t.rows.len();
    let with_rows = live() - base;
    drop(t);
    let builder = live() - base;
    let mut t = None;
    src.read("live", &mut |state| t = Some(b.build(state, &opts)));
    let mut t = t.expect("the session");
    println!(
        "## rows_bench: {messages} messages, {rows} rows, load {}",
        load()
    );
    println!(
        "##   builder + transcript {:.2} MB; the builder alone (memo, cache) {:.2} MB",
        with_rows as f64 / 1e6,
        builder as f64 / 1e6
    );

    // The full walk over an unchanged state.
    let mut walk = Vec::with_capacity(walks);
    for _ in 0..walks {
        src.read_since("live", None, &mut |state, _, changed| {
            assert_eq!(changed, &Changed::Everything);
            let t0 = cpu_ms();
            b.update(&mut t, state, &opts, changed);
            walk.push(cpu_ms() - t0);
        });
        assert_eq!(b.rebuilt(), 0, "an unchanged state rebuilds nothing");
    }
    println!("##   full walk, unchanged: {}", stats(walk));

    // The reply's events, each read with its hint.
    let mut seen = None;
    src.read_since("live", None, &mut |_, rev, _| seen = Some(rev));
    let mut by_label: BTreeMap<String, (Vec<f64>, usize)> = BTreeMap::new();
    let mut all = Vec::new();
    let mut i = 0;
    while src.advance("live") {
        src.read_since("live", seen, &mut |state, rev, changed| {
            seen = Some(rev);
            let t0 = cpu_ms();
            let built = matches!(b.update(&mut t, state, &opts, changed), Updated::Built(_));
            let ms = cpu_ms() - t0;
            let e = by_label.entry(labels[i].clone()).or_default();
            e.0.push(ms);
            e.1 += usize::from(built);
            all.push(ms);
        });
        i += 1;
    }
    for (name, (ms, built)) in by_label {
        println!("##   {name:<36} full builds {built:>3}, {}", stats(ms));
    }
    let over = all.iter().filter(|&&m| m > 1.0).count();
    println!(
        "##   every event: {}, over 1 ms: {over}; load {}",
        stats(all),
        load()
    );
}
