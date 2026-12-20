//! Unit, GPUI view, and accessibility tests for the "What's new" window
//! (`components/updater/WhatsNewWindow.tsx`, U14e1).

use claudius_release_notes::fixture::DEMO_CURRENT;
use claudius_release_notes::notes::{ReleaseNote, parse_release_notes};
use claudius_release_notes::whats_new::{
    LAST_SEEN_KEY, RECENT_LIMIT, WhatsNewState, WhatsNewStatus, current_tag,
    next_last_seen_version, read_last_seen_version, subtitle,
};
use serde_json::json;

fn sample_notes() -> Vec<ReleaseNote> {
    parse_release_notes(&json!({
        "version": 1,
        "head": null,
        "releases": [
            {
                "tag": "v0.3.327.0",
                "previous": "v0.3.326.0",
                "date": "2026-11-12T07:43:41Z",
                "commits": [
                    { "sha": "a1000001", "subject": "feat(chat): show the rename shortcut on hover" },
                    { "sha": "a1000002", "subject": "docs: internal note" }
                ]
            },
            {
                "tag": "v0.3.326.0",
                "previous": "v0.3.325.0",
                "date": "2026-11-11T07:43:41Z",
                "commits": [
                    { "sha": "a2000001", "subject": "chore: refresh analytics [skip ci]" }
                ]
            },
            {
                "tag": "v0.3.325.0",
                "previous": "v0.3.324.0",
                "date": "2026-11-10T07:43:41Z",
                "commits": [
                    { "sha": "a3000001", "subject": "fix(files): stop the tree flickering" }
                ]
            },
            {
                "tag": "v0.3.324.0",
                "previous": "v0.3.323.0",
                "date": "2026-11-09T07:43:41Z",
                "commits": [
                    { "sha": "a4000001", "subject": "feat(git): highlight staged files" }
                ]
            }
        ]
    }))
}

#[test]
fn last_seen_version_validation_and_monotonicity() {
    assert_eq!(LAST_SEEN_KEY, "claudius.whatsNew.lastSeen");
    assert_eq!(read_last_seen_version(None), None);
    assert_eq!(read_last_seen_version(Some("")), None);
    assert_eq!(read_last_seen_version(Some("dev")), None);
    assert_eq!(
        read_last_seen_version(Some("0.3.325.0")).as_deref(),
        Some("0.3.325.0")
    );
    assert_eq!(
        read_last_seen_version(Some("v0.3.325.0")).as_deref(),
        Some("v0.3.325.0")
    );

    // Advances forward, ignores garbage, never moves backwards.
    assert_eq!(next_last_seen_version(None, "0.3.325.0"), "0.3.325.0");
    assert_eq!(
        next_last_seen_version(Some("garbage"), "0.3.325.0"),
        "0.3.325.0"
    );
    assert_eq!(
        next_last_seen_version(Some("0.3.327.0"), "0.3.325.0"),
        "0.3.327.0"
    );
    assert_eq!(
        next_last_seen_version(Some("0.3.325.0"), "0.3.327.0"),
        "0.3.327.0"
    );
}

#[test]
fn current_tag_and_subtitle_handle_bare_and_prefixed() {
    assert_eq!(current_tag("0.3.327.0"), "v0.3.327.0");
    assert_eq!(current_tag("v0.3.327.0"), "v0.3.327.0");
    assert_eq!(subtitle("0.3.327.0"), "Claudius v0.3.327.0");
    assert_eq!(subtitle("v0.3.327.0"), "Claudius v0.3.327.0");
}

#[test]
fn for_update_filters_maintenance_and_formats_labels() {
    let notes = sample_notes();
    // Upgraded from 0.3.324.0 -> 0.3.327.0: misses 327 (shown), 326 (maint), 325 (shown).
    let state = WhatsNewState::for_update(&notes, "0.3.324.0", "0.3.327.0").unwrap();
    assert_eq!(state.status, WhatsNewStatus::Ready);
    assert_eq!(state.since.as_deref(), Some("0.3.324.0"));
    assert_eq!(
        state
            .releases
            .iter()
            .map(|r| r.tag.as_str())
            .collect::<Vec<_>>(),
        vec!["v0.3.327.0", "v0.3.325.0"]
    );
    assert_eq!(state.maintenance, 1);
    assert_eq!(state.total_releases(), 3);
    assert_eq!(
        state.since_label().as_deref(),
        Some("Updated from v0.3.324.0 \u{b7} 3 releases since")
    );
    assert_eq!(
        state.maintenance_note().as_deref(),
        Some("+1 maintenance release with internal changes only")
    );

    // Single release missed: no "· N releases since" suffix.
    let single = WhatsNewState::for_update(&notes, "v0.3.326.0", "0.3.327.0").unwrap();
    assert_eq!(single.releases.len(), 1);
    assert_eq!(single.maintenance, 0);
    assert_eq!(
        single.since_label().as_deref(),
        Some("Updated from v0.3.326.0")
    );
    assert_eq!(single.maintenance_note(), None);
}

#[test]
fn for_update_returns_none_when_only_maintenance_releases() {
    let notes = sample_notes();
    // 0.3.325.0 -> 0.3.326.0 only has maintenance release v0.3.326.0.
    assert_eq!(
        WhatsNewState::for_update(&notes, "0.3.325.0", "0.3.326.0"),
        None
    );
}

#[test]
fn finish_recent_caps_at_recent_limit_and_handles_unavailable() {
    // 12 user-facing releases -> capped at RECENT_LIMIT (8).
    let releases: Vec<_> = (1..=12)
        .map(|i| {
            json!({
                "tag": format!("v0.3.3{i:02}.0"),
                "previous": format!("v0.3.3{:02}.0", i - 1),
                "date": "2026-11-10T07:43:41Z",
                "commits": [{ "sha": format!("c{i:07}"), "subject": format!("feat: item {i}") }]
            })
        })
        .collect();
    let notes = parse_release_notes(&json!({ "version": 1, "head": null, "releases": releases }));

    let mut state = WhatsNewState::loading();
    state.finish_recent(Some(&notes), "0.3.312.0");
    assert_eq!(state.status, WhatsNewStatus::Ready);
    assert_eq!(state.releases.len(), RECENT_LIMIT);
    assert_eq!(state.releases[0].tag, "v0.3.312.0");
    assert_eq!(state.releases[RECENT_LIMIT - 1].tag, "v0.3.305.0");

    // Calling finish_recent again after leaving Loading is a no-op.
    state.finish_recent(None, "0.3.312.0");
    assert_eq!(state.status, WhatsNewStatus::Ready);
    assert_eq!(state.releases.len(), RECENT_LIMIT);

    // Loading -> None transitions to Unavailable.
    let mut failed = WhatsNewState::loading();
    failed.finish_recent(None, DEMO_CURRENT);
    assert_eq!(failed.status, WhatsNewStatus::Unavailable);
    assert!(failed.releases.is_empty());
}

#[cfg(target_os = "macos")]
mod view_tests {
    use std::sync::{Arc, Mutex};

    use claudius_a11y::{Role, probe};
    use claudius_gpui_theme::ThemeName;
    use claudius_release_notes::data::ReleaseNotesData;
    use claudius_release_notes::fixture::{Answer, DEMO_CURRENT, FixtureReleaseNotesData};
    use claudius_release_notes::notes::GITHUB_RELEASES_URL;
    use claudius_release_notes::page::format_release_date_at;
    use claudius_release_notes::whats_new::{WhatsNewState, WhatsNewStatus};
    use claudius_release_notes::whats_new_view::{WhatsNewEvent, WhatsNewView};
    use gpui::{
        AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
        WindowOptions, px, size,
    };
    use gpui_apple::AppleTextSystem;

    use super::sample_notes;

    /// The build the sample notes were cut for: their newest release.
    const SAMPLE_CURRENT: &str = "v0.3.327.0";

    fn utc(iso: &str) -> String {
        format_release_date_at(iso, 0)
    }

    fn app() -> TestAppContext {
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
            claudius_overlays::bind(cx);
        });
        cx
    }

    struct Ui {
        view: Entity<WhatsNewView>,
        events: Arc<Mutex<Vec<WhatsNewEvent>>>,
        cx: VisualTestContext,
    }

    fn mount(
        app: &mut TestAppContext,
        build: impl FnOnce(&mut gpui::Context<WhatsNewView>) -> WhatsNewView,
    ) -> Ui {
        probe::enable();
        let (handle, view) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                    cx.new(|cx| {
                        let mut v = build(cx);
                        v.set_date_format(utc);
                        v
                    })
                })
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, app);
        cx.simulate_resize(size(px(1280.), px(900.)));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        cx.update(|window, cx| {
            let focus = view.read(cx).focus();
            window.focus(&focus, cx);
            cx.subscribe(&view, move |_, ev: &WhatsNewEvent, _| {
                sink.lock().unwrap().push(ev.clone());
            })
            .detach();
        });
        let mut ui = Ui { view, events, cx };
        ui.settle();
        ui
    }

    impl Ui {
        fn settle(&mut self) {
            for _ in 0..3 {
                self.cx.run_until_parked();
                self.cx.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            self.cx.run_until_parked();
        }

        fn drawn(&mut self, selector: &str) -> bool {
            let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
            self.cx.debug_bounds(s).is_some()
        }

        fn click(&mut self, selector: &str) {
            let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
            let b = self
                .cx
                .debug_bounds(s)
                .unwrap_or_else(|| panic!("{selector} isn't on screen"));
            self.cx.simulate_click(b.center(), Modifiers::none());
            self.settle();
        }

        fn take_events(&self) -> Vec<WhatsNewEvent> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    #[test]
    fn manual_open_loads_recent_releases_and_handles_actions() {
        let mut test_app = app();
        let data: Arc<dyn ReleaseNotesData> = Arc::new(FixtureReleaseNotesData::with(
            Answer::Ready(Ok(sample_notes())),
        ));
        let mut ui = mount(&mut test_app, |cx| {
            WhatsNewView::open_recent(data, SAMPLE_CURRENT, ThemeName::Dark, cx)
        });

        assert!(ui.drawn("whats-new-window"));
        assert!(ui.drawn("whats-new-releases"));
        // Maintenance release v0.3.326.0 is skipped; v0.3.327.0 has "this version".
        assert!(ui.drawn("whats-new-release-note-v0.3.327.0"));
        assert!(ui.drawn("whats-new-release-note-current-v0.3.327.0"));
        assert!(!ui.drawn("whats-new-release-note-v0.3.326.0"));
        assert!(ui.drawn("whats-new-release-note-v0.3.325.0"));

        // Diff link emits External.
        ui.click("whats-new-release-note-diff-v0.3.327.0");
        assert_eq!(
            ui.take_events(),
            vec![WhatsNewEvent::External(
                "https://github.com/filipegarcia/claudius/compare/v0.3.326.0...v0.3.327.0".into()
            )]
        );

        // "All release notes" emits Navigate("/release-notes").
        ui.click("whats-new-all");
        assert_eq!(
            ui.take_events(),
            vec![WhatsNewEvent::Navigate("/release-notes".into())]
        );

        // "Got it" emits Close.
        ui.click("whats-new-dismiss");
        assert_eq!(ui.take_events(), vec![WhatsNewEvent::Close]);
    }

    #[test]
    fn unavailable_and_empty_states_render_and_github_link_opens() {
        let mut app1 = app();
        let data: Arc<dyn ReleaseNotesData> = Arc::new(FixtureReleaseNotesData::unavailable());
        let mut ui = mount(&mut app1, |cx| {
            WhatsNewView::open_recent(data, DEMO_CURRENT, ThemeName::Dark, cx)
        });
        assert_eq!(
            ui.cx.read(|cx| ui.view.read(cx).state().status),
            WhatsNewStatus::Unavailable
        );
        assert!(ui.drawn("whats-new-unavailable"));
        ui.click("whats-new-github");
        assert_eq!(
            ui.take_events(),
            vec![WhatsNewEvent::External(GITHUB_RELEASES_URL.into())]
        );

        // Empty ready state.
        let mut app2 = app();
        let empty_data: Arc<dyn ReleaseNotesData> = Arc::new(FixtureReleaseNotesData::empty());
        let mut ui2 = mount(&mut app2, |cx| {
            WhatsNewView::open_recent(empty_data, DEMO_CURRENT, ThemeName::Dark, cx)
        });
        assert!(ui2.drawn("whats-new-empty"));
        assert!(!ui2.drawn("whats-new-releases"));
    }

    #[test]
    fn auto_open_update_view_shows_since_and_maintenance_and_escape_closes() {
        let mut app = app();
        let state = WhatsNewState::for_update(&sample_notes(), "0.3.324.0", "0.3.327.0").unwrap();
        let mut ui = mount(&mut app, |cx| {
            WhatsNewView::with_state(state, SAMPLE_CURRENT, ThemeName::Dark, cx)
        });
        assert!(ui.drawn("whats-new-since"));
        assert!(ui.drawn("whats-new-maintenance"));
        assert!(ui.drawn("whats-new-releases"));

        // Escape dismisses via Overlay's Dismiss keybinding.
        ui.cx.simulate_keystrokes("escape");
        ui.settle();
        assert_eq!(ui.take_events(), vec![WhatsNewEvent::Close]);

        // Header X button also dismisses.
        ui.click("whats-new-close");
        assert_eq!(ui.take_events(), vec![WhatsNewEvent::Close]);
    }

    #[test]
    fn whats_new_a11y_roles_and_names() {
        let mut test_app = app();
        let state = WhatsNewState::for_update(&sample_notes(), "0.3.324.0", "0.3.327.0").unwrap();
        let mut ui = mount(&mut test_app, |cx| {
            WhatsNewView::with_state(state, SAMPLE_CURRENT, ThemeName::Dark, cx)
        });
        let mut find = |id: &str| {
            ui.cx
                .update(|window, _| probe::find(window, id))
                .unwrap_or_else(|| panic!("missing a11y node {id}"))
        };
        // Overlay dialog is non-modal and named "What's new".
        let dialog = find("whats-new");
        assert_eq!(dialog.role(), Some(Role::Dialog));
        assert_eq!(dialog.name(), Some("What's new"));
        assert!(
            !dialog.node().is_modal(),
            "floating What's new window is non-modal"
        );

        for (id, role, name) in [
            ("whats-new-close", Role::Button, "Close"),
            ("whats-new-all", Role::Link, "Full changelog"),
            ("whats-new-dismiss", Role::Button, "Got it"),
            ("whats-new-release-note-diff-v0.3.327.0", Role::Link, "Diff"),
        ] {
            let n = find(id);
            assert_eq!((n.role(), n.name()), (Some(role), Some(name)), "{id}");
            assert!(n.in_tree() && n.focusable() && n.clickable(), "{id}");
            assert!(!n.disabled(), "{id}");
        }
        assert!(ui.drawn("whats-new-window"));
    }
}
