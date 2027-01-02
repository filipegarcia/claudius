//! The "Self-update" card in a headless window (`TestAppContext`,
//! CoreText) over the fake updater: each of the 12 statuses reached through
//! the updater as the app reaches it, drawn with the TSX's icon, text and
//! buttons (UpdaterSettingsSection.tsx L249-303, L310-397), the buttons as
//! pressables named as the TSX labels them, each button's click reaching
//! its handler, "Open updater", and the card following the updater.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Live, Role, probe};
use claudius_gpui_theme::ThemeName;
use claudius_self_update::{RELEASES_URL, UpdaterStatus};
use claudius_updater::card::{self, CHECK};
use claudius_updater::fixture::{
    self, Call, DEMO_LABEL, FixtureOps, available, manual_download, staged,
};
use claudius_updater::{CardEvent, Updater, UpdaterCard};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const ALL_BUTTONS: [&str; 5] = [
    "electron-update-start-download",
    "electron-update-install",
    "electron-update-download",
    "electron-update-app-management",
    "electron-update-check",
];

struct Ui {
    card: Entity<UpdaterCard>,
    updater: Entity<Updater>,
    ops: Arc<FixtureOps>,
    events: Arc<Mutex<Vec<CardEvent>>>,
    cx: VisualTestContext,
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

fn open(app: &mut TestAppContext, ops: Arc<FixtureOps>, theme: ThemeName) -> Ui {
    probe::enable();
    let updater = app.new(|_| Updater::new(ops.clone()));
    let (handle, card) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|_| UpdaterCard::new(theme))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(400.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let u = updater.clone();
    cx.update(|_, cx| {
        cx.subscribe(&card, move |_, ev: &CardEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        card.update(cx, |c, cx| c.set_updater(u, cx));
    });
    let mut ui = Ui {
        card,
        updater,
        ops,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Drop for Ui {
    /// Closes the window, so the next test's window (which may get the same
    /// id) is the only one the probe finds.
    fn drop(&mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.cx.run_until_parked();
    }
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

    fn act(&mut self, f: impl FnOnce(&mut Updater, &mut gpui::Context<Updater>)) {
        let u = self.updater.clone();
        self.cx.update(|_, cx| u.update(cx, f));
        self.settle();
    }

    fn status(&mut self) -> UpdaterStatus {
        let u = self.updater.clone();
        self.cx.update(|_, cx| u.read(cx).status().clone())
    }

    /// The probe's name and role of a drawn element.
    fn node(&mut self, id: &str) -> Option<(Option<Role>, Option<String>, bool, bool)> {
        self.cx.update(|window, _| {
            probe::find(window, id).map(|s| {
                (
                    s.role(),
                    s.name().or(s.value()).map(str::to_owned),
                    s.focusable(),
                    s.clickable(),
                )
            })
        })
    }

    fn events(&self) -> Vec<CardEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// Brings a fresh card to `kind`, the way the app gets there.
fn reach(kind: &str, theme: ThemeName) -> Ui {
    let app = &mut app();
    let ops = match kind {
        "idle" => FixtureOps::unarmed(),
        _ => FixtureOps::armed(),
    };
    let mut ui = open(app, ops.clone(), theme);
    let check = |ui: &mut Ui| ui.act(|u, cx| u.mount(cx));
    let to_available = |ui: &mut Ui| {
        ui.ops.push_check(available(DEMO_LABEL));
        ui.act(|u, cx| u.mount(cx));
    };
    match kind {
        "idle" => check(&mut ui),
        "checking" => {
            ui.ops.set_launch(None);
            ui.ops.hold();
            check(&mut ui);
            ui.ops.release();
            ui.ops.hold();
            ui.settle();
        }
        "up-to-date" => check(&mut ui),
        "offline" => {
            ui.ops.push_check(fixture::answer(UpdaterStatus::Offline {
                message: "net::ERR_INTERNET_DISCONNECTED".into(),
            }));
            check(&mut ui);
        }
        "available" => to_available(&mut ui),
        "downloading" => {
            to_available(&mut ui);
            ui.ops.set_stage(
                vec![
                    UpdaterStatus::Downloading { percent: 0 },
                    UpdaterStatus::Downloading { percent: 42 },
                ],
                true,
            );
            ui.ops.hold();
            ui.act(|u, cx| u.download(cx));
        }
        "installing" => {
            to_available(&mut ui);
            ui.ops.hold();
            ui.act(|u, cx| u.download(cx));
        }
        "downloaded" => {
            to_available(&mut ui);
            ui.act(|u, cx| u.download(cx));
        }
        "error" => {
            ui.ops.push_check(fixture::answer(UpdaterStatus::Error {
                message: "spawn /bin/bash EACCES".into(),
            }));
            check(&mut ui);
        }
        "blocked-app-management" => {
            ui.ops.set_launch(Some(UpdaterStatus::BlockedAppManagement {
                message: "the swap didn't take".into(),
            }));
            check(&mut ui);
        }
        "feed-unavailable" => {
            ui.ops
                .push_check(fixture::answer(UpdaterStatus::FeedUnavailable {
                    message: "HttpError: 404".into(),
                }));
            check(&mut ui);
        }
        "manual-download" => {
            to_available(&mut ui);
            ui.ops
                .set_stage(vec![UpdaterStatus::Downloading { percent: 0 }], false);
            ui.act(|u, cx| u.download(cx));
        }
        other => panic!("{other} isn't a kind"),
    }
    assert_eq!(ui.status().kind(), kind);
    ui
}

const KINDS: [&str; 12] = [
    "idle",
    "checking",
    "up-to-date",
    "offline",
    "available",
    "downloading",
    "installing",
    "downloaded",
    "error",
    "blocked-app-management",
    "feed-unavailable",
    "manual-download",
];

#[test]
fn each_status_draws_its_icon_text_and_buttons() {
    for kind in KINDS {
        let mut ui = reach(kind, ThemeName::Dark);
        let status = ui.status();
        let model = card::card(&status);
        for s in ["updater-card", "updater-open", "updater-status"] {
            assert!(ui.drawn(s), "{kind}: {s}");
        }
        assert!(
            ui.drawn(&format!("updater-icon-{}", model.icon.name)),
            "{kind}: the {} icon",
            model.icon.name
        );
        // The text as drawn is read as one label: the TSX's spans joined,
        // and announces status transitions politely (U22m).
        let (role, name, _, _) = ui.node("updater-status-text").expect("the text");
        assert_eq!(role, Some(Role::Label), "{kind}");
        assert_eq!(name.as_deref(), Some(model.text.plain().as_str()), "{kind}");
        let live = ui
            .cx
            .update(|w, _| probe::find(w, "updater-status-text").and_then(|n| n.live()));
        assert_eq!(live, Some(Live::Polite), "{kind}");
        // Its value: what macOS speaks (GF927).
        let said = ui.cx.update(|w, _| {
            probe::find(w, "updater-status-text").and_then(|n| n.value().map(str::to_owned))
        });
        assert_eq!(said, name, "{kind}");
        // Exactly the status's buttons, in the TSX's order, each a
        // pressable named as its label.
        let ids: Vec<&str> = model.buttons.iter().map(|b| b.id).collect();
        for id in ALL_BUTTONS {
            assert_eq!(ui.drawn(id), ids.contains(&id), "{kind}: {id}");
        }
        let mut xs = Vec::new();
        for b in &model.buttons {
            let (role, name, focusable, clickable) = ui.node(b.id).expect("a button");
            assert_eq!(role, Some(Role::Button), "{kind}: {}", b.id);
            assert_eq!(name.as_deref(), Some(b.label), "{kind}: {}", b.id);
            assert!(focusable && clickable, "{kind}: {}", b.id);
            xs.push(ui.cx.debug_bounds(b.id).unwrap().origin.x);
        }
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{kind}: {xs:?}");
        let (role, name, _, _) = ui.node("updater-open").expect("the link");
        assert_eq!(role, Some(Role::Link));
        assert_eq!(name.as_deref(), Some("Open updater"));
    }
}

#[test]
fn the_texts_are_the_tsx_ones() {
    // L324-397, as drawn (the label the text carries).
    let want = [
        ("idle", "Not checked yet."),
        ("checking", "Checking for updates…"),
        ("up-to-date", "You're on the latest version (0.3.327.0)."),
        (
            "offline",
            "Couldn't reach GitHub. The update check didn't go through — usually a network blip or GitHub having a moment. Try again shortly.",
        ),
        (
            "available",
            "Claudius 0.3.330.1 available — download when you're ready.",
        ),
        ("downloading", "Downloading update… 42%"),
        ("installing", "Installing Claudius 0.3.330.1…"),
        (
            "downloaded",
            "Update ready: Claudius 0.3.330.1 — restart to install.",
        ),
        ("error", "Updater error: spawn /bin/bash EACCES"),
        (
            "blocked-app-management",
            "macOS blocked the update. Allow Claudius in Privacy & Security → App Management.",
        ),
        (
            "feed-unavailable",
            "Update check couldn't complete. The latest release is missing its update manifest — a newer version may exist but can't be installed yet.",
        ),
        (
            "manual-download",
            "Claudius 0.3.330.1 available — download and drag into Applications to update.",
        ),
    ];
    assert_eq!(want.len(), KINDS.len());
    for (kind, text) in want {
        let mut ui = reach(kind, ThemeName::Light);
        let (_, name, _, _) = ui.node("updater-status-text").expect("the text");
        assert_eq!(name.as_deref(), Some(text), "{kind}");
    }
}

#[test]
fn download_on_available_stages_the_update() {
    let mut ui = reach("available", ThemeName::Dark);
    ui.click("electron-update-start-download");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    assert_eq!(
        ui.status(),
        UpdaterStatus::Downloaded {
            version: DEMO_LABEL.into()
        }
    );
    assert!(ui.drawn("electron-update-install"));
    assert!(!ui.drawn("electron-update-start-download"));
}

#[test]
fn restart_on_downloaded_applies_the_stage() {
    let mut ui = reach("downloaded", ThemeName::Dark);
    ui.click("electron-update-install");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::Apply(staged(DEMO_LABEL).app))
    );
    let quitting = ui.cx.update(|_, cx| ui.updater.read(cx).quitting());
    assert!(quitting);
    // GF1062: it is off while the app restarts.
    let (_, _, focusable, clickable) = ui.node("electron-update-install").expect("drawn");
    assert!(!focusable && !clickable);
    let before = ui.ops.calls().len();
    ui.click("electron-update-install");
    assert_eq!(ui.ops.calls().len(), before);
}

#[test]
fn download_on_manual_download_opens_the_releases_page() {
    let mut ui = reach("manual-download", ThemeName::Dark);
    ui.click("electron-update-download");
    assert_eq!(ui.cx.opened_url().as_deref(), Some(RELEASES_URL));
    assert!(!ui.ops.calls().iter().any(|c| matches!(c, Call::Apply(_))));
    assert_eq!(ui.status(), manual_download(DEMO_LABEL));
}

#[test]
fn privacy_and_security_opens_app_management() {
    let mut ui = reach("blocked-app-management", ThemeName::Dark);
    ui.click("electron-update-app-management");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::OpenAppManagementSettings)
    );
}

#[test]
fn check_now_checks_again() {
    for kind in KINDS {
        let mut ui = reach(kind, ThemeName::Dark);
        if !ui.drawn(CHECK.id) {
            assert!(matches!(kind, "downloading" | "installing"), "{kind}");
            continue;
        }
        if kind == "checking" {
            ui.ops.release();
            ui.settle();
        }
        let before = ui.ops.calls().len();
        ui.ops.push_check(fixture::answer(UpdaterStatus::Error {
            message: "again".into(),
        }));
        ui.click(CHECK.id);
        if kind == "idle" {
            // Unarmed: idle again, and nothing asked.
            assert_eq!(ui.ops.calls().len(), before, "{kind}");
            assert_eq!(ui.status(), UpdaterStatus::Idle);
            continue;
        }
        assert_eq!(ui.ops.calls().last(), Some(&Call::Check), "{kind}");
        assert_eq!(
            ui.status(),
            UpdaterStatus::Error {
                message: "again".into()
            },
            "{kind}"
        );
        assert!(ui.drawn("updater-icon-TriangleAlert"), "{kind}");
    }
}

#[test]
fn open_updater_asks_the_host_for_the_updater_page() {
    let mut ui = reach("up-to-date", ThemeName::Dark);
    ui.click("updater-open");
    assert_eq!(ui.events(), [CardEvent::Navigate("/updater")]);
}

#[test]
fn the_card_follows_the_updater() {
    let mut ui = reach("available", ThemeName::Dark);
    assert!(ui.drawn("updater-icon-Sparkles"));
    // The card asks to be redrawn whenever the updater changes.
    let redraws = Arc::new(Mutex::new(0));
    let count = redraws.clone();
    let card = ui.card.clone();
    ui.cx.update(|_, cx| {
        cx.observe(&card, move |_, _| *count.lock().unwrap() += 1)
            .detach()
    });
    ui.ops.push_check(fixture::answer(UpdaterStatus::Offline {
        message: "x".into(),
    }));
    // A check the card didn't start.
    ui.act(|u, cx| u.check(cx));
    // `checking`, then `offline`.
    let first = *redraws.lock().unwrap();
    assert!(first > 0);
    assert!(ui.drawn("updater-icon-WifiOff"));
    assert!(!ui.drawn("updater-icon-Sparkles"));
    assert!(!ui.drawn("electron-update-start-download"));
    // Given the same updater again, it neither redraws nor double-counts.
    let before = *redraws.lock().unwrap();
    let u = ui.updater.clone();
    ui.cx
        .update(|_, cx| card.update(cx, |c, cx| c.set_updater(u, cx)));
    ui.settle();
    assert_eq!(*redraws.lock().unwrap(), before);
    // `checking`, then `idle`: as many redraws as before, not twice as many.
    ui.ops.push_check(fixture::answer(UpdaterStatus::Idle));
    ui.act(|u, cx| u.check(cx));
    assert_eq!(*redraws.lock().unwrap(), before + first);
}

#[test]
fn the_card_follows_its_theme() {
    let mut ui = reach("up-to-date", ThemeName::Dark);
    let card = ui.card.clone();
    let theme = ui.cx.update(|_, cx| card.read(cx).theme());
    assert_eq!(theme, ThemeName::Dark);
    ui.cx
        .update(|_, cx| card.update(cx, |c, cx| c.set_theme(ThemeName::Light, cx)));
    let theme = ui.cx.update(|_, cx| card.read(cx).theme());
    assert_eq!(theme, ThemeName::Light);
}

#[test]
fn without_an_updater_the_card_reads_idle_and_its_check_does_nothing() {
    let app = &mut app();
    probe::enable();
    let (handle, card) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|_| UpdaterCard::new(ThemeName::Dark))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let name = cx.update(|window, _| {
        probe::find(window, "updater-status-text").and_then(|s| s.value().map(str::to_owned))
    });
    assert_eq!(name.as_deref(), Some("Not checked yet."));
    let b = cx.debug_bounds("electron-update-check").expect("Check now");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    let status = cx.update(|_, cx| card.read(cx).status(cx));
    assert_eq!(status, UpdaterStatus::Idle);
}
