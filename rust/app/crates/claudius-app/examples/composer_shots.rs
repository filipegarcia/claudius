//! Screenshots of the chat route's composer (U07) under the bundled demo
//! transcript, light and dark, drawn offscreen as `shots.rs` draws the
//! shell.
//!
//! `cargo run -p claudius-app --example composer_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-composer-<scene>.png` at 2x. macOS only.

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
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_app::store::LocalStore;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_chat::{TranscriptChange, TranscriptSource};
    use claudius_client::effect::{FetchOutcome, FetchRequest};
    use claudius_client::state::ChatState;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_theme::prompt::PromptColor;
    use futures::channel::{mpsc, oneshot};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Keystroke, Modifiers,
        MouseMoveEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase,
        WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::Value;

    /// The fixture composer, but a `!sleep` command stays in flight: the
    /// `sudo-running` scene's `bashRunning` (U22g4).
    struct Held {
        inner: Arc<FixtureComposer>,
        bash: Mutex<Vec<oneshot::Sender<FetchOutcome>>>,
    }

    impl ComposerTarget for Held {
        fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
            self.inner.read(session_id, f)
        }

        fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
            self.inner.subscribe()
        }

        fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
            self.inner.call(session_id, call)
        }

        fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
            let sleeps = req.body.as_deref().is_some_and(|b| b.contains("sleep"));
            if req.url.ends_with("/bash") && sleeps {
                let (tx, rx) = oneshot::channel();
                self.bash.lock().unwrap().push(tx);
                return rx;
            }
            self.inner.fetch(req)
        }
    }

    type Setup = fn(&Entity<ComposerView>, &mut gpui::Window, &mut gpui::App);

    struct Scene {
        name: &'static str,
        setup: Setup,
        /// Reply batches to play once the setup ran.
        play: usize,
        /// Keys pressed last, from the box (U22g: the focus ring).
        keys: &'static [&'static str],
        /// The control (its element id) the pointer rests on last, past the
        /// tooltip delay (U21fx).
        hover: Option<&'static str>,
    }

    fn submit(
        view: &Entity<ComposerView>,
        text: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        view.update(cx, |v, cx| {
            v.inject(text, window, cx);
            v.submit(window, cx);
        });
    }

    /// U21c2: what Settings → Chat size saved, for the scenes named
    /// `chat-size-*` (the transcript and the composer share the column
    /// and the text size).
    fn saved(scene: &Scene) -> &'static [(&'static str, &'static str)] {
        match scene.name {
            "chat-size-20px-40rem" => {
                &[("claudius.chatTextPx", "20"), ("claudius.chatColRem", "40")]
            }
            "chat-size-20px" => &[("claudius.chatTextPx", "20")],
            // U21c2l: the resize handle's pinned height.
            "resize-pinned" => &[("claudius.prompt.maxHeight", "200")],
            _ => &[],
        }
    }

    fn chat_size_draft(view: &Entity<ComposerView>, window: &mut gpui::Window, cx: &mut gpui::App) {
        view.update(cx, |v, cx| {
            v.inject(
                "The composer's text and column follow the Chat size, like the transcript above.",
                window,
                cx,
            )
        });
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "chat-size-20px-40rem",
                setup: chat_size_draft,
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "chat-size-20px",
                setup: chat_size_draft,
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "empty",
                setup: |_, _, _| {},
                play: 0,
                keys: &[],
                hover: None,
            },
            // U21c2f: a draft taller than the TS's 320 px. The box is
            // 320 px and scrolls, its last row cut mid-line.
            Scene {
                name: "capped-draft",
                setup: |view, window, cx| {
                    let draft = (1..=20)
                        .map(|n| format!("{n}. a step of a long plan"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    view.update(cx, |v, cx| v.inject(&draft, window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "multiline-draft",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| {
                        v.inject(
                            "Before the next release:\n\u{2022} run the full gate\n\u{2022} refresh the screenshots\n\u{2022} write the changelog entry",
                            window,
                            cx,
                        )
                    });
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "bash-mode",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| v.inject("!git status --short", window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "running-two-queued",
                setup: |view, window, cx| {
                    submit(view, "Port the composer's queue strip", window, cx);
                    submit(view, "Then run the app gate", window, cx);
                    submit(view, "And summarize what changed", window, cx);
                    view.update(cx, |v, cx| {
                        v.inject("A third follow-up, still a draft", window, cx)
                    });
                },
                play: 3,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "suggestions",
                setup: |view, window, cx| submit(view, "What can the composer do?", window, cx),
                play: usize::MAX,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "prompt-color",
                setup: |view, window, cx| {
                    // What `/color purple` sets.
                    view.update(cx, |v, cx| {
                        v.set_prompt_color(Some(PromptColor::Purple), cx);
                        v.inject("A purple prompt", window, cx);
                    });
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            // The pickers (U07b): a filtered slash list with its matched
            // letters, the `@` files and agents, the `:shortcode:` list.
            Scene {
                name: "slash-picker",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| v.inject("/co", window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "at-picker",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| v.inject("Look at @co", window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            Scene {
                name: "emoji-picker",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| v.inject("Nice work :smi", window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            // U22g: Tab from the box is Send, with its keyboard focus ring.
            Scene {
                name: "focus-send",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| v.inject("Sent by keyboard", window, cx));
                },
                play: 0,
                keys: &["tab"],
                hover: None,
            },
            // U22g: Shift-Tab into the queue strip rings a row's last button
            // (past the paperclip and, since U21c2l, the resize handle).
            Scene {
                name: "focus-queue-row",
                setup: |view, window, cx| {
                    submit(view, "Port the composer's queue strip", window, cx);
                    submit(view, "Then run the app gate", window, cx);
                },
                play: 3,
                keys: &["shift-tab", "shift-tab", "shift-tab"],
                hover: None,
            },
            // U21fx: the pointer resting on the footer's send-now hint
            // opens its tooltip, the TS `title` (PromptInput.tsx:2459).
            Scene {
                name: "hint-tooltip",
                setup: |view, window, cx| {
                    submit(view, "Port the composer's queue strip", window, cx);
                    submit(view, "Then run the app gate", window, cx);
                },
                play: 3,
                keys: &[],
                hover: Some("composer-send-now-hint"),
            },
            // U22g4: the sudo card, its field focused with a password in
            // it; Run is a button.
            Scene {
                name: "sudo-card",
                setup: |view, window, cx| {
                    submit(view, "!sudo whoami", window, cx);
                    let field = view.read(cx).sudo_input().clone();
                    field.update(cx, |s, cx| s.set_value("hunter2", window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            // U22g4: the card while a `!` command runs: Run says
            // "Running\u{2026}" at half opacity, and the field is disabled.
            Scene {
                name: "sudo-running",
                setup: |view, window, cx| {
                    submit(view, "!sleep 30", window, cx);
                    submit(view, "!sudo whoami", window, cx);
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            // U21fx1: a queue row's Edit shows its `title` on hover
            // (QueueIndicator.tsx:138).
            Scene {
                name: "queue-tooltip",
                setup: |view, window, cx| {
                    submit(view, "Port the composer's queue strip", window, cx);
                    submit(view, "Then run the app gate", window, cx);
                    submit(view, "And summarize what changed", window, cx);
                },
                play: 3,
                keys: &[],
                hover: Some("queue-edit-0"),
            },
            // U21fx1: the keyword hint's `title` (PromptInput.tsx:2418).
            Scene {
                name: "keyword-hint-tooltip",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| v.inject("run a workflow", window, cx));
                },
                play: 0,
                keys: &[],
                hover: Some("composer-hint"),
            },
            // U21c2l: the pointer on the resize handle: its bar lights and
            // its `title` shows (PromptInput.tsx:2050-2053).
            Scene {
                name: "resize-hover",
                setup: |_, _, _| {},
                play: 0,
                keys: &[],
                hover: Some("composer-resize-handle"),
            },
            // U21c2l: Shift-Tab twice from the empty box (Send is disabled):
            // the paperclip, then the handle, with its ring and lit bar.
            Scene {
                name: "resize-focus",
                setup: |_, _, _| {},
                play: 0,
                keys: &["shift-tab", "shift-tab"],
                hover: None,
            },
            // U21c2l: a stored height of 200 px (`saved`): the box is that
            // tall around a one-line draft.
            Scene {
                name: "resize-pinned",
                setup: |view, window, cx| {
                    view.update(cx, |v, cx| {
                        v.inject("A pinned composer keeps its height", window, cx)
                    });
                },
                play: 0,
                keys: &[],
                hover: None,
            },
            // U21c2l: the capped draft after a wheel turn over it: the
            // editor's own scrollbar, which fades when the scrolling stops
            // (`shoot` turns the wheel for this scene).
            Scene {
                name: "capped-draft-scrolled",
                setup: |view, window, cx| {
                    let draft = (1..=20)
                        .map(|n| format!("{n}. a step of a long plan"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    view.update(cx, |v, cx| v.inject(&draft, window, cx));
                },
                play: 0,
                keys: &[],
                hover: None,
            },
        ]
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        // The hover scene finds its control by the probe.
        claudius_a11y::probe::enable();
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let fixture = FixtureTranscripts::builtin();
        // No autoplay: a reply plays only as far as the scene asks.
        let fx = FixtureComposer::builtin(fixture.clone(), None);
        let transcripts: Arc<dyn TranscriptSource> = fixture.clone();
        let mut store = LocalStore::in_memory();
        for (key, value) in saved(scene) {
            store.set(key, value);
        }
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(800.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_parts(
                            data,
                            transcripts,
                            Appearance::Fixed(theme),
                            store,
                            window,
                            cx,
                        )
                    })
                },
            )
        })?;
        let target: Arc<dyn ComposerTarget> = Arc::new(Held {
            inner: fx.clone(),
            bash: Mutex::default(),
        });
        cx.update(|cx| shell.update(cx, |s, cx| s.set_composer_target(target, cx)));
        draw(&mut cx, handle)?;
        let session = cx
            .update(|cx| shell.read(cx).chat_tab())
            .ok_or_else(|| anyhow::anyhow!("the fixture opens on a chat tab"))?;
        // The demo's reply to its end, so the scene starts idle.
        while fixture.advance(&session) {}
        draw(&mut cx, handle)?;
        let view = cx
            .update(|cx| shell.read(cx).composer())
            .ok_or_else(|| anyhow::anyhow!("the composer is shown"))?;
        cx.update_window(handle, |_, window, cx| (scene.setup)(&view, window, cx))?;
        draw(&mut cx, handle)?;
        for _ in 0..scene.play {
            if !fx.advance(&session) {
                break;
            }
        }
        draw(&mut cx, handle)?;
        if !scene.keys.is_empty() {
            cx.update_window(handle, |_, window, cx| {
                let focus = gpui::Focusable::focus_handle(view.read(cx), cx);
                window.focus(&focus, cx);
            })?;
            draw(&mut cx, handle)?;
            // The keys, then one no one binds: the keyboard is the last
            // input, so the ring draws.
            for key in scene.keys.iter().chain(&["f19"]) {
                cx.update_window(handle, |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(key).expect("a key"), cx);
                })?;
                draw(&mut cx, handle)?;
            }
        }
        if let Some(id) = scene.hover {
            let at = cx
                .update_window(handle, |_, window, _| {
                    claudius_a11y::probe::find(window, id)
                        .and_then(|n| n.bounds)
                        .map(|b| b.center())
                })?
                .ok_or_else(|| anyhow::anyhow!("{id} isn't drawn"))?;
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: at,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })?;
            draw(&mut cx, handle)?;
            cx.advance_clock(Duration::from_millis(600));
            draw(&mut cx, handle)?;
        }
        if scene.name == "capped-draft-scrolled" {
            // A wheel turn of 120 px down over the box.
            let at = cx
                .update_window(handle, |_, window, _| {
                    claudius_a11y::probe::fields(window)
                        .first()
                        .map(|n| n.bounds.center())
                })?
                .ok_or_else(|| anyhow::anyhow!("the box isn't drawn"))?;
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: at,
                        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
                        modifiers: Modifiers::none(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                    cx,
                );
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-composer-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: composer_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
