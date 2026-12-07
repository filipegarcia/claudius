//! The AdminPanel (U16d) in a headless window (`TestAppContext`, CoreText)
//! over the fixture's admin side: the shield opening it with its sections
//! and lists, the X closing it, every action through its button (the
//! announcement, the kill switch's confirm and both states, a channel with
//! the slug's error, clear and compact with their confirms and the keep
//! clamp, a ban with the purge note and a lift, a banned word added and
//! removed), the room select reloading the members, a server error under
//! its section, and a member's DM button opening the thread. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::admin::Field;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{CommunityPage, Local};
use claudius_community::types::Consent;
use claudius_community::view::CommunityScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const NOW: f64 = 1_796_572_800_000.;

fn now() -> f64 {
    NOW
}

struct Ui {
    screen: Entity<CommunityScreen>,
    data: FixtureCommunityData,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext, data: FixtureCommunityData) -> Ui {
    let d: Arc<dyn CommunityData> = Arc::new(data.clone());
    let local = Local {
        consent: Some(Consent::Yes),
        nick: Some("linus".into()),
        ..Local::default()
    };
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| CommunityScreen::new(d, local, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(2400.)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.set_clock(now, FixedOffset::east_opt(0));
            s.sync(true, ThemeName::Dark, cx)
        });
    });
    let mut ui = Ui { screen, data, cx };
    ui.settle();
    ui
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
    });
    cx
}

fn admin_data() -> FixtureCommunityData {
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    data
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

    fn page<T>(&mut self, f: impl FnOnce(&CommunityPage) -> T) -> T {
        self.cx
            .read(|cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn panel<T>(&mut self, f: impl FnOnce(&claudius_community::admin::AdminPanel) -> T) -> T {
        self.page(|p| f(p.chat.as_ref().unwrap().panel.as_ref().expect("panel")))
    }

    fn typ(&mut self, f: Field, text: &str) {
        let screen = self.screen.clone();
        self.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.type_admin(f, text, window, cx)));
        self.settle();
    }

    fn text(&mut self, f: Field) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).admin_text(f, cx))
    }

    /// The admin calls since the last look, GETs left out unless asked.
    fn calls(&mut self, gets: bool) -> Vec<String> {
        self.data
            .admin_log()
            .into_iter()
            .filter(|l| gets || !l.starts_with("GET "))
            .collect()
    }

    fn open_panel(&mut self) {
        assert!(!self.drawn("community-admin-panel"));
        self.click("community-admin-toggle");
        assert!(self.drawn("community-admin-panel"));
    }
}

#[test]
fn the_shield_opens_the_panel_with_its_sections() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    for s in [
        "community-admin-kill-switch",
        "community-admin-announce",
        "community-admin-create-channel",
        "community-admin-room-ops",
        "community-admin-members",
        "community-admin-bans",
        "community-admin-banned-words",
        "community-admin-close",
        "community-admin-room",
        "community-admin-ban-kind",
        "community-admin-ban-purge",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    for f in Field::ALL {
        assert!(ui.drawn(f.id()), "{f:?}");
    }
    // The three fetches, then their lists.
    assert_eq!(
        ui.calls(true)[..3],
        [
            "GET /bans ".to_owned(),
            "GET /banned-words ".to_owned(),
            "GET /rooms/general/members ".to_owned(),
        ]
    );
    for s in [
        "community-admin-ban-1",
        "community-admin-ban-2",
        "community-admin-word-free crypto",
        "community-admin-word-buy followers",
        "community-admin-member-linus",
        "community-admin-member-lurker",
        "community-admin-member-dm-ada",
    ] {
        assert!(ui.drawn(s), "{s}");
    }
    assert!(!ui.drawn("community-admin-bans-empty"));
    assert!(!ui.drawn("community-admin-members-loading"));
    assert_eq!(ui.text(Field::Keep).as_deref(), Some("100"));
    // The X: closed, the shield off.
    ui.click("community-admin-close");
    assert!(!ui.drawn("community-admin-panel"));
    assert!(ui.page(|p| !p.chat.as_ref().unwrap().admin_open));
}

#[test]
fn no_panel_for_a_non_admin() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW));
    assert!(!ui.drawn("community-admin-toggle"));
    assert!(!ui.drawn("community-admin-panel"));
    assert!(ui.data.admin_log().is_empty());
}

#[test]
fn the_empty_lists() {
    let app = &mut app();
    let data = admin_data();
    data.admin_db(|db| {
        db.bans.clear();
        db.words.clear();
        db.members.clear();
    });
    let mut ui = open(app, data);
    ui.open_panel();
    assert!(ui.drawn("community-admin-bans-empty"));
    assert!(ui.drawn("community-admin-words-empty"));
    assert!(ui.drawn("community-admin-members-empty"));
}

#[test]
fn announce_and_its_error() {
    let app = &mut app();
    let data = admin_data();
    let mut ui = open(app, data);
    ui.open_panel();
    ui.typ(Field::AnnounceBody, "  Maintenance at 5  ");
    ui.click("community-admin-announce-send");
    assert_eq!(
        ui.calls(false),
        [r#"POST /messages {"roomSlug":"general","body":"Maintenance at 5"}"#]
    );
    assert_eq!(ui.text(Field::AnnounceBody).as_deref(), Some(""));
    ui.data.admin_db(|db| {
        db.errors
            .push(("POST /messages".into(), "room not found".into()))
    });
    ui.typ(Field::AnnounceBody, "again");
    ui.click("community-admin-announce-send");
    assert!(ui.drawn("community-admin-announce-error"));
    assert_eq!(ui.text(Field::AnnounceBody).as_deref(), Some("again"));
}

#[test]
fn the_kill_switch_confirms_then_flips_both_ways() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    ui.typ(Field::KillReason, "upgrading");
    ui.click("community-admin-disable");
    assert!(ui.drawn("community-dialog"));
    // Cancel: nothing sent.
    ui.click("community-confirm-cancel");
    assert!(ui.calls(false).is_empty());
    ui.click("community-admin-disable");
    ui.click("community-confirm-ok");
    assert_eq!(
        ui.calls(false),
        [r#"POST /community/disable {"reason":"upgrading"}"#]
    );
    // The server's `community_state` over the stream: the disabled state.
    assert!(ui.drawn("community-admin-disabled-note"));
    assert!(ui.drawn("community-admin-enable"));
    assert!(ui.drawn("community-offline-banner"));
    // The reason field goes with the live state; cleared after the call.
    assert!(!ui.drawn(Field::KillReason.id()));
    assert_eq!(ui.text(Field::KillReason).as_deref(), Some(""));
    ui.click("community-admin-enable");
    assert_eq!(ui.calls(false).last().unwrap(), "POST /community/enable ");
    assert!(ui.drawn("community-admin-disable"));
    assert_eq!(ui.text(Field::KillReason).as_deref(), Some(""));
}

#[test]
fn opening_a_channel() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    ui.typ(Field::Slug, "-Release Notes");
    assert_eq!(ui.text(Field::Slug).as_deref(), Some("-release-notes"));
    assert!(ui.drawn("community-admin-slug-error"));
    ui.typ(Field::Slug, "Release Notes");
    assert!(!ui.drawn("community-admin-slug-error"));
    ui.typ(Field::Name, "#release-notes");
    ui.click("community-admin-channel-create");
    assert_eq!(
        ui.calls(false),
        [r##"POST /rooms {"slug":"release-notes","name":"#release-notes","description":null}"##]
    );
    // The rooms refetched: the new one in the rail; the fields cleared.
    assert!(ui.drawn("community-room-release-notes"));
    assert_eq!(ui.text(Field::Slug).as_deref(), Some(""));
    assert_eq!(ui.text(Field::Name).as_deref(), Some(""));
}

#[test]
fn clear_and_compact_on_the_selected_room() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    // The room select: #help, its members fetched.
    ui.click("community-admin-room");
    ui.click("community-admin-room-option-#help");
    assert_eq!(ui.panel(|p| p.announce_room.clone()), "help");
    assert_eq!(ui.calls(true).last().unwrap(), "GET /rooms/help/members ");
    assert!(ui.drawn("community-admin-members-empty"));
    ui.click("community-admin-clear");
    assert!(ui.drawn("community-dialog"));
    ui.click("community-confirm-ok");
    assert_eq!(ui.calls(false), ["POST /rooms/help/clear "]);
    // The keep field clamps as the controlled input does.
    ui.typ(Field::Keep, "20000");
    assert_eq!(ui.text(Field::Keep).as_deref(), Some("10000"));
    ui.typ(Field::Keep, "abc");
    assert_eq!(ui.text(Field::Keep).as_deref(), Some("0"));
    ui.typ(Field::Keep, "25");
    ui.click("community-admin-compact");
    ui.click("community-confirm-ok");
    assert_eq!(
        ui.calls(false).last().unwrap(),
        "POST /rooms/help/compact?keep=25 "
    );
    // A failure under the section.
    ui.data.admin_db(|db| {
        db.errors
            .push(("POST /rooms/help/clear".into(), "HTTP 404".into()))
    });
    ui.click("community-admin-clear");
    ui.click("community-confirm-ok");
    assert!(ui.drawn("community-admin-room-error"));
}

#[test]
fn bans_add_with_the_purge_note_and_lift() {
    let app = &mut app();
    let data = admin_data();
    data.admin_db(|db| db.purged = 3);
    let mut ui = open(app, data);
    ui.open_panel();
    ui.typ(Field::BanValue, "troll");
    ui.typ(Field::BanReason, "spam");
    ui.click("community-admin-ban-add");
    assert_eq!(
        ui.calls(false),
        [r#"POST /bans {"kind":"nick","value":"troll","reason":"spam","purgeMessages":true}"#]
    );
    assert!(ui.drawn("community-admin-ban-purged"));
    // Refetched: the new ban listed.
    assert!(ui.drawn("community-admin-ban-3"));
    assert_eq!(ui.text(Field::BanValue).as_deref(), Some(""));
    // The kind select and the purge checkbox.
    ui.click("community-admin-ban-kind");
    ui.click("community-admin-ban-kind-option-ip");
    ui.click("community-admin-ban-purge");
    ui.typ(Field::BanValue, "10.0.0.1");
    ui.click("community-admin-ban-add");
    assert_eq!(
        ui.calls(false).last().unwrap(),
        r#"POST /bans {"kind":"ip","value":"10.0.0.1","purgeMessages":false}"#
    );
    ui.click("community-admin-ban-lift-1");
    assert_eq!(ui.calls(false).last().unwrap(), "DELETE /bans/1 ");
    assert!(!ui.drawn("community-admin-ban-1"));
}

#[test]
fn banned_words_add_and_remove() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    ui.typ(Field::Word, "  scam link ");
    ui.click("community-admin-word-add");
    assert_eq!(
        ui.calls(false),
        [r#"POST /banned-words {"word":"scam link"}"#]
    );
    assert!(ui.drawn("community-admin-word-scam link"));
    assert_eq!(ui.text(Field::Word).as_deref(), Some(""));
    ui.click("community-admin-word-remove-free crypto");
    assert_eq!(
        ui.calls(false).last().unwrap(),
        "DELETE /banned-words/free%20crypto "
    );
    assert!(!ui.drawn("community-admin-word-free crypto"));
    ui.data.admin_db(|db| {
        db.errors
            .push(("POST /banned-words".into(), "word already listed".into()))
    });
    ui.typ(Field::Word, "x");
    ui.click("community-admin-word-add");
    assert!(ui.drawn("community-admin-word-error"));
}

#[test]
fn a_members_dm_button_opens_the_thread() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    ui.click("community-admin-member-dm-ada");
    assert_eq!(
        ui.page(|p| p.dms().unwrap().current_peer.clone())
            .as_deref(),
        Some("ada")
    );
    // The panel stays (CommunityChat keeps it beside the thread).
    assert!(ui.drawn("community-admin-panel"));
}
