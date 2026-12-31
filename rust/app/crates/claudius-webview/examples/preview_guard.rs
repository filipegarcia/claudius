//! Runs the real preview web view offscreen (macOS; no window is shown) and prints what
//! a page can reach, for the claims in `sandbox.rs` and `mac.rs`:
//!
//! ```sh
//! cargo run -p claudius-webview --example preview_guard
//! ```
//!
//! The page reads its own folder, connects out (to a listener on this machine) and follows links by itself, then again after a click the
//! example posts to its own hidden window (which opens one). It exits 1 when something got through that
//! shouldn't, or a file of the page's own didn't load.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::net::{TcpListener, UdpSocket};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use claudius_webview::sandbox::{self, Gesture, Served};
    use claudius_webview::{mac, native};
    use futures::channel::mpsc;
    use objc2::MainThreadMarker;
    use objc2::MainThreadOnly as _;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent,
        NSEventModifierFlags, NSEventType, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};
    use wry::raw_window_handle as rwh;

    const FONT: &[u8] = include_bytes!("../../claudius-gpui-theme/assets/fonts/Geist-Regular.ttf");

    /// A window handle for wry's `build_as_child`.
    struct Parent(std::ptr::NonNull<std::ffi::c_void>);

    impl rwh::HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
            let raw = rwh::RawWindowHandle::AppKit(rwh::AppKitWindowHandle::new(self.0));
            // SAFETY: the content view of the window `main` keeps.
            Ok(unsafe { rwh::WindowHandle::borrow_raw(raw) })
        }
    }

    fn page(port: u16) -> String {
        format!(
            r#"<!doctype html><link rel=stylesheet href="a.css">
<link rel=preconnect href="https://127.0.0.1:{port}/">
<img src="a.svg" onload="seen('image')"><img src="https://127.0.0.1:{port}/x.png">
<a id=l href="https://example.com/link" style="position:fixed;inset:0">link</a>
<script>const seen = (what) => {{ new Image().src = 'seen/' + what }}</script>
<script src="a.js"></script><script type=module src="m.js"></script>
<script>(async () => {{
  const attempt = async (what, f) => {{ try {{ await f(); seen(what) }} catch (e) {{ seen('no-' + what) }} }};
  await attempt('fetch', async () => (await fetch('data.txt')).text());
  await attempt('json', () => import('./d.json', {{ with: {{ type: 'json' }} }}));
  await attempt('font', () => new FontFace('g', 'url(g.ttf)').load());
  await attempt('rtc', async () => {{
    const p = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:127.0.0.1:{port}' }}] }});
    p.createDataChannel('x'); await p.setLocalDescription(await p.createOffer());
  }});
  if (getComputedStyle(document.body).color === 'rgb(1, 2, 3)') seen('style');
  document.getElementById('l').click();
  location.href = 'https://example.com/itself';
  seen('done');
}})()</script>"#
        )
    }

    fn file(path: &str, port: u16) -> Served {
        let name = path.rsplit('/').next().unwrap_or_default();
        let (ty, body) = match name {
            "index.html" => ("text/html; charset=utf-8", page(port).into_bytes()),
            "a.css" => (
                "text/css; charset=utf-8",
                b"body{color:rgb(1,2,3)}".to_vec(),
            ),
            "a.svg" => (
                "image/svg+xml",
                b"<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>".to_vec(),
            ),
            "a.js" => ("text/javascript; charset=utf-8", b"seen('script')".to_vec()),
            "m.js" => ("text/javascript; charset=utf-8", b"seen('module')".to_vec()),
            "d.json" => ("application/json; charset=utf-8", b"{}".to_vec()),
            "g.ttf" => ("font/ttf", FONT.to_vec()),
            _ => ("text/plain; charset=utf-8", b"secret".to_vec()),
        };
        Served {
            status: 200,
            content_type: Some(ty.into()),
            body,
        }
    }

    pub fn main() {
        let mtm = MainThreadMarker::new().expect("the main thread");
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let pump = |time: Duration| {
            let end = Instant::now() + time;
            while Instant::now() < end {
                // SAFETY: AppKit's own run loop mode, on the main thread.
                let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                    objc2_app_kit::NSEventMask::Any,
                    Some(&NSDate::dateWithTimeIntervalSinceNow(0.02)),
                    unsafe { NSDefaultRunLoopMode },
                    true,
                );
                if let Some(event) = event {
                    app.sendEvent(&event);
                }
            }
        };

        // Where the page's connections would arrive.
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        let udp = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        let reached = Arc::new(AtomicUsize::new(0));
        let count = reached.clone();
        std::thread::spawn(move || {
            while tcp.accept().is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        let count = reached.clone();
        std::thread::spawn(move || {
            while udp.recv_from(&mut [0; 2048]).is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });

        // A window that is never ordered in, and the pane's own web view in it.
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        // SAFETY: a plain window kept until the process exits.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        let content = window.contentView().expect("a content view");
        let parent = Parent(std::ptr::NonNull::from(&*content).cast());
        let config = sandbox::pane_config("site/index.html", false).unwrap();
        let asked: Arc<Mutex<BTreeSet<String>>> = Arc::default();
        let log = asked.clone();
        let serve = move |uri: String, responder: wry::RequestAsyncResponder| {
            let route = sandbox::route_for(&uri, "w", "site/index.html");
            if let Some((_, what)) = uri.split_once("/seen/") {
                log.lock().unwrap().insert(what.to_owned());
            }
            responder.respond(sandbox::response(route.map(|r| file(&r, port)), false));
        };
        let gesture = Rc::new(RefCell::new(Gesture::default()));
        let (links, mut opened) = mpsc::unbounded::<String>();
        let webview = native::pane_builder(&config, serve, gesture.clone(), links)
            .with_bounds(wry::Rect {
                position: wry::dpi::LogicalPosition::new(0., 0.).into(),
                size: wry::dpi::LogicalSize::new(400., 300.).into(),
            })
            .build_as_child(&parent)
            .expect("a web view");
        webview.set_visible(true).unwrap();
        assert!(mac::webrtc_off(&webview), "WebKit's WebRTC switch");
        let _clicks = mac::watch_clicks(&webview, gesture).expect("a monitor");
        let mut rules = mac::compile_rules(config.rules.unwrap());
        let rules = loop {
            pump(Duration::from_millis(20));
            if let Some(list) = rules.try_recv().expect("an answer") {
                break list.expect("the rules compile");
            }
        };
        mac::add_rules(&webview, &rules);
        webview.load_url(&config.url).unwrap();
        pump(Duration::from_secs(5));

        let alone: Vec<String> = std::iter::from_fn(|| opened.try_recv().ok()).collect();
        let click = |kind: NSEventType| {
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                NSPoint::new(200., 150.),
                NSEventModifierFlags::empty(),
                0.,
                window.windowNumber(),
                None,
                0,
                1,
                1.,
            )
            .expect("an event");
            app.postEvent_atStart(&event, false);
        };
        click(NSEventType::LeftMouseDown);
        click(NSEventType::LeftMouseUp);
        // WebKit hands a page no mouse events in a window that isn't shown, so the page
        // follows its link itself: once for the click, and once more for nothing.
        for _ in 0..2 {
            pump(Duration::from_millis(200));
            webview
                .evaluate_script("document.getElementById('l').click()")
                .unwrap();
        }
        pump(Duration::from_secs(1));
        let clicked: Vec<String> = std::iter::from_fn(|| opened.try_recv().ok()).collect();

        let seen = asked.lock().unwrap().clone();
        let reached = reached.load(Ordering::SeqCst);
        println!("the page: {seen:?}");
        println!("connections out: {reached}");
        println!("links opened by the page alone: {alone:?}; after a click: {clicked:?}");
        let want: BTreeSet<String> = [
            "done", "font", "image", "module", "no-fetch", "no-json", "no-rtc", "script", "style",
        ]
        .map(str::to_owned)
        .into();
        let ok = seen == want
            && reached == 0
            && alone.is_empty()
            && clicked == ["https://example.com/link"];
        println!("{}", if ok { "ok" } else { "FAILED" });
        std::process::exit(i32::from(!ok));
    }
}
