//! The output-style picker's rules (`OutputStyleOverlay.tsx`, CC 2.1.286:
//! a bare `/output-style` opens it on the session's current style): what
//! its load reads, what a pick sends and says, and
//! `lib/shared/output-styles.ts`' list and descriptions.
//! [`crate::view::output_style::OutputStyleOverlayView`] draws it.

use serde_json::Value;

use crate::data::{Fetched, OverlayRequest};

/// `<Overlay title="Output style" subtitle="/output-style" width={460}>`.
pub const TITLE: &str = "Output style";
pub const SUBTITLE: &str = "/output-style";
pub const WIDTH: f32 = 460.;

/// While the load is out (OutputStyleOverlay.tsx:69).
pub const LOADING: &str = "Loading…";
/// No styles (OutputStyleOverlay.tsx:71).
pub const EMPTY: &str = "No output styles available.";
/// The load's notice when it fails (OutputStyleOverlay.tsx:38).
pub const LOAD_FAILED: &str = "Couldn't load output styles";
/// A pick's notice when it fails (OutputStyleOverlay.tsx:60).
pub const SET_FAILED: &str = "Couldn't set output style";

/// A pick's notice when it lands (OutputStyleOverlay.tsx:57).
pub fn set_notice(style: &str) -> String {
    format!("Output style set to {style}")
}

/// `STATIC_OUTPUT_STYLES` (output-styles.ts:14): the route's fallback list.
pub const STATIC_OUTPUT_STYLES: [&str; 4] = ["default", "explanatory", "concise", "developer"];

/// `outputStyleDescription(name)` (output-styles.ts:34): the built-ins'
/// line, else the generic one.
pub fn description(name: &str) -> &'static str {
    match name {
        "default" => "Claude's standard responses.",
        "explanatory" => "Adds educational insights about the choices it makes while working.",
        "concise" => "Shorter responses that get to the point.",
        "developer" => "Tuned for software engineering — direct, code-first.",
        _ => "Custom output style.",
    }
}

/// What the load's `.then(d => …)` / `.catch` leaves.
#[derive(Clone, Debug, PartialEq)]
pub enum Loaded {
    /// `setCurrent(d.current ?? "default"); setAvailable(d.available ?? [])`.
    Styles {
        current: Value,
        available: Vec<String>,
    },
    /// The `.catch`: `onNotice("Couldn't load output styles")`.
    Failed,
}

/// The load's answer as the component reads it (OutputStyleOverlay.tsx:31-39).
/// No `r.ok` check: an error status with a JSON body reads as one with no
/// styles. A rejection, a body that isn't JSON, or a `null` one (`d.current`
/// throws) is the `.catch`. `d.current ?? "default"` keeps any other
/// value (a `null` or missing one is "default"); `d.available ?? []`: an
/// array's strings (a missing / `null` one is empty).
pub fn loaded(fetched: &Fetched) -> Loaded {
    let Ok(reply) = fetched else {
        return Loaded::Failed;
    };
    let d = match reply.json() {
        Ok(Value::Null) | Err(_) => return Loaded::Failed,
        Ok(d) => d,
    };
    let current = match d.get("current") {
        None | Some(Value::Null) => Value::String("default".into()),
        Some(v) => v.clone(),
    };
    let available = match d.get("available") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    Loaded::Styles { current, available }
}

/// What a pick's PATCH leaves (OutputStyleOverlay.tsx:48-63).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// `onNotice("Output style set to …"); onClose()`.
    Set { notice: String },
    /// The `catch`: `onNotice("Couldn't set output style"); setBusy(null)`.
    Failed,
}

/// The PATCH's answer: `r.ok` or not (the body isn't read); a rejection
/// fails too.
pub fn picked(style: &str, fetched: &Fetched) -> Picked {
    match fetched {
        Ok(r) if r.ok() => Picked::Set {
            notice: set_notice(style),
        },
        _ => Picked::Failed,
    }
}

/// One row: its name, description, whether it's the current style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleRow {
    pub style: String,
    pub description: &'static str,
    /// `style === current`: the row's tint and its check.
    pub current: bool,
}

/// What the body shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    Loading,
    Empty,
    Rows(Vec<StyleRow>),
}

/// The overlay's state (`current`, `available`, `loading`, `busy`).
#[derive(Clone, Debug, PartialEq)]
pub struct OutputStyleModel {
    session_id: String,
    current: Option<Value>,
    available: Vec<String>,
    loading: bool,
    busy: Option<String>,
}

impl OutputStyleModel {
    /// The overlay as it mounts: loading, nothing picked.
    pub fn new(session_id: &str) -> Self {
        OutputStyleModel {
            session_id: session_id.to_owned(),
            current: None,
            available: Vec::new(),
            loading: true,
            busy: None,
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The load to make as it mounts.
    pub fn load_request(&self) -> OverlayRequest {
        OverlayRequest::OutputStyles {
            session_id: self.session_id.clone(),
        }
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    /// The style a pick is out for.
    pub fn busy(&self) -> Option<&str> {
        self.busy.as_deref()
    }

    /// The load settled: the styles, or the notice to show
    /// ([`LOAD_FAILED`]). `loading` ends either way (the `finally`).
    pub fn on_loaded(&mut self, fetched: &Fetched) -> Option<&'static str> {
        self.loading = false;
        match loaded(fetched) {
            Loaded::Styles { current, available } => {
                self.current = Some(current);
                self.available = available;
                None
            }
            Loaded::Failed => Some(LOAD_FAILED),
        }
    }

    /// A row's click: the PATCH to send, or `None` while a pick is out
    /// (every row is `disabled={busy != null}`) or for a style not listed.
    pub fn select(&mut self, style: &str) -> Option<OverlayRequest> {
        if self.busy.is_some() || self.loading || !self.available.iter().any(|s| s == style) {
            return None;
        }
        self.busy = Some(style.to_owned());
        Some(OverlayRequest::SetOutputStyle {
            session_id: self.session_id.clone(),
            style: style.to_owned(),
        })
    }

    /// The PATCH settled; a failure frees the rows again.
    pub fn on_picked(&mut self, style: &str, fetched: &Fetched) -> Picked {
        let p = picked(style, fetched);
        if p == Picked::Failed {
            self.busy = None;
        }
        p
    }

    /// The body: "Loading…", the empty line, or a row per style.
    pub fn body(&self) -> Body {
        if self.loading {
            return Body::Loading;
        }
        if self.available.is_empty() {
            return Body::Empty;
        }
        Body::Rows(
            self.available
                .iter()
                .map(|s| StyleRow {
                    style: s.clone(),
                    description: description(s),
                    current: self.current.as_ref().and_then(Value::as_str) == Some(s.as_str()),
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{FAILED_TO_FETCH, Reply};
    use serde_json::json;

    fn ok(v: Value) -> Fetched {
        Ok(Reply::json_ok(&v))
    }

    #[test]
    fn descriptions_are_output_styles_ts_s() {
        // output-styles.ts:27-35.
        assert_eq!(description("default"), "Claude's standard responses.");
        assert_eq!(
            description("developer"),
            "Tuned for software engineering — direct, code-first."
        );
        assert_eq!(
            description("explanatory"),
            "Adds educational insights about the choices it makes while working."
        );
        assert_eq!(
            description("concise"),
            "Shorter responses that get to the point."
        );
        assert_eq!(description("Default"), "Custom output style.");
        assert_eq!(description("my-plugin-style"), "Custom output style.");
    }

    #[test]
    fn the_load_reads_current_and_available_without_checking_r_ok() {
        // OutputStyleOverlay.tsx:31-35.
        assert_eq!(
            loaded(&ok(
                json!({"current": "concise", "available": ["default", "concise"]})
            )),
            Loaded::Styles {
                current: json!("concise"),
                available: vec!["default".into(), "concise".into()],
            }
        );
        // `d.current ?? "default"`, `d.available ?? []`.
        assert_eq!(
            loaded(&ok(json!({"current": null}))),
            Loaded::Styles {
                current: json!("default"),
                available: vec![],
            }
        );
        // A 404's `{error}` body: no styles, no notice.
        let not_found = Ok(Reply {
            status: 404,
            body: r#"{"error":"session not found"}"#.into(),
        });
        assert_eq!(
            loaded(&not_found),
            Loaded::Styles {
                current: json!("default"),
                available: vec![],
            }
        );
        // `""` is not nullish: kept.
        assert_eq!(
            loaded(&ok(json!({"current": "", "available": ["a", 3, "b"]}))),
            Loaded::Styles {
                current: json!(""),
                available: vec!["a".into(), "b".into()],
            }
        );
    }

    #[test]
    fn the_load_fails_on_a_rejection_a_non_json_or_null_body() {
        // OutputStyleOverlay.tsx:37-39.
        assert_eq!(loaded(&Err(FAILED_TO_FETCH.into())), Loaded::Failed);
        let html = Ok(Reply {
            status: 500,
            body: "<html>".into(),
        });
        assert_eq!(loaded(&html), Loaded::Failed);
        assert_eq!(loaded(&ok(Value::Null)), Loaded::Failed);
        // A number body has no `.current`: no styles.
        assert_eq!(
            loaded(&ok(json!(5))),
            Loaded::Styles {
                current: json!("default"),
                available: vec![],
            }
        );
    }

    #[test]
    fn a_pick_reads_only_r_ok() {
        // OutputStyleOverlay.tsx:56-61.
        assert_eq!(
            picked("concise", &ok(json!({"ok": true}))),
            Picked::Set {
                notice: "Output style set to concise".into()
            }
        );
        let refused = Ok(Reply {
            status: 400,
            body: r#"{"ok":true}"#.into(),
        });
        assert_eq!(picked("x", &refused), Picked::Failed);
        assert_eq!(picked("x", &Err(FAILED_TO_FETCH.into())), Picked::Failed);
        // A 2xx whose body isn't JSON still lands.
        let text = Ok(Reply {
            status: 204,
            body: String::new(),
        });
        assert_eq!(
            picked("y", &text),
            Picked::Set {
                notice: set_notice("y")
            }
        );
    }

    #[test]
    fn the_model_loads_then_marks_the_current_row() {
        let mut m = OutputStyleModel::new("s1");
        assert!(m.loading());
        assert_eq!(m.body(), Body::Loading);
        assert_eq!(
            m.load_request(),
            OverlayRequest::OutputStyles {
                session_id: "s1".into()
            }
        );
        // No pick while loading (there are no rows).
        assert_eq!(m.select("default"), None);
        assert_eq!(
            m.on_loaded(&ok(
                json!({"current": "concise", "available": STATIC_OUTPUT_STYLES})
            )),
            None
        );
        assert!(!m.loading());
        let Body::Rows(rows) = m.body() else {
            panic!("rows")
        };
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows.iter()
                .filter(|r| r.current)
                .map(|r| r.style.as_str())
                .collect::<Vec<_>>(),
            ["concise"]
        );
        assert_eq!(rows[0].description, description("default"));
        // A non-string current matches no row.
        let mut n = OutputStyleModel::new("s1");
        n.on_loaded(&ok(json!({"current": 1, "available": ["1"]})));
        let Body::Rows(rows) = n.body() else {
            panic!("rows")
        };
        assert!(!rows[0].current);
    }

    #[test]
    fn a_failed_load_leaves_the_empty_line_and_its_notice() {
        let mut m = OutputStyleModel::new("s1");
        assert_eq!(m.on_loaded(&Err(FAILED_TO_FETCH.into())), Some(LOAD_FAILED));
        assert!(!m.loading());
        assert_eq!(m.body(), Body::Empty);
    }

    #[test]
    fn a_pick_disables_every_row_until_it_fails() {
        let mut m = OutputStyleModel::new("s 1");
        m.on_loaded(&ok(json!({"available": ["default", "concise"]})));
        assert_eq!(m.select("nope"), None);
        assert_eq!(
            m.select("concise"),
            Some(OverlayRequest::SetOutputStyle {
                session_id: "s 1".into(),
                style: "concise".into()
            })
        );
        assert_eq!(m.busy(), Some("concise"));
        // `disabled={busy != null}`.
        assert_eq!(m.select("default"), None);
        assert_eq!(
            m.on_picked("concise", &Err(FAILED_TO_FETCH.into())),
            Picked::Failed
        );
        assert_eq!(m.busy(), None);
        assert!(m.select("default").is_some());
        // A landed pick keeps the rows disabled (the overlay closes).
        assert_eq!(
            m.on_picked("default", &ok(json!({"ok": true}))),
            Picked::Set {
                notice: set_notice("default")
            }
        );
        assert_eq!(m.busy(), Some("default"));
    }
}
