//! Screenshots of the pages' `<select>`s open inside the full shell (U37a):
//! MCP's scope, Usage's kind and AWS auth, Schedule's effort, Settings'
//! output style and a catalog enum (each found with the search box), and the new-workspace form's permission mode
//! and agent, each list dropped down over its page, over the bundled shell
//! fixture and each page crate's demo data, light and dark, at the default
//! window (1280 x 820), drawn offscreen by gpui's headless Metal renderer
//! (no window on screen, no Screen Recording grant).
//!
//! `cargo run -p claudius-app --example selects_shell_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-shell-select-<scene>.png` at
//! 2x, only `scene`'s when one is named. macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
#[path = "../tests/support/page_scenes.rs"]
mod page_scenes;

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_select::Answer;
    use claudius_settings::Scope;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Window,
        WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    use crate::page_scenes::{self, DEFAULT_SIZE, W1};

    type Act = fn(&mut Shell, &mut Window, &mut Context<Shell>);

    struct Scene {
        name: &'static str,
        url: String,
        /// Shows the form the select is on (after the route drew).
        form: Act,
        /// Opens the select (after the form drew).
        open: Act,
    }

    fn scenes() -> Vec<Scene> {
        let ws = |p: &str| format!("/{W1}/{p}");
        vec![
            Scene {
                name: "mcp-scope",
                url: ws("mcp"),
                form: |s, _, cx| {
                    let m = s.mcp_screen().unwrap();
                    m.update(cx, |m, cx| m.act(|p| p.toggle_add(), cx));
                },
                open: |s, _, cx| {
                    let m = s.mcp_screen().unwrap();
                    m.update(cx, |m, cx| {
                        m.select_answer(claudius_mcp::view::FormSelect::Scope, Answer::Open, cx)
                    });
                },
            },
            Scene {
                name: "usage-kind",
                url: "/usage".into(),
                form: |s, _, cx| {
                    let u = s.usage_screen().unwrap();
                    u.update(cx, |u, cx| {
                        u.act(
                            |p| {
                                p.open_add();
                                Vec::new()
                            },
                            cx,
                        )
                    });
                },
                open: |s, _, cx| {
                    let u = s.usage_screen().unwrap();
                    u.update(cx, |u, cx| {
                        u.select_answer(claudius_usage::view::FormSelect::Kind, Answer::Open, cx)
                    });
                },
            },
            Scene {
                name: "usage-bedrock-auth",
                url: "/usage".into(),
                form: |s, _, cx| {
                    let u = s.usage_screen().unwrap();
                    u.update(cx, |u, cx| {
                        u.act(
                            |p| {
                                p.open_add();
                                p.set_kind(claudius_usage::types::AccountKind::Bedrock);
                                Vec::new()
                            },
                            cx,
                        )
                    });
                },
                open: |s, _, cx| {
                    let u = s.usage_screen().unwrap();
                    u.update(cx, |u, cx| {
                        u.select_answer(claudius_usage::view::FormSelect::Auth, Answer::Open, cx)
                    });
                },
            },
            Scene {
                name: "schedule-effort",
                url: ws("schedule"),
                form: |s, _, cx| {
                    let sc = s.schedule_screen().unwrap();
                    sc.update(cx, |sc, cx| sc.act(|p| p.toggle_new(), cx));
                },
                open: |s, _, cx| {
                    let sc = s.schedule_screen().unwrap();
                    sc.update(cx, |sc, cx| sc.effort_answer(Answer::Open, cx));
                },
            },
            Scene {
                name: "settings-effort",
                url: "/settings".into(),
                form: |s, w, cx| {
                    let st = s.settings_screen().unwrap().clone();
                    st.update(cx, |st, cx| st.set_query("effort", w, cx));
                },
                open: |s, _, cx| {
                    let st = s.settings_screen().unwrap().clone();
                    st.update(cx, |st, cx| {
                        st.set_select_open(Scope::User, "catalog-effortLevel", true, cx)
                    });
                },
            },
            Scene {
                name: "settings-theme",
                url: "/settings".into(),
                form: |s, w, cx| {
                    let st = s.settings_screen().unwrap().clone();
                    st.update(cx, |st, cx| st.set_query("output style", w, cx));
                },
                open: |s, _, cx| {
                    let st = s.settings_screen().unwrap().clone();
                    st.update(cx, |st, cx| {
                        st.set_select_open(Scope::User, "settings-outputStyle", true, cx)
                    });
                },
            },
            Scene {
                name: "new-workspace-mode",
                url: format!("/{W1}"),
                form: |s, _, cx| s.open_new_workspace(cx),
                open: |s, _, cx| {
                    let f = s.workspace_form().unwrap();
                    f.update(cx, |f, cx| {
                        f.select_answer(
                            claudius_workspaces_ui::view::form::FormSelect::Mode,
                            Answer::Open,
                            cx,
                        )
                    });
                },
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
        let (w, h) = DEFAULT_SIZE;
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn claudius_app::data::ShellData> =
            Arc::new(claudius_app::fixture::FixtureShellData::builtin());
        let transcripts = page_scenes::transcripts();
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(w), px(h)),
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
        cx.update(|cx| {
            shell.update(cx, |s, cx| {
                page_scenes::install(s, cx);
                s.set_mcp_data(Arc::new(claudius_mcp::fixture::FixtureMcpData::demo()), cx);
            })
        });
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| s.open_url(&scene.url, cx)));
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, w, cx| {
            shell.update(cx, |s, cx| (scene.form)(s, w, cx))
        })?;
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, w, cx| {
            shell.update(cx, |s, cx| (scene.open)(s, w, cx))
        })?;
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-shell-select-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: selects_shell_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| o != scene.name) {
                    continue;
                }
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
