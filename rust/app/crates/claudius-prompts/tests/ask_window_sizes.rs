//! The question card in small and large windows (GF580): the question and
//! its options scroll in the card, the header and footer stay in it, and a
//! click acts only on what is drawn under the pointer. macOS (CoreText).

#![cfg(target_os = "macos")]

mod cards;

use cards::{Ask, Ui, app, open_ask};
use claudius_prompts::ask::Working;
use claudius_prompts::view::AskView;
use gpui::{Entity, point, px};
use serde_json::{Value, json};

const TWO_LINES: &str = "This choice needs a longer explanation, one that takes more than a \
                         single line of small text in a card of an ordinary width, to be clear.";

fn question(header: &str, preview: bool) -> Value {
    let options: Vec<Value> = ["Alpha", "Beta", "Gamma", "Delta"]
        .iter()
        .map(|l| {
            let mut o = json!({ "label": l, "description": TWO_LINES });
            if preview {
                o["preview"] = json!(format!("preview of {l}"));
            }
            o
        })
        .collect();
    json!({
        "question": format!("What should {header} do?"),
        "header": header,
        "options": options,
        "multiSelect": false
    })
}

const CASES: [(f32, f32, bool); 5] = [
    (800., 600., false),
    (480., 420., false),
    (480., 420., true),
    (1280., 820., true),
    (1000., 420., true),
];

fn working(ui: &mut Ui, v: &Entity<AskView>) -> Vec<Working> {
    ui.cx.read(|cx| v.read(cx).form().working.clone())
}

fn picked(l: &str) -> Working {
    Working {
        selected_labels: vec![l.into()],
        ..Default::default()
    }
}

/// The header's buttons and the footer's are in the card and the window.
#[track_caller]
fn frame_is_whole(ui: &mut Ui, buttons: &[&str]) {
    for s in buttons {
        assert!(ui.inside(s, "ask-user-question"), "{s} leaves the card");
        assert!(ui.in_window(s), "{s} leaves the window");
    }
    let (body, footer) = (ui.bounds("ask-body"), ui.bounds("ask-footer"));
    assert!(
        body.bottom() <= footer.top() + px(0.6),
        "{body:?} {footer:?}"
    );
}

#[test]
fn the_wheel_and_tab_reach_every_option() {
    for how in [Ask::Live, Ask::Reopened] {
        for (w, h, preview) in CASES {
            let at = format!("{how:?} {w}x{h} preview {preview}");
            let mut a = app();
            let (mut ui, v) = open_ask(&mut a, how, &json!([question("One", preview)]), w, h);
            frame_is_whole(&mut ui, &["ask-cancel", "ask-submit", "ask-hint"]);

            // The wheel, down to "Other" and back up, 30 px at a time.
            let rows = [
                "ask-option-0",
                "ask-option-1",
                "ask-option-2",
                "ask-option-3",
                "ask-option-other",
            ];
            let mut seen = [false; 5];
            for _ in 0..60 {
                for (i, r) in rows.iter().enumerate() {
                    seen[i] |= ui.inside(r, "ask-options");
                }
                ui.wheel("ask-options", 0., -30.);
            }
            assert_eq!(seen, [true; 5], "{at}: the wheel shows every row");
            ui.click("ask-option-3");
            assert_eq!(working(&mut ui, &v), [picked("Delta")], "{at}");
            for _ in 0..60 {
                ui.wheel("ask-options", 0., 30.);
            }
            assert!(ui.inside("ask-question", "ask-options"), "{at}: back up");
            ui.click("ask-option-0");
            assert_eq!(working(&mut ui, &v), [picked("Alpha")], "{at}");

            // Tab, from the top.
            for (i, r) in rows.iter().enumerate().take(4) {
                let row = ui
                    .cx
                    .read(|cx| v.read(cx).option_handle(i).cloned())
                    .unwrap();
                ui.tab_to(&row);
                assert!(ui.inside(r, "ask-options"), "{at}: Tab shows {r}");
            }
            let other = ui.cx.read(|cx| v.read(cx).other_button_handle().clone());
            ui.tab_to(&other);
            assert!(ui.inside("ask-option-other", "ask-options"), "{at}: Other");
            assert_eq!(
                working(&mut ui, &v),
                [picked("Alpha")],
                "{at}: Tab picks nothing"
            );

            // Its field is in view, and typed text counts.
            ui.press("space");
            let field = if preview || w < 768. {
                "ask-other-input-inline"
            } else {
                "ask-other-input"
            };
            assert!(ui.inside(field, "ask-body"), "{at}: the field");
            ui.type_text("mine");
            assert_eq!(working(&mut ui, &v)[0].custom, "mine", "{at}");
            frame_is_whole(&mut ui, &["ask-cancel", "ask-submit", "ask-hint"]);
        }
    }
}

/// A click in the header or footer acts on what is drawn there and on
/// nothing else, wherever the rows are scrolled.
#[test]
fn a_click_beside_the_options_changes_no_answer() {
    for how in [Ask::Live, Ask::Reopened] {
        for (w, h, preview) in CASES {
            let at = format!("{how:?} {w}x{h} preview {preview}");
            let mut a = app();
            let qs = json!([question("One", preview), question("Two", preview)]);
            let (mut ui, v) = open_ask(&mut a, how, &qs, w, h);
            let none = Working::default();

            // All over the footer and the header, but the buttons.
            for bar in ["ask-footer", "ask-header"] {
                let b = ui.bounds(bar);
                let keep: Vec<_> = [
                    "ask-next",
                    "ask-tab-0",
                    "ask-tab-1",
                    "ask-minimize",
                    "ask-cancel",
                ]
                .iter()
                .filter_map(|s| ui.find(s))
                .collect();
                let mut x = b.left() + px(3.);
                while x < b.right() {
                    for y in [b.top() + px(2.), b.center().y, b.bottom() - px(2.)] {
                        let p = point(x, y);
                        if !keep.iter().any(|k| k.contains(&p)) {
                            ui.click_at(p);
                        }
                    }
                    x += px(37.);
                }
            }
            assert_eq!(working(&mut ui, &v), [none.clone(), none.clone()], "{at}");

            ui.click("ask-option-0");
            let one = [picked("Alpha"), none.clone()];
            assert_eq!(working(&mut ui, &v), one, "{at}");
            ui.click("ask-next");
            assert_eq!(ui.cx.read(|cx| v.read(cx).form().active), 1, "{at}");
            assert_eq!(working(&mut ui, &v), one, "{at}: Next");
            frame_is_whole(
                &mut ui,
                &["ask-prev", "ask-submit", "ask-cancel", "ask-hint"],
            );
            ui.click("ask-hint");
            ui.click("ask-submit");
            assert_eq!(working(&mut ui, &v), one, "{at}: the hint, Submit disabled");
            ui.click("ask-prev");
            assert_eq!(ui.cx.read(|cx| v.read(cx).form().active), 0, "{at}");
            assert_eq!(working(&mut ui, &v), one, "{at}: Back");
            assert!(ui.sent.effects().is_empty(), "{at}: nothing sent");

            ui.click("ask-next");
            ui.click("ask-option-0");
            ui.click("ask-submit");
            assert_eq!(ui.posts().len(), 1, "{at}: Submit sends once");
            if how == Ask::Live {
                assert_eq!(
                    ui.posts()[0].1["answers"],
                    json!([{ "label": "Alpha" }, { "label": "Alpha" }]),
                    "{at}"
                );
            }
        }
    }
}

#[test]
fn many_long_headers_scroll_and_leave_cancel_in_the_card() {
    let long = [
        "Architecture",
        "Dependencies",
        "Localization",
        "Permissions!",
    ];
    let mut qs: Vec<Value> = long.iter().map(|h| question(h, false)).collect();
    qs[0]["multiSelect"] = json!(true);
    for how in [Ask::Live, Ask::Reopened] {
        let mut a = app();
        let (mut ui, v) = open_ask(&mut a, how, &json!(qs), 480., 420.);
        let mut buttons = vec!["ask-cancel"];
        if how == Ask::Reopened {
            buttons.push("ask-minimize");
        }
        frame_is_whole(&mut ui, &buttons);
        assert!(
            !ui.inside("ask-tab-3", "ask-tabs"),
            "the chips don't all fit"
        );
        ui.wheel("ask-tabs", -600., 0.);
        // The strip may be narrower than one chip: its end is reached.
        let (chip, strip) = (ui.bounds("ask-tab-3"), ui.bounds("ask-tabs"));
        assert!(
            (chip.right() - strip.right()).abs() <= px(1.),
            "{how:?}: the wheel shows the last: {chip:?} in {strip:?}"
        );
        ui.click_at(point(strip.right() - px(6.), strip.center().y));
        assert_eq!(ui.cx.read(|cx| v.read(cx).form().active), 3);
        ui.wheel("ask-tabs", 600., 0.);
        let strip = ui.bounds("ask-tabs");
        ui.click_at(point(strip.left() + px(6.), strip.center().y));
        assert_eq!(ui.cx.read(|cx| v.read(cx).form().active), 0);
        ui.click("ask-cancel");
        assert!(ui.find("ask-cancel").is_none() || how == Ask::Live);
        if how == Ask::Live {
            assert_eq!(ui.posts()[0].1["answers"], json!([]));
        } else {
            assert!(ui.posts().is_empty());
        }
    }
}

/// `md:` and `lg:`: no pane, half, two fifths.
#[test]
fn the_side_pane_follows_the_window_width() {
    for (w, share) in [
        (767., None),
        (768., Some(0.5)),
        (1023., Some(0.5)),
        (1024., Some(0.4)),
    ] {
        let mut a = app();
        let (mut ui, _) = open_ask(&mut a, Ask::Live, &json!([question("One", true)]), w, 700.);
        assert_eq!(ui.find("ask-preview").is_some(), share.is_some(), "{w}");
        let (options, body) = (ui.bounds("ask-options"), ui.bounds("ask-body"));
        let want = body.size.width * share.unwrap_or(1.);
        assert!(
            (options.size.width - want).abs() <= px(2.),
            "{w}: {options:?} of {body:?}"
        );
        assert_eq!(ui.find("ask-option-kbd-0").is_some(), w >= 640.);
    }
    let mut a = app();
    let (mut ui, _) = open_ask(
        &mut a,
        Ask::Live,
        &json!([question("One", false)]),
        639.,
        700.,
    );
    assert!(ui.find("ask-option-kbd-0").is_none());
    ui.wheel("ask-options", 0., -900.);
    ui.click("ask-option-other");
    assert!(ui.find("ask-other-input").is_none());
    assert!(ui.inside("ask-other-input-inline", "ask-options"));
}

/// A question longer than the card is read with the keyboard alone, and the
/// focus stays where it was.
#[test]
fn a_long_question_is_read_with_the_keys() {
    let mut q = question("One", false);
    q["question"] = json!("Read every line of this. ".repeat(60));
    for how in [Ask::Live, Ask::Reopened] {
        let mut a = app();
        let (mut ui, v) = open_ask(&mut a, how, &json!([q]), 480., 420.);
        let row = ui
            .cx
            .read(|cx| v.read(cx).option_handle(0).cloned())
            .unwrap();
        ui.tab_to(&row);
        assert!(ui.inside("ask-option-0", "ask-options"), "{how:?}");
        ui.press("home");
        let top = ui.bounds("ask-question").top();
        assert!(top >= ui.bounds("ask-options").top(), "{how:?}: its start");
        let mut bottom = ui.bounds("ask-question").bottom();
        for _ in 0..30 {
            let page = ui.bounds("ask-options").size.height;
            ui.press("pagedown");
            let now = ui.bounds("ask-question").bottom();
            assert!(bottom - now <= page, "{how:?}: no line is skipped");
            bottom = now;
        }
        assert!(
            ui.inside("ask-option-other", "ask-options"),
            "{how:?}: its end"
        );
        assert!(ui.focused(&row), "{how:?}");
        assert_eq!(working(&mut ui, &v), [Working::default()]);
    }
}
