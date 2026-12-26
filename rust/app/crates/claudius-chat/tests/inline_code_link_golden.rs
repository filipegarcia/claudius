//! Replays `fixtures/inline_code_link_golden.json`, recorded from the real TS
//! by `rust/scripts/inline-code-link-golden.mjs`, through the inline-code
//! file links (U21p11): `tool_text::looks_like_file_path` and
//! `parse_line_suffix` (`lib/client/file-paths.ts`), and `Markdown.tsx`'s
//! `InlineCode` drawn under `FileLinkProvider` through
//! [`InlineLinkBase::link`]; `styles` is the link's classes, which the
//! native chip mirrors (`view::inline_code_view`). U21p11a: `linkCwdByMessage`
//! (`lib/client/link-cwd.ts`) through [`link_cwd_by_message`], and a
//! transcript's rows, each drawn under the provider `MessageList` gives it,
//! through the rows' own folder ([`Row`]'s `link_cwd`) and the links the
//! view makes with it. U21p11b: `fixtures/inline_code_underline_golden.json`
//! (`rust/scripts/inline-code-underline-golden.mjs`, headless Chromium)
//! through [`underline`], the line the chip draws on hover.

use std::sync::Arc;

use claudius_chat::inline_code::InlineLinkBase;
use claudius_chat::link_cwd::link_cwd_by_message;
use claudius_chat::rows::{Row, ViewOptions, rows};
use claudius_chat::tool_text::{
    files_href_at, link_href_workspace_target, looks_like_file_path, parse_line_suffix,
};
use claudius_chat::view::inline_code_view::underline;
use claudius_client::link_cwd::CwdMarker;
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, Role};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/inline_code_link_golden.json");

fn section(name: &str) -> Vec<Value> {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture parses");
    fixture["sections"][name]
        .as_array()
        .unwrap_or_else(|| panic!("no section {name}"))
        .clone()
}

fn arg(case: &Value, i: usize) -> &str {
    case["args"][i].as_str().expect("a string arg")
}

/// Runs `f` over every case, collecting the mismatches.
fn replay(name: &str, f: impl Fn(&Value) -> Value) {
    let cases = section(name);
    assert!(!cases.is_empty(), "{name} has cases");
    let bad: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let got = f(case);
            (got != case["out"])
                .then(|| format!("{}: want {} got {got}", case["args"], case["out"]))
        })
        .collect();
    assert!(
        bad.is_empty(),
        "{name}: {} of {} differ\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

#[test]
fn looks_like_file_path_matches_the_ts() {
    replay("looksLikeFilePath", |c| {
        json!(looks_like_file_path(arg(c, 0)))
    });
}

#[test]
fn parse_line_suffix_matches_the_ts() {
    replay("parseLineSuffix", |c| {
        let t = parse_line_suffix(arg(c, 0));
        let mut out = json!({ "path": t.path });
        if let Some(line) = t.line {
            out["line"] = json!(line);
        }
        if let Some(col) = t.col {
            out["col"] = json!(col);
        }
        out
    });
}

#[test]
fn inline_code_links_match_the_drawn_ts() {
    replay("inlineCode", |c| {
        let base = InlineLinkBase {
            workspace_id: "ws1".into(),
            cwd: arg(c, 1).to_owned(),
            agent_cwd: c["args"][2].as_str().map(str::to_owned),
        };
        match base.link(arg(c, 0)) {
            Some(l) => json!({ "href": l.href, "title": l.title, "text": l.text }),
            None => Value::Null,
        }
    });
}

#[test]
fn the_link_is_the_code_chip_in_the_accent_underlined_on_hover() {
    let styles = section("styles");
    let class = |i: usize| -> Vec<String> {
        styles[i]["out"]["class"]
            .as_str()
            .unwrap()
            .split(' ')
            .map(str::to_owned)
            .collect()
    };
    let (link, code) = (class(0), class(1));
    assert_eq!(styles[0]["out"]["tag"], "a");
    assert_eq!(styles[1]["out"]["tag"], "code");
    // Same window (no `target`), left to right like the code chip.
    assert_eq!(styles[0]["out"]["target"], Value::Null);
    assert_eq!(styles[0]["out"]["dir"], "ltr");
    // The chip's box and font (`INLINE_CODE_CLASS`), then the accent text
    // and the underline on hover the native chip adds.
    assert_eq!(
        code,
        [
            "rounded",
            "bg-[var(--panel-2)]",
            "px-1",
            "py-0.5",
            "font-mono",
            "text-[0.85em]"
        ]
    );
    assert_eq!(link[..code.len()], code[..]);
    assert_eq!(
        link[code.len()..],
        [
            "text-[var(--accent)]",
            "underline-offset-2",
            "hover:underline"
        ]
    );
}

/// A case's markers: `[afterUuid, cwd]`, or `[afterUuid]` with no `cwd`.
fn markers(v: &Value) -> Vec<CwdMarker> {
    v.as_array()
        .expect("markers")
        .iter()
        .map(|m| CwdMarker {
            after_uuid: m[0].as_str().map(str::to_owned),
            cwd: m.get(1).cloned(),
        })
        .collect()
}

#[test]
fn link_cwd_by_message_matches_the_ts() {
    replay("linkCwdByMessage", |c| {
        let uuids: Vec<&str> = c["args"][0]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u.as_str().unwrap())
            .collect();
        let links = link_cwd_by_message(uuids.iter().copied(), &markers(&c["args"][1]));
        json!(
            uuids
                .iter()
                .map(|u| links.get(*u).map(|c| c.to_string()))
                .collect::<Vec<_>>()
        )
    });
}

/// A transcript's rows: the folder each one carries from the row builder,
/// and each snippet's link under it, as the view draws it (an inline-code
/// span through [`InlineLinkBase::link`], a markdown href through
/// `LinkRoute::href`'s `link_href_workspace_target`).
#[test]
fn each_rows_links_match_the_drawn_ts() {
    replay("rows", |c| {
        let cwd = arg(c, 2);
        let case_rows = c["args"][0].as_array().unwrap();
        let mut state = ChatState::new("golden");
        for r in case_rows {
            let uuid = r[0].as_str().unwrap();
            let text: Vec<&str> = r[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect();
            let role = if uuid.starts_with('u') {
                Role::User
            } else {
                Role::Assistant
            };
            let block = DisplayBlock::Text {
                text: text.join(" "),
            };
            state
                .messages
                .push(Arc::new(DisplayMessage::new(uuid, role, vec![block])));
        }
        state.cwd_markers = markers(&c["args"][1]);
        let t = rows(&state, &ViewOptions::default());
        let folder = |uuid: &str| -> Option<String> {
            t.rows
                .iter()
                .find_map(|row| match row {
                    Row::User(u) if u.uuid == uuid => {
                        Some(u.link_cwd.as_deref().map(str::to_owned))
                    }
                    Row::Assistant(a) if a.uuid == uuid => {
                        Some(a.link_cwd.as_deref().map(str::to_owned))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("a row for {uuid}"))
        };
        json!(
            case_rows
                .iter()
                .map(|r| {
                    let uuid = r[0].as_str().unwrap();
                    let agent_cwd = folder(uuid);
                    let base = InlineLinkBase {
                        workspace_id: "ws1".into(),
                        cwd: cwd.to_owned(),
                        agent_cwd: agent_cwd.clone(),
                    };
                    let spans: Vec<Value> = r[1]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|s| {
                            let s = s.as_str().unwrap();
                            if let Some(code) =
                                s.strip_prefix('`').and_then(|s| s.strip_suffix('`'))
                            {
                                return base.link(code).map_or(
                                    Value::Null,
                                    |l| json!({ "href": l.href, "title": l.title }),
                                );
                            }
                            let href = s
                                .split_once("](")
                                .and_then(|(_, h)| h.strip_suffix(')'))
                                .expect("a markdown link");
                            link_href_workspace_target(href, cwd, agent_cwd.as_deref()).map_or(
                                Value::Null,
                                |t| {
                                    json!({
                                        "href": files_href_at("ws1", &t.path, t.line),
                                        "title": Value::Null,
                                    })
                                },
                            )
                        })
                        .collect();
                    json!({ "uuid": uuid, "agentCwd": agent_cwd, "spans": spans })
                })
                .collect::<Vec<_>>()
        )
    });
}

/// U21p11b: where Chromium draws `hover:underline underline-offset-2` for
/// Geist Mono at each size and quarter-px baseline, and the line the
/// native chip draws for the same baseline and size.
#[test]
fn the_underline_is_where_chromium_draws_it() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/inline_code_underline_golden.json"))
            .expect("the fixture parses");
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 60);
    let bad: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let f = |v: &Value| v.as_f64().unwrap() as f32;
            let (top, thickness) = underline(gpui::px(f(&c["baseline"])), f(&c["size"]));
            let want = (f(&c["underline"]["top"]), f(&c["underline"]["thickness"]));
            let got = (f32::from(top), f32::from(thickness));
            (got != want).then(|| format!("{c}: got {got:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
