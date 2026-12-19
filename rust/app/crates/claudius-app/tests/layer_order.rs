//! U21c2x: the shell's window layers paint in the TS's `z-index` then DOM order.
//!
//! - `z-40`: resurrected ask (`AskUserQuestionPrompt.tsx:332`) under
//!   `PaneLabelsOverlay` (`PaneLabelsOverlay.tsx:127`, mounted last in
//!   `app/layout.tsx:149`).
//! - `z-50`: `WhatsNewWindow` (`app/layout.tsx:116`), `WorkspaceSwitcher`
//!   drawer and form, `BashViewer` (`ChatSurface.tsx:2996`), ChatSurface
//!   overlays (`ChatSurface.tsx:3004-3089`), expanded `PlanOverlay` /
//!   `PermissionPrompt` / `McpElicitationPrompt` / `chat-toast`
//!   (`ChatSurface.tsx:3091-3180`), `CommandPalette` / `Cheatsheet`
//!   (`app/layout.tsx:136`), `FilePermissionsModal` (`app/layout.tsx:148`).
//! - `z-60`: `WorkspaceContextMenu` and tab drag clone (`deferred(2)`).
//! - `z-[70]`: minimized `PlanOverlay` pill (`PlanOverlay.tsx:44`,
//!   `deferred(70)`), over the `z-50` `CommandPalette`.
//! - `z-[200]`: `QuitWarningToast` (`QuitWarningToast.tsx:65`, `deferred(200)`),
//!   over everything.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{QUIT_HUD_PRIORITY, Quit, quit_hud_shown};
use claudius_app::overlays::OverlayKind;
use claudius_app::pane_labels::CLOSE;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::view::PlanView;
use claudius_prompts::{ChatPrompts, FixturePromptSource, PromptSource};
use gpui::{
    Bounds, Entity, Modifiers, Pixels, TestAppContext, TestDispatcher, VisualTestContext, point,
    px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn open<'a>(
    app: &'a mut TestAppContext,
    kinds: &str,
    w: f32,
    h: f32,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let source = FixturePromptSource::new();
    let demo = source.session(ids::DEMO);
    assert!(samples::seed(&demo, kinds).is_empty());
    let prompts: Arc<dyn PromptSource> = source;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    (shell, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn cards(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> ChatPrompts {
    cx.read(|cx| shell.read(cx).chat_prompts(ids::DEMO))
        .expect("the demo chat's cards")
}

fn click(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_click(at, Modifiers::none());
    settle(cx);
}

/// Resurrected ask (`z-40`, ChatSurface.tsx:3150) sits under `PaneLabelsOverlay`
/// (`z-40`, mounted last in `app/layout.tsx:149`): clicking the pane-labels
/// close pill hits the pill (closing pane labels) and leaves the resurrected
/// ask open underneath.
#[test]
fn resurrected_ask_sits_under_pane_labels() {
    let mut app = app();
    let (shell, cx) = open(&mut app, "", 1280., 800.);
    let p = cards(&shell, cx);
    let input = serde_json::json!({ "questions": samples::ask_two("old")["questions"].clone() });
    let live = cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx));
    assert!(!live);
    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    settle(cx);

    assert!(drawn(cx, "ask-backdrop"));
    assert!(cx.read(|cx| shell.read(cx).pane_labels_open()));
    let close = bounds(cx, CLOSE).center();
    click(cx, close);

    assert!(
        !cx.read(|cx| shell.read(cx).pane_labels_open()),
        "pane-labels close pill sits over z-40 ask-backdrop"
    );
    assert!(
        drawn(cx, "ask-backdrop"),
        "resurrected ask stays open when the pane-labels close pill takes the click"
    );

    // Now that pane labels are closed, a backdrop click dismisses the ask.
    click(cx, point(px(12.), px(788.)));
    assert!(!drawn(cx, "ask-backdrop"));
}

/// The `z-50` prompt cards (expanded `PlanOverlay`, `PermissionPrompt`,
/// `McpElicitationPrompt`) sit over `PaneLabelsOverlay` (`z-40`): a click at
/// the pane-labels close pill's position lands on the prompt backdrop, so the
/// pane labels stay open underneath.
#[test]
fn prompt_modals_sit_over_pane_labels() {
    for (kind, backdrop) in [
        ("plan-mode,plan", "plan-overlay"),
        ("permission", "permission-backdrop"),
        ("elicitation", "mcp-elicitation-backdrop"),
    ] {
        let mut app = app();
        let (shell, cx) = open(&mut app, kind, 1280., 800.);
        shell.update(cx, |s, cx| s.open_pane_labels(cx));
        settle(cx);

        assert!(drawn(cx, backdrop), "{kind} backdrop drawn");
        assert!(cx.read(|cx| shell.read(cx).pane_labels_open()));
        let close = bounds(cx, CLOSE).center();
        click(cx, close);

        assert!(
            cx.read(|cx| shell.read(cx).pane_labels_open()),
            "{kind} (z-50) occludes pane-labels close pill (z-40)"
        );
        assert!(drawn(cx, backdrop), "{kind} stays open");
    }
}

/// The minimized plan pill (`z-[70]`, PlanOverlay.tsx:44) sits over the
/// `CommandPalette` (`z-50`, `Overlay.tsx:137`): clicking the pill restores
/// the plan overlay without dismissing the palette underneath.
#[test]
fn minimized_plan_pill_sits_over_command_palette() {
    let mut app = app();
    let (shell, cx) = open(&mut app, "plan-mode,plan", 1280., 800.);
    assert!(drawn(cx, "plan-overlay-panel"));

    // Minimize the plan to its `z-[70]` pill.
    let minimize = bounds(cx, "plan-overlay-minimize").center();
    click(cx, minimize);
    assert!(!drawn(cx, "plan-overlay-panel"));
    assert!(drawn(cx, "plan-overlay-restore"));

    // Open the `z-50` command palette.
    cx.simulate_keystrokes("cmd-k");
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette)
    );

    // Click the minimized plan pill: it sits at `z-[70]` over the palette's
    // `z-50` backdrop, so it restores the plan and leaves the palette open.
    let pill = bounds(cx, "plan-overlay-restore").center();
    click(cx, pill);
    assert!(
        drawn(cx, "plan-overlay-panel"),
        "clicking the z-[70] pill restores the plan over the z-50 palette"
    );
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette),
        "the occluded z-50 palette backdrop did not receive the pill click"
    );
}

/// Among `z-50` overlays, DOM order decides: ChatSurface's own overlays
/// (`/help`, ChatSurface.tsx:3004) sit under `PermissionPrompt`
/// (ChatSurface.tsx:3116), while the root layout's `CommandPalette`
/// (`app/layout.tsx:136`) sits over `PermissionPrompt`.
#[test]
fn chat_overlays_sit_under_prompt_cards_and_palette_sits_over_them() {
    let mut app = app();
    let (shell, cx) = open(&mut app, "permission", 1280., 800.);
    assert!(drawn(cx, "permission-modal"));

    // Open a ChatSurface overlay (`/help`, mounted before PermissionPrompt).
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.open_help(None, window, cx);
        });
    });
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Help)
    );

    // A backdrop click hits PermissionPrompt (later in ChatSurface DOM), not
    // HelpOverlay's backdrop, so HelpOverlay stays open.
    click(cx, point(px(12.), px(788.)));
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Help),
        "PermissionPrompt sits over ChatSurface's HelpOverlay"
    );

    // Open CommandPalette (mounted after ChatSurface in app/layout.tsx).
    cx.simulate_keystrokes("cmd-k");
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette)
    );

    // Now the same backdrop click hits CommandPalette's backdrop and closes it,
    // leaving PermissionPrompt underneath.
    click(cx, point(px(12.), px(788.)));
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    assert!(drawn(cx, "permission-modal"));
}

/// Below `lg`, the workspace drawer (`z-50`, WorkspaceSwitcher) sits before
/// `ChatSurface`, so `PermissionPrompt` (`z-50`, ChatSurface) paints over it.
#[test]
fn workspace_drawer_sits_under_prompt_cards() {
    let mut app = app();
    let (shell, cx) = open(&mut app, "permission", 900., 700.);
    shell.update(cx, |s, cx| s.toggle_drawer(cx));
    settle(cx);

    assert!(cx.read(|cx| shell.read(cx).drawer_open()));
    assert!(drawn(cx, "workspace-drawer-backdrop"));
    assert!(drawn(cx, "permission-backdrop"));

    // Clicking the right half of the window would close the drawer if it were
    // on top, but PermissionPrompt sits over it and absorbs the click.
    click(cx, point(px(850.), px(650.)));
    assert!(
        cx.read(|cx| shell.read(cx).drawer_open()),
        "PermissionPrompt sits over the z-50 workspace drawer"
    );
    assert!(drawn(cx, "permission-modal"));
}

/// `QuitWarningToast` (`z-[200]`, `QUIT_HUD_PRIORITY`) remains above the
/// `z-[70]` minimized plan pill and every `z-50` / `z-40` layer.
#[test]
fn quit_warning_toast_remains_on_top() {
    const {
        assert!(
            QUIT_HUD_PRIORITY > PlanView::PILL_PRIORITY,
            "quit warning (z-[200]) must outrank minimized plan pill (z-[70])"
        );
    }

    let mut app = app();
    let (shell, cx) = open(&mut app, "plan-mode,plan", 1280., 800.);
    let minimize = bounds(cx, "plan-overlay-minimize").center();
    click(cx, minimize);
    assert!(drawn(cx, "plan-overlay-restore"));

    cx.simulate_keystrokes("cmd-k");
    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    cx.dispatch_action(Quit);
    settle(cx);

    assert!(cx.read(quit_hud_shown));
    assert!(drawn(cx, "quit-warning-toast"));
    let names: Vec<String> = cx
        .read(|cx| shell.read(cx).pane_labels_drawn())
        .into_iter()
        .map(|r| r.name.to_string())
        .collect();
    assert_eq!(
        names.last().map(String::as_str),
        Some("quit-warning-toast"),
        "quit-warning-toast is painted last"
    );
}
