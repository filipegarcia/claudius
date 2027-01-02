//! The Files page drawn offscreen by gpui's headless Metal renderer, with
//! its context menu open (U22k6): shared by `examples/files_menu_shots.rs`
//! (the PNGs) and `tests/menu_pixels.rs` (the same frames, read back pixel
//! by pixel), each `#[path]`-including this file. The page is the screen on
//! its own in a window, over the bundled fixture; no shell around it.

// Each includer uses a different part.
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use claudius_a11y::probe;
use claudius_files::fixture::FixtureFilesData;
use claudius_files::view::RouteInfo;
use claudius_files::{FilesData, FilesScreen};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent, KeyUpEvent,
    Keystroke, Pixels, PlatformInput, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

/// The window, in window pixels.
pub const SIZE: (f32, f32) = (1280., 800.);
/// Where the scenes open the menu (the pointer of the right-click).
pub const AT: (f64, f64) = (150., 96.);

/// Whether this machine can draw offscreen.
pub fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            // GF817: CI can ask for the pixels.
            let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
            assert!(!required, "no Metal renderer: {e}");
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

pub struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    screen: Entity<FilesScreen>,
}

/// A drawn frame, read at window positions.
pub struct Frame {
    /// RGBA, row by row.
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The pixel in the middle of the window pixel at `(x, y)`.
    pub fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// Every window pixel of `area`, row by row.
    pub fn pixels(&self, area: Bounds<Pixels>) -> Vec<[u8; 3]> {
        let (x0, y0) = (f32::from(area.left()), f32::from(area.top()));
        let (w, h) = (
            f32::from(area.size.width) as usize,
            f32::from(area.size.height) as usize,
        );
        let mut out = Vec::with_capacity(w * h);
        for dy in 0..h {
            for dx in 0..w {
                out.push(self.at(x0 + dx as f32, y0 + dy as f32));
            }
        }
        out
    }
}

/// The page over the bundled fixture, `src/main.rs` open, the screen
/// focused (as after a click on the page).
pub fn stage(theme: ThemeName) -> Stage {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
        claudius_files::view::bind(cx);
    });
    probe::enable();
    let data: Arc<dyn FilesData> = Arc::new(FixtureFilesData::builtin());
    let (handle, screen): (AnyWindowHandle, Entity<FilesScreen>) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(SIZE.0), px(SIZE.1)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| FilesScreen::new(data, window, cx)),
            )
        })
        .expect("the window");
    let mut stage = Stage { cx, handle, screen };
    let screen = stage.screen.clone();
    stage
        .cx
        .update_window(stage.handle, |_, window, cx| {
            screen.update(cx, |s, cx| {
                let info = RouteInfo {
                    on_files: true,
                    workspace: Some(("w1".into(), "/Users/demo/src/claudius".into())),
                    list: 0,
                    root: None,
                    path: Some("src/main.rs".into()),
                    line: None,
                    last_open: None,
                    theme,
                };
                s.sync_route(info, window, cx);
                window.focus(&gpui::Focusable::focus_handle(s, cx), cx);
            })
        })
        .expect("the window");
    stage.draw();
    stage
}

impl Stage {
    pub fn draw(&mut self) {
        for _ in 0..4 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the window");
        }
        self.cx.run_until_parked();
    }

    /// A key's press and release, as the keyboard sends them: a focus it
    /// moves is a keyboard focus, and draws its ring.
    pub fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).expect("a key");
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            })
            .expect("the window");
        self.draw();
    }

    /// The context menu of the first tree's `rel`, at [`AT`] (what a
    /// right-click on its row there does).
    pub fn open_menu(&mut self, rel: &'static str, is_dir: bool) {
        let screen = self.screen.clone();
        self.cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.act(cx, |p| {
                    let tree = p.trees[0].id;
                    p.open_menu(tree, rel, is_dir, AT.0, AT.1);
                    Vec::new()
                });
                cx.notify();
            })
        });
        self.draw();
    }

    /// The menu's reveal as while its request runs: the page's own step,
    /// with the request it asks for never sent.
    pub fn hold_reveal(&mut self) {
        let screen = self.screen.clone();
        self.cx.update(|cx| {
            screen.update(cx, |s, cx| {
                s.act(cx, |p| {
                    let _ = p.reveal();
                    Vec::new()
                });
                cx.notify();
            })
        });
        self.draw();
    }

    /// The page with no workspace (the route's `wsId` gone).
    pub fn without_workspace(&mut self, theme: ThemeName) {
        let screen = self.screen.clone();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                screen.update(cx, |s, cx| {
                    let info = RouteInfo {
                        on_files: true,
                        workspace: None,
                        list: 0,
                        root: None,
                        path: None,
                        line: None,
                        last_open: None,
                        theme,
                    };
                    s.sync_route(info, window, cx);
                })
            })
            .expect("the window");
        self.draw();
    }

    /// Where the text field named `name` draws its line.
    pub fn field(&mut self, name: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| {
                probe::fields(window)
                    .into_iter()
                    .find(|f| f.name() == Some(name))
                    .map(|f| f.bounds)
            })
            .expect("the window")
            .unwrap_or_else(|| panic!("no text field {name}"))
    }

    /// Where the control with this element id is drawn.
    pub fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
            .bounds
            .unwrap_or_else(|| panic!("{id} has no bounds"))
    }

    pub fn frame(&mut self) -> Frame {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("a screenshot");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / SIZE.0,
        }
    }

    /// Writes the frame as a PNG.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        self.cx
            .capture_screenshot(self.handle)
            .map_err(|e| e.to_string())?
            .save(path)
            .map_err(|e| e.to_string())
    }
}

/// One shot: its name and what it does to the page as it loads.
pub struct Scene {
    pub name: &'static str,
    pub act: fn(&mut Stage),
}

/// The context menu's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        // A folder's menu: Reveal and the page's own "Find in folder".
        Scene {
            name: "menu-folder",
            act: |s| s.open_menu("src/", true),
        },
        // A file's: Reveal alone, the TS's whole menu.
        Scene {
            name: "menu-file",
            act: |s| s.open_menu("README.md", false),
        },
        // The keyboard's focus on each item (Shift-Tab from the page
        // reaches the menu's items, last first).
        Scene {
            name: "menu-focus-find",
            act: |s| {
                s.open_menu("src/", true);
                s.press("shift-tab");
            },
        },
        Scene {
            name: "menu-focus-reveal",
            act: |s| {
                s.open_menu("src/", true);
                s.press("shift-tab");
                s.press("shift-tab");
            },
        },
        // While the reveal request runs: the item at half strength.
        Scene {
            name: "menu-busy",
            act: |s| {
                s.open_menu("README.md", false);
                s.hold_reveal();
            },
        },
        // The keyboard's focus on the page's own controls: the header's
        // Chat link, and a row of the tree.
        Scene {
            name: "focus-chat-link",
            act: |s| s.press("tab"),
        },
        Scene {
            name: "focus-tree-row",
            act: |s| {
                for _ in 0..6 {
                    s.press("tab");
                }
            },
        },
    ]
}
