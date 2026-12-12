//! Screenshots of the Assets page (U12d) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the grid with its thumbnails, a hovered
//! tile, the image and file filters, a search, the Account scope (its note
//! and the broken thumbnails of another project's cwd), Load more, the
//! detail of an image (its uses), of a PDF (no uses) and while its uses
//! load, the delete confirm (and after Tab: Cancel focused from the
//! keyboard, U12d3) and "Deleting…", the keyboard's focus ring on a tile
//! and on the detail's Delete (U22k), and the empty, loading and error
//! states.
//!
//! `cargo run -p claudius-assets --example assets_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-assets-<scene>.png` at 2x. macOS only.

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

    use claudius_assets::AssetsData;
    use claudius_assets::fixture::{DEMO_CWD, FixtureAssetsData, Gate};
    use claudius_assets::page::{AssetsPage, Out};
    use claudius_assets::types::{IaScope, TypeFilter};
    use claudius_assets::view::AssetsScreen;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Keystroke,
        Window, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut AssetsScreen, &mut Window, &mut Context<AssetsScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureAssetsData,
        width: f32,
        steps: Vec<Step>,
        /// Keys pressed after the steps.
        keys: &'static [&'static str],
    }

    fn step(
        f: impl Fn(&mut AssetsScreen, &mut Window, &mut Context<AssetsScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut AssetsPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    /// The focus on the page's `n`th tab stop.
    fn focus_stop(n: usize) -> Step {
        Box::new(move |_, window, cx| {
            for _ in 0..n {
                window.focus_next(cx);
            }
        })
    }

    fn scene(name: &'static str, steps: Vec<Step>) -> Scene {
        Scene {
            name,
            data: FixtureAssetsData::demo,
            width: 1280.,
            steps,
            keys: &[],
        }
    }

    fn scenes() -> Vec<Scene> {
        vec![
            scene("grid", vec![]),
            Scene {
                width: 900.,
                ..scene("grid-narrow", vec![])
            },
            scene(
                "hover",
                vec![step(|s, _, cx| {
                    let key = s.page().map(|p| p.items[1].key());
                    s.set_hovered(key, cx)
                })],
            ),
            scene("images", vec![page(|p| p.set_type(TypeFilter::Image))]),
            scene("files", vec![page(|p| p.set_type(TypeFilter::File))]),
            scene("search", vec![step(|s, w, cx| s.search("3fa85f6", w, cx))]),
            scene("account", vec![page(|p| p.set_ia_scope(IaScope::Account))]),
            Scene {
                data: || {
                    let f = FixtureAssetsData::demo();
                    f.set_page_size(4);
                    f
                },
                ..scene("load-more", vec![])
            },
            scene("detail", vec![page(|p| p.select(0))]),
            scene("detail-pdf", vec![page(|p| p.select(2))]),
            Scene {
                data: || {
                    let f = FixtureAssetsData::demo();
                    f.hold(Gate::Uses);
                    f
                },
                ..scene("detail-loading", vec![page(|p| p.select(1))])
            },
            scene(
                "confirm",
                vec![page(|p| p.select(0)), page(AssetsPage::ask_delete)],
            ),
            Scene {
                keys: &["tab"],
                ..scene(
                    "confirm-tab",
                    vec![page(|p| p.select(0)), page(AssetsPage::ask_delete)],
                )
            },
            Scene {
                data: || {
                    let f = FixtureAssetsData::demo();
                    f.hold(Gate::Delete);
                    f
                },
                ..scene(
                    "deleting",
                    vec![
                        page(|p| p.select(0)),
                        page(AssetsPage::ask_delete),
                        page(|p| p.answer_delete(true)),
                    ],
                )
            },
            // U22k: the keyboard's focus ring. Around an image tile (its
            // thumbnail covers it), inside a file's, and on the detail's
            // Delete. The page's Tab starts from the search field here (the
            // window has no shell to hold the focus).
            Scene {
                keys: &["tab"],
                ..scene("focus-tile", vec![focus_stop(8)])
            },
            Scene {
                keys: &["tab"],
                ..scene("focus-file-tile", vec![focus_stop(10)])
            },
            Scene {
                keys: &["tab", "tab", "tab", "tab", "tab"],
                ..scene("detail-focus-delete", vec![page(|p| p.select(0))])
            },
            Scene {
                data: FixtureAssetsData::empty,
                ..scene("empty", vec![])
            },
            Scene {
                data: || {
                    let f = FixtureAssetsData::demo();
                    f.hold(Gate::List);
                    f
                },
                ..scene("loading", vec![])
            },
            Scene {
                data: || {
                    let f = FixtureAssetsData::demo();
                    f.fail_list(Some("HTTP 400"));
                    f
                },
                ..scene("error", vec![])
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
        let data: Arc<dyn AssetsData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<AssetsScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(scene.width), px(820.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| AssetsScreen::new(data, cx)),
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
        for key in scene.keys {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(key).expect("a key"), cx);
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-assets-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: assets_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| !scene.name.starts_with(o)) {
                    continue;
                }
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
