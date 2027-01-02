//! Screenshots of workspace management (U24) over the fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant): the new-workspace form (empty,
//! filled with the root's agents, Advanced with the sandbox, the model
//! list, an image icon, a refused create, an edit), the directory picker
//! (home, a folder, New folder with its error, the TCC heads-up, empty,
//! error), the context menu (its items, the rename prompt, the delete
//! confirm, opened at the window's bottom-right corner and clamped by its
//! measured size), the welcome page (with and without an account, and the
//! sign-in: starting, the code box empty and filled, completing, the
//! route's refusal) and the move-sessions prompt.
//!
//! `cargo run -p claudius-workspaces-ui --example workspaces_shots --
//! <out-dir>` (from rust/app) writes `<theme>-workspaces-<scene>.png` at 2x.
//! macOS only.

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
    use std::rc::Rc;
    use std::sync::Arc;

    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_workspaces_ui::fixture::{FixtureWorkspacesData, sample_workspace};
    use claudius_workspaces_ui::form::{Field, Toggle};
    use claudius_workspaces_ui::menu::MenuModel;
    use claudius_workspaces_ui::move_sessions::MoveSessionsPreview;
    use claudius_workspaces_ui::types::WorkspaceInfo;
    use claudius_workspaces_ui::view::move_sessions::move_sessions_prompt;
    use claudius_workspaces_ui::view::{Colors, h};
    use claudius_workspaces_ui::{
        DirectoryPicker, WelcomeScreen, WorkspaceForm, WorkspaceMenu, WorkspacesData,
    };
    use gpui::{
        AnyView, AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        IntoElement, ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions,
        div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    type Data = Arc<dyn WorkspacesData>;
    type Make = Box<dyn Fn(Data, ThemeName, &mut Window, &mut gpui::App) -> (AnyView, Step)>;
    /// Runs the scene's steps on the made view (each step then a draw).
    type Step = Box<dyn Fn(usize, &mut Window, &mut gpui::App) -> bool>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureWorkspacesData,
        make: Make,
        size: (f32, f32),
    }

    /// The window's page behind the dialogs: the theme's background.
    struct Host {
        inner: AnyView,
        theme: ThemeName,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let c = Colors::of(self.theme);
            div()
                .size_full()
                .bg(h(c.background))
                .child(self.inner.clone())
        }
    }

    type FormStep = fn(&mut WorkspaceForm, &mut Window, &mut Context<WorkspaceForm>);
    type PickerStep = fn(&mut DirectoryPicker, &mut Window, &mut Context<DirectoryPicker>);
    type MenuStep = fn(&mut WorkspaceMenu, &mut Window, &mut Context<WorkspaceMenu>);
    type WelcomeStep = fn(&mut WelcomeScreen, &mut Window, &mut Context<WelcomeScreen>);

    fn png() -> Vec<u8> {
        let img = image::RgbaImage::from_fn(64, 64, |x, y| {
            let t = (x + y) as f32 / 126.;
            image::Rgba([
                (217. * (1. - t) + 46. * t) as u8,
                (119. * (1. - t) + 157. * t) as u8,
                (87. * (1. - t) + 143. * t) as u8,
                255,
            ])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn edit_ws() -> WorkspaceInfo {
        let mut w = sample_workspace(
            "wks_000000000001",
            "Claudius",
            "/Users/demo/projects/claudius",
            "#5588dd",
        );
        w["defaults"] = json!({"model": "opus", "permissionMode": "acceptEdits", "agent": "reviewer",
            "maxBudgetUsd": 5, "maxTurns": 60, "sandboxEnabled": true,
            "sandboxNetworkAllowedDomains": ["api.github.com", "registry.npmjs.org"],
            "systemPromptAppend": "Prefer small, reviewable commits."});
        WorkspaceInfo::from_json(&w).unwrap()
    }

    fn form(initial: Option<fn() -> WorkspaceInfo>, steps: Vec<FormStep>) -> Make {
        Box::new(move |data, theme, _, cx| {
            let initial = initial.map(|f| f());
            let e: Entity<WorkspaceForm> =
                cx.new(|cx| WorkspaceForm::new(data, initial, Vec::new(), theme, cx));
            let steps = steps.clone();
            let f = e.clone();
            let run: Step = Box::new(move |i, window, cx| {
                let Some(s) = steps.get(i) else { return false };
                f.update(cx, |f, cx| s(f, window, cx));
                true
            });
            (e.into(), run)
        })
    }

    fn picker(at: Option<&'static str>, steps: Vec<PickerStep>) -> Make {
        Box::new(move |data, theme, _, cx| {
            let e: Entity<DirectoryPicker> = cx
                .new(|cx| DirectoryPicker::new(data, at.map(str::to_owned), Vec::new(), theme, cx));
            let steps = steps.clone();
            let p = e.clone();
            let run: Step = Box::new(move |i, window, cx| {
                let Some(s) = steps.get(i) else { return false };
                p.update(cx, |p, cx| s(p, window, cx));
                true
            });
            (e.into(), run)
        })
    }

    fn menu(steps: Vec<MenuStep>) -> Make {
        menu_at((24., 40.), steps)
    }

    fn menu_at(at: (f32, f32), steps: Vec<MenuStep>) -> Make {
        Box::new(move |data, theme, _, cx| {
            let ws = WorkspaceInfo::from_json(&sample_workspace(
                "wks_000000000001",
                "Claudius",
                "/Users/demo/projects/claudius",
                "#5588dd",
            ))
            .unwrap();
            let e: Entity<WorkspaceMenu> =
                cx.new(|cx| WorkspaceMenu::new(data, ws, at, true, 0, theme, cx));
            let steps = steps.clone();
            let m = e.clone();
            let run: Step = Box::new(move |i, window, cx| {
                let Some(s) = steps.get(i) else { return false };
                m.update(cx, |m, cx| s(m, window, cx));
                true
            });
            (e.into(), run)
        })
    }

    fn welcome() -> Make {
        welcome_steps(vec![])
    }

    fn welcome_steps(steps: Vec<WelcomeStep>) -> Make {
        Box::new(move |data, theme, _, cx| {
            let e: Entity<WelcomeScreen> = cx.new(|cx| WelcomeScreen::new(data, theme, cx));
            let steps = steps.clone();
            let w = e.clone();
            let run: Step = Box::new(move |i, window, cx| {
                let Some(s) = steps.get(i) else { return false };
                w.update(cx, |w, cx| s(w, window, cx));
                true
            });
            (e.into(), run)
        })
    }

    fn signed_out() -> FixtureWorkspacesData {
        let f = FixtureWorkspacesData::demo();
        f.set_accounts(false);
        f
    }

    const CODE: &str = "Xq7v2kR9pL4mN8sT1wY6zB3cD5fG0hJ#s7Kp2Lq9";

    struct MoveHost {
        theme: ThemeName,
    }

    impl Render for MoveHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = MoveSessionsPreview {
                count: Some(12),
                busy: 1,
                shared_with: vec!["Docs".into()],
                from: "/Users/demo/projects/claudius".into(),
                to: "/Users/demo/code/claudius".into(),
            };
            move_sessions_prompt(
                &p,
                &Colors::of(self.theme),
                Rc::new(|_, _, _| {}),
                None,
                window,
                cx,
            )
        }
    }

    fn move_prompt() -> Make {
        Box::new(|_, theme, _, cx| {
            let e = cx.new(|_| MoveHost { theme });
            (e.into(), Box::new(|_, _, _| false))
        })
    }

    fn type_field(
        f: &mut WorkspaceForm,
        field: Field,
        text: &str,
        w: &mut Window,
        cx: &mut Context<WorkspaceForm>,
    ) {
        f.type_into(field, text, w, cx);
    }

    fn scenes() -> Vec<Scene> {
        let wide = (1100., 820.);
        let tall = (1100., 1200.);
        vec![
            Scene {
                name: "form-new",
                data: FixtureWorkspacesData::demo,
                make: form(None, vec![]),
                size: wide,
            },
            Scene {
                name: "form-filled",
                data: FixtureWorkspacesData::demo,
                make: form(
                    None,
                    vec![
                        |f, w, cx| type_field(f, Field::Name, "Claudius", w, cx),
                        |f, w, cx| {
                            type_field(f, Field::RootPath, "/Users/demo/projects/claudius", w, cx)
                        },
                        |f, _, cx| {
                            f.act(
                                |m| {
                                    m.default_agent = "reviewer".into();
                                    m.icon.color = "#2e9d8f".into();
                                    Vec::new()
                                },
                                cx,
                            )
                        },
                    ],
                ),
                size: wide,
            },
            Scene {
                name: "form-advanced",
                data: FixtureWorkspacesData::demo,
                make: form(
                    None,
                    vec![
                        |f, w, cx| type_field(f, Field::Name, "Claudius", w, cx),
                        |f, w, cx| {
                            type_field(f, Field::RootPath, "/Users/demo/projects/claudius", w, cx)
                        },
                        |f, _, cx| {
                            f.act(
                                |m| {
                                    m.show_advanced = true;
                                    m.set_toggle(Toggle::Sandbox, true);
                                    m.set_toggle(Toggle::Ephemeral, true);
                                    Vec::new()
                                },
                                cx,
                            )
                        },
                        |f, w, cx| type_field(f, Field::Budget, "5", w, cx),
                        |f, w, cx| {
                            type_field(
                                f,
                                Field::SandboxDomains,
                                "api.github.com\nregistry.npmjs.org",
                                w,
                                cx,
                            )
                        },
                    ],
                ),
                size: tall,
            },
            Scene {
                name: "form-models",
                data: FixtureWorkspacesData::demo,
                make: form(None, vec![|f, _, cx| f.toggle_model_picker(cx)]),
                size: wide,
            },
            Scene {
                name: "form-image",
                data: FixtureWorkspacesData::demo,
                make: form(
                    None,
                    vec![
                        |f, w, cx| type_field(f, Field::Name, "Website", w, cx),
                        |f, w, cx| {
                            type_field(f, Field::RootPath, "/Users/demo/projects/website", w, cx)
                        },
                        |f, _, cx| f.pick_image(png(), "logo.png", cx),
                    ],
                ),
                size: wide,
            },
            Scene {
                name: "form-error",
                data: FixtureWorkspacesData::demo,
                make: form(
                    None,
                    vec![
                        |f, w, cx| type_field(f, Field::Name, "Gone", w, cx),
                        |f, w, cx| type_field(f, Field::RootPath, "/Users/demo/gone", w, cx),
                        |f, _, cx| f.submit(cx),
                    ],
                ),
                size: wide,
            },
            Scene {
                name: "form-edit",
                data: FixtureWorkspacesData::demo,
                make: form(Some(edit_ws), vec![]),
                size: tall,
            },
            Scene {
                name: "picker",
                data: FixtureWorkspacesData::demo,
                make: picker(None, vec![]),
                size: wide,
            },
            Scene {
                name: "picker-folder",
                data: FixtureWorkspacesData::demo,
                make: picker(Some("/Users/demo/projects/claudius"), vec![]),
                size: wide,
            },
            Scene {
                name: "picker-new-folder",
                data: FixtureWorkspacesData::demo,
                make: picker(
                    Some("/Users/demo/projects"),
                    vec![
                        |p, _, cx| {
                            p.act(
                                |m| {
                                    m.open_create();
                                    Vec::new()
                                },
                                cx,
                            )
                        },
                        |p, w, cx| p.type_new_name("website", w, cx),
                        |p, _, cx| p.submit_create(cx),
                    ],
                ),
                size: wide,
            },
            Scene {
                name: "picker-tcc",
                data: FixtureWorkspacesData::demo,
                make: picker(
                    None,
                    vec![|p, _, cx| p.act(|m| m.load(Some("/Users/demo/Desktop".into())), cx)],
                ),
                size: wide,
            },
            Scene {
                name: "picker-empty",
                data: FixtureWorkspacesData::demo,
                make: picker(Some("/Users/demo/projects/notes"), vec![]),
                size: wide,
            },
            Scene {
                name: "picker-error",
                data: || {
                    let f = FixtureWorkspacesData::demo();
                    f.fail_list(Some("path outside allowed root"));
                    f
                },
                make: picker(Some("/etc"), vec![]),
                size: wide,
            },
            Scene {
                name: "menu",
                data: FixtureWorkspacesData::demo,
                make: menu(vec![]),
                size: (640., 420.),
            },
            Scene {
                name: "menu-rename",
                data: FixtureWorkspacesData::demo,
                make: menu(vec![|m, _, cx| {
                    m.act(
                        |m: &mut MenuModel| {
                            m.rename();
                            Vec::new()
                        },
                        cx,
                    )
                }]),
                size: (900., 600.),
            },
            Scene {
                name: "menu-delete",
                data: FixtureWorkspacesData::demo,
                make: menu(vec![|m, _, cx| {
                    m.act(
                        |m: &mut MenuModel| {
                            m.delete();
                            Vec::new()
                        },
                        cx,
                    )
                }]),
                size: (900., 600.),
            },
            Scene {
                name: "welcome",
                data: FixtureWorkspacesData::demo,
                make: welcome(),
                size: wide,
            },
            Scene {
                name: "welcome-sign-in",
                data: || {
                    let f = FixtureWorkspacesData::demo();
                    f.set_accounts(false);
                    f
                },
                make: welcome(),
                size: wide,
            },
            Scene {
                name: "welcome-starting",
                data: || {
                    let f = signed_out();
                    f.hold_oauth(true);
                    f
                },
                make: welcome_steps(vec![|w, _, cx| w.sign_in(cx)]),
                size: wide,
            },
            Scene {
                name: "welcome-code",
                data: signed_out,
                make: welcome_steps(vec![|w, _, cx| w.sign_in(cx)]),
                size: wide,
            },
            Scene {
                name: "welcome-code-filled",
                data: signed_out,
                make: welcome_steps(vec![|w, _, cx| w.sign_in(cx), |w, window, cx| {
                    w.type_code(CODE, window, cx)
                }]),
                size: wide,
            },
            Scene {
                name: "welcome-completing",
                data: || {
                    let f = signed_out();
                    f.set_oauth_complete(Some(Ok(())));
                    f
                },
                make: welcome_steps(vec![
                    |w, _, cx| w.sign_in(cx),
                    |w, window, cx| w.type_code(CODE, window, cx),
                    // The request out (the fixture answers at once).
                    |w, _, cx| {
                        w.act(
                            |m| {
                                m.busy = true;
                                Vec::new()
                            },
                            cx,
                        )
                    },
                ]),
                size: wide,
            },
            Scene {
                name: "welcome-refused",
                data: signed_out,
                make: welcome_steps(vec![
                    |w, _, cx| w.sign_in(cx),
                    |w, window, cx| w.type_code(CODE, window, cx),
                    |w, _, cx| w.confirm(cx),
                ]),
                size: wide,
            },
            Scene {
                name: "menu-edge",
                data: FixtureWorkspacesData::demo,
                // A right-click at the bottom-right corner: the panel
                // clamped 8 px in by its drawn size.
                make: menu_at((636., 416.), vec![]),
                size: (640., 420.),
            },
            Scene {
                name: "move-sessions",
                data: FixtureWorkspacesData::demo,
                make: move_prompt(),
                size: wide,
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
            claudius_overlays::bind(cx);
        });
        let data: Data = Arc::new((scene.data)());
        let mut step: Option<Step> = None;
        let (w, h) = scene.size;
        let handle: AnyWindowHandle = cx.update(|cx| {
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
                    let (inner, s) = (scene.make)(data, theme, window, cx);
                    step = Some(s);
                    cx.new(|_| Host { inner, theme })
                },
            )
            .map(|(handle, _)| handle)
        })?;
        draw(&mut cx, handle)?;
        let step = step.expect("the scene's view");
        let mut i = 0;
        loop {
            let more = cx.update_window(handle, |_, window, cx| step(i, window, cx))?;
            if !more {
                break;
            }
            draw(&mut cx, handle)?;
            i += 1;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-workspaces-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: workspaces_shots <out-dir>"))?;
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
