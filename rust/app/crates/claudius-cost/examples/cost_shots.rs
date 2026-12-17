//! Screenshots of the Cost page (U14a) over the demo fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant): the spend view, its second sessions
//! page sorted by turns, the account scope, the limits panel (and a
//! breached cap), an empty project, the loading state and the errors.
//!
//! `cargo run -p claudius-cost --example cost_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-cost-<scene>.png` at 2x. macOS only.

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

    use claudius_cost::data::CostData;
    use claudius_cost::fixture::{Answer, DEMO_CWD, FixtureCostData, demo_limits};
    use claudius_cost::page::{CostPage, Scope, SortKey, View};
    use claudius_cost::view::{CostScreen, RouteInfo};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent,
        KeyUpEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    /// 2026-12-06 11:30 local-ish: the demo's "now".
    const NOW: f64 = 1_796_556_600_000.0;

    fn now() -> f64 {
        NOW
    }

    type Step = Box<dyn Fn(&mut CostPage) -> Vec<claudius_cost::page::Req>>;

    struct Scene {
        name: &'static str,
        height: f32,
        data: Box<dyn Fn() -> FixtureCostData>,
        steps: Vec<Step>,
        /// Scroll the body this far down (px) before the shot.
        scroll: f32,
    }

    fn demo() -> FixtureCostData {
        FixtureCostData::demo_at(NOW)
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "spend",
                height: 1500.,
                data: Box::new(demo),
                steps: Vec::new(),
                scroll: 0.,
            },
            Scene {
                name: "spend-bottom",
                height: 900.,
                data: Box::new(demo),
                steps: vec![Box::new(|p| {
                    p.table(|t, n| {
                        t.toggle(SortKey::NumTurns);
                        t.next(n);
                    });
                    Vec::new()
                })],
                scroll: 1200.,
            },
            Scene {
                name: "account",
                height: 600.,
                data: Box::new(demo),
                steps: vec![Box::new(|p| p.set_scope(Scope::Account))],
                scroll: 0.,
            },
            Scene {
                name: "limits",
                height: 1000.,
                data: Box::new(demo),
                steps: vec![Box::new(|p| p.set_view(View::Limits))],
                scroll: 0.,
            },
            Scene {
                name: "limits-breached",
                height: 1000.,
                data: Box::new(|| {
                    let f = demo();
                    let mut l = demo_limits(NOW);
                    l.limits.project_daily_usd = Some(2.0);
                    f.set_limits(Answer::Ready(Ok(Some(l))));
                    f
                }),
                steps: vec![Box::new(|p| p.set_view(View::Limits))],
                scroll: 0.,
            },
            Scene {
                name: "empty",
                height: 1000.,
                data: Box::new(FixtureCostData::empty),
                steps: Vec::new(),
                scroll: 0.,
            },
            Scene {
                name: "loading",
                height: 900.,
                data: Box::new(|| {
                    let f = demo();
                    f.set_cost(Answer::Pending);
                    f.set_loops(Answer::Pending);
                    f.set_price_status(Answer::Pending);
                    f
                }),
                steps: Vec::new(),
                scroll: 0.,
            },
            Scene {
                name: "errors",
                height: 1000.,
                data: Box::new(|| {
                    let f = FixtureCostData::empty();
                    f.set_cost(Answer::Ready(Err("HTTP 500".into())));
                    f.set_loops(Answer::Ready(Err("HTTP 400".into())));
                    f.set_refresh(Answer::Ready(Ok(serde_json::json!({
                        "ok": false, "models": 84, "source": "https://example.invalid/prices.json",
                        "reason": "fetch failed: getaddrinfo ENOTFOUND raw.githubusercontent.com"
                    }))));
                    f
                }),
                steps: vec![Box::new(CostPage::refresh_prices)],
                scroll: 0.,
            },
        ]
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The account card's "Open Anthropic usage dashboard" CTA: accent
        // fill, so the ring is the foreground's.
        ("focus-dashboard", "account", 8),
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
        let data: Arc<dyn CostData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<CostScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| {
                    cx.new(|cx| {
                        let mut s = CostScreen::new(data, cx);
                        s.set_clock(now);
                        s
                    })
                },
            )
        })?;
        cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.sync(
                    Some(RouteInfo {
                        workspace: "wks_3f2a9c81d0e4".into(),
                        cwd: Some(DEMO_CWD.into()),
                    }),
                    theme,
                    cx,
                )
            })
        });
        draw(&mut cx, handle)?;
        for step in &scene.steps {
            cx.update(|cx| screen.update(cx, |s, cx| s.act(|p| step(p), cx)));
            draw(&mut cx, handle)?;
        }
        if scene.scroll > 0. {
            cx.update(|cx| screen.update(cx, |s, _| s.scroll_to(scene.scroll)));
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-cost-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: cost_shots <out-dir>"))?;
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
