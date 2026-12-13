//! Screenshots of the Files page's context menu and of its focused
//! controls (U22k6), over the bundled fixture, light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant). The page is the screen on its own; the page
//! inside the shell is `claudius-app`'s `files_shots`.
//!
//! `cargo run -p claudius-files --example files_menu_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-files-<scene>.png` at 2x. macOS only.

#[cfg(target_os = "macos")]
#[path = "../tests/support/menu_stage.rs"]
mod menu_stage;

#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    use claudius_gpui_theme::ThemeName;
    use std::path::PathBuf;

    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: files_menu_shots <out-dir>")?;
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    for theme in [ThemeName::Light, ThemeName::Dark] {
        for scene in menu_stage::scenes() {
            let mut stage = menu_stage::stage(theme);
            (scene.act)(&mut stage);
            let path = out.join(format!("{}-files-{}.png", theme.id(), scene.name));
            stage.save(&path)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}
