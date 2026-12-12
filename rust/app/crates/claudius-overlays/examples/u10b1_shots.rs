//! Screenshots of the context, skills and diff overlays (U10b1) over the
//! fixtures, light and dark, drawn offscreen by gpui's headless Metal
//! renderer: the context overlay (full, over the window, loading, an
//! error), the skills overlay, the diff overlay on a file and with no
//! changes; and a `title` tooltip open in each (U10b1a: a bar segment, a
//! skill's toggle, a renamed file's row), the pointer resting on it past
//! the tooltip delay; and the keyboard focus ring (U22h): Tab into the
//! skills overlay's header X, then on to the first skill's toggle.
//!
//! `cargo run -p claudius-overlays --example u10b1_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-<scene>.png` at 2x. macOS only.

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
    use std::time::Duration;

    use claudius_git::changes::DiffMode;
    use claudius_git::data::GitData;
    use claudius_git::fixture::FixtureGitData;
    use claudius_git::types::GitStatusPayload;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_overlays::data::OverlayData;
    use claudius_overlays::fixture::{ContextReply, FixtureOverlayData, demo_context};
    use claudius_overlays::skills::SkillsModel;
    use claudius_overlays::{ContextOverlayView, DiffOverlayView, SkillsOverlayView};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseMoveEvent, PlatformInput, Render,
        WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    #[derive(Clone, Copy)]
    enum Scene {
        Context,
        ContextExceeded,
        ContextLoading,
        ContextError,
        Skills,
        Diff,
        DiffEmpty,
        ContextTooltip,
        SkillsTooltip,
        DiffTooltip,
        /// Tab once: the header's X with its focus ring.
        SkillsFocusClose,
        /// Tab twice: the first skill's toggle with its focus ring.
        SkillsFocusToggle,
    }

    impl Scene {
        fn name(self) -> &'static str {
            match self {
                Scene::Context => "context",
                Scene::ContextExceeded => "context-exceeded",
                Scene::ContextLoading => "context-loading",
                Scene::ContextError => "context-error",
                Scene::Skills => "skills",
                Scene::Diff => "diff",
                Scene::DiffEmpty => "diff-empty",
                Scene::ContextTooltip => "context-tooltip",
                Scene::SkillsTooltip => "skills-tooltip",
                Scene::DiffTooltip => "diff-tooltip",
                Scene::SkillsFocusClose => "u22h-focus-close",
                Scene::SkillsFocusToggle => "u22h-focus-toggle",
            }
        }

        /// How many Tabs from the overlay's own focus.
        fn tabs(self) -> usize {
            match self {
                Scene::SkillsFocusClose => 1,
                Scene::SkillsFocusToggle => 2,
                _ => 0,
            }
        }

        /// Where the pointer rests (window points, 1100 × 820): the
        /// "Messages" segment, pdf's toggle, the renamed file's row.
        fn hover(self) -> Option<(f32, f32)> {
            match self {
                Scene::ContextTooltip => Some((276., 215.)),
                Scene::SkillsTooltip => Some((242., 214.5)),
                Scene::DiffTooltip => Some((220., 203.5)),
                _ => None,
            }
        }
    }

    const DIFF: &str = "diff --git a/lib/server/git.ts b/lib/server/git.ts\nindex 3f2a1c0..9b8e7d1 100644\n--- a/lib/server/git.ts\n+++ b/lib/server/git.ts\n@@ -12,7 +12,8 @@ export async function gitStatus(root: string) {\n   const args = [\"status\", \"--porcelain=v1\", \"-z\"];\n-  const out = await run(\"git\", args, { cwd: root });\n+  // One full-repository status per refresh.\n+  const out = await run(\"git\", args, { cwd: root, timeoutMs: 15_000 });\n   return parsePorcelain(out);\n }\n";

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

    fn open<V: Render + 'static>(
        cx: &mut HeadlessAppContext,
        make: impl FnOnce(&mut Context<V>) -> V + 'static,
    ) -> anyhow::Result<AnyWindowHandle> {
        Ok(open_view(cx, make)?.0)
    }

    fn open_view<V: Render + 'static>(
        cx: &mut HeadlessAppContext,
        make: impl FnOnce(&mut Context<V>) -> V + 'static,
    ) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
        let (handle, view): (AnyWindowHandle, Entity<V>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(820.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                move |_window, cx| cx.new(make),
            )
        })?;
        Ok((handle, view))
    }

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

    fn shoot(theme: ThemeName, scene: Scene, out: &Path) -> anyhow::Result<PathBuf> {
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
        let reply = match scene {
            Scene::ContextExceeded => {
                let mut v = demo_context();
                v["percentage"] = json!(112.4);
                v["totalTokens"] = json!(224_800);
                ContextReply::Json(v)
            }
            Scene::ContextLoading => ContextReply::Pending,
            Scene::ContextError => ContextReply::Error("HTTP 404".into()),
            _ => ContextReply::Json(demo_context()),
        };
        let data = FixtureOverlayData::new(reply);
        data.set_override("pdf", "off");
        let data: Arc<dyn OverlayData> = Arc::new(data);
        let handle = match scene {
            Scene::Context
            | Scene::ContextExceeded
            | Scene::ContextLoading
            | Scene::ContextError
            | Scene::ContextTooltip => open(&mut cx, move |cx| {
                ContextOverlayView::new(Some("s1".into()), Some(data), theme, cx)
            })?,
            Scene::Skills
            | Scene::SkillsTooltip
            | Scene::SkillsFocusClose
            | Scene::SkillsFocusToggle => {
                let model = SkillsModel::new(
                    vec![
                        "general-purpose".into(),
                        "Explore".into(),
                        "reviewer".into(),
                    ],
                    vec![
                        "pdf".into(),
                        "release".into(),
                        "lint".into(),
                        "triage".into(),
                    ],
                    vec!["compact".into(), "review".into(), "security-review".into()],
                    Some("/Users/demo/src/claudius".into()),
                );
                let (handle, view) = open_view(&mut cx, move |cx| {
                    SkillsOverlayView::new(model, Some("s1".into()), Some(data), theme, cx)
                })?;
                if scene.tabs() > 0 {
                    draw(&mut cx, handle)?;
                    cx.update_window(handle, |_, window, cx| {
                        let focus = view.read(cx).focus(cx);
                        window.focus(&focus, cx);
                    })?;
                    draw(&mut cx, handle)?;
                    for _ in 0..scene.tabs() {
                        press(&mut cx, handle, "tab")?;
                    }
                }
                handle
            }
            Scene::Diff | Scene::DiffEmpty | Scene::DiffTooltip => {
                let git = FixtureGitData::demo();
                git.put_diff("lib/server/git.ts", DiffMode::Staged, DIFF);
                if matches!(scene, Scene::DiffEmpty) {
                    git.set_status(GitStatusPayload {
                        is_repo: true,
                        ..Default::default()
                    });
                }
                let git: Arc<dyn GitData> = Arc::new(git);
                open(&mut cx, move |cx| {
                    DiffOverlayView::new(Some("w".into()), "0:0", Some(git), theme, cx)
                })?
            }
        };
        draw(&mut cx, handle)?;
        if let Some((x, y)) = scene.hover() {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(x), px(y)),
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })?;
            draw(&mut cx, handle)?;
            // The tooltip delay (500 ms), then its 150 ms fade-in.
            cx.advance_clock(Duration::from_millis(600));
            draw(&mut cx, handle)?;
            cx.advance_clock(Duration::from_millis(300));
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: u10b1_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in [
                Scene::Context,
                Scene::ContextExceeded,
                Scene::ContextLoading,
                Scene::ContextError,
                Scene::Skills,
                Scene::Diff,
                Scene::DiffEmpty,
                Scene::ContextTooltip,
                Scene::SkillsTooltip,
                Scene::DiffTooltip,
                Scene::SkillsFocusClose,
                Scene::SkillsFocusToggle,
            ] {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
