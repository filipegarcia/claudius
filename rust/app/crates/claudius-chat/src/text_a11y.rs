//! The transcript's text that isn't markdown, for a screen reader (U22f4):
//! a thinking body, a `!` command's output, the tool cards' plain text, a
//! prompt's text between its image thumbnails. The view draws these as
//! GPUI text, which writes no accessibility node, so each one's node(s)
//! are built here and pushed under its element by `block_a11y`, through
//! the same cache and the same "only while an assistive technology is
//! connected" gate as the markdown's ([`crate::markdown_a11y`], U22f).
//!
//! [`text_nodes`] is pure: a text and the [`TextShape`] the TS's DOM gives
//! it, to the [`A11yNode`]s a browser exposes for that DOM.
//!
//! | DOM | shape | nodes |
//! |---|---|---|
//! | a `<span>` / `<div>`'s text | [`TextShape::Text`] | a [`Kind::Text`] (static text) |
//! | the same with a `title` (U22f4c) | [`TextShape::Titled`] ([`titled`]) | a [`Kind::Text`] described by the title |
//! | inline `<span>`s / `<code>`s in a row, with no element of their own around them | [`TextShape::Runs`] ([`runs_text`]) | a [`Kind::Text`] per run |
//! | a `<p>` | [`TextShape::Para`] | a [`Kind::Paragraph`] with the text as one run, as [`crate::markdown_a11y::plain`] |
//! | a `<pre>` | [`TextShape::Pre`] | a [`Kind::Pre`] group holding the text |
//! | an `<ul>` / `<ol>` (Tailwind's `list-style: none`: no marker) | [`TextShape::List`] ([`list_text`], [`titled_list_text`]) | a [`Kind::List`] of [`Kind::ListItem`]s, each holding its texts, an `<li title>` described by it |
//!
//! Where each one is drawn (the view's call sites), and the TS it follows:
//!
//! - `ThinkingBlock.tsx:69-85`: the open body's text, or its italic note.
//! - `UserMessage.tsx:371-387` (`BashIOBlock`): stdout and stderr, each a
//!   `<pre>`; "(no output)".
//! - `UserMessage.tsx:262-299` (`InlineUserText`'s image branch): each
//!   `whitespace-pre-wrap` text run and each thumbnail's `#N` caption (the
//!   thumbnail is already a button named by its image's `alt`, U22e).
//! - `ToolCall.tsx`: a path that isn't a link (:277-282); the header's
//!   files-returned count, Staged, Continuing in background, the elapsed
//!   time, the interrupted and not-run reasons (:305-378); the section
//!   labels "plan", "drafted report", "input", the result's label, "files
//!   returned" (:397-466); the report's "Review and send this report from
//!   /feedback." (:419-421); the input and result `<pre>`s (:437, :453);
//!   the files returned `<ul>` (:469-479).
//! - `JsonBlock.tsx:39-52`: the `<pre>` (one text: the tokens' `<span>`s
//!   read as one run).
//! - `FilePreview.tsx:90-98`: the HTML preview's stand-in, "Preview of
//!   <file>" (the TS's `<iframe>` is titled so).
//! - `TaskBlock.tsx`: the spawn prompt and the hand-back `<pre>`s
//!   (:231, :261); the error (:236-240); the empty trail's note (:241-248);
//!   a provenance `<p>` (:271-279); a subagent prompt's "→ subagent" label
//!   and text (:311-314); a reply's "Subagent" label (:319-322).
//! - `WorkflowBlock.tsx`: the description `<p>` (:191), the live summary
//!   (:196), "Preparing workflow…" (:201), "Phases" and its `<ol>`
//!   (:206-221), the note under it (:222-224), the error (:228-232),
//!   "Result" and its text (:236-241), the run and transcripts lines
//!   (:248-255), the script `<pre>` (:293; the args and raw output are
//!   `JsonBlock`s).
//! - `ProposeGoalBlock.tsx`: "Completion condition" (:117-119), the
//!   condition or "Proposing a goal…" (:120-126), the note (:129-139).
//!
//! And the transcript's chrome (U22f4a), each with its `title` as a
//! description where it has one (U22f4c):
//!
//! - `AssistantMessage.tsx`: "streaming…" (:98), the Interrupted badge
//!   (:105-113), the error badge (:116-123). ("Claude" names the row's
//!   Article and the stamp describes it, U22e.)
//! - `UserMessage.tsx:134-151`: the Goal and Suggested badges, in the DOM's
//!   case ("Goal"; CSS draws "GOAL").
//! - `ToolCall.tsx:302-378`: the header's badges' titles; :469-478 each
//!   files-returned `<li>`'s title.
//! - `SystemPill.tsx`: a reminder's opened body (:289-293); the hook
//!   failure's reason (:324-335; the whole stderr, as the DOM holds it
//!   under `line-clamp-3`); a compaction's opened summary (:428-454): the
//!   tools line's runs ("Tools called before this summary:" and each
//!   `<code>`), then the body.
//! - `SystemPill.tsx`, each pill's own one-line texts (U22f4a1): the
//!   one-line pill's label, `×N` (described by its `title`) and detail
//!   (:234-243; a retry's, a hook's and the other kinds'); a compaction's
//!   label, stats and detail (:392-394) and, in a resumed session, its
//!   lead, its path (described by itself, its `title`) and the " · "
//!   before the link (:408-427); a reset's label, detail and time
//!   (described by the full date, :479-485); a rate limit's headline,
//!   "· resets …", the countdown and "until reset", the
//!   pay-as-you-go lead and its ".", the blocked or extra-usage line,
//!   "Slow your burn:" and the next steps' lead (:666-801); a refusal's
//!   label and detail (:206-207). A failed hook's line and a reminder's
//!   are `<button>`s, named by their text (U22e).
//! - The panels under a reply (U22f4a2), keyed `hit:<uuid>/<part>` and
//!   `opus:<uuid>/<part>`: `RateLimitHitPanel.tsx`'s title, or the
//!   model's "needs usage credits" (:140-151), "· resets …" (:149), the
//!   countdown and "until reset" (:154-160), "Now using <model>." as its
//!   runs (:162-166), the auto-continue notice (:176) and each muted
//!   `<span>` of the last line, by its place (`next:<i>`, :195-290);
//!   `OpusHighDemandPanel.tsx`'s title (:27) and its hint's runs, the text
//!   either side of the `/model` `<code>` and the code (:29-32).
//! - `MessageList.tsx:807-821` (`WorkingRow`): "Claude is working…" or
//!   "Disconnected — reconnecting…"; `SpinnerTip.tsx`: the retry's message
//!   (:102), or the tip's runs ("Tip:" and its text, :140-145). Its
//!   command and its × are buttons (U22e).
//! - `MessageList.tsx:636-645`: "Loading older messages…", "Scroll up for
//!   older messages", "Beginning of conversation".
//!
//! A control's own text is not here: a `<button>` or `<summary>` is named
//! by its text and its children are presentational (U22e named them).
//! Section labels are the DOM's text ("input"), not the CSS-uppercased one
//! drawn, as U22e's `<summary>` names.

use crate::markdown_a11y::{A11yNode, Kind, plain};

/// The DOM a text is drawn as in the TS, which decides its nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextShape {
    /// A `<span>` or `<div>`'s text: one static text.
    Text,
    /// A `<span>` or `<div>` with a `title`: one static text, described by
    /// the title. [`titled`] writes it (the text, [`TITLE`], the title).
    Titled,
    /// Inline elements in a row with no node around them (a `<span>`, then
    /// `<code>`s): a static text each. [`runs_text`] writes it (the runs
    /// separated by [`FIELD`]).
    Runs,
    /// A `<p>`.
    Para,
    /// A `<pre>`.
    Pre,
    /// An `<ul>` / `<ol>`: the text holds one item per line, and an item's
    /// texts (its `<span>`s) are separated by [`FIELD`], then an `<li
    /// title>`'s title after [`TITLE`]. [`list_text`] and
    /// [`titled_list_text`] write it.
    List { ordered: bool },
}

/// Separates an item's texts in a [`TextShape::List`] text, and the runs
/// of a [`TextShape::Runs`] one.
pub const FIELD: char = '\u{1f}';

/// Separates a [`TextShape::Titled`] text, or a list item, from its title.
pub const TITLE: char = '\u{1e}';

/// `text` with a line break, [`FIELD`] or [`TITLE`] as a space (in a list
/// item), or with only the separators as spaces.
fn clean(text: &str, breaks: bool) -> impl Iterator<Item = char> + '_ {
    text.chars().map(move |c| match c {
        '\n' | '\r' if breaks => ' ',
        FIELD | TITLE => ' ',
        c => c,
    })
}

/// A [`TextShape::List`] text: `items`, each its texts. A line break, a
/// [`FIELD`] or a [`TITLE`] inside a text becomes a space, so it can't
/// split the item.
pub fn list_text<I, F, S>(items: I) -> String
where
    I: IntoIterator<Item = F>,
    F: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    titled_list_text(items.into_iter().map(|item| (item, None::<&str>)))
}

/// [`list_text`] with each `<li>`'s `title`, if it has one (U22f4c).
pub fn titled_list_text<I, F, S, T>(items: I) -> String
where
    I: IntoIterator<Item = (F, Option<T>)>,
    F: IntoIterator<Item = S>,
    S: AsRef<str>,
    T: AsRef<str>,
{
    let mut out = String::new();
    for (i, (item, title)) in items.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (j, field) in item.into_iter().enumerate() {
            if j > 0 {
                out.push(FIELD);
            }
            out.extend(clean(field.as_ref(), true));
        }
        if let Some(title) = title {
            out.push(TITLE);
            out.extend(clean(title.as_ref(), true));
        }
    }
    out
}

/// A [`TextShape::Titled`] text: `text` and its `title` (U22f4c). A
/// [`TITLE`] or [`FIELD`] inside either becomes a space.
pub fn titled(text: &str, title: &str) -> String {
    let mut out: String = clean(text, false).collect();
    out.push(TITLE);
    out.extend(clean(title, false));
    out
}

/// A [`TextShape::Runs`] text: `runs`, a [`FIELD`] or [`TITLE`] inside one
/// as a space.
pub fn runs_text<I, S>(runs: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = String::new();
    for (i, run) in runs.into_iter().enumerate() {
        if i > 0 {
            out.push(FIELD);
        }
        out.extend(clean(run.as_ref(), false));
    }
    out
}

/// `text` split at its first [`TITLE`]: the text and its title.
fn split_title(text: &str) -> (&str, Option<&str>) {
    match text.split_once(TITLE) {
        Some((text, title)) => (text, Some(title)),
        None => (text, None),
    }
}

/// The nodes a browser exposes for `text` drawn as `shape`. An empty text
/// (or one of only white space, which a browser drops) has none, title or
/// not; so has a blank run.
pub fn text_nodes(text: &str, shape: TextShape) -> Vec<A11yNode> {
    let blank = |t: &str| t.trim().is_empty();
    match shape {
        _ if blank(text) => Vec::new(),
        TextShape::Text => vec![leaf(text)],
        TextShape::Titled => match split_title(text) {
            (t, _) if blank(t) => Vec::new(),
            (t, title) => vec![described(leaf(t), title)],
        },
        TextShape::Runs => text.split(FIELD).filter(|t| !blank(t)).map(leaf).collect(),
        TextShape::Para => plain(text, None),
        TextShape::Pre => vec![group(Kind::Pre, vec![leaf(text)])],
        TextShape::List { ordered } => {
            let items: Vec<A11yNode> = text
                .split('\n')
                .map(|line| {
                    let (line, title) = split_title(line);
                    let texts = line.split(FIELD).filter(|t| !blank(t)).map(leaf).collect();
                    described(group(Kind::ListItem, texts), title)
                })
                .collect();
            vec![group(Kind::List { ordered, start: 1 }, items)]
        }
    }
}

fn leaf(text: &str) -> A11yNode {
    A11yNode {
        kind: Kind::Text,
        text: text.to_owned(),
        children: Vec::new(),
        description: None,
    }
}

fn group(kind: Kind, children: Vec<A11yNode>) -> A11yNode {
    A11yNode {
        kind,
        text: String::new(),
        children,
        description: None,
    }
}

/// `node` described by `title`; a blank title is none (a browser exposes
/// no empty description).
fn described(mut node: A11yNode, title: Option<&str>) -> A11yNode {
    node.description = title.filter(|t| !t.trim().is_empty()).map(str::to_owned);
    node
}
