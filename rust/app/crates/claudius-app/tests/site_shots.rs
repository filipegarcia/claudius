//! The marketing gallery's page shots (T07b1): the scenes
//! `examples/site_shots.rs` draws (`support/site_scenes.rs`) are the PNGs
//! `site/index.html` shows, each opens the page the spec shoots and draws
//! it (headless, without a placeholder), the cost stub is the spec's
//! `buildCostFixture()`, the shots come out at the spec's viewport, and the
//! example needs an out dir that isn't `site/screenshots`.

#[path = "support/site_scenes.rs"]
mod site_scenes;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use claudius_app::route::{self, Route, WorkspacePage, Workspaces};

use site_scenes::{USAGE, W1, parse_args, scenes};

/// The page shots of `site/index.html`'s gallery (its `screenshots/*.png`
/// but the chat shots, T07b2, and the Customize ones, T07b3), copied
/// 2026-12-21.
const GALLERY_PAGES: [&str; 10] = [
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
];

#[test]
fn the_scenes_are_the_gallerys_page_shots() {
    let names: Vec<&str> = scenes().iter().map(|s| s.name).collect();
    let set: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(set.len(), names.len(), "a name twice: {names:?}");
    assert_eq!(set, GALLERY_PAGES.into_iter().collect::<BTreeSet<_>>());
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

/// Every scene drawn headless at the spec's viewport, as the example draws
/// it: what it must show is on screen with a size, and no placeholder card
/// (or, for a page the native app doesn't have yet, the placeholder). The
/// git scene's split mode comes from its seeded `localStorage`. macOS (the
/// CoreText text system).
#[cfg(target_os = "macos")]
#[test]
fn every_scene_draws_its_page() {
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
        cx.update(|_, cx| shell.update(cx, |s, cx| site_scenes::open(s, &scene, cx)));
        settle(&mut cx);
        cx.update(|_, cx| shell.update(cx, |s, cx| (scene.act)(s, cx)));
        settle(&mut cx);

        let name = scene.name;
        let placeholder = cx.debug_bounds("placeholder").is_some();
        if let Some(why) = scene.missing {
            assert!(
                placeholder,
                "{name}: marked missing ({why}) but the page is drawn: drop the mark"
            );
            continue;
        }
        assert!(!placeholder, "{name}: the placeholder card is drawn");
        let shows: &'static str = scene.shows;
        let at = cx
            .debug_bounds(shows)
            .unwrap_or_else(|| panic!("{name}: `{shows}` isn't drawn"));
        assert!(
            at.size.width > px(0.) && at.size.height > px(0.),
            "{name}: `{shows}` is {:?}",
            at.size
        );
        if name == "git" {
            let split = cx.read(|cx| {
                shell
                    .read(cx)
                    .git_screen()
                    .and_then(|s| s.read(cx).page().map(|p| p.split_mode))
            });
            assert_eq!(split, Some(true), "git: not in split mode");
        }
    }
}
