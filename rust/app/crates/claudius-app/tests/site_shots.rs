//! The marketing gallery's shots (T07b1, T07b2, T07b3): the scenes
//! `examples/site_shots.rs` draws (`support/site_scenes.rs`) are the PNGs
//! `site/index.html` shows, each opens the page the spec shoots and draws
//! it (headless, without a placeholder), the cost stub is the spec's
//! `buildCostFixture()`, each chat shot's chat is in the state its spec
//! snaps (the todos at 1/3, the ask waiting, the peer reply's tooltip
//! resolved, the workflow running, zen mode, the goal set then achieved),
//! each chat shot but zen draws the Activity rail on its session and
//! goal-states' frames the session header's goal row (T07b2a) at React's
//! sizes (T07b2a1), the shots come out at the spec's viewport
//! (goal-states.png at the spec's composite), the Customize shots the
//! native app can't draw say which deferred task owns them, and the
//! example needs an out dir that isn't `site/screenshots`.

#[path = "support/site_scenes.rs"]
mod site_scenes;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use claudius_app::route::{self, DevPage, Route, WorkspacePage, Workspaces};

use site_scenes::{USAGE, W1, parse_args, scenes};

/// The shots of `site/index.html`'s gallery (its `screenshots/*.png`),
/// copied 2026-12-21: the page shots (T07b1), the chat shots (T07b2), then
/// the Customize shots (T07b3, 2026-12-22).
const GALLERY: [&str; 30] = [
    "sessions",
    "skills",
    "agents",
    "mcp",
    "plugins",
    "cost",
    "git",
    "files",
    "workspace",
    "community",
    "chat",
    "todos",
    "goal-states",
    "ask-user-question",
    "workflow",
    "peer-message",
    "focus-mode",
    "customize-list",
    "customize-drawer-closed",
    "customize-drawer-open",
    "customization-pipeline-graph",
    "customization-database",
    "customization-notebooks",
    "customization-clippy",
    "customization-doom-hud",
    "customization-synthwave",
    "customization-minecraft",
    "customization-docker",
    "customization-konami",
    "customization-tracker",
];

#[test]
fn the_scenes_are_the_gallerys_shots() {
    let names: Vec<&str> = scenes().iter().map(|s| s.name).collect();
    let set: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(set.len(), names.len(), "a name twice: {names:?}");
    assert_eq!(set, GALLERY.into_iter().collect::<BTreeSet<_>>());
    // In a checkout with the site (not a par clone), each is an image the
    // page shows.
    let index = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../site/index.html");
    match std::fs::read_to_string(&index) {
        Ok(html) => {
            for name in names {
                assert!(
                    html.contains(&format!("src=\"screenshots/{name}.png\"")),
                    "site/index.html shows no screenshots/{name}.png"
                );
            }
        }
        Err(_) => eprintln!(
            "no {}: the names aren't checked against it",
            index.display()
        ),
    }
}

/// `resolveActiveWorkspace` with the bundled fixture's `claudius` active.
struct Claudius;

impl Workspaces for Claudius {
    fn exists(&self, id: &str) -> bool {
        id == W1
    }
    fn active(&self) -> Option<String> {
        Some(W1.into())
    }
    fn first(&self) -> Option<String> {
        Some(W1.into())
    }
}

#[test]
fn every_route_opens_the_page_the_spec_shoots() {
    let ws = |page| Route::page(W1, page);
    for scene in scenes() {
        let want = match scene.name {
            "sessions" => ws(WorkspacePage::Sessions),
            "agents" => ws(WorkspacePage::Agents),
            "skills" => ws(WorkspacePage::Skills),
            "mcp" => ws(WorkspacePage::Mcp),
            "plugins" => Route::Plugins,
            "cost" => ws(WorkspacePage::Cost),
            "git" => ws(WorkspacePage::Git),
            "files" => ws(WorkspacePage::Files {
                root: None,
                path: None,
                line: None,
            }),
            "workspace" => ws(WorkspacePage::Workspace),
            "community" => Route::Community,
            // The chat shots: the chat, on the scene's shown tab (the dev
            // previews `chat-screenshots.spec.ts` opens are React-only
            // stand-ins for it; focus-mode and goal-showcase open `/`).
            "chat" | "todos" | "ask-user-question" | "peer-message" | "workflow" | "focus-mode"
            | "goal-states" => Route::chat(W1),
            // The Customize shots: the management page (in Synthwave too),
            // the chat behind the rail's tile, and the pages customizations
            // publish. Clippy's, DOOM HUD's and Konami's routes are their
            // previews' (another server's `/` and `/cost`).
            "customize-list" | "customization-synthwave" => Route::Customize,
            "customize-drawer-closed"
            | "customize-drawer-open"
            | "customization-clippy"
            | "customization-konami" => Route::chat(W1),
            "customization-pipeline-graph" => ws(WorkspacePage::Pipeline),
            "customization-database" => ws(WorkspacePage::Database),
            "customization-notebooks" => ws(WorkspacePage::Notebooks),
            "customization-doom-hud" => ws(WorkspacePage::Cost),
            "customization-minecraft" => ws(WorkspacePage::Dev(DevPage::MinecraftPreview)),
            "customization-docker" => ws(WorkspacePage::Docker),
            "customization-tracker" => ws(WorkspacePage::Tracker),
            other => panic!("{other}: no page to expect"),
        };
        assert_eq!(
            route::resolve(scene.route, &Claudius),
            want,
            "{} ({})",
            scene.name,
            scene.route
        );
    }
}

/// The shown session's state, as the transcripts replay it.
fn shown(fx: &site_scenes::Fixtures, id: &str) -> claudius_client::state::ChatState {
    let mut out = None;
    assert!(
        fx.transcripts.read(id, &mut |s| out = Some(s.clone())),
        "{id}: no transcript"
    );
    out.unwrap()
}

/// Each chat shot's chat, before it's drawn: the workspace's strip is the
/// spec's (its tabs, the shown one active), and the shown session's log
/// replays to the state the spec snaps.
#[test]
fn every_chat_scene_replays_the_specs_state() {
    use claudius_app::chat_surface_banners::{TodosBannerSummary, todos_summary};
    use claudius_chat::source::NO_TRANSPORT;
    use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
    use futures::executor::block_on;
    use serde_json::json;
    use site_scenes::*;

    let mut chats = 0;
    for scene in scenes() {
        let Some(chat) = scene.chat else { continue };
        chats += 1;
        let name = scene.name;
        let chat = chat();
        let mut fx = fixtures(&scene);
        let tabs = block_on(fx.data.open_tabs(W1)).unwrap();
        let ids: Vec<&str> = chat.tabs.iter().map(|(id, _)| *id).collect();
        assert_eq!(tabs.tabs, ids, "{name}");
        assert_eq!(tabs.active_id.as_deref(), Some(chat.active), "{name}");
        for (id, title) in &chat.tabs {
            assert_eq!(
                tabs.titles.get(*id).and_then(|t| t.as_str()),
                *title,
                "{name}: {id}'s title"
            );
        }
        let s = shown(&fx, chat.active);
        assert!(s.ready && !s.replaying, "{name}: not bound");
        match name {
            "chat" => assert!(s.messages.is_empty(), "chat: {:?}", s.messages),
            "todos" => assert_eq!(
                todos_summary(&s.latest_todos, &s.todos_stale),
                Some(TodosBannerSummary {
                    total: 3,
                    done: 1,
                    active_text: Some("Capturing marketing screenshots".into()),
                    stale: false,
                })
            ),
            "ask-user-question" => {
                let (ask, label) = chat.prompt.clone().expect("the ask");
                assert_eq!(label, ASK_LABEL);
                let headers: Vec<&str> = ask["questions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|q| q["header"].as_str().unwrap())
                    .collect();
                assert_eq!(headers, ["Styling", "Theme"]);
                assert!(s.pending, "the turn waits on the answer");
                // The transcript holds the ask too, as a live chat's does.
                let asks: Vec<&serde_json::Value> =
                    s.pending_asks.iter().map(|a| &a.0["requestId"]).collect();
                assert_eq!(asks, [&ask["requestId"]], "the transcript's pending ask");
            }
            "peer-message" => {
                let peer = s
                    .messages
                    .iter()
                    .find(|m| m.uuid == PEER_UUID)
                    .and_then(|m| m.peer.clone())
                    .expect("the sibling's reply");
                assert_eq!(peer.name.as_deref(), Some("payments-7c"));
                assert_eq!(peer.pid, Some(48211.));
                // The spec's stub answers the lookup; nothing else is mocked.
                let get = |url: &str| FetchRequest {
                    id: FetchId(1),
                    method: "GET",
                    url: url.into(),
                    headers: Vec::new(),
                    body: None,
                };
                let rx = fx
                    .transcripts
                    .fetch(get("/api/sessions/peer-source?from=uds%3A%2Ftmp"))
                    .expect("the stubbed lookup");
                match block_on(rx).unwrap() {
                    FetchOutcome::Response { status, body } => {
                        assert_eq!(status, 200);
                        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(v["source"]["sessionId"], json!(PEER_SIBLING));
                        assert_eq!(v["source"]["hostedHere"], json!(true));
                    }
                    other => panic!("peer-source: {other:?}"),
                }
                assert!(
                    fx.transcripts
                        .fetch(get("/api/sessions/x/rewind"))
                        .is_none(),
                    "an unstubbed request fails as the fixture's do ({NO_TRANSPORT})"
                );
            }
            "workflow" => {
                let task = s.tasks.get("ws9wwsm3s").expect("the workflow's task");
                assert_eq!(task.status, "running");
                assert_eq!(task.summary.as_deref(), Some(WORKFLOW_SUMMARY));
                assert!(s.pending, "the turn is still running");
            }
            "focus-mode" => {
                assert_eq!(
                    s.session_title,
                    json!("Migrate checkout to the new payments API")
                );
                assert_eq!(s.messages.len(), 4, "two prompts, two answers");
                assert!(!s.pending);
            }
            "goal-states" => {
                // The fresh session, then the goal API's event, then the
                // dev broadcast's.
                assert!(s.goal.is_none());
                assert_eq!(scene.frames.len(), 2);
                let mut states = Vec::new();
                for frame in scene.frames {
                    assert!(fx.held.play(frame.events), "frame {}", frame.badge);
                    let g = shown(&fx, chat.active).goal.expect("a goal");
                    states.push((g.text, g.achieved, g.summary));
                }
                assert_eq!(
                    states,
                    [
                        (json!(GOAL_TEXT), false, json!(null)),
                        (json!(GOAL_TEXT), true, json!(GOAL_SUMMARY)),
                    ]
                );
                assert_eq!(fx.held.left(), 0);
                assert!(!fx.held.play(1), "nothing more held back");
            }
            // The overlay's conversation: the request, then the Glob and
            // the Read answered and the Write still running, its turn too.
            "customize-drawer-closed" => {
                use claudius_client::types::{DisplayBlock, Role};
                let first = s.messages.first().expect("the request");
                assert_eq!(first.role, Role::User);
                assert!(
                    matches!(&first.blocks[..], [DisplayBlock::Text { text }] if text == PIPELINE_REQUEST),
                    "{:?}",
                    first.blocks
                );
                let tools: Vec<(String, String, bool)> = s
                    .messages
                    .iter()
                    .flat_map(|m| &m.blocks)
                    .filter_map(|b| match b {
                        DisplayBlock::ToolUse {
                            name,
                            input,
                            result,
                            ..
                        } => {
                            let path = input
                                .get("pattern")
                                .or_else(|| input.get("file_path"))
                                .and_then(|p| p.as_str())
                                .unwrap_or_default()
                                .to_owned();
                            Some((name.clone(), path, result.is_some()))
                        }
                        _ => None,
                    })
                    .collect();
                let want: Vec<(String, String, bool)> = PIPELINE_TOOLS
                    .iter()
                    .map(|(t, p, done)| ((*t).into(), (*p).into(), *done))
                    .collect();
                assert_eq!(tools, want);
                assert!(s.pending, "the turn is still running");
            }
            other => panic!("{other}: no state to expect"),
        }
    }
    assert_eq!(chats, 8);
}

/// The Customize shots (T07b3): the native app draws the closed drawer's
/// tile; the rest wait on the Customize UI (U17) or the pages
/// customizations publish (U14g), both deferred by the user, and each
/// says which. (`every_scene_draws_its_page` checks a marked one really
/// isn't drawn.)
#[test]
fn the_customize_shots_name_what_they_wait_on() {
    let all = scenes();
    let scene = |name: &str| {
        all.iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("no {name} scene"))
    };
    assert_eq!(scene("customize-drawer-closed").missing, None);
    for (name, owner) in [
        ("customize-list", "U17"),
        ("customize-drawer-open", "U17"),
        ("customization-pipeline-graph", "U14g"),
        ("customization-database", "U14g"),
        ("customization-notebooks", "U14g"),
        ("customization-clippy", "U17"),
        ("customization-doom-hud", "U17"),
        ("customization-synthwave", "U17"),
        ("customization-minecraft", "U17"),
        ("customization-docker", "U14g"),
        ("customization-konami", "U17"),
        ("customization-tracker", "U14g"),
    ] {
        let why = scene(name)
            .missing
            .unwrap_or_else(|| panic!("{name}: drawn natively?"));
        assert!(why.contains(owner), "{name}: {why}");
    }
    // The spec dismisses the management page's guided tour before both
    // of its snaps, and paints the second in Synthwave.
    for name in ["customize-list", "customization-synthwave"] {
        assert!(
            scene(name)
                .store
                .contains(&site_scenes::CUSTOMIZE_HELP_SEEN),
            "{name}"
        );
    }
    assert!(
        scene("customization-synthwave")
            .store
            .contains(&("claudius.theme", "synthwave"))
    );
}

/// Each chat shot's status line and tab strip follow the shown session
/// (T07b2c), as a live chat's do: working while its turn runs (its timer
/// on the shots' clock), idle once it ended, on the model its log reported
/// (else the fixture's), at the cost its replies add up to (none before
/// one); and the shown tab is labelled by the session's title
/// (focus-mode's `session_title`), else its saved title, else its id's
/// first 8 characters. macOS (the CoreText text system).
#[cfg(target_os = "macos")]
#[test]
fn every_chat_scene_shows_its_sessions_status_and_title() {
    use std::sync::Arc;

    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::ThemeName;
    use gpui::{
        AppContext as _, Entity, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions,
        px, size,
    };
    use gpui_apple::AppleTextSystem;

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    }

    /// The status line's label, timer, model chip and cost chip, and the
    /// strip's labels (the shown one first).
    type Seen = (
        String,
        Option<String>,
        Option<String>,
        Option<(String, Option<String>)>,
        Vec<String>,
    );
    let s = |v: &str| v.to_owned();
    let want = |name: &str| -> Seen {
        let opus = Some(s("Opus 4.5"));
        match name {
            "chat" => (s("Idle"), None, opus, None, vec![s("a6ef5b44")]),
            "todos" => (
                s("Idle"),
                None,
                opus,
                Some((s("$0.0010"), Some(s("10 tok")))),
                vec![s("98a3c4f1")],
            ),
            "ask-user-question" => (
                s("Working"),
                Some(s("14s")),
                opus,
                Some((s("$0.0005"), Some(s("5 tok")))),
                vec![
                    s("98a3c4f1"),
                    s("Call AskUserQuestion now with two questions"),
                ],
            ),
            "peer-message" => (
                s("Idle"),
                None,
                opus,
                Some((s("$0.0010"), Some(s("10 tok")))),
                vec![s("stripe idempotency"), s("refund flow")],
            ),
            "workflow" => (
                s("Working"),
                Some(s("14s")),
                opus,
                Some((s("$0.0005"), Some(s("5 tok")))),
                vec![s("98a3c4f1")],
            ),
            "focus-mode" => (
                s("Idle"),
                None,
                Some(s("Sonnet 4.6")),
                Some((s("$0.016"), Some(s("600 tok")))),
                vec![s("Migrate checkout to the new payments API")],
            ),
            "goal-states" => (s("Idle"), None, opus, None, vec![s("c3e1a7d5")]),
            // T07b3: the Write is still running, under React's tab title.
            "customize-drawer-closed" => (
                s("Working"),
                Some(s("14s")),
                opus,
                Some((s("$0.0010"), Some(s("10 tok")))),
                vec![s("Today at 10:13 AM")],
            ),
            other => panic!("{other}: no status to expect"),
        }
    };

    let (w, h) = site_scenes::VIEWPORT;
    let (mut seen_all, mut want_all) = (Vec::new(), Vec::new());
    for scene in scenes().into_iter().filter(|s| s.chat.is_some()) {
        let app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        app.update(|cx| claudius_app::init(ThemeName::DEFAULT, cx));
        let site_scenes::Fixtures {
            data,
            transcripts,
            sessions,
            store,
            pages,
            ..
        } = site_scenes::fixtures(&scene);
        let (handle, shell): (_, Entity<Shell>) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Shell::with_parts(
                            data,
                            transcripts,
                            Appearance::Fixed(ThemeName::DEFAULT),
                            store,
                            window,
                            cx,
                        )
                        .with_sessions(sessions, window, cx)
                    })
                })
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, &app);
        cx.simulate_resize(size(px(w as f32), px(h as f32)));
        cx.update(|_, cx| shell.update(cx, |s, cx| site_scenes::install(s, &scene, pages, cx)));
        settle(&mut cx);
        cx.update(|window, cx| shell.update(cx, |s, cx| site_scenes::open(s, &scene, window, cx)));
        settle(&mut cx);
        cx.update(|_, cx| shell.update(cx, |s, cx| (scene.act)(s, cx)));
        settle(&mut cx);

        let name = scene.name;
        let seen: Seen = cx.read(|cx| {
            let shell = shell.read(cx);
            let line = shell
                .status_view()
                .unwrap_or_else(|| panic!("{name}: no status line"))
                .read(cx)
                .model()
                .unwrap_or_else(|| panic!("{name}: the status line reads no session"));
            let mut tabs = shell.tab_views();
            tabs.sort_by_key(|t| !t.active);
            (
                line.label,
                line.elapsed,
                line.model.map(|m| m.text),
                line.cost.map(|c| (c.cost, c.tokens)),
                tabs.into_iter().map(|t| t.label).collect(),
            )
        });
        seen_all.push((name, seen));
        want_all.push((name, want(name)));
    }
    assert_eq!(seen_all, want_all);
}

/// goal-showcase.spec.ts's composite: each caption band over its frame,
/// 16 px above and below, 20 between, on `#0a0a0a`, as wide as the widest
/// frame (880 x 290 for its two header snaps).
#[test]
fn the_stack_is_the_specs_composite() {
    let px = |c: [u8; 3]| image::Rgba([c[0], c[1], c[2], 255]);
    let (cap, one, two) = (px([1, 1, 1]), px([2, 2, 2]), px([3, 3, 3]));
    let band = |w, h, c| image::RgbaImage::from_pixel(w, h, c);
    let out = site_scenes::stack(&[
        (band(880, 48, cap), band(880, 57, one)),
        (band(880, 48, cap), band(880, 85, two)),
    ]);
    assert_eq!(out.dimensions(), (880, 16 + 48 + 57 + 20 + 48 + 85 + 16));
    assert_eq!(out.dimensions(), (880, 290));
    let bg = image::Rgba(site_scenes::STACK_BG);
    for (y, want) in [
        (0, bg),
        (15, bg),
        (16, cap),
        (63, cap),
        (64, one),
        (120, one),
        (121, bg),
        (140, bg),
        (141, cap),
        (189, two),
        (273, two),
        (274, bg),
        (289, bg),
    ] {
        assert_eq!(out.get_pixel(440, y), &want, "y = {y}");
    }
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn the_out_dir_is_required() {
    for given in [&[][..], &[""]] {
        assert_eq!(
            parse_args(args(given), "/Users/me/claudius"),
            Err(USAGE.to_owned()),
            "{given:?}"
        );
    }
    let parsed = parse_args(args(&["scratch/site-shots", "gi"]), "/Users/me/claudius").unwrap();
    assert_eq!(
        parsed.out,
        PathBuf::from("/Users/me/claudius/scratch/site-shots")
    );
    assert_eq!(parsed.only.as_deref(), Some("gi"));
    // A sibling of the gallery is fine.
    assert!(parse_args(args(&["site/screenshots-native"]), "/Users/me/claudius").is_ok());
    assert!(parse_args(args(&["/tmp/site-shots"]), "/Users/me/claudius").is_ok());
}

#[test]
fn the_out_dir_is_never_site_screenshots() {
    for out in [
        "site/screenshots",
        "site/screenshots/",
        "./site/../site/screenshots",
        "../claudius/site/screenshots",
        "site/screenshots/native",
        "/Users/me/claudius/site/screenshots",
        "Site/Screenshots",
    ] {
        let err = parse_args(args(&[out]), "/Users/me/claudius").unwrap_err();
        assert!(err.contains("site/screenshots"), "{out}: {err}");
    }
    // Nor through a symlink to it.
    let tmp = tempfile::tempdir().unwrap();
    let gallery = tmp.path().join("site").join("screenshots");
    std::fs::create_dir_all(&gallery).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&gallery, tmp.path().join("shots")).unwrap();
        let cwd = tmp.path().to_str().unwrap();
        assert!(parse_args(args(&["shots"]), cwd).is_err());
        assert!(parse_args(args(&["shots/"]), cwd).is_err());
    }
}

#[test]
fn the_shots_come_out_at_the_specs_viewport() {
    // gpui's headless window draws at 2x.
    let drawn = image::RgbaImage::from_pixel(2560, 1440, image::Rgba([10, 20, 30, 255]));
    let shot = site_scenes::to_viewport(drawn);
    assert_eq!(shot.dimensions(), (1280, 720));
    assert_eq!(shot.get_pixel(640, 360), &image::Rgba([10, 20, 30, 255]));
    let at_1x = image::RgbaImage::new(1280, 720);
    assert_eq!(site_scenes::to_viewport(at_1x).dimensions(), (1280, 720));
}

/// The parts of `buildCostFixture()` that don't depend on the day it runs
/// (its PRNG's draws), as node 22 printed them from the spec's function:
/// the sessions newest first, each `(id prefix, days back, first seen ms
/// before last, turns, cost, model without its `claude-`)`.
const SPEC_SESSIONS: [(&str, f64, f64, f64, f64, &str); 14] = [
    ("00000a01", 1., 13_972_320., 4., 3.939, "opus-4-7"),
    ("00000a08", 6., 1_837_439., 28., 2.987, "haiku-4-5"),
    ("00000a09", 7., 136_799., 8., 1.085, "haiku-4-5"),
    ("00000a03", 9., 9_851_039., 23., 9.286, "haiku-4-5"),
    ("00000a04", 11., 13_512_960., 21., 5.846, "sonnet-4-6"),
    ("00000a02", 17., 11_908_800., 22., 10.887, "opus-4-7"),
    ("00000a0d", 19., 11_478_240., 20., 2.001, "opus-4-7"),
    ("00000a06", 25., 13_412_160., 6., 6.861, "sonnet-4-6"),
    ("00000a0c", 26., 6_082_560., 19., 11.072, "opus-4-7"),
    ("00000a0b", 27., 10_185_120., 15., 8.565, "opus-4-7"),
    ("00000a05", 28., 1_144_800., 20., 10.528, "sonnet-4-6"),
    ("00000a07", 29., 5_548_320., 13., 4.22, "opus-4-7"),
    ("00000a00", 30., 8_668_800., 4., 3.398, "sonnet-4-6"),
    ("00000a0a", 32., 11_390_400., 21., 6.428, "haiku-4-5"),
];

#[test]
fn the_cost_stub_is_the_specs_cost_fixture() {
    const DAY: f64 = 86_400_000.;
    let now = 1_796_558_400_000.; // 2026-12-06 12:00 UTC
    let today = site_scenes::local_midnight(now);
    let report = site_scenes::site_cost_report(now);

    // 60 days, oldest first, ending today.
    let days = &report.by_day;
    assert_eq!(days.len(), 60);
    let key = |ms: f64| claudius_cost::format::day_key(&chrono::Local, ms);
    assert_eq!(days[59].date, key(today));
    assert_eq!(days[0].date, key(today - 59. * DAY));
    // Its zero days, the outlier five days back, and a strong today.
    for back in [47, 38, 33, 22, 14, 6] {
        assert_eq!(days[59 - back].usd, 0., "{back} days back");
    }
    assert_eq!(days[54].usd, 9.85);
    assert!(days[59].usd >= 5.4, "{}", days[59].usd);
    let total: f64 = days.iter().map(|d| d.usd).sum();
    assert!((report.total_usd - total).abs() < 0.006, "{report:?}");
    assert_eq!(report.today_usd, (days[59].usd * 100.).round() / 100.);

    let got: Vec<_> = report
        .by_session
        .iter()
        .map(|s| {
            (
                &s.session_id[..8],
                (today - s.last_seen_ms) / DAY,
                s.last_seen_ms - s.first_seen_ms,
                s.num_turns,
                s.total_usd,
                s.model
                    .as_deref()
                    .unwrap_or("")
                    .trim_start_matches("claude-"),
            )
        })
        .collect();
    assert_eq!(got, SPEC_SESSIONS.to_vec());
    // The ids' tails, and no titles (the spec maps the titles away).
    assert_eq!(
        report.by_session[0].session_id,
        "00000a01-feed-4f00-9a00-00000000c001"
    );
    assert!(report.by_session.iter().all(|s| s.title.is_none()));
    let models: Vec<&str> = report.by_model.iter().map(|m| m.model.as_str()).collect();
    assert_eq!(
        models,
        ["claude-sonnet-4-6", "claude-opus-4-7", "claude-haiku-4-5"]
    );
    assert_eq!(
        report.note.as_deref(),
        Some("Project-local from on-disk session JSONLs.")
    );
}

/// No chat shot shows a scrollbar (T07b2e), as none of the spec's does,
/// however long after its last scroll it is taken: `install` pins the
/// theme's scrollbars still (`still_scrollbars`). gpui-component's showed
/// for 2 s after its list scrolled and then faded out, on the wall clock,
/// so the shots caught the thumb whole, fading or gone with the machine's
/// load. Here each overflowing transcript scrolls a wheel's worth just
/// before its last frames, which showed the thumb on any machine, and the
/// long ones must overflow. macOS (the CoreText text system).
#[cfg(target_os = "macos")]
#[test]
fn no_chat_shot_shows_a_scrollbar() {
    use std::sync::Arc;

    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::ThemeName;
    use gpui::{
        AppContext as _, Bounds, Entity, TestAppContext, TestDispatcher, VisualTestContext,
        WindowOptions, point, px, size,
    };
    use gpui_apple::AppleTextSystem;

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    }

    let (w, h) = site_scenes::VIEWPORT;
    let mut overflowing = Vec::new();
    for scene in scenes().into_iter().filter(|s| s.chat.is_some()) {
        let app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        app.update(|cx| claudius_app::init(ThemeName::DEFAULT, cx));
        let site_scenes::Fixtures {
            data,
            transcripts,
            sessions,
            store,
            pages,
            ..
        } = site_scenes::fixtures(&scene);
        let (handle, shell): (_, Entity<Shell>) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Shell::with_parts(
                            data,
                            transcripts,
                            Appearance::Fixed(ThemeName::DEFAULT),
                            store,
                            window,
                            cx,
                        )
                        .with_sessions(sessions, window, cx)
                    })
                })
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, &app);
        cx.simulate_resize(size(px(w as f32), px(h as f32)));
        cx.update(|_, cx| shell.update(cx, |s, cx| site_scenes::install(s, &scene, pages, cx)));
        settle(&mut cx);
        cx.update(|window, cx| shell.update(cx, |s, cx| site_scenes::open(s, &scene, window, cx)));
        settle(&mut cx);
        cx.update(|_, cx| shell.update(cx, |s, cx| (scene.act)(s, cx)));
        settle(&mut cx);

        let name = scene.name;
        let active = scene.chat.map(|chat| chat().active).unwrap_or_default();
        let view = cx
            .read(|cx| shell.read(cx).chat_view(active))
            .unwrap_or_else(|| panic!("{name}: no transcript"));
        let list = view.read_with(&cx, |v, _| v.list_state().clone());
        if list.max_offset_for_scrollbar().y > px(0.) {
            overflowing.push(name);
            list.scroll_by(px(-40.));
            view.update(&mut cx, |_, cx| cx.notify());
            settle(&mut cx);
        }
        // What paints with any colour in the scrollbar's track, gpui-base's
        // 16 px down the list's right edge: its track and its thumb, at the
        // opacity they show at.
        let shown: Vec<_> = cx.update(|window, _| {
            let list = list.viewport_bounds();
            let track = Bounds::new(
                point(list.right() - px(16.), list.top()),
                size(px(16.), list.size.height),
            )
            .scale(window.scale_factor());
            window
                .painted_quads()
                .into_iter()
                .filter(|q| {
                    q.bounds.left() >= track.left()
                        && q.bounds.right() <= track.right()
                        && q.bounds.top() >= track.top()
                        && q.bounds.bottom() <= track.bottom()
                        && !q.background.is_transparent()
                })
                .map(|q| (q.bounds, q.background))
                .collect()
        });
        assert!(shown.is_empty(), "{name}: a scrollbar shows: {shown:?}");
    }
    // customize-drawer-closed's fits since its status line and session
    // header are out (T07b3e), as React's overlay did.
    assert_eq!(
        overflowing,
        ["todos", "ask-user-question", "workflow"],
        "the transcripts that overflow"
    );
}

/// Every scene drawn headless at the spec's viewport, as the example draws
/// it: what it must show is on screen with a size, and no placeholder card
/// (or, for a scene the native app can't draw yet, not what it must show).
/// The git scene's split mode comes from its seeded `localStorage`; the
/// chat shots' hover opens its tooltip, each stacked frame draws its state
/// and crops a band, and each chat shows what its spec checks before its
/// snap. macOS (the CoreText text system).
#[cfg(target_os = "macos")]
#[test]
fn every_scene_draws_its_page() {
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_a11y::probe;
    use claudius_app::nav::FocusLevel;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::rows::Row;
    use claudius_gpui_theme::ThemeName;
    use gpui::{
        AppContext as _, Entity, Pixels, TestAppContext, TestDispatcher, VisualTestContext,
        WindowOptions, px, size,
    };
    use gpui_apple::AppleTextSystem;

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    }

    // The hover and the crops find their elements through the probe.
    probe::enable();
    let (w, h) = site_scenes::VIEWPORT;
    for scene in scenes() {
        let app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        app.update(|cx| claudius_app::init(ThemeName::DEFAULT, cx));
        let site_scenes::Fixtures {
            data,
            transcripts,
            sessions,
            store,
            pages,
            mut held,
        } = site_scenes::fixtures(&scene);
        let (handle, shell): (_, Entity<Shell>) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        Shell::with_parts(
                            data,
                            transcripts,
                            Appearance::Fixed(ThemeName::DEFAULT),
                            store,
                            window,
                            cx,
                        )
                        .with_sessions(sessions, window, cx)
                    })
                })
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, &app);
        cx.simulate_resize(size(px(w as f32), px(h as f32)));
        cx.update(|_, cx| shell.update(cx, |s, cx| site_scenes::install(s, &scene, pages, cx)));
        settle(&mut cx);
        cx.update(|window, cx| shell.update(cx, |s, cx| site_scenes::open(s, &scene, window, cx)));
        settle(&mut cx);
        cx.update(|_, cx| shell.update(cx, |s, cx| (scene.act)(s, cx)));
        settle(&mut cx);
        let name = scene.name;
        if let Some(id) = scene.hover {
            assert!(
                cx.update(|window, cx| site_scenes::hover(window, cx, id)),
                "{name}: nothing to hover at `{id}`"
            );
            settle(&mut cx);
            // The tooltip's delay.
            cx.executor().advance_clock(Duration::from_millis(600));
            settle(&mut cx);
        }

        // A stacked shot's frames: each lands its events and crops a band
        // (the session header is drawn either way).
        let mut frames_drawn = Vec::new();
        let mut bands = Vec::new();
        for frame in scene.frames {
            assert!(held.play(frame.events), "{name}: frame {}", frame.badge);
            settle(&mut cx);
            let crop = scene.crop.expect("a stacked shot crops");
            let band = cx
                .update(|window, _| site_scenes::crop_bounds(window, crop))
                .unwrap_or_else(|| panic!("{name}: frame {}: no {crop:?}", frame.badge));
            assert!(
                band.size.width > px(0.) && band.size.height > px(0.),
                "{name}: frame {}: {band:?}",
                frame.badge
            );
            frames_drawn.push((frame.shows, cx.debug_bounds(frame.shows).is_some()));
            bands.push(band.size);
        }
        if name == "goal-states" {
            // T07b2a1: the session header as React's two snaps draw it:
            // 880 x 57 (the title row 26, the goal row 30, one border),
            // then the achieved goal's row with its summary's two 11 px
            // lines. React's lines are 14.67 (`text-xs`'s 4/3 leading), a
            // box 84.33 tall that Playwright's clip rounds out to 85 rows;
            // gpui snaps each line to the device pixel (14.5 at 2x), so
            // the native box is 84.
            let line = cx.update(|window, _| window.pixel_snap(px(11. * 4. / 3.)));
            assert_eq!(line, px(14.5), "{name}: at 2x");
            assert_eq!(
                bands,
                [
                    size(px(880.), px(26. + 30. + 1.)),
                    size(px(880.), px(26. + 2. + 16. + 2.) + line * 2. + px(8. + 1.)),
                ],
                "{name}"
            );
            // The composite (16 + 48 + 57 + 20 + 48 + 84 + 16) as
            // `examples/site_shots.rs` crops at 2x and scales to 1x.
            let at_1x = |v: Pixels| ((f32::from(v) * 2.).round() / 2.).round() as u32;
            let (cap, gap, pad) = (48, 20, 16);
            let h = pad + cap + at_1x(bands[0].height) + gap + cap + at_1x(bands[1].height) + pad;
            assert_eq!(h, 289, "{name}: React's 290 less the clip's row");
        }

        let placeholder = cx.debug_bounds("placeholder").is_some();
        let shows: &'static str = scene.shows;
        if let Some(why) = scene.missing {
            assert!(
                placeholder
                    || (cx.debug_bounds(shows).is_none() && frames_drawn.iter().all(|f| !f.1)),
                "{name}: marked missing ({why}) but `{shows}` is drawn: drop the mark"
            );
            continue;
        }
        for (sel, drawn) in frames_drawn {
            assert!(drawn, "{name}: a frame draws no `{sel}`");
        }
        assert!(!placeholder, "{name}: the placeholder card is drawn");
        let at = cx
            .debug_bounds(shows)
            .unwrap_or_else(|| panic!("{name}: `{shows}` isn't drawn"));
        assert!(
            at.size.width > px(0.) && at.size.height > px(0.),
            "{name}: `{shows}` is {:?}",
            at.size
        );
        if let Some(chat) = scene.chat {
            let active = chat().active;
            assert_eq!(
                cx.read(|cx| shell.read(cx).chat_tab()).as_deref(),
                Some(active),
                "{name}: not on the scene's tab"
            );
            // The Activity rail beside the chat (T07b2a), on the shown
            // session, as React draws it but in zen; its card bound as the
            // shot is taken, on the shots' clock.
            let rail = cx.read(|cx| {
                let rail = shell.read(cx).rail_view()?;
                let m = rail.read(cx).model()?;
                Some((
                    m.session_id.clone(),
                    m.todos.body.rows.len(),
                    m.card.elapsed.clone(),
                ))
            });
            if name == "focus-mode" {
                assert!(
                    cx.debug_bounds("right-rail").is_none(),
                    "{name}: a rail in zen"
                );
            } else {
                assert!(
                    cx.debug_bounds("right-rail").is_some(),
                    "{name}: no Activity rail"
                );
                let todos = if name == "todos" {
                    site_scenes::TODOS.len()
                } else {
                    0
                };
                assert_eq!(
                    rail,
                    Some((Some(active.to_owned()), todos, "0s".into())),
                    "{name}"
                );
                // T07b2a2: the spec's fresh HOME has no notifications, so
                // no unread count on the rail's Notifications row or on a
                // workspace tile; the session card names the model the
                // session reports, as the status line does (not an em
                // dash).
                assert!(
                    cx.debug_bounds("notifications-drawer-trigger").is_some(),
                    "{name}: no Notifications row"
                );
                assert!(
                    cx.debug_bounds("notifications-drawer-badge").is_none(),
                    "{name}: an unread count on the Notifications row"
                );
                let tiles: Vec<String> = cx.read(|cx| {
                    shell
                        .read(cx)
                        .state()
                        .workspaces()
                        .iter()
                        .map(|w| w.id.clone())
                        .collect()
                });
                assert!(tiles.len() > 1, "{name}: {tiles:?}");
                for ws in tiles {
                    let sel: &'static str =
                        Box::leak(format!("workspace-notification-badge-{ws}").into_boxed_str());
                    assert!(
                        cx.debug_bounds(sel).is_none(),
                        "{name}: an unread badge on {ws}'s tile"
                    );
                }
                let model = cx.read(|cx| {
                    let rail = shell.read(cx).rail_view()?;
                    Some(rail.read(cx).model()?.card.model.clone())
                });
                assert_eq!(model.as_deref(), Some("Opus 4.5"), "{name}: the card");
            }
            // T07b2e1: the chat's clock (its stamps' "today", its timers,
            // the splash's greeting) is pinned, not the wall clock's.
            let clock = cx.read(|cx| {
                let shell = shell.read(cx);
                shell.chat_view(active).map(|v| v.read(cx).clock_ms())
            });
            let want = if name == "customize-drawer-closed" {
                site_scenes::pipeline_write_at() + site_scenes::PIPELINE_WRITE_MS
            } else {
                site_scenes::STATUS_NOW
            };
            assert_eq!(clock, Some(want), "{name}: the chat's clock");
        }
        // T07b2e1: the pages' clocks are the demo's, whatever day it is:
        // the Cost chart ends on its day, the Community times count back
        // from it.
        let demo = claudius_notifications::fixture::DEMO_NOW;
        match name {
            "cost" => {
                let today = cx.read(|cx| {
                    let screen = shell.read(cx).cost_screen()?;
                    let page = screen.read(cx).page()?;
                    page.spend.as_ref()?.chart_today
                });
                assert_eq!(today, Some(demo), "cost: the chart's today");
            }
            "community" => {
                let now = cx.read(|cx| {
                    let screen = shell.read(cx).community_screen()?;
                    Some(screen.read(cx).page()?.now())
                });
                assert_eq!(now, Some(demo), "community: the page's clock");
            }
            _ => {}
        }
        let drawn = |cx: &mut VisualTestContext, sel: &'static str| cx.debug_bounds(sel).is_some();
        let probed = |cx: &mut VisualTestContext, id: &'static str| {
            cx.update(|window, _| probe::find(window, id).is_some())
        };
        match name {
            "git" => {
                let split = cx.read(|cx| {
                    shell
                        .read(cx)
                        .git_screen()
                        .and_then(|s| s.read(cx).page().map(|p| p.split_mode))
                });
                assert_eq!(split, Some(true), "git: not in split mode");
            }
            "chat" => assert!(drawn(&mut cx, "chat-session")),
            // `todos-banner-progress` and one completed item.
            "todos" => {
                for sel in [
                    "todos-banner-progress",
                    "todos-banner-item-completed",
                    "todos-banner-item-in_progress",
                    "todos-banner-item-pending",
                ] {
                    assert!(drawn(&mut cx, sel), "todos: no `{sel}`");
                }
            }
            // The collapsed row reads "Message from payments-7c: Fine by
            // me…", and its tooltip resolved the stubbed sender.
            "peer-message" => {
                let view = cx
                    .read(|cx| shell.read(cx).chat_view(site_scenes::PEER_SESSION))
                    .expect("the transcript");
                let (preview, open, tip) = view.read_with(&cx, |v, _| {
                    let peer = v
                        .transcript()
                        .rows
                        .iter()
                        .find_map(|r| match r {
                            Row::User(u) if u.uuid == site_scenes::PEER_UUID => u.peer.clone(),
                            _ => None,
                        })
                        .expect("the peer row");
                    (
                        peer.preview,
                        peer.open,
                        v.peer_tooltip_content(site_scenes::PEER_UUID),
                    )
                });
                assert!(
                    preview.starts_with("Message from payments-7c: Fine by me"),
                    "{preview}"
                );
                assert!(!open, "the reply lands collapsed");
                let tip = tip.expect("the tooltip's content");
                assert_eq!(tip.sender, "payments-7c");
                assert_eq!(tip.project.as_deref(), Some("payments"));
                assert_eq!(tip.session_short.as_deref(), Some("7c41e2a9"));
                assert!(
                    tip.status.contains("Running in this Claudius"),
                    "{}",
                    tip.status
                );
            }
            // The ask is the transcript's last item, under the model's line
            // (MessageList's last row), not a card docked under a scroller
            // it squeezes (T07b2b); the waiting turn shows no working row.
            // The transcript sits at the bottom, as the live app's, under
            // the status line and no session header, as React's shot
            // (T07b2b1): the whole card, its tool strip included, is inside
            // it, and it follows its tail, so no jump pill ("Answer
            // question") and no sticky prompt shows.
            "ask-user-question" => {
                let transcript = cx.debug_bounds("transcript").expect("the transcript");
                let ask = cx
                    .debug_bounds("ask-user-question-inline")
                    .expect("the inline ask");
                assert!(
                    transcript.size.height > px(400.),
                    "ask-user-question: the transcript is squeezed to {transcript:?}"
                );
                assert!(
                    ask.top() < transcript.bottom() && ask.bottom() <= transcript.bottom(),
                    "ask-user-question: the ask {ask:?} isn't in the transcript {transcript:?}"
                );
                // The card's first row is its tool strip
                // ("AskUserQuestion · Waiting for your answer").
                let card = cx.debug_bounds("ask-user-question").expect("the card");
                assert!(
                    card.top() >= transcript.top() && card.bottom() <= transcript.bottom(),
                    "ask-user-question: the card {card:?} isn't all inside {transcript:?}"
                );
                for sel in ["jump-to-latest", "sticky-prompt", "session-header"] {
                    assert!(!drawn(&mut cx, sel), "ask-user-question: `{sel}` is drawn");
                }
                assert!(
                    drawn(&mut cx, "status-line"),
                    "ask-user-question: no status line"
                );
                let view = cx
                    .read(|cx| shell.read(cx).chat_view(site_scenes::SESSION_98))
                    .expect("the transcript view");
                let list = view.read_with(&cx, |v, _| v.list_state().clone());
                assert!(
                    list.is_following_tail() && list.is_scrolled_to_end() == Some(true),
                    "ask-user-question: not at the bottom"
                );
                let (rows, items) = view.read_with(&cx, |v, _| {
                    (v.transcript().rows.clone(), v.list_state().item_count())
                });
                assert_eq!(
                    items,
                    rows.len() + 1,
                    "ask-user-question: no item after the rows"
                );
                assert!(
                    !rows.iter().any(|r| matches!(r, Row::Working { .. })),
                    "ask-user-question: a working row over the waiting turn"
                );
            }
            // The card open on its rolling status; the rail's row for its
            // task on the shots' clock, as long as its progress reads.
            "workflow" => {
                assert!(drawn(&mut cx, "workflow-body"), "workflow: card closed");
                let row = cx.read(|cx| {
                    let rail = shell.read(cx).rail_view()?;
                    let tasks = rail.read(cx).model()?.tasks.clone()?;
                    let t = tasks.body.into_iter().find(|t| t.task_id == "ws9wwsm3s")?;
                    Some((t.status.text.clone(), t.elapsed))
                });
                assert_eq!(row, Some(("running".into(), Some("3m 41s".into()))));
            }
            // The wand tile in the workspace rail, under the workspace and
            // over "New workspace", its drawer closed; beside it the
            // request's tool rows (the Write running) and the working row.
            "customize-drawer-closed" => {
                let bounds = |cx: &mut VisualTestContext, sel: &'static str| {
                    cx.debug_bounds(sel)
                        .unwrap_or_else(|| panic!("{name}: no `{sel}`"))
                };
                let rail = bounds(&mut cx, "workspace-rail");
                let tile = bounds(&mut cx, "customizations-drawer-button");
                let new = bounds(&mut cx, "new-workspace");
                assert!(rail.contains(&tile.center()), "{tile:?} not in {rail:?}");
                assert!(tile.bottom() <= new.top(), "{tile:?} not over {new:?}");
                assert!(
                    !drawn(&mut cx, "customizations-drawer"),
                    "{name}: drawer open"
                );
                for sel in [
                    "tool-call:Glob",
                    "tool-call:Read",
                    "tool-call:Write",
                    "tool-call-running",
                    "working-row",
                ] {
                    assert!(drawn(&mut cx, sel), "{name}: no `{sel}`");
                }
                // The Write's timer on the pinned clock, not the wall's.
                let view = cx
                    .read(|cx| shell.read(cx).chat_view(site_scenes::PIPELINE_SESSION))
                    .expect("the transcript");
                let at = site_scenes::pipeline_write_at();
                let label = view.read_with(&cx, |v, _| v.elapsed_label(Some(at)));
                assert_eq!(label.as_deref(), Some("3s"));
                // T07b3e: no status line or session header (the spec's
                // overlay covered them), so the plan's row (its header and
                // first line) is inside the transcript, under no sticky
                // copy of the request.
                for sel in ["status-line", "session-header"] {
                    assert!(!drawn(&mut cx, sel), "{name}: `{sel}` is drawn");
                }
                let transcript = bounds(&mut cx, "transcript");
                let (plan_ix, list) = view.read_with(&cx, |v, _| {
                    let ix = v
                        .transcript()
                        .rows
                        .iter()
                        .position(|r| matches!(r, Row::Assistant(_)))
                        .expect("the plan's row");
                    (ix, v.list_state().clone())
                });
                let plan = list
                    .bounds_for_item(plan_ix)
                    .unwrap_or_else(|| panic!("{name}: the plan's row is scrolled off"));
                let first_line = plan.top() + px(60.);
                assert!(
                    plan.top() >= transcript.top() && first_line <= transcript.bottom(),
                    "{name}: the plan {plan:?} isn't inside {transcript:?}"
                );
                if let Some(sticky) = cx.debug_bounds("sticky-prompt") {
                    assert!(
                        plan.top() >= sticky.bottom(),
                        "{name}: the request {sticky:?} covers the plan {plan:?}"
                    );
                }
            }
            // Zen: only the tabs, the toggle (relabelled) and the chat.
            "focus-mode" => {
                assert_eq!(
                    cx.read(|cx| shell.read(cx).state().focus()),
                    FocusLevel::Zen
                );
                assert!(drawn(&mut cx, "focus-toggle-label"));
                assert!(!drawn(&mut cx, "session-header"));
                for id in ["workspace-rail", "nav-rail", "verbose-selector"] {
                    assert!(!probed(&mut cx, id), "focus-mode: `{id}` is drawn in zen");
                }
            }
            _ => {}
        }
    }
}
