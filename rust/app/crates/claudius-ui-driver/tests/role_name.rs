//! Role + name and label queries on [`Drive`] (U21l): Playwright's
//! `getByRole(role, { name })` and `getByLabel(name)` over gpui-kit's test
//! observation.

#![cfg(target_os = "macos")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use claudius_ui_driver::kit::TestSupportExt as _;
use claudius_ui_driver::{Drive as _, Name, Role, app, open};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px, size,
};
use gpui_kit::component::input::{Input, InputState};

struct Form {
    search: Entity<InputState>,
    saves: usize,
    cancels: usize,
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                Input::new(&self.search)
                    .aria_label("Search settings")
                    .w(px(240.)),
            )
            .child(
                div()
                    .id("save-btn")
                    .role(Role::Button)
                    .test_support()
                    .aria_label("Save")
                    .w(px(80.))
                    .h(px(28.))
                    .on_click(cx.listener(|f, _, _, cx| {
                        f.saves += 1;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("cancel-btn")
                    .role(Role::Button)
                    .test_support()
                    .aria_label("Cancel changes")
                    .w(px(120.))
                    .h(px(28.))
                    .on_click(cx.listener(|f, _, _, cx| {
                        f.cancels += 1;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("dup-1")
                    .role(Role::Tab)
                    .test_support()
                    .aria_label("Overview")
                    .w(px(80.))
                    .h(px(24.)),
            )
            .child(
                div()
                    .id("dup-2")
                    .role(Role::Tab)
                    .test_support()
                    .aria_label("Overview")
                    .w(px(80.))
                    .h(px(24.)),
            )
    }
}

#[test]
fn role_name_and_label_queries() {
    let mut app = app();
    app.update(gpui_kit::init);
    let (form, cx) = open(&mut app, size(px(500.), px(400.)), |window, cx| Form {
        search: cx.new(|cx| InputState::new(window, cx)),
        saves: 0,
        cancels: 0,
    });

    // Exact role + name
    assert!(cx.has_role(Role::Button, "Save"));
    assert!(!cx.has_role(Role::Button, "Missing"));
    assert!(!cx.has_role(Role::Tab, "Save"));
    cx.wait_role(Role::Button, "Save", Duration::from_secs(1));
    cx.click_role(Role::Button, "Save");
    assert_eq!(cx.read(|cx| form.read(cx).saves), 1);

    // Substring and case-insensitive matchers
    assert!(cx.has_role(Role::Button, Name::contains("Cancel")));
    assert!(cx.has_role(Role::Button, Name::icase("cancel CHANGES")));
    cx.click_role(Role::Button, Name::icase("cancel"));
    assert_eq!(cx.read(|cx| form.read(cx).cancels), 1);

    // Label queries + fill_label / field_value_by_label
    assert!(cx.has_label("Search settings"));
    cx.wait_label("Search settings", Duration::from_secs(1));
    cx.fill_label("Search settings", "spellcheck");
    assert_eq!(
        cx.field_value_by_label("Search settings").as_deref(),
        Some("spellcheck")
    );
    assert_eq!(
        cx.read(|cx| form.read(cx).search.read(cx).value().to_string()),
        "spellcheck"
    );

    // role_count does not panic on multiples; strict try_role_bounds does.
    assert_eq!(cx.role_count(Role::Tab, "Overview"), 2);
    let ambig = catch_unwind(AssertUnwindSafe(|| {
        cx.try_role_bounds(Role::Tab, "Overview");
    }))
    .expect_err("ambiguous role+name panics");
    let msg = ambig.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(msg.contains("ambiguous"), "{msg}");

    // Missing role+name lists the drawn elements of that role.
    let missing = catch_unwind(AssertUnwindSafe(|| {
        cx.role_bounds(Role::Button, "Deploy");
    }))
    .expect_err("missing role+name panics");
    let msg = missing
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(
        msg.contains("Save") && msg.contains("Cancel changes"),
        "{msg}"
    );
}
