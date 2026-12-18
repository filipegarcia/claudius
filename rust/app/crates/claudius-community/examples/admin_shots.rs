//! Screenshots of the Community page's AdminPanel (U16d) over the
//! fixture's admin side, light and dark, drawn offscreen by gpui's headless
//! Metal renderer: the panel as it opens (the lists in), the forms filled
//! (the slug's error, the purge note, a server error), the community
//! disabled (the re-enable state), a confirm (clear), the room select
//! open, and a field clicked into, with its focus ring (U22k5c1).
//!
//! `cargo run -p claudius-community --example admin_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-community-<scene>.png` at 2x
//! (every scene, or the one named). macOS only.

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

    use chrono::FixedOffset;
    use claudius_community::CommunityData;
    use claudius_community::admin::Field;
    use claudius_community::fixture::FixtureCommunityData;
    use claudius_community::page::{CommunityPage, Local, Req};
    use claudius_community::types::Consent;
    use claudius_community::view::{AdminSelect, CommunityScreen};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_select::Answer;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Modifiers,
        MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Window, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    /// 2026-12-06 16:00 UTC.
    const NOW: f64 = 1_796_572_800_000.;

    fn now() -> f64 {
        NOW
    }

    type Step = Box<dyn Fn(&mut CommunityScreen, &mut Window, &mut Context<CommunityScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureCommunityData,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut CommunityScreen, &mut Window, &mut Context<CommunityScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut CommunityPage) -> Vec<Req> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn typ(f: Field, text: &'static str) -> Step {
        Box::new(move |s, w, cx| s.type_admin(f, text, w, cx))
    }

    fn admin() -> FixtureCommunityData {
        let f = FixtureCommunityData::demo_at(NOW);
        f.set_admin(true);
        f.admin_db(|db| db.purged = 4);
        f
    }

    fn opened() -> Step {
        page(|p| {
            p.toggle_admin();
            Vec::new()
        })
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "admin-panel",
                data: admin,
                steps: vec![opened()],
            },
            Scene {
                name: "admin-panel-filled",
                data: || {
                    let f = admin();
                    f.admin_db(|db| {
                        db.errors
                            .push(("POST /banned-words".into(), "word already listed".into()))
                    });
                    f
                },
                steps: vec![
                    opened(),
                    typ(Field::KillReason, "Upgrading the chat server"),
                    typ(Field::AnnounceBody, "Maintenance tonight at 22:00 UTC."),
                    typ(Field::Slug, "-Release Notes"),
                    typ(Field::Name, "#release-notes"),
                    typ(Field::Keep, "250"),
                    typ(Field::BanValue, "troll"),
                    typ(Field::BanReason, "link spam"),
                    page(CommunityPage::panel_add_ban),
                    typ(Field::Word, "free crypto"),
                    page(CommunityPage::panel_add_word),
                ],
            },
            Scene {
                name: "admin-disabled",
                data: admin,
                steps: vec![opened()],
            },
            Scene {
                name: "admin-confirm",
                data: admin,
                steps: vec![
                    opened(),
                    page(|p| {
                        p.panel_ask_clear();
                        Vec::new()
                    }),
                ],
            },
            Scene {
                name: "admin-room-select",
                data: admin,
                steps: vec![
                    opened(),
                    step(|s, _, cx| s.admin_select_answer(AdminSelect::Room, Answer::Open, cx)),
                ],
            },
            // U22k5c1: see `FOCUSED`.
            Scene {
                name: "admin-field-focused",
                data: admin,
                steps: vec![opened(), typ(Field::Slug, "release-notes")],
            },
        ]
    }

    /// The scenes shot with a text field clicked into (U22k5c1): the
    /// field's name (its placeholder).
    const FOCUSED: [(&str, &str); 1] = [("admin-field-focused", "slug (e.g. announcements)")];

    /// A click into the text field named `name` (found through
    /// claudius-a11y's probe), as the pointer sends it.
    fn click_field(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        name: &str,
    ) -> anyhow::Result<()> {
        let at = cx
            .update_window(handle, |_, window, _| {
                claudius_a11y::probe::field(window, name).map(|f| f.bounds)
            })?
            .ok_or_else(|| anyhow::anyhow!("no field {name:?} was drawn"))?
            .center();
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }),
                cx,
            );
        })?;
        draw(cx, handle)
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
        let fixture = (scene.data)();
        let data: Arc<dyn CommunityData> = Arc::new(fixture.clone());
        let local = Local {
            consent: Some(Consent::Yes),
            nick: Some("linus".into()),
            ..Local::default()
        };
        let (handle, screen): (AnyWindowHandle, Entity<CommunityScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(1640.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| CommunityScreen::new(data, local, cx)),
            )
        })?;
        cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.set_clock(now, FixedOffset::east_opt(0));
                s.sync(true, theme, cx)
            })
        });
        draw(&mut cx, handle)?;
        if scene.name.starts_with("admin-disabled") {
            fixture.push_frame(
                "general",
                json!({"type": "community_state", "enabled": false, "reason": "maintenance window"}),
            );
            draw(&mut cx, handle)?;
        }
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        if let Some((_, field)) = FOCUSED.iter().find(|(name, _)| *name == scene.name) {
            click_field(&mut cx, handle, field)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-community-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: admin_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        // The focused scene finds its field through the probe; it draws
        // nothing.
        claudius_a11y::probe::enable();
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes()
                .into_iter()
                .filter(|s| only.as_deref().is_none_or(|o| o == s.name))
            {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
