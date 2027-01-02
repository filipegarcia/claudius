//! Screenshots of the status line, light and dark, drawn offscreen by
//! gpui's headless Metal renderer (no window on screen, no Screen
//! Recording grant), over a [`FixtureStatus`].
//!
//! `cargo run -p claudius-status --example status_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-<scene>.png` at 2x: idle, mid-turn, the mode
//! menu open, the model picker open, and the seams (U09c) with each of
//! their menus open (the workspace switcher, the session picker, the
//! agent picker, the notification menu, the verbosity selector); the
//! model picker's advisor section and "More models" expanded (U09d); the
//! line with Compact and Clear, idle and mid-turn (U09h), and at 1440 and
//! 1024 px (U09l); a Bedrock Opus 4.1 session's retirement chip (CC
//! 2.1.353). A second argument keeps the scenes whose name starts with it.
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
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
    use claudius_status::notify::Permission;
    use claudius_status::picker;
    use claudius_status::seams::{Mark, WorkspaceEntry};
    use claudius_status::view::Popup;
    use claudius_status::{FixtureStatus, StatusHost, StatusLineView, StatusTarget};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    /// The fixture's clock.
    const T0: f64 = 1_795_683_600_000.0;

    /// The status line on the page's background, as the chat route
    /// shows it above the transcript.
    struct Frame {
        theme: ThemeName,
        status: Entity<StatusLineView>,
    }

    impl Render for Frame {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = claudius_theme::Theme::of(self.theme).palette;
            div()
                .size_full()
                .bg(hsla(p.background))
                .child(self.status.clone())
        }
    }

    struct Scene {
        name: &'static str,
        /// The page's seams (a [`StatusHost`]): the workspace chip, the
        /// session picker, the bell, copy, focus and verbosity.
        seams: bool,
        width: f32,
        height: f32,
        running: bool,
        /// Seconds into the running turn.
        at_sec: f64,
        open: Option<Popup>,
        extra: Extra,
    }

    /// What a U09d / U09h scene adds.
    #[derive(Clone, Copy, PartialEq)]
    enum Extra {
        None,
        /// The page's Compact and Clear.
        Buttons,
        /// A Sonnet 5.5 session with an Opus 5.5 advisor (Opus 4.8 and
        /// Sonnet 5 refused for it).
        Advisor,
        /// "More models" expanded over a probe reply.
        More,
        /// CC 2.1.353: a Bedrock Opus 4.1 session's retirement chip.
        Retirement,
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "idle",
                seams: false,
                width: 1200.,
                height: 72.,
                running: false,
                at_sec: 0.,
                open: None,
                extra: Extra::None,
            },
            Scene {
                name: "mid-turn",
                seams: false,
                width: 1200.,
                height: 72.,
                running: true,
                at_sec: 23.,
                open: None,
                extra: Extra::None,
            },
            Scene {
                name: "mode-open",
                seams: false,
                width: 1200.,
                height: 500.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Mode),
                extra: Extra::None,
            },
            Scene {
                name: "model-open",
                seams: false,
                width: 1200.,
                height: 640.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Model),
                extra: Extra::None,
            },
            Scene {
                name: "model-advisor",
                seams: false,
                width: 1200.,
                height: 640.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Model),
                extra: Extra::Advisor,
            },
            Scene {
                name: "model-more",
                seams: false,
                width: 1200.,
                height: 640.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Model),
                extra: Extra::More,
            },
            Scene {
                name: "compact-clear",
                seams: true,
                width: 1600.,
                height: 72.,
                running: false,
                at_sec: 0.,
                open: None,
                extra: Extra::Buttons,
            },
            // U09l: narrower than its content, the workspace name and the
            // model label give up width first (truncating), and what still
            // doesn't fit runs off the row's right edge, clipped.
            Scene {
                name: "compact-clear-1440",
                seams: true,
                width: 1440.,
                height: 72.,
                running: false,
                at_sec: 0.,
                open: None,
                extra: Extra::Buttons,
            },
            Scene {
                name: "compact-clear-1024",
                seams: true,
                width: 1024.,
                height: 72.,
                running: false,
                at_sec: 0.,
                open: None,
                extra: Extra::Buttons,
            },
            Scene {
                name: "compact-clear-mid-turn",
                seams: false,
                width: 1200.,
                height: 72.,
                running: true,
                at_sec: 23.,
                open: None,
                extra: Extra::Buttons,
            },
            Scene {
                name: "seams",
                seams: true,
                width: 1440.,
                height: 72.,
                running: false,
                at_sec: 0.,
                open: None,
                extra: Extra::None,
            },
            // CC 2.1.353 (docs/cc-parity/2.1.353/opus-41-retirement.png).
            Scene {
                name: "opus-41-retirement",
                seams: true,
                width: 1200.,
                height: 72.,
                running: false,
                at_sec: 0.,
                open: None,
                extra: Extra::Retirement,
            },
            Scene {
                name: "workspace-open",
                seams: true,
                width: 1440.,
                height: 360.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Workspace),
                extra: Extra::None,
            },
            Scene {
                name: "session-picker-open",
                seams: true,
                width: 1440.,
                height: 420.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Session),
                extra: Extra::None,
            },
            Scene {
                name: "agent-picker-open",
                seams: true,
                width: 1440.,
                height: 360.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Agent),
                extra: Extra::None,
            },
            Scene {
                name: "notify-open",
                seams: true,
                width: 1440.,
                height: 480.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Notify),
                extra: Extra::None,
            },
            Scene {
                name: "verbose-open",
                seams: true,
                width: 1440.,
                height: 640.,
                running: false,
                at_sec: 0.,
                open: Some(Popup::Verbose),
                extra: Extra::None,
            },
        ]
    }

    fn workspace(id: &str, name: &str, root: &str, color: &str) -> WorkspaceEntry {
        WorkspaceEntry {
            id: id.into(),
            name: name.into(),
            root_path: root.into(),
            mark: Mark::Letter {
                letter: name[..1].to_uppercase(),
                color: color.into(),
            },
            defaults: json!({ "verbose": "normal", "notifications": { "enabled": true } }),
        }
    }

    /// What the chat route around the line holds.
    fn host() -> StatusHost {
        let project = workspace("wks_demo", "project", "/Users/demo/project", "#d97757");
        let site = workspace("wks_site", "site", "/Users/demo/site", "#6a9bcc");
        let notes = WorkspaceEntry {
            mark: Mark::Wand {
                color: Some("#788c5d".into()),
            },
            ..workspace("wks_notes", "notes", "/Users/demo/notes", "#788c5d")
        };
        StatusHost {
            workspace: Some(project.clone()),
            workspaces: vec![project, site, notes].into(),
            active_id: Some("wks_demo".into()),
            cycle_focus: true,
            notifications: Some(Permission::Granted),
            tab: Some("s1".into()),
            ..StatusHost::default()
        }
    }

    /// The seams' own replies: the workspace's sessions, its agents and
    /// the session's notification prefs (snoozed for the hour).
    fn seam_replies(chat: &FixtureStatus) {
        chat.update(|s| {
            s.sessions = vec![
                json!({ "id": "s1", "cwd": "/Users/demo/project", "title": "Port the status line", "model": "claude-opus-4-5" }),
                json!({ "id": "7d0c4e2a91", "cwd": "/Users/demo/project", "title": "Fix the flaky scheduler test", "model": "claude-sonnet-4-5" }),
                json!({ "id": "b3f9a7c210", "cwd": "/Users/demo/project", "title": "  " }),
                json!({ "id": "e81d55aa07", "cwd": "/Users/demo/site", "title": "Elsewhere" }),
            ];
        });
        chat.reply(
            "/api/sessions/s1/agents",
            200,
            json!({ "agents": [
                { "name": "code-reviewer", "description": "Independent review of the current branch", "model": "sonnet" },
                { "name": "docs-writer", "description": "Drafts READMEs and changelogs from the code" },
                { "name": "migration-engineer", "description": "Plans and writes database migrations safely", "model": "opus" },
            ] }),
        );
        chat.reply(
            "/api/sessions/s1/notification-prefs",
            200,
            json!({ "sessionId": "s1", "blocked": false, "snoozeUntil": T0 + 3_600_000. }),
        );
        chat.reply(
            "/api/workspaces/wks_demo",
            200,
            json!({ "id": "wks_demo", "defaults": { "verbose": "normal" } }),
        );
    }

    fn chat() -> Arc<FixtureStatus> {
        let chat = FixtureStatus::new("s1");
        chat.update(|s| {
            s.model = json!("claude-opus-4-5");
            s.cwd = json!("/Users/demo/project");
            s.agent_cwd = Some(json!("/Users/demo/project/.claude/worktrees/status-line"));
            s.permission_mode = Some(json!("acceptEdits"));
            s.usage = json!({ "totalCostUsd": 0.4821, "outputTokens": 18_432 });
            s.last_turn_completed_at = Some(T0 - 120_000.);
        });
        chat.reply(&picker::context_url("s1"), 200, json!({ "percentage": 62 }));
        chat.reply(
            &picker::settings_url(Some("/Users/demo/project")).unwrap(),
            200,
            json!({ "settings": {} }),
        );
        chat.reply(
            &picker::models_url(Some("s1")).unwrap(),
            200,
            json!({ "models": [
                {
                    "value": "claude-opus-4-5",
                    "displayName": "Opus 4.5",
                    "description": "Most capable for complex work",
                    "supportsEffort": true,
                    "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                    "supportsFastMode": true,
                },
                {
                    "value": "claude-sonnet-4-5",
                    "displayName": "Sonnet 4.5",
                    "description": "Best for everyday tasks",
                    "supportsEffort": true,
                    "supportedEffortLevels": ["low", "medium", "high"],
                },
                {
                    "value": "claude-haiku-4-5",
                    "displayName": "Haiku 4.5",
                    "description": "Fastest for quick answers",
                },
            ] }),
        );
        chat
    }

    /// The advisor scene's session: Sonnet 5.5 on the `sonnet` alias, its
    /// list short enough for the advisor section to show under it.
    fn advisor_chat(chat: &FixtureStatus) {
        chat.update(|s| {
            s.model = json!("sonnet");
            s.advisor_model = Some("claude-opus-5-5".into());
        });
        chat.reply(
            &picker::models_url(Some("s1")).unwrap(),
            200,
            json!({ "models": [
                { "value": "sonnet", "displayName": "Sonnet", "description": "Sonnet 5.5 \u{b7} Best for everyday tasks", "resolvedModel": "claude-sonnet-5-5" },
                { "value": "haiku", "displayName": "Haiku", "description": "Haiku 5.5 \u{b7} Fastest for quick answers", "resolvedModel": "claude-haiku-5-5" },
            ] }),
        );
    }

    /// "More models"' probe: two pinned versions answer, one doesn't.
    fn probe_reply(chat: &FixtureStatus) {
        chat.reply(
            claudius_status::more::PROBE_URL,
            200,
            json!({ "results": [
                { "value": "claude-opus-4-5", "displayName": "Opus 4.5", "ok": true },
                { "value": "claude-opus-4-1-20250805", "displayName": "Opus 4.1", "ok": true },
                { "value": "claude-sonnet-4-20250514", "displayName": "Sonnet 4", "ok": true },
                { "value": "claude-3-7-sonnet-20250219", "displayName": "Sonnet 3.7", "ok": false, "error": "model not available on your plan" },
            ] }),
        );
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        // The row measures its width, then draws its labels.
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
        });
        let chat = chat();
        if scene.seams {
            seam_replies(&chat);
        }
        if scene.running {
            chat.event(json!({ "type": "turn_status", "status": "running" }));
        }
        match scene.extra {
            Extra::Advisor => advisor_chat(&chat),
            Extra::More => probe_reply(&chat),
            Extra::Retirement => chat.update(|s| {
                s.model = json!("us.anthropic.claude-opus-4-1-20250805-v1:0");
            }),
            Extra::None | Extra::Buttons => {}
        }
        let target: Arc<dyn StatusTarget> = chat.clone();
        let (handle, frame): (AnyWindowHandle, Entity<Frame>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(scene.width), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    let status = cx.new(|cx| {
                        let mut v = StatusLineView::new(target, theme, cx);
                        v.set_now(T0 + scene.at_sec * 1000., cx);
                        if scene.seams {
                            v.set_host(host(), cx);
                        }
                        if scene.extra == Extra::Buttons {
                            v.set_on_compact(|_, _| {}, cx);
                            v.set_on_clear(|_, _| {}, cx);
                        }
                        v
                    });
                    cx.new(|_| Frame { theme, status })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        // The context poll's first reading.
        cx.advance_clock(Duration::from_millis(picker::CONTEXT_FIRST_POLL_MS));
        draw(&mut cx, handle)?;
        if let Some(popup) = scene.open {
            cx.update(|cx| {
                let status = frame.read(cx).status.clone();
                status.update(cx, |v, cx| v.toggle(popup, cx));
            });
            draw(&mut cx, handle)?;
            if scene.extra == Extra::More {
                cx.update(|cx| {
                    let status = frame.read(cx).status.clone();
                    status.update(cx, |v, cx| v.toggle_more(cx));
                });
                draw(&mut cx, handle)?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: status_shots <out-dir>"))?;
        // An optional second argument keeps the scenes whose name starts
        // with it.
        let only = std::env::args().nth(2).unwrap_or_default();
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes().into_iter().filter(|s| s.name.starts_with(&only)) {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
