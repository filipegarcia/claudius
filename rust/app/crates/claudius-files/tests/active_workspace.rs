//! U21p6b11: the route's workspace moving under a mounted Files page
//! ([`FilesPage::set_workspace`]), as when the list drops it (another
//! client deleted it, so the page has none: "No active workspace.") or
//! knows it at last. React keeps the page (files/page.tsx:72-154), and its
//! `lastWsId` reset drops what was read from the workspace it leaves: the
//! roots, the trees, the open file, its draft, `busy`, and any rename,
//! delete or create still asking; an answer still out for that workspace
//! (`liveWsId`) changes nothing when it lands. The search and the open
//! groups stay; the deep link runs once, when a workspace is first known.
//! A new root (U21p6b10) and any other change to the workspace list
//! (U21p6b12) only read the roots again, and only the latest roots read
//! lands (U21p6b13).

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
        folder: false,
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
fn another_workspace_drops_the_open_file_and_reloads_the_trees() {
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
    page.ask_rename();
    assert!(page.dialog.is_some());

    let fx = page.set_workspace(ws("w2"));
    assert_eq!(page.workspace, ws("w2"));
    assert_eq!(page.roots, None, "`lastWsId` drops the roots");
    let new_tree = page.trees[0].id;
    assert_ne!(new_tree, tree, "the tree's key carries the id");
    assert!(
        matches!(&fx[..2], [
            Effect::Send(Call::Roots { ticket: 2 }, Request::Roots),
            Effect::Send(Call::TreeRoot { tree }, Request::List { root: None, .. }),
        ] if *tree == new_tree),
        "{fx:?}"
    );
    let sent = settle(&mut page, fx);
    assert!(
        !sent.iter().any(|r| matches!(r, Request::Read { .. })),
        "the deep link ran: {sent:?}"
    );
    assert_eq!(page.pathname, "/w1/files", "the route's");
    assert_eq!(page.open, None, "w1's file isn't w2's");
    assert_eq!(page.draft, "");
    assert!(!page.dirty);
    assert_eq!(page.busy, None);
    assert_eq!(page.dialog, None, "the rename asked about w1's file");
    assert_eq!(page.query, "rea");
    assert_eq!(page.open_groups.get("extra:0"), Some(&true));
    assert_eq!(page.roots, Some(primary("/Users/me/root")));

    // ── Save, Delete and Rename have no file to send
    assert!(page.save().is_empty());
    page.ask_delete();
    page.ask_rename();
    assert_eq!(page.dialog, None);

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
    let fx = page.edit("# edited\n");
    settle(&mut page, fx);

    // ── none again (the list dropped it): the file and its draft go, and
    // nothing is read or saved
    assert!(page.set_workspace(None).is_empty());
    assert!(page.trees.is_empty());
    assert_eq!(page.roots, None);
    assert_eq!(page.open, None);
    assert_eq!((page.draft.as_str(), page.dirty), ("", false));
    assert!(page.save().is_empty());
    assert!(page.list_changed().is_empty());

    // ── then another: the deep link ran, nothing opens again
    let fx = page.set_workspace(ws("w2"));
    assert_eq!(settle(&mut page, fx), [Request::Roots, list()]);
    assert_eq!(page.open, None);
}

/// U21p6b11: an answer still out for the workspace the page left lands
/// after the page moved, and changes nothing (`liveWsId`,
/// files/page.tsx:129-132): a save doesn't clear the new state's `dirty`
/// or refresh, a delete or rename doesn't touch it or write the URL or
/// `localStorage`, a pick doesn't open w1's file under w2, and a create
/// opens nothing.
#[test]
fn an_answer_for_the_workspace_the_page_left_changes_nothing() {
    use claudius_files::data::NewKind;

    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, Some("README.md".into()), None);
    settle(&mut page, fx);
    let fx = page.edit("# edited\n");
    settle(&mut page, fx);
    let [Effect::Send(save, Request::Save { .. })] = &page.save()[..] else {
        panic!("a save")
    };
    let save = save.clone();
    page.ask_delete();
    let [Effect::Send(delete, Request::Delete { .. })] = &page.confirm_dialog("")[..] else {
        panic!("a delete")
    };
    let delete = delete.clone();
    page.ask_rename();
    let [Effect::Send(rename, Request::Rename { .. })] = &page.confirm_dialog("NEW.md")[..] else {
        panic!("a rename")
    };
    let rename = rename.clone();
    page.ask_create(NewKind::File);
    let [Effect::Send(create, Request::Create { .. })] = &page.confirm_dialog("new.md")[..] else {
        panic!("a create")
    };
    let create = create.clone();
    let pick = Call::Pick {
        mount: 1,
        seq: 1,
        line: None,
        highlight: None,
        created: false,
    };
    assert!(page.busy.is_some());

    // ── the list drops w1
    page.set_workspace(None);
    assert_eq!((page.open.as_ref(), page.busy.as_ref()), (None, None));
    for call in [save, delete, rename, create] {
        assert_eq!(
            page.answered(call.clone(), Answer::Done(Ok(()))),
            [],
            "{call:?}"
        );
        assert_eq!(
            page.answered(call.clone(), Answer::Done(Err("HTTP 404".into()))),
            [],
            "{call:?}"
        );
    }
    assert_eq!(
        page.answered(pick, Answer::File(Ok(file("OTHER.md", "w1\n")))),
        []
    );
    assert_eq!(page.open, None);
    assert_eq!(page.error, None);
    assert_eq!(page.busy, None);
    assert!(page.trees.is_empty());
}

/// U21p6b10: the same workspace over a new root (another client moved its
/// `rootPath`). Only `active` changes (files/page.tsx:64-65): `lastWsId`
/// holds, so the roots stay shown until the new read lands (:100-131), and
/// the trees, whose keys and props don't change (:433, :499), keep their
/// rows and open folders without listing anything again
/// (FileTree.tsx:132-177). The open file, its draft and the deep link stay.
#[test]
fn a_new_root_keeps_the_trees_and_reads_the_roots_again() {
    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, Some("src/main.rs".into()), None);
    settle(&mut page, fx);
    let tree = page.trees[0].id;
    assert!(page.trees[0].is_open("src/"), "the deep link's walk");
    let fx = page.edit("fn main() {}\n");
    settle(&mut page, fx);
    page.set_query("lib");

    let moved = Some(("w1".to_owned(), "/Users/me/moved".to_owned()));
    let fx = page.set_workspace(moved.clone());
    assert_eq!(page.workspace, moved);
    assert_eq!(
        page.roots,
        Some(primary("/Users/me/root")),
        "kept until the read lands"
    );
    assert_eq!(
        fx,
        [Effect::Send(Call::Roots { ticket: 2 }, Request::Roots)],
        "the roots, nothing else"
    );
    assert_eq!(settle(&mut page, fx), [Request::Roots]);
    assert_eq!(page.trees.len(), 1);
    assert_eq!(page.trees[0].id, tree, "the tree's key didn't change");
    assert!(page.trees[0].is_open("src/"));
    assert_eq!(
        page.open.as_ref().map(|o| o.rel_path.as_str()),
        Some("src/main.rs")
    );
    assert_eq!(page.draft, "fn main() {}\n");
    assert!(page.dirty);
    assert_eq!(page.query, "lib");
    assert_eq!(page.pathname, "/w1/files");

    // ── a failed read falls back to the new root alone (:121-127)
    let fx = page.set_workspace(Some(("w1".into(), "/Users/me/again".into())));
    let [Effect::Send(call, Request::Roots)] = &fx[..] else {
        panic!("{fx:?}")
    };
    assert!(
        page.answered(call.clone(), Answer::Roots(Err("HTTP 500".into())))
            .is_empty()
    );
    assert_eq!(page.roots, Some(primary("/Users/me/again")));
    assert_eq!(page.trees[0].id, tree);
}

fn roots_with(abs: &str, extra: &str) -> Vec<WorkspaceRoot> {
    let mut roots = primary(abs);
    roots.push(WorkspaceRoot {
        id: "extra:0".into(),
        abs_path: extra.into(),
        source: "workspace".into(),
    });
    roots
}

/// The one `/roots` read among `fx`, its call to answer later.
fn roots_call(fx: &[Effect]) -> Call {
    let reads: Vec<&Call> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Send(call, Request::Roots) => Some(call),
            _ => None,
        })
        .collect();
    let [call] = reads[..] else {
        panic!("one roots read: {fx:?}")
    };
    call.clone()
}

/// U21p6b13: a superseded roots read is dropped, whenever it lands. The
/// TS's effect sets its run's `cancelled` once `wsId`, `active` or
/// `refreshKey` moves (files/page.tsx:113-131), so only the latest run's
/// read, or its soft fail, sets the roots: not the mount's once a new root
/// read again, not the previous root's, even answered before the newer
/// one, and not the previous id's.
#[test]
fn a_late_roots_read_doesnt_overwrite_a_newer_one() {
    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, None, None);
    let mount = roots_call(&fx);

    // ── the mount's read, overtaken by the new root's
    let moved = Some(("w1".to_owned(), "/Users/me/moved".to_owned()));
    let fx = page.set_workspace(moved);
    let at_moved = roots_call(&fx);
    page.answered(
        at_moved.clone(),
        Answer::Roots(Ok(roots_with("/Users/me/moved", "/Users/me/shared"))),
    );
    assert!(
        page.answered(mount.clone(), Answer::Roots(Ok(primary("/Users/me/w1"))))
            .is_empty()
    );
    assert_eq!(
        page.roots,
        Some(roots_with("/Users/me/moved", "/Users/me/shared")),
        "the mount's late answer is dropped"
    );
    // A late soft fail too (it falls back to the primary root, :121-127).
    assert!(
        page.answered(mount, Answer::Roots(Err("HTTP 500".into())))
            .is_empty()
    );
    assert_eq!(page.extra_roots().len(), 1);

    // ── the previous root's read, answered before the newer one
    let fx = page.set_workspace(Some(("w1".into(), "/Users/me/again".into())));
    let at_again = roots_call(&fx);
    assert!(
        page.answered(at_moved, Answer::Roots(Ok(primary("/Users/me/moved"))))
            .is_empty()
    );
    assert_eq!(
        page.roots,
        Some(roots_with("/Users/me/moved", "/Users/me/shared")),
        "shown until the latest read lands"
    );

    // ── the previous id's read, after the new id's
    let fx = page.set_workspace(ws("w2"));
    let at_w2 = roots_call(&fx);
    page.answered(at_w2, Answer::Roots(Ok(primary("/Users/me/w2"))));
    assert!(
        page.answered(
            at_again,
            Answer::Roots(Ok(roots_with("/Users/me/again", "/Users/me/shared")))
        )
        .is_empty()
    );
    assert_eq!(page.roots, Some(primary("/Users/me/w2")));
    assert!(page.extra_roots().is_empty());
}

/// A save's refresh read (`refreshKey`, :216) overtaken by a new root's is
/// dropped too (U21p6b13).
#[test]
fn a_save_s_refresh_read_overtaken_by_a_new_root_is_dropped() {
    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, Some("README.md".into()), None);
    settle(&mut page, fx);
    let fx = page.edit("# saved\n");
    settle(&mut page, fx);
    let fx = page.save();
    let [Effect::Send(save, Request::Save { .. })] = &fx[..] else {
        panic!("{fx:?}")
    };
    let refreshed = page.answered(save.clone(), Answer::Done(Ok(())));
    assert!(!page.dirty, "the save landed");
    let after_save = roots_call(&refreshed);

    let fx = page.set_workspace(Some(("w1".into(), "/Users/me/moved".into())));
    let at_moved = roots_call(&fx);
    page.answered(
        at_moved,
        Answer::Roots(Ok(roots_with("/Users/me/moved", "/Users/me/lib"))),
    );
    assert!(
        page.answered(after_save, Answer::Roots(Ok(primary("/Users/me/root"))))
            .is_empty()
    );
    assert_eq!(
        page.roots,
        Some(roots_with("/Users/me/moved", "/Users/me/lib"))
    );
}

/// A read the page left is dropped on the next mount (U21p6b13): leaving
/// the route unmounts the page, whose cleanup cancels its read
/// (files/page.tsx:128-130); its numbers run on into the next mount.
#[test]
fn a_read_from_before_the_unmount_is_dropped() {
    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, None, None);
    let left = roots_call(&fx);
    let tree = page.trees[0].id;
    page.unmount();
    assert_eq!(page.workspace, None);
    assert!(page.trees.is_empty());

    let fx = page.mount(ws("w2"), None, None, None);
    let at_w2 = roots_call(&fx);
    assert_ne!(at_w2, left);
    assert_ne!(page.trees[0].id, tree);
    assert!(
        page.answered(
            left,
            Answer::Roots(Ok(roots_with("/Users/me/w1", "/Users/me/shared")))
        )
        .is_empty()
    );
    assert_eq!(page.roots, None);
    page.answered(at_w2, Answer::Roots(Ok(primary("/Users/me/w2"))));
    assert_eq!(page.roots, Some(primary("/Users/me/w2")));
}

/// U21p6b12: the workspace list changed under the page while its
/// workspace's id and root stayed (another client edited this workspace's
/// `defaults.additionalDirectories`, or any entry). `useWorkspaces` swaps
/// its `items` for the answer's new entries (useWorkspaces.ts:104-109), so
/// `active` is a new object and the roots effect runs again
/// (files/page.tsx:110-131), and nothing else: the roots stay shown until
/// the read lands, the tree stays while the roots do, and the open file
/// and its draft stay, as on a new root (U21p6b10). New extra roots show
/// as groups (:397-473).
#[test]
fn a_list_change_reads_the_roots_again() {
    let mut page = FilesPage::new();
    let fx = page.mount(ws("w1"), None, Some("src/main.rs".into()), None);
    settle(&mut page, fx);
    let tree = page.trees[0].id;
    let fx = page.edit("fn main() {}\n");
    settle(&mut page, fx);

    // ── the same roots back: the tree stays, nothing else is read
    let fx = page.list_changed();
    assert_eq!(fx.len(), 1, "{fx:?}");
    assert_eq!(
        page.roots,
        Some(primary("/Users/me/root")),
        "kept meanwhile"
    );
    assert_eq!(settle(&mut page, fx), [Request::Roots]);
    assert_eq!(page.trees.len(), 1);
    assert_eq!(page.trees[0].id, tree);
    assert!(page.trees[0].is_open("src/"));

    // ── an extra root another client added: its group shows
    let fx = page.list_changed();
    let call = roots_call(&fx);
    let fx = page.answered(
        call,
        Answer::Roots(Ok(roots_with("/Users/me/root", "/Users/me/shared"))),
    );
    assert_eq!(page.extra_roots().len(), 1);
    assert!(page.group_open("primary"));
    assert!(!page.group_open("extra:0"));
    let sent = settle(&mut page, fx);
    assert!(
        sent.iter()
            .all(|r| matches!(r, Request::List { root: Some(r), .. } if r == "primary")),
        "the primary group's tree lists: {sent:?}"
    );
    assert_eq!(
        page.open.as_ref().map(|o| o.rel_path.as_str()),
        Some("src/main.rs")
    );
    assert_eq!(page.draft, "fn main() {}\n");
    assert!(page.dirty);
    assert_eq!(page.pathname, "/w1/files");

    // ── no workspace: nothing is read (:114)
    page.set_workspace(None);
    assert!(page.list_changed().is_empty());
}
