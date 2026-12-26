//! U21p6b7: `activeId` moving under a mounted Files page
//! ([`FilesPage::set_workspace`]), as when the list drops the route's
//! workspace (another client deleted it) and the store's other one is
//! active. React keeps the page (files/page.tsx:63-123): the roots are
//! dropped and read again, the trees remount under the new id, and the open
//! file, its draft, the search and the open groups stay; the deep link runs
//! once, when a workspace is first known.

use claudius_files::data::{FileContent, Listing, WorkspaceRoot};
use claudius_files::model::{Answer, Call, Effect, FilesPage, Request};

fn ws(id: &str) -> Option<(String, String)> {
    Some((id.into(), format!("/Users/me/{id}")))
}

fn file(rel: &str, content: &str) -> FileContent {
    FileContent {
        root: "primary".into(),
        rel_path: rel.into(),
        content: content.into(),
        size_bytes: Some(content.len() as f64),
        modified_ms: Some(1.),
        encoding: None,
        encoding_label: None,
        editable: None,
        read_only_reason: None,
        binary: false,
    }
}

fn primary(abs: &str) -> Vec<WorkspaceRoot> {
    vec![WorkspaceRoot {
        id: "primary".into(),
        abs_path: abs.into(),
        source: "primary".into(),
    }]
}

/// Answers every request in `fx` (the roots, the listings, the reads) and
/// the requests those answers make, as the view does from its data.
fn settle(page: &mut FilesPage, fx: Vec<Effect>) -> Vec<Request> {
    let mut sent = Vec::new();
    let mut queue = fx;
    while !queue.is_empty() {
        let mut next = Vec::new();
        for e in queue {
            let Effect::Send(call, req) = e else { continue };
            sent.push(req.clone());
            let answer = match &req {
                Request::Roots => Answer::Roots(Ok(primary("/Users/me/root"))),
                Request::List { .. } => Answer::Listing(Ok(Listing::default())),
                Request::Read { rel, .. } => Answer::File(Ok(file(rel, "# hello\n"))),
                Request::Save { .. } => Answer::Done(Ok(())),
                other => panic!("unexpected {other:?}"),
            };
            next.extend(page.answered(call, answer));
        }
        queue = next;
    }
    sent
}

fn list() -> Request {
    Request::List {
        root: None,
        path: String::new(),
    }
}

fn read(rel: &str) -> Request {
    Request::Read {
        root: "primary".into(),
        rel: rel.into(),
    }
}

#[test]
fn another_active_workspace_keeps_the_open_file_and_reloads_the_trees() {
    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, Some("README.md".into()), None);
    assert_eq!(
        settle(&mut page, fx),
        [Request::Roots, list(), read("README.md")]
    );
    let tree = page.trees[0].id;
    let fx = page.edit("# edited\n");
    settle(&mut page, fx);
    assert!(page.dirty);
    page.set_query("rea");
    page.open_groups.insert("extra:0".into(), true);

    let fx = page.set_workspace(ws("w2"));
    assert_eq!(page.workspace, ws("w2"));
    assert_eq!(page.roots, None, "`lastWsId` drops the roots");
    let new_tree = page.trees[0].id;
    assert_ne!(new_tree, tree, "the tree's key carries the id");
    assert!(
        matches!(&fx[..2], [
            Effect::Send(Call::Roots { mount: 1 }, Request::Roots),
            Effect::Send(Call::TreeRoot { tree }, Request::List { root: None, .. }),
        ] if *tree == new_tree),
        "{fx:?}"
    );
    let sent = settle(&mut page, fx);
    assert!(
        !sent.iter().any(|r| matches!(r, Request::Read { .. })),
        "{sent:?}"
    );
    assert_eq!(page.pathname, "/w1/files", "the route's");
    assert_eq!(
        page.open.as_ref().map(|o| o.rel_path.as_str()),
        Some("README.md")
    );
    assert_eq!(page.draft, "# edited\n");
    assert!(page.dirty);
    assert_eq!(page.query, "rea");
    assert_eq!(page.open_groups.get("extra:0"), Some(&true));
    assert_eq!(page.roots, Some(primary("/Users/me/root")));

    // ── Save writes the draft (to whichever workspace the view sends to)
    let fx = page.save();
    assert_eq!(
        fx,
        [Effect::Send(
            Call::Save { mount: 1 },
            Request::Save {
                root: "primary".into(),
                rel: "README.md".into(),
                text: "# edited\n".into(),
            }
        )]
    );

    // ── the same workspace again: nothing
    assert!(page.set_workspace(ws("w2")).is_empty());
}

#[test]
fn the_deep_link_runs_once_a_workspace_is_known() {
    let mut page = FilesPage::new();
    assert!(
        page.mount(None, None, Some("README.md".into()), None)
            .is_empty()
    );
    let fx = page.set_workspace(ws("w1"));
    assert_eq!(
        settle(&mut page, fx),
        [Request::Roots, list(), read("README.md")]
    );
    assert_eq!(
        page.open.as_ref().map(|o| o.rel_path.as_str()),
        Some("README.md")
    );

    // ── none again, then another: the deep link ran, the file stays
    assert!(page.set_workspace(None).is_empty());
    assert!(page.trees.is_empty());
    let fx = page.set_workspace(ws("w2"));
    assert_eq!(settle(&mut page, fx), [Request::Roots, list()]);
    assert_eq!(
        page.open.as_ref().map(|o| o.rel_path.as_str()),
        Some("README.md")
    );
}
