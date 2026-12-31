//! Screenshots of the notifications drawer (U15a) over the fixture, light
//! and dark, drawn offscreen by gpui's headless Metal renderer (no window
//! on screen): the trigger with its badge in a rail-wide column, the open
//! drawer (a pending request, a long question's peek, a finished turn, a
//! run from another workspace with its label), the peek expanded, the
//! empty inbox and the permission banners.
//!
//! `cargo run -p claudius-notifications --example notifications_shots --
//! <out-dir>` (from rust/app) writes `<theme>-notifications-<scene>.png`
//! at 2x. macOS only.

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
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
    use claudius_notifications::fixture::{DEMO_NOW, FixtureNotificationsData};
    use claudius_notifications::os::NotifyState;
    use claudius_notifications::{Host, NoOsNotifier, NotificationCenter, NotificationsData};
    use claudius_theme::Theme as Tokens;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, PlatformInput, Render,
        Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut NotificationCenter, &mut Window, &mut Context<NotificationCenter>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureNotificationsData,
        permission: NotifyState,
        steps: Vec<Step>,
    }

    /// The scene shot with the keyboard focus on a control.
    const FOCUS_SCENE: &str = "focus-mark-all";
    /// How many Tabs it takes once the drawer is open: the first is "Mark
    /// all read".
    const TABS: usize = 1;

    /// A key's press and release, as the keyboard sends them (so a focus it
    /// moves is a keyboard focus, and draws its ring).
    fn press(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        key: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(key)?;
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })?;
        draw(cx, handle)
    }

    fn open() -> Step {
        Box::new(|c, w, cx| c.toggle(w, cx))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "closed",
                data: FixtureNotificationsData::demo,
                permission: NotifyState::Granted,
                steps: vec![],
            },
            Scene {
                name: "open",
                data: FixtureNotificationsData::demo,
                permission: NotifyState::Granted,
                steps: vec![open()],
            },
            Scene {
                name: "expanded",
                data: FixtureNotificationsData::demo,
                permission: NotifyState::Granted,
                steps: vec![open(), Box::new(|c, _, cx| c.toggle_expanded("n2", cx))],
            },
            // U22c3: Tab with the drawer open is "Mark all read", with
            // its keyboard focus ring (`TABS`).
            Scene {
                name: FOCUS_SCENE,
                data: FixtureNotificationsData::demo,
                permission: NotifyState::Granted,
                steps: vec![open()],
            },
            Scene {
                name: "empty",
                data: || FixtureNotificationsData::new(vec![]),
                permission: NotifyState::Granted,
                steps: vec![open()],
            },
            Scene {
                name: "permission-off",
                data: FixtureNotificationsData::demo,
                permission: NotifyState::Default,
                steps: vec![open()],
            },
            Scene {
                name: "permission-blocked",
                data: || FixtureNotificationsData::new(vec![]),
                permission: NotifyState::Denied,
                steps: vec![open()],
            },
        ]
    }

    /// A rail-wide column (`w-72`, `border-l`, `bg-[var(--panel)]`) at the
    /// window's right edge, the drawer at its top (`px-2 pt-2`).
    struct Stage {
        center: Entity<NotificationCenter>,
        theme: ThemeName,
    }

    impl Render for Stage {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = Tokens::of(self.theme).palette;
            div()
                .size_full()
                .flex()
                .bg(hsla(p.background))
                .child(div().flex_1())
                .child(
                    div()
                        .w(px(288.))
                        .h_full()
                        .border_l_1()
                        .border_color(hsla(p.border))
                        .bg(hsla(p.panel))
                        .text_color(hsla(p.foreground))
                        .px(px(8.))
                        .pt(px(8.))
                        .child(self.center.clone()),
                )
        }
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let data: Arc<dyn NotificationsData> = Arc::new((scene.data)());
        let permission = scene.permission;
        let (handle, center): (AnyWindowHandle, Entity<NotificationCenter>) = {
            let mut center = None;
            let handle = cx.update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(720.), px(560.)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_window, cx| {
                        let c = cx.new(|cx| {
                            let mut c = NotificationCenter::new(data, Arc::new(NoOsNotifier), cx);
                            c.set_now(Some(DEMO_NOW));
                            c.set_host(
                                Host {
                                    active_workspace: Some("wks_demo".into()),
                                    active_session: None,
                                    beside: Vec::new(),
                                    attending: true,
                                    names: BTreeMap::from([
                                        ("wks_demo".to_owned(), "claudius".to_owned()),
                                        ("wks_other".to_owned(), "reports".to_owned()),
                                    ]),
                                    theme,
                                    permission,
                                },
                                cx,
                            );
                            c
                        });
                        center = Some(c.clone());
                        cx.new(|_| Stage { center: c, theme })
                    },
                )
            })?;
            (handle.0, center.unwrap())
        };
        draw(&mut cx, handle)?;
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                center.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        if scene.name == FOCUS_SCENE {
            for _ in 0..TABS {
                press(&mut cx, handle, "tab")?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-notifications-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: notifications_shots <out-dir>"))?;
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
