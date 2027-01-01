//! What the first view shows is read while the window is made (GP24), over
//! the engine in this process (a temporary HOME, the fake CLI), in headless
//! GPUI windows. One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "support/sessions_seed.rs"]
mod sessions_seed;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use claudius_app::chat::TRANSCRIPTS_READ;
use claudius_app::data::{OpenTabsPut, ShellData, Workspace};
use claudius_app::live::TransportShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use futures::executor::block_on;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext};
use gpui_apple::AppleTextSystem;
use sessions_seed::{Spec, project_dir, transcript};
use world::{World, world};

const LIMIT: Duration = Duration::from_secs(30);
/// As long as a window takes to make.
const WINDOW: Duration = Duration::from_millis(1500);
const A: &str = "a24a0000-0000-4000-8000-00000000000a";
const B: &str = "b24b0000-0000-4000-8000-00000000000b";
const C: &str = "c24c0000-0000-4000-8000-00000000000c";

fn seed(ws: &Workspace, n: usize, id: &str, turns: usize) {
    let long = format!("answer of {id} ").repeat(100);
    let turns = vec![("question", long.as_str()); turns];
    let spec = Spec {
        branch: "main",
        turns: &turns,
        ago: Duration::from_secs(600),
    };
    let (text, _) = transcript(&ws.root_path, n, &spec);
    let dir = project_dir(&ws.root_path);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}.jsonl"));
    std::fs::write(path, text.replace("$SESSION_ID", id)).unwrap();
}

fn put_tabs(w: &World, ws: &str, tabs: &[&str], active: &str) {
    let body = OpenTabsPut {
        tabs: Some(tabs.iter().map(|t| (*t).to_owned()).collect()),
        active_id: Some(Some(active.to_owned())),
        pinned: Some(vec![]),
        label_max_width: None,
    };
    block_on(w.data.put_open_tabs(ws, body)).unwrap();
}

/// A start of the app over `w`'s engine, and what it read.
struct Start {
    data: Arc<TransportShellData>,
    transcripts: u64,
    shell: Entity<Shell>,
    cx: &'static mut VisualTestContext,
}

impl Start {
    fn new(w: &World, early: bool, links: &[String]) -> Start {
        let data = Arc::new(TransportShellData::new(w.backend.clone()));
        let transcripts = TRANSCRIPTS_READ.load(Relaxed);
        if early {
            data.load_early();
        }
        std::thread::sleep(WINDOW);
        let app = Box::leak(Box::new(TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        )));
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let (urls, rx) = futures::channel::mpsc::unbounded();
        if !links.is_empty() {
            urls.unbounded_send(links.to_vec()).unwrap();
        }
        let (shell, cx) = app.add_window_view({
            let data = data.clone();
            move |window, cx| {
                let store = LocalStore::in_memory();
                let dark = Appearance::Fixed(ThemeName::Dark);
                let mut shell = Shell::with_store(data, dark, store, window, cx);
                shell.set_deep_links(rx, cx);
                shell
            }
        });
        Start {
            data,
            transcripts,
            shell,
            cx,
        }
    }

    /// Until the chat of `id` is there; each session seen in it before.
    fn shows(&mut self, id: &str) -> Vec<String> {
        let begun = Instant::now();
        let mut seen = Vec::new();
        loop {
            self.cx.run_until_parked();
            let now = self.cx.read(|cx| {
                let chat = self.shell.read(cx).live_chat()?.snapshot();
                let shown = chat.shown_session()?.to_owned();
                let loaded = chat.shown_state().is_some_and(|s| !s.messages.is_empty());
                Some((shown, loaded))
            });
            if let Some((shown, loaded)) = now {
                if shown == id && loaded {
                    return seen;
                }
                if shown != id {
                    seen.push(shown);
                }
            }
            assert!(begun.elapsed() < LIMIT, "{id} never came");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The reads sent: open tabs, sessions, transcripts.
    fn reads(&self) -> [u64; 3] {
        let c = self.data.counts();
        let n = |a: &AtomicUsize| a.load(Relaxed) as u64;
        let transcripts = TRANSCRIPTS_READ.load(Relaxed) - self.transcripts;
        [n(&c.open_tabs), n(&c.sessions), transcripts]
    }
}

#[test]
fn the_first_view_is_read_once_while_the_window_is_made() {
    let w = world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let (one, two) = (w.workspaces[0].clone(), w.workspaces[1].clone());
    seed(&one, 0, A, 500);
    seed(&one, 1, B, 2);
    seed(&two, 2, C, 2);
    put_tabs(&w, &one.id, &[A, B], A);
    put_tabs(&w, &two.id, &[C], C);
    block_on(w.data.select_workspace(&one.id)).unwrap();

    for early in [false, true] {
        let mut start = Start::new(&w, early, &[]);
        if early {
            assert_eq!(start.reads(), [1, 1, 1], "all sent before the window");
        }
        let begun = Instant::now();
        assert!(start.shows(A).is_empty());
        eprintln!(
            "early {early}: the chat {:?} after the window",
            begun.elapsed()
        );
        assert_eq!(start.reads(), [1, 1, 1], "early {early}");
        // The list: once for the view, and again after its own `select`.
        let lists = start.data.counts().workspaces.load(Relaxed);
        assert!((1..=2).contains(&lists), "{lists} lists");
        // Later reads are new ones.
        for _ in 0..2 {
            block_on(start.data.open_tabs(&one.id)).unwrap();
            block_on(start.data.sessions(&one.id)).unwrap();
        }
        let [tabs, sessions, _] = start.reads();
        assert_eq!((tabs, sessions >= 3), (3, true), "early {early}");
    }

    // A link to another chat of the workspace: that one, and nothing of the
    // restored tab before it.
    let link = format!("claudius://workspace/{}?session={B}", one.id);
    let mut start = Start::new(&w, true, &[link]);
    assert!(start.shows(B).is_empty(), "the restored tab showed first");
    drop(start);

    // To another workspace: its own tab.
    let mut start = Start::new(&w, true, &[format!("claudius://workspace/{}", two.id)]);
    assert!(
        start.shows(C).is_empty(),
        "the other workspace's tab showed"
    );
    start.cx.read(|cx| {
        let shell = start.shell.read(cx);
        assert_eq!(shell.state().active_workspace().unwrap().id, two.id);
    });
    w.shutdown();
}
