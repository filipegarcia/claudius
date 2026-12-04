//! The native slash dispatch against the real `handleSend` / `runNative`
//! (U07d, U10c): `rust/scripts/composer-dispatch-golden.mjs` cuts both out
//! of ChatSurface.tsx, runs them over recording stubs and writes every stub
//! call, in order; [`claudius_composer::dispatch`] must make the same calls
//! from the same facts, before the return and after the one awaited reply.

use claudius_client::effect::FetchOutcome;
use claudius_client::queue::SendOpts;
use claudius_composer::SessionCall;
use claudius_composer::dispatch::{
    Action, Host, PickerClaim, SendFacts, Settled, Then, handle_send, settle,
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

fn opts_json(o: &Option<SendOpts>) -> Value {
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
            ..
        } => vec![json!([
            "send",
            text,
            if *with { images.clone() } else { Value::Null },
            opts_json(opts)
        ])],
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
        let facts = facts_of(&c["facts"]);
        let images = &c["images"];
        let text = c["text"].as_str().unwrap();
        let actions = handle_send(
            text,
            images.as_array().is_some_and(|a| !a.is_empty()),
            c["fromSuggestion"] == true,
            &facts,
        );
        let sync: Vec<Value> = actions.iter().flat_map(|a| records(a, images)).collect();
        // The one awaited reply, for the continuation the actions carry.
        let mut later = Vec::new();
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
        }
        let out = c["out"].as_array().unwrap();
        let n = c["sync"].as_u64().unwrap() as usize;
        let ret = actions.iter().any(|a| {
            matches!(
                a,
                Action::Send {
                    delivered: true,
                    ..
                }
            )
        });
        let want_ret = c["ret"] == "promise";
        if sync != out[..n] || later != out[n..] || ret != want_ret {
            failures.push(format!(
                "{name}:\n  ts   {:?} | {:?} ret {want_ret}\n  rust {sync:?} | {later:?} ret {ret}",
                &out[..n],
                &out[n..]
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
