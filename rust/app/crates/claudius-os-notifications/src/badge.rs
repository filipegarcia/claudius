//! The dock badge's text.
//!
//! The renderer pushes the total unread count (`useFaviconBadge`:
//! `badge.set(totalUnread)`, every workspace's `totalUnread` summed); the
//! main process clamps it (`Math.max(0, Math.trunc(n))`) and calls
//! `app.setBadgeCount(n)`, which on macOS sets the dock tile's label
//! (Electron's `Browser::SetBadgeCount`: `""` for 0, else
//! `BadgeManager::GetBadgeString`).

/// Electron's `kMaxBadgeContent`: past it the label saturates.
pub const MAX_BADGE_CONTENT: u32 = 99;

/// The dock label for `n` unread: empty (no badge) for 0, `"99+"` past 99
/// (`IDS_SATURATED_BADGE_CONTENT`, `"$1+"`), else the number.
pub fn dock_label(n: u32) -> String {
    if n == 0 {
        String::new()
    } else if n > MAX_BADGE_CONTENT {
        format!("{MAX_BADGE_CONTENT}+")
    } else {
        n.to_string()
    }
}
