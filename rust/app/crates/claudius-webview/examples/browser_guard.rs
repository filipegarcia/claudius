//! Runs the in-app browser's real web view offscreen (macOS; no window is shown) on pages
//! served from this machine, and prints what they get from the app, for the claims in
//! `page_ui.rs`:
//!
//! ```sh
//! cargo run -p claudius-webview --example browser_guard
//! ```
//!
//! The pages ask for WebKit's mock microphone and camera (never the Mac's own), call
//! `window.open` while their window is on no display, and show dialogs and file choosers, which a
//! stand-in for the user answers. It exits 1 when an answer isn't the one it should be.

#[cfg(target_os = "macos")]
mod support;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use claudius_webview::browser::{self, PageEvent};
    use claudius_webview::dialogs::{Answer, Kind, Question};
    use claudius_webview::page_ui::{self, Chosen, Done, Files, PageUi, Sheets, TakeDown};
    use claudius_webview::sheets;
    use futures::channel::mpsc;
    use objc2::MainThreadOnly as _;
    use objc2_app_kit::{NSApplication, NSWindow};
    use objc2_foundation::{NSArray, NSPoint, NSString, NSURL};

    use crate::support;

    const HEAD: &str = r#"<!doctype html><title>guard</title><script>
const seen = (what) => fetch('/seen/' + encodeURIComponent(what));
const attempt = async (what, f) => {
  try { await seen(what + ': ' + await f()) } catch (e) { await seen(what + ': ' + e.name) }
};
const capture = (want) => async () => {
  const stream = await navigator.mediaDevices.getUserMedia(want);
  stream.getTracks().forEach((t) => t.stop());
  return 'granted';
};
const run = (steps) => setTimeout(async () => { await steps(); await seen('done') }, 0);
</script>"#;

    /// The pages, by path.
    const PAGES: [(&str, &str); 4] = [
        (
            "/asks",
            "run(async () => {
  await attempt('devices', async () => typeof navigator.mediaDevices);
  await attempt('microphone', capture({ audio: true }));
  await attempt('camera', capture({ video: true }));
  await attempt('window', async () => String(window.open('/opened')));
})",
        ),
        (
            "/dialogs",
            "run(async () => {
  await attempt('alert', async () => alert('fine'));
  await attempt('confirm', async () => confirm('fine'));
  await attempt('confirm', async () => confirm('never'));
  await attempt('prompt', async () => prompt('fine', 'a name'));
  await attempt('prompt', async () => prompt('never', 'a name'));
  await attempt('half', async () => prompt('\\ud800', '\\ud800').length);
  await attempt('last', async () => confirm('last'));
  await attempt('silenced', async () => confirm('fine'));
})",
        ),
        (
            "/closing",
            "run(async () => {
  await attempt('open', async () => confirm('wait'));
  await attempt('closed', async () => confirm('fine'));
})",
        ),
        (
            "/files",
            "const pick = (set, meanwhile) => {
  const input = Object.assign(document.createElement('input'), { type: 'file' }, set);
  input.onchange = () => seen('chose ' + [...input.files].map((f) => f.name));
  input.oncancel = () => seen('cancelled');
  input.click();
  if (meanwhile) setTimeout(() => seen('meanwhile: ' + confirm('fine')), 0);
};
seen('ready');",
        ),
    ];

    /// Stands in for the user: what each question looked like, and those not answered yet.
    #[derive(Default)]
    struct User {
        asked: RefCell<Vec<String>>,
        waiting: RefCell<Vec<(String, Done<Answer>)>>,
        choosing: RefCell<Option<Done<Chosen>>>,
        taken_down: Rc<Cell<usize>>,
    }

    impl Sheets for User {
        fn ask(&self, q: &Question, offer: bool, _: &NSWindow, done: Done<Answer>) -> TakeDown {
            let Question {
                title,
                message,
                kind,
            } = q;
            self.asked
                .borrow_mut()
                .push(format!("{title}: {message}, {kind:?}, {offer}"));
            self.waiting.borrow_mut().push((message.clone(), done));
            self.take_down()
        }

        fn choose(&self, files: &Files, _: &NSWindow, done: Done<Chosen>) -> TakeDown {
            // WebKit adds the formats it converts (HEIC for PNG), so not the whole list.
            let takes =
                ["csv", "png", "pdf", "gz"].map(|e| files.extensions.iter().any(|x| x == e));
            self.asked.borrow_mut().push(format!(
                "multiple {}, folders {}, any file {}, csv, png, pdf, gz {takes:?}",
                files.multiple,
                files.folders,
                files.extensions.is_empty()
            ));
            self.choosing.replace(Some(done));
            self.take_down()
        }
    }

    impl User {
        fn take_down(&self) -> TakeDown {
            let taken_down = self.taken_down.clone();
            Box::new(move || taken_down.set(taken_down.get() + 1))
        }

        /// Answers what is up, but for a question that says to wait.
        fn answer(&self) {
            let up: Vec<_> = self.waiting.take();
            for (message, done) in up {
                if message == "wait" {
                    self.waiting.borrow_mut().push((message, done));
                    continue;
                }
                done(Answer {
                    ok: message != "never",
                    text: "typed".into(),
                    silence: message == "last",
                });
            }
        }
    }

    /// A page's visit: its web view and what it said.
    struct Visit {
        webview: wry::WebView,
        ui: Option<PageUi>,
        user: Rc<User>,
        events: mpsc::UnboundedReceiver<PageEvent>,
    }

    struct Guard {
        app: objc2::rc::Retained<NSApplication>,
        parent: support::Parent,
        origin: String,
        seen: Arc<Mutex<Vec<String>>>,
        ok: bool,
    }

    impl Guard {
        /// Opens `path` as the in-app browser would, its window aside.
        fn visit(&self, path: &str) -> Visit {
            self.seen.lock().unwrap().clear();
            let config = browser::browser_config(&format!("{}{path}", self.origin)).unwrap();
            let (sender, events) = mpsc::unbounded::<PageEvent>();
            let webview = browser::browser_builder(&config, sender.clone())
                .build_as_child(&self.parent)
                .expect("a web view");
            support::mock_capture(&webview);
            let user = Rc::new(User::default());
            let ui = page_ui::install(&webview, browser::page_requests(sender), user.clone());
            webview.load_url(&config.url).unwrap();
            Visit {
                webview,
                ui: Some(ui),
                user,
                events,
            }
        }

        /// Runs until the page said `last`, the user answering what it asks.
        fn until(&self, visit: &Visit, last: &str) {
            support::pump_until(&self.app, Duration::from_secs(20), || {
                visit.user.answer();
                self.seen.lock().unwrap().iter().any(|l| l == last)
            });
        }

        fn check(&mut self, what: &str, got: &[String], want: &[&str]) {
            let ok = got == want;
            println!("{what}: {got:?}{}", if ok { "" } else { "  <- WRONG" });
            self.ok &= ok;
        }

        fn said(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }
    }

    /// Serves [`PAGES`], and notes what they say they have seen.
    fn serve(seen: Arc<Mutex<Vec<String>>>) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let request = lines.next().unwrap_or_default();
                // The rest of the head, so that closing doesn't reset the connection.
                lines.take_while(|l| !l.is_empty()).for_each(drop);
                let path = request.split(' ').nth(1).unwrap_or_default();
                if let Some(what) = path.strip_prefix("/seen/") {
                    let what = what.replace("%3A", ":").replace("%20", " ");
                    seen.lock().unwrap().push(what);
                }
                let body = PAGES
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, page)| format!("{HEAD}<script>{page}</script>"))
                    .unwrap_or_default();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        origin
    }

    pub fn main() {
        let app = support::app();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let origin = serve(seen.clone());
        // On no display.
        let (window, parent) = support::hidden_window(&app, NSPoint::new(-30_000., -30_000.));
        assert!(window.screen().is_none(), "the window is on a display");
        let mut guard = Guard {
            app,
            parent,
            origin,
            seen,
            ok: true,
        };
        asks(&mut guard);
        dialogs(&mut guard);
        closing(&mut guard);
        files(&mut guard);
        alerts(&mut guard);
        println!("{}", if guard.ok { "ok" } else { "FAILED" });
        std::process::exit(i32::from(!guard.ok));
    }

    fn asks(guard: &mut Guard) {
        let mut visit = guard.visit("/asks");
        guard.until(&visit, "done");
        let said = guard.said();
        guard.check(
            "capture and windows",
            &said,
            &[
                "devices: object",
                "microphone: NotAllowedError",
                "camera: NotAllowedError",
                "window: null",
                "done",
            ],
        );
        let opened: Vec<String> = std::iter::from_fn(|| visit.events.try_recv().ok())
            .filter_map(|e| match e {
                PageEvent::Child(url) => Some(url),
                _ => None,
            })
            .collect();
        let want = format!("{}/opened", guard.origin);
        guard.check("windows asked for", &opened, &[&want]);
    }

    fn dialogs(guard: &mut Guard) {
        let visit = guard.visit("/dialogs");
        guard.until(&visit, "done");
        let said = guard.said();
        guard.check(
            "dialogs",
            &said,
            &[
                "alert: undefined",
                "confirm: true",
                "confirm: false",
                "prompt: typed",
                "prompt: null",
                "half: 5",
                "last: true",
                "silenced: false",
                "done",
            ],
        );
        let site = guard.origin.replace("http://", "");
        let asked: Vec<String> = visit
            .user
            .asked
            .take()
            .iter()
            .map(|q| q.replace(&site, "SITE"))
            .collect();
        guard.check(
            "questions",
            &asked,
            &[
                "SITE says: fine, Alert, false",
                "SITE says: fine, Confirm, true",
                "SITE says: never, Confirm, true",
                "SITE says: fine, Prompt(\"a name\"), true",
                "SITE says: never, Prompt(\"a name\"), true",
                "SITE says: \u{fffd}, Prompt(\"\u{fffd}\"), true",
                "SITE says: last, Confirm, true",
            ],
        );
    }

    /// The window closes under a question: the page gets one answer, whatever comes later.
    fn closing(guard: &mut Guard) {
        let mut visit = guard.visit("/closing");
        support::pump_until(&guard.app, Duration::from_secs(20), || {
            !visit.user.waiting.borrow().is_empty()
        });
        visit.ui = None;
        for (_, done) in visit.user.waiting.take() {
            done(Answer {
                ok: true,
                ..Answer::default()
            });
        }
        guard.until(&visit, "done");
        let said = guard.said();
        guard.check(
            "closed under a question",
            &said,
            &["open: false", "closed: false", "done"],
        );
        let counts = format!(
            "{} asked, {} taken down",
            visit.user.asked.borrow().len(),
            visit.user.taken_down.get()
        );
        guard.check("its question", &[counts], &["1 asked, 1 taken down"]);
        drop(visit.webview);
        support::pump_until(&guard.app, Duration::from_millis(500), || false);
    }

    /// File choosers: one chosen from, one closed, and one whose window closes.
    fn files(guard: &mut Guard) {
        let mut visit = guard.visit("/files");
        guard.until(&visit, "ready");
        let file = NSURL::fileURLWithPath(&NSString::from_str(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/Cargo.toml"
        )));
        let choose = |visit: &Visit, input: &str| {
            visit.webview.evaluate_script(input).unwrap();
            support::pump_until(&guard.app, Duration::from_secs(10), || {
                visit.user.choosing.borrow().is_some()
            });
            visit.user.choosing.take()
        };
        // A dialog asked while the chooser is up is closed at once.
        if let Some(done) = choose(
            &visit,
            "pick({ accept: '.csv,image/png', multiple: true }, true)",
        ) {
            guard.until(&visit, "meanwhile: false");
            done(Some(NSArray::from_retained_slice(&[file])));
        }
        guard.until(&visit, "chose Cargo.toml");
        if let Some(done) = choose(&visit, "pick({ webkitdirectory: true })") {
            done(None);
        }
        guard.until(&visit, "cancelled");
        // Wildcards, an extension of two parts, and a kind macOS doesn't know.
        for accept in ["image/*,.pdf", ".tar.gz", "image/*,application/x-foo"] {
            if let Some(done) = choose(&visit, &format!("pick({{ accept: '{accept}' }})")) {
                done(None);
            }
        }
        support::pump_until(&guard.app, Duration::from_millis(300), || false);
        let late = choose(&visit, "pick({})");
        visit.ui = None;
        if let Some(done) = late {
            done(None);
        }
        support::pump_until(&guard.app, Duration::from_millis(500), || false);
        let said = guard.said();
        guard.check(
            "file choosers",
            &said,
            &[
                "ready",
                "meanwhile: false",
                "chose Cargo.toml",
                "cancelled",
                "cancelled",
                "cancelled",
                "cancelled",
                "cancelled",
            ],
        );
        let asked = visit.user.asked.take();
        guard.check(
            "choosers",
            &asked,
            &[
                "multiple true, folders false, any file false, csv, png, pdf, gz [true, true, false, false]",
                "multiple false, folders true, any file true, csv, png, pdf, gz [false, false, false, false]",
                "multiple false, folders false, any file false, csv, png, pdf, gz [false, true, true, false]",
                "multiple false, folders false, any file false, csv, png, pdf, gz [false, false, false, true]",
                "multiple false, folders false, any file true, csv, png, pdf, gz [false, false, false, false]",
                "multiple false, folders false, any file true, csv, png, pdf, gz [false, false, false, false]",
            ],
        );
        let panel = sheets::chooser(
            &Files {
                multiple: true,
                folders: false,
                extensions: vec!["csv".into(), "png".into()],
            },
            guard.app.mtm(),
        );
        let types: Vec<String> = panel
            .allowedContentTypes()
            .iter()
            .map(|t| t.identifier().to_string())
            .collect();
        guard.check(
            "the panel's types",
            &types,
            &["public.comma-separated-values-text", "public.png"],
        );
        let panel = format!(
            "multiple {}, folders {}, quits {}",
            panel.allowsMultipleSelection(),
            panel.canChooseDirectories(),
            !panel.preventsApplicationTerminationWhenModal(),
        );
        guard.check(
            "the panel",
            &[panel],
            &["multiple true, folders false, quits true"],
        );
    }

    /// The real alerts, built and never shown.
    fn alerts(guard: &mut Guard) {
        for (kind, want) in [
            (Kind::Alert, "[\"OK\"], no field, quits true"),
            (Kind::Confirm, "[\"OK\", \"Cancel\"], no field, quits true"),
            (
                Kind::Prompt("a name".into()),
                "[\"OK\", \"Cancel\"], a name, quits true",
            ),
        ] {
            let question = Question::new("example.com", 0, "Delete?", kind);
            let (alert, field) = sheets::dialog(&question, true, guard.app.mtm());
            let buttons: Vec<String> = alert
                .buttons()
                .iter()
                .map(|b| b.title().to_string())
                .collect();
            let got = format!(
                "{buttons:?}, {}, quits {}",
                field.map_or("no field".into(), |f| f.stringValue().to_string()),
                !alert.window().preventsApplicationTerminationWhenModal(),
            );
            guard.check(&alert.messageText().to_string(), &[got], &[want]);
        }
    }
}
