//! The question card by keyboard (GF626, GF83): the option with the focus
//! is the highlighted one, Enter and Space act on it, and Enter on another
//! control is that control's. macOS (CoreText).

#![cfg(target_os = "macos")]

mod cards;

use cards::{Ask, Ui, app, open_ask};
use claudius_prompts::ask::Working;
use claudius_prompts::view::AskView;
use gpui::{Entity, FocusHandle};
use serde_json::{Value, json};

fn q(name: &str, labels: &[&str], preview: bool) -> Value {
    let options: Vec<Value> = labels
        .iter()
        .map(|l| {
            let mut o = json!({ "label": l, "description": "About it" });
            if preview {
                o["preview"] = json!(format!("shown for {l}"));
            }
            o
        })
        .collect();
    json!({ "question": format!("{name}?"), "header": name, "options": options, "multiSelect": false })
}

fn row(ui: &mut Ui, v: &Entity<AskView>, i: usize) -> FocusHandle {
    ui.cx
        .read(|cx| v.read(cx).option_handle(i).cloned())
        .unwrap()
}

fn at(ui: &mut Ui, v: &Entity<AskView>) -> (usize, usize) {
    ui.cx.read(|cx| {
        let f = v.read(cx).form();
        (f.active, f.focused_option)
    })
}

fn working(ui: &mut Ui, v: &Entity<AskView>) -> Working {
    ui.cx.read(|cx| v.read(cx).form().working())
}

/// The focus is on the highlighted row of the shown question.
#[track_caller]
fn one_state(ui: &mut Ui, v: &Entity<AskView>, want: (usize, usize)) {
    assert_eq!(at(ui, v), want, "(question, highlighted)");
    let r = row(ui, v, want.1);
    assert!(ui.focused(&r), "the highlighted row has the focus");
}

fn sent_text(ui: &Ui) -> String {
    let posts = ui.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    posts[0].1.to_string()
}

#[test]
fn tab_highlights_the_option_and_shows_its_preview() {
    for how in [Ask::Live, Ask::Reopened] {
        let mut a = app();
        let qs = json!([q("One", &["Alpha", "Beta"], true)]);
        let (mut ui, v) = open_ask(&mut a, how, &qs, 1280., 820.);
        let beta = row(&mut ui, &v, 1);
        ui.tab_to(&beta);
        one_state(&mut ui, &v, (0, 1));
        let preview = ui.cx.read(|cx| v.read(cx).form().preview());
        assert_eq!(preview.1, "Beta", "{how:?}");
        assert_eq!(working(&mut ui, &v), Working::default(), "{how:?}: no pick");
        assert!(ui.sent.effects().is_empty());

        ui.press("enter");
        if how == Ask::Reopened {
            let sent = sent_text(&ui);
            assert!(sent.contains("Beta") && !sent.contains("Alpha"), "{sent}");
        } else {
            assert_eq!(working(&mut ui, &v).selected_labels, ["Beta"]);
            assert!(ui.sent.effects().is_empty(), "the live card only picks");
        }
    }
}

#[test]
fn a_reopened_question_starts_on_its_first_option() {
    let mut a = app();
    let (mut ui, v) = open_ask(
        &mut a,
        Ask::Reopened,
        &json!([q("One", &["Alpha", "Beta"], false)]),
        1280.,
        820.,
    );
    one_state(&mut ui, &v, (0, 0));
    ui.press("space");
    assert_eq!(working(&mut ui, &v).selected_labels, ["Alpha"]);
}

/// A digit marks its option, moves the focus there and picks it.
#[test]
fn a_digit_moves_the_focus_with_the_mark() {
    let qs = json!([q("One", &["Alpha", "Beta"], false)]);
    let mut a = app();
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    one_state(&mut ui, &v, (0, 0));
    ui.press("2");
    one_state(&mut ui, &v, (0, 1));
    assert_eq!(working(&mut ui, &v).selected_labels, ["Beta"]);
    ui.press("enter");
    let sent = sent_text(&ui);
    assert!(sent.contains("Beta") && !sent.contains("Alpha"), "{sent}");
}

/// With several answers Space checks the marked row, and Enter sends what
/// is checked and changes none (`enterPickLabel` picks nothing there).
#[test]
fn space_checks_and_enter_sends_several_answers() {
    let mut many = q("One", &["Alpha", "Beta", "Gamma"], false);
    many["multiSelect"] = json!(true);
    for how in [Ask::Live, Ask::Reopened] {
        let mut a = app();
        let (mut ui, v) = open_ask(&mut a, how, &json!([many]), 1280., 820.);
        let alpha = row(&mut ui, &v, 0);
        ui.tab_to(&alpha);
        ui.press("space");
        let beta = row(&mut ui, &v, 1);
        ui.tab_to(&beta);
        ui.press("space");
        one_state(&mut ui, &v, (0, 1));
        assert_eq!(working(&mut ui, &v).selected_labels, ["Alpha", "Beta"]);
        if how == Ask::Reopened {
            ui.press("enter");
        } else {
            ui.tab_to_name("Submit");
            ui.press("enter");
        }
        let sent = sent_text(&ui);
        assert!(sent.contains("Alpha") && sent.contains("Beta"), "{sent}");
        assert!(!sent.contains("Gamma"), "{sent}");
    }
}

#[test]
fn another_question_takes_the_focus_to_its_highlighted_option() {
    let mut a = app();
    let qs = json!([
        q("One", &["Alpha", "Beta", "Gamma"], false),
        q("Two", &["Red", "Green"], false),
    ]);
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    ui.press("down");
    ui.press("down");
    one_state(&mut ui, &v, (0, 2));
    ui.press("enter");
    // Question 2 has no third row.
    one_state(&mut ui, &v, (1, 0));
    ui.press("space");
    assert_eq!(working(&mut ui, &v).selected_labels, ["Red"]);
    ui.press("down");
    ui.press("space");
    assert_eq!(working(&mut ui, &v).selected_labels, ["Green"]);

    // Back, by pointer: the earlier pick.
    ui.click("ask-prev");
    one_state(&mut ui, &v, (0, 2));
    // On by its chip, back by Enter on Back.
    ui.click("ask-tab-1");
    one_state(&mut ui, &v, (1, 1));
    ui.press("enter");
    let sent = sent_text(&ui);
    assert!(sent.contains("Gamma") && sent.contains("Green"), "{sent}");
}

#[test]
fn a_held_enter_answers_one_question() {
    let mut a = app();
    let qs = json!([
        q("One", &["Alpha", "Beta"], false),
        q("Two", &["Red", "Green"], false)
    ]);
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    ui.key_down("enter", false);
    for _ in 0..5 {
        ui.key_down("enter", true);
    }
    ui.key_up("enter");
    one_state(&mut ui, &v, (1, 0));
    assert_eq!(working(&mut ui, &v), Working::default());
    assert!(ui.posts().is_empty());
}

/// The pointer marks another row while a row has the focus: the focus goes
/// along, so the keys act on the marked one.
#[test]
fn the_pointer_and_the_keys_mark_one_row() {
    for (how, key) in [
        (Ask::Live, "space"),
        (Ask::Live, "enter"),
        (Ask::Reopened, "space"),
        (Ask::Reopened, "enter"),
    ] {
        let mut a = app();
        let qs = json!([q("One", &["Alpha", "Beta", "Gamma"], false)]);
        let (mut ui, v) = open_ask(&mut a, how, &qs, 1280., 820.);
        let alpha = row(&mut ui, &v, 0);
        ui.tab_to(&alpha);
        let c = ui.bounds("ask-option-2").center();
        ui.hover_at(c);
        one_state(&mut ui, &v, (0, 2));
        ui.press(key);
        if how == Ask::Reopened && key == "enter" {
            assert!(sent_text(&ui).contains("Gamma"));
        } else {
            assert_eq!(working(&mut ui, &v).selected_labels, ["Gamma"]);
        }
    }
    // The pointer alone takes no focus.
    let mut a = app();
    let qs = json!([q("One", &["Alpha", "Beta", "Gamma"], false)]);
    let (mut ui, v) = open_ask(&mut a, Ask::Live, &qs, 1280., 820.);
    let c = ui.bounds("ask-option-2").center();
    ui.hover_at(c);
    assert_eq!(at(&mut ui, &v), (0, 2));
    let gamma = row(&mut ui, &v, 2);
    assert!(!ui.focused(&gamma));
}

/// A row clicked, then others crossed on the way out: typing isn't an
/// answer (CC 2.1.339's pointer rule).
#[test]
fn typing_after_a_click_and_a_move_keeps_the_pick() {
    let mut a = app();
    let qs = json!([q("One", &["Alpha", "Beta", "Gamma"], false)]);
    let (mut ui, v) = open_ask(&mut a, Ask::Live, &qs, 1280., 820.);
    ui.click("ask-option-0");
    let c = ui.bounds("ask-option-1").center();
    ui.hover_at(c);
    ui.press("h");
    let w = working(&mut ui, &v);
    assert_eq!(
        (w.show_other, w.selected_labels),
        (false, vec!["Alpha".into()])
    );
}

#[test]
fn enter_on_submit_sends_the_typed_answer() {
    for how in [Ask::Live, Ask::Reopened] {
        for (w, h) in [(1280., 820.), (480., 420.)] {
            let mut a = app();
            let qs = json!([q("One", &["Alpha", "Beta"], false)]);
            let (mut ui, v) = open_ask(&mut a, how, &qs, w, h);
            let other = ui.cx.read(|cx| v.read(cx).other_button_handle().clone());
            ui.tab_to(&other);
            ui.press("space");
            ui.type_text("my own words");
            ui.tab_to_name("Submit");
            ui.press("enter");
            let sent = sent_text(&ui);
            assert!(sent.contains("my own words"), "{how:?}: {sent}");
            assert!(!sent.contains("Alpha"), "{how:?}: {sent}");
        }
    }
}

#[test]
fn enter_on_other_keeps_the_typed_answer() {
    let mut a = app();
    let qs = json!([q("One", &["Alpha", "Beta"], false)]);
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    let other = ui.cx.read(|cx| v.read(cx).other_button_handle().clone());
    ui.tab_to(&other);
    // Closed: Enter opens it; nothing typed: back into its field.
    ui.press("enter");
    assert!(working(&mut ui, &v).show_other);
    ui.press("shift-tab");
    assert!(ui.focused(&other));
    ui.press("enter");
    assert!(ui.posts().is_empty());
    ui.type_text("mine");
    assert_eq!(working(&mut ui, &v).custom, "mine");
    ui.press("shift-tab");
    assert!(ui.focused(&other));
    ui.press("enter");
    let sent = sent_text(&ui);
    assert!(sent.contains("mine") && !sent.contains("Alpha"), "{sent}");
}

/// Shift+Tab until the control named `name` has the focus.
fn back_to_name(ui: &mut Ui, name: &str) {
    for _ in 0..40 {
        ui.press("shift-tab");
        if ui.focus_name() == name {
            return;
        }
    }
    panic!("Shift+Tab never reached {name}");
}

#[test]
fn enter_on_the_other_controls_is_theirs() {
    let qs = json!([
        q("One", &["Alpha", "Beta"], false),
        q("Two", &["Red", "Green"], false)
    ]);
    // X and Minimize close it; nothing is sent.
    for control in ["Cancel", "Minimize"] {
        for picked in [false, true] {
            let mut a = app();
            let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
            if picked {
                ui.press("1");
                ui.click("ask-tab-1");
                ui.press("2");
                assert!(ui.cx.read(|cx| v.read(cx).form().all_ready()));
            }
            // Tab goes round the answered questions (GF333).
            if picked {
                back_to_name(&mut ui, control);
            } else {
                ui.tab_to_name(control);
            }
            ui.press("enter");
            assert!(ui.find("ask-backdrop").is_none(), "{control} closes it");
            assert!(ui.sent.effects().is_empty(), "{control} sends nothing");
        }
    }
    // Back, Next and the chips move and pick nothing.
    let mut a = app();
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    ui.tab_to_name("Two");
    ui.press("enter");
    one_state(&mut ui, &v, (1, 0));
    ui.tab_to_name("Back");
    ui.press("enter");
    one_state(&mut ui, &v, (0, 0));
    assert_eq!(working(&mut ui, &v), Working::default());
    ui.press("2");
    back_to_name(&mut ui, "Next");
    ui.press("enter");
    one_state(&mut ui, &v, (1, 0));
    let w = ui.cx.read(|cx| v.read(cx).form().working.clone());
    assert_eq!(w[0].selected_labels, ["Beta"]);
    assert_eq!(w[1], Working::default());
    assert!(ui.sent.effects().is_empty());
}

/// A question whose "Other" holds text is gone back to: the field has the
/// focus, and the text is still the answer.
#[test]
fn going_back_to_a_typed_answer_keeps_it() {
    let mut a = app();
    let qs = json!([
        q("One", &["Alpha", "Beta"], false),
        q("Two", &["Red", "Green"], false)
    ]);
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    ui.click("ask-option-other");
    ui.type_text("typed");
    ui.click("ask-next");
    one_state(&mut ui, &v, (1, 0));
    ui.press("1");
    ui.click("ask-prev");
    assert!(
        ui.cx
            .update(|window, cx| v.read(cx).other_focused(window, cx))
    );
    ui.press("cmd-enter");
    one_state(&mut ui, &v, (1, 0));
    ui.press("enter");
    let sent = sent_text(&ui);
    assert!(sent.contains("typed") && sent.contains("Red"), "{sent}");
    assert!(!sent.contains("Alpha"), "{sent}");
}

/// GF333: Tab walks the controls until the question has its answer, then
/// goes to the next question, and from the last to the first.
#[test]
fn tab_goes_to_the_next_question_once_this_one_is_answered() {
    let mut a = app();
    let qs = json!([
        q("One", &["Alpha", "Beta"], false),
        q("Two", &["Red", "Green"], false)
    ]);
    let (mut ui, v) = open_ask(&mut a, Ask::Reopened, &qs, 1280., 820.);
    ui.press("tab");
    one_state(&mut ui, &v, (0, 1));
    ui.press("space");
    ui.press("tab");
    assert_eq!(at(&mut ui, &v).0, 1);
    one_state(&mut ui, &v, (1, 0));
    ui.press("space");
    ui.press("tab");
    assert_eq!(at(&mut ui, &v).0, 0);
    assert!(ui.posts().is_empty());
}
