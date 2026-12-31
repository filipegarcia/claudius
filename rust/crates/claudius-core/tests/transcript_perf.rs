//! F03's benchmark (`#[ignore]`): the two transcript routes' work on a
//! generated ~107 MB session, in release mode.
//!
//! ```text
//! CLAUDIUS_TRANSCRIPT_BENCH_DIR=<dir> cargo test --release -p claudius-core \
//!   --test transcript_perf -- --ignored --nocapture --exact bench
//! ```
//!
//! `bench` writes two worlds under the dir (kept for reruns): `compacted`
//! (40 compactions, so the chain the routes return is the last ~3 MB, like
//! the 107 MB real transcript the 23 Nov report timed) and `long` (no
//! compaction: one chain through the whole file). For each it runs every
//! phase in a fresh child process (`phase`), so one phase's freed memory
//! doesn't hide the next one's peak, and prints one line per phase:
//!
//! - `full`: `GET /api/sessions/transcript/:id`'s body, cold, then warm;
//! - `page`: `GET /api/sessions/:id/transcript?limit=50`'s body, cold, then
//!   warm (median of 20), and a page further back (`before=`);
//! - `four`: four cold full loads at once.
//!
//! And for a live chat on that file (GF879), when named in
//! `CLAUDIUS_TRANSCRIPT_BENCH_PHASES`:
//!
//! - `reconnect`: a resync of a file that hasn't changed since the last;
//! - `write`: 20 appends of about 4 KB with a resync after each;
//! - `start`: the permission mode read, then `Session::start`, on a CLI that
//!   exits at once.
//!
//! Peak RSS is sampled every 200 µs (`task_info`) and given above the RSS
//! just before the phase's first call.
#![cfg(target_os = "macos")]

mod common_transcript;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use claudius_core::transcript_cache::Page;
use claudius_core::{paths, sessions_store, transcript};
use serde_json::Value;

const SESSION: &str = "0b1e2a3c-4d5e-4f60-8a7b-9c0d1e2f3a4b";

#[allow(deprecated)] // `mach_task_self`: libc points at the mach2 crate
fn rss() -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::mach_task_basic_info>::zeroed();
    let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
    // SAFETY: `info` is a `mach_task_basic_info` and `count` its size in
    // `natural_t`s, as `task_info` expects.
    let kr = unsafe {
        libc::task_info(
            libc::mach_task_self(),
            libc::MACH_TASK_BASIC_INFO,
            info.as_mut_ptr().cast(),
            &mut count,
        )
    };
    assert_eq!(kr, libc::KERN_SUCCESS);
    // SAFETY: filled in by a successful `task_info`.
    unsafe { info.assume_init() }.resident_size
}

/// Run `f`, sampling RSS; returns its value and the peak above the start.
fn with_peak<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let start = rss();
    let stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(start));
    let sampler = {
        let (stop, peak) = (stop.clone(), peak.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                peak.fetch_max(rss(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_micros(200));
            }
        })
    };
    let out = f();
    peak.fetch_max(rss(), Ordering::Relaxed);
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();
    (out, peak.load(Ordering::Relaxed).saturating_sub(start))
}

/// Counts what is allocated: RSS keeps what an earlier call has freed, so it
/// says nothing about the second read of a file.
struct Counting;
static LIVE: AtomicU64 = AtomicU64::new(0);
static MOST: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call goes to `System` as it came.
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        let live = LIVE.fetch_add(l.size() as u64, Ordering::Relaxed) + l.size() as u64;
        MOST.fetch_max(live, Ordering::Relaxed);
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        LIVE.fetch_sub(l.size() as u64, Ordering::Relaxed);
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, size: usize) -> *mut u8 {
        let live = LIVE.fetch_add(size as u64, Ordering::Relaxed) + size as u64;
        MOST.fetch_max(live - l.size() as u64, Ordering::Relaxed);
        LIVE.fetch_sub(l.size() as u64, Ordering::Relaxed);
        unsafe { std::alloc::System.realloc(p, l, size) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

/// Run `f`; its value and the most memory it had above what was in use.
fn with_heap<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let start = LIVE.load(Ordering::Relaxed);
    MOST.store(start, Ordering::Relaxed);
    let out = f();
    (out, MOST.load(Ordering::Relaxed).saturating_sub(start))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn mib(b: u64) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(f64::total_cmp);
    xs[xs.len() / 2]
}

// ── the routes' work ──

/// `GET /api/sessions/transcript/:id`'s body (lookup included).
fn full() -> String {
    let mut body = String::from(r#"{"messages":"#);
    sessions_store::write_messages_json(SESSION, None, true, &mut body);
    body.push('}');
    body
}

/// `GET /api/sessions/:id/transcript?limit=50[&before=]`'s body, and the
/// first message's uuid (for the next `before`).
fn page(before: Option<&str>) -> (String, Option<String>) {
    let Page::Found { messages, has_more } =
        sessions_store::messages_page(SESSION, None, true, before, 50.0)
    else {
        panic!("before not found");
    };
    let body = format!(r#"{{"messages":[{messages}],"hasMore":{has_more}}}"#);
    let first = serde_json::from_str::<Value>(&format!("[{messages}]")).unwrap()[0]["uuid"]
        .as_str()
        .map(str::to_owned);
    (body, first)
}

fn transcript_file() -> PathBuf {
    let dir = std::env::var("CLAUDIUS_TRANSCRIPT_BENCH_WORLD").unwrap();
    PathBuf::from(dir).join(format!("config/projects/-bench/{SESSION}.jsonl"))
}

/// A world holding a copy of `src` (hard-linked) as the bench session.
fn world_of(root: &Path, name: &str, src: &Path) -> PathBuf {
    let world = root.join(name);
    let file = world.join(format!("config/projects/-bench/{SESSION}.jsonl"));
    if !file.exists() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::hard_link(src, &file)
            .or_else(|_| std::fs::copy(src, &file).map(drop))
            .unwrap();
    }
    world
}

fn world(root: &Path, name: &str, shape: &common_transcript::Shape) -> PathBuf {
    let world = root.join(name);
    let file = world.join(format!("config/projects/-bench/{SESSION}.jsonl"));
    if !file.exists() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let tmp = file.with_extension("tmp");
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp).unwrap());
        let w = common_transcript::realistic(shape, &mut out).unwrap();
        drop(out);
        std::fs::rename(&tmp, &file).unwrap();
        eprintln!(
            "{name}: wrote {} lines, {:.1} MB",
            w.lines,
            w.bytes as f64 / 1e6
        );
    }
    world
}

#[test]
#[ignore = "benchmark: run in release with CLAUDIUS_TRANSCRIPT_BENCH_DIR"]
fn bench() {
    let Ok(root) = std::env::var("CLAUDIUS_TRANSCRIPT_BENCH_DIR") else {
        panic!("set CLAUDIUS_TRANSCRIPT_BENCH_DIR");
    };
    let root = PathBuf::from(root);
    let target = 107_000_000;
    let worlds = [
        ("compacted", common_transcript::Shape::new(7, target, 41)),
        ("long", common_transcript::Shape::new(11, target, 1)),
        // Fewer messages after the last compaction than a chat buffers.
        ("live", common_transcript::Shape::new(13, target, 161)),
    ];
    let mut runs: Vec<(String, PathBuf)> = worlds
        .iter()
        .map(|(name, shape)| (name.to_string(), world(&root, name, shape)))
        .collect();
    // `name=path;…`: other transcripts to time (F01's synthetic world).
    if let Ok(extra) = std::env::var("CLAUDIUS_TRANSCRIPT_BENCH_FILES") {
        for pair in extra.split(';').filter(|p| !p.is_empty()) {
            let (name, src) = pair.split_once('=').unwrap();
            runs.push((name.to_owned(), world_of(&root, name, Path::new(src))));
        }
    }
    let phases = std::env::var("CLAUDIUS_TRANSCRIPT_BENCH_PHASES")
        .unwrap_or_else(|_| "same,full,page,four".into());
    let exe = std::env::current_exe().unwrap();
    for (name, world) in &runs {
        for phase in phases.split(',') {
            let out = std::process::Command::new(&exe)
                .args(["--ignored", "--nocapture", "--exact", "phase"])
                .env("CLAUDIUS_TRANSCRIPT_BENCH_WORLD", world)
                .env("CLAUDIUS_TRANSCRIPT_BENCH_PHASE", phase)
                .env(
                    "HOME",
                    world.join(format!("home-{}-{phase}", std::process::id())),
                )
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines().filter(|l| l.starts_with("RESULT ")) {
                println!("{name:9} {}", &line[7..]);
            }
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

/// A live chat's phases, on a copy of the world's transcript in a HOME and
/// repository of its own.
fn live(world: &Path, phase: &str) {
    use claudius_core::session::{Session, SessionOptions};
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    assert!(home.starts_with(world), "a HOME of its own");
    let config = home.join(".claude");
    let repo = home.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status();
    assert!(git.unwrap().success());
    let cwd = repo.canonicalize().unwrap().display().to_string();
    assert!(paths::set_config_dir_override(config.clone()));
    let dir = config
        .join("projects")
        .join(paths::sdk_project_dir_name(&cwd));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{SESSION}.jsonl"));
    let src = world.join(format!("config/projects/-bench/{SESSION}.jsonl"));
    std::fs::copy(src, &file).unwrap();
    let size = std::fs::metadata(&file).unwrap().len() as f64 / 1e6;
    let mut opts = SessionOptions {
        id: Some(SESSION.into()),
        resume: Some(SESSION.into()),
        cwd: Some(cwd.clone()),
        ..Default::default()
    };
    opts.runtime.claude_bin = Some("/usr/bin/true".into());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _in = rt.enter();
    let s = Session::new(opts).unwrap();
    if phase == "start" {
        let t = Instant::now();
        let ((), peak) = with_heap(|| {
            let _ = claudius_core::session_manager::last_recorded_permission_mode_at(SESSION, &cwd);
            rt.block_on(s.start());
            s.resync_from_disk();
        });
        println!(
            "RESULT start  file {size:.1} MB  mode, start and first stream {:.0} ms  heap +{:.0} MiB",
            ms(t.elapsed()),
            mib(peak)
        );
        return;
    }
    let first = s.resync_from_disk();
    let again = s.resync_from_disk();
    if phase == "reconnect" {
        let (_, peak) = with_heap(|| s.resync_from_disk());
        let took = (0..10).map(|_| {
            let t = Instant::now();
            s.resync_from_disk();
            ms(t.elapsed())
        });
        println!(
            "RESULT reconnect  file {size:.1} MB  {first} messages, {again} sent again  {:.1} ms  heap +{:.0} MiB",
            median(took.collect()),
            mib(peak)
        );
        return;
    }
    let messages = sessions_store::messages(SESSION, Some(&cwd), true);
    let mut parent = messages.last().unwrap()["uuid"]
        .as_str()
        .unwrap()
        .to_owned();
    drop(messages);
    let (mut took, mut peaks) = (Vec::new(), Vec::new());
    for n in 0..20 {
        let uuid = format!("00000000-0000-4000-8000-{n:012}");
        let line = serde_json::json!({
            "type": if n % 2 == 0 { "user" } else { "assistant" },
            "uuid": uuid, "parentUuid": parent, "sessionId": SESSION,
            "timestamp": format!("2036-01-01T00:00:{n:02}.000Z"),
            "message": {"role": "user", "content": "x".repeat(4000)},
        });
        parent = uuid;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes()).unwrap();
        drop(f);
        let t = Instant::now();
        peaks.push(with_heap(|| assert!(s.resync_from_disk() >= 1)).1);
        took.push(ms(t.elapsed()));
    }
    println!(
        "RESULT write  file {size:.1} MB  {again} sent again  per write {:.1} ms  heap +{:.0} MiB",
        median(took),
        mib(peaks.into_iter().max().unwrap())
    );
}

#[test]
#[ignore = "one benchmark phase, spawned by `bench`"]
fn phase() {
    let (Ok(world), Ok(phase)) = (
        std::env::var("CLAUDIUS_TRANSCRIPT_BENCH_WORLD"),
        std::env::var("CLAUDIUS_TRANSCRIPT_BENCH_PHASE"),
    ) else {
        return;
    };
    if ["reconnect", "write", "start"].contains(&phase.as_str()) {
        return live(Path::new(&world), &phase);
    }
    assert!(paths::set_config_dir_override(
        Path::new(&world).join("config")
    ));
    let size = std::fs::metadata(transcript_file()).unwrap().len();
    match phase.as_str() {
        "same" => {
            // The routes' answers equal the `Value` pipeline's, and the
            // pages, walked back with `before=`, add up to the full list.
            let bytes = std::fs::read(transcript_file()).unwrap();
            let want =
                transcript::reference_session_messages(&String::from_utf8_lossy(&bytes), true);
            let want = claudius_agent::js::stringify(&Value::Array(want));
            let got = full();
            assert_eq!(got.len(), want.len() + 13);
            assert!(
                got == format!(r#"{{"messages":{want}}}"#),
                "full load differs"
            );
            let mut pages = Vec::new();
            let mut before: Option<String> = None;
            loop {
                let Page::Found { messages, has_more } =
                    sessions_store::messages_page(SESSION, None, true, before.as_deref(), 50.0)
                else {
                    panic!("before not found");
                };
                let (_, first) = page(before.as_deref());
                pages.push(messages);
                if !has_more {
                    break;
                }
                before = first;
            }
            pages.reverse();
            let walked = format!(
                "[{}]",
                pages
                    .iter()
                    .filter(|p| !p.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(",")
            );
            assert!(walked == want, "pages differ");
            println!(
                "RESULT same  {} messages in {} pages, {:.2} MB: equal to the Value pipeline",
                serde_json::from_str::<Vec<Value>>(&want).unwrap().len(),
                pages.len(),
                want.len() as f64 / 1e6
            );
        }
        "full" => {
            let t = Instant::now();
            let (body, peak) = with_peak(full);
            let cold = t.elapsed();
            let warm: Vec<f64> = (0..5)
                .map(|_| {
                    let t = Instant::now();
                    let b = full();
                    assert_eq!(b.len(), body.len());
                    ms(t.elapsed())
                })
                .collect();
            println!(
                "RESULT full  file {:.1} MB  body {:.2} MB  cold {:.0} ms  warm {:.1} ms  peak +{:.0} MiB",
                size as f64 / 1e6,
                body.len() as f64 / 1e6,
                ms(cold),
                median(warm),
                mib(peak)
            );
        }
        "page" => {
            let t = Instant::now();
            let ((body, first), peak) = with_peak(|| page(None));
            let cold = t.elapsed();
            let warm: Vec<f64> = (0..20)
                .map(|_| {
                    let t = Instant::now();
                    let (b, _) = page(None);
                    assert_eq!(b, body);
                    ms(t.elapsed())
                })
                .collect();
            let t = Instant::now();
            let (older, _) = page(first.as_deref());
            let back = t.elapsed();
            println!(
                "RESULT page  body {:.0} KB  cold {:.0} ms  warm {:.2} ms  before= {:.2} ms ({:.0} KB)  peak +{:.0} MiB",
                body.len() as f64 / 1e3,
                ms(cold),
                median(warm),
                ms(back),
                older.len() as f64 / 1e3,
                mib(peak)
            );
        }
        "four" => {
            let t = Instant::now();
            let (lens, peak) = with_peak(|| {
                let hs: Vec<_> = (0..4).map(|_| std::thread::spawn(full)).collect();
                hs.into_iter()
                    .map(|h| h.join().unwrap().len())
                    .collect::<Vec<_>>()
            });
            assert!(lens.windows(2).all(|w| w[0] == w[1]));
            println!(
                "RESULT four  cold x4 {:.0} ms  peak +{:.0} MiB",
                ms(t.elapsed()),
                mib(peak)
            );
        }
        other => panic!("unknown phase {other}"),
    }
}
