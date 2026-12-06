//! Screenshots of the Permissions page (U13g) over the fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant): the project file's rules with their
//! lint icons and denials, a typed rule's warnings, the local file, the
//! account side, the Auto mode tab and its reset confirm, a failed save's
//! banner, a narrow window, and the empty, loading and error states.
//!
//! `cargo run -p claudius-permissions --example permissions_shots --
//! <out-dir>` (from rust/app) writes `<theme>-permissions-<scene>.png` at
//! 2x. macOS only.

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
    use claudius_permissions::PermissionsData;
    use claudius_permissions::data::SaveReply;
    use claudius_permissions::fixture::{DEMO_CWD, FixturePermissionsData, Gate};
    use claudius_permissions::page::{Out, PermissionsPage};
    use claudius_permissions::types::{IaScope, RuleKind, Scope, Section, Tab};
    use claudius_permissions::view::PermissionsScreen;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Window,
        WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    type Step = Box<dyn Fn(&mut PermissionsScreen, &mut Window, &mut Context<PermissionsScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixturePermissionsData,
        width: f32,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut PermissionsScreen, &mut Window, &mut Context<PermissionsScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut PermissionsPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "rules",
                data: FixturePermissionsData::demo,
                width: 1280.,
                steps: vec![],
            },
            Scene {
                name: "draft-warnings",
                data: FixturePermissionsData::demo,
                width: 1280.,
                steps: vec![
                    step(|s, w, cx| s.type_rule(RuleKind::Allow, "Bash(PORT=* npm start)", w, cx)),
                    step(|s, w, cx| s.type_rule(RuleKind::Deny, "Write(./x) y\\(", w, cx)),
                ],
            },
            Scene {
                name: "local",
                data: FixturePermissionsData::demo,
                width: 1280.,
                steps: vec![page(|p| p.set_scope(Scope::Local))],
            },
            Scene {
                name: "account",
                data: FixturePermissionsData::demo,
                width: 1280.,
                steps: vec![page(|p| p.set_ia_scope(IaScope::Account))],
            },
            Scene {
                name: "auto-mode",
                data: FixturePermissionsData::demo,
                width: 1280.,
                steps: vec![
                    page(|p| p.set_ia_scope(IaScope::Account)),
                    page(|p| p.set_tab(Tab::AutoMode)),
                ],
            },
            Scene {
                name: "auto-mode-reset",
                data: FixturePermissionsData::demo,
                width: 1280.,
                steps: vec![
                    page(|p| p.set_ia_scope(IaScope::Account)),
                    page(|p| p.set_tab(Tab::AutoMode)),
                    page(|p| p.ask_reset()),
                ],
            },
            Scene {
                name: "auto-mode-empty",
                data: || {
                    let f = FixturePermissionsData::demo();
                    f.set_auto_mode(json!({}));
                    f
                },
                width: 1280.,
                steps: vec![
                    page(|p| p.set_ia_scope(IaScope::Account)),
                    page(|p| p.set_tab(Tab::AutoMode)),
                    step(|s, w, cx| {
                        s.type_section(
                            Section::Allow,
                            "Running the test suite\nReading the repo's own files",
                            w,
                            cx,
                        )
                    }),
                ],
            },
            Scene {
                name: "save-error",
                data: || {
                    let f = FixturePermissionsData::demo();
                    f.fail_saves(Some(SaveReply::Failed {
                        status: 500,
                        body: Some(json!({"error": "Couldn't save /Users/demo/src/claudius/.claude/settings.json: permission denied (EACCES). Check the file's permissions."})),
                    }));
                    f
                },
                width: 1280.,
                steps: vec![page(|p| p.add(RuleKind::Deny, "Bash(curl *)"))],
            },
            Scene {
                name: "narrow",
                data: FixturePermissionsData::demo,
                width: 820.,
                steps: vec![],
            },
            Scene {
                name: "empty",
                data: FixturePermissionsData::empty,
                width: 1280.,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixturePermissionsData::demo();
                    f.hold(Gate::Rules);
                    f
                },
                width: 1280.,
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixturePermissionsData::demo();
                    f.fail_rules(Some("HTTP 500"));
                    f
                },
                width: 1280.,
                steps: vec![],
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
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let data: Arc<dyn PermissionsData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<PermissionsScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(scene.width), px(1100.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| PermissionsScreen::new(data, cx)),
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(DEMO_CWD.into()), theme, cx)));
        draw(&mut cx, handle)?;
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-permissions-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: permissions_shots <out-dir>"))?;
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
