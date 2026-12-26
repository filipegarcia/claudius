//! Reply image and HTML targets from Markdown.tsx's MarkdownFilePreview.
//! Resolve after the markdown URL transform, with the same row base as inline code.

use crate::cards::FilesLink;
use crate::inline_code::InlineLinkBase;
use crate::text::js_trim;
use crate::tool_text::{
    PreviewType, files_href, get_preview_type, looks_like_file_path, strip_line_suffix,
    to_workspace_relative_in,
};
use claudius_core::js_string::encode_uri_component;

#[derive(Debug, PartialEq, Eq)]
pub enum PreviewSource {
    Image(String),
    /// Remote HTML gets the "only available for local workspace files" message.
    Html(Option<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct MarkdownPreview {
    pub name: String,
    alt: Option<String>,
    open: bool,
    pub source: PreviewSource,
    pub files: Option<FilesLink>,
}

/// The two header buttons share a toggle. Opening Files and zooming
/// are independent host actions and leave the disclosure alone.
impl MarkdownPreview {
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn header(&self) -> PreviewHeader<'_> {
        PreviewHeader {
            expanded: self.open,
            name: &self.name,
            icon: match self.source {
                PreviewSource::Html(_) => "Globe",
                PreviewSource::Image(_) => "ImageIcon",
            },
            chevron: if self.open {
                "ChevronDown"
            } else {
                "ChevronRight"
            },
            title: if self.open {
                "Collapse preview"
            } else {
                "Expand preview"
            },
            button: if self.open { "Collapse" } else { "Preview" },
            open_file: self.files.as_ref().map(|link| ("Open file", link)),
        }
    }

    /// Only mount (and request) the image while expanded. Keep the same
    /// resolved URL for the lightbox, including the temp-root check.
    pub fn image(&self) -> Option<PreviewImage<'_>> {
        let PreviewSource::Image(src) = &self.source else {
            return None;
        };
        let alt = self.alt.as_deref().unwrap_or(&self.name);
        self.open.then_some(PreviewImage {
            src,
            alt,
            zoom_title: "Click to zoom",
            // <img alt={alt ?? fileName}> vs label={alt || fileName}.
            zoom_label: if alt.is_empty() { &self.name } else { alt },
        })
    }
}

pub struct PreviewHeader<'a> {
    pub expanded: bool,
    pub name: &'a str,
    pub icon: &'static str,
    pub chevron: &'static str,
    pub title: &'static str,
    pub button: &'static str,
    pub open_file: Option<(&'static str, &'a FilesLink)>,
}

pub struct PreviewImage<'a> {
    pub src: &'a str,
    pub alt: &'a str,
    pub zoom_title: &'static str,
    pub zoom_label: &'a str,
}

pub fn resolve_preview(
    src: &str,
    alt: Option<&str>,
    base: Option<&InlineLinkBase>,
) -> Option<MarkdownPreview> {
    let raw = js_trim(src);
    let path = strip_line_suffix(raw);
    if path.is_empty() {
        return None;
    }
    let kind = get_preview_type(&path);
    let is_path = looks_like_file_path(&path);
    let files = base.filter(|_| is_path && kind.is_some()).and_then(|base| {
        let rel_path = to_workspace_relative_in(&path, &base.cwd, base.agent_cwd.as_deref())?;
        Some(FilesLink {
            workspace_id: base.workspace_id.clone(),
            href: files_href(&base.workspace_id, &rel_path),
            rel_path,
        })
    });
    let source = match (kind, &files) {
        (Some(PreviewType::Html), link) => PreviewSource::Html(link.as_ref().map(|file| {
            format!(
                "/api/workspaces/{}/files/preview/{}",
                file.workspace_id, file.rel_path
            )
        })),
        (Some(PreviewType::Image), Some(file)) => PreviewSource::Image(format!(
            "/api/workspaces/{}/files?path={}&serve=1",
            file.workspace_id,
            encode_uri_component(&file.rel_path)?
        )),
        // The local-image route enforces the temp-root restriction.
        (Some(PreviewType::Image), None) if is_path && path.starts_with('/') => {
            PreviewSource::Image(format!(
                "/api/local-image?path={}",
                encode_uri_component(&path)?
            ))
        }
        _ => PreviewSource::Image(raw.to_owned()),
    };
    let name = files
        .as_ref()
        .map_or(path.as_str(), |f| &f.rel_path)
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .or(alt.filter(|s| !s.is_empty()))
        .unwrap_or(&path)
        .to_owned();
    Some(MarkdownPreview {
        name,
        alt: alt.map(str::to_owned),
        open: kind == Some(PreviewType::Image),
        source,
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(src: &str) -> MarkdownPreview {
        resolve_preview(
            src,
            None,
            Some(&InlineLinkBase {
                workspace_id: "ws".into(),
                cwd: "/repo".into(),
                agent_cwd: Some("/repo/docs".into()),
            }),
        )
        .unwrap()
    }

    #[test]
    fn row_folder_and_line_suffix_apply_before_routing() {
        let preview = resolve("  images/shot.PNG#L3 ");
        assert_eq!(preview.name, "shot.PNG");
        assert_eq!(
            preview.source,
            PreviewSource::Image(
                "/api/workspaces/ws/files?path=docs%2Fimages%2Fshot.PNG&serve=1".into()
            )
        );
        assert_eq!(
            preview.files.unwrap().href,
            "/ws/files?path=docs%2Fimages%2Fshot.PNG"
        );
        assert_eq!(
            resolve("/repo/demo.htm").source,
            PreviewSource::Html(Some("/api/workspaces/ws/files/preview/demo.htm".into()))
        );
    }

    #[test]
    fn absolute_images_outside_workspace_go_through_local_image() {
        for path in ["/tmp/shot.png:42", "/repo2/shot.png"] {
            let preview = resolve(path);
            assert_eq!(preview, resolve_preview(path, None, None).unwrap());
            assert!(preview.files.is_none());
            assert_eq!(
                preview.source,
                PreviewSource::Image(format!(
                    "/api/local-image?path=%2F{}%2Fshot.png",
                    path.split('/').nth(1).unwrap()
                ))
            );
        }
    }

    #[test]
    fn external_and_unknown_sources_have_no_files_action() {
        for src in [
            "https://example.org/a.png",
            "a.txt:4",
            "https://example.org/",
        ] {
            let preview = resolve(src);
            assert_eq!(preview.source, PreviewSource::Image(src.into()));
            assert!(preview.files.is_none());
        }
        assert_eq!(resolve("/tmp/page.html").source, PreviewSource::Html(None));
        assert!(resolve_preview("  ", None, None).is_none());
    }

    #[test]
    fn disclosure_controls_share_state_and_keep_the_files_link() {
        let mut card = resolve("images/shot.PNG#L3");
        let header = card.header();
        assert_eq!(header.icon, "ImageIcon");
        assert_eq!(header.chevron, "ChevronDown");
        assert_eq!(header.title, "Collapse preview");
        assert_eq!(header.button, "Collapse");
        let image = card.image().unwrap();
        assert_eq!(image.alt, "shot.PNG");
        let src = image.src.to_owned();
        card.toggle();
        assert!(card.image().is_none());
        let header = card.header();
        assert_eq!(header.chevron, "ChevronRight");
        assert_eq!(header.title, "Expand preview");
        assert_eq!(header.button, "Preview");
        let (label, link) = header.open_file.unwrap();
        assert_eq!(label, "Open file");
        assert_eq!(link.rel_path, "docs/images/shot.PNG");
        card.toggle();
        assert_eq!(card.image().unwrap().src, src);
    }

    #[test]
    fn zoom_keeps_the_temp_route_and_falls_back_on_empty_alt() {
        for (alt, label) in [("", "shot.png"), ("Screenshot", "Screenshot")] {
            let card = resolve_preview("/tmp/shot.png", Some(alt), None).unwrap();
            assert!(card.header().open_file.is_none());
            let image = card.image().unwrap();
            assert_eq!(image.src, "/api/local-image?path=%2Ftmp%2Fshot.png");
            assert_eq!(image.alt, alt);
            assert_eq!(image.zoom_title, "Click to zoom");
            assert_eq!(image.zoom_label, label);
        }
    }

    #[test]
    fn only_known_image_extensions_start_expanded() {
        let mut unknown = resolve("https://example.org/render");
        assert!(unknown.image().is_none());
        unknown.toggle();
        assert_eq!(unknown.image().unwrap().src, "https://example.org/render");
        let mut html = resolve("index.html");
        assert_eq!(html.header().icon, "Globe");
        assert_eq!(html.header().button, "Preview");
        html.toggle();
        assert!(html.image().is_none());
    }
}
