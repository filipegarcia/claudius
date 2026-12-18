//! The AdminPanel (U16d) in a headless window (`TestAppContext`, CoreText)
//! over the fixture's admin side: the shield opening it with its sections
//! and lists, the X closing it, every action through its button (the
//! announcement, the kill switch's confirm and both states, a channel with
//! the slug's error, clear and compact with their confirms and the keep
//! clamp, a ban with the purge note and a lift, a banned word added and
//! removed), the room select reloading the members, a server error under
//! its section, a member's DM button opening the thread, and the fields'
//! compact `px-2 py-1 text-xs` boxes (U16d1), and the members' refresh
//! glyph turning while they load (U16a1). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::admin::Field;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{CommunityPage, Local};
use claudius_community::types::Consent;
use claudius_community::view::CommunityScreen;
use claudius_gpui_theme::{ThemeName, fonts};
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

    /// How often the page asks to be drawn again while the clock runs
    /// `ms` in 10 ms steps, each drawn (as view.rs's `redraws`).
    fn redraws(&mut self, ms: u64) -> usize {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let screen = self.screen.clone();
        let sub = self.cx.update(|_, cx| {
            cx.observe(&screen, move |_, _| {
                c.fetch_add(1, Ordering::SeqCst);
            })
        });
        for _ in 0..ms / 10 {
            self.cx.executor().advance_clock(Duration::from_millis(10));
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
        drop(sub);
        count.load(Ordering::SeqCst)
    }

    /// `membersBusy`, as a members fetch in flight sets it.
    fn members_busy(&mut self, busy: bool) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        let chat = p.chat.as_mut().unwrap();
                        chat.panel.as_mut().unwrap().members_busy = busy;
                        Vec::new()
                    },
                    cx,
                )
            })
        });
        self.settle();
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

/// How wide `text` shapes at `size` in `family` (CoreText, the bundled
/// faces).
fn shaped_width(ui: &mut Ui, family: &'static str, size: f32, text: &str) -> f32 {
    let text: gpui::SharedString = text.to_owned().into();
    ui.cx.update(|window, _| {
        let run = gpui::TextRun {
            len: text.len(),
            font: gpui::font(family),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        f32::from(
            window
                .text_system()
                .shape_line(text.clone(), px(size), &[run], None)
                .width(),
        )
    })
}

/// U16d1: each of AdminPanel.tsx's nine fields is `border px-2 py-1
/// text-xs` (:388, :450, :477, :488, :494, :546, :677, :684, :764): 12 px
/// text on a 16 px line, 4 px above and below it, 8 px before it, inside a
/// 1 px border. A line is 26 px tall; the announcement's `rows={3}` (:446)
/// is three lines, 58 px.
#[test]
fn the_fields_are_compact_text_xs_boxes() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    for f in Field::ALL {
        let text = match f {
            Field::Keep => "4096",
            Field::Slug => "release-notes",
            _ => "Hello Mx",
        };
        ui.typ(f, text);
        assert_eq!(ui.text(f).as_deref(), Some(text), "{f:?}");
        let frame = ui
            .cx
            .debug_bounds(f.id())
            .unwrap_or_else(|| panic!("{f:?} isn't drawn"));
        let screen = ui.screen.clone();
        let (line, drawn) = ui
            .cx
            .read(|cx| screen.read(cx).admin_text_layout(f, cx))
            .unwrap_or_else(|| panic!("{f:?} isn't laid out"));
        // The box: 26 px, or three 16 px lines and the same 10 px.
        let rows = if f == Field::AnnounceBody { 3. } else { 1. };
        assert_eq!(frame.size.height, px(16. * rows + 10.), "{f:?}");
        // The text: on a 16 px line, 1 + 4 px down and 1 + 8 px in.
        assert_eq!(line, px(16.), "{f:?}");
        assert_eq!(drawn.size.height, px(16.), "{f:?}");
        assert_eq!(drawn.origin.y - frame.origin.y, px(5.), "{f:?}");
        assert_eq!(drawn.origin.x - frame.origin.x, px(9.), "{f:?}");
        // 12 px in its family: as wide as the text shapes at 12 px, and
        // not at 11 or 13.
        let family = if f.mono() { fonts::MONO } else { fonts::SANS };
        let width = f32::from(drawn.size.width);
        let at = |ui: &mut Ui, size: f32| shaped_width(ui, family, size, text);
        let want = at(&mut ui, 12.);
        assert!((width - want).abs() < 0.01, "{f:?}: {width} != {want}");
        for other in [11., 13.] {
            let w = at(&mut ui, other);
            assert!((width - w).abs() > 1., "{f:?}: {width} ~ {w} at {other} px");
        }
    }
    // The keep field is `w-20`.
    let keep = ui.cx.debug_bounds(Field::Keep.id()).unwrap();
    assert_eq!(keep.size.width, px(80.));
    // `rows={3}` stays three rows with more lines in it (it scrolls).
    ui.typ(Field::AnnounceBody, "one\ntwo\nthree\nfour\nfive");
    let area = ui.cx.debug_bounds(Field::AnnounceBody.id()).unwrap();
    assert_eq!(area.size.height, px(58.));
}

/// AdminPanel.tsx:579-583: the members' refresh glyph is
/// `animate-spin` while they load, still otherwise (U16a1).
#[test]
fn the_members_refresh_glyph_turns_while_they_load() {
    let app = &mut app();
    let mut ui = open(app, admin_data());
    ui.open_panel();
    assert!(!ui.panel(|p| p.members_busy));
    assert!(ui.drawn("community-admin-members-refresh"));
    assert!(!ui.drawn("community-admin-members-spin"));
    // The panel's first members fetch turned it for a frame: that frame's
    // timer may still be due.
    assert!(ui.redraws(100) <= 1);
    assert_eq!(ui.redraws(200), 0, "a still glyph");

    ui.members_busy(true);
    let spin = ui.cx.debug_bounds("community-admin-members-spin").unwrap();
    assert_eq!(spin.size, size(px(12.), px(12.)), "h-3 w-3");
    assert!(ui.redraws(200) > 0, "it turns");
    ui.cx.executor().advance_clock(Duration::from_millis(1_100));
    ui.settle();
    assert!(ui.redraws(200) > 0, "past its first turn");

    ui.members_busy(false);
    assert!(!ui.drawn("community-admin-members-spin"));
    assert!(ui.redraws(100) <= 1);
    assert_eq!(ui.redraws(200), 0, "still again");
}
