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
    pub source: PreviewSource,
    pub files: Option<FilesLink>,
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
}
