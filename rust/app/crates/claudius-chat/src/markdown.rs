//! Parsed markdown near the viewport: one `TextViewState` per text block,
//! kept in a small LRU ([`MarkdownCache`]). The list renders only the rows
//! in (and just around) the viewport, and each render touches its blocks'
//! states, so the least recently used ones are the rows scrolled away; they
//! are dropped past [`CAPACITY`] and parse again if they scroll back in.
//!
//! A block whose text grew (a streaming reply) gets only the new tail with
//! `push_str`, which gpui-base parses incrementally; the whole message is
//! never re-parsed per delta (U00a: that took CPU p95 from 3.7 to 9.9 ms).
//! Any other change (a fold expanding, an edit) replaces the text.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::text::TextViewState;
use gpui_kit::{AppContext as _, Context, Entity};

use crate::markdown_a11y::{self, Plan};
use crate::text_a11y::{self, TextShape};

/// The note under a message that nests too deeply to format
/// (`Markdown.tsx:534`).
pub const TOO_DEEP_NOTE: &str =
    "Shown as plain text: this message nests lists or quotes too deeply to format.";

/// Parsed blocks kept (the U00a spike's rows-in-view at 4K, twice over).
pub const CAPACITY: usize = 128;

struct Entry {
    state: Entity<TextViewState>,
    text: Arc<str>,
    used: u64,
}

/// What the cache did, for the tests and the bench.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownStats {
    /// States alive now.
    pub live: usize,
    /// States created (each a full parse).
    pub created: usize,
    /// `push_str` appends.
    pub appended: usize,
    /// Full replacements of a live state's text.
    pub replaced: usize,
    /// States dropped to stay under capacity.
    pub evicted: usize,
}

pub struct MarkdownCache {
    entries: HashMap<String, Entry>,
    tick: u64,
    capacity: usize,
    stats: MarkdownStats,
}

impl Default for MarkdownCache {
    fn default() -> Self {
        Self::with_capacity(CAPACITY)
    }
}

/// How the cache brings a live state up to date with new text.
#[derive(Debug, PartialEq, Eq)]
pub enum Update<'a> {
    Same,
    Append(&'a str),
    Replace,
}

/// [`Update`] for a state holding `old`, now shown with `new`.
pub fn update<'a>(old: &Arc<str>, new: &'a Arc<str>) -> Update<'a> {
    if Arc::ptr_eq(old, new) || **old == **new {
        return Update::Same;
    }
    match new.strip_prefix(&**old) {
        Some(delta) if !old.is_empty() => Update::Append(delta),
        _ => Update::Replace,
    }
}

impl MarkdownCache {
    pub fn with_capacity(capacity: usize) -> Self {
        MarkdownCache {
            entries: HashMap::new(),
            tick: 0,
            capacity,
            stats: MarkdownStats::default(),
        }
    }

    pub fn stats(&self) -> MarkdownStats {
        MarkdownStats {
            live: self.entries.len(),
            ..self.stats
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// Block `key`'s live state, if any (for the tests).
    pub fn state(&self, key: &str) -> Option<Entity<TextViewState>> {
        self.entries.get(key).map(|e| e.state.clone())
    }

    /// Brings `e`'s state up to date with `text`.
    fn bring<V: 'static>(
        e: &mut Entry,
        stats: &mut MarkdownStats,
        text: &Arc<str>,
        cx: &mut Context<V>,
    ) {
        match update(&e.text, text) {
            Update::Same => {}
            Update::Append(delta) => {
                e.state.update(cx, |s, cx| s.push_str(delta, cx));
                stats.appended += 1;
            }
            Update::Replace => {
                e.state.update(cx, |s, cx| s.set_text(text, cx));
                stats.replaced += 1;
            }
        }
        e.text = text.clone();
    }

    /// Brings block `key`'s live state up to date with `text` ahead of its
    /// render, as [`Self::get`] would at that render; whether it had one.
    /// No state is created and its age is left alone, so only the blocks
    /// rendered lately are fed and the eviction order stays the renders'.
    ///
    /// A stream delta's row is fed as the view takes the delta (U05s), so
    /// gpui-base's background parse of the delta runs before the next
    /// frame instead of starting during it: the frame shows the delta
    /// already parsed (one draw a delta, not one with the old text and
    /// another once the parse lands), and two frames in a row lay out the
    /// growing block afresh, so GPUI's frame-to-frame line cache still
    /// holds its unchanged lines (a frame that reuses gpui-base's retained
    /// layout doesn't touch them, and the next fresh layout of the block
    /// then shapes every line again).
    pub fn feed<V: 'static>(&mut self, key: &str, text: &Arc<str>, cx: &mut Context<V>) -> bool {
        match self.entries.get_mut(key) {
            Some(e) => {
                Self::bring(e, &mut self.stats, text, cx);
                true
            }
            None => false,
        }
    }

    /// The state for block `key` showing `text`, created or brought up to
    /// date.
    pub fn get<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        cx: &mut Context<V>,
    ) -> Entity<TextViewState> {
        self.tick += 1;
        let tick = self.tick;
        if let Some(e) = self.entries.get_mut(key) {
            e.used = tick;
            Self::bring(e, &mut self.stats, text, cx);
            return e.state.clone();
        }
        let state = cx.new(|cx| TextViewState::markdown(text, cx));
        self.stats.created += 1;
        self.entries.insert(
            key.to_owned(),
            Entry {
                state: state.clone(),
                text: text.clone(),
                used: tick,
            },
        );
        state
    }

    /// Drops the least recently used states past capacity. Called once a
    /// frame, after the rows rendered, so this frame's never go.
    pub fn evict(&mut self) {
        let over = self.entries.len().saturating_sub(self.capacity);
        if over == 0 {
            return;
        }
        let mut by_age: Vec<(u64, String)> = self
            .entries
            .iter()
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        by_age.sort_unstable();
        for (_, key) in by_age.into_iter().take(over) {
            self.entries.remove(&key);
        }
        self.stats.evicted += over;
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// How a block's text is shown, which decides its accessibility nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Markdown; `math`: `<Markdown math>`.
    Markdown { math: bool },
    /// Plain text with the too-deep note under it
    /// (`PlainMarkdownFallback`).
    TooDeep,
    /// Text drawn without markdown, as the TS's DOM `shape` (U22f4).
    Plain(TextShape),
}

struct A11yEntry {
    text: Arc<str>,
    shown: Shown,
    plan: Arc<Plan>,
    used: u64,
}

/// What the accessibility cache did, for the tests and the bench.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct A11yStats {
    /// Plans alive now.
    pub live: usize,
    /// Plans built (each a parse of the block's whole text).
    pub built: usize,
    /// Renders that found their block's plan current.
    pub reused: usize,
}

/// The accessibility nodes of the text blocks near the viewport (U22f): one
/// [`Plan`] per block, built again only when the block's text changed, so a
/// row that is drawn again (a hover, a tick, another row's delta) parses
/// nothing. Kept like the parsed states: the least recently used are
/// dropped past the capacity. The text drawn without markdown (U22f4,
/// [`Shown::Plain`]) is kept here too, one plan per text.
///
/// The view asks only while an assistive technology is connected
/// (`Window::is_a11y_active`), so a transcript nobody reads with one builds
/// nothing.
pub struct A11yCache {
    entries: HashMap<String, A11yEntry>,
    tick: u64,
    capacity: usize,
    built: usize,
    reused: usize,
}

impl Default for A11yCache {
    fn default() -> Self {
        A11yCache {
            entries: HashMap::new(),
            tick: 0,
            capacity: CAPACITY,
            built: 0,
            reused: 0,
        }
    }
}

impl A11yCache {
    pub fn stats(&self) -> A11yStats {
        A11yStats {
            live: self.entries.len(),
            built: self.built,
            reused: self.reused,
        }
    }

    /// Block `key`'s plan, if it is alive (for the tests).
    pub fn plan(&self, key: &str) -> Option<Arc<Plan>> {
        self.entries.get(key).map(|e| e.plan.clone())
    }

    /// The plan for block `key` showing `text`, built when the block is new
    /// or its text or the way it is shown changed.
    pub fn get(&mut self, key: &str, text: &Arc<str>, shown: Shown) -> Arc<Plan> {
        self.tick += 1;
        let tick = self.tick;
        if let Some(e) = self.entries.get_mut(key) {
            e.used = tick;
            if e.shown == shown && update(&e.text, text) == Update::Same {
                self.reused += 1;
                return e.plan.clone();
            }
        }
        let nodes = match shown {
            Shown::Markdown { math } => markdown_a11y::blocks(text, math),
            Shown::TooDeep => markdown_a11y::plain(text, Some(TOO_DEEP_NOTE)),
            Shown::Plain(shape) => text_a11y::text_nodes(text, shape),
        };
        let plan = Arc::new(markdown_a11y::encode(&nodes));
        self.built += 1;
        self.entries.insert(
            key.to_owned(),
            A11yEntry {
                text: text.clone(),
                shown,
                plan: plan.clone(),
                used: tick,
            },
        );
        plan
    }

    /// [`Self::get`] for a text the caller holds as a `&str` (U22f4): it
    /// is copied only when the block's plan is built.
    pub fn get_str(&mut self, key: &str, text: &str, shown: Shown) -> Arc<Plan> {
        let held = match self.entries.get(key) {
            Some(e) if *e.text == *text => e.text.clone(),
            _ => Arc::from(text),
        };
        self.get(key, &held, shown)
    }

    /// Drops the least recently used plans past capacity (once a frame,
    /// after the rows rendered).
    pub fn evict(&mut self) {
        let over = self.entries.len().saturating_sub(self.capacity);
        if over == 0 {
            return;
        }
        let mut by_age: Vec<(u64, String)> = self
            .entries
            .iter()
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        by_age.sort_unstable();
        for (_, key) in by_age.into_iter().take(over) {
            self.entries.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grown_text_appends_only_its_tail() {
        let old: Arc<str> = Arc::from("Hello");
        let new: Arc<str> = Arc::from("Hello, world");
        assert_eq!(update(&old, &new), Update::Append(", world"));
    }

    #[test]
    fn the_same_text_is_left_alone_even_in_a_new_allocation() {
        let old: Arc<str> = Arc::from("same");
        assert_eq!(update(&old, &old.clone()), Update::Same);
        assert_eq!(update(&old, &Arc::from("same")), Update::Same);
    }

    #[test]
    fn any_other_change_replaces_and_so_does_growing_from_empty() {
        let old: Arc<str> = Arc::from("Hello");
        assert_eq!(update(&old, &Arc::from("Help")), Update::Replace);
        assert_eq!(update(&Arc::from(""), &Arc::from("x")), Update::Replace);
    }

    #[test]
    fn a_blocks_nodes_are_built_once_per_text_and_way_of_showing() {
        let mut cache = A11yCache::default();
        let hello: Arc<str> = Arc::from("# Hello");
        let first = cache.get("t:a:0", &hello, Shown::Markdown { math: true });
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 1,
                built: 1,
                reused: 0
            }
        );
        // The same text, in the same allocation or another: the same plan.
        let again = cache.get("t:a:0", &hello, Shown::Markdown { math: true });
        let equal = cache.get(
            "t:a:0",
            &Arc::from("# Hello"),
            Shown::Markdown { math: true },
        );
        assert!(Arc::ptr_eq(&first, &again) && Arc::ptr_eq(&first, &equal));
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 1,
                built: 1,
                reused: 2
            }
        );
        // A grown text (a delta) builds again.
        let grown = cache.get(
            "t:a:0",
            &Arc::from("# Hello\n\nworld"),
            Shown::Markdown { math: true },
        );
        assert_eq!(grown.len(), first.len() + 2);
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 1,
                built: 2,
                reused: 2
            }
        );
        // So does the same text shown another way: without math (the
        // formula is its source again), or plain under the too-deep note.
        let formula: Arc<str> = Arc::from("$$\nx\n$$");
        let math = cache.get("t:a:0", &formula, Shown::Markdown { math: true });
        assert!(math.is_empty());
        let code = cache.get("t:a:0", &formula, Shown::Markdown { math: false });
        assert_eq!(code.len(), 2);
        assert_eq!(cache.stats().built, 4);
        let noted = cache.get("t:a:0", &formula, Shown::TooDeep);
        assert_eq!(noted.len(), 4);
        assert_eq!(noted.nodes()[2].value(), Some(TOO_DEEP_NOTE));
        // Another block has its own plan.
        cache.get("t:a:1", &hello, Shown::Markdown { math: true });
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 2,
                built: 6,
                reused: 2
            }
        );
        assert!(cache.plan("t:a:1").is_some() && cache.plan("t:b:0").is_none());
    }

    #[test]
    fn the_least_recently_used_plans_go_past_capacity() {
        let mut cache = A11yCache {
            capacity: 2,
            ..Default::default()
        };
        let text: Arc<str> = Arc::from("x");
        for key in ["c", "b", "a"] {
            cache.get(key, &text, Shown::TooDeep);
        }
        // `c` is used again, so `b` is the oldest (not `a`, the first by
        // name).
        cache.get("c", &text, Shown::TooDeep);
        cache.evict();
        assert!(cache.plan("a").is_some() && cache.plan("c").is_some());
        assert!(cache.plan("b").is_none());
        assert_eq!(cache.stats().live, 2);
        cache.evict();
        assert_eq!(cache.stats().live, 2);
        cache.clear();
        assert_eq!(cache.stats().live, 0);
    }
}
