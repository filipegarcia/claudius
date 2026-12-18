//! In-session transcript search (`components/chat/TranscriptSearch.tsx`,
//! `lib/client/find-in-transcript.ts`) as a pure model (U10b2).
//!
//! Scans the rendered transcript entries with a literal or regex pattern
//! (case-insensitive by default, case-sensitive when `match_case` is on),
//! tracks all match occurrences up to [`MAX_MATCHES`], steps through matches
//! with wrap-around (`next` / `prev`), and formats the `N of M matches`
//! counter (`TranscriptSearch.tsx:258-265`).

use regex::RegexBuilder;

/// Safety cap so a pathological query (`"e"` over a huge transcript) stays
/// cheap (`find-in-transcript.ts:77`).
pub const MAX_MATCHES: usize = 5_000;

/// The find input's placeholder (`TranscriptSearch.tsx:240`).
pub const PLACEHOLDER: &str = "Find in transcript\u{2026}";

/// One searchable message/row in a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEntry {
    /// The message's uuid (used to jump to and highlight the row).
    pub uuid: String,
    /// The row's role (`"user"`, `"assistant"`, `"system"`).
    pub role: String,
    /// The visible text of this entry.
    pub text: String,
}

impl SearchEntry {
    pub fn new(uuid: impl Into<String>, role: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            uuid: uuid.into(),
            role: role.into(),
            text: text.into(),
        }
    }
}

/// One match occurrence within a [`SearchEntry`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    /// Index into the `entries` slice.
    pub entry_index: usize,
    /// The matched message's uuid.
    pub message_uuid: String,
    /// Start byte offset within `entries[entry_index].text`.
    pub start: usize,
    /// End byte offset (exclusive) within `entries[entry_index].text`.
    pub end: usize,
}

/// Scans `entries` for `query`. Returns `Err(msg)` only when `use_regex` is
/// true and `query` is not a valid regular expression.
pub fn find_matches(
    entries: &[SearchEntry],
    query: &str,
    match_case: bool,
    use_regex: bool,
    max_matches: usize,
) -> Result<Vec<SearchMatch>, String> {
    if query.is_empty() || max_matches == 0 {
        return Ok(Vec::new());
    }
    let pattern = if use_regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!match_case)
        .build()
        .map_err(|e| e.to_string())?;

    let mut out = Vec::new();
    for (entry_index, entry) in entries.iter().enumerate() {
        for m in re.find_iter(&entry.text) {
            if out.len() >= max_matches {
                return Ok(out);
            }
            // Skip zero-length regex matches (e.g. `^`, `a*`) that don't
            // highlight any span, unless the query itself can only match empty.
            if m.start() == m.end() {
                continue;
            }
            out.push(SearchMatch {
                entry_index,
                message_uuid: entry.uuid.clone(),
                start: m.start(),
                end: m.end(),
            });
        }
    }
    Ok(out)
}

/// Pure state of the in-session find bar (`TranscriptSearch.tsx`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptSearchModel {
    query: String,
    match_case: bool,
    use_regex: bool,
    regex_error: Option<String>,
    loading_older: bool,
    matches: Vec<SearchMatch>,
    current: Option<usize>,
}

impl TranscriptSearchModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_options(
        query: impl Into<String>,
        match_case: bool,
        use_regex: bool,
        entries: &[SearchEntry],
    ) -> Self {
        let mut m = Self {
            query: query.into(),
            match_case,
            use_regex,
            ..Self::default()
        };
        m.rescan(entries);
        m
    }

    // ---- reads ------------------------------------------------------------

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn match_case(&self) -> bool {
        self.match_case
    }

    pub fn use_regex(&self) -> bool {
        self.use_regex
    }

    pub fn regex_error(&self) -> Option<&str> {
        self.regex_error.as_deref()
    }

    pub fn loading_older(&self) -> bool {
        self.loading_older
    }

    pub fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    pub fn count(&self) -> usize {
        self.matches.len()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current_match(&self) -> Option<&SearchMatch> {
        self.current.and_then(|i| self.matches.get(i))
    }

    pub fn current_message_uuid(&self) -> Option<&str> {
        self.current_match().map(|m| m.message_uuid.as_str())
    }

    /// The counter text (`TranscriptSearch.tsx:258-265`).
    pub fn status_text(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if self.regex_error.is_some() {
            return "Invalid regex".into();
        }
        if self.matches.is_empty() {
            return if self.loading_older {
                "Searching\u{2026}".into()
            } else {
                "No matches".into()
            };
        }
        let cur = self.current.unwrap_or(0);
        let n = self.matches.len();
        format!(
            "{} of {} match{}",
            cur + 1,
            n,
            if n == 1 { "" } else { "es" }
        )
    }

    /// True when the status text should render in the error tone (`red-400`).
    pub fn is_error_tone(&self) -> bool {
        !self.query.is_empty()
            && (self.regex_error.is_some() || (self.matches.is_empty() && !self.loading_older))
    }

    // ---- mutations --------------------------------------------------------

    pub fn set_query(&mut self, query: impl Into<String>, entries: &[SearchEntry]) {
        self.query = query.into();
        self.rescan(entries);
    }

    pub fn set_match_case(&mut self, match_case: bool, entries: &[SearchEntry]) {
        self.match_case = match_case;
        self.rescan(entries);
    }

    pub fn toggle_match_case(&mut self, entries: &[SearchEntry]) {
        self.match_case = !self.match_case;
        self.rescan(entries);
    }

    pub fn set_use_regex(&mut self, use_regex: bool, entries: &[SearchEntry]) {
        self.use_regex = use_regex;
        self.rescan(entries);
    }

    pub fn toggle_use_regex(&mut self, entries: &[SearchEntry]) {
        self.use_regex = !self.use_regex;
        self.rescan(entries);
    }

    pub fn set_loading_older(&mut self, loading: bool) {
        self.loading_older = loading;
    }

    /// Fresh scan after a query or option change: picks the first match.
    pub fn rescan(&mut self, entries: &[SearchEntry]) {
        match find_matches(
            entries,
            &self.query,
            self.match_case,
            self.use_regex,
            MAX_MATCHES,
        ) {
            Ok(matches) => {
                self.regex_error = None;
                self.current = (!matches.is_empty()).then_some(0);
                self.matches = matches;
            }
            Err(err) => {
                self.regex_error = Some(err);
                self.matches.clear();
                self.current = None;
            }
        }
    }

    /// Rescan after a transcript mutation (streaming tokens, older page
    /// prepended): keeps the current match by `(message_uuid, start)` so the
    /// counter doesn't jump under the reader (`TranscriptSearch.tsx:88-110`).
    pub fn rescan_preserving_current(&mut self, entries: &[SearchEntry]) {
        let prev = self
            .current_match()
            .map(|m| (m.message_uuid.clone(), m.start));
        let prev_idx = self.current;
        match find_matches(
            entries,
            &self.query,
            self.match_case,
            self.use_regex,
            MAX_MATCHES,
        ) {
            Ok(matches) => {
                self.regex_error = None;
                self.current = if matches.is_empty() {
                    None
                } else if let Some((uuid, start)) = prev {
                    matches
                        .iter()
                        .position(|m| m.message_uuid == uuid && m.start >= start)
                        .or_else(|| matches.iter().position(|m| m.message_uuid == uuid))
                        .or_else(|| prev_idx.map(|i| i.min(matches.len() - 1)))
                        .or(Some(0))
                } else {
                    Some(0)
                };
                self.matches = matches;
            }
            Err(err) => {
                self.regex_error = Some(err);
                self.matches.clear();
                self.current = None;
            }
        }
    }

    /// Steps by `delta` (`+1` next, `-1` prev) with wrap-around
    /// (`TranscriptSearch.tsx:187-196`).
    pub fn step(&mut self, delta: isize) -> Option<&SearchMatch> {
        let len = self.matches.len();
        if len == 0 {
            self.current = None;
            return None;
        }
        let cur = self.current.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.current = Some(next);
        self.matches.get(next)
    }

    pub fn next_match(&mut self) -> Option<&SearchMatch> {
        self.step(1)
    }

    pub fn prev_match(&mut self) -> Option<&SearchMatch> {
        self.step(-1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<SearchEntry> {
        vec![
            SearchEntry::new("m1", "user", "Hello world, hello Rust!"),
            SearchEntry::new("m2", "assistant", "HELLO from Claude. Error code 404."),
            SearchEntry::new("m3", "user", "Check [foo](bar) and error 500."),
        ]
    }

    #[test]
    fn plain_case_insensitive_search_and_status() {
        let entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        assert_eq!(m.status_text(), "");
        assert!(!m.is_error_tone());

        m.set_query("hello", &entries);
        assert_eq!(m.count(), 3);
        assert_eq!(m.current_index(), Some(0));
        assert_eq!(m.current_message_uuid(), Some("m1"));
        assert_eq!(m.status_text(), "1 of 3 matches");
        assert!(!m.is_error_tone());
    }

    #[test]
    fn case_sensitive_toggle_filters_matches() {
        let entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        m.set_query("Hello", &entries);
        assert_eq!(m.count(), 3);

        m.toggle_match_case(&entries);
        assert!(m.match_case());
        assert_eq!(m.count(), 1);
        assert_eq!(m.status_text(), "1 of 1 match");
        assert_eq!(m.current_message_uuid(), Some("m1"));
    }

    #[test]
    fn plain_mode_escapes_regex_metacharacters() {
        let entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        m.set_query("[foo](bar)", &entries);
        assert_eq!(m.count(), 1);
        assert_eq!(m.current_message_uuid(), Some("m3"));
    }

    #[test]
    fn regex_mode_matches_patterns_and_handles_invalid_regex() {
        let entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        m.set_use_regex(true, &entries);
        m.set_query(r"error\s+\w*\s*\d{3}", &entries);
        assert!(m.regex_error().is_none());
        assert_eq!(m.count(), 2);
        assert_eq!(m.matches()[0].message_uuid, "m2");
        assert_eq!(m.matches()[1].message_uuid, "m3");

        m.set_query("[unclosed", &entries);
        assert!(m.regex_error().is_some());
        assert_eq!(m.count(), 0);
        assert_eq!(m.current_index(), None);
        assert_eq!(m.status_text(), "Invalid regex");
        assert!(m.is_error_tone());
    }

    #[test]
    fn next_and_prev_wrap_around() {
        let entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        m.set_query("hello", &entries);
        assert_eq!(m.current_index(), Some(0));
        assert_eq!(m.current_message_uuid(), Some("m1"));

        // Prev from 0 wraps to last (2 -> m2)
        assert_eq!(m.prev_match().unwrap().message_uuid, "m2");
        assert_eq!(m.current_index(), Some(2));
        assert_eq!(m.status_text(), "3 of 3 matches");

        // Next from last wraps to 0 (m1)
        assert_eq!(m.next_match().unwrap().message_uuid, "m1");
        assert_eq!(m.current_index(), Some(0));

        // Next -> 1 (m1 second occurrence)
        let second = m.next_match().unwrap();
        assert_eq!(second.message_uuid, "m1");
        assert!(second.start > 0);
        assert_eq!(m.current_index(), Some(1));
    }

    #[test]
    fn no_matches_and_loading_older_status() {
        let entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        m.set_query("zzzz", &entries);
        assert_eq!(m.count(), 0);
        assert_eq!(m.status_text(), "No matches");
        assert!(m.is_error_tone());

        m.set_loading_older(true);
        assert_eq!(m.status_text(), "Searching\u{2026}");
        assert!(!m.is_error_tone());
    }

    #[test]
    fn rescan_preserving_current_tracks_position_when_older_prepended() {
        let mut entries = sample_entries();
        let mut m = TranscriptSearchModel::new();
        m.set_query("hello", &entries);
        // Move to m2's match (index 2).
        m.next_match();
        m.next_match();
        assert_eq!(m.current_message_uuid(), Some("m2"));

        // Prepend an older message containing "hello".
        entries.insert(0, SearchEntry::new("m0", "user", "hello earlier"));
        m.rescan_preserving_current(&entries);
        assert_eq!(m.count(), 4);
        assert_eq!(m.current_message_uuid(), Some("m2"));
        assert_eq!(m.current_index(), Some(3));
    }
}
