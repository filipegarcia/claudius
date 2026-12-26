//! The folder each transcript row's file links resolve against (U21p11a,
//! CC 2.1.337): `lib/client/link-cwd.ts`'s `linkCwdByMessage`, as
//! `MessageList.tsx` reads it (:243-252, :704-705).
//!
//! A relative path in a reply is relative to the folder Claude was in when
//! it wrote that reply. Each of Claude's own `cd`s is a marker anchored on
//! the latest top-level message at that moment (claudius-client's
//! `add_cwd_marker`); every row after the anchor resolves its links against
//! the marker's folder, and the rows before it keep theirs. Each row's
//! `FileLinkProvider` carries its folder as `agentCwd`, so its markdown
//! links, its inline-code links and its tool rows' paths (subagent trails
//! included: they draw inside the row) all resolve against it. The live
//! `agentCwd` (a worktree switch, any `cwd_changed`) moves no link.
//!
//! `tests/inline_code_link_golden.rs` replays the real function's output
//! (`rust/scripts/inline-code-link-golden.mjs`, section `linkCwdByMessage`)
//! and the links a transcript's rows draw with it (section `rows`).

use std::collections::HashMap;
use std::sync::Arc;

use claudius_client::link_cwd::CwdMarker;
use serde_json::Value;

/// `linkCwdByMessage(uuids, markers)` as `MessageList` reads it:
/// `linkCwds.get(uuid) ?? null` for each uuid, here only the uuids whose
/// folder isn't null (the workspace root). `uuids` is the transcript in
/// the order `MessageList` gets it (`sortMessagesByChronology`).
///
/// - A marker anchored on a uuid in `uuids` moves the folder for the rows
///   after its anchor; one whose anchor is missing (older history not
///   loaded) or null applies from the start, the last such one winning.
/// - Two markers on one anchor: the later wins (`Map.set`), and one
///   without a `cwd` (`undefined`) moves nothing (`moved !== undefined`).
/// - A repeated uuid takes the value of its last place (`out.set`).
/// - A folder that isn't a string (null, or no `cwd` at all) is the root;
///   so is any other JSON value, which the server never sends (the TS
///   would hand it to `toWorkspaceRelative` and the row would fail to
///   draw).
pub fn link_cwd_by_message<'a, 'm>(
    uuids: impl IntoIterator<Item = &'a str>,
    markers: &'m [CwdMarker],
) -> HashMap<String, Arc<str>> {
    let mut out = HashMap::new();
    if markers.is_empty() {
        return out;
    }
    let uuids: Vec<&str> = uuids.into_iter().collect();
    let present: std::collections::HashSet<&str> = uuids.iter().copied().collect();
    // `None` for `undefined` (a marker with no `cwd`).
    let mut by_anchor: HashMap<&str, Option<&'m Value>> = HashMap::new();
    let mut start: Option<&'m Value> = None;
    for m in markers {
        match m.after_uuid.as_deref() {
            Some(anchor) if present.contains(anchor) => {
                by_anchor.insert(anchor, m.cwd.as_ref());
            }
            _ => start = m.cwd.as_ref(),
        }
    }
    // One `Arc` per folder, shared by its rows.
    let mut folders: HashMap<&'m str, Arc<str>> = HashMap::new();
    let mut folder = |v: Option<&'m Value>| -> Option<Arc<str>> {
        let s = v?.as_str()?;
        Some(folders.entry(s).or_insert_with(|| Arc::from(s)).clone())
    };
    let mut cur = folder(start);
    for id in uuids {
        match &cur {
            Some(c) => {
                out.insert(id.to_owned(), c.clone());
            }
            None => {
                out.remove(id);
            }
        }
        if let Some(Some(moved)) = by_anchor.get(id) {
            cur = folder(Some(*moved));
        }
    }
    out
}
