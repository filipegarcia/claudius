//! The shell's state over the fixture, without GPUI: boot, navigation and
//! history, the redirects in use, workspace switching and route memory,
//! the tab actions on and off the chat, focus mode, "Close all". The
//! effects run against `FixtureShellData` the way `Shell::run` does.

use claudius_app::data::{OpenTabs, ShellChange, ShellData, TabStatus};
use claudius_app::fixture::{BUILTIN, Fixture, FixtureShellData};
use claudius_app::nav::FocusLevel;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::state::{Effect, ShellState};
use futures::executor::block_on;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const W3: &str = "wks_c09d4e7f1b36";
const PINNED: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
const RUNNING: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
const UNTITLED: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";
const SAVED_TITLE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
const NO_ROW: &str = "0f4b8c2a-7e6d-4c5b-9a3f-2e1d0c9b8a7f";
const W2_ACTIVE: &str = "a4c3e2f1-8b7a-4d6c-9e5f-3a2b1c0d9e8f";
const W3_ONLY: &str = "d9e8f7a6-b5c4-4d3e-9f2a-1b0c9d8e7f6a";

/// `Shell::run`, synchronously.
struct Harness {
    state: ShellState,
    data: FixtureShellData,
    confirm: Option<(String, String)>,
    log: Vec<Effect>,
}

impl Harness {
    fn new(data: FixtureShellData) -> Harness {
        let mut h = Harness {
            state: ShellState::new(),
            data,
            confirm: None,
            log: Vec::new(),
        };
        let list = block_on(h.data.workspaces()).unwrap();
        let effects = h.state.workspaces_loaded(list);
        h.run(effects);
        h
    }

    fn builtin() -> Harness {
        Harness::new(FixtureShellData::builtin())
    }

    fn run(&mut self, effects: Vec<Effect>) {
        for e in effects {
            self.log.push(e.clone());
            match e {
                Effect::SelectWorkspace(id) => block_on(self.data.select_workspace(&id)).unwrap(),
                Effect::LoadWorkspace(id) => {
                    let tabs = block_on(self.data.open_tabs(&id)).unwrap();
                    let sessions = block_on(self.data.sessions(&id)).unwrap();
                    let next = self.state.workspace_loaded(&id, tabs, sessions);
                    self.run(next);
                }
                Effect::LoadSessions(id) => {
                    let rows = block_on(self.data.sessions(&id)).unwrap();
                    self.state.sessions_loaded(&id, rows);
                }
                Effect::PersistTabs(id, body) => {
                    block_on(self.data.put_open_tabs(&id, body)).unwrap()
                }
                Effect::CreateSession(id) => {
                    let sid = block_on(self.data.create_session(&id)).unwrap();
                    let next = self.state.session_created(&id, &sid);
                    self.run(next);
                }
                Effect::ConfirmCloseAll { workspace, message } => {
                    self.confirm = Some((workspace, message));
                }
                Effect::CheckWorkspace { id, ask } => {
                    let status = block_on(self.data.workspace_status(&id)).ok();
                    let next = self.state.workspace_checked(ask, status);
                    self.run(next);
                }
                Effect::ReloadWorkspaces => {
                    let next = match block_on(self.data.workspaces()) {
                        Ok(list) => self.state.workspaces_loaded(list),
                        Err(e) => self.state.workspaces_load_failed(e.to_string()),
                    };
                    self.run(next);
                }
                Effect::RereadTabs(id) => {
                    let tabs = block_on(self.data.open_tabs(&id)).ok();
                    let next = self.state.tabs_reread(&id, tabs);
                    self.run(next);
                }
                Effect::DocumentLoad => {}
                Effect::ShowSession(id) => {
                    let next = self.state.select_tab(&id);
                    self.run(next);
                }
            }
        }
    }

    fn act(&mut self, f: impl FnOnce(&mut ShellState) -> Vec<Effect>) -> Vec<Effect> {
        self.log.clear();
        let effects = f(&mut self.state);
        self.run(effects.clone());
        effects
    }

    fn active_tab(&self) -> Option<String> {
        let ws = self.state.active_workspace()?.id.clone();
        self.state.strip(&ws)?.active().map(str::to_owned)
    }

    fn tabs(&self, ws: &str) -> Vec<String> {
        self.state.strip(ws).unwrap().tabs().to_vec()
    }

    fn saved(&self, ws: &str) -> OpenTabs {
        self.data.snapshot().open_tabs.get(ws).cloned().unwrap()
    }
}

#[test]
fn the_bundled_fixture_parses_with_every_tab_status() {
    let f: Fixture = serde_json::from_str(BUILTIN).unwrap();
    assert_eq!(f.workspaces.workspaces.len(), 3);
    assert_eq!(f.workspaces.active_id.as_deref(), Some(W1));
    let tabs: usize = f.open_tabs.values().map(|t| t.tabs.len()).sum();
    assert_eq!(tabs, 10);
    assert_eq!(f.open_tabs[W1].tabs.len(), 6);
    // Round trip: the shapes keep every field.
    let back: Fixture = serde_json::from_value(serde_json::to_value(&f).unwrap()).unwrap();
    assert_eq!(back, f);

    let mut seen = std::collections::BTreeSet::new();
    for ws in [W1, W2, W3] {
        let mut h = Harness::builtin();
        h.act(|s| s.select_workspace(ws));
        let bound = h.data.active_session_state(ws);
        for v in h.state.tab_views(bound, 2026) {
            seen.insert(v.status.as_str());
        }
    }
    let all: std::collections::BTreeSet<_> = [
        TabStatus::Running,
        TabStatus::Idle,
        TabStatus::Starting,
        TabStatus::Error,
        TabStatus::Background,
        TabStatus::NeedsInput,
    ]
    .iter()
    .map(|s| s.as_str())
    .collect();
    assert_eq!(seen, all);
}

#[test]
fn boot_opens_the_active_workspace_and_resumes_its_saved_tab() {
    let h = Harness::builtin();
    assert!(h.state.is_listed());
    assert_eq!(h.state.route(), &Route::chat(W1));
    // `/` replaced the splash: nothing to go back to.
    assert!(!h.state.can_go_back());
    assert!(!h.state.can_go_forward());
    assert_eq!(h.state.active_workspace().unwrap().name, "claudius");
    assert_eq!(h.active_tab().as_deref(), Some(RUNNING));
    // Pinned first, the saved order after.
    assert_eq!(
        h.tabs(W1),
        [PINNED, RUNNING, NEEDS, UNTITLED, SAVED_TITLE, NO_ROW]
    );
    // The boot saved the strip back unchanged.
    let saved = h.saved(W1);
    assert_eq!(saved.tabs, h.tabs(W1));
    assert_eq!(saved.active_id.as_deref(), Some(RUNNING));
    assert_eq!(saved.pinned, [PINNED]);
    assert!(h.log.contains(&Effect::LoadWorkspace(W1.into())));
    assert!(h.log.contains(&Effect::SelectWorkspace(W1.into())));
    // Labels: title, title, title, date, saved title, id prefix.
    let views = h.state.tab_views(None, 2026);
    let labels: Vec<&str> = views.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels[0], "Release checklist");
    assert_eq!(labels[1], "Port the app shell to GPUI");
    assert!(labels[3].contains(" at "), "{}", labels[3]);
    assert_eq!(labels[4], "Investigate the SSE memory leak");
    // U21fx: the chat's session's tab takes its live title
    // (ChatSurface.tsx:2358), the others keep theirs.
    let titled = h
        .state
        .tab_views_titled(None, Some((RUNNING, "Renamed just now")), 2026);
    let titled: Vec<&str> = titled.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(titled[1], "Renamed just now");
    assert_eq!(titled[0], labels[0]);
    assert_eq!(titled[2..], labels[2..]);
    assert_eq!(labels[5], "0f4b8c2a");
}

#[test]
fn no_workspace_shows_the_splash() {
    let mut f: Fixture = serde_json::from_str(BUILTIN).unwrap();
    f.workspaces.workspaces.clear();
    f.workspaces.active_id = None;
    let mut h = Harness::new(FixtureShellData::new(f));
    assert_eq!(h.state.route(), &Route::Welcome);
    assert!(h.state.active_workspace().is_none());
    h.act(|s| s.open_url("/git"));
    assert_eq!(h.state.route(), &Route::Welcome);
    h.act(|s| s.open_url("/settings"));
    assert_eq!(h.state.route(), &Route::Settings);
    // No workspace: the nav and tab actions do nothing.
    assert!(h.act(|s| s.nav("nav.git")).is_empty());
    assert!(h.act(|s| s.cycle_workspace(true)).is_empty());
    assert!(h.act(|s| s.go_workspace(1)).is_empty());
}

#[test]
fn nav_back_and_forward() {
    let mut h = Harness::builtin();
    h.act(|s| s.nav("nav.git"));
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Git));
    h.act(|s| s.nav("nav.sessions"));
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Sessions));
    // The same page again adds no entry.
    assert!(h.act(|s| s.nav("nav.sessions")).is_empty());
    h.act(|s| s.back());
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Git));
    h.act(|s| s.back());
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert!(!h.state.can_go_back());
    assert!(h.act(|s| s.back()).is_empty());
    h.act(|s| s.forward());
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Git));
    // A new page drops the forward entries.
    h.act(|s| s.nav("nav.cost"));
    assert!(!h.state.can_go_forward());
    assert!(h.act(|s| s.forward()).is_empty());
    h.act(|s| s.back());
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Git));
    // A page only the web has isn't opened, its customization published or
    // not (GF09).
    assert!(h.act(|s| s.nav("nav.docker")).is_empty());
    h.state
        .set_enabled_customizations(vec!["DOCKER MONITORING".into()]);
    assert!(h.act(|s| s.nav("nav.docker")).is_empty());
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Git));
    assert!(h.act(|s| s.nav("nav.nope")).is_empty());
    // Back to the chat resumes the same tab.
    h.act(|s| s.nav("nav.chat"));
    assert_eq!(h.active_tab().as_deref(), Some(RUNNING));
}

#[test]
fn switching_workspaces_selects_loads_and_remembers_pages() {
    let mut h = Harness::builtin();
    let effects = h.act(|s| s.select_workspace(W2));
    assert!(effects.contains(&Effect::SelectWorkspace(W2.into())));
    assert!(effects.contains(&Effect::LoadWorkspace(W2.into())));
    assert_eq!(h.state.route(), &Route::chat(W2));
    assert_eq!(h.data.snapshot().workspaces.active_id.as_deref(), Some(W2));
    assert_eq!(h.active_tab().as_deref(), Some(W2_ACTIVE));
    // W2's rail is in its saved order.
    let ids: Vec<&str> = h.state.nav_items().iter().map(|i| i.action_id).collect();
    assert_eq!(
        &ids[..5],
        [
            "nav.chat",
            "nav.git",
            "nav.files",
            "nav.sessions",
            "nav.memory"
        ]
    );
    // The bound tab reads the chat's error.
    let views = h.state.tab_views(h.data.active_session_state(W2), 2026);
    assert_eq!(views[0].status, TabStatus::Error);

    h.act(|s| s.open_url("/files?path=src/lib.rs"));
    assert_eq!(
        h.state.route(),
        &Route::page(
            W2,
            WorkspacePage::Files {
                root: None,
                path: Some("src/lib.rs".into()),
                line: None,
            }
        )
    );
    // Back to W1: its chat (the last page there), whose mount reads the
    // strip again (GF145).
    let effects = h.act(|s| s.select_workspace(W1));
    assert!(effects.contains(&Effect::LoadWorkspace(W1.into())));
    assert_eq!(h.state.route(), &Route::chat(W1));
    // Back to W2: the files page, without its query.
    h.act(|s| s.select_workspace(W2));
    assert_eq!(
        h.state.route(),
        &Route::page(
            W2,
            WorkspacePage::Files {
                root: None,
                path: None,
                line: None,
            }
        )
    );
    // The current workspace's tile is still a navigation (to its page).
    assert!(h.act(|s| s.select_workspace(W2)).is_empty());
    assert!(h.act(|s| s.select_workspace("wks_000000000000")).is_empty());
    // Back goes through the workspaces visited.
    h.act(|s| s.back());
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert_eq!(h.state.active_workspace().unwrap().id, W1);
}

/// GF145: tabs changed elsewhere show when the chat is back on screen, and
/// the next save keeps them.
#[test]
fn each_chat_mount_reads_the_saved_strip() {
    type Act = fn(&mut ShellState) -> Vec<Effect>;
    let trips: [(Act, Act); 3] = [
        (|s| s.nav("nav.git"), |s| s.nav("nav.chat")),
        (|s| s.nav("nav.git"), ShellState::back),
        (|s| s.select_workspace(W2), |s| s.select_workspace(W1)),
    ];
    for (leave, back) in trips {
        let mut h = Harness::builtin();
        h.act(leave);
        // The web app closes a tab, opens one and moves the pin.
        h.data.change(
            ShellChange::OpenTabs {
                workspace_id: W1.into(),
            },
            |f| {
                let t = f.open_tabs.get_mut(W1).unwrap();
                t.tabs.retain(|t| t != UNTITLED);
                t.tabs.push("elsewhere".into());
                t.pinned = vec![NEEDS.into()];
            },
        );
        h.act(back);
        let shown = [NEEDS, PINNED, RUNNING, SAVED_TITLE, NO_ROW, "elsewhere"];
        assert_eq!(h.tabs(W1), shown);
        assert_eq!(h.active_tab().as_deref(), Some(RUNNING));
        h.act(|s| s.cycle_tab(true));
        assert_eq!(h.saved(W1).tabs, shown);
        assert_eq!(h.saved(W1).pinned, [NEEDS]);
        // In place (a tab, the chat's own URL), nothing is read again.
        let url = format!("/{W1}?session={RUNNING}");
        let effects = h.act(|s| s.replace_location(&url));
        assert!(!effects.contains(&Effect::LoadWorkspace(W1.into())));
    }
}

/// Back from an address the guard still asks about: the chat mounts again.
#[test]
fn a_chat_left_for_an_unknown_workspace_reads_its_strip_again() {
    let mut h = Harness::builtin();
    h.state.navigate(Route::chat("wks_00000000beef"));
    let effects = h.state.back();
    assert!(effects.contains(&Effect::LoadWorkspace(W1.into())));
}

/// GF145: nothing is saved while the strip is read again or after that
/// read failed, and a tab opened meanwhile joins the saved ones.
#[test]
fn a_strip_being_read_again_is_not_saved() {
    let added = |h: &mut Harness| {
        let effects = h.state.session_created(W1, "new");
        assert!(!effects.iter().any(|e| matches!(e, Effect::PersistTabs(..))));
    };
    let elsewhere = |h: &Harness| {
        let mut saved = h.saved(W1);
        saved.tabs = vec![RUNNING.into(), "elsewhere".into()];
        saved.pinned = Vec::new();
        saved
    };
    let puts = |effects: &[Effect]| -> Vec<Vec<String>> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::PersistTabs(_, body) => body.tabs.clone(),
                _ => None,
            })
            .collect()
    };
    let want = vec![RUNNING.to_owned(), "elsewhere".into(), "new".into()];

    let mut h = Harness::builtin();
    h.act(|s| s.nav("nav.git"));
    let effects = h.state.nav("nav.chat");
    assert!(effects.contains(&Effect::LoadWorkspace(W1.into())));
    added(&mut h);
    let rows = h.state.sessions(W1).to_vec();
    let saved = elsewhere(&h);
    let effects = h.state.workspace_loaded(W1, saved, rows.clone());
    assert_eq!(h.tabs(W1), want);
    assert_eq!(puts(&effects)[0], want);

    // The read fails: the strip stays, unsaved, until one lands.
    let mut h = Harness::builtin();
    let before = h.tabs(W1);
    h.act(|s| s.nav("nav.git"));
    h.state.nav("nav.chat");
    let effects = h.state.workspace_loaded_without_tabs(W1, rows);
    assert_eq!(effects, [Effect::RereadTabs(W1.into())]);
    assert_eq!(h.tabs(W1), before);
    added(&mut h);
    let saved = elsewhere(&h);
    let effects = h.state.tabs_reread(W1, Some(saved));
    assert_eq!(h.tabs(W1), want);
    assert_eq!(puts(&effects), [want]);
}

#[test]
fn cycling_and_numbered_workspaces_wrap() {
    let mut h = Harness::builtin();
    h.act(|s| s.cycle_workspace(true));
    assert_eq!(h.state.active_workspace().unwrap().id, W2);
    h.act(|s| s.cycle_workspace(true));
    assert_eq!(h.state.active_workspace().unwrap().id, W3);
    h.act(|s| s.cycle_workspace(true));
    assert_eq!(h.state.active_workspace().unwrap().id, W1);
    h.act(|s| s.cycle_workspace(false));
    assert_eq!(h.state.active_workspace().unwrap().id, W3);
    // W3's only tab boots as the saved one; its chat isn't ready yet.
    assert_eq!(h.active_tab().as_deref(), Some(W3_ONLY));
    let views = h.state.tab_views(h.data.active_session_state(W3), 2026);
    assert_eq!(views[0].status, TabStatus::Starting);
    h.act(|s| s.go_workspace(1));
    assert_eq!(h.state.active_workspace().unwrap().id, W1);
    assert!(h.act(|s| s.go_workspace(1)).is_empty());
    assert!(h.act(|s| s.go_workspace(9)).is_empty());
    assert!(h.act(|s| s.go_workspace(0)).is_empty());
    h.act(|s| s.go_workspace(2));
    assert_eq!(h.state.active_workspace().unwrap().id, W2);
}

#[test]
fn tab_actions_work_on_the_chat_only_and_persist() {
    let mut h = Harness::builtin();
    h.act(|s| s.cycle_tab(true));
    assert_eq!(h.active_tab().as_deref(), Some(NEEDS));
    assert_eq!(h.saved(W1).active_id.as_deref(), Some(NEEDS));
    h.act(|s| s.go_tab(1));
    assert_eq!(h.active_tab().as_deref(), Some(PINNED));
    h.act(|s| s.last_tab());
    assert_eq!(h.active_tab().as_deref(), Some(NO_ROW));
    h.act(|s| s.select_tab_by_number(4));
    assert_eq!(h.active_tab().as_deref(), Some(UNTITLED));
    h.act(|s| s.select_tab(SAVED_TITLE));
    assert_eq!(h.active_tab().as_deref(), Some(SAVED_TITLE));
    // Selecting the active tab changes nothing, so saves nothing.
    assert!(h.act(|s| s.select_tab(SAVED_TITLE)).is_empty());

    h.act(|s| s.close_active_tab());
    assert_eq!(h.active_tab().as_deref(), Some(UNTITLED));
    assert!(!h.saved(W1).tabs.contains(&SAVED_TITLE.to_owned()));
    h.act(|s| s.reopen_tab());
    assert_eq!(h.active_tab().as_deref(), Some(SAVED_TITLE));
    assert_eq!(h.saved(W1).tabs[4], SAVED_TITLE);
    h.act(|s| s.toggle_pin(NEEDS));
    assert_eq!(h.saved(W1).pinned, [PINNED, NEEDS]);
    assert_eq!(h.tabs(W1)[..2], [PINNED, NEEDS]);
    h.act(|s| s.reorder_tab(5, 2));
    assert_eq!(h.tabs(W1)[2], NO_ROW);

    // Off the chat there is no strip: the tab actions do nothing.
    h.act(|s| s.nav("nav.git"));
    let before = h.tabs(W1);
    for f in [
        ShellState::reopen_tab as fn(&mut ShellState) -> Vec<Effect>,
        ShellState::close_active_tab,
        ShellState::last_tab,
        ShellState::new_tab,
        ShellState::close_all_tabs,
    ] {
        assert!(h.act(f).is_empty());
    }
    assert!(h.act(|s| s.cycle_tab(true)).is_empty());
    assert!(h.act(|s| s.go_tab(1)).is_empty());
    assert!(h.act(|s| s.select_tab_by_number(1)).is_empty());
    assert!(h.act(|s| s.close_tab(NO_ROW)).is_empty());
    assert_eq!(h.tabs(W1), before);
}

#[test]
fn a_new_tab_creates_a_session_and_binds_it() {
    let mut h = Harness::builtin();
    let effects = h.act(|s| s.new_tab());
    assert_eq!(effects, [Effect::CreateSession(W1.into())]);
    let new = h.active_tab().unwrap();
    assert!(new.starts_with("5e55f1c7-"), "{new}");
    assert_eq!(h.tabs(W1).last(), Some(&new));
    assert_eq!(h.saved(W1).active_id.as_deref(), Some(new.as_str()));
    // Its row was re-read: a date label, idle.
    let views = h.state.tab_views(None, 2026);
    let v = views.last().unwrap();
    assert_eq!(v.status, TabStatus::Idle);
    assert!(v.label.contains(" at "), "{}", v.label);
}

#[test]
fn a_workspace_with_no_saved_tabs_boots_a_new_session() {
    let mut f: Fixture = serde_json::from_str(BUILTIN).unwrap();
    f.open_tabs.remove(W3);
    let mut h = Harness::new(FixtureShellData::new(f));
    let effects = h.act(|s| s.select_workspace(W3));
    assert!(effects.contains(&Effect::LoadWorkspace(W3.into())));
    assert!(h.log.contains(&Effect::CreateSession(W3.into())));
    let tabs = h.tabs(W3);
    assert_eq!(tabs.len(), 1);
    assert_eq!(h.active_tab().as_ref(), Some(&tabs[0]));
    assert_eq!(h.saved(W3).tabs, tabs);
}

#[test]
fn the_chat_boots_where_it_arrives_not_where_the_data_loaded() {
    let mut h = Harness::builtin();
    // W3's data loads on its git page; the chat boots on arrival, with the
    // saved tab rather than a new session.
    h.act(|s| s.open_url(&format!("/{W3}/git")));
    assert!(h.log.contains(&Effect::LoadWorkspace(W3.into())));
    assert_eq!(h.state.strip(W3).unwrap().bound(), None);
    h.act(|s| s.nav("nav.chat"));
    assert!(!h.log.iter().any(|e| matches!(e, Effect::CreateSession(_))));
    assert_eq!(h.active_tab().as_deref(), Some(W3_ONLY));
}

#[test]
fn a_session_in_the_url_binds_that_session() {
    let mut h = Harness::builtin();
    h.act(|s| s.open_url(&format!("/{W1}?session={NEEDS}")));
    assert_eq!(h.active_tab().as_deref(), Some(NEEDS));
    // An id not on the strip joins it.
    h.act(|s| s.open_url(&format!("/{W1}?session=feedface-0000")));
    assert_eq!(h.active_tab().as_deref(), Some("feedface-0000"));
    assert_eq!(h.tabs(W1).last().map(String::as_str), Some("feedface-0000"));
}

#[test]
fn close_all_asks_then_keeps_the_pins() {
    let mut h = Harness::builtin();
    let effects = h.act(|s| s.close_all_tabs());
    let msg = "Close 5 unpinned tabs? 1 pinned tab and sessions on disk remain.";
    assert_eq!(
        effects,
        [Effect::ConfirmCloseAll {
            workspace: W1.into(),
            message: msg.into(),
        }]
    );
    // Asking changed nothing.
    assert_eq!(h.tabs(W1).len(), 6);
    h.act(|s| s.close_all_confirmed(W1));
    assert_eq!(h.tabs(W1), [PINNED]);
    assert_eq!(h.saved(W1).tabs, [PINNED]);
    // The bound session lingers off the strip: no tab is active.
    assert_eq!(h.active_tab(), None);
    assert_eq!(h.state.strip(W1).unwrap().bound(), Some(RUNNING));
    // Only pins left: nothing to close.
    assert!(h.act(|s| s.close_all_tabs()).is_empty());

    let mut h = Harness::builtin();
    h.act(|s| s.select_workspace(W3));
    let effects = h.act(|s| s.close_all_tabs());
    assert_eq!(
        effects,
        [Effect::ConfirmCloseAll {
            workspace: W3.into(),
            message: "Close all 1 tabs? Sessions remain on disk.".into(),
        }]
    );
    let mut h = Harness::builtin();
    h.act(|s| s.toggle_pin(RUNNING));
    h.act(|s| s.toggle_pin(PINNED));
    h.act(|s| s.toggle_pin(NEEDS));
    let msg = match &h.act(|s| s.close_all_tabs())[..] {
        [Effect::ConfirmCloseAll { message, .. }] => message.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        msg,
        "Close 4 unpinned tabs? 2 pinned tabs and sessions on disk remain."
    );
}

#[test]
fn focus_mode_cycles_on_the_chat_only() {
    let mut h = Harness::builtin();
    assert_eq!(h.state.focus(), FocusLevel::Off);
    h.state.cycle_focus();
    assert_eq!(h.state.focus(), FocusLevel::Focus);
    assert!(h.state.effective_focus().shows_workspace_rail());
    assert!(!h.state.effective_focus().shows_nav_rail());
    h.state.cycle_focus();
    assert_eq!(h.state.focus(), FocusLevel::Zen);
    assert!(!h.state.effective_focus().shows_workspace_rail());
    // Another page shows the rails; ⌘. does nothing there.
    h.act(|s| s.nav("nav.git"));
    assert_eq!(h.state.effective_focus(), FocusLevel::Off);
    h.state.cycle_focus();
    assert_eq!(h.state.focus(), FocusLevel::Zen);
    h.act(|s| s.back());
    assert_eq!(h.state.effective_focus(), FocusLevel::Zen);
    h.state.cycle_focus();
    assert_eq!(h.state.focus(), FocusLevel::Off);
    assert!(h.state.effective_focus().shows_nav_rail());
    h.state.set_focus(FocusLevel::Focus);
    assert_eq!(h.state.focus().as_str(), "focus");
}

/// A workspace another client deletes keeps its pages on screen (U21p6i6):
/// `WorkspaceIdGuard` keeps an id it has seen in the list mounted whatever
/// the list does later (`seenId`, components/nav/WorkspaceRedirects.tsx:
/// 150-152, :162-163, :183). The list re-read moves nothing, a page of the
/// same id arrives without an ask, and the chat's `?session=` writer
/// (`history.replaceState`, no front-door rule) stays on it. The rails'
/// workspace is the store's choice meanwhile. Leaving the id, for another
/// workspace or a page outside any, and coming back asks
/// `GET /api/workspaces/<id>`, whose 404 sends the route to `/`.
#[test]
fn a_workspace_the_list_drops_keeps_its_pages_until_the_route_leaves() {
    let mut h = Harness::builtin();
    h.act(|s| s.select_workspace(W2));
    h.act(|s| s.nav("nav.git"));
    let git = Route::page(W2, WorkspacePage::Git);
    assert_eq!(h.state.route(), &git);

    // ── another client deletes rust-port: the route stays (the arrival saw
    // it in the list)
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W2);
        f.workspaces.active_id = Some(W3.into());
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.route(), &git);
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.active_workspace().unwrap().id, W3, "the store's");
    // Its other pages, and its chat: no ask.
    let effects = h.act(|s| s.navigate(Route::page(W2, WorkspacePage::Hooks)));
    assert_eq!(effects, NONE);
    let effects = h.act(|s| s.navigate(Route::chat(W2)));
    assert_eq!(ask_of(&effects), None, "{effects:?}");
    assert_eq!(h.state.route(), &Route::chat(W2));
    // The chat's `?session=` writer stays on it (R4 would go to `/`).
    let effects = h.act(|s| s.replace_location(&format!("/{W2}?session={W2_ACTIVE}")));
    assert_eq!(ask_of(&effects), None, "{effects:?}");
    let with_session = Route::page(
        W2,
        WorkspacePage::Chat {
            session: Some(W2_ACTIVE.into()),
        },
    );
    assert_eq!(h.state.route(), &with_session);
    // Another re-read without it: still there.
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.route(), &with_session);

    // ── off to claudius's chat and Back: the guard asks again, and its 404
    // replaces the entry with `/` (claudius, the selected one)
    h.act(|s| s.navigate(Route::chat(W1)));
    let effects = h.act(|s| s.back());
    assert_eq!(ask_of(&effects).map(|a| a.0).as_deref(), Some(W2));
    assert_eq!(h.state.route(), &Route::chat(W1));

    // ── a page outside any workspace unmounts the guard too: a page of a
    // workspace it saw, then Community, then Back
    h.act(|s| s.navigate(Route::page(W3, WorkspacePage::Hooks)));
    h.act(|s| s.navigate(Route::Community));
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W3);
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.route(), &Route::Community);
    let effects = h.state.back();
    assert_eq!(ask_of(&effects).map(|a| a.0).as_deref(), Some(W3));
    assert!(h.state.is_checking_workspace());
}

/// A route whose guard never saw its workspace in the list still goes to
/// `/` (U21p6i6): the re-read doesn't let it through, and doesn't send it
/// home either; the guard's ask decides (WorkspaceRedirects.tsx:167-181),
/// and its 404 replaces the entry with `/`. An id the ask let through
/// (`checkedId`) stays when a later re-read still lacks it.
#[test]
fn a_route_that_never_saw_its_workspace_waits_for_its_ask() {
    let mut h = Harness::builtin();
    // [W1's chat, W3's Hooks, W1's chat]; W3 deleted, then Back.
    h.act(|s| s.navigate(Route::page(W3, WorkspacePage::Hooks)));
    h.act(|s| s.navigate(Route::chat(W1)));
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W3);
    });
    let list = block_on(h.data.workspaces()).unwrap();
    h.act(|s| s.workspaces_loaded(list));
    let hooks = Route::page(W3, WorkspacePage::Hooks);
    let (_, ask) = ask_of(&h.state.back()).expect("the guard asks");
    assert_eq!(h.state.route(), &hooks);

    // ── a re-read without W3: still asking, on W3's Hooks
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.state.workspaces_loaded(list), NONE);
    assert_eq!(h.state.route(), &hooks);
    assert!(h.state.is_checking_workspace());

    // ── the 404: `/`, claudius's chat
    let next = h.state.workspace_checked(ask, Some(404));
    h.run(next);
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert!(!h.state.is_checking_workspace());

    // ── an id the ask lets through (a 500) stays across re-reads
    let beef = Route::page("wks_00000000beef", WorkspacePage::Git);
    let (_, ask) = ask_of(&h.state.navigate(beef.clone())).expect("the guard asks");
    // (Its select and load aren't run: the fixture has no such workspace.)
    let arrived = h.state.workspace_checked(ask, Some(500));
    assert_eq!(ask_of(&arrived), None, "{arrived:?}");
    assert_eq!(h.state.route(), &beef);
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.state.workspaces_loaded(list), NONE);
    assert_eq!(h.state.route(), &beef);
    assert!(!h.state.is_checking_workspace());
}

#[test]
fn label_width_is_saved_alone() {
    let mut h = Harness::builtin();
    h.act(|s| s.set_label_width(9999.));
    assert_eq!(h.state.strip(W1).unwrap().label_max_width(), 600.);
    let saved = h.saved(W1);
    assert_eq!(saved.label_max_width, 600.);
    assert_eq!(saved.tabs.len(), 6);
}

#[test]
fn the_fixture_answers_like_the_routes() {
    let data = FixtureShellData::builtin();
    let mut changes = data.subscribe();
    // `?workspaceId=` filters by cwd; an unknown id lists everything.
    assert_eq!(block_on(data.sessions(W1)).unwrap().len(), 4);
    assert_eq!(block_on(data.sessions(W2)).unwrap().len(), 2);
    assert_eq!(
        block_on(data.sessions("wks_000000000000")).unwrap().len(),
        7
    );
    // A workspace with no saved strip answers the route's defaults.
    let mut f: Fixture = serde_json::from_str(BUILTIN).unwrap();
    f.open_tabs.clear();
    let empty = FixtureShellData::new(f);
    let d = block_on(empty.open_tabs(W1)).unwrap();
    assert_eq!(d, OpenTabs::default());
    assert_eq!(d.label_max_width, 180.);
    assert!(block_on(data.select_workspace("wks_000000000000")).is_err());
    assert!(block_on(data.create_session("wks_000000000000")).is_err());
    block_on(data.select_workspace(W3)).unwrap();
    let a = block_on(data.create_session(W2)).unwrap();
    let b = block_on(data.create_session(W2)).unwrap();
    assert_ne!(a, b);
    assert_eq!(block_on(data.sessions(W2)).unwrap().len(), 4);
    use futures::StreamExt as _;
    let got: Vec<ShellChange> = block_on(changes.by_ref().take(3).collect());
    assert_eq!(
        got,
        [
            ShellChange::Workspaces,
            ShellChange::Sessions {
                workspace_id: W2.into()
            },
            ShellChange::Sessions {
                workspace_id: W2.into()
            },
        ]
    );
    // A missing file is an error that names it.
    let err = FixtureShellData::from_path(std::path::Path::new("/nonexistent/shell.json"))
        .err()
        .unwrap();
    assert!(format!("{err:#}").contains("/nonexistent/shell.json"));
}

/// U21p4: the history keeps a URL's `#fragment` with its page, as the
/// browser's entries keep `location.hash`. A hash-only change is a new
/// entry on the same page (Next's `pushState`, app-router-state.js:362-364)
/// with nothing arriving; the same URL again adds none; a page opened with
/// no fragment, or the chat's `?session=` writer replacing the entry, has
/// none.
#[test]
fn the_history_keeps_each_entrys_fragment() {
    let mut h = Harness::builtin();
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert_eq!(h.state.hash(), None);
    // "Open accounts" from the chat.
    assert!(h.act(|s| s.open_url("/usage#accounts")).is_empty());
    assert_eq!(h.state.route(), &Route::Usage);
    assert_eq!(h.state.hash(), Some("accounts"));
    // The same URL again: no entry.
    assert!(h.act(|s| s.open_url("/usage#accounts")).is_empty());
    h.act(|s| s.back());
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert_eq!(h.state.hash(), None);
    h.act(|s| s.forward());
    assert_eq!(h.state.route(), &Route::Usage);
    assert_eq!(h.state.hash(), Some("accounts"));
    // The rail's Account tile on `/usage#accounts`: a new entry for the
    // same page, without the fragment; back returns to it.
    assert!(h.act(|s| s.navigate(Route::Usage)).is_empty());
    assert_eq!(h.state.hash(), None);
    assert!(h.state.can_go_back());
    h.act(|s| s.back());
    assert_eq!(h.state.route(), &Route::Usage);
    assert_eq!(h.state.hash(), Some("accounts"));
    // A hash-only change on the shown page: a new entry, nothing arrives.
    assert!(h.act(|s| s.open_url("/usage#top")).is_empty());
    assert_eq!(h.state.hash(), Some("top"));
    h.act(|s| s.back());
    assert_eq!(h.state.hash(), Some("accounts"));
    // Another page drops it; the chat's writer replaces its own entry's.
    h.act(|s| s.open_url(&format!("/{W1}/git#x")));
    assert_eq!(h.state.route(), &Route::page(W1, WorkspacePage::Git));
    assert_eq!(h.state.hash(), Some("x"));
    h.act(|s| s.nav("nav.chat"));
    assert_eq!(h.state.hash(), None);
    h.act(|s| s.open_url(&format!("/{W1}?session={RUNNING}#y")));
    assert_eq!(h.state.hash(), Some("y"));
    // A hash-only change on the chat: nothing arrives (no boot, no save).
    assert!(
        h.act(|s| s.open_url(&format!("/{W1}?session={RUNNING}#z")))
            .is_empty()
    );
    assert_eq!(h.state.hash(), Some("z"));
    h.act(|s| s.replace_location(&format!("/{W1}?session={RUNNING}")));
    assert_eq!(h.state.hash(), None);
}

/// No effects.
const NONE: Vec<Effect> = Vec::new();

/// The guard's ask in `effects`, if any (U21p6i3).
fn ask_of(effects: &[Effect]) -> Option<(String, u64)> {
    effects.iter().find_map(|e| match e {
        Effect::CheckWorkspace { id, ask } => Some((id.clone(), *ask)),
        _ => None,
    })
}

/// Back or Forward onto a page of a workspace the list no longer holds asks
/// `GET /api/workspaces/<id>` first, as `WorkspaceIdGuard` does
/// (components/nav/WorkspaceRedirects.tsx:154-184; U21p6i3). Nothing
/// arrives meanwhile (no select, no load, no boot), and a page of the same
/// id waits for the same ask. A 404 replaces the entry with `/`
/// (`router.replace`), the active workspace's chat: Back and Forward never
/// land on it again. An answer to another ask is dropped.
#[test]
fn a_page_of_a_workspace_the_list_lost_asks_then_goes_home() {
    let mut h = Harness::builtin();
    // [W1's chat, W3's chat, W3's Hooks, W1's chat]
    h.act(|s| s.select_workspace(W3));
    h.act(|s| s.navigate(Route::page(W3, WorkspacePage::Hooks)));
    h.act(|s| s.select_workspace(W1));
    assert_eq!(h.state.route(), &Route::chat(W1));
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W3);
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert!(h.act(|s| s.workspaces_loaded(list)).is_empty());

    // ── Back onto W3's Hooks page: crosses documents (W1 -> W3) and asks
    // the guard; nothing arrives meanwhile (no select, no load, no boot).
    let hooks = Route::page(W3, WorkspacePage::Hooks);
    let effects = h.state.back();
    let (id, ask) = ask_of(&effects).expect("the guard asks");
    assert_eq!(
        effects,
        [
            Effect::DocumentLoad,
            Effect::CheckWorkspace { id: W3.into(), ask }
        ]
    );
    assert_eq!(id.as_str(), W3);
    assert_eq!(h.state.route(), &hooks);
    assert!(h.state.is_checking_workspace());
    assert_eq!(h.state.active_workspace().unwrap().id, W1, "not selected");
    // W3's other page waits for the same ask, and back again.
    assert_eq!(h.state.back(), NONE);
    assert_eq!(h.state.route(), &Route::chat(W3));
    assert!(h.state.is_checking_workspace());
    assert_eq!(h.state.forward(), NONE);
    assert_eq!(h.state.route(), &hooks);
    // An answer to another ask changes nothing.
    assert_eq!(h.state.workspace_checked(ask + 1, Some(404)), NONE);
    assert_eq!(h.state.route(), &hooks);
    assert!(h.state.is_checking_workspace());

    // ── the 404: the entry becomes `/`, W1's chat; W1's own entry is still
    // ahead (replaced, not pushed)
    let next = h.state.workspace_checked(ask, Some(404));
    h.run(next);
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert!(!h.state.is_checking_workspace());
    assert!(h.state.can_go_forward());
    // The same answer again is no ask's.
    assert_eq!(h.state.workspace_checked(ask, Some(404)), NONE);

    // ── Back onto W3's chat: a new ask (the guard mounted on W1 since), and
    // its 404 replaces that entry too
    let effects = h.act(|s| s.back());
    assert_eq!(ask_of(&effects).map(|a| a.0).as_deref(), Some(W3));
    assert_eq!(h.state.route(), &Route::chat(W1));
    // Nothing of W3 is left: Back and Forward go through W1's chat only.
    let effects = h.act(|s| s.back());
    assert_eq!(ask_of(&effects), None);
    assert_eq!(h.state.route(), &Route::chat(W1));
    assert!(!h.state.can_go_back());
    for _ in 0..3 {
        let effects = h.act(|s| s.forward());
        assert_eq!(ask_of(&effects), None, "{effects:?}");
        assert_eq!(h.state.route(), &Route::chat(W1));
    }
    assert!(!h.state.can_go_forward());
}

/// A workspace the server holds and the list doesn't yet (made in another
/// window) is let through: any answer but a 404 (`setCheckedId`) lets the
/// route arrive, and the guard's other pages need no other ask while the
/// route stays under it. Off it and back, the guard asks again; a list
/// re-read that holds the workspace lets the route arrive at once
/// (`known`), and the ask's late answer is dropped. Before the list is in,
/// nothing is asked: the first list read opens `/` anyway.
#[test]
fn a_workspace_the_list_doesnt_hold_yet_is_let_through() {
    const NEW: &str = "wks_0123456789ab";
    let mut h = Harness::builtin();
    let mut fresh = h.data.workspace(W3).unwrap();
    fresh.id = NEW.into();
    fresh.name = "fresh".into();
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.push(fresh);
    });

    // ── the ask, then a 200: the route arrives
    let git = Route::page(NEW, WorkspacePage::Git);
    let (id, ask) = ask_of(&h.state.navigate(git.clone())).expect("the guard asks");
    assert_eq!(id, NEW);
    assert_eq!(h.state.workspace_checked(ask + 1, Some(200)), NONE);
    let arrived = h.state.workspace_checked(ask, Some(200));
    assert_eq!(
        arrived,
        [
            Effect::SelectWorkspace(NEW.into()),
            Effect::LoadWorkspace(NEW.into())
        ]
    );
    h.run(arrived);
    assert_eq!(h.state.route(), &git);
    assert!(!h.state.is_checking_workspace());
    // Its other pages: no other ask.
    let effects = h.act(|s| s.navigate(Route::page(NEW, WorkspacePage::Hooks)));
    assert_eq!(ask_of(&effects), None, "{effects:?}");

    // ── off to a listed workspace (W1's chat) and back: the `[workspaceId]`
    // layout stayed mounted (U21p6i9(a)), so `checkedId` lets NEW render at
    // once without asking again. Leaving workspace routes unmounts the guard,
    // so returning to NEW asks again; a list re-read that holds it arrives at
    // once, and the ask's 404 comes too late.
    h.act(|s| s.navigate(Route::chat(W1)));
    let effects = h.act(|s| s.back());
    assert_eq!(ask_of(&effects), None, "{effects:?}");
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.route(), &Route::page(NEW, WorkspacePage::Hooks));

    h.act(|s| s.navigate(Route::chat(W1)));
    h.act(|s| s.navigate(Route::Settings));
    let (_, ask) = ask_of(&h.state.navigate(git.clone())).expect("asked again after unmount");
    assert!(h.state.is_checking_workspace());
    let list = block_on(h.data.workspaces()).unwrap();
    let effects = h.state.workspaces_loaded(list);
    assert_eq!(effects, [Effect::SelectWorkspace(NEW.into())]);
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.workspace_checked(ask, Some(404)), NONE);
    assert_eq!(h.state.route(), &git);

    // ── a failed ask lets the pages render too: another status, or no
    // answer at all (the `catch`). A page outside any workspace unmounts
    // the guard: the same id asks again.
    let beef = Route::page("wks_00000000beef", WorkspacePage::Git);
    for status in [Some(500), None] {
        h.act(|s| s.navigate(Route::Community));
        let (_, ask) = ask_of(&h.state.navigate(beef.clone())).expect("the guard asks");
        let effects = h.state.workspace_checked(ask, status);
        assert_eq!(h.state.route(), &beef, "{status:?}");
        assert!(!h.state.is_checking_workspace());
        // The first arrival selects it (the second finds it selected).
        if status.is_some() {
            assert_eq!(
                effects,
                [
                    Effect::SelectWorkspace("wks_00000000beef".into()),
                    Effect::LoadWorkspace("wks_00000000beef".into())
                ]
            );
        }
    }

    // ── before the list: no ask
    let mut fresh = ShellState::new();
    let effects = fresh.navigate(Route::page("wks_00000000000f", WorkspacePage::Git));
    assert_eq!(ask_of(&effects), None, "{effects:?}");
}

/// U21p6i9(a): an unlisted id let through by its ask (`checkedId`), then a
/// listed workspace, then Back renders at once without asking again because
/// Next's `[workspaceId]` layout stays mounted across client-side moves
/// between workspace ids. Leaving workspace routes or a document load
/// unmounts the guard so returning asks again.
#[test]
fn guard_keeps_checked_id_across_listed_workspace_and_back() {
    const UNLISTED: &str = "wks_00000000cafe";
    let mut h = Harness::builtin();

    let unlisted = Route::page(UNLISTED, WorkspacePage::Git);
    let (_, ask) = ask_of(&h.state.navigate(unlisted.clone())).expect("the guard asks");
    let arrived = h.state.workspace_checked(ask, Some(200));
    assert_eq!(ask_of(&arrived), None);
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.route(), &unlisted);

    // Move to a listed workspace (sets `seenId = W2`, preserves `checkedId = UNLISTED`).
    h.act(|s| s.navigate(Route::chat(W2)));
    assert_eq!(h.state.route(), &Route::chat(W2));

    // Back onto UNLISTED renders immediately with no ask.
    let effects = h.state.back();
    assert_eq!(ask_of(&effects), None, "{effects:?}");
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.route(), &unlisted);

    // Document load unmounts the guard -> returning to UNLISTED asks again.
    h.state.begin_document_load();
    let effects = h.state.navigate(Route::chat(W1));
    assert_eq!(ask_of(&effects), None);
    let effects = h.state.navigate(unlisted.clone());
    assert_eq!(ask_of(&effects).map(|a| a.0).as_deref(), Some(UNLISTED));
    assert!(h.state.is_checking_workspace());
}

/// U21p6i9(b): X seen (`seenId`), then an unlisted Z let through
/// (`checkedId`), then Back onto X deleted meanwhile renders X at once
/// without asking because `seenId` stayed X while Z was unlisted.
#[test]
fn guard_keeps_seen_id_across_unlisted_workspace_and_back() {
    const UNLISTED: &str = "wks_00000000face";
    let mut h = Harness::builtin();
    h.act(|s| s.select_workspace(W2));
    let w2_hooks = Route::page(W2, WorkspacePage::Hooks);
    h.act(|s| s.navigate(w2_hooks.clone()));

    // Move to unlisted Z and let it through: sets `checkedId = Z`, keeps `seenId = W2`.
    let z_git = Route::page(UNLISTED, WorkspacePage::Git);
    let (_, ask) = ask_of(&h.state.navigate(z_git.clone())).expect("the guard asks");
    h.state.workspace_checked(ask, Some(200));
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.route(), &z_git);

    // W2 is deleted meanwhile.
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W2);
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.state.workspaces_loaded(list), NONE);

    // Back onto W2 renders W2 immediately (`seenId == W2`), no ask.
    let effects = h.state.back();
    assert_eq!(ask_of(&effects), None, "{effects:?}");
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.route(), &w2_hooks);

    // Leaving `[workspaceId]` layout unmounts the guard -> returning to W2 asks.
    h.act(|s| s.navigate(Route::Settings));
    let effects = h.state.back();
    assert_eq!(ask_of(&effects).map(|a| a.0).as_deref(), Some(W2));
    assert!(h.state.is_checking_workspace());
}

/// U21p6i9(c): `refresh()` (`loading: true`) aborts an in-flight ask and
/// restarts it when `workspaces_loaded` settles without the workspace (or
/// arrives immediately if the refreshed list now holds it).
#[test]
fn guard_refresh_aborts_and_restarts_in_flight_ask() {
    const UNLISTED: &str = "wks_00000000d00d";
    let mut h = Harness::builtin();
    let route = Route::page(UNLISTED, WorkspacePage::Git);

    let (_, ask1) = ask_of(&h.state.navigate(route.clone())).expect("first ask");
    assert!(h.state.is_checking_workspace());

    // `refresh()` starts: aborts ask1 while keeping the route withheld.
    h.state.begin_workspaces_refresh();
    assert!(h.state.is_checking_workspace());
    // Late answer to aborted ask1 is ignored.
    assert_eq!(h.state.workspace_checked(ask1, Some(404)), NONE);
    assert_eq!(h.state.workspace_checked(ask1, Some(200)), NONE);
    assert_eq!(h.state.route(), &route);
    assert!(h.state.is_checking_workspace());

    // Refreshed list still lacks UNLISTED -> restarts with a new ask.
    let list = block_on(h.data.workspaces()).unwrap();
    let effects = h.state.workspaces_loaded(list);
    let (id, ask2) = ask_of(&effects).expect("restarted ask");
    assert_eq!(id, UNLISTED);
    assert!(ask2 > ask1);
    assert!(h.state.is_checking_workspace());

    // Another refresh, this time the list brings UNLISTED in -> arrives at once.
    h.state.begin_workspaces_refresh();
    assert!(h.state.is_checking_workspace());
    assert_eq!(h.state.workspace_checked(ask2, Some(404)), NONE);
    let mut fresh = h.data.workspace(W3).unwrap();
    fresh.id = UNLISTED.into();
    fresh.name = "fresh".into();
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.push(fresh);
    });
    let list = block_on(h.data.workspaces()).unwrap();
    let effects = h.state.workspaces_loaded(list);
    assert_eq!(ask_of(&effects), None);
    assert!(effects.contains(&Effect::SelectWorkspace(UNLISTED.into())));
    assert!(!h.state.is_checking_workspace());
    assert_eq!(h.state.route(), &route);
}

/// U21p6i9(d): a failed `GET /api/workspaces` read keeps the existing
/// workspace list, sets `has_workspaces_error()`, and lets a withheld route
/// render instead of staying stuck (`WorkspaceRedirects.tsx:167, :183`).
#[test]
fn failed_workspaces_load_keeps_list_and_unblocks_guard() {
    const UNLISTED: &str = "wks_00000000bad1";
    let mut h = Harness::builtin();
    let before: Vec<String> = h.state.workspaces().iter().map(|w| w.id.clone()).collect();
    assert_eq!(before.len(), 3);
    assert!(!h.state.has_workspaces_error());

    // Failed refresh on a listed route keeps the list intact.
    h.state.begin_workspaces_refresh();
    assert_eq!(h.state.workspaces_load_failed("HTTP 500"), NONE);
    assert!(h.state.has_workspaces_error());
    let after: Vec<String> = h.state.workspaces().iter().map(|w| w.id.clone()).collect();
    assert_eq!(after, before);

    // Succeeding read clears the error.
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.state.workspaces_loaded(list), NONE);
    assert!(!h.state.has_workspaces_error());

    // Failed load while the guard is asking aborts the ask and lets the route render.
    let route = Route::page(UNLISTED, WorkspacePage::Git);
    let (_, ask) = ask_of(&h.state.navigate(route.clone())).expect("guard asks");
    assert!(h.state.is_checking_workspace());
    let effects = h.state.workspaces_load_failed("HTTP 500");
    assert_eq!(ask_of(&effects), None);
    assert!(!h.state.is_checking_workspace());
    assert!(h.state.has_workspaces_error());
    assert_eq!(h.state.route(), &route);
    assert_eq!(h.state.workspace_checked(ask, Some(404)), NONE);
    assert_eq!(h.state.workspaces().len(), 3);
}

/// The chat route on a workspace the list dropped (U21p6i8) reads the
/// route's workspace, as `ChatSurface` takes its id from the route
/// (ChatSurface.tsx:390-392): `chat_workspace()` is the entry the guard
/// keeps, the workspace's last list entry (a rename before the delete
/// shows), and the tabs are its strip, where `active_workspace()` is the
/// store's (the rails, `activeId`). Its strip's `PUT` filters nothing:
/// `contextRoot` is `null` once the list lacks it (:395, :775-783), so a
/// session of another root stays in it, where the listed workspace's left
/// it out. "+" makes the session through the route's workspace, as before.
/// Leaving the id drops the entry: Back asks, and nothing is kept
/// meanwhile. An id the guard's ask let through that no list held keeps a
/// bare entry. On a listed workspace's page it is the active workspace; off
/// any, the active one.
#[test]
fn the_chat_reads_the_entry_the_guard_keeps() {
    const CLIPPY: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";
    const NO_ROW_2: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
    let mut h = Harness::builtin();
    h.act(|s| s.select_workspace(W2));
    let ids = |h: &Harness| -> Vec<String> {
        h.state
            .tab_views(None, 2026)
            .into_iter()
            .map(|t| t.id)
            .collect()
    };
    assert_eq!(h.state.chat_workspace(), h.state.active_workspace());
    assert_eq!(h.state.chat_workspace().unwrap().id, W2);
    // A session of claudius's root opened in rust-port's chat
    // (`?session=`), and every session's row (the chat's merged list).
    let foreign = Route::page(
        W2,
        WorkspacePage::Chat {
            session: Some(PINNED.into()),
        },
    );
    h.act(|s| s.navigate(foreign.clone()));
    let all = block_on(h.data.sessions("wks_000000000000")).unwrap();
    h.state.sessions_loaded(W2, all);
    assert_eq!(h.tabs(W2), [W2_ACTIVE, CLIPPY, NO_ROW_2, PINNED]);
    assert_eq!(ids(&h), h.tabs(W2));
    // ── listed: the PUT leaves the other root's session out
    h.act(|s| s.select_tab(CLIPPY));
    let saved = h.saved(W2);
    assert_eq!(saved.tabs, [W2_ACTIVE, CLIPPY, NO_ROW_2]);
    assert_eq!(saved.active_id.as_deref(), Some(CLIPPY));
    // Another window selects docs-site: the store's hint moves (which
    // `selected` follows from U21p6i10 on); the chat stays rust-port's.
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.active_id = Some(W3.into());
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.route(), &foreign);
    assert_eq!(h.state.chat_workspace().unwrap().id, W2);
    assert_eq!(ids(&h), h.tabs(W2));

    // ── another client renames rust-port, then deletes it (the store's
    // workspace becomes docs-site, whose chat never loaded)
    h.data.change(ShellChange::Workspaces, |f| {
        let w = f.workspaces.workspaces.iter_mut().find(|w| w.id == W2);
        w.unwrap().name = "rust".into();
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.chat_workspace().unwrap().name, "rust");
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W2);
        f.workspaces.active_id = Some(W3.into());
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.route(), &foreign);
    assert_eq!(h.state.active_workspace().unwrap().id, W3, "the store's");
    assert!(!h.state.is_loaded(W3));
    let kept = h.state.chat_workspace().expect("the kept entry");
    assert_eq!(
        (
            kept.id.as_str(),
            kept.name.as_str(),
            kept.root_path.as_str()
        ),
        (W2, "rust", "/Users/demo/src/claudius-rust")
    );
    // Its strip, as loaded.
    assert_eq!(ids(&h), [W2_ACTIVE, CLIPPY, NO_ROW_2, PINNED]);
    assert!(h.state.tab_views(None, 2026)[1].active);
    // ── a strip change PUTs every tab: no root to filter by
    h.act(|s| s.select_tab(PINNED));
    let saved = h.saved(W2);
    assert_eq!(saved.tabs, [W2_ACTIVE, CLIPPY, NO_ROW_2, PINNED]);
    assert_eq!(saved.active_id.as_deref(), Some(PINNED));
    assert_eq!(ids(&h), h.tabs(W2));
    // "+": through rust-port's page (its cookie; the body names no cwd).
    assert_eq!(h.state.new_tab(), [Effect::CreateSession(W2.into())]);

    // ── off to claudius's chat, then Back: the guard asks, and keeps
    // nothing meanwhile
    h.act(|s| s.navigate(Route::chat(W1)));
    assert_eq!(h.state.chat_workspace().unwrap().id, W1);
    assert_eq!(ids(&h), h.tabs(W1));
    let effects = h.state.back();
    assert_eq!(ask_of(&effects).map(|a| a.0).as_deref(), Some(W2));
    assert_eq!(h.state.chat_workspace(), None);
    assert!(ids(&h).is_empty());
    // Off any workspace's pages: the active workspace.
    h.state.navigate(Route::Community);
    assert_eq!(h.state.chat_workspace(), h.state.active_workspace());
    assert!(h.state.chat_workspace().is_some());

    // ── an id the ask let through that no list held: the id alone
    let beef = Route::chat("wks_00000000beef");
    let (_, ask) = ask_of(&h.state.navigate(beef.clone())).expect("the guard asks");
    assert_eq!(h.state.chat_workspace(), None);
    // (Its select and load aren't run: the fixture has no such workspace.)
    h.state.workspace_checked(ask, Some(200));
    assert_eq!(h.state.route(), &beef);
    let bare = h.state.chat_workspace().expect("a bare entry");
    assert_eq!(
        (
            bare.id.as_str(),
            bare.name.as_str(),
            bare.root_path.as_str()
        ),
        ("wks_00000000beef", "", "")
    );

    // ── a listed workspace's chat the list drops with no list read since
    // the arrival: the entry the arrival found
    h.act(|s| s.navigate(Route::chat(W3)));
    assert_eq!(h.state.chat_workspace().unwrap().id, W3);
    h.data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W3);
        f.workspaces.active_id = Some(W1.into());
    });
    let list = block_on(h.data.workspaces()).unwrap();
    assert_eq!(h.act(|s| s.workspaces_loaded(list)), NONE);
    assert_eq!(h.state.route(), &Route::chat(W3));
    assert_eq!(h.state.active_workspace().unwrap().id, W1);
    assert_eq!(h.state.chat_workspace().unwrap().name, "docs-site");
    assert_eq!(ids(&h), h.tabs(W3));
}
