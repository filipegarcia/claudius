//! The marks a chat's transcript carries beside its messages, and how a fork
//! takes them over (SDK 0.3.358: `ig.read` and `B4`; `O4`, `R4`, `x4`).
//!
//! | Line | Read from | Written |
//! |---|---|---|
//! | `hybrid-organization` | any | one per organization, lower case |
//! | `session-owner` | any | the first restricted one with an account |
//! | `curious-sprout` | any | all merged into one |
//! | `isolation-latch` | any | `side: "connectors"` once one says so |
//! | `ended-by-model` | any | if the copied end belongs to such a session |
//! | `memory-mode` | the forked session | each, after the messages |
//!
//! The SDK drops a line of the first two and of `isolation-latch` that it
//! can't place: another side, an owner without an account, a restriction it
//! doesn't know. Here a fork keeps such a line as it is, under its own
//! session id: it may hold a chat back in a way the CLI knows.

use std::collections::HashMap;

use claudius_agent::js;
use serde_json::{Value, json};

use crate::js_date;
use crate::transcript::Obj;

/// The restriction the SDK knows (`NJe`).
const RESTRICTION: &str = "ldr";

/// The line types read here, and `history-suppression`: those are also read
/// behind a byte-order mark (the SDK does that for `session-owner` alone).
pub(super) fn is_mark(ty: Option<&str>) -> bool {
    matches!(
        ty,
        Some(
            "history-suppression"
                | "hybrid-organization"
                | "session-owner"
                | "curious-sprout"
                | "isolation-latch"
                | "ended-by-model"
                | "memory-mode"
        )
    )
}

/// The marks of a source transcript.
#[derive(Debug, Default)]
pub struct Marks {
    organizations: Vec<String>,
    owner: Option<Obj>,
    sprout: Option<Obj>,
    connectors: bool,
    /// `isolation-latch` lines kept as they are, then the other types'.
    kept_latches: Vec<Obj>,
    kept: Vec<Obj>,
    /// The `sessionId` of each `ended-by-model` line.
    ended: Vec<Option<Value>>,
    memory_modes: Vec<Obj>,
    /// A mark had a part that couldn't be read: the fork must not go on
    /// without it.
    pub(super) cut: bool,
}

fn text<'a>(o: &'a Obj, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn keep(list: &mut Vec<Obj>, e: &Obj) {
    let mut e = e.clone();
    e.insert("sessionId".into(), Value::Null);
    if !list.contains(&e) {
        list.push(e);
    }
}

impl Marks {
    /// Read one line; `false` when it isn't a mark.
    pub(super) fn line(&mut self, e: &Obj, cut: bool, session_id: &str) -> bool {
        let ty = text(e, "type");
        match ty {
            Some("hybrid-organization") => {
                match text(e, "organizationUuid")
                    .and_then(|s| uuid::Uuid::try_parse(s).ok().filter(|_| s.len() == 36))
                {
                    Some(id) => {
                        let id = id.to_string();
                        if !self.organizations.contains(&id) {
                            self.organizations.push(id);
                        }
                    }
                    None => keep(&mut self.kept, e),
                }
            }
            Some("session-owner") => self.owner(e),
            Some("curious-sprout") => {
                self.sprout = Some(merge_sprout(self.sprout.take().unwrap_or_default(), e));
            }
            Some("isolation-latch") => {
                if e.get("side").is_some_and(|s| js::truthy(s) && s != "web") {
                    self.connectors = true;
                } else {
                    keep(&mut self.kept_latches, e);
                }
            }
            Some("ended-by-model") => self.ended.push(e.get("sessionId").cloned()),
            Some("memory-mode") if text(e, "sessionId") == Some(session_id) => {
                self.memory_modes.push(e.clone());
            }
            _ => return false,
        }
        self.cut |= cut;
        true
    }

    /// `R4`, and the first restricted owner stays.
    fn owner(&mut self, e: &Obj) {
        let restricted = match e.get("restricted") {
            Some(Value::Array(r)) if !r.is_empty() => r.clone(),
            // Restricted in a way of its own.
            Some(r) if js::truthy(r) && !r.is_array() => return keep(&mut self.kept, e),
            _ => return,
        };
        let account = text(e, "accountUuid").filter(|a| !a.is_empty());
        let (Some(account), true) = (account, restricted.iter().any(|r| r == RESTRICTION)) else {
            return keep(&mut self.kept, e);
        };
        if let Some(first) = &self.owner {
            let known = first.get("restricted").and_then(Value::as_array);
            if !restricted
                .iter()
                .all(|r| known.is_some_and(|k| k.contains(r)))
            {
                keep(&mut self.kept, e);
            }
            return;
        }
        let mut o = Obj::new();
        o.insert("type".into(), json!("session-owner"));
        o.insert("accountUuid".into(), json!(account));
        if let Some(id) = text(e, "organizationUuid") {
            o.insert("organizationUuid".into(), json!(id));
        }
        o.insert("restricted".into(), Value::Array(restricted));
        if let Some(via) = text(e, "via").filter(|v| matches!(*v, "login" | "console")) {
            o.insert("via".into(), json!(via));
        }
        if let Some(id) = text(e, "workspaceId").filter(|w| w.starts_with("wrkspc_")) {
            o.insert("workspaceId".into(), json!(id));
        }
        if let Some(id) = text(e, "profileAccountUuid").filter(|a| !a.is_empty()) {
            o.insert("profileAccountUuid".into(), json!(id));
        }
        self.owner = Some(o);
    }

    /// The marks written before the messages, up to the request routes.
    pub(super) fn before(&self, fork_id: &str) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        for id in &self.organizations {
            out.push(json!({"type": "hybrid-organization", "sessionId": fork_id, "organizationUuid": id}));
        }
        let under_fork = |o: &Obj| {
            let mut o = o.clone();
            o.insert("sessionId".into(), json!(fork_id));
            Value::Object(o)
        };
        out.extend(self.owner.iter().chain(&self.kept).map(under_fork));
        if let Some(sprout) = &self.sprout {
            let mut o = Obj::new();
            o.insert("type".into(), json!("curious-sprout"));
            o.insert("sessionId".into(), json!(fork_id));
            o.extend(sprout.clone());
            out.push(Value::Object(o));
        }
        // The SDK's own last, should a later one count for more.
        out.extend(self.kept_latches.iter().map(under_fork));
        if self.connectors {
            out.push(
                json!({"type": "isolation-latch", "side": "connectors", "sessionId": fork_id}),
            );
        }
        out
    }

    /// `isEnded(rows)`: a row since the last one without a parent is of a
    /// session its model ended. `rows` are the copied ones as in the source.
    pub(super) fn is_ended(&self, rows: &[&Obj]) -> bool {
        let start = rows
            .iter()
            .rposition(|r| !r.get("parentUuid").is_some_and(js::truthy));
        rows[start.unwrap_or(0)..]
            .iter()
            .any(|r| self.ended.contains(&r.get("sessionId").cloned()))
    }

    /// The marks written after the messages, `ids` naming the copied rows.
    pub(super) fn after(&self, fork_id: &str, ids: &HashMap<String, String>) -> Vec<Value> {
        let modes = self.memory_modes.iter().map(|m| {
            let mut m = m.clone();
            m.insert("sessionId".into(), json!(fork_id));
            if let Some(new) = text(&m, "afterUuid").and_then(|id| ids.get(id)) {
                m.insert("afterUuid".into(), json!(new));
            }
            Value::Object(m)
        });
        modes.collect()
    }
}

/// `x4(old, line)`: the earliest beginning, as long as every line names one
/// account and organization.
fn merge_sprout(mut old: Obj, line: &Obj) -> Obj {
    const FIELDS: [&str; 3] = ["began", "account", "organization"];
    let is_mixed = line.contains_key("isMixed");
    if !is_mixed && !FIELDS.iter().any(|k| line.contains_key(*k)) {
        return old;
    }
    let mixed = || Obj::from_iter([("isMixed".to_owned(), Value::Bool(true))]);
    let [Some(began), Some(account), Some(organization)] = FIELDS.map(|k| text(line, k)) else {
        return mixed();
    };
    let at = Some(began)
        .filter(|b| is_instant(b))
        .and_then(js_date::date_parse);
    let (Some(at), false, false) = (at, is_mixed, old.contains_key("isMixed")) else {
        return mixed();
    };
    let Some(before) = text(&old, "began") else {
        return FIELDS
            .iter()
            .map(|k| ((*k).to_owned(), line[*k].clone()))
            .collect();
    };
    if text(&old, "account") != Some(account) || text(&old, "organization") != Some(organization) {
        return mixed();
    }
    let known = js_date::date_parse(before);
    if known.is_some_and(|known| at < known || (at == known && began < before)) {
        old.insert("began".into(), json!(began));
    }
    old
}

/// `/^\d{4}-\d\d-\d\dT[\d:.]+(Z|[+-]\d\d:\d\d)$/`
fn is_instant(s: &str) -> bool {
    /// Whether `s` is `shape`, a `0` standing for any digit.
    fn like(s: &str, shape: &str) -> bool {
        s.len() == shape.len()
            && s.bytes().zip(shape.bytes()).all(|(b, p)| match p {
                b'0' => b.is_ascii_digit(),
                p => b == p,
            })
    }
    let Some((day, time)) = s.split_once('T') else {
        return false;
    };
    let clock = time.strip_suffix('Z').or_else(|| {
        let (clock, zone) = time.split_at_checked(time.len().checked_sub(6)?)?;
        (like(zone, "+00:00") || like(zone, "-00:00")).then_some(clock)
    });
    like(day, "0000-00-00")
        && clock.is_some_and(|c| {
            !c.is_empty()
                && c.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions_store::fork_text;

    const S: &str = "0b1e2a3c-4d5e-4f60-8a7b-9c0d1e2f3a4b";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";
    const ORG: &str = "abcdef00-1111-4111-8111-00000000000a";

    fn row(ty: &str, id: &str, parent: Option<&str>, sid: &str) -> String {
        json!({"type": ty, "uuid": id, "parentUuid": parent, "sessionId": sid,
            "message": {"role": ty, "content": id}})
        .to_string()
    }

    /// The lines beside the messages of a fork of `lines`, its id as `F`.
    fn fork(lines: &[String], at: Option<&str>) -> anyhow::Result<Vec<String>> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(format!("{S}.jsonl"));
        let (text, id) = fork_text(&file, lines.join("\n").as_bytes(), S, at, Some("t"))?;
        let marks = text.replace(&id, "F");
        Ok(marks
            .lines()
            .filter(|l| !l.contains(r#""uuid":"#) && !l.contains("api-request-route"))
            .map(str::to_owned)
            .collect())
    }

    /// The same for rows a, b, c, d and then `marks`.
    fn marks(marks: &[Value]) -> Vec<String> {
        fork(&with(marks), None).unwrap()
    }

    fn with(marks: &[Value]) -> Vec<String> {
        let mut lines = vec![
            row("user", "a", None, S),
            row("assistant", "b", Some("a"), S),
            row("user", "c", Some("b"), S),
            row("assistant", "d", Some("c"), S),
        ];
        lines.extend(marks.iter().map(Value::to_string));
        lines
    }

    /// GF20: what SDK 0.3.358 writes for these lines, wherever they stand.
    #[test]
    fn a_fork_carries_the_marks_of_its_chat() {
        let lines = [
            json!({"type": "memory-mode", "mode": "on", "afterUuid": "zz", "sessionId": S}),
            json!({"type": "relocated", "sessionId": S, "relocatedCwd": "/moved"}),
            json!({"type": "ended-by-model", "sessionId": S}),
            json!({"type": "isolation-latch", "side": 5, "sessionId": OTHER}),
            json!({"type": "curious-sprout", "began": "2026-01-02T00:00:00Z", "account": "acc", "organization": "org", "sessionId": S}),
            json!({"type": "session-owner", "accountUuid": "free", "sessionId": S}),
            json!({"type": "session-owner", "accountUuid": "acc-1", "restricted": ["ldr"], "organizationUuid": "org-1",
                "via": "login", "workspaceId": "wrkspc_1", "profileAccountUuid": "p", "other": 1, "sessionId": OTHER}),
            json!({"type": "session-owner", "accountUuid": "acc-2", "restricted": ["ldr"], "sessionId": S}),
            json!({"type": "tools-used", "sessionId": S, "tools": ["a"], "stated": ["a", "", 5]}),
            json!({"type": "tools-used", "sessionId": S, "tools": ["b"], "stated": ["b", "a"]}),
            json!({"type": "tools-used", "sessionId": S, "tools": ["c"]}),
            json!({"type": "hybrid-organization", "organizationUuid": ORG.to_uppercase(), "sessionId": OTHER}),
            json!({"type": "hybrid-organization", "organizationUuid": ORG, "sessionId": S}),
            json!({"type": "memory-mode", "mode": "theirs", "sessionId": OTHER}),
        ];
        let want = [
            format!(
                r#"{{"type":"hybrid-organization","sessionId":"F","organizationUuid":"{ORG}"}}"#
            ),
            r#"{"type":"session-owner","accountUuid":"acc-1","organizationUuid":"org-1","restricted":["ldr"],"via":"login","workspaceId":"wrkspc_1","profileAccountUuid":"p","sessionId":"F"}"#.into(),
            r#"{"type":"curious-sprout","sessionId":"F","began":"2026-01-02T00:00:00Z","account":"acc","organization":"org"}"#.into(),
            r#"{"type":"isolation-latch","side":"connectors","sessionId":"F"}"#.into(),
            r#"{"type":"ended-by-model","sessionId":"F"}"#.into(),
            r#"{"type":"tools-used","sessionId":"F","tools":["c","b","a"],"stated":["a","","b"]}"#.into(),
            r#"{"type":"relocated","sessionId":"F","relocatedCwd":"/moved"}"#.into(),
            r#"{"type":"memory-mode","mode":"on","afterUuid":"zz","sessionId":"F"}"#.into(),
        ];
        assert_eq!(marks(&lines), want);
        // A mark after the cut counts too.
        assert_eq!(fork(&with(&lines), Some("b")).unwrap(), want);
    }

    /// `x4`.
    #[test]
    fn sprouts_merge_into_one() {
        let line = |began: &str, account: &str| json!({"type": "curious-sprout", "began": began, "account": account, "organization": "o", "sessionId": S});
        let bare = json!({"type": "curious-sprout", "sessionId": S});
        let mixed = r#"{"type":"curious-sprout","sessionId":"F","isMixed":true}"#;
        let began = |t: &str| {
            format!(
                r#"{{"type":"curious-sprout","sessionId":"F","began":"{t}","account":"a","organization":"o"}}"#
            )
        };
        let day = "2026-01-02T00:00:00Z";
        for (lines, want) in [
            (
                vec![
                    line(day, "a"),
                    line("2026-01-01T00:00:00.5Z", "a"),
                    line("2026-01-03T00:00:00Z", "a"),
                ],
                began("2026-01-01T00:00:00.5Z"),
            ),
            // At one instant, the smaller text.
            (
                vec![
                    line("2026-01-02T01:00:00+01:00", "a"),
                    line(day, "a"),
                    line("2026-01-02T00:00:00.0Z", "a"),
                ],
                began("2026-01-02T00:00:00.0Z"),
            ),
            (vec![line(day, "a"), line(day, "b")], mixed.into()),
            (
                vec![
                    json!({"type": "curious-sprout", "isMixed": null}),
                    line(day, "a"),
                ],
                mixed.into(),
            ),
            (vec![line(day, "a"), bare.clone()], began(day)),
            (
                vec![bare],
                r#"{"type":"curious-sprout","sessionId":"F"}"#.into(),
            ),
            (vec![line("2026-13-02T00:00:00Z", "a")], mixed.into()),
            (vec![line("2026-01-02T00:00:00", "a")], mixed.into()),
            (vec![line("2026-01-02", "a")], mixed.into()),
        ] {
            assert_eq!(marks(&lines), [want], "{lines:?}");
        }
    }

    /// `isEnded`: only for the rows a fork copies since the last start.
    #[test]
    fn a_fork_of_an_ended_part_is_ended() {
        let rows = [
            row("user", "a", None, OTHER),
            row("user", "b", None, S),
            row("assistant", "c", Some("b"), S),
            row("progress", "p", Some("c"), "third"),
            row("user", "d", Some("c"), "fourth"),
        ];
        for (of, at, ended) in [
            (S, None, true),
            (OTHER, None, false),
            (OTHER, Some("a"), true),
            ("third", None, false),
            ("fourth", None, true),
            ("fourth", Some("c"), false),
        ] {
            let mut lines = rows.to_vec();
            lines.push(json!({"type": "ended-by-model", "sessionId": of}).to_string());
            let got = fork(&lines, at).unwrap();
            let want: &[&str] = match ended {
                true => &[r#"{"type":"ended-by-model","sessionId":"F"}"#],
                false => &[],
            };
            assert_eq!(got, want, "{of} up to {at:?}");
        }
    }

    /// Lines the SDK drops, as it can't place them: a fork keeps them.
    #[test]
    fn a_mark_that_is_not_understood_is_kept() {
        let latch = |side: Value| json!({"type": "isolation-latch", "side": side, "sessionId": S, "more": [1]});
        let under_fork = |v: &Value| v.to_string().replace(S, "F");
        let owner = |account: &str, restricted: Value| json!({"type": "session-owner", "accountUuid": account, "restricted": restricted, "sessionId": S});
        for line in [
            latch(json!("web")),
            latch(json!("")),
            latch(Value::Null),
            json!({"type": "isolation-latch", "sessionId": S}),
            owner("", json!(["ldr"])),
            owner("acc", json!(["other"])),
            owner("acc", json!("ldr")),
            json!({"type": "session-owner", "restricted": ["ldr"], "sessionId": S}),
            json!({"type": "hybrid-organization", "organizationUuid": "mixed", "sessionId": S}),
        ] {
            // Once, however often it was written.
            assert_eq!(marks(&[line.clone(), line.clone()]), [under_fork(&line)]);
        }
        // Beside a latch the SDK knows, which stays the last.
        let known = json!({"type": "isolation-latch", "side": "connectors", "sessionId": S});
        let web = latch(json!("web"));
        assert_eq!(
            marks(&[known.clone(), web.clone()]),
            [under_fork(&web), under_fork(&known)]
        );
        // A restriction beside the one the SDK knows, on any owner.
        let both = owner("acc", json!(["zzz", "ldr"]));
        let first = owner("acc", json!(["ldr"]));
        assert_eq!(marks(&[both.clone(), first.clone()]), [under_fork(&both)]);
        assert_eq!(
            marks(&[first.clone(), both.clone()]),
            [under_fork(&first), under_fork(&both)]
        );
        // An owner that isn't restricted says nothing.
        assert_eq!(marks(&[owner("acc", json!([]))]), [""; 0]);
    }

    #[test]
    fn a_mark_behind_a_byte_order_mark_counts() {
        for mark in [
            r#"{"type":"isolation-latch","side":"connectors","sessionId":"F"}"#,
            r#"{"type":"session-owner","accountUuid":"a","restricted":["ldr"],"sessionId":"F"}"#,
        ] {
            let mut lines = with(&[]);
            lines.insert(0, format!("\u{feff}{mark}"));
            assert_eq!(fork(&lines, None).unwrap(), [mark]);
        }
        // Not a message: the SDK doesn't read it either.
        let mut lines = with(&[]);
        lines.insert(0, format!("\u{feff}{}", row("user", "z", None, S)));
        assert_eq!(
            fork(&lines, Some("z")).unwrap_err().to_string(),
            format!("Message z not found in session {S}")
        );
    }

    /// A part nested too deeply to read isn't left out silently.
    #[test]
    fn a_mark_read_in_part_fails_the_fork() {
        let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        for ty in ["isolation-latch", "session-owner", "memory-mode"] {
            let mut lines = with(&[]);
            lines.push(format!(
                r#"{{"type":"{ty}","sessionId":"{S}","deep":{deep}}}"#
            ));
            let err = fork(&lines, None).unwrap_err().to_string();
            assert!(err.contains("nested too deeply"), "{ty}: {err}");
        }
    }
}
