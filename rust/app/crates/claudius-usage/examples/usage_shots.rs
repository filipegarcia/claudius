//! Screenshots of the Account page (U14b) over the demo fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant): the accounts and the spend overview
//! by project and by account, the read-only sections, each of the Add
//! form's bodies (browser sign-in, its code box, the pasted key with an
//! error, Bedrock), an on-hold sign-in's notice and appeal link (CC
//! 2.1.330), the delete confirm, an empty machine, the loading state and the
//! errors.
//!
//! `cargo run -p claudius-usage --example usage_shots -- <out-dir> [scene]`
//! (from rust/app) writes `<theme>-usage-<scene>.png` at 2x. macOS only.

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

    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_usage::data::UsageData;
    use claudius_usage::fixture::{Answer, FixtureUsageData};
    use claudius_usage::overview::Mode;
    use claudius_usage::page::{Field, Mutation, Req, UsagePage};
    use claudius_usage::sign_in::OAuthError;
    use claudius_usage::types::{AccountKind, BedrockAuth, ProfileInfo};
    use claudius_usage::view::{FormSelect, Slot, UsageScreen};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent,
        KeyUpEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    /// 2026-12-06 11:30 UTC: the demo's "now".
    const NOW: f64 = 1_796_556_600_000.0;

    fn now() -> f64 {
        NOW
    }

    type Step = Box<dyn Fn(&mut UsagePage) -> Vec<Req>>;

    struct Scene {
        name: &'static str,
        height: f32,
        data: Box<dyn Fn() -> FixtureUsageData>,
        steps: Vec<Step>,
        fills: Vec<(Slot, &'static str)>,
        /// Steps after the fills.
        after: Vec<Step>,
        scroll: f32,
        /// The Add form select left open (U37a).
        open: Option<FormSelect>,
    }

    fn demo() -> FixtureUsageData {
        FixtureUsageData::demo_at(NOW)
    }

    fn scene(name: &'static str, height: f32) -> Scene {
        Scene {
            name,
            height,
            data: Box::new(demo),
            steps: Vec::new(),
            fills: Vec::new(),
            after: Vec::new(),
            scroll: 0.,
            open: None,
        }
    }

    fn step(f: impl Fn(&mut UsagePage) -> Vec<Req> + 'static) -> Step {
        Box::new(f)
    }

    fn edit(f: impl Fn(&mut UsagePage) + 'static) -> Step {
        Box::new(move |p| {
            f(p);
            Vec::new()
        })
    }

    fn scenes() -> Vec<Scene> {
        vec![
            scene("overview", 1500.),
            Scene {
                steps: vec![
                    edit(|p| p.set_mode(Mode::Account)),
                    edit(|p| p.set_range(90)),
                    edit(|p| p.toggle_show_all(0)),
                ],
                scroll: 330.,
                ..scene("by-account", 1300.)
            },
            Scene {
                scroll: 1480.,
                ..scene("sections", 1200.)
            },
            Scene {
                steps: vec![edit(UsagePage::open_add)],
                fills: vec![(Slot::Label, "Second Max")],
                ..scene("add-browser", 900.)
            },
            Scene {
                steps: vec![edit(UsagePage::open_add)],
                fills: vec![(Slot::Label, "Second Max")],
                after: vec![step(UsagePage::start_browser_login)],
                ..scene("add-flow", 900.)
            },
            Scene {
                data: Box::new(|| {
                    let f = demo();
                    f.set_add(Some(Answer::Ready(Err("invalid API key format".into()))));
                    f
                }),
                steps: vec![
                    edit(UsagePage::open_add),
                    edit(|p| p.set_kind(AccountKind::ApiKey)),
                ],
                fills: vec![
                    (Slot::Label, "Work API 2"),
                    (Slot::SecretApi, "not-a-real-key-1234"),
                ],
                after: vec![step(UsagePage::submit)],
                ..scene("add-paste", 900.)
            },
            Scene {
                data: Box::new(|| {
                    let f = demo();
                    let appeal =
                        "https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666";
                    let notice =
                        claudius_core::account_oauth::account_on_hold_sign_in_notice(appeal);
                    f.set_oauth_complete(Some(Answer::Ready(Err(OAuthError::with_appeal(
                        notice, appeal,
                    )))));
                    f
                }),
                steps: vec![edit(UsagePage::open_add)],
                fills: vec![(Slot::Label, "Work")],
                after: vec![
                    step(UsagePage::start_browser_login),
                    step(|p| {
                        p.set_text(Field::OauthCode, "code#x");
                        p.complete_browser_login()
                    }),
                ],
                ..scene("add-on-hold", 900.)
            },
            Scene {
                steps: vec![
                    edit(UsagePage::open_add),
                    edit(|p| p.set_kind(AccountKind::Bedrock)),
                    edit(|p| p.set_bedrock_auth(BedrockAuth::AccessKeys)),
                    edit(UsagePage::toggle_advanced),
                    edit(|p| p.set_prefix(Some("eu"))),
                ],
                fills: vec![
                    (Slot::Label, "AWS eu"),
                    (Slot::Region, "eu-central-1"),
                    (Slot::AccessKeyId, "AKIADEMO0000EXAMPLE"),
                    (Slot::SecretAws, "demo-secret"),
                ],
                ..scene("add-bedrock", 1200.)
            },
            Scene {
                steps: vec![edit(UsagePage::open_add)],
                fills: vec![(Slot::Label, "Second Max")],
                open: Some(FormSelect::Kind),
                ..scene("add-kind-list", 900.)
            },
            Scene {
                steps: vec![
                    edit(UsagePage::open_add),
                    edit(|p| p.set_kind(AccountKind::Bedrock)),
                ],
                fills: vec![(Slot::Label, "AWS eu")],
                open: Some(FormSelect::Auth),
                ..scene("add-bedrock-auth-list", 1000.)
            },
            Scene {
                steps: vec![step(|p| p.ask_delete("acc_51d0e9a2"))],
                ..scene("confirm", 800.)
            },
            Scene {
                data: Box::new(FixtureUsageData::empty),
                ..scene("empty", 1500.)
            },
            Scene {
                data: Box::new(|| {
                    let f = demo();
                    f.set_accounts(Some(Answer::Pending));
                    f.set_sessions(Answer::Pending);
                    f.set_overview(Answer::Pending);
                    f
                }),
                ..scene("loading", 900.)
            },
            Scene {
                data: Box::new(|| {
                    let f = demo();
                    f.set_overview(Answer::Ready(Err("HTTP 500".into())));
                    f.set_account(Answer::Ready(Err("session not found".into())));
                    f.set_mutation(Some(Answer::Ready(Mutation::Refused(
                        "profile not found".into(),
                    ))));
                    f.set_profile(Some(Answer::Ready(Ok(Some(ProfileInfo {
                        provider: Some("firstParty".into()),
                        profile_id: "acc_3f2a9c81".into(),
                        profile_label: "Personal Max".into(),
                        profile_kind: "oauth-token".into(),
                        errored: true,
                        error: Some("OAuth profile lookup failed: 401".into()),
                        ..ProfileInfo::default()
                    })))));
                    f
                }),
                steps: vec![step(|p| p.switch("acc_51d0e9a2"))],
                ..scene("errors", 1100.)
            },
        ]
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The header's Refresh button.
        ("focus-refresh", "overview", 2),
    ];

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

    /// The keyboard focus on the page's `tabs`-th tab stop (from 2: the
    /// first comes from `focus_next`, since gpui-kit's Tab binding needs a
    /// focused element, and the rest from the Tab key).
    fn tab_to(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        tabs: usize,
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| window.focus_next(cx))?;
        draw(cx, handle)?;
        for _ in 1..tabs {
            press(cx, handle, "tab")?;
        }
        Ok(())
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

    fn shoot(
        theme: ThemeName,
        scene: &Scene,
        focus: Option<(&str, usize)>,
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let data: Arc<dyn UsageData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<UsageScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| {
                    cx.new(|cx| {
                        let mut s = UsageScreen::new(data, cx);
                        s.set_clock(now);
                        s
                    })
                },
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(true, theme, cx)));
        draw(&mut cx, handle)?;
        for step in &scene.steps {
            cx.update(|cx| screen.update(cx, |s, cx| s.act(|p| step(p), cx)));
            draw(&mut cx, handle)?;
        }
        for (slot, text) in &scene.fills {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| s.fill(*slot, text, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        for step in &scene.after {
            cx.update(|cx| screen.update(cx, |s, cx| s.act(|p| step(p), cx)));
            draw(&mut cx, handle)?;
        }
        if scene.scroll > 0. {
            cx.update(|cx| screen.update(cx, |s, _| s.scroll_to(scene.scroll)));
            draw(&mut cx, handle)?;
        }
        if let Some(which) = scene.open {
            cx.update(|cx| {
                screen.update(cx, |s, cx| {
                    s.select_answer(which, claudius_select::Answer::Open, cx)
                })
            });
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-usage-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: usage_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Dark, ThemeName::Light] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| o != scene.name) {
                    continue;
                }
                let path = shoot(theme, &scene, None, &out)?;
                println!("{}", path.display());
            }
            for (name, base, tabs) in FOCUS {
                if only.as_deref().is_some_and(|o| o != name) {
                    continue;
                }
                let scene = scenes()
                    .into_iter()
                    .find(|s| s.name == base)
                    .expect("the focus shot's scene");
                let path = shoot(theme, &scene, Some((name, tabs)), &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
