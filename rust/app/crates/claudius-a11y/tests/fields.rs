//! The probe's text fields (U22h5): a gpui-component `Input` / `Textarea`
//! drawn in a headless window is read back with its role, its accessible
//! name (its `aria_label`, else its placeholder), its placeholder and its
//! value, through gpui-base's own test observation.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};

struct Form {
    name: Entity<InputState>,
    search: Entity<InputState>,
    notes: Entity<TextareaState>,
    /// A second field with the first one's name.
    twin: bool,
    /// Whether the fields are drawn.
    shown: bool,
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().when(self.shown, |d| {
            d.child(Input::new(&self.name).aria_label("Your name"))
                // No label of its own: its placeholder names it.
                .child(Input::new(&self.search))
                .child(Textarea::new(&self.notes).aria_label("Notes"))
                .when(self.twin, |d| {
                    d.child(Input::new(&self.search).aria_label("Your name"))
                })
        })
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, twin: bool) -> (Entity<Form>, VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, form) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Form {
                    name: cx.new(|cx| InputState::new(window, cx).placeholder("First and last")),
                    search: cx.new(|cx| InputState::new(window, cx).placeholder("Search…")),
                    notes: cx.new(|cx| TextareaState::new(window, cx).rows(3)),
                    twin,
                    shown: true,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(400.)));
    settle(&mut cx);
    (form, cx)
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

#[test]
fn a_field_is_named_by_its_aria_label_else_by_its_placeholder() {
    let mut app = app();
    let (_, mut cx) = open(&mut app, false);
    let fields = cx.update(|window, _| probe::fields(window));
    let seen: Vec<_> = fields
        .iter()
        .map(|f| (f.role(), f.name(), f.placeholder()))
        .collect();
    assert_eq!(
        seen,
        [
            (
                Some(Role::TextInput),
                Some("Your name"),
                Some("First and last")
            ),
            (Some(Role::TextInput), Some("Search…"), Some("Search…")),
            (Some(Role::MultilineTextInput), Some("Notes"), None),
        ],
        "top to bottom"
    );
    // Each is the editor gpui-base draws, where it was laid out.
    for f in &fields {
        assert_eq!(f.path.last().map(String::as_str), Some("input-state"));
        assert!(f.bounds.size.width > px(0.) && f.bounds.size.height > px(0.));
    }
    assert!(fields[0].bounds.top() < fields[1].bounds.top());
}

#[test]
fn a_field_is_found_by_its_name() {
    let mut app = app();
    let (_, mut cx) = open(&mut app, false);
    let (notes, search, by_placeholder, missing) = cx.update(|window, _| {
        (
            probe::field(window, "Notes"),
            probe::field(window, "Search…"),
            // A labelled field isn't known by its placeholder.
            probe::field(window, "First and last"),
            probe::field(window, "Nothing"),
        )
    });
    assert_eq!(
        notes.expect("the textarea").role(),
        Some(Role::MultilineTextInput)
    );
    assert_eq!(
        search.expect("the search field").role(),
        Some(Role::TextInput)
    );
    assert!(by_placeholder.is_none());
    assert!(missing.is_none());
}

#[test]
fn a_name_two_fields_share_is_refused() {
    let mut app = app();
    let (_, mut cx) = open(&mut app, true);
    let (count, ambiguous) = cx.update(|window, _| {
        (
            probe::fields(window)
                .iter()
                .filter(|f| f.name() == Some("Your name"))
                .count(),
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                probe::field(window, "Your name")
            }))
            .is_err(),
        )
    });
    assert_eq!(count, 2);
    assert!(ambiguous, "field refuses an ambiguous name");
}

#[test]
fn a_field_carries_its_text_and_is_gone_when_no_longer_drawn() {
    let mut app = app();
    let (form, mut cx) = open(&mut app, false);
    let value = |cx: &mut VisualTestContext| {
        cx.update(|window, _| {
            probe::field(window, "Your name").map(|f| f.value().map(str::to_owned))
        })
    };
    assert_eq!(value(&mut cx), Some(Some(String::new())));
    cx.update(|window, cx| {
        let name = form.read(cx).name.clone();
        name.update(cx, |state, cx| state.set_value("Ada", window, cx));
    });
    settle(&mut cx);
    assert_eq!(value(&mut cx), Some(Some("Ada".to_owned())));

    form.update(&mut cx, |form, cx| {
        form.shown = false;
        cx.notify();
    });
    settle(&mut cx);
    assert_eq!(value(&mut cx), None);
    assert!(cx.update(|window, _| probe::fields(window)).is_empty());
}
