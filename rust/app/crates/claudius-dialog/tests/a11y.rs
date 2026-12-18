//! The dialog's accessibility (U22h) through claudius-a11y's probe: the card
//! is a modal AlertDialog (`alert()`, `confirm()`) or Dialog (`prompt()`)
//! named by its message, Cancel and OK are focusable, clickable Buttons, and
//! Tab under gpui-kit's `Root` stays on the dialog's controls. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role, probe};
use claudius_dialog::{Ids, Modal, ModalSpec, PageDialog, Spec, sync, sync_modal};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;

struct Host {
    focus: FocusHandle,
    /// A tab stop on the page, behind the dialog.
    button: FocusHandle,
    pending: Option<Spec>,
    dialog: Option<PageDialog>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        sync(&mut self.dialog, self.pending.clone(), window, cx);
        let dialog = self.dialog.as_ref().map(|d| {
            d.render(ThemeName::Dark, cx, |host: &mut Host, _, _, cx| {
                host.pending = None;
                cx.notify();
            })
        });
        div()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .child(
                div()
                    .id("page-button")
                    .track_focus(&self.button)
                    .w(px(80.))
                    .h(px(24.)),
            )
            .children(dialog)
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    button: cx.focus_handle().tab_stop(true),
                    pending: None,
                    dialog: None,
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(600.)));
    let mut ui = Ui { host, cx };
    ui.cx.update(|window, cx| {
        let focus = ui.host.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    ui.settle();
    ui
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

    fn show(&mut self, spec: Spec) {
        self.host.update(&mut self.cx, |h, cx| {
            h.pending = Some(spec);
            cx.notify();
        });
        self.settle();
    }

    fn find(&mut self, id: &str) -> Option<probe::Snapshot> {
        self.cx.update(|window, _| probe::find(window, id))
    }

    fn page_focused(&mut self) -> bool {
        let button = self.host.read_with(&self.cx, |h, _| h.button.clone());
        self.cx.update(|window, _| button.is_focused(window))
    }
}

#[test]
fn alert_and_confirm_are_modal_alert_dialogs_named_by_their_message() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::alert("Saved.", Ids::page("page", "alert")));
    let card = ui.find("page-alert").expect("the card");
    assert_eq!(card.role(), Some(Role::AlertDialog));
    assert_eq!(card.name(), Some("Saved."));
    assert!(card.modal());
    let ok = ui.find("page-alert-ok").expect("OK");
    assert_eq!((ok.role(), ok.name()), (Some(Role::Button), Some("OK")));
    assert!(ok.focusable() && ok.clickable());
    assert!(
        ui.find("page-alert-cancel").is_none(),
        "alert() has OK only"
    );
    ui.show(Spec::confirm("Delete it?", Ids::page("page", "confirm")));
    let card = ui.find("page-confirm").expect("the card");
    assert_eq!(card.role(), Some(Role::AlertDialog));
    assert_eq!(card.name(), Some("Delete it?"));
    assert!(card.modal());
    let cancel = ui.find("page-confirm-cancel").expect("Cancel");
    assert_eq!(
        (cancel.role(), cancel.name()),
        (Some(Role::Button), Some("Cancel"))
    );
    assert!(cancel.focusable() && cancel.clickable());
}

#[test]
fn prompt_is_a_modal_dialog_named_by_its_message() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt(
        "New name",
        "draft",
        Ids::page("page", "prompt"),
    ));
    let card = ui.find("page-prompt").expect("the card");
    assert_eq!(card.role(), Some(Role::Dialog));
    assert_eq!(card.name(), Some("New name"));
    assert!(card.modal());
    for (id, name) in [("page-prompt-cancel", "Cancel"), ("page-prompt-ok", "OK")] {
        let b = ui.find(id).expect(id);
        assert_eq!((b.role(), b.name()), (Some(Role::Button), Some(name)));
    }
}

#[test]
fn tab_never_reaches_the_page_behind_the_dialog() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.show(Spec::prompt(
        "New name",
        "draft",
        Ids::page("page", "prompt"),
    ));
    for key in [
        "tab",
        "tab",
        "tab",
        "tab",
        "shift-tab",
        "shift-tab",
        "shift-tab",
    ] {
        ui.cx.simulate_keystrokes(key);
        ui.settle();
        assert!(!ui.page_focused(), "{key}");
        let host = ui.host.clone();
        let in_dialog = ui.cx.update(|window, cx| {
            host.read(cx)
                .dialog
                .as_ref()
                .is_some_and(|d| d.has_focus(window, cx))
        });
        assert!(in_dialog, "{key}: on the dialog's controls");
    }
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    let focus = ui.host.read_with(&ui.cx, |h, _| h.focus.clone());
    assert!(
        ui.cx.update(|window, _| focus.is_focused(window)),
        "Escape gives the focus back"
    );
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

/// `prompt()`'s field is named by the message, as the card is (U22h's
/// mutant G6), and holds the default text.
#[test]
fn the_prompt_s_field_is_named() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert!(
        field_names(&mut ui.cx).is_empty(),
        "no field until it shows"
    );
    ui.show(Spec::prompt(
        "New name",
        "draft",
        Ids::page("page", "prompt"),
    ));
    assert_eq!(field_names(&mut ui.cx), ["New name"]);
    let field = ui
        .cx
        .update(|window, _| probe::field(window, "New name"))
        .expect("the prompt's field");
    assert_eq!(field.role(), Some(Role::TextInput));
    assert_eq!(field.value(), Some("draft"));
}

struct ModalHost {
    focus: FocusHandle,
    page_button: FocusHandle,
    open: bool,
    modal: Option<Modal>,
    closes: usize,
}

impl Render for ModalHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let want = self.open.then(|| ModalSpec {
            backdrop: "custom-backdrop".into(),
            card: "custom-card".into(),
            label: None,
            stops: 2,
            max_width: 448,
            priority: Some(1),
            dismiss_on_backdrop: true,
            window_anchored: true,
        });
        sync_modal(&mut self.modal, want, window, cx);
        let modal = self.modal.as_ref().map(|m| {
            let body = div()
                .child(
                    div()
                        .id("custom-cancel")
                        .pressable(Role::Button, "Cancel", ThemeName::Dark)
                        .track_focus(m.stop(0))
                        .on_click(cx.listener(|h, _, _, cx| {
                            h.open = false;
                            h.closes += 1;
                            cx.notify();
                        }))
                        .child("Cancel")
                        .a11y(),
                )
                .child(
                    div()
                        .id("custom-ok")
                        .pressable(Role::Button, "Confirm", ThemeName::Dark)
                        .track_focus(m.stop(1))
                        .on_click(cx.listener(|h, _, _, cx| {
                            h.open = false;
                            h.closes += 1;
                            cx.notify();
                        }))
                        .child("Confirm")
                        .a11y(),
                )
                .into_any_element();
            m.render(ThemeName::Dark, body, window, cx, |h, _, cx| {
                h.open = false;
                h.closes += 1;
                cx.notify();
            })
        });
        div()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .child(
                div()
                    .id("behind-page-button")
                    .track_focus(&self.page_button)
                    .w(px(80.))
                    .h(px(24.)),
            )
            .children(modal)
    }
}

#[test]
fn custom_modal_traps_focus_has_aria_modal_and_closes_on_escape_or_backdrop() {
    let app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| ModalHost {
                    focus: cx.focus_handle(),
                    page_button: cx.focus_handle().tab_stop(true),
                    open: false,
                    modal: None,
                    closes: 0,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(900.), px(600.)));
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    };
    cx.update(|window, cx| {
        let f = host.read(cx).focus.clone();
        window.focus(&f, cx);
    });
    settle(&mut cx);

    // Open the custom modal.
    host.update(&mut cx, |h, cx| {
        h.open = true;
        cx.notify();
    });
    settle(&mut cx);

    let card = cx
        .update(|window, _| probe::find(window, "custom-card"))
        .expect("custom-card");
    assert_eq!(card.role(), Some(Role::Dialog));
    assert!(card.modal(), "aria-modal");
    assert_eq!(card.name(), None);
    assert!(!card.focusable(), "card is not a tab stop");

    // Tab and Shift-Tab stay inside the modal and never reach page_button.
    for key in ["tab", "tab", "tab", "shift-tab", "shift-tab"] {
        cx.simulate_keystrokes(key);
        settle(&mut cx);
        let (in_modal, on_page) = cx.update(|window, cx| {
            let h = host.read(cx);
            (
                h.modal.as_ref().is_some_and(|m| m.has_focus(window, cx)),
                h.page_button.is_focused(window),
            )
        });
        assert!(!on_page, "{key}: page behind modal not focused");
        assert!(in_modal, "{key}: focus stays in modal");
    }

    // Escape closes and restores focus.
    cx.simulate_keystrokes("escape");
    settle(&mut cx);
    assert_eq!(host.read_with(&cx, |h, _| h.closes), 1);
    let restored = cx.update(|window, cx| host.read(cx).focus.is_focused(window));
    assert!(restored, "Escape restores focus");

    // Reopen and verify backdrop click closes while clicking inside does not.
    host.update(&mut cx, |h, cx| {
        h.open = true;
        cx.notify();
    });
    settle(&mut cx);
    let card_b = cx.debug_bounds("custom-card").unwrap();
    cx.simulate_click(card_b.origin + point(px(4.), px(4.)), Modifiers::none());
    settle(&mut cx);
    assert!(host.read_with(&cx, |h, _| h.open), "card click keeps open");

    let backdrop_b = cx.debug_bounds("custom-backdrop").unwrap();
    cx.simulate_click(backdrop_b.origin + point(px(4.), px(4.)), Modifiers::none());
    settle(&mut cx);
    assert!(!host.read_with(&cx, |h, _| h.open), "backdrop click closes");
    assert_eq!(host.read_with(&cx, |h, _| h.closes), 2);
}
