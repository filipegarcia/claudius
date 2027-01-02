//! A reply's inline-code file links (U21p11, CC 2.1.335): `Markdown.tsx`'s
//! `InlineCode` (:40-68). A single-backtick span that reads as a project
//! file (`README.md:84`, `src/a.ts#L42`, an absolute path under the
//! workspace) is drawn as a same-window link to the Files page at the line
//! it names, titled "Open in Files at line N"; any other span stays plain
//! code. Pure: the decision here, its drawing in `view::inline_code_view`,
//! its accessibility node in [`crate::markdown_a11y`].
//!
//! `tests/inline_code_link_golden.rs` replays a recording of the real TS
//! (`rust/scripts/inline-code-link-golden.mjs`: `Markdown` drawn by
//! react-dom/server under `FileLinkProvider`).

use markdown::mdast;

use crate::text::js_trim;
use crate::tool_text::{
    files_href_at, is_local_file_ref, link_href_workspace_target, looks_like_file_path,
    normalize_local_path, parse_line_suffix, to_workspace_relative_in,
};

/// `FileLinkBase` (`lib/client/file-link-context.ts`): the workspace a span's
/// path must resolve into, and the folder Claude was in (`agentCwd`, CC
/// 2.1.337) that a relative path resolves against.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InlineLinkBase {
    pub workspace_id: String,
    /// The workspace root (absolute).
    pub cwd: String,
    pub agent_cwd: Option<String>,
}

/// The link an inline-code span draws as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineCodeLink {
    /// What the link shows: the span's text, as written.
    pub text: String,
    /// The workspace-relative path it opens.
    pub rel_path: String,
    /// The 1-based line it names (`parseLineSuffix` keeps `1..=MAX_LINE`).
    pub line: Option<u32>,
    /// `filesHref(workspaceId, rel, line)`: `/<ws>/files?path=…[&line=N]`.
    pub href: String,
    /// The `title`: "Open in Files at line N" / "Open in Files".
    pub title: String,
}

/// The text a link shows, `None` with a picture or a line break in it.
fn link_text(nodes: &[mdast::Node]) -> Option<String> {
    nodes
        .iter()
        .map(|n| match n {
            mdast::Node::Text(t) => Some(t.value.replace('\n', " ")),
            mdast::Node::InlineCode(c) => Some(c.value.clone()),
            mdast::Node::Emphasis(e) => link_text(&e.children),
            mdast::Node::Strong(s) => link_text(&s.children),
            mdast::Node::Delete(d) => link_text(&d.children),
            _ => None,
        })
        .collect()
}

/// `InlineCode`'s `title`.
pub fn link_title(line: Option<u32>) -> String {
    match line {
        Some(n) => format!("Open in Files at line {n}"),
        None => "Open in Files".to_owned(),
    }
}

impl InlineLinkBase {
    /// A chat without a workspace (`useFileLink()` is null): no path opens
    /// in Files, so a link to a file is plain text wherever the file is
    /// (GF277).
    pub fn nowhere() -> Self {
        InlineLinkBase {
            workspace_id: String::new(),
            cwd: String::new(),
            agent_cwd: None,
        }
    }

    fn is_nowhere(&self) -> bool {
        self.workspace_id.is_empty()
    }

    /// `InlineCode`'s decision for the span `text`: `looksLikeFilePath`, then
    /// `parseLineSuffix`, then `toWorkspaceRelative(path, cwd, agentCwd)`;
    /// `None` draws it as plain code.
    pub fn link(&self, text: &str) -> Option<InlineCodeLink> {
        if self.is_nowhere() || !looks_like_file_path(text) {
            return None;
        }
        let target = parse_line_suffix(text);
        let rel_path =
            to_workspace_relative_in(&target.path, &self.cwd, self.agent_cwd.as_deref())?;
        // `parseLineSuffix` keeps a line only in `1..=MAX_LINE`.
        let line = target.line;
        Some(InlineCodeLink {
            text: text.to_owned(),
            href: files_href_at(&self.workspace_id, &rel_path, line),
            title: link_title(line),
            rel_path,
            line,
        })
    }

    /// `MarkdownLink`'s plain span: the `title` of a link whose `href` names a
    /// file on this computer outside the workspace, which opens nothing (CC
    /// 2.1.296). `None` for any other.
    pub fn outside(&self, href: &str) -> Option<String> {
        let raw = js_trim(href);
        let inside = !self.is_nowhere()
            && link_href_workspace_target(raw, &self.cwd, self.agent_cwd.as_deref()).is_some();
        (!inside && is_local_file_ref(raw)).then(|| {
            format!(
                "{} \u{2014} outside this workspace, not linked",
                normalize_local_path(raw)
            )
        })
    }

    /// The `title` and the text of a link to `url` showing `children` when it
    /// is drawn as [`Self::outside`]'s plain span; `None` for a link gpui-base
    /// draws, one with no text or a picture in it among them.
    pub(crate) fn outside_link(
        &self,
        url: &str,
        children: &[mdast::Node],
    ) -> Option<(String, String)> {
        let title = self.outside(url)?;
        let text = link_text(children).filter(|t| !t.is_empty())?;
        Some((title, text))
    }

    /// Whether `href` is a link [`Self::link`] makes: the Files page of
    /// this workspace (`/<ws>/files?path=`). A screen reader's Click on the
    /// link node arrives as its URL.
    pub fn is_files_href(&self, href: &str) -> bool {
        if self.is_nowhere() {
            return false;
        }
        href.strip_prefix('/')
            .and_then(|h| h.strip_prefix(self.workspace_id.as_str()))
            .is_some_and(|h| h.starts_with("/files?path="))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(agent_cwd: Option<&str>) -> InlineLinkBase {
        InlineLinkBase {
            workspace_id: "ws1".into(),
            cwd: "/repo".into(),
            agent_cwd: agent_cwd.map(str::to_owned),
        }
    }

    #[test]
    fn the_specs_span_links_to_its_line() {
        let link = base(None).link("README.md:84").expect("a link");
        assert_eq!(link.href, "/ws1/files?path=README.md&line=84");
        assert_eq!(link.title, "Open in Files at line 84");
        assert_eq!((link.rel_path.as_str(), link.line), ("README.md", Some(84)));
        assert_eq!(link.text, "README.md:84");
        assert!(base(None).is_files_href(&link.href));
        assert!(!base(None).is_files_href("/ws2/files?path=README.md"));
        assert!(!base(None).is_files_href("README.md:84"));
    }

    #[test]
    fn a_span_that_is_not_a_project_file_stays_code() {
        for text in [
            "npm run build",
            "/elsewhere/a.ts",
            "Makefile",
            "~/a.md",
            "../a.ts",
        ] {
            assert_eq!(base(None).link(text), None, "{text}");
        }
        let link = base(Some("/repo/packages/web")).link("index.ts").unwrap();
        assert_eq!(link.href, "/ws1/files?path=packages%2Fweb%2Findex.ts");
        assert_eq!(link.title, "Open in Files");
    }
}
