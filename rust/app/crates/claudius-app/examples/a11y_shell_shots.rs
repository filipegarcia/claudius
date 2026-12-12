//! Screenshots of the shell's keyboard focus (U22d) over the bundled
//! fixture, light and dark, drawn offscreen by gpui's headless Metal
//! renderer: the focus ring on a workspace tile, on a side-nav link, on the
//! active tab, on an inactive tab's pin, on the active tab's close button,
//! and on the hidden tabs' first row after Enter on the chevron; and the
//! hidden tabs' menu with its rows' unread badges (U15a3). The focus
//! comes from Tab / Enter (a mouse press leaves it to the shell); a key no
//! one binds then makes the keyboard the last input, so `focus_visible`
//! (the ring) applies.
//!
//! `cargo run -p claudius-app --example a11y_shell_shots -- <out-dir>`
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
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::nav::SESSION_TABS_CONTEXT;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_notifications::NotificationsData;
    use claudius_notifications::fixture::{FixtureNotificationsData, row};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent,
        KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
        Point, WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
    /// The fixture's active workspace.
    const WORKSPACE: &str = "wks_3f2a9c81d0e4";

    type Act = fn(&mut HeadlessAppContext, AnyWindowHandle, &Entity<Shell>) -> anyhow::Result<()>;

    struct Scene {
        name: &'static str,
        width: f32,
        height: f32,
        act: Act,
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "rail-focus",
                width: 1440.,
                height: 800.,
                // The first Tab: the first workspace's tile.
                act: |cx, handle, _| tab(cx, handle, 1),
            },
            Scene {
                name: "nav-focus",
                width: 1440.,
                height: 800.,
                // Past the rail's 8 controls: the side nav's Chat link.
                act: |cx, handle, _| tab(cx, handle, 9),
            },
            Scene {
                name: "tab-focus",
                width: 1440.,
                height: 800.,
                act: |cx, handle, shell| {
                    // A click selects the needs-input tab (a press leaves
                    // the focus to the shell); Tab reaches it past the
                    // pinned tab and the running one's tab, pin and close.
                    select(cx, handle, shell, NEEDS)?;
                    tab_into(cx, handle, SESSION_TABS_CONTEXT)?;
                    tab(cx, handle, 4)
                },
            },
            Scene {
                name: "tab-focus-pin",
                width: 1440.,
                height: 800.,
                act: |cx, handle, shell| {
                    // The running (inactive) tab's pin, shown while focused.
                    select(cx, handle, shell, NEEDS)?;
                    tab_into(cx, handle, SESSION_TABS_CONTEXT)?;
                    tab(cx, handle, 2)
                },
            },
            Scene {
                name: "close-focus",
                width: 1440.,
                height: 800.,
                act: |cx, handle, shell| {
                    select(cx, handle, shell, NEEDS)?;
                    tab_into(cx, handle, SESSION_TABS_CONTEXT)?;
                    tab(cx, handle, 6)
                },
            },
            Scene {
                name: "overflow-keyboard",
                width: 760.,
                height: 640.,
                act: |cx, handle, _| {
                    // The chevron is the strip's last control but one:
                    // Enter on it opens the menu with its first row
                    // focused.
                    tab_into(cx, handle, SESSION_TABS_CONTEXT)?;
                    for _ in 0..40 {
                        if !in_context(cx, handle, SESSION_TABS_CONTEXT)? {
                            break;
                        }
                        key(cx, handle, "tab")?;
                    }
                    key(cx, handle, "shift-tab")?;
                    key(cx, handle, "shift-tab")?;
                    key(cx, handle, "enter")
                },
            },
            Scene {
                name: "overflow-unread",
                width: 760.,
                height: 640.,
                // The hidden tabs' menu with unread rows (U15a3): 2 on its
                // first row, 99+ on its second, and 1 on the tab on screen.
                act: |cx, handle, shell| {
                    let (hidden, active) = cx.update(|cx| {
                        let s = shell.read(cx);
                        let state = s.state();
                        let active = state
                            .active_workspace()
                            .and_then(|w| state.strip(&w.id))
                            .and_then(|t| t.active())
                            .map(str::to_owned);
                        (s.hidden_tabs().to_vec(), active)
                    });
                    let mut rows = Vec::new();
                    let mut add = |session: &str, n: usize| {
                        for _ in 0..n {
                            let id = format!("n{}", rows.len());
                            rows.push(row(
                                &id,
                                WORKSPACE,
                                Some(session),
                                "session_idle",
                                "Claude finished a turn",
                                None,
                                rows.len() as f64,
                            ));
                        }
                    };
                    if let Some(id) = hidden.first() {
                        add(id, 2);
                    }
                    if let Some(id) = hidden.get(1) {
                        add(id, 120);
                    }
                    if let Some(id) = &active {
                        add(id, 1);
                    }
                    let data: Arc<dyn NotificationsData> =
                        Arc::new(FixtureNotificationsData::new(rows));
                    cx.update(|cx| {
                        shell.update(cx, |s, cx| {
                            s.set_notifications_data(data, cx);
                            s.toggle_overflow(cx);
                        })
                    });
                    draw(cx, handle)
                },
            },
        ]
    }

    fn select(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        shell: &Entity<Shell>,
        id: &str,
    ) -> anyhow::Result<()> {
        let r = cx
            .update(|cx| shell.read(cx).tab_rect(id))
            .ok_or_else(|| anyhow::anyhow!("tab {id} isn't drawn"))?;
        click(
            cx,
            handle,
            point(px(r.left + r.width / 2.), px(r.top + 18.)),
        )
    }

    fn in_context(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        context: &str,
    ) -> anyhow::Result<bool> {
        cx.update_window(handle, |_, window, _| {
            window.context_stack().iter().any(|c| c.contains(context))
        })
    }

    /// Tab until the focus is inside the landmark `context`.
    fn tab_into(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        context: &str,
    ) -> anyhow::Result<()> {
        for _ in 0..60 {
            if in_context(cx, handle, context)? {
                return Ok(());
            }
            key(cx, handle, "tab")?;
        }
        anyhow::bail!("Tab never reached {context}")
    }

    fn down(position: Point<gpui::Pixels>) -> PlatformInput {
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        })
    }

    fn up(position: Point<gpui::Pixels>) -> PlatformInput {
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
        })
    }

    fn click(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        at: Point<gpui::Pixels>,
    ) -> anyhow::Result<()> {
        input(cx, handle, down(at))?;
        input(cx, handle, up(at))
    }

    /// A key's press and release (GPUI clicks a focused control on the
    /// release).
    fn key(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        key: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(key)?;
        input(
            cx,
            handle,
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
        )?;
        input(cx, handle, PlatformInput::KeyUp(KeyUpEvent { keystroke }))
    }

    /// Tab, `n` times (gpui-kit's `Root` binds it).
    fn tab(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, n: usize) -> anyhow::Result<()> {
        for _ in 0..n {
            key(cx, handle, "tab")?;
        }
        Ok(())
    }

    fn input(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        event: PlatformInput,
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(event, cx);
        })?;
        draw(cx, handle)
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        // The tab strip measures on one frame and fits on the next.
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
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(scene.width), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_transcripts(
                            data,
                            transcripts,
                            Appearance::Fixed(theme),
                            window,
                            cx,
                        )
                    })
                },
            )
        })?;
        // Nothing focused: the first Tab lands on the first control.
        cx.update_window(handle, |_, window, cx| window.blur(cx))?;
        draw(&mut cx, handle)?;
        (scene.act)(&mut cx, handle, &shell)?;
        // A key no one binds: the keyboard is the last input.
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
        })?;
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: a11y_shell_shots <out-dir>"))?;
        let only = std::env::args().nth(2).unwrap_or_default();
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes().iter().filter(|s| s.name.starts_with(&only)) {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
