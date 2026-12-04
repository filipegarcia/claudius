//! The composer's attachments over the live chat (U07c), in a headless
//! GPUI window over the engine in this process (a temporary HOME, the fake
//! CLI): a clipboard image pasted with Cmd+V and a large text paste go out
//! with the prompt, and the CLI reads the user message the TS would make
//! of them: the text around `[Image #1]`, the image as a base64 block in
//! its place, and the paste in `inline_pastes`. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_composer::intake;
use claudius_gpui_theme::ThemeName;
use gpui::{
    ClipboardItem, Entity, Focusable as _, Image, ImageFormat, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// A 1x1 PNG.
const PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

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

fn paste(cx: &mut VisualTestContext, item: ClipboardItem) {
    cx.write_to_clipboard(item);
    cx.simulate_keystrokes("cmd-v");
    settle(cx);
}

#[test]
fn an_image_and_a_large_paste_reach_the_cli_as_the_ts_sends_them() {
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

    let s1 = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });
    let composer = wait(cx, "the composer bound to it", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            (c.read(cx).model().session_id() == Some(s1.as_str())).then_some(c)
        })
    });
    cx.update(|window, cx| {
        let f = composer.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);

    cx.simulate_input("describe ");
    settle(cx);
    let png = intake::base64_decode(PNG_B64).unwrap();
    paste(
        cx,
        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)),
    );
    let big = "row 1\nrow 2\nrow 3\nrow 4";
    paste(cx, ClipboardItem::new_string(big.into()));
    let value = cx.read(|cx| composer.read(cx).model().value().to_owned());
    assert_eq!(value, format!("describe [Image #1] {big}"));
    composer.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);

    let user = wait(cx, "the CLI to read the user message", |_| {
        w.stdin_log().lines().find_map(|l| {
            let v: Value = serde_json::from_str(l).ok()?;
            (v["type"] == "user" && v.get("inline_pastes").is_some()).then_some(v)
        })
    });
    assert_eq!(
        user["message"]["content"],
        json!([
            {"type": "text", "text": "describe "},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG_B64}},
            {"type": "text", "text": format!(" {big}")},
        ])
    );
    assert_eq!(user["inline_pastes"], json!([big]));
    assert_eq!(user["session_id"], json!(s1));
    // The box is empty again and the turn ends.
    wait(cx, "the turn's end", |cx| {
        let st = chat(&shell, cx)?;
        (!st.pending).then_some(())
    });
    let (value, images) = cx.read(|cx| {
        let m = composer.read(cx).model();
        (m.value().to_owned(), m.images().len())
    });
    assert_eq!((value.as_str(), images), ("", 0));
    w.shutdown();
}
