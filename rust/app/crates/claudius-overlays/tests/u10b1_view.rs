//! The context, skills and diff overlays on screen (U10b1), over the
//! fixtures: each state (loading, error, data / empty / not a repo), the
//! skills toggle's POST, the diff's file pick, and Escape and the
//! backdrop closing. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_git::changes::DiffMode;
use claudius_git::data::GitData;
use claudius_git::fixture::FixtureGitData;
use claudius_git::types::GitStatusPayload;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::data::OverlayData;
use claudius_overlays::diff::{Body, Pane};
use claudius_overlays::fixture::{ContextReply, FixtureOverlayData, demo_context};
use claudius_overlays::skills::SkillsModel;
use claudius_overlays::{ContextOverlayView, DiffOverlayView, OverlayEvent, SkillsOverlayView};
use gpui::{
    Entity, Modifiers, Render, TestAppContext, TestDispatcher, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(sel(s)).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx
        .debug_bounds(sel(s))
        .unwrap_or_else(|| panic!("{s} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Opens `make`'s view as the window's root, focused, with its closes
/// counted.
fn open<V: Render + gpui::EventEmitter<OverlayEvent>>(
    app: &mut TestAppContext,
    width: f32,
    make: impl FnOnce(&mut gpui::Context<V>) -> V + 'static,
    focus: impl Fn(&V, &gpui::App) -> gpui::FocusHandle + 'static,
) -> (Entity<V>, Rc<Cell<u32>>, &mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    let (view, cx) = app.add_window_view(move |window, cx| {
        let v = make(cx);
        let f = focus(&v, cx);
        window.focus(&f, cx);
        v
    });
    cx.simulate_resize(size(px(width), px(900.)));
    let closed = Rc::new(Cell::new(0));
    let c = closed.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &OverlayEvent, _| match e {
            OverlayEvent::Close => c.set(c.get() + 1),
        })
        .detach()
    });
    settle(cx);
    (view, closed, cx)
}

fn context<'a>(
    app: &'a mut TestAppContext,
    sid: Option<&str>,
    reply: ContextReply,
) -> (
    Entity<ContextOverlayView>,
    Rc<Cell<u32>>,
    &'a mut VisualTestContext,
) {
    let data: Arc<dyn OverlayData> = Arc::new(FixtureOverlayData::new(reply));
    let sid = sid.map(str::to_owned);
    open(
        app,
        1200.,
        move |cx| ContextOverlayView::new(sid, Some(data), ThemeName::Dark, cx),
        |v, cx| v.focus(cx),
    )
}

#[test]
fn context_loads_then_draws_every_section() {
    let mut app = app();
    let (view, closed, cx) = context(&mut app, Some("s1"), ContextReply::Json(demo_context()));
    assert!(!cx.read(|cx| view.read(cx).model().loading));
    assert!(!shown(cx, "context-overlay-loading"));
    for s in [
        "context-overlay",
        "context-header",
        "context-raw-cap",
        "context-bar",
        "context-bar-free",
        "context-categories",
        "context-category-row-messages",
        "context-category-row-free_space",
        "context-memory",
        "context-mcp-tools",
        "mcp-instructions-list",
        "agent-cost-list",
        "skill-cost-list",
        "skill-unused-badge",
        "context-deferred",
    ] {
        assert!(shown(cx, s), "{s}");
    }
    // Not exceeded at 34%.
    assert!(!shown(cx, "context-overlay-exceeded"));
    // The bar's widest segment leads, sized by its share.
    let track = cx.debug_bounds("context-bar-track").unwrap();
    let seg = cx.debug_bounds("context-bar-segment-messages").unwrap();
    assert_eq!(seg.origin.x, track.origin.x);
    let want = f32::from(track.size.width) * 41_900. / 200_000.;
    assert!((f32::from(seg.size.width) - want).abs() < 1., "{seg:?}");
    // Two columns of categories at this width.
    let a = cx
        .debug_bounds("context-category-row-system_prompt")
        .unwrap();
    let b = cx
        .debug_bounds("context-category-row-system_tools")
        .unwrap();
    assert_eq!(a.origin.y, b.origin.y);
    // Escape closes.
    cx.simulate_keystrokes("escape");
    assert_eq!(closed.get(), 1);
}

#[test]
fn context_without_a_session_stays_loading() {
    let mut app = app();
    let (view, _, cx) = context(&mut app, None, ContextReply::Json(demo_context()));
    assert!(cx.read(|cx| view.read(cx).model().loading));
    assert!(shown(cx, "context-overlay-loading"));
    assert!(!shown(cx, "context-overlay-data"));
}

#[test]
fn context_pending_then_error() {
    let mut app = app();
    let (_, _, cx) = context(&mut app, Some("s1"), ContextReply::Pending);
    assert!(shown(cx, "context-overlay-loading"));
    let mut app2 = self::app();
    let (view, _, cx) = context(
        &mut app2,
        Some("s1"),
        ContextReply::Error("HTTP 404".into()),
    );
    assert!(shown(cx, "context-overlay-error"));
    assert!(!shown(cx, "context-overlay-loading"));
    assert_eq!(
        cx.read(|cx| view.read(cx).model().error.clone()).as_deref(),
        Some("HTTP 404")
    );
}

#[test]
fn context_over_the_window_warns() {
    let mut app = app();
    let mut v = demo_context();
    v["percentage"] = json!(112.4);
    v["totalTokens"] = json!(224_800);
    if let Some(cats) = v["categories"].as_array_mut() {
        for c in cats {
            if c["id"] == "free_space" {
                c["tokens"] = json!(0);
            }
        }
    }
    let (_, closed, cx) = context(&mut app, Some("s1"), ContextReply::Json(v));
    assert!(shown(cx, "context-overlay-exceeded"));
    assert!(!shown(cx, "context-bar-free"));
    // A click on the backdrop closes; one on the panel doesn't.
    click(cx, "context-overlay");
    assert_eq!(closed.get(), 0);
    cx.simulate_click(point(px(5.), px(890.)), Modifiers::none());
    assert_eq!(closed.get(), 1);
}

/// `sdk-update-0.3.304-context-usage.spec.ts`'s `CONTEXT_RESPONSE` (:27-66).
fn spec_context() -> serde_json::Value {
    json!({
        "categories": [
            { "id": "system_prompt", "name": "System prompt", "tokens": 4000, "color": "claude" },
            { "id": "mcp_instructions", "name": "MCP instructions", "tokens": 1500, "color": "permission" },
            { "id": "messages", "name": "Messages", "tokens": 2000, "color": "text" },
            { "id": "free_space", "name": "Free space", "tokens": 192_500, "color": "inactive", "kind": "free" },
        ],
        "totalTokens": 7500,
        "maxTokens": 200_000,
        "rawMaxTokens": 200_000,
        "percentage": 4,
        "gridRows": [],
        "model": "claude-sonnet-4-6",
        "memoryFiles": [],
        "mcpTools": [],
        "mcpInstructions": [
            { "serverName": "github", "tokens": 300 },
            { "serverName": "linear", "tokens": 1200 },
        ],
        "agents": [
            { "agentType": "code-reviewer", "source": "plugin", "pluginId": "viz-tools@acme-marketplace", "path": "/home/u/agents/code-reviewer.md", "tokens": 400 },
            { "agentType": "docs-writer", "source": "projectSettings", "tokens": 150 },
        ],
        "skills": {
            "totalSkills": 2,
            "includedSkills": 2,
            "tokens": 700,
            "skillFrontmatter": [
                {
                    "name": "dataviz",
                    "source": "plugin",
                    "tokens": 500,
                    "pluginName": "viz-tools",
                    "pluginId": "viz-tools@acme-marketplace",
                    "path": "/home/u/.claude/plugins/viz-tools/skills/dataviz/SKILL.md",
                },
                { "name": "loop", "source": "userSettings", "tokens": 200 },
            ],
        },
    })
}

/// The 0.3.304 spec's older-CLI case (:182-201): no `mcpInstructions`, no
/// `agents`, and categories with only `{ name, tokens, color }`. No
/// MCP-instruction or agent row, and the four category rows, keyed on
/// the name. The spec's own reply first, so the absent rows are rows this
/// overlay draws for a newer CLI.
#[test]
fn context_from_an_older_cli_draws_no_mcp_instruction_or_agent_rows() {
    let mut app = app();
    let (_, _, cx) = context(&mut app, Some("s1"), ContextReply::Json(spec_context()));
    for s in [
        "mcp-instructions-list",
        "mcp-instructions-row",
        "agent-cost-list",
        "agent-cost-row-code-reviewer",
        "agent-cost-row-docs-writer",
        "context-category-row-mcp_instructions",
    ] {
        assert!(shown(cx, s), "{s}");
    }

    let mut older = spec_context();
    let o = older.as_object_mut().unwrap();
    o.remove("mcpInstructions");
    o.remove("agents");
    for c in o["categories"].as_array_mut().unwrap() {
        let c = c.as_object_mut().unwrap();
        c.retain(|k, _| matches!(k.as_str(), "name" | "tokens" | "color"));
    }
    let mut app = self::app();
    let (view, _, cx) = context(&mut app, Some("s1"), ContextReply::Json(older));
    assert!(shown(cx, "context-overlay-data"));
    for s in [
        "mcp-instructions-list",
        "mcp-instructions-row",
        "agent-cost-list",
        "agent-cost-row-code-reviewer",
        "agent-cost-row-docs-writer",
    ] {
        assert!(!shown(cx, s), "{s}");
    }
    let names: Vec<String> = cx.read(|cx| {
        let m = view.read(cx).model();
        let d = m.data.as_ref().unwrap();
        d.categories.iter().map(|c| c.name.clone()).collect()
    });
    assert_eq!(
        names,
        [
            "System prompt",
            "MCP instructions",
            "Messages",
            "Free space"
        ]
    );
    let list = cx.debug_bounds("context-categories").unwrap();
    for name in &names {
        let row = cx
            .debug_bounds(sel(&format!("context-category-row-{name}")))
            .unwrap_or_else(|| panic!("{name}'s row isn't drawn"));
        assert!(list.contains(&row.origin), "{name}: {row:?} {list:?}");
    }
    for id in [
        "system_prompt",
        "mcp_instructions",
        "messages",
        "free_space",
    ] {
        assert!(!shown(cx, &format!("context-category-row-{id}")), "{id}");
    }
}

fn skills<'a>(
    app: &'a mut TestAppContext,
    data: Arc<FixtureOverlayData>,
    cwd: Option<&str>,
    width: f32,
) -> (
    Entity<SkillsOverlayView>,
    Rc<Cell<u32>>,
    &'a mut VisualTestContext,
) {
    let model = SkillsModel::new(
        vec!["reviewer".into()],
        vec!["pdf".into(), "release".into(), "lint".into()],
        vec![],
        cwd.map(str::to_owned),
    );
    let d: Arc<dyn OverlayData> = data;
    open(
        app,
        width,
        move |cx| SkillsOverlayView::new(model, Some("s1".into()), Some(d), ThemeName::Dark, cx),
        |v, cx| v.focus(cx),
    )
}

#[test]
fn skills_list_three_columns_and_toggle() {
    let mut app = app();
    let data = Arc::new(FixtureOverlayData::demo());
    let (view, closed, cx) = skills(&mut app, data.clone(), Some("/repo"), 1200.);
    let m = cx.read(|cx| view.read(cx).model().clone());
    assert_eq!(m.frontmatter.as_ref().map(Vec::len), Some(3));
    assert!(m.rows()[0].off, "the fixture's pdf is off");
    let a = cx.debug_bounds("skills-overlay-skills").unwrap();
    let b = cx.debug_bounds("skills-overlay-agents").unwrap();
    let c = cx.debug_bounds("skills-overlay-commands").unwrap();
    assert_eq!(a.origin.y, b.origin.y);
    assert!(a.origin.x < b.origin.x && b.origin.x < c.origin.x);
    for s in [
        "skills-overlay-skill-row-pdf",
        "skills-overlay-skill-row-release",
        "skills-overlay-skill-list",
    ] {
        assert!(shown(cx, s), "{s}");
    }
    click(cx, "skills-overlay-toggle-pdf");
    assert_eq!(data.posts(), [("/repo".into(), "pdf".into(), "on".into())]);
    assert!(!cx.read(|cx| view.read(cx).model().rows()[0].off));
    assert!(!cx.read(|cx| view.read(cx).model().toggle_pending));
    click(cx, "skills-overlay-toggle-lint");
    assert_eq!(
        data.posts()[1],
        ("/repo".into(), "lint".into(), "off".into())
    );
    assert!(cx.read(|cx| view.read(cx).model().rows()[2].off));
    // One that isn't saved stays put and says why, until the next one is.
    data.refuse_toggle("Not saved: no");
    click(cx, "skills-overlay-toggle-lint");
    assert!(cx.read(|cx| view.read(cx).model().rows()[2].off));
    assert!(shown(cx, "skills-overlay-toggle-error"));
    click(cx, "skills-overlay-toggle-lint");
    assert!(!cx.read(|cx| view.read(cx).model().rows()[2].off));
    assert!(!shown(cx, "skills-overlay-toggle-error"));
    cx.simulate_keystrokes("escape");
    assert_eq!(closed.get(), 1);
}

#[test]
fn skills_without_a_cwd_cant_toggle_and_stack_narrow() {
    let mut app = app();
    let data = Arc::new(FixtureOverlayData::demo());
    let (view, _, cx) = skills(&mut app, data.clone(), None, 700.);
    click(cx, "skills-overlay-toggle-pdf");
    assert!(data.posts().is_empty());
    // No overrides fetched without a cwd.
    assert!(cx.read(|cx| view.read(cx).model().overrides.is_empty()));
    let a = cx.debug_bounds("skills-overlay-skills").unwrap();
    let b = cx.debug_bounds("skills-overlay-agents").unwrap();
    assert!(b.origin.y > a.origin.y, "one column under md");
}

fn diff<'a>(
    app: &'a mut TestAppContext,
    git: FixtureGitData,
    ws: Option<&str>,
) -> (
    Entity<DiffOverlayView>,
    Rc<Cell<u32>>,
    &'a mut VisualTestContext,
) {
    let g: Arc<dyn GitData> = Arc::new(git);
    let ws = ws.map(str::to_owned);
    open(
        app,
        1200.,
        move |cx| DiffOverlayView::new(ws, "0:0", Some(g), ThemeName::Dark, cx),
        |v, cx| v.focus(cx),
    )
}

#[test]
fn diff_lists_files_and_opens_the_first() {
    let mut app = app();
    let git = FixtureGitData::demo();
    git.put_diff(
        "lib/server/git.ts",
        DiffMode::Staged,
        "diff --git a/x b/x\n@@ -1,2 +1,2 @@\n ctx\n-old\n+new\n",
    );
    let (view, closed, cx) = diff(&mut app, git.clone(), Some("w"));
    assert_eq!(cx.read(|cx| view.read(cx).model().body()), Body::Files);
    assert!(shown(cx, "diff-overlay-file-list"));
    assert!(shown(cx, "diff-overlay-file-lib/server/git.ts"));
    assert!(shown(cx, "diff-rows"));
    assert!(shown(cx, "diff-row-3"));
    // A rename's row and another pick.
    click(cx, "diff-overlay-file-lib/client/git-poll.ts");
    let sel = cx
        .read(|cx| view.read(cx).model().selected.clone())
        .unwrap();
    assert_eq!(
        (sel.path.as_str(), sel.mode),
        ("lib/client/git-poll.ts", DiffMode::Untracked)
    );
    assert!(matches!(
        cx.read(|cx| view.read(cx).model().pane()),
        Pane::Viewer { .. }
    ));
    // A refresh re-fetches the list and the open diff, keeping the pick.
    git.clear_calls();
    view.update(cx, |v, cx| v.set_refresh_token("1:0", cx));
    settle(cx);
    let methods: Vec<&str> = git.calls().iter().map(|c| c.method()).collect();
    assert_eq!(methods, ["status", "diff"]);
    let sel = cx
        .read(|cx| view.read(cx).model().selected.clone())
        .unwrap();
    assert_eq!(sel.path, "lib/client/git-poll.ts");
    cx.simulate_keystrokes("escape");
    assert_eq!(closed.get(), 1);
}

/// GF116: a long diff draws 2,000 rows and the footer; another file
/// starts over.
#[test]
fn a_long_diff_is_paged() {
    let mut app = app();
    let git = FixtureGitData::demo();
    let (first, second) = ("lib/server/git.ts", "lib/client/git-poll.ts");
    let long = format!("@@ -0,0 +1,4999 @@\n{}", "+x\n".repeat(4999));
    git.put_diff(first, DiffMode::Staged, &long);
    git.put_diff(second, DiffMode::Untracked, &long);
    let (_view, _, cx) = diff(&mut app, git, Some("w"));
    let footer = |cx: &mut VisualTestContext| {
        settle(cx);
        ["diff-show-more", "diff-show-all"].map(|b| shown(cx, b))
    };
    assert!(shown(cx, "diff-rows"));
    assert_eq!(footer(cx), [true, true]);
    // 4,000 rows: the last 1,000 need no "Show more".
    click(cx, "diff-show-more");
    assert_eq!(footer(cx), [false, true]);
    click(cx, "diff-show-all");
    assert_eq!(footer(cx), [false, false]);
    for file in [second, first] {
        let row: &'static str = Box::leak(format!("diff-overlay-file-{file}").into_boxed_str());
        click(cx, row);
        assert_eq!(footer(cx), [true, true]);
    }
}

#[test]
fn diff_states() {
    let mut app = app();
    let (_, _, cx) = diff(&mut app, FixtureGitData::demo(), None);
    assert!(shown(cx, "diff-overlay-unavailable"));

    let mut app = self::app();
    let git = FixtureGitData::demo();
    git.fail("status", "not a git repository");
    let (_, _, cx) = diff(&mut app, git, Some("w"));
    assert!(shown(cx, "diff-overlay-error"));

    let mut app = self::app();
    let git = FixtureGitData::demo();
    git.set_status(GitStatusPayload::default());
    let (_, _, cx) = diff(&mut app, git, Some("w"));
    assert!(shown(cx, "diff-overlay-not-repo"));

    let mut app = self::app();
    let git = FixtureGitData::demo();
    git.set_status(GitStatusPayload {
        is_repo: true,
        ..Default::default()
    });
    let (_, _, cx) = diff(&mut app, git, Some("w"));
    assert!(shown(cx, "diff-overlay-empty"));

    let mut app = self::app();
    let git = FixtureGitData::demo();
    git.fail("diff", "HTTP 500");
    let (_, _, cx) = diff(&mut app, git, Some("w"));
    assert!(shown(cx, "diff-overlay-diff-error"));
}
