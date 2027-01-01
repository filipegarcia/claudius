//! The native slash dispatch against the real `handleSend` / `runNative`
//! (U07d, U10c): `rust/scripts/composer-dispatch-golden.mjs` cuts both out
//! of ChatSurface.tsx, runs them over recording stubs and writes every stub
//! call, in order; [`claudius_composer::dispatch`] must make the same calls
//! from the same facts, before the return and after the one awaited reply.

use claudius_client::effect::FetchOutcome;
use claudius_client::queue::SendOpts;
use claudius_composer::SessionCall;
use claudius_composer::dispatch::{
    Action, Host, PickerClaim, SendFacts, Settled, Then, handle_send_with_pastes, settle,
};
use claudius_composer::slash::SdkCommand;
use claudius_theme::prompt::PromptColor;
use serde_json::{Map, Value, json};

fn fixture() -> Value {
    let text = include_str!("fixtures/composer_dispatch_golden.json");
    serde_json::from_str(text).expect("the golden is JSON")
}

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn facts_of(f: &Value) -> SendFacts {
    let strings = |k: &str| -> Vec<String> {
        f[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let sdk = f["sdkCommands"].as_array().map(|rows| {
        rows.iter()
            .map(|r| SdkCommand {
                name: r["name"].as_str().unwrap().to_owned(),
                builtin: r.get("builtin").cloned().unwrap_or(Value::Null),
                ..SdkCommand::default()
            })
            .collect()
    });
    let waits = strings("effortWaits");
    SendFacts {
        advisor_off: false,
        session_id: s(&f["sessionId"]),
        pending: f["pending"] == true,
        pending_ask: s(&f["pendingAsk"]),
        slash_commands: strings("slashCommands"),
        sdk_commands: sdk,
        cwd: f["cwd"].clone(),
        has_goal: f["hasGoal"] == true,
        has_user_messages: f["hasUserMessages"] == true,
        last_assistant_text: f["assistantTexts"].as_array().map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        }),
        effort: s(&f["effort"]),
        applied_effort: s(&f["appliedEffort"]),
        ultracode: f["ultracode"] == true,
        effort_waits: claudius_composer::dispatch::helpers::effort_levels()
            .iter()
            .map(|l| ((*l).to_owned(), waits.iter().any(|w| w == l)))
            .collect(),
        prompt_color: f["promptColor"].as_str().and_then(PromptColor::from_name),
        cleared_from: s(&f["clearedFrom"]),
        picker: PickerClaim {
            open: f["claimOpen"] == true,
            fast: f["claimFast"] == true,
        },
        is_zen: f["isZen"] == true,
        is_electron: f["isElectron"] == true,
        workspace_id: s(&f["workspaceId"]),
        random: f["random"].as_f64().unwrap(),
    }
}

fn opts_json(o: &Option<SendOpts>, expect_session: &Option<String>) -> Value {
    let Some(o) = o else { return Value::Null };
    let mut m = Map::new();
    for (on, k) in [
        (o.as_slash_command, "asSlashCommand"),
        (o.reports_failure_inline, "reportsFailureInline"),
        (o.from_suggestion, "fromSuggestion"),
        (o.from_goal, "fromGoal"),
    ] {
        if on {
            m.insert(k.into(), json!(true));
        }
    }
    if let Some(id) = expect_session {
        m.insert("expectSessionId".into(), json!(id));
    }
    if !o.inline_pastes.is_empty() {
        m.insert("inlinePastes".into(), json!(o.inline_pastes));
    }
    Value::Object(m)
}

/// The stub calls an action stands for, as the recorder writes them.
fn records(a: &Action, images: &Value) -> Vec<Value> {
    match a {
        Action::DeclineAsk { request_id } => vec![json!(["submitAskAnswer", request_id, []])],
        Action::Send {
            text,
            images: with,
            opts,
            expect_session,
            ..
        } => vec![json!([
            "send",
            text,
            if *with { images.clone() } else { Value::Null },
            opts_json(opts, expect_session)
        ])],
        Action::Undelivered { .. } => Vec::new(),
        Action::Announce(m) => vec![json!(["announce", m])],
        Action::Toast { text, ms } => vec![json!(["toast", text, ms.map(|m| m as u64)])],
        Action::Host(h) => match h {
            Host::Help { topic } => vec![
                json!(["setHelpTopicName", topic]),
                json!(["setOverlay", "help"]),
            ],
            Host::Overlay(o) => vec![json!(["setOverlay", o])],
            Host::Navigate(u) => vec![json!(["push", u])],
            Host::External(u) => vec![json!(["window.open", u, "_blank", "noopener,noreferrer"])],
            Host::OpenPage(u) => vec![json!(["window.open", u, "_blank", null])],
            Host::ModelPicker { fast } => vec![json!([
                "requestOpenModelPicker",
                if *fast {
                    json!({"focus": "fast"})
                } else {
                    Value::Null
                }
            ])],
            Host::AdvisorPicker => vec![json!(["dispatchEvent", "claudius:open-advisor-picker"])],
            Host::Focus(Some(l)) => vec![json!(["setFocusLevel", l])],
            Host::Focus(None) => vec![json!(["cycleFocus"])],
            Host::EditGoal => vec![json!(["setGoalEditNonce"])],
            Host::Theme(n) => vec![
                json!(["localStorage.setItem", "claudius.theme", n]),
                json!(["dataset", "theme", n]),
            ],
            Host::Copy(t) => vec![json!(["clipboard.writeText", t])],
        },
        Action::Call { call, .. } => vec![match call {
            SessionCall::CreateNewSession => json!(["createNewSession"]),
            SessionCall::RenameTitle { title } => json!(["renameTitle", title]),
            SessionCall::SetGoal { text } => json!(["setGoal", text]),
            SessionCall::ClearGoal => json!(["clearGoal"]),
            SessionCall::SetModel { model, source } => json!(["setModel", model, source]),
            SessionCall::SetPermissionMode { mode } => json!(["setPermissionMode", mode]),
            SessionCall::SetEffort {
                level,
                session_only,
            } => json!(["setEffort", level, {"sessionOnly": session_only}]),
            SessionCall::SetUltracode { on } => json!(["setUltracode", on]),
            SessionCall::SetAdvisorModel { model } => json!(["setAdvisorModel", model]),
            SessionCall::RequestRecap { origin } => json!(["requestRecap", origin]),
            other => panic!("not a dispatch call: {other:?}"),
        }],
        Action::Fetch {
            method,
            url,
            headers,
            body,
            ..
        } => {
            let init = if *method == "GET" && headers.is_empty() && body.is_none() {
                Value::Null
            } else {
                let mut m = Map::new();
                m.insert("method".into(), json!(method));
                if !headers.is_empty() {
                    let h: Map<String, Value> = headers
                        .iter()
                        .map(|(k, v)| ((*k).to_owned(), json!(v)))
                        .collect();
                    m.insert("headers".into(), Value::Object(h));
                }
                if let Some(b) = body {
                    m.insert("body".into(), json!(b));
                }
                Value::Object(m)
            };
            vec![json!(["fetch", url, init])]
        }
        Action::PromptColor { session_id, color } => vec![json!([
            "setPromptColor",
            {"sessionId": session_id, "name": color.map(|c| c.name())}
        ])],
        Action::ClearedFrom { session, from } => vec![
            json!(["sessionStorage.setItem", format!("cleared:{session}"), from]),
            json!(["setClearedFromSessionId", from]),
        ],
        Action::ForgetClearedFrom { session } => {
            let mut v = vec![json!(["setClearedFromSessionId", null])];
            if let Some(s) = session {
                v.push(json!(["sessionStorage.removeItem", format!("cleared:{s}")]));
            }
            v
        }
        Action::Copy { text } => vec![json!(["clipboard.writeText", text])],
    }
}

fn outcome_of(reply: &Value) -> FetchOutcome {
    match &reply["fetch"] {
        Value::Object(r) => FetchOutcome::Response {
            status: r["status"].as_u64().unwrap() as u16,
            body: r["body"].as_str().unwrap().to_owned(),
        },
        _ => FetchOutcome::Failed("Failed to fetch".into()),
    }
}

#[test]
fn the_dispatch_makes_the_calls_the_ts_makes() {
    let fx = fixture();
    let cases = fx["cases"].as_array().unwrap();
    assert!(cases.len() > 200, "{} cases", cases.len());
    let mut failures = Vec::new();
    for c in cases {
        let name = c["name"].as_str().unwrap();
        // Runs here instead of "Unknown command" (GF1076; `dispatch/tests.rs`).
        // And nothing is asked for a chat without a folder (GF389).
        if matches!(name, "an alias, other case" | "add-dir, no cwd") {
            continue;
        }
        // The text waits until plan mode is on (`dispatch/tests.rs`).
        if name == "/plan write the tests first" {
            continue;
        }
        let facts = facts_of(&c["facts"]);
        let images = &c["images"];
        let text = c["text"].as_str().unwrap();
        let pastes = c["inlinePastes"].as_array().map_or_else(Vec::new, |a| {
            a.iter().map(|p| p.as_str().unwrap().to_owned()).collect()
        });
        let actions = handle_send_with_pastes(
            text,
            images.as_array().is_some_and(|a| !a.is_empty()),
            c["fromSuggestion"] == true,
            pastes,
            &facts,
        );
        let sync: Vec<Value> = actions.iter().flat_map(|a| records(a, images)).collect();
        // The one awaited reply, for the continuation the actions carry.
        let mut later = Vec::new();
        let mut settled_actions = Vec::new();
        for a in &actions {
            let settled = match a {
                Action::Call { then: Some(t), .. } => {
                    let v = c["reply"].get("call");
                    settle(t, Settled::Call(v))
                }
                Action::Fetch { then, .. } => {
                    let o = outcome_of(&c["reply"]);
                    settle(then, Settled::Fetch(&o))
                }
                Action::Copy { .. } => settle(&Then::Copied, Settled::Call(None)),
                _ => continue,
            };
            later.extend(settled.iter().flat_map(|a| records(a, images)));
            settled_actions.extend(settled);
        }
        let out = c["out"].as_array().unwrap();
        let n = c["sync"].as_u64().unwrap() as usize;
        // What the returned promise settles to: the (stubbed, `{ ok: true
        // }`) send it carries, or an outcome with no send.
        let returned = |a: &Action| match a {
            Action::Send {
                delivered: true, ..
            } => Some(json!({"ok": true})),
            Action::Undelivered { error } => Some(json!({"ok": false, "error": error})),
            Action::Call {
                then: Some(Then::GoalStart(g)),
                ..
            } if g.delivered => Some(Value::Null),
            _ => None,
        };
        let ret = actions.iter().any(|a| returned(a).is_some());
        let resolved = actions
            .iter()
            .chain(&settled_actions)
            .filter_map(returned)
            .rfind(|v| !v.is_null())
            .unwrap_or(Value::Null);
        let want_ret = c["ret"] == "promise";
        if sync != out[..n] || later != out[n..] || ret != want_ret || resolved != c["resolved"] {
            failures.push(format!(
                "{name}:\n  ts   {:?} | {:?} ret {want_ret} -> {}\n  rust {sync:?} | {later:?} ret {ret} -> {resolved}",
                &out[..n],
                &out[n..],
                c["resolved"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
