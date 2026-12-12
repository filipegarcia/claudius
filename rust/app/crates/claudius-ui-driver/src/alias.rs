//! The React spec's test ids the native UI renamed, so a port of a
//! Playwright spec keeps the spec's ids (`cx.click("prompt-send")`).
//!
//! A target ending in `{n}` is a family: the React id sits on every item of
//! a list (`data-testid="session-tab"` on each tab), the native selector
//! carries the item's index (`tab-0`, `tab-1`, ...). See [`crate::select`].
//!
//! `tests/aliases.rs` checks that every target is a `debug_selector` in
//! `rust/app/crates/*/src` and that no alias hides a native selector of the
//! same name. Ids the native UI kept need no entry.

use crate::registry::Registry;

/// `(React test id, native selector)`, sorted by the React id.
pub const ALIASES: &[(&str, &str)] = &[
    // PromptInput.tsx's `${testIdPrefix}-*` (prefix "prompt") is the
    // composer's `composer-*` (claudius-composer/src/view.rs).
    ("prompt-bash-chip", "composer-bash-chip"),
    ("prompt-input", "composer-input"),
    ("prompt-interrupt", "composer-interrupt"),
    (
        "prompt-invisible-unicode-notice",
        "composer-invisible-notice",
    ),
    ("prompt-keyword-hint-active", "composer-keyword-hint-active"),
    (
        "prompt-keyword-hint-ignored",
        "composer-keyword-hint-ignored",
    ),
    ("prompt-mic", "composer-mic"),
    ("prompt-queue-send-now-hint", "composer-queue-send-now-hint"),
    ("prompt-send", "composer-send"),
    ("prompt-send-failed-notice", "composer-send-failed-notice"),
    ("prompt-sudo-modal", "composer-sudo-modal"),
    ("prompt-sudo-run", "composer-sudo-run"),
    ("prompt-voice-stop-notice", "composer-voice-stop-notice"),
    (
        "prompt-voice-stop-notice-dismiss",
        "composer-voice-stop-notice-dismiss",
    ),
    // QueueIndicator.tsx's ids on each row are the composer's per-index
    // selectors (claudius-composer/src/view.rs `queue_strip`).
    ("queue-item", "queue-item-{n}"),
    ("queue-item-edit", "queue-edit-{n}"),
    // The Permissions page's Recent Denials rows (app/permissions/page.tsx)
    // are claudius-permissions/src/view.rs's per-index selectors.
    ("recent-denial-entry", "recent-denial-entry-{n}"),
    // The Sessions page's account badge on a row (app/sessions/page.tsx)
    // is claudius-app/src/sessions/view.rs's per-row selector.
    ("session-account", "session-account-{n}"),
    // ChatSurface.tsx's `session.createError` banner (:2416) is the empty
    // chat's `chat-create-error` (claudius-app/src/screens.rs). Its other
    // `session-error`, the chat's error list (:2832), isn't built (U26).
    ("session-error", "chat-create-error"),
    // The Sessions page's rows (app/sessions/page.tsx) are
    // claudius-app/src/sessions/view.rs's per-index selectors.
    ("session-row", "session-row-{n}"),
    // SessionTabs.tsx's ids on each tab are claudius-app/src/ui.rs's
    // per-index selectors.
    ("session-tab", "tab-{n}"),
    ("session-tab-drag-clone", "tab-drag-clone"),
    ("session-tab-label", "tab-label-{n}"),
    ("session-tab-pin", "tab-pin-{n}"),
    ("session-tab-status-dot", "tab-dot-{n}"),
    ("session-tab-unread", "tab-unread-{n}"),
    ("session-tabs-overflow", "tabs-overflow"),
    ("session-tabs-overflow-item", "overflow-{n}"),
    ("session-tabs-overflow-pin", "overflow-pin-{n}"),
    // UserMessage.tsx's bubble is the transcript's `user-row`
    // (claudius-chat/src/view.rs).
    ("user-message", "user-row"),
];

/// The native selector a React test id stands for, if it was renamed.
pub fn native(ts_id: &str) -> Option<&'static str> {
    ALIASES
        .binary_search_by(|(ts, _)| ts.cmp(&ts_id))
        .ok()
        .map(|i| ALIASES[i].1)
}

/// What's wrong with `table` against the selectors in `registry`, one line
/// per problem, each naming the alias: a target that isn't a
/// `debug_selector`, an alias that hides a native selector of the same
/// name, a table out of order (the lookup is a binary search) or a
/// duplicate.
pub fn problems(table: &[(&str, &str)], registry: &Registry) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (ts, target)) in table.iter().enumerate() {
        if !registry.defines(target) {
            out.push(format!(
                "alias `{ts}`: its target `{target}` isn't a debug_selector in rust/app/crates/*/src"
            ));
        }
        if registry.defines(ts) {
            out.push(format!(
                "alias `{ts}`: hides the native selector `{ts}` (drop the alias)"
            ));
        }
        if let Some((prev, _)) = i.checked_sub(1).map(|j| table[j])
            && prev >= *ts
        {
            out.push(format!(
                "alias `{ts}`: out of order or a duplicate (after `{prev}`)"
            ));
        }
    }
    out
}
