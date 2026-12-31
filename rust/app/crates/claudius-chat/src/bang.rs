//! A code block's `!` command (GF06): `components/chat/CodeBlock.tsx` and
//! `lib/client/sendBash.ts`, no GPUI.

use claudius_agent::js;
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use serde_json::{Map, Value, json};

use crate::message_actions::encode_component;

/// `SHELL_LANGS`.
const SHELL_LANGS: [&str; 5] = ["bash", "sh", "shell", "zsh", "console"];

/// The stderr of a run that got no answer.
pub const FAILED: &str = "Bash execution failed (network or server error).";

/// `commandNeedsSudo` (sendBash.ts:37): the trimmed command matches
/// `/^sudo\b/`.
pub fn command_needs_sudo(command: &str) -> bool {
    match js::trim(command).strip_prefix("sudo") {
        Some(rest) => !rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'),
        None => false,
    }
}

/// `extractBangCommand`: the command of a fence whose code starts with
/// `!`, without the marker and one space after it.
pub fn extract_bang_command(code: &str) -> Option<&str> {
    let body = code
        .trim_start_matches(js::is_whitespace)
        .strip_prefix('!')?;
    Some(body.strip_prefix(' ').unwrap_or(body))
}

/// `isExecutable`'s command: a shell fence with a command after its `!`.
pub fn executable<'a>(lang: Option<&str>, code: &'a str) -> Option<&'a str> {
    if !lang.is_some_and(|l| SHELL_LANGS.contains(&l)) {
        return None;
    }
    extract_bang_command(code).filter(|c| !js::trim(c).is_empty())
}

/// `sendBash`'s request; `password` goes with this one request only.
pub fn bash_request(session: &str, command: &str, password: Option<&str>) -> FetchRequest {
    let mut body = Map::new();
    body.insert("command".into(), json!(command));
    if let Some(p) = password {
        body.insert("sudoPassword".into(), json!(p));
    }
    FetchRequest {
        id: FetchId(0),
        method: "POST",
        url: format!("/api/sessions/{}/bash", encode_component(session)),
        headers: vec![("Content-Type", "application/json")],
        body: Some(js::stringify(&Value::Object(body))),
    }
}

/// `RunResult`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: f64,
    pub truncated: bool,
    pub timed_out: bool,
}

impl RunResult {
    pub fn success(&self) -> bool {
        self.exit_code == 0. && !self.timed_out
    }
}

/// `sendBash`'s answer as the block shows it; one that isn't a 2xx with
/// JSON is [`FAILED`].
pub fn bash_result(outcome: &FetchOutcome) -> RunResult {
    let answer = match outcome {
        FetchOutcome::Response { body, .. } if outcome.ok() => {
            serde_json::from_str::<Value>(body.trim_start_matches('\u{feff}')).ok()
        }
        _ => None,
    };
    let Some(answer) = answer.filter(Value::is_object) else {
        return RunResult {
            stdout: String::new(),
            stderr: FAILED.into(),
            exit_code: -1.,
            truncated: false,
            timed_out: false,
        };
    };
    let text = |k: &str| answer[k].as_str().unwrap_or_default().to_owned();
    RunResult {
        stdout: text("stdout"),
        stderr: text("stderr"),
        exit_code: answer["exitCode"].as_f64().unwrap_or(-1.),
        truncated: js::truthy(&answer["truncated"]),
        timed_out: js::truthy(&answer["timedOut"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_shell_fence_marked_with_a_bang_runs() {
        assert_eq!(executable(Some("bash"), "!ls"), Some("ls"));
        assert_eq!(executable(Some("sh"), "\n  ! ls -la"), Some("ls -la"));
        assert_eq!(
            executable(Some("zsh"), "!cd app\n!pwd"),
            Some("cd app\n!pwd")
        );
        assert_eq!(executable(Some("bash"), "ls -la"), None);
        assert_eq!(executable(Some("bash"), "! "), None);
        assert_eq!(executable(Some("js"), "!ls"), None);
        assert_eq!(executable(None, "!ls"), None);
    }
}
