//! Drawn-text queries (`drawn_text`, `drawn_texts`, `contains_text`) and
//! `field_value` (U21d2): proves the driver reads real painted/observed
//! output rather than model fields, clears stale text across frames,
//! excludes alt text and clipped/offscreen text, handles families and
//! aliases, and fails cleanly on missing/hidden/ambiguous selectors.
//! macOS (CoreText, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use claudius_ui_driver::kit::TestTextExt as _;
use claudius_ui_driver::{Drive as _, app, open};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::text::TextView;

struct Fixture {
    /// Model text that deliberately diverges from what the view draws.
    model_status: String,
    /// What the view actually paints.
    drawn_label: String,
    drawn_custom: String,
    drawn_markdown: String,
    /// Whether the transient badge is drawn.
    show_transient: bool,
    /// How many `tx-row-{n}` family members are drawn.
    rows: usize,
    /// Updated asynchronously on the test clock.
    async_banner: String,
    /// Observed text fields for `field_value`.
    input: Entity<InputState>,
    textarea: Entity<TextareaState>,
    secret: Entity<InputState>,
    pair_a: Entity<InputState>,
    pair_b: Entity<InputState>,
}

impl Fixture {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value("initial"));
        let textarea = cx.new(|cx| TextareaState::new(window, cx).rows(2));
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .default_value("hunter2")
        });
        let pair_a = cx.new(|cx| InputState::new(window, cx));
        let pair_b = cx.new(|cx| InputState::new(window, cx));

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |f, cx| {
                f.async_banner = "Ready".into();
                cx.notify();
            });
        })
        .detach();

        Fixture {
            model_status: "model-only-secret".into(),
            drawn_label: "drawn-label-v1".into(),
            drawn_custom: "drawn-custom-v1".into(),
            drawn_markdown: "drawn-md-v1".into(),
            show_transient: true,
            rows: 2,
            async_banner: "Loading...".into(),
            input,
            textarea,
            secret,
            pair_a,
            pair_b,
        }
    }
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .size_full()
            // 1. Divergent views: model holds `model_status`, view draws `drawn_*`.
            .child(
                div()
                    .debug_selector(|| "tx-label".into())
                    .h(px(24.))
                    .child(Label::new(self.drawn_label.clone())),
            )
            .child(
                div()
                    .debug_selector(|| "tx-custom".into())
                    .h(px(24.))
                    .test_text(self.drawn_custom.clone())
                    .child(self.drawn_custom.clone()),
            )
            .child(
                div()
                    .debug_selector(|| "tx-markdown".into())
                    .h(px(24.))
                    .child(TextView::markdown("tx-md-id", self.drawn_markdown.clone())),
            )
            // 2. Multi-chunk container + sibling isolation + nested empty child.
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(
                        div()
                            .debug_selector(|| "tx-card".into())
                            .flex()
                            .flex_col()
                            .w(px(160.))
                            .child(Label::new("First"))
                            .child(div().test_text("Second").child("Second"))
                            .child(Label::new("Third")),
                    )
                    .child(
                        div()
                            .debug_selector(|| "tx-sibling".into())
                            .w(px(120.))
                            .child(Label::new("Neighbour")),
                    ),
            )
            // Outer text must not be attributed to an empty inner child positioned away from outer's centre.
            .child(
                div()
                    .debug_selector(|| "tx-outer".into())
                    .w(px(240.))
                    .h(px(60.))
                    .test_text("Outer caption")
                    .child(
                        div()
                            .debug_selector(|| "tx-inner-empty".into())
                            .w(px(20.))
                            .h(px(20.)),
                    ),
            )
            // 3. Alt text (excluded) & clipped/offscreen text (excluded).
            .child(
                div()
                    .debug_selector(|| "tx-alt".into())
                    .h(px(24.))
                    .test_alt_text("Avatar description")
                    .child("img"),
            )
            .child(
                div()
                    .debug_selector(|| "tx-clipped".into())
                    .w(px(100.))
                    .h(px(20.))
                    .overflow_hidden()
                    .child(
                        div()
                            .mt(px(200.))
                            .h(px(20.))
                            .child(Label::new("Clipped away")),
                    ),
            )
            // 4. Transient element inside a container.
            .child(
                div()
                    .debug_selector(|| "tx-tray".into())
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .h(px(24.))
                    .child(Label::new("Permanent"))
                    .when(self.show_transient, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "tx-transient".into())
                                .child(Label::new("Transient")),
                        )
                    }),
            )
            // 5. Family members (`tx-row-{n}`).
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .children((0..self.rows).map(|i| {
                        div()
                            .debug_selector(move || format!("tx-row-{i}"))
                            .w(px(80.))
                            .h(px(20.))
                            .child(Label::new(format!("Row {i}")))
                    })),
            )
            // 6. React alias target (`prompt-send` -> `composer-send`).
            .child(
                div()
                    .debug_selector(|| "composer-send".into())
                    .h(px(24.))
                    .child(Label::new("Send")),
            )
            // 7. Async banner for `wait_until`.
            .child(
                div()
                    .debug_selector(|| "tx-async".into())
                    .h(px(24.))
                    .child(Label::new(self.async_banner.clone())),
            )
            // 8. Text fields for `field_value`.
            .child(
                div()
                    .debug_selector(|| "tx-input".into())
                    .w(px(200.))
                    .child(Input::new(&self.input)),
            )
            .child(
                div()
                    .debug_selector(|| "tx-textarea".into())
                    .w(px(200.))
                    .child(Textarea::new(&self.textarea)),
            )
            .child(
                div()
                    .debug_selector(|| "tx-secret".into())
                    .w(px(200.))
                    .child(Input::new(&self.secret)),
            )
            .child(
                div()
                    .debug_selector(|| "tx-pair".into())
                    .w(px(200.))
                    .flex()
                    .flex_col()
                    .child(Input::new(&self.pair_a))
                    .child(Input::new(&self.pair_b)),
            )
    }
}

fn mount(app: &mut TestAppContext) -> (Entity<Fixture>, &mut VisualTestContext) {
    app.update(gpui_kit::init);
    open(app, size(px(600.), px(700.)), Fixture::new)
}

fn panic_msg(f: impl FnOnce()) -> String {
    let err = catch_unwind(AssertUnwindSafe(f)).expect_err("expected panic");
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_default()
}

#[test]
fn drawn_text_observes_painted_output_not_model() {
    let mut app = app();
    let (view, cx) = mount(&mut app);

    // Model says one thing, view paints another.
    assert_eq!(
        cx.read(|cx| view.read(cx).model_status.clone()),
        "model-only-secret"
    );
    assert_eq!(cx.drawn_text("tx-label"), "drawn-label-v1");
    assert_eq!(cx.drawn_text("tx-custom"), "drawn-custom-v1");
    assert_eq!(cx.drawn_text("tx-markdown"), "drawn-md-v1");
    assert!(!cx.contains_text("tx-label", "model-only-secret"));
    assert!(cx.contains_text("tx-label", "label-v1"));
    assert!(cx.contains_text("tx-markdown", "md-v1"));

    // Updating painted text replaces the previous frame's snapshots (no stale accumulation).
    cx.update(|_, cx| {
        view.update(cx, |f, cx| {
            f.drawn_label = "drawn-label-v2".into();
            f.drawn_custom = "drawn-custom-v2".into();
            f.drawn_markdown = "drawn-md-v2".into();
            cx.notify();
        });
    });
    cx.settle();

    assert_eq!(cx.drawn_texts("tx-label"), vec!["drawn-label-v2"]);
    assert_eq!(cx.drawn_texts("tx-custom"), vec!["drawn-custom-v2"]);
    assert_eq!(cx.drawn_texts("tx-markdown"), vec!["drawn-md-v2"]);
    assert!(!cx.contains_text("tx-label", "v1"));
    assert!(!cx.contains_text("tx-custom", "v1"));
    assert!(!cx.contains_text("tx-markdown", "v1"));
}

#[test]
fn drawn_texts_returns_chunks_in_paint_order_and_isolates_siblings() {
    let mut app = app();
    let (_, cx) = mount(&mut app);

    assert_eq!(cx.drawn_texts("tx-card"), vec!["First", "Second", "Third"]);
    assert_eq!(cx.drawn_text("tx-card"), "First\nSecond\nThird");
    assert!(cx.contains_text("tx-card", "Second"));
    assert!(!cx.contains_text("tx-card", "Neighbour"));
    assert_eq!(cx.drawn_text("tx-sibling"), "Neighbour");

    // Outer container's text is not attributed to an empty inner child.
    assert_eq!(cx.drawn_text("tx-outer"), "Outer caption");
    assert_eq!(cx.drawn_text("tx-inner-empty"), "");
}

#[test]
fn alt_text_and_clipped_offscreen_text_are_excluded() {
    let mut app = app();
    let (_, cx) = mount(&mut app);

    assert_eq!(cx.drawn_text("tx-alt"), "");
    assert_eq!(cx.drawn_text("tx-clipped"), "");
}

#[test]
fn hidden_missing_and_ambiguous_selectors_fail_cleanly() {
    let mut app = app();
    let (view, cx) = mount(&mut app);

    assert_eq!(cx.drawn_text("tx-transient"), "Transient");
    assert_eq!(cx.drawn_texts("tx-tray"), vec!["Permanent", "Transient"]);

    // Hide the transient element: direct query panics, parent no longer sees its text.
    cx.update(|_, cx| {
        view.update(cx, |f, cx| {
            f.show_transient = false;
            cx.notify();
        });
    });
    cx.settle();

    assert_eq!(cx.drawn_texts("tx-tray"), vec!["Permanent"]);
    assert!(!cx.contains_text("tx-tray", "Transient"));
    let msg = panic_msg(|| {
        let _ = cx.drawn_text("tx-transient");
    });
    assert!(
        msg.contains("`tx-transient` isn't drawn") && msg.contains("Drawn now"),
        "{msg}"
    );

    // Ambiguous family panics listing members.
    let msg = panic_msg(|| {
        let _ = cx.drawn_text("tx-row-{n}");
    });
    assert!(
        msg.contains("`tx-row-{n}` is ambiguous")
            && msg.contains("tx-row-0")
            && msg.contains("tx-row-1"),
        "{msg}"
    );

    // Single family member succeeds.
    cx.update(|_, cx| {
        view.update(cx, |f, cx| {
            f.rows = 1;
            cx.notify();
        });
    });
    cx.settle();
    assert_eq!(cx.drawn_text("tx-row-{n}"), "Row 0");

    // React alias resolves cleanly.
    assert_eq!(cx.drawn_text("prompt-send"), "Send");
    assert!(cx.contains_text("prompt-send", "Send"));
}

#[test]
fn wait_until_observes_async_drawn_text_change() {
    let mut app = app();
    let (_, cx) = mount(&mut app);

    assert_eq!(cx.drawn_text("tx-async"), "Loading...");
    cx.wait_until("async banner", Duration::from_secs(2), |cx| {
        cx.contains_text("tx-async", "Ready")
    });
    assert_eq!(cx.drawn_text("tx-async"), "Ready");
}

#[test]
fn field_value_reads_input_textarea_and_refuses_invalid() {
    let mut app = app();
    let (_, cx) = mount(&mut app);

    assert_eq!(cx.field_value("tx-input").as_deref(), Some("initial"));
    cx.fill("tx-input", "updated");
    assert_eq!(cx.field_value("tx-input").as_deref(), Some("updated"));

    cx.fill("tx-textarea", "line 1\nline 2");
    assert_eq!(
        cx.field_value("tx-textarea").as_deref(),
        Some("line 1\nline 2")
    );

    // Masked password field exposes no value.
    assert_eq!(cx.field_value("tx-secret"), None);

    // Non-field, multi-field, and missing selectors panic cleanly.
    let msg = panic_msg(|| {
        let _ = cx.field_value("tx-label");
    });
    assert!(
        msg.contains("`tx-label` can't be read: no text field is drawn in it"),
        "{msg}"
    );

    let msg = panic_msg(|| {
        let _ = cx.field_value("tx-pair");
    });
    assert!(
        msg.contains("`tx-pair` can't be read: 2 text fields are drawn in it"),
        "{msg}"
    );

    let msg = panic_msg(|| {
        let _ = cx.field_value("tx-missing");
    });
    assert!(msg.contains("`tx-missing` isn't drawn"), "{msg}");
}
