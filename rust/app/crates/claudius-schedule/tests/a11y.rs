//! The Schedule page's accessibility (U22i) through claudius-a11y's probe
//! and the keyboard, over the fixture: the roles and names
//! app/[workspaceId]/schedule/page.tsx and CronEditor.tsx give the controls
//! (Chat a `<Link>`; Refresh, "New job" / Cancel, the loops' X by its
//! `aria-label`, the job and run rows, Disable / Enable, "Run now", Delete,
//! "Refresh runs", the presets, the form's Cancel and Save; the `<h2>`s; the
//! skip banner's `role="status"`), the Tab order against the DOM's, and
//! Enter / Space pressing the focused control. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Live, Role, probe};
use claudius_gpui_theme::ThemeName;
use claudius_schedule::ScheduleData;
use claudius_schedule::fixture::{Call, DEMO_NOW, DEMO_WORKSPACE, FixtureScheduleData};
use claudius_schedule::page::{Confirm, SchedulePage};
use claudius_schedule::view::{Field, ScheduleEvent, ScheduleScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<ScheduleScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.screen.clone())
    }
}

struct Ui {
    screen: Entity<ScheduleScreen>,
    data: FixtureScheduleData,
    events: Arc<Mutex<Vec<ScheduleEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureScheduleData) -> Ui {
    probe::enable();
    let d: Arc<dyn ScheduleData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| {
                        let mut s = ScheduleScreen::new(d, cx);
                        s.set_clock(Arc::new(|| DEMO_NOW));
                        s
                    }),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1400.), px(1200.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &ScheduleEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
        });
        screen
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

fn demo(app: &mut TestAppContext) -> Ui {
    open(app, FixtureScheduleData::demo())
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

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
            self.settle();
        }
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn page<T>(&mut self, f: impl FnOnce(&SchedulePage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    /// Runs `f` on the page as a click would.
    fn act<R>(&mut self, f: impl FnOnce(&mut SchedulePage) -> R) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        f(p);
                        Vec::new()
                    },
                    cx,
                )
            });
        });
        self.settle();
    }

    /// Selects a job (and reads its runs), as a click on its row.
    fn select(&mut self, id: &str) {
        let screen = self.screen.clone();
        let id = id.to_owned();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.act(move |p| p.select(&id), cx)));
        self.settle();
    }

    fn fill(&mut self, field: Field, text: &str) {
        let screen = self.screen.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.fill(field, &text, window, cx));
        });
        self.settle();
    }

    fn events(&self) -> Vec<ScheduleEvent> {
        self.events.lock().unwrap().clone()
    }

    fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.data.calls().iter().filter(|c| f(c)).count()
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

#[track_caller]
fn heading(n: &probe::Snapshot, level: usize, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(Role::Heading), Some(name)));
    assert_eq!(n.node().level(), Some(level), "{name}");
    assert!(n.in_tree() && !n.focusable() && !n.clickable(), "{name}");
}

const CRON_LOOP: &str = "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2";
const WAKEUP: &str = "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_2";

#[test]
fn the_header_is_a_link_a_heading_and_two_buttons() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let chat = ui.find("schedule-chat-link");
    control(&chat, Role::Link, "Chat");
    assert_eq!(chat.description(), None);
    heading(&ui.find("schedule-title"), 1, "Schedule");
    control(&ui.find("schedule-refresh"), Role::Button, "Refresh");
    control(&ui.find("schedule-new"), Role::Button, "New job");
    ui.act(SchedulePage::open_form);
    // page.tsx:323: the same button, renamed while the form shows.
    control(&ui.find("schedule-new"), Role::Button, "Cancel");
}

#[test]
fn a_loop_s_cancel_is_named_by_its_aria_label_and_described_by_its_title() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let cron = ui.find(&format!("schedule-loop-cancel-{CRON_LOOP}"));
    control(&cron, Role::Button, "Ask the agent to cancel this loop");
    assert_eq!(
        cron.description(),
        Some("Ask the agent to cancel (sends a CronDelete request into the owning session)")
    );
    let wakeup = ui.find(&format!("schedule-loop-cancel-{WAKEUP}"));
    control(
        &wakeup,
        Role::Button,
        "Ask the agent to stop this self-paced loop",
    );
    assert_eq!(
        wakeup.description(),
        Some(
            "Ask the agent to stop the loop (sends a ScheduleWakeup stop request into the owning session)"
        )
    );
}

#[test]
fn the_jobs_and_the_empty_list_s_button() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let digest = ui.find("schedule-job-job-digest");
    control(&digest, Role::Button, "Daily commit digest");
    let d = digest.description().unwrap().to_owned();
    assert!(d.starts_with("on 0 9 * * 1-5 next "), "{d}");
    assert!(d.contains(" \u{b7} last "), "{d}");
    let backup = ui.find("schedule-job-job-backup");
    control(&backup, Role::Button, "Weekly notes backup");
    assert!(
        backup
            .description()
            .unwrap()
            .starts_with("off 30 18 * * 5 next \u{2014} \u{b7} last ")
    );
    let mut app = self::app();
    let mut ui = open(&mut app, FixtureScheduleData::empty());
    control(
        &ui.find("schedule-create-first"),
        Role::Button,
        "Create your first job",
    );
}

#[test]
fn a_job_s_detail_has_its_heading_its_buttons_and_its_runs() {
    let mut app = app();
    let mut ui = demo(&mut app);
    heading(&ui.find("schedule-detail-name"), 2, "Daily commit digest");
    // A plain button whose text says what a press does: no pressed state.
    let toggle = ui.find("schedule-toggle");
    control(&toggle, Role::Button, "Disable");
    assert_eq!(toggle.toggled(), None);
    control(&ui.find("schedule-run-now"), Role::Button, "Run now");
    control(&ui.find("schedule-delete"), Role::Button, "Delete");
    let refresh = ui.find("schedule-runs-refresh");
    control(&refresh, Role::Button, "Refresh runs");
    assert_eq!(refresh.description(), None);
    // A run: its status and start name it, the rest describes it.
    let run = ui.find("schedule-run-run-d3");
    assert_eq!(run.role(), Some(Role::Button));
    assert!(run.focusable() && run.clickable());
    let name = run.name().unwrap().to_owned();
    assert!(name.starts_with("success "), "{name}");
    assert_eq!(run.description(), Some("48.3s \u{b7} $0.183"));
    // The disabled job offers Enable; a live run says who watches it.
    ui.select("job-backup");
    control(&ui.find("schedule-toggle"), Role::Button, "Enable");
    heading(&ui.find("schedule-detail-name"), 2, "Weekly notes backup");
    ui.select("job-deps");
    let live = ui.find("schedule-run-run-p2");
    assert!(live.name().unwrap().starts_with("Live "));
    let d = live.description().unwrap().to_owned();
    assert!(d.starts_with("unattended "), "{d}");
}

#[test]
fn the_skip_banner_is_a_polite_status() {
    let mut app = app();
    let mut ui = demo(&mut app);
    assert!(
        ui.cx
            .update(|window, _| probe::find(window, "schedule-skip-banner"))
            .is_none()
    );
    ui.select("job-deps");
    let banner = ui.find("schedule-skip-banner");
    assert_eq!(banner.role(), Some(Role::Status));
    assert_eq!(banner.live(), Some(Live::Polite));
    // Its value: what macOS speaks (GF927).
    let name = banner.value().unwrap().to_owned();
    assert!(name.starts_with("Last run didn't start "), "{name}");
    assert!(name.contains(" \u{b7} "), "{name}");
    assert!(!banner.focusable() && !banner.clickable());
}

#[test]
fn the_form_has_its_heading_presets_and_buttons() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(SchedulePage::open_form);
    heading(&ui.find("schedule-form-title"), 2, "New scheduled job");
    for (n, name) in [(0, "Every 5 min"), (1, "Every 15 min"), (2, "Hourly")] {
        let preset = ui.find(&format!("schedule-preset-{n}"));
        control(&preset, Role::Button, name);
        // CronEditor.tsx:31: no `aria-pressed`.
        assert_eq!(preset.toggled(), None);
    }
    control(&ui.find("schedule-form-cancel"), Role::Button, "Cancel");
    // page.tsx:542: disabled until name, cron and prompt are there.
    let save = ui.find("schedule-form-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(save.disabled() && !save.focusable());
    ui.fill(Field::Name, "Nightly");
    ui.fill(Field::Prompt, "/review");
    control(&ui.find("schedule-form-save"), Role::Button, "Save");
    // The effort select is named by its `<label>`.
    let effort = ui.find("schedule-effort-select");
    assert_eq!(
        (effort.role(), effort.name()),
        (Some(Role::ComboBox), Some("Effort (optional)"))
    );
}

/// The demo page after `before`, `n` Tabs and `key` on that stop.
fn nth_stop(n: usize, key: &'static str, before: impl FnOnce(&mut Ui)) -> (TestAppContext, Ui) {
    let mut app = app();
    let mut ui = demo(&mut app);
    before(&mut ui);
    ui.tab(n);
    ui.press(key);
    (app, ui)
}

fn cancelled(ui: &Ui) -> Vec<String> {
    ui.data
        .calls()
        .iter()
        .filter_map(|c| match c {
            Call::CancelLoop { loop_id, .. } => Some(loop_id.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn tab_visits_the_header_the_loops_and_the_jobs_in_the_dom_s_order() {
    for key in ["enter", "space"] {
        // No stop yet: the key presses nothing.
        let (_app, mut ui) = nth_stop(0, key, |_| ());
        assert_eq!(ui.events(), vec![], "{key}");
        assert_eq!(ui.count(|c| *c == Call::Jobs), 1, "{key}");
        assert!(ui.page(|p| !p.creating && p.confirm.is_none()));
        // page.tsx:300 Chat, :312 Refresh, :318 New job.
        let (_app, ui) = nth_stop(1, key, |_| ());
        assert_eq!(
            ui.events(),
            vec![ScheduleEvent::Navigate("/".into())],
            "{key}"
        );
        let (_app, ui) = nth_stop(2, key, |_| ());
        assert_eq!(ui.count(|c| *c == Call::Jobs), 2, "{key}");
        let (_app, mut ui) = nth_stop(3, key, |_| ());
        assert!(ui.page(|p| p.creating), "{key}");
        // :953 each loop card is a Link opening its session, followed by :974
        // its X cancel button (3a306cbe).
        for (link_n, cancel_n, sid, id) in [
            (4, 5, "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40", "c7f2"),
            (6, 7, "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11", "toolu_2"),
            (8, 9, "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11", "toolu_3"),
        ] {
            let (_app, ui) = nth_stop(link_n, key, |_| ());
            assert_eq!(
                ui.events(),
                vec![ScheduleEvent::Navigate(format!("/?session={sid}"))],
                "{key} {link_n}"
            );
            let (_app, ui) = nth_stop(cancel_n, key, |_| ());
            assert_eq!(cancelled(&ui), [id], "{key} {cancel_n}");
        }
        // :357 the jobs.
        let (_app, mut ui) = nth_stop(10, key, |ui| ui.select("job-backup"));
        assert_eq!(
            ui.page(|p| p.active_id.clone()).as_deref(),
            Some("job-digest"),
            "{key}"
        );
        for (n, id) in [(11, "job-deps"), (12, "job-backup")] {
            let (_app, mut ui) = nth_stop(n, key, |_| ());
            assert_eq!(
                ui.page(|p| p.active_id.clone()).as_deref(),
                Some(id),
                "{key} {n}"
            );
        }
    }
}

#[test]
fn tab_goes_on_through_the_detail_s_buttons_and_runs() {
    for key in ["enter", "space"] {
        // page.tsx:584 Disable, :595 Run now, :601 Delete.
        let (_app, ui) = nth_stop(13, key, |_| ());
        assert_eq!(
            ui.data
                .calls()
                .iter()
                .filter(|c| matches!(c, Call::Patch { .. }))
                .collect::<Vec<_>>(),
            [&Call::Patch {
                id: "job-digest".into(),
                patch: json!({"enabled": false})
            }],
            "{key}"
        );
        let (_app, ui) = nth_stop(14, key, |_| ());
        assert_eq!(
            ui.count(|c| *c == Call::RunNow("job-digest".into())),
            1,
            "{key}"
        );
        let (_app, mut ui) = nth_stop(15, key, |_| ());
        assert!(
            matches!(ui.page(|p| p.confirm.clone()), Some(Confirm::Delete(_))),
            "{key}"
        );
        // :651 Refresh runs, then the runs.
        let (_app, ui) = nth_stop(16, key, |_| ());
        assert_eq!(
            ui.count(|c| *c == Call::Runs("job-digest".into())),
            2,
            "{key}"
        );
        for (n, id) in [(17, "run-d1"), (18, "run-d2"), (19, "run-d3")] {
            let (_app, mut ui) = nth_stop(n, key, |_| ());
            assert_eq!(
                ui.page(|p| p.active_run_id.clone()).as_deref(),
                Some(id),
                "{key} {n}"
            );
        }
    }
}

#[test]
fn tab_goes_through_the_form_s_fields_presets_and_buttons() {
    let form = |ui: &mut Ui| ui.act(SchedulePage::open_form);
    let cron = |ui: &mut Ui| ui.page(|p| p.form.as_ref().unwrap().fields.cron.clone());
    for key in ["enter", "space"] {
        // After the header (3), the loops (6: link + X per loop) and the jobs
        // (3): the Name and Cron fields, then CronEditor.tsx:31's presets.
        // (The first preset is the form's default cron: not told apart.)
        let (_app, mut ui) = nth_stop(17, key, form);
        assert_eq!(cron(&mut ui), "0 * * * *", "{key}");
        let (_app, mut ui) = nth_stop(16, key, form);
        assert_eq!(cron(&mut ui), "*/15 * * * *", "{key}");
        let (_app, mut ui) = nth_stop(20, key, form);
        assert_ne!(cron(&mut ui), "*/15 * * * *", "{key}");
        assert!(ui.page(|p| p.creating));
        // page.tsx:487 the prompt (21): Tab leaves the `<textarea>` as in the
        // browser, on to :496 the working directory, :508 the model and
        // :516 the effort select (22-24), then :533 Cancel.
        let (_app, mut ui) = nth_stop(25, key, form);
        assert!(ui.page(|p| !p.creating && p.form.is_none()), "{key}");
        // :540 Save is disabled: the stop after Cancel is Chat again.
        let (_app, ui) = nth_stop(26, key, form);
        assert_eq!(
            ui.events(),
            vec![ScheduleEvent::Navigate("/".into())],
            "{key}"
        );
        assert_eq!(ui.count(|c| matches!(c, Call::Create(_))), 0);
        // With the form filled it is the last stop.
        let (_app, ui) = nth_stop(26, key, |ui| {
            ui.act(SchedulePage::open_form);
            ui.fill(Field::Name, "Nightly");
            ui.fill(Field::Prompt, "/review");
        });
        assert_eq!(ui.count(|c| matches!(c, Call::Create(_))), 1, "{key}");
        assert_eq!(ui.events(), vec![]);
        // Shift-Tab leaves the prompt too, back to the last preset.
        let (_app, mut ui) = nth_stop(0, key, |ui| {
            ui.act(SchedulePage::open_form);
            ui.tab(21);
            ui.cx.simulate_keystrokes("shift-tab");
            ui.settle();
        });
        assert_ne!(cron(&mut ui), "*/5 * * * *", "{key}");
        assert_eq!(
            ui.page(|p| p.form.as_ref().unwrap().fields.prompt.clone()),
            "",
            "{key}: no indent typed"
        );
    }
    // The effort select is the stop before Cancel: Space opens its list.
    let (_app, ui) = nth_stop(24, "space", form);
    let screen = ui.screen.clone();
    assert!(ui.cx.read(|cx| screen.read(cx).effort_open()));
    // The prompt itself is the 21st: nothing is pressed there.
    let (_app, mut ui) = nth_stop(21, "enter", form);
    assert!(ui.page(|p| p.creating && p.confirm.is_none()));
    assert_eq!(ui.events(), vec![]);
    assert_eq!(cron(&mut ui), "*/5 * * * *");
}

// ---- T07b2d6a: a disabled control's place ------------------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// The focus a middle-button press on `selector` leaves: GPUI focuses a
    /// focusable element on any button's press, and only a left press
    /// clicks.
    fn press_focus(&mut self, selector: &'static str) -> Option<FocusHandle> {
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        let none = gpui::Modifiers::none();
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Middle, none);
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Middle, none);
        self.settle();
        self.focused()
    }

    /// Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.focused()
    }
}

/// The form's `<button disabled={!canSubmit}>` (page.tsx:567) is no Tab
/// stop while disabled (T07b2d6a), and `canSubmit` is false while the
/// create runs. Pressed from the keyboard, it keeps its place: the focus
/// stays on it and Shift-Tab goes back to Cancel, as from Chromium's
/// starting point (a focus no frame paints never reaches `Root`'s
/// binding). A refused create leaves it a stop again.
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    use claudius_schedule::fixture::Gate;
    let mut app = app();
    let data = FixtureScheduleData::demo();
    data.hold(Gate::Create);
    data.fail_create(Some("cron: Invalid characters, got value: x"));
    let mut ui = open(&mut app, data);
    ui.act(SchedulePage::open_form);
    let cancel = ui
        .press_focus("schedule-form-cancel")
        .expect("Cancel is focusable");
    let after = ui.tab_from(&cancel);
    assert!(
        after.is_some() && after != Some(cancel.clone()),
        "empty: Tab goes past the disabled Save"
    );
    ui.fill(Field::Name, "Nightly");
    ui.fill(Field::Prompt, "/review");
    let save = ui
        .press_focus("schedule-form-save")
        .expect("Save is focusable");
    assert_ne!(Some(save.clone()), after);
    assert_eq!(ui.tab_from(&cancel), Some(save.clone()));

    // Tab put the focus on Save: Enter creates the job.
    ui.press("enter");
    assert_eq!(ui.count(|c| matches!(c, Call::Create(_))), 1);
    let n = ui.find("schedule-form-save");
    assert_eq!(
        (n.role(), n.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(ui.count(|c| matches!(c, Call::Create(_))), 1);
    ui.cx.simulate_keystrokes("shift-tab");
    ui.settle();
    assert_eq!(
        ui.focused(),
        Some(cancel.clone()),
        "Shift-Tab goes on from it"
    );
    assert_eq!(ui.tab_from(&cancel), after, "and Tab skips it");

    // The create is refused: the form stays, and Save is a stop again.
    ui.data.release(Gate::Create);
    ui.settle();
    assert!(ui.page(|p| p.form.as_ref().is_some_and(|f| !f.submitting)));
    assert_eq!(ui.tab_from(&cancel), Some(save));
}

/// The text fields drawn, top to bottom, as the editors gpui-component
/// draws name them (U22k4, through U22h5's probe).
fn field_names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        probe::fields(window)
            .iter()
            .map(|f| f.name().unwrap_or_default().to_owned())
            .collect()
    })
}

/// The new-job form's fields are named by their `<label>`s, the cron
/// field by `CronEditor`'s, and the prompt is a multi-line field.
#[test]
fn the_form_s_fields_are_named() {
    let app = &mut app();
    let mut ui = demo(app);
    assert!(
        field_names(&mut ui.cx).is_empty(),
        "no field until the form"
    );
    ui.act(SchedulePage::open_form);
    assert_eq!(
        field_names(&mut ui.cx),
        [
            "Name",
            "Cron expression",
            "Prompt (or /slash command)",
            "Working directory",
            "Model (optional)",
        ]
    );
    let (cron, prompt) = ui.cx.update(|window, _| {
        (
            probe::field(window, "Cron expression").expect("the cron field"),
            probe::field(window, "Prompt (or /slash command)").expect("the prompt"),
        )
    });
    // CronEditor.tsx:22: the placeholder is an example, not the name.
    assert_eq!(cron.placeholder(), Some("*/5 * * * *"));
    assert_eq!(prompt.role(), Some(Role::MultilineTextInput));
}

/// Tabs until `at`'s end is the area's end: the control came into view by
/// its end (U22k2a). The steps it took.
fn tab_until_shown(
    ui: &mut Ui,
    area: gpui::Bounds<gpui::Pixels>,
    at: impl Fn(&mut Ui) -> gpui::Bounds<gpui::Pixels>,
) -> usize {
    let mut steps = 0;
    loop {
        let b = at(ui);
        if b.bottom() == area.bottom() {
            return steps;
        }
        assert!(b.bottom() > area.bottom(), "step {steps}: above the end?");
        assert!(steps < 80, "never came into view");
        ui.press("tab");
        steps += 1;
    }
}

/// page.tsx's `<aside>` (`overflow-auto`): the last job, below the fold,
/// comes into view by its end when Tab reaches it, and is the job Enter
/// then selects.
#[test]
fn tab_scrolls_the_focused_job_into_the_aside() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(|p| p.active_id = None);
    ui.cx.simulate_resize(size(px(1400.), px(260.)));
    ui.settle();
    let area = ui.cx.debug_bounds("schedule-aside").unwrap();
    let row = |ui: &mut Ui| ui.find("schedule-job-job-backup").bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, row);
    assert!(steps > 0);
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-backup"),
        "the job Tab focused"
    );
}

/// U22k2g: after scrolling past the loops so the "Durable jobs" header is
/// pinned at the aside's top, Shift-Tab back up to a job reveals it below
/// the header rather than covered by it.
#[test]
fn shift_tab_reveals_the_top_job_below_the_sticky_jobs_header() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(|p| p.active_id = None);
    // Short window so the jobs list overflows past the sticky header.
    ui.cx.simulate_resize(size(px(1400.), px(200.)));
    ui.settle();
    let area = ui.cx.debug_bounds("schedule-aside").unwrap();
    let last = |ui: &mut Ui| ui.find("schedule-job-job-backup").bounds.unwrap();
    assert!(last(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, last);
    assert!(steps > 0);

    // The header is now pinned at the aside's top, above the top job.
    let header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    assert_eq!(header.top(), area.top(), "jobs header is stuck");
    let top_job = ui.find("schedule-job-job-digest").bounds.unwrap();
    assert!(
        top_job.top() < header.bottom(),
        "top job starts above or behind the sticky header"
    );

    // Shift-Tab back up through the jobs to the first job (`job-digest`).
    // Demo has 3 jobs: `job-digest`, `job-deps`, `job-backup`.
    ui.press("shift-tab");
    let mid_header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    let mid_job = ui.find("schedule-job-job-deps").bounds.unwrap();
    assert!(
        mid_job.top() >= mid_header.bottom(),
        "middle job ({:?}) is not covered by the sticky header ({:?})",
        mid_job,
        mid_header,
    );

    ui.press("shift-tab");
    let top_header = ui.cx.debug_bounds("schedule-jobs-header").unwrap();
    let revealed = ui.find("schedule-job-job-digest").bounds.unwrap();
    assert_eq!(
        revealed.top(),
        top_header.bottom(),
        "top job is revealed directly below the jobs header"
    );
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-digest"),
        "the top job Shift-Tab focused"
    );
}

/// The runs column (`overflow-auto`): the same for a job's last run.
#[test]
fn tab_scrolls_the_focused_run_into_the_runs_list() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let runs = (0..30)
        .map(|n| {
            json!({"id": format!("run-x{n:02}"), "jobId": "job-digest",
                   "startedAt": DEMO_NOW - 60_000.0 * f64::from(n + 1),
                   "endedAt": DEMO_NOW - 60_000.0 * f64::from(n + 1) + 1_000.0,
                   "status": "success"})
        })
        .collect();
    ui.data.set_runs(runs);
    ui.select("job-deps");
    ui.select("job-digest");
    ui.cx.simulate_resize(size(px(1400.), px(400.)));
    ui.settle();
    let area = ui.cx.debug_bounds("schedule-runs").unwrap();
    let row = |ui: &mut Ui| ui.find("schedule-run-run-x29").bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, row);
    assert!(steps > 0);
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.active_run_id.clone()).as_deref(),
        Some("run-x29"),
        "the run Tab focused"
    );
}

/// The form (`overflow-auto`): its Cancel, below the fold, comes into view
/// by its end when Tab reaches it, and Enter then closes the form.
#[test]
fn tab_scrolls_the_focused_control_into_the_form() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(SchedulePage::open_form);
    ui.cx.simulate_resize(size(px(1400.), px(300.)));
    ui.settle();
    let area = ui.cx.debug_bounds("schedule-form").unwrap();
    let cancel = |ui: &mut Ui| ui.find("schedule-form-cancel").bounds.unwrap();
    assert!(cancel(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, cancel);
    assert!(steps > 0);
    ui.press("enter");
    assert!(ui.page(|p| p.form.is_none()), "the button Tab focused");
}

/// The form's "Model" (a gpui-component `Input` in its frame, U22k2c): the
/// same, and it takes what is typed.
#[test]
fn tab_scrolls_the_focused_field_into_the_form() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(SchedulePage::open_form);
    ui.cx.simulate_resize(size(px(1400.), px(300.)));
    ui.settle();
    let area = ui.cx.debug_bounds("schedule-form").unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("schedule-form-model").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    let fields = ui.page(|p| p.form.as_ref().unwrap().fields.clone());
    assert!(fields.model.ends_with('x'), "the field Tab focused");
    assert!(!fields.name.contains('x') && !fields.cwd.contains('x'));
}

/// The cron expression (CronEditor's `Input`) and the prompt (a
/// `Textarea`), each in its frame: the same, in a window that ends just
/// above the field.
#[test]
fn tab_scrolls_the_cron_and_prompt_fields_into_the_form() {
    for sel in ["cron", "prompt"] {
        let mut app = app();
        let mut ui = demo(&mut app);
        ui.act(SchedulePage::open_form);
        let id: &'static str = if sel == "cron" {
            "schedule-form-cron"
        } else {
            "schedule-form-prompt"
        };
        let frame = move |ui: &mut Ui| ui.cx.debug_bounds(id).unwrap();
        let top = frame(&mut ui).top();
        ui.cx.simulate_resize(size(px(1400.), top - px(8.)));
        ui.settle();
        let area = ui.cx.debug_bounds("schedule-form").unwrap();
        assert!(
            frame(&mut ui).top() > area.bottom(),
            "{sel}: below the fold"
        );
        let before = ui.page(|p| p.form.as_ref().unwrap().fields.clone());
        let steps = tab_until_shown(&mut ui, area, frame);
        assert!(steps > 0, "{sel}");
        ui.cx.simulate_input("x");
        ui.settle();
        let after = ui.page(|p| p.form.as_ref().unwrap().fields.clone());
        let (was, now) = if sel == "cron" {
            (&before.cron, &after.cron)
        } else {
            (&before.prompt, &after.prompt)
        };
        assert!(!was.contains('x') && now.contains('x'), "{sel}: {now:?}");
        assert_eq!(
            (&after.name, &after.cwd, &after.model),
            (&before.name, &before.cwd, &before.model),
            "{sel}: only the field Tab focused"
        );
    }
}

/// The pane, or the events in it once they are more than 60% of the window:
/// Chromium's innermost box that overflows is the stop.
#[test]
fn the_run_pane_takes_tab_and_scrolls_only_when_it_overflows() {
    for (lines, stop, other) in [
        (6, "schedule-run-pane", "schedule-transcript-pre"),
        (30, "schedule-transcript-pre", "schedule-run-pane"),
    ] {
        let mut app = app();
        let mut ui = demo(&mut app);
        ui.data.set_runs(vec![json!({
            "id": "run-long", "jobId": "job-digest", "startedAt": DEMO_NOW - 60_000.0,
            "endedAt": DEMO_NOW, "status": "success",
            "transcript": vec![json!({"type": "text", "text": "line"}); lines]
        })]);
        ui.select("job-deps");
        ui.select("job-digest");
        ui.act(|p| p.select_run("run-long"));
        for id in [stop, other] {
            assert!(!ui.find(id).focusable(), "{id}");
        }

        ui.cx.simulate_resize(size(px(1400.), px(300.)));
        ui.settle();
        assert!(!ui.find(other).focusable(), "{other}");
        let found = ui.find(stop);
        assert_eq!(found.role(), Some(Role::Group), "{stop}");
        assert!(found.focusable());

        // It follows the only run button.
        ui.tab(18);
        let top = |ui: &mut Ui| {
            let b = ui.cx.debug_bounds("schedule-transcript-lines");
            b.unwrap().top()
        };
        let before = top(&mut ui);
        ui.press("down");
        // Past the keyboard scroll's motion (U22k2d1m13).
        ui.cx
            .executor()
            .advance_clock(claudius_a11y::scroller::GLIDE);
        ui.settle();
        assert!(top(&mut ui) < before, "{stop}");
    }
}
