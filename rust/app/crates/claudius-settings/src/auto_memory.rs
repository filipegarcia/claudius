//! CC 2.1.345 parity (`lib/shared/auto-memory-setting.ts`): `autoMemoryEnabled`
//! is ON unless a settings file says `false`. The toggle inherits from lower
//! scopes (`user < project < local`), writes `false` when turned off, and on
//! turn-on removes the key unless overriding an inherited `false` (where it
//! writes `true`).

use serde_json::Value;

use crate::data::Scope;

/// Lowest to highest precedence.
const PRECEDENCE: [Scope; 3] = [Scope::User, Scope::Project, Scope::Local];

/// Whether auto-memory is on for a settings value (absent ⇒ on).
pub fn is_auto_memory_on(value: Option<&Value>) -> bool {
    value != Some(&Value::Bool(false))
}

/// The `autoMemoryEnabled` value to store for a checked/unchecked toggle, given
/// what the tab would show with no key of its own (`inherited`, i.e.
/// `effective_auto_memory(scope, scopes, None)`). `None` removes the key.
pub fn auto_memory_value_for(checked: bool, inherited: bool) -> Option<Value> {
    if !checked {
        return Some(Value::Bool(false));
    }
    if inherited {
        None
    } else {
        Some(Value::Bool(true))
    }
}

/// What the toggle on `scope`'s tab should show: the tab's own (draft) value
/// when it sets a boolean, else the nearest lower-precedence file's boolean
/// value, else on.
pub fn effective_auto_memory(
    scope: Scope,
    scopes: &[(Scope, &Value)],
    draft_value: Option<&Value>,
) -> bool {
    if let Some(Value::Bool(b)) = draft_value {
        return *b;
    }
    if let Some(idx) = PRECEDENCE.iter().position(|&s| s == scope) {
        for &lower_scope in PRECEDENCE[..idx].iter().rev() {
            if let Some((_, settings)) = scopes.iter().find(|(s, _)| *s == lower_scope)
                && let Some(Value::Bool(b)) = settings.get("autoMemoryEnabled")
            {
                return *b;
            }
        }
    }
    is_auto_memory_on(draft_value)
}
