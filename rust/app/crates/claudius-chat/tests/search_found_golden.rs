//! Replays `fixtures/search_found_golden.json`, recorded from the real TS by
//! `rust/scripts/search-found-golden.mjs` (U21p11e, CC 2.1.336): the Grep /
//! Glob rows' found count and found files, as `ToolCall.tsx` draws them
//! (:239-244, :454-461, :527-575) under a `FileLinkProvider`, through the
//! card model ([`CallCard::found`]); the subagent trail that keeps only the
//! counts (`TaskBlock.tsx`:358); and the classes the native view mirrors
//! (`view::card_view`).

use std::sync::Arc;

use claudius_chat::cards::{CallCard, Card, FileLink, FoundCard, SubBlock, SubMessage};
use claudius_chat::rows::{AssistantBlock, Row, ViewOptions, rows};
use claudius_client::link_cwd::CwdMarker;
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, Role, ToolResult, record_set};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/search_found_golden.json");

fn section(name: &str) -> Vec<Value> {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture parses");
    fixture["sections"][name]
        .as_array()
        .unwrap_or_else(|| panic!("no section {name}"))
        .clone()
}

fn result(v: &Value) -> Option<ToolResult> {
    (!v.is_null()).then(|| serde_json::from_value(v.clone()).expect("a ToolResult"))
}

fn tool_use(id: &str, name: &Value, input: &Value, result: Option<ToolResult>) -> DisplayBlock {
    DisplayBlock::ToolUse {
        id: id.into(),
        name: name.as_str().unwrap().into(),
        input: input.clone(),
        result,
        started_at: None,
    }
}

/// A prompt, then one assistant message holding `block`.
fn state(block: DisplayBlock) -> ChatState {
    let mut s = ChatState::new("t");
    s.replaying = false;
    let mut u = DisplayMessage::new("u1", Role::User, vec![DisplayBlock::text("go")]);
    u.created_at = Some(1.0);
    let mut a = DisplayMessage::new("a1", Role::Assistant, vec![block]);
    a.created_at = Some(2.0);
    s.messages = vec![u.into(), a.into()];
    s
}

/// The golden's `{ count, list }` of a card's found data.
fn drawn(found: Option<&FoundCard>) -> Value {
    let Some(f) = found else {
        return json!({ "count": null, "stopped": null, "list": null });
    };
    let list = f.files.as_ref().map(|l| {
        json!({
            "label": l.label,
            "items": l.items.iter().map(|i| json!({
                "testid": if i.files.is_some() { "tool-call-found-file" } else { "tool-call-found-file-plain" },
                "head": i.head,
                "tail": i.tail,
                "title": i.title(),
                "href": i.files.as_ref().map(|l| l.href.clone()),
            })).collect::<Vec<_>>(),
            "unlisted": l.unlisted,
            "more": l.more.map(|m| m.label()),
        })
    });
    let stopped = f
        .stopped
        .map(|text| json!({ "text": text, "title": FoundCard::STOPPED_TITLE }));
    json!({ "count": { "text": f.label, "title": f.title }, "stopped": stopped, "list": list })
}

fn only_call(s: &ChatState, o: &ViewOptions) -> CallCard {
    let t = rows(s, o);
    t.rows
        .iter()
        .find_map(|r| match r {
            Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                AssistantBlock::Tool(t) => match &t.card {
                    Card::Call(c) => Some(c.clone()),
                    _ => None,
                },
                _ => None,
            }),
            _ => None,
        })
        .expect("the call card")
}

#[test]
fn the_call_card_lists_what_the_ts_lists() {
    let cases = section("toolCall");
    assert_eq!(cases.len(), 32);
    for case in &cases {
        let a = &case["args"];
        let (name, input, res, cwd, agent_cwd, show_all) =
            (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5]);
        let mut s = state(tool_use("toolu_F", name, input, result(res)));
        let mut o = ViewOptions::default();
        if let Some(cwd) = cwd.as_str() {
            o.file_link = Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: cwd.into(),
            });
            // The row's folder (`agentCwd`), from the start (U21p11a).
            if !agent_cwd.is_null() {
                s.cwd_markers.push(CwdMarker {
                    after_uuid: None,
                    cwd: Some(agent_cwd.clone()),
                });
            }
        }
        if show_all == &json!(true) {
            // One click on "Show N more".
            let key = only_call(&s, &o).found.unwrap().files.unwrap().key;
            o.toggled.insert(key);
        }
        let card = only_call(&s, &o);
        assert_eq!(drawn(card.found.as_ref()), case["out"], "{a}");
    }
    the_rows_classes_are_the_ones_the_view_mirrors();
}

#[test]
fn a_subagent_trail_keeps_the_counts_and_drops_the_lists() {
    let cases = section("taskBlock");
    assert_eq!(cases.len(), 1);
    for case in &cases {
        let calls = case["args"][0].as_array().unwrap();
        let mut s = state(DisplayBlock::ToolUse {
            id: "toolu_T".into(),
            name: "Task".into(),
            input: json!({"description": "Find the scheduler", "prompt": "Look", "subagent_type": "Explore"}),
            result: Some(ToolResult {
                content: "Done".into(),
                ..ToolResult::default()
            }),
            started_at: None,
        });
        let blocks = calls
            .iter()
            .enumerate()
            .map(|(i, c)| tool_use(&format!("toolu_S{i}"), &c[0], &c[1], result(&c[2])))
            .collect();
        record_set(
            &mut s.subagent_messages,
            "toolu_T",
            vec![Arc::new(DisplayMessage::new(
                "sub-1",
                Role::Assistant,
                blocks,
            ))],
        );
        let mut o = ViewOptions {
            file_link: Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: "/repo".into(),
            }),
            ..ViewOptions::default()
        };
        let t = rows(&s, &o);
        let task_key = t
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Tool(t) => Some(t.card.key().to_owned()),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap();
        // Open the card (the golden draws it `defaultOpen`).
        o.toggled.insert(task_key);
        let t = rows(&s, &o);
        let inner: Vec<Value> = t
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Assistant(a) => Some(a),
                _ => None,
            })
            .flat_map(|a| a.blocks.iter())
            .filter_map(|b| match b {
                AssistantBlock::Tool(t) => match &t.card {
                    Card::Task(task) => task.body.as_ref(),
                    _ => None,
                },
                _ => None,
            })
            .flat_map(|body| body.inner.iter())
            .flat_map(|m| match m {
                SubMessage::Assistant { blocks, .. } => blocks.iter().collect::<Vec<_>>(),
                SubMessage::User { .. } => Vec::new(),
            })
            .filter_map(|b| match b {
                SubBlock::Tool(c) => Some(drawn(c.found.as_ref())),
                _ => None,
            })
            .collect();
        assert_eq!(Value::Array(inner), case["out"]);
    }
}

/// The classes the native view mirrors (`view::card_view`'s `found_files`
/// and the count in `call_status`): a change in the TS fails here first.
fn the_rows_classes_are_the_ones_the_view_mirrors() {
    let styles = section("styles");
    let class = |which: &str| -> (String, String) {
        let case = styles
            .iter()
            .find(|c| c["args"][0] == which)
            .unwrap_or_else(|| panic!("no style {which}"));
        (
            case["out"]["tag"].as_str().unwrap().to_owned(),
            case["out"]["class"].as_str().unwrap().to_owned(),
        )
    };
    let want = [
        // 10px muted, tabular figures (`font_features(tnum)`).
        (
            "count",
            "span",
            "tabular-nums text-[10px] text-[var(--muted)]",
        ),
        // SDK 0.3.354: the stopped note, 10px amber-400 after the count.
        ("stopped", "span", "text-[10px] text-amber-400"),
        // A 1px top border, 12px / 6px padding, 2px between items.
        (
            "list",
            "ul",
            "space-y-0.5 border-t border-[var(--border)] px-3 py-1.5",
        ),
        // 12px mono on 16px lines.
        (
            "linkItem",
            "li",
            "flex min-w-0 items-center font-mono text-xs",
        ),
        // Foreground at 85%, accent and underlined on hover.
        (
            "link",
            "a",
            "flex min-w-0 text-[var(--foreground)]/85 hover:text-[var(--accent)] hover:underline",
        ),
        ("linkHead", "span", "min-w-0 truncate"),
        ("linkTail", "span", "shrink-0 whitespace-pre"),
        ("plain", "span", "flex min-w-0 text-[var(--muted)]"),
        // 10px with no line height of its own: the column's.
        ("unlisted", "li", "text-[10px] text-[var(--muted)]"),
        ("moreItem", "li", ""),
        (
            "more",
            "button",
            "text-[10px] text-[var(--muted)] hover:text-[var(--foreground)] hover:underline",
        ),
        // The line height the 10px items inherit: 28px, 32px at 2xl
        // (`view::REPLY_LEADING`, `REPLY_LEADING_2XL`).
        (
            "column",
            "div",
            "space-y-1 text-[length:var(--chat-text)] leading-7 2xl:leading-8",
        ),
    ];
    for (which, tag, classes) in want {
        assert_eq!(
            class(which),
            (tag.to_owned(), classes.to_owned()),
            "{which}"
        );
    }
    let more = styles.iter().find(|c| c["args"][0] == "more").unwrap();
    assert_eq!(more["out"]["type"], "button");
}
