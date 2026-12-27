//! Claudius CC 2.1.353: a link such as `http://localhost:3000` ends at its
//! port when Chinese, Japanese or Korean text follows it.
//!
//! CJK prose has no spaces between words, so in
//! `サーバーは http://localhost:3000で動いています` GFM's autolink literal
//! takes the rest of the sentence into the URL. The TS app ends such a link
//! at its port (`lib/shared/cjk-url-boundary.ts`'s `remarkCjkUrlBoundary`,
//! run after remark-gfm in `components/chat/Markdown.tsx`; and
//! `urlEndBeforeCjkAfterPort` in the community chat's `linkifyUrls`): a port
//! is digits only, so CJK text right after `host:port` isn't part of the
//! URL. CJK in a path (`https://example.com/页面`) is left alone.
//!
//! [`split_cjk_port_autolinks`] runs on every parse (`format::markdown`),
//! after the math flattening, as the TS plugin runs after remark-gfm.

use std::sync::LazyLock;

use markdown::mdast::{Node, Text};
use markdown::unist::{Point, Position};
use regex::Regex;

/// `CJK_CHAR`: Han, kana, Hangul, CJK punctuation (U+3000–303F) and
/// full-width forms (U+FF00–FFEF).
static CJK_CHAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\x{3000}-\x{303f}\x{ff00}-\x{ffef}]",
    )
    .expect("a fixed pattern")
});

/// Whether `c` is one of `CJK_CHAR`'s characters.
pub fn is_cjk_url_stop(c: char) -> bool {
    let mut buf = [0; 4];
    CJK_CHAR.is_match(c.encode_utf8(&mut buf))
}

/// `urlEndBeforeCjkAfterPort(url)`: the length in bytes of the real URL when
/// `url` has CJK text glued to its port, else `None`. Only the authority
/// (between `://` and the first `/`, `?` or `#`) is examined: the first `:`
/// followed by ASCII digits and then a CJK character
/// (`/:\d+(?=CJK_CHAR)/u`).
pub fn url_end_before_cjk_after_port(url: &str) -> Option<usize> {
    let auth_start = url.find("://")? + 3;
    let auth_end = url[auth_start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| auth_start + i);
    let authority = &url[auth_start..auth_end];
    authority.match_indices(':').find_map(|(colon, _)| {
        let after = &authority[colon + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let next = after[digits..].chars().next()?;
        (digits > 0 && is_cjk_url_stop(next)).then_some(auth_start + colon + 1 + digits)
    })
}

/// `splitAutolink(node)`: an autolink literal (a link whose one text child
/// is its URL) cut at [`url_end_before_cjk_after_port`] into the link and a
/// text node with the rest. A `[label](url)` link is never touched: its
/// text isn't the URL. The two nodes keep their parts of the link's source
/// position (the TS drops the text's; this parser maps text to its source
/// by position).
fn split_autolink(node: &Node) -> Option<[Node; 2]> {
    let Node::Link(link) = node else {
        return None;
    };
    let [Node::Text(text)] = link.children.as_slice() else {
        return None;
    };
    if text.value != link.url {
        return None;
    }
    let end = url_end_before_cjk_after_port(&text.value).filter(|e| *e < text.value.len())?;
    let (head, rest) = text.value.split_at(end);
    let at = |p: &Point| Point {
        line: p.line,
        column: p.column + head.chars().count(),
        offset: p.offset + end,
    };
    let cut = |p: &Option<Position>| {
        p.as_ref().map(|p| {
            (
                Position {
                    start: p.start.clone(),
                    end: at(&p.start),
                },
                Position {
                    start: at(&p.start),
                    end: p.end.clone(),
                },
            )
        })
    };
    let (link_head, link_rest) = cut(&link.position).unzip();
    let (text_head, _) = cut(&text.position).unzip();
    let mut head_link = link.clone();
    head_link.url = head.to_owned();
    head_link.position = link_head;
    head_link.children = vec![Node::Text(Text {
        value: head.to_owned(),
        position: text_head,
    })];
    Some([
        Node::Link(head_link),
        Node::Text(Text {
            value: rest.to_owned(),
            position: link_rest,
        }),
    ])
}

/// `remarkCjkUrlBoundary`'s walk: every autolink literal under `node` that
/// has CJK text glued to its port ends at the port, the rest a text node
/// after it.
pub fn split_cjk_port_autolinks(node: &mut Node) {
    let Some(children) = node.children_mut() else {
        return;
    };
    let mut ix = 0;
    while ix < children.len() {
        if let Some(parts) = split_autolink(&children[ix]) {
            children.splice(ix..=ix, parts);
            ix += 2;
            continue;
        }
        split_cjk_port_autolinks(&mut children[ix]);
        ix += 1;
    }
}
