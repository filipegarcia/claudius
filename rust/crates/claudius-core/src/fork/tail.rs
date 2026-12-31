//! The rows after the one a fork is cut at that it copies all the same (SDK
//! 0.3.358's `W4` and `M4`): a plugin's kept state, and what `/compact`
//! carries over.

use claudius_agent::js;
use serde_json::{Value, json};

use super::{parent, str_field, ty, uuid};
use crate::transcript::Obj;

/// The attachments a `/compact` is followed by that a fork needs (`VJe`).
const CARRIED: [&str; 3] = ["invoked_skills", "command_permissions", "goal_status"];

fn is_state(e: &Obj) -> bool {
    let row = e.get("pluginRow").and_then(Value::as_object);
    row.is_some_and(|r| str_field(r, "name") == Some("state:kept"))
}

fn attachment(e: &Obj) -> Option<&str> {
    str_field(e.get("attachment")?.as_object()?, "type")
}

/// Copy `e` under the last row.
fn push(rows: &mut Vec<Obj>, e: &Obj) {
    let last = rows.last().map(uuid);
    let mut e = e.clone();
    e.insert("parentUuid".into(), json!(last));
    rows.push(e);
}

/// The `state:kept` rows among `after` that hang on the last row, over any
/// that aren't messages.
pub(super) fn keep_state(rows: &mut Vec<Obj>, after: &[Obj]) {
    let mut under: Vec<&str> = Vec::new();
    let last = rows.last().map(|e| uuid(e).to_owned()).unwrap_or_default();
    for e in after {
        let followed = parent(e).is_some_and(|p| p == last || under.contains(&p));
        if matches!(ty(e), Some("user" | "assistant")) || !followed {
            continue;
        }
        under.push(uuid(e));
        if ty(e) == Some("system") && str_field(e, "content") == Some("") && is_state(e) {
            push(rows, e);
        }
    }
}

/// `M4`: `at` is the output of a `/compact`, and `after` follows it.
pub(super) fn keep_compacted(rows: &mut Vec<Obj>, at: &str, after: &[Obj]) {
    let mut n = 0;
    let mut before = at;
    while let Some(e) = after.get(n)
        && (ty(e) == Some("attachment") || is_state(e))
        && str_field(e, "parentUuid") == Some(before)
    {
        before = uuid(e);
        n += 1;
    }
    // A goal set next replaces the one that was running.
    let next = after.iter().skip(n).take(2).find_map(command);
    if next.is_some_and(|c| c.name == "/goal" && !c.args.is_empty())
        && n > 0
        && attachment(&after[n - 1]) == Some("goal_status")
    {
        n -= 1;
    }
    for e in &after[..n] {
        if attachment(e).is_some_and(|t| CARRIED.contains(&t)) {
            push(rows, e);
        }
    }
}

/// A slash command, as its prompt records it.
pub(super) struct Command {
    pub name: String,
    args: String,
}

/// `tP`: the command in an entry's last text that is one.
pub(super) fn command(e: &Obj) -> Option<Command> {
    let content = match e.get("message") {
        None | Some(Value::Null) => e.get("content"),
        Some(m) => m.get("content"),
    }?;
    match content {
        Value::String(s) => read_command(s),
        Value::Array(parts) => parts.iter().rev().find_map(|p| {
            let p = p.as_object().filter(|p| ty(p) == Some("text"))?;
            read_command(str_field(p, "text")?)
        }),
        _ => None,
    }
}

/// `jJe`: nothing but the tags of a command, each once.
fn read_command(text: &str) -> Option<Command> {
    const ARGS: &str = "command-args";
    let skip = |s| str::trim_start_matches(s, js::is_whitespace);
    let mut seen: Vec<(&str, &str)> = Vec::new();
    let mut rest = skip(text);
    while !rest.is_empty() {
        let (tag, body) = rest.strip_prefix('<')?.split_once('>')?;
        let known = [
            "command-message",
            "command-name",
            ARGS,
            "skill-format",
            "command-contents",
        ];
        if !known.contains(&tag) || seen.iter().any(|(t, _)| *t == tag) {
            return None;
        }
        let close = format!("</{tag}>");
        // The arguments may hold any tag: they go to the end, if it's theirs.
        let to_end = str::trim_end_matches(body, js::is_whitespace).strip_suffix(close.as_str());
        let (value, after) = match to_end.filter(|_| tag == ARGS) {
            Some(args) => (args, ""),
            None => body.split_once(close.as_str())?,
        };
        seen.push((tag, value));
        rest = skip(after);
    }
    let get = |tag: &str| seen.iter().find(|(t, _)| *t == tag).map(|(_, v)| *v);
    let name = js::trim(get("command-name")?);
    if name.is_empty() || get("skill-format").is_some_and(|f| f != "true") {
        return None;
    }
    Some(Command {
        name: name.to_owned(),
        args: js::trim(get(ARGS).unwrap_or_default()).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let read = |s: &str| read_command(s).map(|c| (c.name, c.args));
        let is = |n: &str, a: &str| Some((n.to_owned(), a.to_owned()));
        let name = "<command-name>/goal</command-name>";
        for (text, want) in [
            (name.to_owned(), is("/goal", "")),
            (
                format!(
                    " \n{name}\n<command-message>goal</command-message>\n<command-args> win </command-args>\n"
                ),
                is("/goal", "win"),
            ),
            (
                format!("{name}<command-args>a</command-args> b</command-args>"),
                is("/goal", "a</command-args> b"),
            ),
            (
                format!("{name}<command-args>a</command-args><command-message>x</command-message>"),
                is("/goal", "a"),
            ),
            (
                format!("{name}<skill-format>true</skill-format>"),
                is("/goal", ""),
            ),
            (format!("{name}<skill-format>false</skill-format>"), None),
            (format!("{name}{name}"), None),
            (format!("{name} and more"), None),
            (format!("say {name}"), None),
            (format!("{name}<b>x</b>"), None),
            ("<command-name> </command-name>".into(), None),
            ("<command-args>x</command-args>".into(), None),
            (String::new(), None),
        ] {
            assert_eq!(read(&text), want, "{text}");
        }
    }

    /// GF23: what the SDK 0.3.358 copies from after the cut.
    #[test]
    fn rows_after_the_cut() {
        const S: &str = "0b1e2a3c-4d5e-4f60-8a7b-9c0d1e2f3a4b";
        let row = |ty: &str, id: &str, p: &str, more: Value| {
            let mut e = json!({"type": ty, "uuid": id, "parentUuid": p, "sessionId": S});
            e.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            e
        };
        let text = |t: &str| json!({"message": {"content": t}});
        let att = |t: &str| json!({"attachment": {"type": t}});
        let state = json!({"content": "", "pluginRow": {"name": "state:kept"}});
        let command = |name: &str, args: &str| {
            text(&format!(
                "<command-name>{name}</command-name><command-args>{args}</command-args>"
            ))
        };
        // The rows copied from `after`, each under the one before it.
        let kept = |first: &str, after: Vec<Value>| -> Vec<String> {
            let mut lines = vec![
                row("user", "a", "", command(first, "")),
                row("user", "b", "a", text("out")),
            ];
            lines.extend(after);
            let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
            let file = std::path::Path::new("/none/x.jsonl");
            let buf = lines.join("\n");
            let (fork, _) =
                crate::sessions_store::fork_text(file, buf.as_bytes(), S, Some("b"), Some("t"))
                    .unwrap();
            let rows: Vec<Value> = fork
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .filter(|r: &Value| r.get("forkedFrom").is_some())
                .collect();
            for two in rows.windows(2) {
                assert_eq!(two[1]["parentUuid"], two[0]["uuid"]);
            }
            let from = |r: &Value| r["forkedFrom"]["messageUuid"].as_str().unwrap().to_owned();
            rows[2..].iter().map(from).collect()
        };
        let after = |next: Value| {
            vec![
                row("attachment", "skills", "b", att("invoked_skills")),
                row("attachment", "other", "skills", att("something")),
                row("system", "state", "other", state.clone()),
                row("attachment", "goal", "state", att("goal_status")),
                row("user", "next", "goal", next),
                row("system", "late", "next", state.clone()),
            ]
        };
        assert_eq!(
            kept("/compact", after(text("go on"))),
            ["state", "skills", "goal"]
        );
        assert_eq!(
            kept("/compact", after(command("/goal", "win"))),
            ["state", "skills"]
        );
        assert_eq!(
            kept("/compact", after(command("/goal", ""))),
            ["state", "skills", "goal"]
        );
        assert_eq!(kept("/clear", after(text("go on"))), ["state"]);
        // A row on another branch ends the run.
        let mut other = after(text("go on"));
        other[1]["parentUuid"] = json!("a");
        assert_eq!(kept("/compact", other), ["skills"]);
    }
}
