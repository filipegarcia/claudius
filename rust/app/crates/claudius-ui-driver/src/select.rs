//! What a selector names: one `debug_selector`, or a family of per-index
//! ones, after the React-id aliases.
//!
//! - `"composer-send"`: that selector.
//! - `"prompt-send"`: a React test id the native UI renamed
//!   ([`crate::alias::ALIASES`]), so `composer-send`.
//! - `"tab-{n}"`: the family `tab-0`, `tab-1`, … (up to [`FAMILY_MAX`]);
//!   `"session-tab"` aliases it. A family that matches one drawn element
//!   names it; more than one is ambiguous (Playwright's strict mode),
//!   unless the query asks for all of them ([`crate::Drive::members`]).

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, OnceLock};

use crate::alias;

/// The indices a family is probed at: `prefix0` … `prefix63`.
pub const FAMILY_MAX: usize = 64;

/// The native selector(s) a selector names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    One(String),
    /// The per-index selectors `{prefix}{i}`.
    Family(String),
}

/// A selector as asked, with what it resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub asked: String,
    /// The native selector, when `asked` is a React test id.
    pub alias: Option<&'static str>,
    pub target: Target,
}

/// Resolves the aliases and the `{n}` family syntax.
pub fn resolve(selector: &str) -> Resolved {
    let alias = alias::native(selector);
    let native = alias.unwrap_or(selector);
    let target = match native.strip_suffix("{n}") {
        Some(prefix) => Target::Family(prefix.to_owned()),
        None => Target::One(native.to_owned()),
    };
    Resolved {
        asked: selector.to_owned(),
        alias,
        target,
    }
}

impl Target {
    /// The selectors to probe, in index order.
    pub fn probes(&self) -> Vec<String> {
        match self {
            Target::One(s) => vec![s.clone()],
            Target::Family(p) => (0..FAMILY_MAX).map(|i| format!("{p}{i}")).collect(),
        }
    }
}

impl fmt::Display for Resolved {
    /// `` `composer-send` `` or `` `prompt-send` (the React id of `composer-send`) ``.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`", self.asked)?;
        if let Some(native) = self.alias {
            write!(f, " (the React id of `{native}`)")?;
        }
        Ok(())
    }
}

/// `VisualTestContext::debug_bounds` takes a `&'static str`; selectors
/// built at run time are leaked once each, then reused.
pub fn intern(s: &str) -> &'static str {
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(&s) = seen.get(s) {
        return s;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    seen.insert(leaked);
    leaked
}
