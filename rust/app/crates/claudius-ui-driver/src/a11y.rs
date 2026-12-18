//! Accessible role and name queries on [`crate::Drive`] (U21l): Playwright's
//! `getByRole(role, { name })` and `getByLabel(name)` over gpui-kit's test
//! observation (`gpui_kit::test::TestQueryExt`), which sees both gpui-kit's
//! own controls (`Input`, `Textarea`, `Slider`, …) and every `claudius-a11y`
//! `A11yExtra`-wrapped `Stateful<Div>` when `claudius-a11y`'s `test-support`
//! feature is active.

use std::fmt;

use gpui::{Bounds, Pixels, Role, VisualTestContext};
use gpui_kit::test::TestQueryExt as _;

/// How an accessible name is matched (`getByRole(..., { name })` /
/// `getByLabel(name)`). A bare `&str` or `&String` is an exact match so flow
/// tests verify the native accessible name matches the TS one verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name<'a> {
    /// Exact match (`label == s`).
    Exact(&'a str),
    /// Case-sensitive substring match (`label.contains(s)`).
    Contains(&'a str),
    /// Case-insensitive substring match (Playwright's `/.../i`).
    ContainsInsensitive(&'a str),
}

impl<'a> Name<'a> {
    /// Exact accessible name match.
    pub fn exact(s: &'a str) -> Self {
        Self::Exact(s)
    }

    /// Case-sensitive substring match.
    pub fn contains(s: &'a str) -> Self {
        Self::Contains(s)
    }

    /// Case-insensitive substring match.
    pub fn icase(s: &'a str) -> Self {
        Self::ContainsInsensitive(s)
    }

    /// Whether `label` satisfies this matcher.
    pub fn matches(self, label: &str) -> bool {
        match self {
            Self::Exact(s) => label == s,
            Self::Contains(s) => label.contains(s),
            Self::ContainsInsensitive(s) => label.to_lowercase().contains(&s.to_lowercase()),
        }
    }
}

impl<'a> From<&'a str> for Name<'a> {
    fn from(s: &'a str) -> Self {
        Self::Exact(s)
    }
}

impl<'a> From<&'a String> for Name<'a> {
    fn from(s: &'a String) -> Self {
        Self::Exact(s.as_str())
    }
}

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exact(s) => write!(f, "{s:?}"),
            Self::Contains(s) => write!(f, "contains({s:?})"),
            Self::ContainsInsensitive(s) => write!(f, "icase({s:?})"),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub path: String,
    pub label: String,
    pub bounds: Bounds<Pixels>,
}

/// Every observed element in the last frame whose role is `role`, whose
/// accessible label matches `name`, and whose centre lies inside `within`
/// (when `Some`).
pub(crate) fn find_role_within(
    cx: &mut VisualTestContext,
    within: Option<Bounds<Pixels>>,
    role: Role,
    name: Name<'_>,
) -> Vec<Hit> {
    cx.update(|window, _| {
        window
            .elements()
            .into_iter()
            .filter(|e| e.role() == Some(role))
            .filter(|e| within.is_none_or(|b| b.contains(&e.bounds().center())))
            .filter_map(|e| {
                let label = e.label()?;
                name.matches(label).then(|| Hit {
                    path: e
                        .path()
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("/"),
                    label: label.to_owned(),
                    bounds: e.bounds(),
                })
            })
            .collect()
    })
}

/// Every observed element in the last frame whose role is `role` and whose
/// accessible label matches `name`.
pub(crate) fn find_role(cx: &mut VisualTestContext, role: Role, name: Name<'_>) -> Vec<Hit> {
    find_role_within(cx, None, role, name)
}

/// Every observed element in the last frame whose accessible label matches
/// `name`, regardless of role.
pub(crate) fn find_label(cx: &mut VisualTestContext, name: Name<'_>) -> Vec<Hit> {
    cx.update(|window, _| {
        window
            .elements()
            .into_iter()
            .filter_map(|e| {
                let label = e.label()?;
                name.matches(label).then(|| Hit {
                    path: e
                        .path()
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("/"),
                    label: label.to_owned(),
                    bounds: e.bounds(),
                })
            })
            .collect()
    })
}

/// Strict lookup for `(role, name)` optionally scoped inside `within`:
/// `Some(bounds)` if one matches, `None` if none, or panics on ambiguity.
pub(crate) fn try_role_bounds_within(
    cx: &mut VisualTestContext,
    within: Option<(&str, Bounds<Pixels>)>,
    role: Role,
    name: Name<'_>,
) -> Option<Bounds<Pixels>> {
    let mut hits = find_role_within(cx, within.map(|(_, b)| b), role, name);
    match hits.len() {
        0 => None,
        1 => Some(hits.remove(0).bounds),
        n => {
            let scope = within.map_or_else(String::new, |(s, _)| format!(" inside `{s}`"));
            panic!(
                "Role::{role:?} named {name}{scope} is ambiguous: {n} elements drawn ({})",
                hits.iter()
                    .map(|h| format!("{} ({:?})", h.path, h.label))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// Strict lookup for `(role, name)`: `Some(bounds)` if one matches,
/// `None` if none, or panics on ambiguity.
pub(crate) fn try_role_bounds(
    cx: &mut VisualTestContext,
    role: Role,
    name: Name<'_>,
) -> Option<Bounds<Pixels>> {
    try_role_bounds_within(cx, None, role, name)
}

/// Strict lookup for `(role, name)` optionally scoped inside `within`: panics
/// when missing (listing all drawn elements with `role` in scope) or ambiguous.
pub(crate) fn role_bounds_within(
    cx: &mut VisualTestContext,
    within: Option<(&str, Bounds<Pixels>)>,
    role: Role,
    name: Name<'_>,
) -> Bounds<Pixels> {
    if let Some(b) = try_role_bounds_within(cx, within, role, name) {
        return b;
    }
    let bounds = within.map(|(_, b)| b);
    let same_role: Vec<String> = cx.update(|window, _| {
        window
            .elements()
            .into_iter()
            .filter(|e| e.role() == Some(role))
            .filter(|e| bounds.is_none_or(|b| b.contains(&e.bounds().center())))
            .map(|e| match e.label() {
                Some(l) => format!("{l:?}"),
                None => "<unnamed>".into(),
            })
            .collect()
    });
    let scope = within.map_or_else(String::new, |(s, _)| format!(" inside `{s}`"));
    panic!(
        "no Role::{role:?} named {name}{scope} is drawn. Drawn Role::{role:?}{scope} ({}): {}",
        same_role.len(),
        same_role.join(", ")
    );
}

/// Strict lookup for `(role, name)`: panics when missing (listing all drawn
/// elements with `role`) or ambiguous.
pub(crate) fn role_bounds(
    cx: &mut VisualTestContext,
    role: Role,
    name: Name<'_>,
) -> Bounds<Pixels> {
    role_bounds_within(cx, None, role, name)
}

/// Strict lookup for any element labeled `name`: `Some(bounds)` if one
/// matches, `None` if none, or panics on ambiguity.
pub(crate) fn try_label_bounds(
    cx: &mut VisualTestContext,
    name: Name<'_>,
) -> Option<Bounds<Pixels>> {
    let mut hits = find_label(cx, name);
    match hits.len() {
        0 => None,
        1 => Some(hits.remove(0).bounds),
        n => panic!(
            "label {name} is ambiguous: {n} elements drawn ({})",
            hits.iter()
                .map(|h| format!("{} ({:?})", h.path, h.label))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Strict lookup for any element labeled `name`: panics when missing (listing
/// all drawn labeled elements) or ambiguous.
pub(crate) fn label_bounds(cx: &mut VisualTestContext, name: Name<'_>) -> Bounds<Pixels> {
    if let Some(b) = try_label_bounds(cx, name) {
        return b;
    }
    let labeled: Vec<String> = cx.update(|window, _| {
        window
            .elements()
            .into_iter()
            .filter_map(|e| {
                let l = e.label()?;
                Some(format!("{l:?} ({:?})", e.role()))
            })
            .collect()
    });
    panic!(
        "no element labeled {name} is drawn. Drawn labeled elements ({}): {}",
        labeled.len(),
        labeled.join(", ")
    );
}
