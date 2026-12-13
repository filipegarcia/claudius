//! Screenshots of the Settings page's U29 parts in the shell, over the
//! bundled shell fixture and a settings fixture with the catalog's custom
//! fields filled in, light and dark, drawn offscreen by gpui's headless
//! Metal renderer (no window on screen, no Screen Recording grant): the
//! search box filtering down to catalog sections, its "no matches" state,
//! the Backup section with the paste box open, and the import's dialog
//! paused on a missing root and on a collision, then done.
//!
//! `cargo run -p claudius-app --example settings_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-settings-<scene>.png` at 2x. macOS only.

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
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::Route;
    use claudius_app::settings::SettingsScreen;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_settings::Scope;
    use claudius_settings::fixture::FixtureSettingsData;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::{Value, json};

    /// What a scene does to the page.
    enum Act {
        Query(&'static str),
        Paste,
        Import(Vec<Value>),
    }

    fn scenes() -> Vec<(&'static str, Act)> {
        let ws =
            |id: &str, name: &str, root: &str| json!({ "id": id, "name": name, "rootPath": root });
        vec![
            ("search-effort", Act::Query("effort")),
            ("search-advisor", Act::Query("advisor")),
            ("search-compact", Act::Query("autocompact")),
            ("search-pricing", Act::Query("pricing")),
            ("search-git", Act::Query("attribution")),
            ("search-none", Act::Query("zzzz")),
            ("backup-paste", Act::Paste),
            (
                "import-missing-root",
                Act::Import(vec![json!({
                    "state": "paused", "importId": "imp-1", "processed": 1, "total": 3,
                    "pause": { "kind": "missing_root", "wsIndex": 1,
                        "workspace": ws("wks_a1", "claudius", "/Users/old/Projects/claudius") },
                    "log": [{ "wsIndex": 0, "workspaceId": "wks_z9", "action": "created" }],
                })]),
            ),
            (
                "import-collision",
                Act::Import(vec![json!({
                    "state": "paused", "importId": "imp-1", "processed": 0, "total": 2,
                    "pause": { "kind": "path_collision", "wsIndex": 0,
                        "incoming": ws("wks_new", "Claudius (laptop)", "/Users/me/Projects/claudius"),
                        "existing": ws("wks_3f2a9c81d0e4", "claudius", "/Users/me/Projects/claudius") },
                    "log": [],
                })]),
            ),
            (
                "import-done",
                Act::Import(vec![json!({
                    "state": "done", "importId": "imp-1", "processed": 3, "total": 3,
                    "log": [
                        { "wsIndex": 0, "workspaceId": "wks_z9", "action": "created" },
                        { "wsIndex": 1, "workspaceId": "wks_a1", "action": "healed",
                          "note": "rootPath rewritten to /Users/me/Projects/claudius" },
                        { "wsIndex": 2, "workspaceId": "wks_b2", "action": "skipped" },
                    ],
                })]),
            ),
            (
                "import-error",
                Act::Import(vec![json!({
                    "state": "error", "importId": "imp-2",
                    "error": "Bundle version 9 is newer than this Claudius understands",
                    "log": [{ "wsIndex": 0, "workspaceId": "wks_z9", "action": "created" }],
                })]),
            ),
        ]
    }

    fn data(import: Vec<Value>) -> FixtureSettingsData {
        FixtureSettingsData::new(HashMap::from([
            (
                Scope::User,
                json!({
                    "model": "opus",
                    "effortLevel": "high",
                    "advisorModel": "claude-opus-5-5",
                    "includeCoAuthoredBy": true,
                    "attribution": false,
                    "autoCompactWindow": 50000,
                    "modelSettings": { "claude-opus-4-8": { "autoCompactWindow": "200k" } },
                    "modelPricing": {
                        "discountMultiplier": 12,
                        "rates": { "opus": { "input": 15, "output": 75 } }
                    },
                    "modelPicker": {
                        "mode": "append",
                        "entries": [{ "id": "claude-opus-4-8", "label": "Opus" }]
                    },
                }),
            ),
            (Scope::Project, json!({})),
            (Scope::Local, json!({})),
        ]))
        .with_import(import)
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

    fn shoot(theme: ThemeName, name: &str, act: &Act, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let import = match act {
            Act::Import(script) => script.clone(),
            _ => Vec::new(),
        };
        let settings = Arc::new(data(import));
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(900.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(theme), window, cx))
                },
            )
        })?;
        cx.update(|cx| {
            shell.update(cx, |s, cx| {
                s.set_settings_data(settings, "/Users/me/claudius".into(), cx)
            })
        });
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
        draw(&mut cx, handle)?;
        let screen: Entity<SettingsScreen> = cx
            .update(|cx| shell.read(cx).settings_screen().cloned())
            .expect("the shell has the settings screen");
        match act {
            Act::Query(q) => {
                cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| s.set_query(q, window, cx))
                })?;
            }
            Act::Paste => {
                cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| {
                        s.set_query("backup", window, cx);
                        s.open_paste(cx);
                    })
                })?;
            }
            Act::Import(_) => {
                cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| {
                        s.set_query("backup", window, cx);
                        s.post_bundle("{}".into(), cx);
                    })
                })?;
            }
        }
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-settings-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: settings_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for (name, act) in scenes() {
                if only.as_deref().is_some_and(|o| o != name) {
                    continue;
                }
                let path = shoot(theme, name, &act, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
