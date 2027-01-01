//! Installing a plugin from the Plugins page (GF1061).
//!
//! The page sends `/plugin install <ref>` to a chat as a message. Claude Code
//! has no `/plugin` outside its own screen, so in the TS that only reaches the
//! model. Here the input route runs `claude plugin install` instead: the
//! chat's own CLI, folder and account, user scope as the page says. The
//! outcome is the answer, and a line in the chat, where the page tells people
//! to look.

use std::process::Stdio;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use claudius_agent::js;
use claudius_core::log;
use claudius_core::session::Session;
use serde_json::{Value, json};

/// Cloning a marketplace can take a while.
const LIMIT: Duration = Duration::from_secs(300);

/// What the page asks to install: a body with this text and nothing else.
/// One typed in a chat carries a `uuid`.
pub fn asked(body: &Value) -> Option<&str> {
    let body = body.as_object().filter(|b| b.len() == 1)?;
    let plugin = js::trim(
        body.get("text")?
            .as_str()?
            .strip_prefix("/plugin install ")?,
    );
    (!plugin.is_empty()).then_some(plugin)
}

/// The arguments for `<plugin>[ --marketplace <source>]`.
fn arguments(plugin: &str) -> Result<Vec<&str>, &'static str> {
    let words: Vec<&str> = plugin
        .split(js::is_whitespace)
        .filter(|w| !w.is_empty())
        .collect();
    let (name, source) = match words[..] {
        [name] => (name, None),
        [name, "--marketplace", source] => (name, Some(source)),
        [_, "--marketplace"] => return Err("Missing a marketplace source after --marketplace."),
        _ => return Err("A plugin reference can't contain spaces."),
    };
    if name.starts_with('-') || source.is_some_and(|s| s.starts_with('-')) {
        return Err("A plugin reference can't start with a dash.");
    }
    let mut args = vec!["plugin", "install", name, "--json"];
    args.extend(source.iter().flat_map(|s| ["--marketplace", s]));
    Ok(args)
}

pub async fn install(s: &Session, plugin: &str) -> Response {
    let args = match arguments(plugin) {
        Ok(args) => args,
        Err(why) => return error(StatusCode::BAD_REQUEST, why),
    };
    let done = run(s, &args).await;
    let line = match &done {
        Ok(said) => said.clone(),
        Err(why) => format!("Couldn't install {plugin}: {why}"),
    };
    s.broadcast(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "local_command_output", "content": line,
        "uuid": uuid::Uuid::new_v4().to_string(), "session_id": s.id,
    }}));
    if let Err(why) = done {
        tracing::warn!(target: log::API, "[input] plugin install: {why}");
        return error(StatusCode::INTERNAL_SERVER_ERROR, &why);
    }
    // It is installed either way; the page has a Reload of its own.
    let _ = s.reload_plugins(true).await;
    axum::Json(json!({"ok": true, "queued": false})).into_response()
}

fn error(status: StatusCode, why: &str) -> Response {
    (status, axum::Json(json!({"error": why}))).into_response()
}

/// What the CLI said, or why it didn't install. With `--json` its last line
/// is `{command, outcome, message, …}`; a wrong use says why on stderr. It
/// refuses a plugin that wants to run a command of its own: nobody is there
/// to agree to it.
async fn run(s: &Session, args: &[&str]) -> Result<String, String> {
    let mut command = s
        .cli_command(args)
        .ok_or("The claude program wasn't found.")?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(LIMIT, command.output())
        .await
        .map_err(|_| "Claude Code took too long and was stopped.".to_owned())?
        .map_err(|e| format!("Claude Code couldn't be started: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout.lines().rev().find(|l| !l.trim().is_empty());
    let result = last.and_then(|l| serde_json::from_str::<Value>(l).ok());
    let message = result
        .as_ref()
        .and_then(|r| r["message"].as_str())
        .map(js::trim)
        .filter(|m| !m.is_empty());
    if out.status.success() && result.as_ref().is_none_or(|r| r["outcome"] != "failed") {
        return Ok(message.unwrap_or("The plugin is installed.").to_owned());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(match (message, js::trim(&stderr)) {
        (Some(message), _) => message.to_owned(),
        (None, "") => format!("Claude Code ended with {}.", out.status),
        (None, why) => why.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pages_request_is_an_install() {
        assert_eq!(asked(&json!({"text": "/plugin install a@b "})), Some("a@b"));
        for other in [
            json!({"text": "/plugin install a@b", "uuid": "u"}),
            json!({"text": "/plugin install "}),
            json!({"text": "/plugin"}),
            json!({"text": 1}),
            json!("/plugin install a@b"),
        ] {
            assert_eq!(asked(&other), None, "{other}");
        }
    }

    #[test]
    fn the_reference_becomes_arguments() {
        let all = |p| arguments(p).map(|a| a.join(" "));
        assert_eq!(all("a@b").unwrap(), "plugin install a@b --json");
        assert_eq!(
            all("a --marketplace o/r").unwrap(),
            "plugin install a --json --marketplace o/r"
        );
        for wrong in [
            "--yes",
            "a b",
            "a --marketplace",
            "a --marketplace --yes",
            "a --yes b",
        ] {
            assert!(all(wrong).is_err(), "{wrong}");
        }
    }
}
