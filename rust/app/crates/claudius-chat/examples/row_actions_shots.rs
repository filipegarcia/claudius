//! Screenshots of the rows' own controls (U27), light and dark, drawn
//! offscreen by gpui's headless Metal renderer: the working row's tip and
//! retry lines, a hovered prompt's footer, and the Restore files dialog's
//! states. The `u22e1-focus-*` scenes put the keyboard focus on one of
//! those controls, so its ring shows.
//!
//! `cargo run -p claudius-chat --example row_actions_shots -- <out-dir> [prefix]`
//! (from rust/app) writes `<theme>-<scene>.png` at 2x. macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::collections::VecDeque;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use claudius_chat::TranscriptView;
    use claudius_chat::source::{TranscriptChange, TranscriptSource};
    use claudius_chat::tips::TipContext;
    use claudius_client::api_retry::ApiRetryState;
    use claudius_client::effect::{FetchOutcome, FetchRequest};
    use claudius_client::state::ChatState;
    use claudius_client::{DisplayBlock, DisplayMessage, Role};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use futures::channel::oneshot;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Keystroke,
        WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const NOW: f64 = 1_765_015_200_000.0; // 2025-12-06 10:00 UTC

    /// One state (a turn starts once the view's rolls are fixed); requests
    /// answered from a list, or held (loading).
    struct Source {
        state: Mutex<ChatState>,
        replies: Mutex<VecDeque<String>>,
        held: Mutex<Vec<oneshot::Sender<FetchOutcome>>>,
    }

    impl TranscriptSource for Source {
        fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
            f(&self.state.lock().unwrap());
            true
        }
        fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
            unbounded().1
        }
        fn fetch(&self, _: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
            let (tx, rx) = oneshot::channel();
            match self.replies.lock().unwrap().pop_front() {
                Some(body) => {
                    let status = if body.contains("\"error\"") { 503 } else { 200 };
                    let _ = tx.send(FetchOutcome::Response { status, body });
                }
                None => self.held.lock().unwrap().push(tx),
            }
            Some(rx)
        }
    }

    fn message(uuid: &str, role: Role, text: &str, at: f64) -> Arc<DisplayMessage> {
        let mut m = DisplayMessage::new(uuid, role, vec![DisplayBlock::text(text)]);
        m.created_at = Some(at);
        Arc::new(m)
    }

    fn state(retry: Option<&str>) -> ChatState {
        let mut s = ChatState::new("tab");
        s.session_id = Some("sess".into());
        s.messages = vec![
            message(
                "u1",
                Role::User,
                "Refactor the session store so forks keep their titles.",
                NOW - 120_000.0,
            ),
            message(
                "a1",
                Role::Assistant,
                "Sure — I'll start by reading `sessions_store.rs` and the fork helpers.",
                NOW - 110_000.0,
            ),
        ];
        s.api_retry = retry.map(|error| ApiRetryState {
            attempt: 3.0,
            max_retries: 10.0,
            retry_delay_ms: 2000.0,
            error_status: Some(529.0),
            error: error.into(),
            no_response: None,
            usage_limit: None,
        });
        s
    }

    type Setup = fn(&mut TranscriptView, &mut Context<TranscriptView>);

    struct Scene {
        name: &'static str,
        /// The working row (a turn running), with this retry error.
        working: Option<Option<&'static str>>,
        replies: &'static [&'static str],
        height: f32,
        setup: Setup,
    }

    fn hover(v: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        v.set_hovered("m:u1", true, cx);
    }

    fn restore(v: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        v.restore_files("u1", cx);
    }

    const PREVIEW: &str = r#"{"result":{"canRewind":true,"filesChanged":["rust/crates/claudius-core/src/sessions_store.rs","rust/crates/claudius-core/src/fork.rs","lib/server/sessions-store.ts"],"insertions":42,"deletions":7}}"#;
    const DONE: &str = r#"{"result":{"canRewind":true,"filesChanged":["rust/crates/claudius-core/src/fork.rs"],"insertions":42,"deletions":7,"skippedLinks":1}}"#;

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "u27-working-tip",
                working: Some(None),
                replies: &[],
                height: 560.,
                setup: |_, _| {},
            },
            Scene {
                name: "u27-working-retry",
                working: Some(Some("rate_limit")),
                replies: &[],
                height: 560.,
                setup: |_, _| {},
            },
            Scene {
                name: "u27-working-overloaded",
                working: Some(Some("overloaded")),
                replies: &[],
                height: 560.,
                setup: |_, _| {},
            },
            Scene {
                name: "u27-footer-hovered",
                working: None,
                replies: &[],
                height: 560.,
                setup: hover,
            },
            Scene {
                name: "u27-footer-loading",
                working: None,
                replies: &[],
                height: 560.,
                setup: |v, cx| {
                    hover(v, cx);
                    v.restore_files("u1", cx);
                    v.fork_at("u1", cx);
                },
            },
            Scene {
                name: "u27-restore-preview",
                working: None,
                replies: &[PREVIEW],
                height: 640.,
                setup: restore,
            },
            Scene {
                name: "u27-restore-unknown",
                working: None,
                replies: &[r#"{"result":{"canRewind":true,"filesChanged":[]}}"#],
                height: 560.,
                setup: restore,
            },
            Scene {
                name: "u27-restore-done",
                working: None,
                replies: &[PREVIEW, DONE],
                height: 560.,
                setup: restore,
            },
            Scene {
                name: "u27-restore-error",
                working: None,
                replies: &[r#"{"error":"session not active"}"#],
                height: 560.,
                setup: restore,
            },
        ]
    }

    /// U22e1: each scene with the keyboard focus on its `n`th tab stop.
    /// The stops are the prompt's Copy, Restore files and Rewind here, then
    /// the working row's or the dialog's.
    fn focus_scenes() -> Vec<(Scene, usize)> {
        let scene = |name, working, replies, height, setup| Scene {
            name,
            working,
            replies,
            height,
            setup,
        };
        let none: Setup = |_, _| {};
        vec![
            // Not hovered: the focus alone shows the button.
            (scene("u22e1-focus-copy", None, &[], 560., none), 1),
            (scene("u22e1-focus-rewind", None, &[], 560., hover), 3),
            (
                scene("u22e1-focus-tip-command", Some(None), &[], 560., none),
                4,
            ),
            (
                scene("u22e1-focus-tip-dismiss", Some(None), &[], 560., none),
                5,
            ),
            (
                scene(
                    "u22e1-focus-status-link",
                    Some(Some("overloaded")),
                    &[],
                    560.,
                    none,
                ),
                4,
            ),
            (
                scene(
                    "u22e1-focus-restore-cancel",
                    None,
                    &[PREVIEW],
                    640.,
                    restore,
                ),
                4,
            ),
            (
                scene(
                    "u22e1-focus-restore-confirm",
                    None,
                    &[PREVIEW],
                    640.,
                    restore,
                ),
                5,
            ),
        ]
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..6 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path, tabs: usize) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let src = Arc::new(Source {
            state: Mutex::new(state(scene.working.flatten())),
            replies: Mutex::new(scene.replies.iter().map(|s| (*s).to_owned()).collect()),
            held: Mutex::new(Vec::new()),
        });
        let source: Arc<dyn TranscriptSource> = src.clone();
        let (handle, view): (AnyWindowHandle, Entity<TranscriptView>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(900.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| {
                        let mut v = TranscriptView::new(source, "tab", theme, cx);
                        // A fixed roll, a seasoned user with one tab open.
                        v.set_tip_rng(Box::new(|| 0.1));
                        v.set_tip_context(
                            TipContext {
                                open_tabs: 1,
                                startup_count: 20.0,
                                ..TipContext::default()
                            },
                            cx,
                        );
                        v.set_now(NOW, cx);
                        v
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        if scene.working.is_some() {
            src.state.lock().unwrap().pending = true;
            cx.update(|cx| view.update(cx, |v, cx| v.refresh(cx)));
        }
        cx.update(|cx| view.update(cx, |v, cx| (scene.setup)(v, cx)));
        draw(&mut cx, handle)?;
        if scene.name == "u27-restore-done" {
            cx.update(|cx| view.update(cx, |v, cx| v.confirm_restore(cx)));
            draw(&mut cx, handle)?;
        }
        if tabs > 0 {
            cx.update_window(handle, |_, window, cx| {
                for _ in 0..tabs {
                    window.focus_next(cx);
                }
                // A key no one binds: the keyboard is the last input, so
                // `focus_visible` (the ring) applies.
                window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: row_actions_shots <out-dir>"))?;
        let only = std::env::args().nth(2).unwrap_or_default();
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            let all = scenes().into_iter().map(|s| (s, 0)).chain(focus_scenes());
            for (scene, tabs) in all.filter(|(s, _)| s.name.starts_with(&only)) {
                let path = shoot(theme, &scene, &out, tabs)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
