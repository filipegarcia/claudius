//! The plan card in small and large windows (GF840): the control the
//! keyboard reaches is in view. macOS (CoreText).

#![cfg(target_os = "macos")]

mod cards;

use cards::{Ui, app, open};
use claudius_prompts::FixturePrompts;
use gpui::TestAppContext;
use serde_json::json;

const SIZES: [(f32, f32); 4] = [(1280., 820.), (800., 600.), (617., 395.), (480., 420.)];
const BODY: &str = "plan-overlay-body";

fn card(app: &mut TestAppContext, plan: &str, w: f32, h: f32) -> Ui {
    let sent = FixturePrompts::new("s1");
    sent.update(|s| s.permission_mode = Some(json!("plan")));
    sent.event(json!({
        "type": "plan_approval_request",
        "requestId": "p1",
        "toolUseId": "tu1",
        "plan": plan
    }));
    open(app, sent, w, h)
}

fn long_plan() -> String {
    "Move the settings reader into its own module. "
        .repeat(12)
        .trim_end()
        .to_owned()
        .split_inclusive("module. ")
        .collect::<Vec<_>>()
        .join("\n\n")
        .repeat(8)
}

/// What the focused control is drawn as; `None` for one outside the body.
fn drawn_as(name: &str, editing: bool) -> Option<&'static str> {
    Some(match name {
        "Minimize" | "Close" | "Exit plan mode" => return None,
        "Accept & use auto mode" => "plan-overlay-accept-auto",
        "Accept & execute" => "plan-overlay-accept",
        "Edit" => "plan-overlay-edit",
        "Discard edits" => "plan-overlay-discard",
        "Reject & iterate" => "plan-overlay-reject",
        n if n.contains("Move the settings") && !editing => "plan-overlay-preview",
        "Tell Claude what to change (optional)" => "plan-feedback",
        "Plan" if editing => "plan-overlay-editor",
        n => panic!("what is {n:?}?"),
    })
}

/// Goes around the card once with `key`, looking at each stop.
#[track_caller]
fn around(ui: &mut Ui, key: &'static str, editing: bool, at: &str) -> Vec<&'static str> {
    let mut seen = Vec::new();
    for _ in 0..12 {
        ui.press(key);
        let name = ui.focus_name();
        let Some(stop) = drawn_as(&name, editing) else {
            continue;
        };
        let fits = ui.bounds(stop).size.height <= ui.bounds(BODY).size.height;
        assert!(
            ui.inside(stop, BODY) || !fits,
            "{at}, {key}: {stop} ({name:?}) at {:?} in {:?}",
            ui.bounds(stop),
            ui.bounds(BODY)
        );
        if !seen.contains(&stop) {
            seen.push(stop);
        }
    }
    seen.sort();
    seen
}

#[test]
fn tab_brings_each_control_into_view() {
    for (w, h) in SIZES {
        let at = format!("{w}x{h}");
        let mut a = app();
        let mut ui = card(&mut a, &long_plan(), w, h);
        for key in ["tab", "shift-tab"] {
            assert_eq!(
                around(&mut ui, key, false, &at),
                [
                    "plan-feedback",
                    "plan-overlay-accept",
                    "plan-overlay-accept-auto",
                    "plan-overlay-edit",
                    "plan-overlay-preview",
                    "plan-overlay-reject",
                ],
                "{at}, {key}"
            );
        }
        ui.tab_to_name("Edit");
        ui.press("enter");
        for key in ["tab", "shift-tab"] {
            assert_eq!(
                around(&mut ui, key, true, &at),
                [
                    "plan-overlay-accept",
                    "plan-overlay-accept-auto",
                    "plan-overlay-discard",
                    "plan-overlay-editor",
                    "plan-overlay-reject",
                ],
                "{at}, {key}"
            );
        }
        assert!(ui.posts().is_empty(), "{at}");
    }
}
