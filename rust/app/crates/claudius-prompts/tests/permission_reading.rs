//! The whole permission request can be read before it is answered (GF603,
//! GF620): long text wraps, every part scrolls by wheel and by keyboard, a
//! focused control is in view, and the answer buttons are always drawn.
//! macOS (CoreText).

#![cfg(target_os = "macos")]

mod cards;

use cards::{Ui, app, open};
use claudius_prompts::FixturePrompts;
use gpui::{TestAppContext, px};
use serde_json::{Value, json};

const SIZES: [(f32, f32); 4] = [(1280., 820.), (800., 600.), (617., 395.), (480., 420.)];

fn request(extra: Value) -> Value {
    let mut r = json!({
        "type": "permission_request",
        "requestId": "p1",
        "toolName": "Bash",
        "toolUseId": "tu1",
        "input": { "command": "ls" },
        "suggestedRules": [{ "toolName": "Bash", "ruleContent": "ls:*" }]
    });
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn card(app: &mut TestAppContext, extra: Value, w: f32, h: f32) -> Ui {
    let sent = FixturePrompts::new("s1");
    sent.event(request(extra));
    open(app, sent, w, h)
}

#[track_caller]
fn answers_are_drawn(ui: &mut Ui) {
    for b in [
        "permission-allow-once",
        "permission-allow-session",
        "permission-allow-project",
        "permission-allow-user",
        "permission-deny-toggle",
    ] {
        assert!(ui.inside(b, "permission-modal"), "{b}");
        assert!(ui.in_window(b), "{b}");
    }
}

/// Every character of the "Always" line is drawn in the card, and the last
/// one is in view once the request is scrolled to its end.
#[test]
fn a_long_rule_wraps_and_its_end_is_drawn() {
    let long = format!("npm run {}:*", "deploy-".repeat(27));
    let cases = [
        json!({ "suggestedRules": [{ "toolName": "Bash", "ruleContent": long }] }),
        json!({ "suggestedRules": [
            { "toolName": "Bash", "ruleContent": long },
            { "toolName": "Bash", "ruleContent": format!("git {long}") }
        ] }),
        json!({ "toolName": format!("mcp__{}", "x".repeat(200)), "suggestedRules": [] }),
    ];
    for (w, h) in SIZES {
        for (i, case) in cases.iter().enumerate() {
            let at = format!("{w}x{h} case {i}");
            let mut a = app();
            let mut ui = card(&mut a, case.clone(), w, h);
            ui.tab(1);
            ui.press("end");
            let v = ui.permission();
            let line = ui.cx.read(|cx| v.read(cx).always_layout()).unwrap();
            let (text, frame) = (line.text(), ui.bounds("permission-scroll"));
            assert!(text.len() > 200, "{at}: {text}");
            for (ix, _) in text.char_indices() {
                let p = line.position_for_index(ix).unwrap();
                assert!(
                    p.x >= frame.left() + px(15.) && p.x <= frame.right() - px(15.),
                    "{at}: character {ix} at {p:?} in {frame:?}"
                );
            }
            let end = line.position_for_index(text.len()).unwrap();
            assert!(end.x <= frame.right(), "{at}");
            assert!(
                end.y + line.line_height() <= frame.bottom() + px(1.),
                "{at}"
            );
            answers_are_drawn(&mut ui);
        }
    }
}

/// Long agent and server names wrap in their badges.
#[test]
fn long_names_stay_in_the_card() {
    for (w, h) in SIZES {
        let mut a = app();
        let mut ui = card(
            &mut a,
            json!({
                "agentId": "a".repeat(200),
                "mcpServer": { "name": "s".repeat(200), "source": "project" },
                "title": "t".repeat(400)
            }),
            w,
            h,
        );
        for s in [
            "permission-agent-badge",
            "permission-mcp-source-badge",
            "permission-summary",
            "permission-auto-mode-tip",
            "permission-auto-mode-switch",
        ] {
            let (b, f) = (ui.bounds(s), ui.bounds("permission-scroll"));
            assert!(
                b.left() >= f.left() && b.right() <= f.right(),
                "{w}: {s} {b:?} {f:?}"
            );
        }
        answers_are_drawn(&mut ui);
    }
}

#[test]
fn tab_brings_each_control_into_view() {
    let command = "echo one more line of it\n".repeat(200);
    for (w, h) in SIZES {
        let mut a = app();
        let mut ui = card(
            &mut a,
            json!({ "input": { "command": command }, "description": "About. ".repeat(400) }),
            w,
            h,
        );
        // The description scrolls by itself: a stop of its own.
        let desc = ui.bounds("permission-description");
        assert!((desc.size.height - px(128.)).abs() <= px(0.6), "{desc:?}");
        ui.tab(2);
        assert_eq!(ui.focus_name(), "Tool input \u{2014} Bash", "{w}");
        assert!(ui.inside("permission-input-toggle", "permission-scroll"));
        ui.press("enter");
        ui.tab(1);
        assert!(
            ui.inside("permission-input", "permission-scroll")
                || ui.bounds("permission-input").size.height
                    > ui.bounds("permission-scroll").size.height
        );
        ui.tab(1);
        assert_eq!(ui.focus_name(), "Yes, and switch to auto mode", "{w}");
        assert!(
            ui.inside("permission-auto-mode-switch", "permission-scroll"),
            "{w}x{h}: the focused button is in view"
        );
        answers_are_drawn(&mut ui);
        assert!(ui.sent.effects().is_empty());
        ui.press("space");
        assert!(!ui.sent.effects().is_empty(), "Space presses it");
    }
}

/// The keyboard alone reads the description, the input and the rest.
#[test]
fn the_keys_reach_the_last_line_of_everything() {
    let lines: String = (0..200).map(|i| format!("echo {i}\n")).collect();
    let about: String = (0..40).map(|i| format!("Line {i} of it\n")).collect();
    for (w, h) in SIZES {
        let at = format!("{w}x{h}");
        let mut a = app();
        let mut ui = card(
            &mut a,
            json!({ "input": { "command": lines }, "description": about }),
            w,
            h,
        );
        let ends = |ui: &mut Ui, text: &str, frame: &str| {
            for _ in 0..120 {
                ui.press("pagedown");
                ui.cx
                    .executor()
                    .advance_clock(std::time::Duration::from_millis(200));
                ui.cx.run_until_parked();
            }
            // The last line of the text, in its box and in the request's.
            let (t, f) = (ui.bounds(text), ui.bounds(frame));
            let view = ui.bounds("permission-scroll");
            assert!(
                t.bottom() <= f.bottom() + px(0.6),
                "{at}: {text} {t:?} {f:?}"
            );
            assert!(
                t.bottom() <= view.bottom() + px(0.6),
                "{at}: {text} in {view:?}"
            );
        };
        ui.tab(1);
        ends(
            &mut ui,
            "permission-description-text",
            "permission-description",
        );
        ui.tab(1);
        ui.press("enter");
        ui.tab(1);
        ends(&mut ui, "permission-input-text", "permission-input");
        // From an answer button too: the start and the end.
        ui.tab(2);
        ui.press("home");
        assert!(ui.inside("permission-caps", "permission-scroll"), "{at}");
        ui.press("end");
        let (r, f) = (
            ui.bounds("permission-always-rule"),
            ui.bounds("permission-scroll"),
        );
        assert!(r.bottom() <= f.bottom() + px(0.6), "{at}: {r:?} {f:?}");
        assert!(ui.posts().is_empty());
    }
}

/// With the deny panel open, its buttons and the answers all show.
#[test]
fn the_deny_panel_s_buttons_are_drawn() {
    for (w, h) in SIZES {
        let mut a = app();
        let mut ui = card(
            &mut a,
            json!({ "description": "About. ".repeat(400) }),
            w,
            h,
        );
        ui.click("permission-deny-toggle");
        answers_are_drawn(&mut ui);
        for b in ["permission-deny-plain", "permission-deny-with-feedback"] {
            assert!(ui.inside(b, "permission-modal"), "{w}x{h}: {b}");
            assert!(ui.in_window(b), "{w}x{h}: {b}");
        }
    }
}

/// The deny field keeps its own keys.
#[test]
fn the_deny_field_keeps_its_keys() {
    let mut a = app();
    let mut ui = card(
        &mut a,
        json!({ "description": "About. ".repeat(400) }),
        617.,
        395.,
    );
    ui.click("permission-deny-toggle");
    ui.type_text("no");
    let v = ui.permission();
    let before = ui.cx.read(|cx| v.read(cx).scroll().offset());
    for k in ["end", "down", "pagedown", "home"] {
        ui.press(k);
    }
    assert_eq!(ui.cx.read(|cx| v.read(cx).scroll().offset()), before);
    assert!(ui.in_window("permission-deny-with-feedback"));
    ui.click("permission-deny-with-feedback");
    assert_eq!(
        ui.posts()[0].1["decision"],
        json!({ "kind": "deny", "message": "no" })
    );
}
