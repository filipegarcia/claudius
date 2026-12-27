//! Dictation end to end (U07c3), in a headless GPUI window over the engine
//! in this process (a temporary HOME and config dir, the fake CLI, a
//! temporary accounts dir with an active Claude.ai OAuth profile) and the
//! server's voice routes against a fake upstream on 127.0.0.1
//! (`support/voice_upstream.rs`; never a real one) with the FAKE
//! microphone (no device is opened): the click opens
//! `/api/voice/stream`, the audio reaches the upstream once it is ready,
//! the interim transcript joins the typed text, the second click's close
//! reaches the upstream as `CloseStream` and the final transcript lands
//! in the box; a send mid-dictation stops it first (CC 2.1.311), the
//! upstream released. macOS (the CoreText text system). One test: one
//! world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/voice_upstream.rs"]
mod voice_upstream;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_composer::view::FakeAudio;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

fn transcript_has(st: &ChatState, text: &str) -> bool {
    format!("{:?}", st.messages).contains(text)
}

/// The composer's bound session, its box's text, and whether dictation is
/// listening / its upstream ready.
fn composer(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> Option<(Option<String>, String, bool, bool)> {
    cx.read(|cx| {
        let v = shell.read(cx).composer()?;
        let m = v.read(cx).model();
        Some((
            m.session_id().map(str::to_owned),
            m.value().to_owned(),
            m.voice().listening(),
            m.voice().upstream_ready(),
        ))
    })
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

#[test]
fn dictation_goes_through_the_voice_routes_to_the_upstream_and_back() {
    // The fake upstream and an accounts dir with an active OAuth profile,
    // in the process environment before the engine starts (the routes read
    // `VOICE_STREAM_BASE_URL` once, and the accounts dir per request).
    let (base, upstream) = voice_upstream::start();
    let accounts = tempfile::Builder::new()
        .prefix("claudius-voice-accounts-")
        .tempdir()
        .unwrap();
    std::fs::write(
        accounts.path().join("accounts.json"),
        json!({
            "profiles": [{
                "id": "p-oauth",
                "label": "Max",
                "kind": "oauth-token",
                "secret": "sk-ant-oat-fake",
                "createdAt": "2026-01-01T00:00:00.000Z"
            }],
            "activeProfileId": "p-oauth",
            "autoRotateOnRateLimit": false
        })
        .to_string(),
    )
    .unwrap();
    // SAFETY: no other thread runs yet (the engine starts below).
    unsafe {
        std::env::set_var("VOICE_STREAM_BASE_URL", &base);
        std::env::set_var("CLAUDIUS_ACCOUNTS_DIR", accounts.path());
        std::env::set_var("CLAUDIUS_UPDATER_DISABLED", "1");
    }
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── boot: the live chat is ready and the composer bound to it; no
    // microphone, no mic button
    let s1 = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });
    wait(cx, "the composer bound to it", |cx| {
        (composer(&shell, cx)?.0.as_deref() == Some(s1.as_str())).then_some(())
    });
    assert!(cx.debug_bounds("composer-mic").is_none());

    // ── the host's microphone (the fake one): the mic shows
    let audio = FakeAudio::new();
    let source = Arc::new(audio.clone());
    shell.update(cx, |s, cx| s.set_audio_source(source, cx));
    wait(cx, "the mic button", |cx| {
        cx.debug_bounds("composer-mic-idle").map(|_| ())
    });

    // ── typed text, then the mic: the stream opens, the upstream is
    // dialled with the language, `ready` comes back
    cx.simulate_input("note");
    settle(cx);
    click(cx, "composer-mic");
    assert_eq!(audio.starts(), 1);
    assert!(audio.live());
    wait(cx, "the upstream ready", |cx| {
        let (_, _, listening, ready) = composer(&shell, cx)?;
        (listening && ready).then_some(())
    });
    assert!(cx.debug_bounds("composer-mic-listening").is_some());
    let request = upstream
        .lines()
        .into_iter()
        .find(|l| l.starts_with("request "))
        .expect("the upstream was dialled");
    // `navigator.language` is the system's first preferred language on
    // macOS (U07c3a); the upstream takes its primary subtag.
    let lang = claudius_composer::voice::language_of(
        &claudius_audio_mac::preferred_language().unwrap_or_else(|| "en-US".into()),
    );
    assert!(request.contains(&format!("language={lang}&")), "{request}");
    assert!(request.contains("sample_rate=16000"), "{request}");

    // ── 6,400 bytes of audio: one chunk POST, one binary frame upstream,
    // its interim transcript after the typed text
    for _ in 0..4 {
        assert!(audio.speak(&[1; 1600]));
    }
    wait(cx, "the interim transcript", |cx| {
        (composer(&shell, cx)?.1 == "note 6400 bytes").then_some(())
    });
    assert!(upstream.has("binary 6400"), "{:?}", upstream.lines());

    // ── the second click: the mic stops, the close reaches the upstream as
    // `CloseStream`, the final transcript lands, the stream closes
    click(cx, "composer-mic");
    assert!(audio.stopped());
    wait(cx, "the final transcript and the teardown", |cx| {
        let (_, text, listening, _) = composer(&shell, cx)?;
        (text == format!("note {}", voice_upstream::FINAL) && !listening).then_some(())
    });
    assert!(
        upstream.has(r#"text {"type":"CloseStream"}"#),
        "{:?}",
        upstream.lines()
    );
    assert!(!audio.live());
    assert!(cx.debug_bounds("composer-mic-idle").is_some());
    assert!(cx.debug_bounds("composer-voice-stop-notice").is_none());

    // ── it goes out as typed text does (the click took the focus, as
    // the button takes it in the browser: back into the box first)
    click(cx, "composer-input");
    cx.simulate_keystrokes("enter");
    wait(cx, "the echo", |cx| {
        let st = chat(&shell, cx)?;
        let echo = format!("echo:note {}", voice_upstream::FINAL);
        (transcript_has(&st, &echo) && !st.pending).then_some(())
    });

    // ── a send mid-dictation stops it first: the close POST releases the
    // upstream (it sees `CloseStream`), the mic is released at once, and
    // the final transcript has nowhere to land
    let closes = |up: &voice_upstream::Log| {
        up.lines()
            .iter()
            .filter(|l| l.as_str() == r#"text {"type":"CloseStream"}"#)
            .count()
    };
    assert_eq!(closes(&upstream), 1);
    click(cx, "composer-mic");
    wait(cx, "the second session ready", |cx| {
        let (_, _, listening, ready) = composer(&shell, cx)?;
        (listening && ready).then_some(())
    });
    click(cx, "composer-input");
    cx.simulate_input("sent mid-dictation");
    settle(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert!(!audio.live(), "the mic is released with the send");
    let (_, text, listening, _) = composer(&shell, cx).unwrap();
    assert!(!listening);
    assert_eq!(text, "");
    world::wait_for("the second CloseStream upstream", LIMIT, || {
        (closes(&upstream) == 2).then_some(())
    });
    wait(cx, "the echo", |cx| {
        let st = chat(&shell, cx)?;
        (transcript_has(&st, "echo:sent mid-dictation") && !st.pending).then_some(())
    });
    // The upstream's final transcript was dropped.
    assert_eq!(composer(&shell, cx).unwrap().1, "");
    w.shutdown();
}

#[test]
fn the_handshake_key_is_rfc_6455s() {
    // RFC 6455 §1.3's example.
    assert_eq!(
        voice_upstream::accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}
