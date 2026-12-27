//! What a long streaming reply's accessibility nodes cost per delta (U22f2),
//! without a window: the demo's streamed reply, `BENCH_STREAM_X` times over
//! (15 ≈ 12 KB, 60 ≈ 48 KB; both by default), handed to the transcript's
//! [`A11yCache`] one word-sized delta at a time, as the view does while a
//! screen reader is connected. Each delta's thread-CPU time (as
//! `examples/bench.rs`), and the cache's stats.
//!
//! `cargo run --release -p claudius-chat --example a11y_stream` (from
//! rust/app). `BENCH_ROUNDS` repeats each size (default 3).
//! `BENCH_ONE_BLOCK=1` streams the reply inside one `~~~~` fence that
//! never closes, so the open block is the whole reply: since U22f2a a
//! text that is one open fence is split without parsing past its opening
//! line. `BENCH_ONE_BLOCK=list` / `=quote` stream it as one list item (its
//! lines indented under `- `) / one quote (`> ` before each line), and
//! `=items` as a list of many items (`- ` before each line): one open block
//! the parser read whole on each delta until U22f2b split the open part
//! inside lists and quotes. The stats' `parsed` counts the bytes
//! markdown-rs was handed (U22f2c): an open fence's opening line, an open
//! part with the lines that open its containers; `encoded` the AccessKit
//! nodes encoded (U22f2d: a delta inside a list or quote splices its open
//! item or child into the plan, its closed ones not encoded again).

use std::sync::Arc;

use claudius_chat::fixture::DEMO_START_MS;
use claudius_chat::markdown::{A11yCache, Shown};
use claudius_chat::script;
use serde_json::Value;

/// This thread's CPU time, ms.
#[cfg(unix)]
fn cpu_ms() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as f64 * 1000.0 + ts.tv_nsec as f64 / 1e6
}

/// Off unix (no thread CPU clock in `libc`; U21c2w2c), wall time since the
/// first call, ms.
#[cfg(not(unix))]
fn cpu_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i]
}

/// The `text` of every `text_delta` in `v`.
fn deltas(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if o.get("type").and_then(Value::as_str) == Some("text_delta")
                && let Some(t) = o.get("text").and_then(Value::as_str)
            {
                out.push(t.to_owned());
                return;
            }
            o.values().for_each(|c| deltas(c, out));
        }
        Value::Array(a) => a.iter().for_each(|c| deltas(c, out)),
        _ => {}
    }
}

fn main() {
    let (_, stream) = script::demo("live", DEMO_START_MS, 16.0);
    let mut words = Vec::new();
    for line in &stream {
        if let Ok(v) = serde_json::from_str::<Value>(&line.data) {
            deltas(&v, &mut words);
        }
    }
    let sizes: Vec<usize> = match std::env::var("BENCH_STREAM_X")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        Some(x) => vec![x],
        None => vec![15, 60],
    };
    let rounds: usize = std::env::var("BENCH_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    // The text before the reply, and what each line break in it becomes.
    let (start, line_break) = match std::env::var("BENCH_ONE_BLOCK").ok().as_deref() {
        None => ("", "\n"),
        Some("list") => ("- ", "\n  "),
        Some("items") => ("- ", "\n- "),
        Some("quote") => ("> ", "\n> "),
        Some(_) => ("~~~~\n", "\n"),
    };
    for times in sizes {
        for round in 1..=rounds {
            let mut cache = A11yCache::default();
            let mut text = String::from(start);
            let mut ms = Vec::new();
            for _ in 0..times {
                for w in &words {
                    text.push_str(&w.replace('\n', line_break));
                    let shown: Arc<str> = Arc::from(text.as_str());
                    let t = cpu_ms();
                    let plan = cache.get("t:live:0", &shown, Shown::Markdown { math: true });
                    ms.push(cpu_ms() - t);
                    std::hint::black_box(plan);
                }
            }
            let total: f64 = ms.iter().sum();
            ms.sort_by(f64::total_cmp);
            println!(
                "x{times} ({} bytes, {} deltas) round {round}: CPU ms per delta p50/p95/max {:.3}/{:.3}/{:.3}, total {:.0} ms; {:?}",
                text.len(),
                ms.len(),
                pct(&ms, 0.5),
                pct(&ms, 0.95),
                ms.last().copied().unwrap_or(f64::NAN),
                total,
                cache.stats(),
            );
        }
    }
}
