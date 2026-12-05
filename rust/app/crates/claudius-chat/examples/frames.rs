//! Stream frames drawn the way the app draws them (U05r).
//!
//! `bench.rs` draws in GPUI's test mode: every effect flush that leaves
//! the window dirty draws it (2–3 draws per delta), and background tasks,
//! gpui-base's markdown parser among them, run on the main thread in
//! `run_until_parked`. Here (`BENCH_MODE=prod`, the default) the app runs
//! in production mode on gpui's bench platform (`gpui::bench_platform`:
//! headless windows, gpui's threaded dispatcher, CoreText and the
//! offscreen Metal renderer): a change only schedules a frame, the
//! platform's frame callback draws and presents it once, and the parser
//! runs on a worker thread. `BENCH_MODE=test` runs the same stream the old
//! way, `both` runs both, interleaved.
//!
//! The source is applied on its own thread, as the app's chat machine runs
//! on its runtime: one event every `BENCH_DELTA_MS` (16, the chat's
//! `PUBLISH_EVERY`). The main thread runs its tasks as they arrive and, at
//! each 8.33 ms vsync (120 Hz), has the frame callback draw what's
//! scheduled. What the app has that this doesn't: a display (the vsync is
//! the bench's clock; the scene is rendered offscreen) and icons (the
//! bench context's asset source is empty).
//!
//! Per frame, the main thread's CPU since the frame before: the task polls
//! that led to it, and its draw (render, layout, prepaint, paint) and
//! present; the draw alone is timed too (render to the end of paint). A
//! frame counts as the kind of the last event applied before it: a delta
//! in prose, a delta inside a fenced code block, or any other event (the
//! block's start and stop, the reply's final message, the result).
//!
//! `cargo run --release -p claudius-chat --features bench --example frames`
//! (from rust/app). `BENCH_EVENTS` is the synthetic history's size (20 ≈ 11
//! rows, 2200 ≈ 1k, 22000 ≈ 10k); `BENCH_FENCE` repeats the fenced block's
//! body (1: 40 lines); `BENCH_REPEAT` runs it again; `BENCH_VERBOSE` is
//! the chat's level (an id: `ultra-compact`, …; default `normal`). macOS
//! only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    frames::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the bench draws with Metal's text system: macOS only");
}

#[cfg(target_os = "macos")]
mod frames {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use claudius_chat::TranscriptView;
    use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
    use claudius_chat::script::{self, Script};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, App, AppContext as _, BenchAppContext, BenchMeasurement, Bounds, Context,
        Entity, HeadlessAppContext, IntoElement, ParentElement as _, PlatformHeadlessRenderer,
        Render, Styled as _, Window, WindowBounds, WindowOptions, canvas, div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    /// The streamed reply: prose, a 40-line fenced block, prose.
    const REPLY: &str = r#"Here is the change, with the part that matters in the middle. The view keeps one parsed state per text block, and a delta appends to it instead of parsing the message again.

```rust
/// What a delta did to the rows: only these replies changed, in place.
pub enum Updated {
    /// Rebuilt from scratch: the rows before, for the splice.
    Built(Transcript),
    /// Patched: the rows that changed, by index.
    Rows(Vec<usize>),
}

impl RowBuilder {
    /// Brings `transcript` up to date with `state`, rebuilding only the
    /// rows of the messages `changed` names when it can.
    pub fn update(
        &mut self,
        transcript: &mut Transcript,
        state: &ChatState,
        opts: &ViewOptions,
        changed: &Changed,
    ) -> Updated {
        let Changed::Messages(ix) = changed else {
            return Updated::Built(self.rebuild(transcript, state, opts));
        };
        let mut rows = Vec::with_capacity(ix.len());
        for &i in ix {
            let Some(m) = state.messages.get(i) else {
                return Updated::Built(self.rebuild(transcript, state, opts));
            };
            match self.patch(transcript, m, opts) {
                Some(r) => rows.push(r),
                None => return Updated::Built(self.rebuild(transcript, state, opts)),
            }
        }
        rows.sort_unstable();
        rows.dedup();
        Updated::Rows(rows)
    }
}
```

The rest of the list keeps its rows and their measured heights, so the frame after a delta lays out the one growing row and paints what's in view."#;

    /// This thread's CPU time, ms (immune to the machine's load, which only
    /// stretches wall time).
    fn cpu_ms() -> f64 {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid, writable timespec.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        ts.tv_sec as f64 * 1000.0 + ts.tv_nsec as f64 / 1e6
    }

    /// The 1, 5 and 15 minute load averages.
    fn load() -> String {
        let mut l = [0f64; 3];
        // SAFETY: `l` holds the 3 samples asked for.
        let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
        if n < 3 {
            return "?".into();
        }
        format!("{:.1}/{:.1}/{:.1}", l[0], l[1], l[2])
    }

    fn pct(sorted: &[f64], p: f64) -> f64 {
        if sorted.is_empty() {
            return f64::NAN;
        }
        let i = ((sorted.len() - 1) as f64 * p).round() as usize;
        sorted[i]
    }

    fn stats(mut ms: Vec<f64>) -> String {
        ms.sort_by(f64::total_cmp);
        let over = ms.iter().filter(|&&m| m > 8.33).count();
        format!(
            "n {}, p50/p95/p99/max {:.2}/{:.2}/{:.2}/{:.2} ms, over 8.33 ms {:.1}%",
            ms.len(),
            pct(&ms, 0.5),
            pct(&ms, 0.95),
            pct(&ms, 0.99),
            ms.last().copied().unwrap_or(f64::NAN),
            100.0 * over as f64 / ms.len().max(1) as f64,
        )
    }

    /// Where a stream event lands.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Kind {
        /// A `text_delta` in prose.
        Text,
        /// A `text_delta` inside an open code fence.
        Code,
        /// Any other event (the block's start and stop, the result).
        Other,
    }

    /// [`REPLY`] with its fenced block's body `BENCH_FENCE` times over.
    fn reply() -> String {
        let times: usize = std::env::var("BENCH_FENCE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        let open = REPLY.find("```rust\n").expect("the fence") + "```rust\n".len();
        let close = REPLY.rfind("```").expect("the fence's end");
        format!(
            "{}{}{}",
            &REPLY[..open],
            REPLY[open..close].repeat(times.max(1)),
            &REPLY[close..]
        )
    }

    /// The live session: a synthetic history of `events`, a prompt, then
    /// [`reply`] streamed word by word (held back); each held-back event's
    /// [`Kind`].
    fn session(events: usize) -> (Vec<EventLine>, Vec<EventLine>, Vec<Kind>) {
        let mut history = script::synthetic("live", events, DEMO_START_MS);
        let mut s = Script::new("live", DEMO_START_MS + 2e9);
        s.user("Show me the change.").running(true);
        history.extend(s.take());
        let chunks = script::word_chunks(&reply());
        s.stream("msg_frames", &chunks, 16.0);
        s.result().running(false);
        let stream = s.lines();
        let mut kinds = Vec::with_capacity(stream.len());
        let (mut said, mut next) = (String::new(), 0);
        for line in &stream {
            if !line.data.contains("text_delta") {
                kinds.push(Kind::Other);
                continue;
            }
            // Inside a fence when the text so far opened one more than it
            // closed.
            let fences = said.lines().filter(|l| l.starts_with("```")).count();
            kinds.push(if fences % 2 == 1 {
                Kind::Code
            } else {
                Kind::Text
            });
            said.push_str(&chunks[next]);
            next += 1;
        }
        assert_eq!(next, chunks.len(), "one text_delta per chunk");
        (history, stream, kinds)
    }

    /// Thread-CPU stamps of each draw: the probe's render (the draw's
    /// start, under gpui-base's `Root`) and its last child's paint (the
    /// draw's end, before the present).
    #[derive(Default)]
    struct Stamps {
        starts: Vec<f64>,
        ends: Vec<f64>,
    }

    /// The window's view: the transcript, timed.
    struct Probe {
        view: Entity<TranscriptView>,
        stamps: Rc<RefCell<Stamps>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.stamps.borrow_mut().starts.push(cpu_ms());
            let stamps = self.stamps.clone();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.view.clone())
                .child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, _, _| stamps.borrow_mut().ends.push(cpu_ms()),
                    )
                    .size_0(),
                )
        }
    }

    type Opened = (AnyWindowHandle, Entity<Probe>, Rc<RefCell<Stamps>>);

    fn open(cx: &mut App, src: &Arc<FixtureTranscripts>) -> Opened {
        let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
        let stamps = Rc::new(RefCell::new(Stamps::default()));
        let probe_stamps = stamps.clone();
        let (handle, probe) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Default::default(),
                    size: size(px(1280.), px(900.)),
                })),
                focus: false,
                show: false,
                ..Default::default()
            },
            cx,
            move |_, cx| {
                let view = cx.new(|cx| {
                    let mut view = TranscriptView::new(source, "live", ThemeName::Dark, cx);
                    view.set_verbose(level(), cx);
                    view
                });
                cx.new(|_| Probe {
                    view,
                    stamps: probe_stamps,
                })
            },
        )
        .expect("a window");
        (handle, probe, stamps)
    }

    /// One frame: the main thread's CPU since the frame before (the task
    /// polls that led to it, and its draw and present), and its draw alone
    /// (render to the end of paint, `None` when it didn't draw).
    struct Frame {
        /// The kind of the last event applied before it.
        kind: Kind,
        cpu: f64,
        draw: Option<f64>,
        /// The events applied since the frame before.
        events: Vec<usize>,
    }

    struct Run {
        mode: &'static str,
        rows: usize,
        kinds: Vec<Kind>,
        labels: Vec<String>,
        /// `ChatState::on_message` per event (off the main thread in the
        /// app and in production mode).
        apply: Vec<f64>,
        frames: Vec<Frame>,
        load: (String, String),
        markdown: String,
    }

    /// A short name for an event line: its message type, and a stream
    /// event's type.
    fn label(line: &EventLine) -> String {
        let v: serde_json::Value = serde_json::from_str(&line.data).unwrap_or_default();
        let m = &v["message"];
        let ty = m["type"].as_str().or(v["type"].as_str()).unwrap_or("?");
        match m["event"]["type"].as_str() {
            Some(ev) => format!("{ty}/{ev}"),
            None => ty.to_owned(),
        }
    }

    /// `BENCH_VERBOSE`: the level the view shows (default normal).
    fn level() -> claudius_chat::verbose::Verbose {
        std::env::var("BENCH_VERBOSE")
            .ok()
            .and_then(|id| claudius_chat::verbose::Verbose::from_id(&id))
            .unwrap_or_default()
    }

    fn delta_ms() -> f64 {
        std::env::var("BENCH_DELTA_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(16.0)
    }

    /// Production mode: the threaded bench platform. `BenchAppContext`
    /// takes a Criterion `Bencher`, so the run happens inside a one-shot
    /// Criterion benchmark whose measured loop is empty.
    fn prod(events: usize) -> Run {
        let platform = gpui::bench_platform(
            Some(Box::new(|| {
                Ok(Some(
                    Box::new(MetalHeadlessRenderer::new()?) as Box<dyn PlatformHeadlessRenderer>
                ))
            })),
            Arc::new(AppleTextSystem::new()),
        );
        let out_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("frames-criterion")))
            .unwrap_or_else(|| "frames-criterion".into());
        let mut criterion = criterion::Criterion::default()
            .with_measurement(BenchMeasurement::new(criterion::measurement::WallTime))
            .without_plots()
            .output_directory(&out_dir)
            .sample_size(10)
            .nresamples(10)
            .warm_up_time(Duration::from_millis(1))
            .measurement_time(Duration::from_millis(1));
        let mut out = None;
        criterion.bench_function("frames", |b| {
            if out.is_some() {
                b.iter(|| ());
                return;
            }
            let mut cx = BenchAppContext::new(platform.clone(), Some("frames"), b);
            out = Some(prod_run(&mut cx, events));
            cx.bench_iter(|_| ());
            cx.teardown();
        });
        out.expect("the run")
    }

    /// Delivers the frame the window has scheduled, if any, once: a no-op
    /// task keeps `run_until` from waiting for work when there is none, and
    /// the third readiness check (after one task and one frame dispatch)
    /// ends it. (`run_until_idle` would also wait out a parse in flight
    /// and draw its result at once, with no vsync in between.)
    fn vsync(cx: &mut BenchAppContext) {
        cx.foreground_executor().spawn(async {}).detach();
        let mut checks = 0;
        cx.run_until(|| {
            checks += 1;
            (checks >= 3).then_some(())
        });
    }

    fn prod_run(cx: &mut BenchAppContext, events: usize) -> Run {
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
        });
        let (history, stream, kinds) = session(events);
        let labels: Vec<String> = stream.iter().map(label).collect();
        let n = stream.len();
        let src = FixtureTranscripts::new();
        src.insert_streaming("live", &history, stream);
        let src = Arc::new(src);
        let (handle, probe, stamps) = cx.update(|cx| open(cx, &src));
        // An inactive window's frames are throttled (`add_empty_window`
        // activates its window for the same reason).
        cx.update_window(handle, |_, window, _| window.activate_window())
            .expect("the window");
        cx.run_until_idle();
        let view = cx.update(|cx| probe.read(cx).view.clone());
        let rows = cx.update(|cx| view.read(cx).transcript().rows.len());
        let dispatcher = cx.background_executor().dispatcher().clone();
        let threaded = dispatcher.as_threaded().expect("the threaded dispatcher");
        let load0 = load();
        // The transport: each held-back event applied at its time, on its
        // own thread (the app's chat machine runs on its runtime).
        let every = Duration::from_secs_f64(delta_ms() / 1000.0);
        let applied = Arc::new(AtomicUsize::new(0));
        let start = Instant::now() + Duration::from_millis(20);
        let player = {
            let (src, applied) = (src.clone(), applied.clone());
            std::thread::spawn(move || {
                let mut apply = Vec::with_capacity(n);
                for i in 0..n {
                    if let Some(wait) =
                        (start + every * i as u32).checked_duration_since(Instant::now())
                    {
                        std::thread::sleep(wait);
                    }
                    let t = cpu_ms();
                    src.advance("live");
                    apply.push(cpu_ms() - t);
                    applied.store(i + 1, Ordering::Release);
                }
                apply
            })
        };
        // 120 Hz: between vsyncs the main thread runs its tasks as they
        // arrive; at each vsync the frame callback draws what's scheduled.
        let tick = Duration::from_secs_f64(1.0 / 120.0);
        let (mut frames, mut busy, mut seen, mut quiet) = (Vec::new(), 0.0, 0, 0);
        let mut at = start;
        while quiet < 30 {
            at += tick;
            loop {
                let t = cpu_ms();
                if threaded.run_ready_main_tasks() {
                    busy += cpu_ms() - t;
                    continue;
                }
                let now = Instant::now();
                if now >= at {
                    break;
                }
                std::thread::sleep((at - now).min(Duration::from_micros(500)));
            }
            let done = applied.load(Ordering::Acquire);
            let n0 = stamps.borrow().ends.len();
            let t = cpu_ms();
            vsync(cx);
            let cpu = busy + cpu_ms() - t;
            busy = 0.0;
            let s = stamps.borrow();
            let draw = (s.ends.len() > n0).then(|| s.ends[n0] - s.starts[n0]);
            drop(s);
            if draw.is_some() || done > seen {
                frames.push(Frame {
                    kind: done.checked_sub(1).map_or(Kind::Other, |i| kinds[i]),
                    cpu,
                    draw,
                    events: (seen..done).collect(),
                });
            }
            quiet = if done == n && draw.is_none() {
                quiet + 1
            } else {
                0
            };
            seen = done;
        }
        let apply = player.join().expect("the transport");
        let markdown = cx.update(|cx| format!("{:?}", view.read(cx).markdown_stats()));
        cx.update_window(handle, |_, window, _| window.remove_window())
            .ok();
        cx.run_until_idle();
        Run {
            mode: "prod (120 Hz)",
            rows,
            kinds,
            labels,
            apply,
            frames,
            load: (load0, load()),
            markdown,
        }
    }

    /// Test mode, as `bench.rs` measures: apply, `run_until_parked`, then
    /// an explicit draw; each draw is a frame, the first of an event with
    /// the event's apply excepted.
    fn test(events: usize) -> Run {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
        });
        let (history, stream, kinds) = session(events);
        let labels: Vec<String> = stream.iter().map(label).collect();
        let src = FixtureTranscripts::new();
        src.insert_streaming("live", &history, stream);
        let src = Arc::new(src);
        let (handle, probe, stamps) = cx.update(|cx| open(cx, &src));
        let draw = |cx: &mut HeadlessAppContext| {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("the window");
        };
        for _ in 0..4 {
            draw(&mut cx);
        }
        let view = cx.update(|cx| probe.read(cx).view.clone());
        let rows = cx.update(|cx| view.read(cx).transcript().rows.len());
        let load0 = load();
        let (mut frames, mut apply) = (Vec::new(), Vec::new());
        for (i, &kind) in kinds.iter().enumerate() {
            let t = cpu_ms();
            src.advance("live");
            let applied = cpu_ms();
            apply.push(applied - t);
            let n0 = stamps.borrow().ends.len();
            draw(&mut cx);
            let end = cpu_ms();
            let s = stamps.borrow();
            let mut prev = applied;
            for k in n0..s.ends.len().min(s.starts.len()) {
                frames.push(Frame {
                    kind,
                    cpu: s.ends[k] - prev,
                    draw: Some(s.ends[k] - s.starts[k]),
                    events: if k == n0 { vec![i] } else { Vec::new() },
                });
                prev = s.ends[k];
            }
            if let Some(last) = frames.last_mut() {
                last.cpu += end - prev;
            }
        }
        let markdown = cx.update(|cx| format!("{:?}", view.read(cx).markdown_stats()));
        cx.update_window(handle, |_, window, _| window.remove_window())
            .ok();
        Run {
            mode: "test",
            rows,
            kinds,
            labels,
            apply,
            frames,
            load: (load0, load()),
            markdown,
        }
    }

    fn report(run: &Run) {
        println!(
            "## {} mode, {} rows ({}), load {} -> {}",
            run.mode,
            run.rows,
            level().id(),
            run.load.0,
            run.load.1
        );
        for (name, kind) in [
            ("text deltas", Some(Kind::Text)),
            ("code-fence deltas", Some(Kind::Code)),
            (
                "other events (a block's start / stop, the reply's end)",
                Some(Kind::Other),
            ),
            ("all events", None),
        ] {
            let mine = |k: Kind| kind.is_none_or(|want| k == want);
            let events = run.kinds.iter().filter(|&&k| mine(k)).count();
            let frames: Vec<&Frame> = run.frames.iter().filter(|f| mine(f.kind)).collect();
            let drawn: Vec<&&Frame> = frames.iter().filter(|f| f.draw.is_some()).collect();
            if events == 0 {
                continue;
            }
            let total: f64 = frames.iter().map(|f| f.cpu).sum();
            println!(
                "##   {name}: {events} events, {:.2} draws each, main thread {:.2} ms each",
                drawn.len() as f64 / events as f64,
                total / events as f64,
            );
            println!(
                "##     per frame (polls + draw + present): {}",
                stats(drawn.iter().map(|f| f.cpu).collect())
            );
            println!(
                "##     per draw alone: {}",
                stats(drawn.iter().filter_map(|f| f.draw).collect())
            );
            let apply: Vec<f64> = run
                .kinds
                .iter()
                .zip(&run.apply)
                .filter(|(k, _)| mine(**k))
                .map(|(_, a)| *a)
                .collect();
            println!("##     apply (ChatState::on_message): {}", stats(apply));
        }
        let mut slow: Vec<&Frame> = run.frames.iter().collect();
        slow.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        for f in slow.iter().take(3) {
            let what: Vec<&str> = f.events.iter().map(|&i| run.labels[i].as_str()).collect();
            println!("##   slow frame {:.2} ms after {what:?}", f.cpu);
        }
        println!("##   markdown: {}", run.markdown);
    }

    pub fn run() -> anyhow::Result<()> {
        let events: usize = std::env::var("BENCH_EVENTS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(22_000);
        let repeat: usize = std::env::var("BENCH_REPEAT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        let mode = std::env::var("BENCH_MODE").unwrap_or_else(|_| "prod".into());
        for _ in 0..repeat {
            if mode == "test" || mode == "both" {
                report(&test(events));
            }
            if mode == "prod" || mode == "both" {
                report(&prod(events));
            }
        }
        Ok(())
    }
}
