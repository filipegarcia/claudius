//! Runs the in-app browser's real web view offscreen (macOS; no window is shown) on a
//! page served from this machine, and prints what the page gets from the app, for the
//! claims in `page_ui.rs`:
//!
//! ```sh
//! cargo run -p claudius-webview --example browser_guard
//! ```
//!
//! The page asks for WebKit's mock microphone and camera (never the Mac's own) and calls
//! `window.open` while its window is on no display. It exits 1 when an answer isn't the
//! one it should be.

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
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use claudius_webview::browser::{self, PageEvent};
    use futures::channel::mpsc;
    use objc2_foundation::NSPoint;

    use crate::support;

    const PAGE: &str = r#"<!doctype html><title>guard</title><script>
const seen = (what) => fetch('/seen/' + encodeURIComponent(what));
const attempt = async (what, f) => {
  try { await seen(what + ': ' + await f()) } catch (e) { await seen(what + ': ' + e.name) }
};
const capture = (want) => async () => {
  const stream = await navigator.mediaDevices.getUserMedia(want);
  stream.getTracks().forEach((t) => t.stop());
  return 'granted';
};
setTimeout(async () => {
  await attempt('devices', async () => typeof navigator.mediaDevices);
  await attempt('microphone', capture({ audio: true }));
  await attempt('camera', capture({ video: true }));
  await attempt('window', async () => String(window.open('/opened')));
  await seen('done');
}, 0);
</script>"#;

    pub fn main() {
        let app = support::app();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let request = lines.next().unwrap_or_default();
                // The rest of the head, so that closing doesn't reset the connection.
                lines.take_while(|l| !l.is_empty()).for_each(drop);
                let path = request.split(' ').nth(1).unwrap_or_default();
                let body = match path.strip_prefix("/seen/") {
                    Some(what) => {
                        let what = what.replace("%3A", ":").replace("%20", " ");
                        log.lock().unwrap().push(what);
                        ""
                    }
                    None => PAGE,
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        // On no display.
        let (window, parent) = support::hidden_window(&app, NSPoint::new(-30_000., -30_000.));
        assert!(window.screen().is_none(), "the window is on a display");
        let config = browser::browser_config(&format!("{origin}/")).unwrap();
        let (events, mut incoming) = mpsc::unbounded::<PageEvent>();
        let webview = browser::browser_builder(&config, events.clone())
            .build_as_child(&parent)
            .expect("a web view");
        support::mock_capture(&webview);
        browser::start(&webview, &config, events).unwrap();
        let ended = support::pump_until(&app, Duration::from_secs(20), || {
            seen.lock().unwrap().last().is_some_and(|l| l == "done")
        });

        let seen = seen.lock().unwrap().clone();
        let opened: Vec<String> = std::iter::from_fn(|| incoming.try_recv().ok())
            .filter_map(|e| match e {
                PageEvent::Child(url) => Some(url),
                _ => None,
            })
            .collect();
        println!("the page: {seen:?}");
        println!("windows asked for: {opened:?}");
        let ok = ended
            && seen
                == [
                    "devices: object",
                    "microphone: NotAllowedError",
                    "camera: NotAllowedError",
                    "window: null",
                    "done",
                ]
            && opened == [format!("{origin}/opened")];
        println!("{}", if ok { "ok" } else { "FAILED" });
        std::process::exit(i32::from(!ok));
    }
}
