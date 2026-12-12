//! Screenshots of the read-only `DiffViewer` (`claudius_git::view::diff_viewer`,
//! what the Git page shows for a file gone from disk and the `/diff`
//! overlay shows for every file) in each of the seven themes (U12j), drawn
//! offscreen by gpui's headless Metal renderer.
//!
//! `cargo run -p claudius-git --example diff_viewer_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-diff-viewer.png` at 2x. macOS only.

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
    use std::path::PathBuf;
    use std::sync::Arc;

    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement, ParentElement as _,
        Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    /// A hunk with every kind of row: meta, hunk, context, `-` and `+`.
    const DIFF: &str = "diff --git a/lib/server/git.ts b/lib/server/git.ts\nindex 3f2a1c0..9b8e7d1 100644\n--- a/lib/server/git.ts\n+++ b/lib/server/git.ts\n@@ -12,7 +12,8 @@ export async function gitStatus(root: string) {\n   const args = [\"status\", \"--porcelain=v1\", \"-z\"];\n-  const out = await run(\"git\", args, { cwd: root });\n+  // One full-repository status per refresh.\n+  const out = await run(\"git\", args, { cwd: root, timeoutMs: 15_000 });\n   return parsePorcelain(out);\n }\n";

    struct Viewer(ThemeName);

    impl Render for Viewer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(claudius_git::view::diff_viewer(DIFF, false, self.0))
        }
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: diff_viewer_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in ThemeName::ALL {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(AppleTextSystem::new()),
                Arc::new(IconAssets),
                || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                claudius_gpui_theme::init(theme, cx);
            });
            let (handle, _) = cx.update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(760.), px(240.)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| cx.new(|_| Viewer(theme)),
                )
            })?;
            for _ in 0..2 {
                cx.run_until_parked();
                cx.update_window(handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })?;
            }
            let path = out.join(format!("{}-diff-viewer.png", theme.id()));
            cx.capture_screenshot(handle)?.save(&path)?;
            println!("{}", path.display());
        }
        Ok(())
    }
}
