//! gpui-kit's test API through the driver's `kit` re-export: an element
//! registered with `.test_support()` is found and clicked by its id, by its
//! accessible label and by its AccessKit role; a missing id panics listing
//! the registered paths.

use std::panic::{AssertUnwindSafe, catch_unwind};

use claudius_ui_driver::kit::{TestQueryExt as _, TestSupportExt as _, TestWindowExt as _};
use claudius_ui_driver::{Drive as _, app, open};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, size,
};

struct Panel {
    saves: usize,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(
                div()
                    .id("save")
                    .role(Role::Button)
                    .test_support()
                    .aria_label("Save")
                    .debug_selector(|| "kit-save".into())
                    .w(px(80.))
                    .h(px(24.))
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.saves += 1;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("status")
                    .role(Role::Status)
                    .test_support()
                    .aria_label(format!("Saved {}", self.saves))
                    .child(format!("Saved {}", self.saves)),
            )
    }
}

#[test]
fn role_and_label_queries_on_test_support_elements() {
    let mut app = app();
    app.update(gpui_kit::init);
    let (panel, cx) = open(&mut app, size(px(400.), px(300.)), |_, _| Panel {
        saves: 0,
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find_by_label("Save").role(), Some(Role::Button));
        assert_eq!(window.find_all_by_role(Role::Button).len(), 1);
        assert_eq!(window.find("status").label(), Some("Saved 0"));
        window.click("save", cx);
        assert_eq!(window.find("status").label(), Some("Saved 1"));
    });
    // The driver's selector on the same element.
    cx.click("kit-save");
    assert_eq!(cx.read(|cx| panel.read(cx).saves), 2);
    let msg = cx.update(|window, _| {
        catch_unwind(AssertUnwindSafe(|| {
            window.find("missing");
        }))
        .expect_err("a missing id panics")
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default()
    });
    assert!(msg.contains("save") && msg.contains("status"), "{msg}");
}
