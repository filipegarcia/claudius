//! U21c2w: the title bar over the window's layers. The desktop TS's
//! `TitleBar` is `position: fixed; top: 0; z-index: 100` (TitleBar.tsx:24,
//! :89-93), so it stays undimmed and takes the pointer (its buttons, its
//! drag area) over every layer under `z-100`: the `z-40` resurrected ask
//! and pane-name overlay, the `z-50` cards and overlays, the `z-[70]`
//! minimized plan's pill; the quit warning's `z-[200]` stays over it, and
//! so do the browser's own dialogs (`confirm()` / `prompt()`, a native
//! sheet in Electron). The pointer on GPUI's test platform; the pixels
//! from gpui's headless Metal renderer (skipped without Metal).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Role, probe};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{Quit, quit_hud_shown};
use claudius_app::overlays::OverlayKind;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePromptSource, PromptSource};
use claudius_ui_driver::Drive as _;
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
    MouseMoveEvent, Pixels, PlatformInput, Point, TestAppContext, VisualTestContext, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const W1: &str = "wks_3f2a9c81d0e4";

/// The title bar's height (`--titlebar-height`).
const BAR: f32 = 32.;

// ---- the pointer, on GPUI's test platform ----------------------------------

/// The fixture shell with the demo chat's cards seeded from `kinds`,
/// `w` x `h`, its tile menu wired.
fn open<'a>(
    app: &'a mut TestAppContext,
    kinds: &str,
    w: f32,
    h: f32,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let source = FixturePromptSource::new();
    assert!(samples::seed(&source.session(ids::DEMO), kinds).is_empty());
    let prompts: Arc<dyn PromptSource> = source;
    let (shell, cx) = claudius_ui_driver::window(app, size(px(w), px(h)), |window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx);
        shell
    });
    cx.settle();
    (shell, cx)
}

fn appearance(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Appearance {
    cx.read(|cx| shell.read(cx).appearance())
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn cards(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> ChatPrompts {
    cx.read(|cx| shell.read(cx).chat_prompts(ids::DEMO))
        .expect("the demo chat's cards")
}

fn overlay(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<OverlayKind> {
    cx.read(|cx| shell.read(cx).overlay_kind())
}

/// A point on the bar's empty drag area: past Forward, short of the title.
fn drag_area(cx: &mut VisualTestContext) -> Point<Pixels> {
    let forward = cx.bounds("history-forward");
    let at = point(forward.right() + px(60.), forward.center().y);
    assert!(cx.bounds("titlebar").contains(&at));
    at
}

/// The appearance toggle is the bar's own Button, in the tree.
fn toggle_is_a_button(cx: &mut VisualTestContext) {
    let n = cx
        .update(|window, _| probe::find(window, "appearance"))
        .expect("the appearance toggle is probed");
    assert_eq!(n.role(), Some(Role::Button));
    assert_eq!(n.name(), Some("Dark (click to switch)"));
    assert!(n.in_tree() && n.focusable() && n.clickable());
}

/// The `z-50` cards (PermissionPrompt.tsx:148, McpElicitationPrompt.tsx:104,
/// Overlay.tsx:137) cover the window from its top, under the bar: a click
/// on its appearance toggle switches the appearance, and the card stays.
#[test]
fn the_bar_s_toggle_takes_the_click_over_the_z50_cards() {
    for (kind, layer) in [
        ("permission", "permission-backdrop"),
        ("elicitation", "mcp-elicitation-backdrop"),
        ("plan-mode,plan", "plan-overlay"),
    ] {
        let mut app = claudius_ui_driver::app();
        let (shell, cx) = open(&mut app, kind, 1280., 800.);
        let toggle = cx.bounds("appearance").center();
        assert!(
            cx.bounds(layer).contains(&toggle),
            "{kind}: the layer is there"
        );
        toggle_is_a_button(cx);
        cx.click(toggle);
        assert_eq!(
            appearance(&shell, cx),
            Appearance::Fixed(ThemeName::Dark).next(),
            "{kind}: the toggle (z-100) took the click"
        );
        assert!(cx.drawn(layer), "{kind}: the card stays");
    }
}

/// Back over a card: the bar's history button leaves the chat (and its
/// card) for the page before it.
#[test]
fn back_takes_the_click_over_a_card() {
    let mut app = claudius_ui_driver::app();
    let (shell, cx) = open(&mut app, "permission", 1280., 800.);
    let chat = route(&shell, cx);
    let cost = Route::Workspace {
        id: W1.into(),
        page: WorkspacePage::Cost,
    };
    shell.update(cx, |s, cx| s.navigate(cost.clone(), cx));
    cx.settle();
    shell.update(cx, |s, cx| s.navigate(chat.clone(), cx));
    cx.settle();
    assert!(cx.drawn("permission-backdrop"));
    cx.click("history-back");
    assert_eq!(route(&shell, cx), cost, "Back (z-100) took the click");
    assert!(!cx.drawn("permission-backdrop"));
}

/// A press on the bar's drag area is the bar's, not the layer's under it
/// (`elementFromPoint` finds the TitleBar): the palette (`z-50`, closes on
/// a backdrop click) and the resurrected ask (`z-40`, the same) stay open
/// through a click and a double click there, and close from a click below.
#[test]
fn the_drag_area_keeps_the_press_from_the_layers_under_it() {
    let mut app = claudius_ui_driver::app();
    let (shell, cx) = open(&mut app, "", 1280., 800.);
    let at = drag_area(cx);
    cx.press("cmd-k");
    assert_eq!(overlay(&shell, cx), Some(OverlayKind::Palette));
    cx.click(at);
    cx.double_click(at);
    assert_eq!(overlay(&shell, cx), Some(OverlayKind::Palette));
    cx.click(point(px(12.), px(788.)));
    assert_eq!(overlay(&shell, cx), None, "the backdrop below the bar");

    let p = cards(&shell, cx);
    let input = serde_json::json!({ "questions": samples::ask_two("old")["questions"].clone() });
    assert!(!cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx)));
    cx.settle();
    assert!(cx.bounds("ask-backdrop").contains(&at));
    cx.click(at);
    cx.double_click(at);
    assert!(cx.drawn("ask-backdrop"), "the ask (z-40) saw no click");
    cx.click(point(px(12.), px(788.)));
    assert!(!cx.drawn("ask-backdrop"));
}

/// The minimized plan's pill (`fixed bottom-24 right-6 z-[70]`,
/// PlanOverlay.tsx:44) in a window short enough that it reaches the bar:
/// where the two meet the press is the bar's; below the bar the pill
/// restores the plan.
#[test]
fn the_bar_is_over_the_z70_pill() {
    let mut app = claudius_ui_driver::app();
    let (_shell, cx) = open(&mut app, "plan-mode,plan", 1280., 800.);
    cx.click("plan-overlay-minimize");
    assert!(cx.drawn("plan-overlay-restore"));
    cx.simulate_resize(size(px(1280.), px(150.)));
    cx.settle();
    let pill = cx.bounds("plan-overlay-restore");
    let bar = cx.bounds("titlebar");
    assert_eq!(bar.bottom(), px(BAR));
    assert!(
        pill.top() < bar.bottom() && pill.bottom() > bar.bottom(),
        "the pill {pill:?} straddles the bar's edge"
    );
    let x = pill.left() + px(16.);
    let both = point(x, (pill.top().max(px(0.)) + bar.bottom()) / 2.);
    assert!(bar.contains(&both) && pill.contains(&both));
    cx.click(both);
    assert!(
        !cx.drawn("plan-overlay-panel"),
        "the pill (z-[70]) took a press on the bar (z-100)"
    );
    assert!(cx.drawn("plan-overlay-restore"));
    cx.click(point(x, (bar.bottom() + pill.bottom()) / 2.));
    assert!(cx.drawn("plan-overlay-panel"), "below the bar, the pill");
}

/// The bar takes the pointer from the root: a tab dragged up over it still
/// follows the pointer (the React strip listens on `window` with the
/// pointer captured), and its release there drops it.
#[test]
fn a_tab_drag_follows_the_pointer_over_the_bar() {
    let mut app = claudius_ui_driver::app();
    let (shell, cx) = open(&mut app, "", 1440., 900.);
    let tabs = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let s = shell.read(cx).state();
            let ws = s.active_workspace().unwrap().id.clone();
            s.strip(&ws).unwrap().tabs().to_vec()
        })
    };
    let before = tabs(&shell, cx);
    let t3 = cx.bounds("tab-3");
    let t0 = cx.bounds("tab-0");
    cx.pointer_down(t3.center());
    cx.pointer_move(t3.center() - point(px(10.), px(0.)));
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_some()));
    let over_bar = point(t0.origin.x + px(1.), px(BAR / 2.));
    assert!(cx.bounds("titlebar").contains(&over_bar));
    cx.pointer_move(over_bar);
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_drag().map(|d| d.over)),
        Some(0),
        "the move over the bar reached the strip"
    );
    cx.pointer_up(over_bar);
    let mut want = before.clone();
    let moved = want.remove(3);
    want.insert(1, moved);
    assert_eq!(tabs(&shell, cx), want, "dropped where the bar saw it");
    assert!(cx.read(|cx| shell.read(cx).tab_drag().is_none()));
}

/// The browser's own dialogs stay over the bar (Electron's `confirm()` and
/// `prompt()` are a native sheet over the page and its TitleBar): while
/// "Close all tabs"' confirm (ChatSurface.tsx:908) or the tile menu's
/// rename prompt (WorkspaceContextMenu.tsx:152) is up, the toggle takes no
/// click; once it is gone, it does.
#[test]
fn the_browser_s_dialogs_stay_over_the_bar() {
    let mut app = claudius_ui_driver::app();
    let (shell, cx) = open(&mut app, "", 1280., 800.);
    let dark = Appearance::Fixed(ThemeName::Dark);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.close_all_tabs()));
    cx.settle();
    assert!(cx.drawn("confirm-card"));
    cx.click("appearance");
    let area = drag_area(cx);
    cx.click(area);
    assert_eq!(appearance(&shell, cx), dark, "the confirm kept the click");
    assert!(cx.drawn("confirm-card"));
    cx.press("escape");
    assert!(!cx.drawn("confirm-card"));
    cx.click("appearance");
    assert_eq!(appearance(&shell, cx), dark.next());
    cx.click("appearance");
    cx.click("appearance");
    assert_eq!(appearance(&shell, cx), dark);

    shell.update(cx, |s, cx| s.open_workspace_menu(W1, (28., 60.), cx));
    cx.settle();
    cx.click("ws-menu-rename");
    assert!(cx.drawn("ws-menu-rename-ok"));
    cx.click("appearance");
    assert_eq!(appearance(&shell, cx), dark, "the prompt kept the click");
    assert!(cx.drawn("ws-menu-rename-ok"));
}

// ---- the pixels, from the headless Metal renderer --------------------------

fn metal() -> bool {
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

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The pixel at the middle of a window pixel.
    fn at(&self, p: Point<Pixels>) -> [u8; 3] {
        let d = |v: Pixels| ((f32::from(v) + 0.5) * self.scale) as usize;
        let i = (d(p.y) * self.width + d(p.x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

/// How far apart two colours are: the largest channel gap.
fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
    width: f32,
}

impl Stage {
    /// The fixture shell, dark, `w` x `h`, the demo chat's cards seeded
    /// from `kinds`.
    fn new(kinds: &str, w: f32, h: f32) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            claudius_app::init(ThemeName::Dark, cx);
            cx.set_reduce_motion(true);
        });
        probe::enable();
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
        let source = FixturePromptSource::new();
        assert!(samples::seed(&source.session(ids::DEMO), kinds).is_empty());
        let prompts: Arc<dyn PromptSource> = source;
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx
            .update(|cx| {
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
                            let mut shell = Shell::with_transcripts(
                                data,
                                transcripts,
                                Appearance::Fixed(ThemeName::Dark),
                                window,
                                cx,
                            );
                            shell.set_prompt_source(prompts, cx);
                            shell.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx);
                            shell
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage {
            cx,
            handle,
            shell,
            width: w,
        };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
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

    fn update(&mut self, f: impl FnOnce(&mut Shell, &mut gpui::Window, &mut gpui::Context<Shell>)) {
        let shell = self.shell.clone();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                shell.update(cx, |s, cx| f(s, window, cx))
            })
            .expect("the window");
        self.draw();
    }

    fn pointer(&mut self, position: Point<Pixels>) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window");
        self.draw();
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
    }

    fn frame(&mut self) -> Frame {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("a screenshot");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / self.width,
        }
    }
}

/// A point on the bar's empty drag area (past Forward at 104-126 px, short
/// of the centred title), and one on the workspace rail below it.
const BAR_AREA: (f32, f32) = (200., 16.);
const RAIL_AREA: (f32, f32) = (28., 420.);

fn at(p: (f32, f32)) -> Point<Pixels> {
    point(px(p.0), px(p.1))
}

/// Over the permission card's `bg-black/60` (PermissionPrompt.tsx:148) the
/// bar keeps its own pixels while the rail below it is dimmed, and its
/// toggle shows its hover (`hover:bg-[var(--panel)]`) under the pointer;
/// the same over the pane-name overlay's `bg-black/30`
/// (PaneLabelsOverlay.tsx:130).
#[test]
fn the_bar_is_not_dimmed_by_the_layers_under_it() {
    if !metal() {
        return;
    }
    // The bare shell: the bar's and the rail's own colours, the toggle
    // hovered.
    let mut bare = Stage::new("", 1280., 800.);
    let f = bare.frame();
    let (bar, rail) = (f.at(at(BAR_AREA)), f.at(at(RAIL_AREA)));
    let toggle = bare.bounds("appearance");
    let corner = point(toggle.left() + px(3.), toggle.top() + px(3.));
    bare.pointer(toggle.center());
    let hovered = bare.frame().at(corner);
    assert!(
        off(hovered, bar) > 2,
        "the toggle's hover shows: {hovered:?} on {bar:?}"
    );

    let mut card = Stage::new("permission", 1280., 800.);
    let f = card.frame();
    assert!(
        off(f.at(at(BAR_AREA)), bar) <= 1,
        "the bar is undimmed: {:?} vs {bar:?}",
        f.at(at(BAR_AREA))
    );
    let dimmed = f.at(at(RAIL_AREA));
    assert!(
        dimmed.iter().zip(rail).all(|(d, r)| *d < r || r < 8) && off(dimmed, rail) > 2,
        "the rail below is dimmed: {dimmed:?} vs {rail:?}"
    );
    card.pointer(toggle.center());
    assert!(
        off(card.frame().at(corner), hovered) <= 1,
        "the toggle hovers over the card"
    );

    let mut labels = Stage::new("", 1280., 800.);
    labels.update(|s, _, cx| s.open_pane_labels(cx));
    let f = labels.frame();
    assert!(
        off(f.at(at(BAR_AREA)), bar) <= 1,
        "undimmed over the labels"
    );
    assert!(
        off(f.at(at(RAIL_AREA)), rail) > 2,
        "the labels dim the rail"
    );
}

/// The quit warning (`z-[200]`, QuitWarningToast.tsx:65) in a window short
/// enough that it reaches the bar: its panel is drawn over the bar's band.
#[test]
fn the_quit_warning_is_over_the_bar() {
    if !metal() {
        return;
    }
    let mut stage = Stage::new("", 1280., 120.);
    let probe = point(px(500.), px(26.));
    let bar = stage.frame().at(probe);
    stage.cx.update(|cx| cx.dispatch_action(&Quit));
    stage.draw();
    assert!(stage.cx.update(|cx| quit_hud_shown(cx)));
    let hud = stage.bounds("quit-warning-toast");
    let inside = point(probe.x, hud.bottom() - px(6.));
    assert!(hud.contains(&probe) && hud.contains(&inside), "{hud:?}");
    assert!(
        hud.top() < px(BAR - 8.),
        "the warning reaches the bar: {hud:?}"
    );
    let f = stage.frame();
    assert!(
        off(f.at(probe), f.at(inside)) <= 1,
        "the warning's panel over the bar: {:?} vs {:?}",
        f.at(probe),
        f.at(inside)
    );
    assert!(off(f.at(probe), bar) > 2, "not the bar's {bar:?}");
}

/// The tile menu's rename prompt (`window.prompt`,
/// WorkspaceContextMenu.tsx:152; Electron's native sheet) dims the bar
/// with the rest of the window, as it takes its clicks.
#[test]
fn the_tile_menu_s_prompt_dims_the_bar() {
    if !metal() {
        return;
    }
    let mut stage = Stage::new("", 1280., 800.);
    let bar = stage.frame().at(at(BAR_AREA));
    stage.update(|s, _, cx| s.open_workspace_menu(W1, (28., 60.), cx));
    let shell = stage.shell.clone();
    stage.cx.update(|cx| {
        let menu = shell.read(cx).workspace_menu().expect("the menu");
        menu.update(cx, |m, cx| {
            m.act(
                |m| {
                    m.rename();
                    Vec::new()
                },
                cx,
            )
        });
    });
    stage.draw();
    assert!(stage.bounds("ws-menu-rename-prompt").size.width > px(0.));
    let dimmed = stage.frame().at(at(BAR_AREA));
    assert!(
        dimmed.iter().zip(bar).all(|(d, b)| *d < b) && off(dimmed, bar) > 2,
        "the prompt's backdrop dims the bar: {dimmed:?} vs {bar:?}"
    );
}
