//! `lib/client/link-cwd.ts`'s `CwdMarker` / `addCwdMarker` (CC 2.1.337,
//! main's 9c2ce2ee): each `cwd_changed` with `source: "cd"` is a marker
//! anchored on the latest top-level message, so a reply's relative file
//! links resolve against the folder Claude was in when it wrote them.
//! `linkCwdByMessage`, which reads the markers, is the chat view's (U44).

use serde::Serialize;
use serde_json::Value;

/// `CwdMarker` (`lib/client/link-cwd.ts`, CC 2.1.337): where in the
/// transcript Claude's own `cd` moved the folder a reply's relative file
/// links resolve against. `afterUuid` is the latest top-level message when
/// it happened (`null` for none yet); `cwd` is the event's, as sent
/// (`None`: missing, left out of the snapshot as a nested `undefined`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CwdMarker {
    pub after_uuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<Value>,
}

/// `addCwdMarker(markers, next)`: append, unless a marker with the same
/// anchor and folder (`===`) is there already (a reconnect replays the
/// buffer). link-cwd.ts:25-30.
pub fn add_cwd_marker(markers: &mut Vec<CwdMarker>, next: CwdMarker) {
    let same = |m: &CwdMarker| {
        m.after_uuid == next.after_uuid && crate::text::strict_eq(m.cwd.as_ref(), next.cwd.as_ref())
    };
    if !markers.iter().any(same) {
        markers.push(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn markers_skip_an_exact_repeat() {
        let m = |a: Option<&str>, cwd: Value| CwdMarker {
            after_uuid: a.map(str::to_owned),
            cwd: Some(cwd),
        };
        let mut list = Vec::new();
        add_cwd_marker(&mut list, m(None, json!("/a")));
        add_cwd_marker(&mut list, m(Some("u1"), json!("/b")));
        add_cwd_marker(&mut list, m(None, json!("/a")));
        add_cwd_marker(&mut list, m(Some("u1"), json!("/c")));
        assert_eq!(list.len(), 3);
        // Objects are references: two parsed ones are never `===`.
        add_cwd_marker(&mut list, m(None, json!({})));
        add_cwd_marker(&mut list, m(None, json!({})));
        assert_eq!(list.len(), 5);
    }
}
