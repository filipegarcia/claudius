//! `fill` (U21d1) on real gpui-kit fields: one change with the final value
//! where `type_in` makes one per character, what the field held replaced,
//! nothing written behind the view, and the fields it refuses (not drawn,
//! no field, several, disabled, covered, read-only), each by its message.
//! macOS (CoreText, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::panic::{AssertUnwindSafe, catch_unwind};

use claudius_ui_driver::kit::TestSupportExt as _;
use claudius_ui_driver::{Drive as _, app, open};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription, TestAppContext,
    VisualTestContext, Window, div, prelude::FluentBuilder as _, px, size,
};
use gpui_kit::component::input::{
    Input, InputEvent, InputState, OtpEvent, OtpInput, OtpState, Textarea, TextareaState,
};

/// A workspace root as a person has one: 59 characters, the length U21d
/// counted 59 requests for.
const LONG_PATH: &str = "/Users/you/projects/claudius/rust/app/crates/claudius-ui-dr";

struct Form {
    name: Entity<InputState>,
    notes: Entity<TextareaState>,
    /// Drawn, but the view doesn't listen to it.
    deaf: Entity<InputState>,
    off: Entity<InputState>,
    locked: Entity<InputState>,
    /// Masked: it exposes no value.
    secret: Entity<InputState>,
    /// Read-only and masked.
    sealed: Entity<InputState>,
    under: Entity<InputState>,
    left: Entity<InputState>,
    right: Entity<InputState>,
    prompt: Entity<InputState>,
    labelled: Entity<InputState>,
    /// Each change the view heard: the field, and its value then.
    heard: Vec<(&'static str, String)>,
    /// How many of the tasks the changes spawned ran (no notify), as the
    /// workspace form's request for the root's agents.
    followed: usize,
    _subs: Vec<Subscription>,
}

impl Form {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        let mut line = |name: &'static str, value: &str, listen: bool, cx: &mut Context<Self>| {
            let value = value.to_owned();
            let i = cx.new(|cx| InputState::new(window, cx).default_value(value));
            if listen {
                subs.push(
                    cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                        if let InputEvent::Change = ev {
                            this.heard.push((name, i.read(cx).value().to_string()));
                            cx.spawn(async move |this, cx| {
                                let _ = this.update(cx, |f, _| f.followed += 1);
                            })
                            .detach();
                            cx.notify();
                        }
                    }),
                );
            }
            i
        };
        let name = line("name", "", true, cx);
        let deaf = line("deaf", "", false, cx);
        let off = line("off", "", true, cx);
        let locked = line("locked", "kept", true, cx);
        let under = line("under", "", true, cx);
        let left = line("left", "", true, cx);
        let right = line("right", "", true, cx);
        let prompt = line("prompt", "", true, cx);
        let labelled = line("labelled", "", true, cx);
        let mut masked = |name: &'static str, value: &str, cx: &mut Context<Self>| {
            let value = value.to_owned();
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .default_value(value)
            });
            subs.push(
                cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                    if let InputEvent::Change = ev {
                        this.heard.push((name, i.read(cx).value().to_string()));
                        cx.notify();
                    }
                }),
            );
            i
        };
        let secret = masked("secret", "", cx);
        let sealed = masked("sealed", "hunter2", cx);
        let notes = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        subs.push(
            cx.subscribe(&notes, |this: &mut Self, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    this.heard.push(("notes", i.read(cx).value().to_string()));
                    cx.notify();
                }
            }),
        );
        Form {
            name,
            notes,
            deaf,
            off,
            locked,
            secret,
            sealed,
            under,
            left,
            right,
            prompt,
            labelled,
            heard: Vec::new(),
            followed: 0,
            _subs: subs,
        }
    }
}

/// A field's frame, with the selector the tests name it by.
fn frame(id: &'static str) -> gpui::Div {
    div().debug_selector(move || id.into()).w(px(360.))
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(frame("fl-name").child(Input::new(&self.name)))
            .child(frame("fl-notes").child(Textarea::new(&self.notes)))
            .child(frame("fl-deaf").child(Input::new(&self.deaf)))
            .child(frame("fl-off").child(Input::new(&self.off).disabled(true)))
            .child(frame("fl-locked").child(Input::new(&self.locked).readonly(true)))
            .child(frame("fl-secret").child(Input::new(&self.secret)))
            .child(frame("fl-sealed").child(Input::new(&self.sealed).readonly(true)))
            // A field under a sheet that takes the pointer.
            .child(
                frame("fl-under")
                    .relative()
                    .child(Input::new(&self.under))
                    .child(div().absolute().inset_0().occlude()),
            )
            .child(
                frame("fl-pair")
                    .flex()
                    .child(Input::new(&self.left))
                    .child(Input::new(&self.right)),
            )
            // The composer's native selector, which `prompt-input` aliases.
            .child(frame("composer-input").child(Input::new(&self.prompt)))
            // A row whose middle is its label: the field is at its end.
            .child(
                frame("fl-labelled")
                    .flex()
                    .child(div().flex_none().w(px(280.)).h(px(24.)))
                    .child(
                        div()
                            .debug_selector(|| "fl-labelled-field".into())
                            .flex_1()
                            .child(Input::new(&self.labelled)),
                    ),
            )
            // No text field: a button gpui-kit's test support sees.
            .child(
                frame("fl-box").h(px(24.)).child(
                    div()
                        .id("fl-button")
                        .role(Role::Button)
                        .test_support()
                        .size_full(),
                ),
            )
            .children((0..2).map(|i| {
                div()
                    .debug_selector(move || format!("fl-row-{i}"))
                    .w(px(60.))
                    .h(px(12.))
            }))
            .when(false, |d| d.child(frame("fl-hidden")))
    }
}

fn form(app: &mut TestAppContext) -> (Entity<Form>, &mut VisualTestContext) {
    app.update(gpui_kit::init);
    open(app, size(px(800.), px(700.)), Form::new)
}

fn heard(f: &Entity<Form>, cx: &mut VisualTestContext) -> Vec<(&'static str, String)> {
    cx.read(|cx| f.read(cx).heard.clone())
}

/// What a line field holds, read from its state.
fn held(
    f: &Entity<Form>,
    cx: &mut VisualTestContext,
    pick: impl Fn(&Form) -> &Entity<InputState>,
) -> String {
    cx.read(|cx| pick(f.read(cx)).read(cx).value().to_string())
}

fn focused(
    f: &Entity<Form>,
    cx: &mut VisualTestContext,
    pick: impl Fn(&Form) -> &Entity<InputState>,
) -> bool {
    cx.update(|window, cx| {
        use gpui::Focusable as _;
        pick(f.read(cx)).focus_handle(cx).is_focused(window)
    })
}

/// The panic message of `f`, which must panic.
fn panic_of(f: impl FnOnce()) -> String {
    let err = catch_unwind(AssertUnwindSafe(f)).expect_err("it panics");
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_default()
}

#[test]
fn fill_sets_the_whole_value_in_one_change() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    assert_eq!(LONG_PATH.chars().count(), 59);
    cx.fill("fl-name", LONG_PATH);
    // One change, and the field held the final value when it fired.
    assert_eq!(heard(&f, cx), [("name", LONG_PATH.to_owned())]);
    assert_eq!(held(&f, cx, |f| &f.name), LONG_PATH);
    // The click focused it, as a person's would.
    assert!(focused(&f, cx, |f| &f.name));
    // Settled, as every verb: the task the change spawned has run.
    assert_eq!(cx.read(|cx| f.read(cx).followed), 1);
}

/// What `fill` is for: typing the same text is a change per character.
#[test]
fn type_in_makes_a_change_per_character() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.type_in("fl-name", LONG_PATH);
    let heard = heard(&f, cx);
    assert_eq!(heard.len(), 59);
    assert_eq!(heard[0], ("name", "/".to_owned()));
    assert_eq!(heard[58], ("name", LONG_PATH.to_owned()));
}

#[test]
fn fill_replaces_what_the_field_held() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.type_in("fl-name", "ab");
    cx.fill("fl-name", "first");
    cx.fill("fl-name", "second");
    assert_eq!(held(&f, cx, |f| &f.name), "second");
    assert_eq!(
        heard(&f, cx)[2..],
        [("name", "first".to_owned()), ("name", "second".to_owned())]
    );
    // The same value again is still one input event.
    cx.fill("fl-name", "second");
    assert_eq!(heard(&f, cx).len(), 5);
    assert_eq!(held(&f, cx, |f| &f.name), "second");
    // More than ASCII, in one change.
    cx.fill("fl-name", "caf\u{e9} \u{1f44b} \u{65e5}\u{672c}");
    assert_eq!(
        heard(&f, cx)[5..],
        [("name", "caf\u{e9} \u{1f44b} \u{65e5}\u{672c}".to_owned())]
    );
}

#[test]
fn fill_with_nothing_clears_the_field() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("fl-name", "something");
    cx.fill("fl-name", "");
    assert_eq!(held(&f, cx, |f| &f.name), "");
    assert_eq!(
        heard(&f, cx),
        [("name", "something".to_owned()), ("name", String::new())]
    );
    // Nothing to clear: no input event, but the click still focuses.
    cx.fill("fl-deaf", "x");
    cx.fill("fl-name", "");
    assert_eq!(heard(&f, cx).len(), 2);
    assert!(focused(&f, cx, |f| &f.name));
}

#[test]
fn fill_a_textarea_keeps_its_lines() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("fl-notes", "one\ntwo\n  three");
    assert_eq!(heard(&f, cx), [("notes", "one\ntwo\n  three".to_owned())]);
    cx.fill("fl-notes", "four");
    assert_eq!(
        cx.read(|cx| f.read(cx).notes.read(cx).value().to_string()),
        "four"
    );
    assert_eq!(heard(&f, cx).len(), 2);
    // A line field takes one line, as a paste into it: the break goes.
    cx.fill("fl-name", "a\nb");
    assert_eq!(heard(&f, cx)[2..], [("name", "ab".to_owned())]);
}

/// The value reaches the field and only the field: a view that doesn't
/// listen hears nothing, and the other fields keep theirs.
#[test]
fn fill_goes_through_the_field_not_behind_the_view() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("fl-name", "kept");
    cx.fill("fl-deaf", "unheard");
    assert_eq!(held(&f, cx, |f| &f.deaf), "unheard");
    assert_eq!(heard(&f, cx), [("name", "kept".to_owned())]);
    assert_eq!(held(&f, cx, |f| &f.name), "kept");
    assert!(focused(&f, cx, |f| &f.deaf) && !focused(&f, cx, |f| &f.name));
}

/// A masked field exposes no value to check; it fills all the same.
#[test]
fn fill_a_masked_field() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("fl-secret", "first");
    cx.fill("fl-secret", "hunter2");
    assert_eq!(
        heard(&f, cx),
        [
            ("secret", "first".to_owned()),
            ("secret", "hunter2".to_owned())
        ]
    );
}

/// The click lands on the field, wherever it is in the selector's element.
#[test]
fn fill_a_field_off_its_selectors_centre() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    // The row's middle is its label, not the field.
    let (row, field) = (cx.bounds("fl-labelled"), cx.bounds("fl-labelled-field"));
    assert!(!field.contains(&row.center()));
    cx.fill("fl-labelled", "found");
    assert_eq!(heard(&f, cx), [("labelled", "found".to_owned())]);
    assert!(focused(&f, cx, |f| &f.labelled));
}

#[test]
fn fill_by_a_react_test_id() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("prompt-input", "hello");
    assert_eq!(heard(&f, cx), [("prompt", "hello".to_owned())]);
}

#[test]
fn fill_panics_on_a_selector_that_is_not_drawn_as_every_verb() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    let msg = panic_of(|| cx.fill("fl-hidden", "x"));
    assert!(
        msg.starts_with("`fl-hidden` isn't drawn. Drawn now ("),
        "{msg}"
    );
    assert!(msg.contains("fl-name"), "{msg}");
    let msg = panic_of(|| cx.fill("fl-row-{n}", "x"));
    assert_eq!(
        msg,
        "`fl-row-{n}` is ambiguous: 2 elements drawn (fl-row-0, fl-row-1). \
         Name one, or ask for members()"
    );
    assert_eq!(heard(&f, cx), []);
}

#[test]
fn fill_panics_on_what_is_not_one_text_field() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    let msg = panic_of(|| cx.fill("fl-box", "x"));
    assert_eq!(
        msg,
        "`fl-box` can't be filled: no text field is drawn in it"
    );
    let msg = panic_of(|| cx.fill("fl-pair", "x"));
    assert_eq!(
        msg,
        "`fl-pair` can't be filled: 2 text fields are drawn in it. Name one"
    );
    assert_eq!(heard(&f, cx), []);
    assert_eq!(held(&f, cx, |f| &f.left), "");
    assert_eq!(held(&f, cx, |f| &f.right), "");
}

/// A field that can't be edited fails, and the field that had the focus
/// keeps its value: the text never lands in another field.
#[test]
fn fill_panics_on_a_field_that_cannot_be_edited() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("fl-name", "mine");

    // Each its own message (U21d1b): the disabled field is told by its
    // editor's disabled flag, the covered one by the click that missed it.
    for (selector, pick, why) in [
        (
            "fl-off",
            (|f| &f.off) as fn(&Form) -> &Entity<InputState>,
            "the field is disabled",
        ),
        (
            "fl-under",
            |f| &f.under,
            "the click didn't focus the field (is something drawn over it?)",
        ),
    ] {
        let msg = panic_of(|| cx.fill(selector, "x"));
        assert_eq!(msg, format!("`{selector}` can't be filled: {why}"));
        assert_eq!(held(&f, cx, pick), "");
    }
    // Neither took the focus or the text from the field that had it.
    assert!(focused(&f, cx, |f| &f.name));
    assert_eq!(held(&f, cx, |f| &f.name), "mine");

    let msg = panic_of(|| cx.fill("fl-locked", "x"));
    assert_eq!(
        msg,
        "`fl-locked` can't be filled: the field is read-only (its value is still \"kept\")"
    );
    assert_eq!(held(&f, cx, |f| &f.locked), "kept");
    // A read-only field that already holds the value has nothing to refuse.
    cx.fill("fl-locked", "kept");
    // One that exposes no value can't be told from one that took it.
    cx.fill("fl-sealed", "x");
    assert_eq!(held(&f, cx, |f| &f.sealed), "hunter2");

    assert_eq!(heard(&f, cx), [("name", "mine".to_owned())]);
    assert_eq!(held(&f, cx, |f| &f.name), "mine");
}

/// Select-all goes through the keymap, as a person's chord: with no binding
/// for it the fill stops, rather than add to what the field holds.
#[test]
fn fill_panics_when_select_all_is_not_bound() {
    let mut app = app();
    let (f, cx) = form(&mut app);
    cx.fill("fl-name", "mine");
    cx.update(|_, cx| cx.clear_key_bindings());
    let msg = panic_of(|| cx.fill("fl-name", "x"));
    assert_eq!(
        msg,
        "`fl-name` can't be filled: the field didn't take select-all (cmd-a). \
         Was `gpui_kit::init` run?"
    );
    assert_eq!(held(&f, cx, |f| &f.name), "mine");
    assert_eq!(heard(&f, cx), [("name", "mine".to_owned())]);
}

// ---------------------------------------------------------------------------
// OtpInput (U21d1c)
// ---------------------------------------------------------------------------

struct OtpForm {
    name: Entity<InputState>,
    code: Entity<OtpState>,
    masked: Entity<OtpState>,
    off: Entity<OtpState>,
    under: Entity<OtpState>,
    labelled: Entity<OtpState>,
    changes: Vec<(&'static str, String)>,
    completed: Vec<&'static str>,
    _subs: Vec<Subscription>,
}

impl OtpForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        let name = cx.new(|cx| InputState::new(window, cx));
        let mut otp = |label: &'static str, len: usize, masked: bool, cx: &mut Context<Self>| {
            let state = cx.new(|cx| OtpState::new(len, window, cx).masked(masked));
            subs.push(cx.subscribe(
                &state,
                move |this: &mut Self, s, ev: &OtpEvent, cx| match ev {
                    OtpEvent::Change => {
                        this.changes.push((label, s.read(cx).value().to_string()));
                        cx.notify();
                    }
                    OtpEvent::Complete => {
                        this.completed.push(label);
                        cx.notify();
                    }
                    OtpEvent::Focus | OtpEvent::Blur => {}
                },
            ));
            state
        };
        let code = otp("code", 6, false, cx);
        let masked = otp("masked", 4, true, cx);
        let off = otp("off", 6, false, cx);
        let under = otp("under", 6, false, cx);
        let labelled = otp("labelled", 6, false, cx);
        Self {
            name,
            code,
            masked,
            off,
            under,
            labelled,
            changes: Vec::new(),
            completed: Vec::new(),
            _subs: subs,
        }
    }
}

impl Render for OtpForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::Disableable as _;
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(frame("fl-otp-name").child(Input::new(&self.name)))
            // Default 2 groups of 3: `bounds.center()` lands in the `gap_5` between groups.
            .child(frame("fl-otp").child(OtpInput::new(&self.code)))
            .child(frame("fl-otp-masked").child(OtpInput::new(&self.masked).groups(1)))
            .child(frame("fl-otp-off").child(OtpInput::new(&self.off).disabled(true)))
            .child(
                frame("fl-otp-under")
                    .relative()
                    .child(OtpInput::new(&self.under))
                    .child(div().absolute().inset_0().occlude()),
            )
            .child(
                div()
                    .id("fl-otp-labelled")
                    .test_support()
                    .aria_label("Verification code")
                    .w(px(360.))
                    .child(OtpInput::new(&self.labelled)),
            )
    }
}

fn otp_form_bare(app: &mut TestAppContext) -> (Entity<OtpForm>, &mut VisualTestContext) {
    app.update(gpui_kit::init);
    open(app, size(px(800.), px(500.)), OtpForm::new)
}

fn otp_form_with_root(app: &mut TestAppContext) -> (Entity<OtpForm>, &mut VisualTestContext) {
    app.update(gpui_kit::init);
    let mut inner: Option<Entity<OtpForm>> = None;
    let (_, cx) = open(app, size(px(800.), px(500.)), |window, cx| {
        let view = cx.new(|cx| OtpForm::new(window, cx));
        inner = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    (inner.expect("OtpForm created"), cx)
}

fn otp_held(
    f: &Entity<OtpForm>,
    cx: &mut VisualTestContext,
    pick: impl Fn(&OtpForm) -> &Entity<OtpState>,
) -> String {
    cx.read(|cx| pick(f.read(cx)).read(cx).value().to_string())
}

fn otp_focused(
    f: &Entity<OtpForm>,
    cx: &mut VisualTestContext,
    pick: impl Fn(&OtpForm) -> &Entity<OtpState>,
) -> bool {
    cx.update(|window, cx| {
        use gpui::Focusable as _;
        pick(f.read(cx)).focus_handle(cx).is_focused(window)
    })
}

#[test]
fn fill_otp_input_without_root_fills_replaces_and_clears() {
    let mut app = app();
    let (f, cx) = otp_form_bare(&mut app);

    cx.fill("fl-otp", "123456");
    assert_eq!(otp_held(&f, cx, |f| &f.code), "123456");
    assert!(otp_focused(&f, cx, |f| &f.code));
    assert_eq!(cx.read(|cx| f.read(cx).completed.clone()), vec!["code"]);

    // Replacing an existing value clears it first.
    cx.fill("fl-otp", "654321");
    assert_eq!(otp_held(&f, cx, |f| &f.code), "654321");
    assert_eq!(
        cx.read(|cx| f.read(cx).completed.clone()),
        vec!["code", "code"]
    );

    // Partial and fullwidth digits work.
    cx.fill("fl-otp", "４２");
    assert_eq!(otp_held(&f, cx, |f| &f.code), "42");

    // Empty string clears the OTP input.
    cx.fill("fl-otp", "");
    assert_eq!(otp_held(&f, cx, |f| &f.code), "");

    // Masked OTP input fills and replaces too.
    cx.fill("fl-otp-masked", "9876");
    assert_eq!(otp_held(&f, cx, |f| &f.masked), "9876");
    cx.fill("fl-otp-masked", "11");
    assert_eq!(otp_held(&f, cx, |f| &f.masked), "11");

    // `fill_label` works on a labeled container wrapping an `OtpInput`.
    cx.fill_label("Verification code", "246810");
    assert_eq!(otp_held(&f, cx, |f| &f.labelled), "246810");
}

#[test]
fn fill_and_read_otp_input_with_root() {
    let mut app = app();
    let (f, cx) = otp_form_with_root(&mut app);

    assert_eq!(cx.field_value("fl-otp").as_deref(), Some(""));
    assert_eq!(cx.field_value("fl-otp-masked"), None);

    // Empty fill on an already-empty OTP emits no Change event.
    cx.fill("fl-otp", "");
    assert!(cx.read(|cx| f.read(cx).changes.is_empty()));

    cx.fill("fl-otp", "123456");
    assert_eq!(cx.field_value("fl-otp").as_deref(), Some("123456"));
    assert!(otp_focused(&f, cx, |f| &f.code));
    assert_eq!(cx.read(|cx| f.read(cx).completed.clone()), vec!["code"]);

    // Replacing an existing value clears the exact previous digits.
    cx.fill("fl-otp", "987654");
    assert_eq!(cx.field_value("fl-otp").as_deref(), Some("987654"));

    // Masked OTP fills and keeps `field_value` hidden (`None`).
    cx.fill("fl-otp-masked", "4321");
    assert_eq!(otp_held(&f, cx, |f| &f.masked), "4321");
    assert_eq!(cx.field_value("fl-otp-masked"), None);

    // `fill_label` and `field_value_by_label` work on a labeled OTP container.
    cx.fill_label("Verification code", "135790");
    assert_eq!(
        cx.field_value_by_label("Verification code").as_deref(),
        Some("135790")
    );
}

#[test]
fn fill_otp_panics_cleanly_on_disabled_covered_and_invalid_inputs() {
    let mut app = app();
    let (f, cx) = otp_form_with_root(&mut app);

    cx.fill("fl-otp-name", "mine");
    cx.fill("fl-otp", "1234");
    cx.fill("fl-otp-name", "mine");

    // Disabled OTP input refuses keyboard input and restores prior focus.
    let msg = panic_of(|| cx.fill("fl-otp-off", "123456"));
    assert!(msg.contains("`fl-otp-off` can't be filled"), "{msg}");
    assert!(msg.contains("disabled"), "{msg}");
    assert_eq!(otp_held(&f, cx, |f| &f.off), "");
    assert_eq!(cx.field_value("fl-otp-name").as_deref(), Some("mine"));

    // Covered OTP input cannot be focused and restores prior focus.
    let msg = panic_of(|| cx.fill("fl-otp-under", "123456"));
    assert_eq!(
        msg,
        "`fl-otp-under` can't be filled: no text field is drawn in it"
    );
    assert_eq!(otp_held(&f, cx, |f| &f.under), "");
    assert_eq!(cx.field_value("fl-otp-name").as_deref(), Some("mine"));

    // Non-digit input fails cleanly without corrupting the existing value.
    let msg = panic_of(|| cx.fill("fl-otp", "12a4"));
    assert!(msg.contains("only accepts digits"), "{msg}");
    assert_eq!(otp_held(&f, cx, |f| &f.code), "1234");

    // Over-length input fails cleanly without corrupting the existing value.
    let msg = panic_of(|| cx.fill("fl-otp", "1234567"));
    assert!(msg.contains("only holds 6"), "{msg}");
    assert_eq!(otp_held(&f, cx, |f| &f.code), "1234");
}

#[test]
fn fill_otp_without_root_panics_cleanly_on_disabled_and_invalid_inputs() {
    let mut app = app();
    let (f, cx) = otp_form_bare(&mut app);

    cx.fill("fl-otp-name", "mine");

    let msg = panic_of(|| cx.fill("fl-otp-off", "123456"));
    assert!(msg.contains("`fl-otp-off` can't be filled"), "{msg}");
    assert!(msg.contains("disabled"), "{msg}");
    assert_eq!(otp_held(&f, cx, |f| &f.off), "");
    assert_eq!(
        cx.read(|cx| f.read(cx).name.read(cx).value().to_string()),
        "mine"
    );

    let msg = panic_of(|| cx.fill("fl-otp", "12a4"));
    assert!(msg.contains("only accepts digits"), "{msg}");

    let msg = panic_of(|| cx.fill("fl-otp", "1234567"));
    assert!(msg.contains("rejected '7' at position 6"), "{msg}");
}
