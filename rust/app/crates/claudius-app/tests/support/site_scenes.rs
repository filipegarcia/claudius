//! The marketing gallery's shots (T07b1): `site/index.html`'s
//! `screenshots/<name>.png`, taken from the native shell the way
//! `tests/e2e/site-screenshots.spec.ts` takes them from the React app, over
//! the bundled fixtures instead of this repo's live data. Shared by
//! `examples/site_shots.rs` (the PNGs, through Metal) and
//! `tests/site_shots.rs` (the same scenes headless), each
//! `#[path]`-including this file.
//!
//! A scene is one row of [`scenes`]: the PNG's name, the URL the spec opens,
//! the `localStorage` it seeds, the data it stubs and what it clicks before
//! its snap. The shell under every scene is `main.rs`'s over the bundled
//! fixture ([`fixtures`], [`install`]), with fixed clocks where the fixtures
//! have them. T07b2 (the chat shots) and T07b3 (the Customize shots) add
//! rows; a row the native app has no page for yet sets [`Scene::missing`].

// Each includer reads a different part (the test never draws a PNG, the
// example never resolves a route on its own).
#![allow(dead_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use claudius_agents_page::types::AgentScope;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::shell::Shell;
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_community::CommunityData;
use claudius_community::fixture::{FixtureCommunityData, msg, room};
use claudius_composer::ComposerTarget;
use claudius_composer::fixture::FixtureComposer;
use claudius_cost::fixture::{Answer, FixtureCostData};
use claudius_cost::types::CostReport;
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::fixture::{FixtureGitData, VIEWER};
use claudius_notifications::fixture::{DEMO_NOW, FixtureNotificationsData};
use claudius_status::StatusTarget;
use claudius_workspace_page::fixture::FixtureWorkspacePageData;
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use gpui_kit::Context;
use serde_json::{Value, json};

/// The bundled fixture's active workspace, `claudius` (the spec's
/// `activateClaudiusWorkspace`).
pub const W1: &str = "wks_3f2a9c81d0e4";

/// That workspace's root, where the Settings data reads.
pub const W1_ROOT: &str = "/Users/demo/src/claudius";

/// The spec's viewport and scale: the `screenshots` project's
/// `devices["Desktop Chrome"]` (playwright.config.ts), 1280 x 720 CSS px at
/// `deviceScaleFactor: 1`, so 1280 x 720 pixels.
pub const VIEWPORT: (u32, u32) = (1280, 720);

/// What the example takes on its command line.
pub const USAGE: &str = "usage: site_shots <out-dir> [scene]";

/// A step on the shell: a stub over its data, or a click once the page is
/// up.
pub type Step = fn(&mut Shell, &mut Context<Shell>);

/// One shot of the gallery.
pub struct Scene {
    /// The PNG's name in `site/index.html` (`screenshots/<name>.png`).
    pub name: &'static str,
    /// The URL the spec opens (`page.goto`). A bare page path like `/git`
    /// goes under the active workspace, as in the app (R2).
    pub route: &'static str,
    /// The `localStorage` the spec seeds (`addInitScript`).
    pub store: &'static [(&'static str, &'static str)],
    /// The responses the spec stubs (`page.route`), over the fixture's.
    pub data: Step,
    /// What the spec does on the page before its snap (`click`).
    pub act: Step,
    /// The `debug_selector` the shot must draw: the page's root, or what
    /// [`Scene::act`] opens.
    pub shows: &'static str,
    /// The native app has no such page yet: why, and the TODO item that
    /// adds it. The example skips the shot and says so.
    pub missing: Option<&'static str>,
}

fn nothing(_: &mut Shell, _: &mut Context<Shell>) {}

/// A page the spec only opens.
fn page(name: &'static str, route: &'static str, shows: &'static str) -> Scene {
    Scene {
        name,
        route,
        store: &[],
        data: nothing,
        act: nothing,
        shows,
        missing: None,
    }
}

/// Every shot, in the spec's order ("site screenshots — static routes",
/// then "— community").
pub fn scenes() -> Vec<Scene> {
    vec![
        page("sessions", "/sessions", "sessions-list"),
        // "Open the first agent so the right pane shows its frontmatter
        // and body": `code-reviewer`.
        Scene {
            act: open_code_reviewer,
            ..page("agents", "/agents", "agent-editor")
        },
        page("skills", "/skills", "skills-screen"),
        page("mcp", "/mcp", "mcp-screen"),
        page("plugins", "/plugins", "plugins-screen"),
        // `/api/cost` answers the spec's `buildCostFixture()`.
        Scene {
            data: stub_cost,
            ..page("cost", "/cost", "cost-screen")
        },
        // Split mode pinned, and a changed file open so the right pane
        // shows a real diff. The spec prefers `site/index.html` (this
        // repo's churn); the demo repo's change with both sides is the
        // diff viewer.
        Scene {
            store: &[(claudius_git::view::SPLIT_MODE_KEY, "1")],
            act: open_changed_file,
            ..page("git", "/git", "git-file-editor")
        },
        // README.md open in the right pane.
        Scene {
            act: open_readme,
            ..page("files", "/files", "files-file-bar")
        },
        page("workspace", "/workspace", "workspace-page"),
        // The chat server's rooms and replay stubbed, a nick set, the bell
        // on and consent given; the spec waits for the first message.
        Scene {
            store: &[
                ("claudius.community.nick", "ada-lovelace"),
                ("claudius.community.notifications.enabled", "1"),
                ("claudius.community.consent", "yes"),
            ],
            data: stub_community,
            ..page("community", "/community", "community-message-m1")
        },
    ]
}

// ---- the shell, as main.rs builds it over the bundled fixture -------------

/// What the shell is made over, then what [`install`] gives it once its
/// window is open (`main.rs` with `CLAUDIUS_APP_FIXTURE=builtin`: the
/// bundled shell, sessions and transcripts, the notifications center's demo
/// inbox with the sessions' unread rows; the sessions on the demo inbox's
/// clock).
pub struct Fixtures {
    pub data: Arc<dyn ShellData>,
    pub transcripts: Arc<dyn TranscriptSource>,
    pub sessions: Arc<dyn SessionsData>,
    /// The scene's `localStorage`.
    pub store: LocalStore,
    pub pages: Pages,
}

/// The page data [`install`] hands the shell.
pub struct Pages {
    status: Arc<dyn StatusTarget>,
    composer: Arc<dyn ComposerTarget>,
    notifications: FixtureNotificationsData,
    workspaces: FixtureWorkspacesData,
}

/// The shell's sources for `scene`.
pub fn fixtures(scene: &Scene) -> Fixtures {
    let fixture = FixtureShellData::builtin();
    let sessions = FixtureSessionsData::builtin().rebased(DEMO_NOW);
    let transcripts = FixtureTranscripts::builtin();
    let mut store = LocalStore::in_memory();
    for (key, value) in scene.store {
        store.set(key, value);
    }
    Fixtures {
        pages: Pages {
            status: FixtureShellStatus::new(fixture.clone()),
            composer: FixtureComposer::builtin(transcripts.clone(), None),
            notifications: sessions.demo_notifications(),
            workspaces: fixture.workspaces_data(),
        },
        data: Arc::new(fixture),
        transcripts,
        sessions: Arc::new(sessions),
        store,
    }
}

/// Every page's data, as `main.rs` sets it over the fixture, then the
/// scene's stubs over it.
pub fn install(shell: &mut Shell, scene: &Scene, pages: Pages, cx: &mut Context<Shell>) {
    shell.set_status_target(pages.status, cx);
    shell.set_composer_target(pages.composer, cx);
    shell.set_files_data(
        Arc::new(claudius_files::fixture::FixtureFilesData::builtin()),
        cx,
    );
    shell.set_git_data(Arc::new(FixtureGitData::demo()), cx);
    shell.set_mcp_data(Arc::new(claudius_mcp::fixture::FixtureMcpData::demo()), cx);
    shell.set_skills_data(
        Arc::new(claudius_skills::fixture::FixtureSkillsData::demo()),
        cx,
    );
    shell.set_cost_data(Arc::new(FixtureCostData::demo()), cx);
    shell.set_plugins_data(
        Arc::new(claudius_plugins::fixture::FixturePluginsData::demo()),
        cx,
    );
    let community: Arc<dyn CommunityData> = Arc::new(FixtureCommunityData::demo());
    shell.set_community_notifications_data(community.clone(), cx);
    shell.set_community_data(community, cx);
    shell.set_file_permissions(claudius_file_permissions::FixturePriming::demo(), cx);
    shell.set_notifications_data(Arc::new(pages.notifications), cx);
    shell.set_assets_data(
        Arc::new(claudius_assets::fixture::FixtureAssetsData::demo()),
        cx,
    );
    shell.set_release_notes_data(
        Arc::new(claudius_release_notes::fixture::FixtureReleaseNotesData::demo()),
        cx,
    );
    shell.set_workspace_page_data(
        Arc::new(FixtureWorkspacePageData::new(pages.workspaces.clone())),
        cx,
    );
    shell.set_doctor_data(
        Arc::new(claudius_doctor::fixture::FixtureDoctorData::demo()),
        cx,
    );
    shell.set_schedule_data(
        Arc::new(claudius_schedule::fixture::FixtureScheduleData::demo()),
        cx,
    );
    shell.set_workspaces_data(Arc::new(pages.workspaces), cx);
    shell.set_permissions_data(
        Arc::new(claudius_permissions::fixture::FixturePermissionsData::demo()),
        cx,
    );
    shell.set_keybindings_data(
        Arc::new(claudius_keybindings::fixture::FixtureKeybindingsData::demo()),
        cx,
    );
    shell.set_usage_data(
        Arc::new(claudius_usage::fixture::FixtureUsageData::demo()),
        cx,
    );
    shell.set_hooks_data(
        Arc::new(claudius_hooks::fixture::FixtureHooksData::demo()),
        cx,
    );
    shell.set_memory_data(
        Arc::new(claudius_memory::fixture::FixtureMemoryData::demo()),
        cx,
    );
    shell.set_agents_data(
        Arc::new(claudius_agents_page::fixture::FixtureAgentsData::demo()),
        cx,
    );
    shell.set_settings_data(
        Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
        W1_ROOT.into(),
        cx,
    );
    if let Some(sessions) = shell.sessions_screen().cloned() {
        sessions.update(cx, |s, cx| s.set_clock(DEMO_NOW, cx));
    }
    (scene.data)(shell, cx);
}

/// Opens `scene`'s URL as a link would.
pub fn open(shell: &mut Shell, scene: &Scene, cx: &mut Context<Shell>) {
    shell.open_url(scene.route, cx);
}

// ---- the spec's clicks -----------------------------------------------------

fn open_code_reviewer(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(screen) = shell.agents_screen() {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.select(AgentScope::Project, "code-reviewer");
                    Vec::new()
                },
                cx,
            )
        });
    }
}

fn open_changed_file(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(screen) = shell.git_screen().cloned() {
        screen.update(cx, |s, cx| {
            s.act(
                |p| p.select_change(Some(DiffSelection::new(VIEWER, DiffMode::Worktree))),
                cx,
            )
        });
    }
}

fn open_readme(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(screen) = shell.files_screen() {
        screen.update(cx, |s, cx| {
            s.act(cx, |p| match p.trees.first().map(|t| t.id) {
                Some(tree) => p.click_row(tree, "README.md"),
                None => Vec::new(),
            })
        });
    }
}

// ---- the spec's stubs ------------------------------------------------------

/// `/api/cost` answers [`site_cost_report`]; the rest of the Cost page's
/// requests answer as for a fresh project (the spec's temp HOME).
fn stub_cost(shell: &mut Shell, cx: &mut Context<Shell>) {
    let cost = FixtureCostData::empty();
    cost.set_cost(Answer::Ready(Ok(site_cost_report(
        claudius_cost::fixture::now_ms(),
    ))));
    shell.set_cost_data(Arc::new(cost), cx);
}

/// The spec's chat server: three rooms, and its six messages in `#general`,
/// minutes before now.
fn stub_community(shell: &mut Shell, cx: &mut Context<Shell>) {
    let now = claudius_community::page::now_ms();
    let min = 60_000.;
    let data = FixtureCommunityData::empty("https://chat.example.test");
    data.set_rooms(Ok(vec![
        room("general", "General", Some("Welcome \u{2014} say hi")),
        room("ideas", "Ideas", Some("Half-baked thoughts welcome")),
        room("showcase", "Showcase", Some("Show what you built")),
    ]));
    let mut welcome = msg(
        "m1",
        "general",
        "claudius",
        "Welcome to the Claudius community! Say hi, share what you're building, ask anything.",
        now - 42. * min,
    );
    welcome.is_admin = true;
    data.set_messages(vec![
        welcome,
        msg(
            "m2",
            "general",
            "tehlulz",
            "Just shipped a Linear MCP server hooked up via /mcp \u{2014} Claude is creating tickets straight from the chat. Anyone else doing this?",
            now - 28. * min,
        ),
        msg(
            "m3",
            "general",
            "marina-petrova",
            "Yes! I have a tiny `/triage-bug` skill that drops a ticket with reproduction steps + suspected root cause. Game changer for the on-call rotation.",
            now - 24. * min,
        ),
        msg(
            "m4",
            "general",
            "ada-lovelace",
            "Same \u{2014} paired it with a scheduled agent that runs every morning to summarize overnight Sentry alerts. Saves us the daily standup.",
            now - 11. * min,
        ),
        msg(
            "m5",
            "general",
            "kenji",
            "Anyone got a good prompt for code review? Mine drifts into nitpicks too easily.",
            now - 6. * min,
        ),
        msg(
            "m6",
            "general",
            "marina-petrova",
            "I have a /review-pr skill \u{2014} focuses on correctness, perf, and API contracts; explicitly de-prioritises style. Happy to share.",
            now - 2. * min,
        ),
    ]);
    let data: Arc<dyn CommunityData> = Arc::new(data);
    shell.set_community_notifications_data(data.clone(), cx);
    shell.set_community_data(data, cx);
}

const DAY: f64 = 86_400_000.;

/// `today.setHours(0, 0, 0, 0)`: the local midnight starting `now_ms`'s
/// day.
pub fn local_midnight(now_ms: f64) -> f64 {
    use chrono::{Local, TimeZone as _};
    Local
        .timestamp_millis_opt(now_ms as i64)
        .single()
        .and_then(|d| d.date_naive().and_hms_opt(0, 0, 0))
        .and_then(|m| Local.from_local_datetime(&m).earliest())
        .map_or(now_ms, |d| d.timestamp_millis() as f64)
}

/// `Number(x.toFixed(digits))`.
fn to_fixed(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}

/// `buildCostFixture()` (site-screenshots.spec.ts): the spec's hand-made,
/// deterministic 60-day report, its days ending on `now_ms`'s local day.
pub fn site_cost_report(now_ms: f64) -> CostReport {
    use chrono::{Datelike as _, Local, TimeZone as _};
    // `seed = (seed * 1664525 + 1013904223) | 0`; the product fits an f64
    // exactly, so the i64 product and its low 32 bits are JS's.
    let mut seed: i32 = 0x00c0_ffee;
    let mut rand = move || {
        seed = (i64::from(seed) * 1_664_525 + 1_013_904_223) as i32;
        f64::from((seed as u32) % 10_000) / 10_000.
    };
    let today = local_midnight(now_ms);
    let weekday = |ms: f64| {
        Local
            .timestamp_millis_opt(ms as i64)
            .single()
            .map_or(1, |d| d.weekday().num_days_from_sunday())
    };
    let mut by_day = Vec::new();
    let mut usds = Vec::new();
    for i in (0..60u32).rev() {
        let date = today - f64::from(i) * DAY;
        let dow = weekday(date);
        let age_boost = f64::from(60 - i) / 60.;
        let mut usd = 0.4 + age_boost * 4.2 + rand() * 1.6;
        if dow == 0 || dow == 6 {
            usd *= 0.35;
        }
        if [47, 38, 33, 22, 14, 6].contains(&i) {
            usd = 0.;
        }
        if i == 5 {
            usd = 9.85;
        }
        if i == 0 {
            usd = usd.max(5.4);
        }
        let input_tokens = (usd * 22_000. + rand() * 4000.).round();
        let output_tokens = (usd * 5_500. + rand() * 1500.).round();
        let usd = to_fixed(usd, 4);
        usds.push(usd);
        by_day.push(json!({
            "date": claudius_cost::format::day_key(&Local, date),
            "usd": usd,
            "inputTokens": input_tokens,
            "outputTokens": output_tokens,
        }));
    }
    let sum = |days: &[f64]| days.iter().fold(0., |s, d| s + d);
    let total_usd = sum(&usds);
    let today_usd = usds[usds.len() - 1];
    let week_usd = sum(&usds[usds.len() - 7..]);
    let month_usd = sum(&usds[usds.len() - 30..]);

    let models = ["claude-sonnet-4-6", "claude-opus-4-7", "claude-haiku-4-5"];
    let mut by_session: Vec<(f64, Value)> = (0..14u32)
        .map(|i| {
            let last_seen_age = (rand() * 35.).floor();
            let last_seen_ms = today - last_seen_age * DAY;
            let first_seen_ms = last_seen_ms - (rand() * 4. * 60. * 60. * 1000.).floor();
            let num_turns = 4. + (rand() * 26.).floor();
            let total = to_fixed(0.6 + rand() * 11.4, 3);
            let model = models[(rand() * models.len() as f64).floor() as usize];
            let row = json!({
                "sessionId": format!("{:08x}-feed-4f00-9a00-{:012x}", 0xa00 + i, 0xc000 + i),
                "firstSeenMs": first_seen_ms,
                "lastSeenMs": last_seen_ms,
                "numTurns": num_turns,
                "totalUsd": total,
                "model": model,
            });
            (last_seen_ms, row)
        })
        .collect();
    // `sort((a, b) => b.lastSeenMs - a.lastSeenMs)`, stable.
    by_session.sort_by(|a, b| b.0.total_cmp(&a.0));
    let by_session: Vec<Value> = by_session.into_iter().map(|(_, row)| row).collect();

    let model = |name: &str, share: f64, tokens: [f64; 4]| {
        json!({
            "model": name,
            "usd": to_fixed(total_usd * share, 3),
            "inputTokens": tokens[0],
            "outputTokens": tokens[1],
            "cacheReadTokens": tokens[2],
            "cacheWriteTokens": tokens[3],
        })
    };
    let by_model = vec![
        model(
            "claude-sonnet-4-6",
            0.62,
            [1_840_000., 412_000., 1_120_000., 88_000.],
        ),
        model(
            "claude-opus-4-7",
            0.31,
            [720_000., 184_000., 410_000., 36_000.],
        ),
        model(
            "claude-haiku-4-5",
            0.07,
            [360_000., 92_000., 180_000., 14_000.],
        ),
    ];
    serde_json::from_value(json!({
        "totalUsd": to_fixed(total_usd, 2),
        "todayUsd": to_fixed(today_usd, 2),
        "weekUsd": to_fixed(week_usd, 2),
        "monthUsd": to_fixed(month_usd, 2),
        "byDay": by_day,
        "bySession": by_session,
        "byModel": by_model,
        "note": "Project-local from on-disk session JSONLs.",
    }))
    .expect("the report is a CostReport")
}

// ---- the command line and the PNG -----------------------------------------

/// The example's arguments.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    /// Where the PNGs go, resolved against the working directory.
    pub out: PathBuf,
    /// Only the scenes whose name starts with this.
    pub only: Option<String>,
}

/// Whether `path` is in a `site/screenshots` directory: the React app's
/// gallery, which T07c switches over (macOS paths are case-insensitive).
fn in_site_screenshots(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    parts
        .windows(2)
        .any(|w| w[0].eq_ignore_ascii_case("site") && w[1].eq_ignore_ascii_case("screenshots"))
}

/// `<out-dir> [scene]`, with `cwd` the working directory. The out dir is
/// required, and is never under `site/screenshots`, either as written or
/// through a symlink.
pub fn parse_args(args: impl IntoIterator<Item = OsString>, cwd: &str) -> Result<Args, String> {
    let mut args = args.into_iter();
    let out = args
        .next()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| USAGE.to_owned())?;
    let out = out
        .into_string()
        .map_err(|o| format!("{}: the out dir isn't UTF-8", o.to_string_lossy()))?;
    let out = claudius_core::node_path::resolve(&[cwd, &out]);
    let real = std::fs::canonicalize(&out)
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned));
    if in_site_screenshots(&out) || real.as_deref().is_some_and(in_site_screenshots) {
        return Err(format!(
            "{out}: site_shots doesn't write into site/screenshots (the React app's shots, \
             until T07c switches the site); pass another out dir"
        ));
    }
    let only = args.next().map(|s| s.to_string_lossy().into_owned());
    Ok(Args {
        out: PathBuf::from(out),
        only,
    })
}

/// The shot at the spec's [`VIEWPORT`]: gpui's headless window draws at 2x,
/// so its image is scaled down to the spec's 1x.
pub fn to_viewport(image: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = VIEWPORT;
    if image.dimensions() == (w, h) {
        return image;
    }
    image::imageops::resize(&image, w, h, image::imageops::FilterType::CatmullRom)
}
