//! `lib/server/managed-permission-policy.ts` (CC 2.1.331): "[VSCode] Changed
//! permission cards to show only Yes and No when
//! `allowManagedPermissionRulesOnly` is set and the card would offer an allow
//! rule".
//!
//! With that managed setting on, the engine ignores permission rules from user,
//! project, local and `--settings` files, so an "Always allow" click writes a
//! rule that never takes effect and the next identical call asks again. The SDK
//! documents the key as honored only "when true (and set in managed settings)",
//! so only `managed` sources count here: the same key in a user, project or
//! `--settings` (flag) file is ignored by the engine too.

use serde_json::{Map, Value};

use crate::managed_settings;

/// `managedRulesOnlyFromSources(sources)`: true iff at least one `source ===
/// "managed"` entry sets `settings.allowManagedPermissionRulesOnly === true`.
pub fn managed_rules_only_from_sources(sources: &[Value]) -> bool {
    sources.iter().any(|src| {
        src.get("source").and_then(Value::as_str) == Some("managed")
            && src
                .get("settings")
                .and_then(|s| s.get("allowManagedPermissionRulesOnly"))
                == Some(&Value::Bool(true))
    })
}

/// Check a resolved managed-settings map directly.
pub fn managed_rules_only_from_map(managed: Option<&Map<String, Value>>) -> bool {
    managed.and_then(|m| m.get("allowManagedPermissionRulesOnly")) == Some(&Value::Bool(true))
}

/// `resolveManagedRulesOnly(cwd)`: whether managed settings for `cwd` turn on
/// `allowManagedPermissionRulesOnly`. Best-effort: absence or read error reads
/// as `false` so the card keeps its Always buttons.
pub fn resolve_managed_rules_only(_cwd: &str) -> bool {
    managed_rules_only_from_map(managed_settings::resolve_managed_raw().as_ref())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_managed_source_true_counts() {
        assert!(managed_rules_only_from_sources(&[json!({
            "source": "managed",
            "settings": { "allowManagedPermissionRulesOnly": true }
        })]));
        assert!(!managed_rules_only_from_sources(&[json!({
            "source": "user",
            "settings": { "allowManagedPermissionRulesOnly": true }
        })]));
        assert!(!managed_rules_only_from_sources(&[json!({
            "source": "project",
            "settings": { "allowManagedPermissionRulesOnly": true }
        })]));
        assert!(!managed_rules_only_from_sources(&[json!({
            "source": "flag",
            "settings": { "allowManagedPermissionRulesOnly": true }
        })]));
        assert!(!managed_rules_only_from_sources(&[json!({
            "source": "managed",
            "settings": { "allowManagedPermissionRulesOnly": false }
        })]));
        assert!(!managed_rules_only_from_sources(&[json!({
            "source": "managed",
            "settings": { "allowManagedPermissionRulesOnly": "true" }
        })]));
        assert!(!managed_rules_only_from_sources(&[]));
    }

    #[test]
    fn map_helper_requires_literal_true() {
        let mut m = Map::new();
        m.insert("allowManagedPermissionRulesOnly".into(), json!(true));
        assert!(managed_rules_only_from_map(Some(&m)));
        m.insert("allowManagedPermissionRulesOnly".into(), json!(false));
        assert!(!managed_rules_only_from_map(Some(&m)));
        assert!(!managed_rules_only_from_map(None));
    }
}
