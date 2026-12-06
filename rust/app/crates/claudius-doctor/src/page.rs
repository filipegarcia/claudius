//! [`DoctorPage`]: the Doctor page's state and rules, without GPUI. It
//! mirrors `app/doctor/page.tsx`, each method citing what it ports; the
//! requests it wants go out as [`Req`]s, and their answers come back
//! through [`DoctorPage::reply`].
//!
//! The page's effects, as React runs them:
//! - on mount, and on each Re-run (`refresh`: `setLoading(true)` and the
//!   `refetchTrigger` bump): `GET /api/doctor`. A new run aborts the one in
//!   flight, whose answer (and its `finally`) is then dropped;
//! - `fixCheck(id)`: `POST /api/doctor/fix`, then a Re-run when it worked;
//! - whenever a report lands while the URL has `?section=prompt-audit`, the
//!   Prompt audit section scrolls into view (the `[report]` effect). The
//!   section is read then (`window.location.search`), so a section change
//!   on a mounted page scrolls nothing until the next report.

use crate::types::{Check, PROMPT_AUDIT, Report};

/// The Prompt audit section's empty state (page.tsx:178).
pub const AUDIT_EMPTY: &str = "No CLAUDE.md files, skills, agents, or commands found to audit yet.";

/// A request the page wants made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Req {
    /// `GET /api/doctor`; its answer counts only while `ticket` is the
    /// latest run's.
    Report { ticket: u64 },
    /// `POST /api/doctor/fix` `{id}`.
    Fix { id: String },
}

/// An answer to a [`Req`].
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Report(u64, Result<Option<Report>, String>),
    Fix(Result<(), String>),
}

/// The page's state (page.tsx:30–56).
#[derive(Clone, Debug, PartialEq)]
pub struct DoctorPage {
    /// `report`: none until the first answer (the body draws nothing).
    pub report: Option<Report>,
    /// `error`: the last run's failure, cleared by the next run that works
    /// (not by starting one).
    pub error: Option<String>,
    /// `loading`: "running checks…".
    pub loading: bool,
    /// `fixingId`: the check whose Fix is in flight ("Fixing…", disabled).
    pub fixing_id: Option<String>,
    /// `fixError`: "Fix failed: …", cleared when a Fix starts.
    pub fix_error: Option<String>,
    /// The route's `?section=`, as `window.location.search` reads it.
    pub section: Option<String>,
    /// Bumped each time the `[report]` effect scrolls the Prompt audit
    /// section into view; the view scrolls when it changes.
    pub audit_scrolls: u64,
    ticket: u64,
}

impl DoctorPage {
    /// The page mounted on a URL whose `?section=` is `section`: loading,
    /// and the first run.
    pub fn new(section: Option<String>) -> (DoctorPage, Vec<Req>) {
        (
            DoctorPage {
                report: None,
                error: None,
                loading: true,
                fixing_id: None,
                fix_error: None,
                section,
                audit_scrolls: 0,
                ticket: 1,
            },
            vec![Req::Report { ticket: 1 }],
        )
    }

    /// The URL's `?section=` changed under the mounted page (Next keeps the
    /// page: nothing runs).
    pub fn set_section(&mut self, section: Option<String>) {
        self.section = section;
    }

    /// `refresh` (Re-run): `setLoading(true)`, then a new run.
    pub fn refresh(&mut self) -> Vec<Req> {
        self.loading = true;
        self.ticket += 1;
        vec![Req::Report {
            ticket: self.ticket,
        }]
    }

    /// `fixCheck(id)`: `setFixingId(id)`, `setFixError(null)`, the POST.
    /// The row's button is disabled while its own fix is in flight
    /// (`disabled={fixingId === c.id}`), so that click does nothing.
    pub fn fix(&mut self, id: &str) -> Vec<Req> {
        if self.fixing_id.as_deref() == Some(id) {
            return Vec::new();
        }
        self.fixing_id = Some(id.to_owned());
        self.fix_error = None;
        vec![Req::Fix { id: id.to_owned() }]
    }

    /// An answer.
    pub fn reply(&mut self, reply: Reply) -> Vec<Req> {
        match reply {
            Reply::Report(ticket, r) => {
                // The effect's cleanup aborted a superseded run: its
                // `.then`, `.catch` and `finally` all skip.
                if ticket != self.ticket {
                    return Vec::new();
                }
                match r {
                    Ok(report) => {
                        // `setReport(d)` is always a new object: the
                        // `[report]` effect runs (and returns early on a
                        // falsy one).
                        if report.is_some() && self.section.as_deref() == Some(PROMPT_AUDIT) {
                            self.audit_scrolls += 1;
                        }
                        self.report = report;
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e),
                }
                self.loading = false;
                Vec::new()
            }
            Reply::Fix(r) => {
                // `finally { setFixingId(null) }`, whichever fix settled.
                self.fixing_id = None;
                match r {
                    Ok(()) => self.refresh(),
                    Err(e) => {
                        self.fix_error = Some(e);
                        Vec::new()
                    }
                }
            }
        }
    }

    /// The "Checks" list: `report.checks.filter((c) => c.category !==
    /// "prompt-audit")`.
    pub fn general(&self) -> Vec<&Check> {
        self.checks().filter(|c| !c.is_prompt_audit()).collect()
    }

    /// The "Prompt audit" list (empty: [`AUDIT_EMPTY`]).
    pub fn audit(&self) -> Vec<&Check> {
        self.checks().filter(|c| c.is_prompt_audit()).collect()
    }

    fn checks(&self) -> impl Iterator<Item = &Check> {
        self.report.iter().flat_map(|r| r.checks.iter())
    }

    /// The header's error (`{error && …}`: an empty one draws nothing).
    pub fn error_shown(&self) -> Option<&str> {
        self.error.as_deref().filter(|e| !e.is_empty())
    }

    /// The header's "Fix failed: …" (`{fixError && …}`).
    pub fn fix_error_shown(&self) -> Option<String> {
        self.fix_error
            .as_deref()
            .filter(|e| !e.is_empty())
            .map(|e| format!("Fix failed: {e}"))
    }

    /// Whether `c`'s Fix shows (`c.fixable && c.status !== "ok"`).
    pub fn shows_fix(c: &Check) -> bool {
        c.fixable && !c.status.is_ok()
    }

    /// Whether `c`'s link shows (`c.link && c.status !== "ok"`).
    pub fn shows_link(c: &Check) -> bool {
        c.link.is_some() && !c.status.is_ok()
    }

    /// Whether `c`'s fix is the one in flight (`fixingId === c.id`): its
    /// button is disabled and reads "Fixing…".
    pub fn fixing(&self, c: &Check) -> bool {
        self.fixing_id.as_deref() == Some(c.id.as_str())
    }

    /// The Fix button's label.
    pub fn fix_label(&self, c: &Check) -> &'static str {
        if self.fixing(c) {
            "Fixing\u{2026}"
        } else {
            "Fix"
        }
    }

    /// The Fix button's `title`.
    pub fn fix_title(c: &Check) -> String {
        format!("Create the missing directory for \"{}\"", c.label)
    }
}
