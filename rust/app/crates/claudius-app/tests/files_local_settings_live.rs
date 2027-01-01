//! `cc-parity-2.1.350-files-local-settings-root` (CC 2.1.349/350, U12k): a
//! folder listed only in the workspace's `.claude/settings.local.json`
//! (`permissions.additionalDirectories`) is a Files root of its own, badged
//! "settings.local.json", that browses and opens its files. The spec's flow
//! over the engine in this process: claudius-files' `LiveFilesData` through
//! the workspace's page transport, as `files_live.rs` drives it. A temp HOME
//! and config dir and the fake CLI; the project and the extra folder are temp
//! folders, and nothing else is mocked.
//!
//! One test: the HOME override is per process.

// The fake CLI and its process control are Unix only.
#![cfg(unix)]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::collections::VecDeque;
use std::sync::Arc;

use claudius_files::FilesData;
use claudius_files::live::LiveFilesData;
use claudius_files::model::{Answer, Effect, FilesPage, Request, TreeRow};
use claudius_files::rules;
use futures::executor::block_on;
use serde_json::json;
use world::world;

/// Answers a request through the live data, as the screen does. Only the
/// roots, a listing and a read happen here.
fn answer(data: &dyn FilesData, ws: &str, req: Request) -> Answer {
    match req {
        Request::Roots => Answer::Roots(block_on(data.roots(ws))),
        Request::List { root, path } => {
            Answer::Listing(block_on(data.list(ws, root.as_deref(), &path)))
        }
        Request::Read { root, rel } => Answer::File(block_on(data.read(ws, &root, &rel))),
        other => panic!("the test doesn't send {other:?}"),
    }
}

/// Runs effects to quiescence; URL replaces are collected.
fn go(page: &mut FilesPage, data: &dyn FilesData, ws: &str, fx: Vec<Effect>) -> Vec<String> {
    let mut urls = Vec::new();
    let mut queue: VecDeque<Effect> = fx.into();
    while let Some(e) = queue.pop_front() {
        match e {
            Effect::Send(call, req) => {
                let a = answer(data, ws, req);
                queue.extend(page.answered(call, a));
            }
            Effect::Timer(t, _) => queue.extend(page.timer_fired(t)),
            Effect::ReplaceUrl(url) => urls.push(url),
            Effect::OpenUrl(_) | Effect::Store { .. } => {}
        }
    }
    urls
}

/// The rows of the tree mounted for `root`.
fn rows(page: &FilesPage, root: &str) -> Vec<String> {
    let tree = page
        .trees
        .iter()
        .find(|t| t.root.as_deref() == Some(root))
        .unwrap_or_else(|| panic!("no tree for {root}"));
    tree.rows()
        .into_iter()
        .filter_map(|r| match r {
            TreeRow::Entry { entry, .. } => Some(entry.rel_path.clone()),
            TreeRow::Empty { .. } => None,
        })
        .collect()
}

#[test]
fn cc_parity_2_1_350_a_folder_only_settings_local_json_lists_is_a_browsable_root() {
    let w = world(test_bins::fake_claude(), &["Local Roots"]);
    let ws = w.workspaces[0].id.clone();
    let project = std::path::PathBuf::from(&w.workspaces[0].root_path);
    // A fixed-name folder outside the project, as the spec's.
    let extra = w
        .root
        .path()
        .canonicalize()
        .unwrap()
        .join("extra-parent/team-shared-notes");
    std::fs::create_dir_all(&extra).unwrap();
    std::fs::write(project.join("README.md"), "# scratch project\n").unwrap();
    std::fs::write(
        extra.join("shared-notes.md"),
        "# notes kept outside the repo\n",
    )
    .unwrap();
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let local = project.join(".claude/settings.local.json");
    std::fs::write(
        &local,
        serde_json::to_string_pretty(&json!({
            "permissions": {"additionalDirectories": [extra.display().to_string()]}
        }))
        .unwrap(),
    )
    .unwrap();
    // No project settings.json: the local file alone names the folder.
    assert!(!project.join(".claude/settings.json").exists());

    let pages = w.data.clone();
    let data: Arc<dyn FilesData> = Arc::new(LiveFilesData::new(
        w.backend.handle(),
        Arc::new(move |id: &str| pages.page(id)),
    ));
    let data = data.as_ref();

    // `GET /api/workspaces/<id>/roots`: primary, then the local root.
    let roots = block_on(data.roots(&ws)).unwrap();
    let got: Vec<(&str, &str, &str)> = roots
        .iter()
        .map(|r| (r.id.as_str(), r.abs_path.as_str(), r.source.as_str()))
        .collect();
    let extra_path = extra.display().to_string();
    let id = claudius_core::workspace_roots::extra_id(&extra_path);
    let id = id.as_str();
    assert_eq!(
        got,
        vec![
            ("primary", w.workspaces[0].root_path.as_str(), "primary"),
            (id, extra_path.as_str(), "local-settings"),
        ]
    );

    // The page: one group per root; the local one is named for its folder
    // and badged "settings.local.json", collapsed until clicked.
    let mut page = FilesPage::new();
    let fx = page.mount(
        Some((ws.clone(), w.workspaces[0].root_path.clone())),
        None,
        None,
        None,
    );
    go(&mut page, data, &ws, fx);
    let extras = page.extra_roots();
    assert_eq!(extras.len(), 1);
    let r = extras[0];
    assert_eq!(r.id, id);
    assert_eq!(
        rules::root_label(&r.source, &r.abs_path),
        "team-shared-notes"
    );
    assert_eq!(rules::source_badge(&r.source), Some("settings.local.json"));
    assert_eq!(rules::source_badge("primary"), None);
    assert!(!page.group_open(id));
    assert!(page.trees.iter().all(|t| t.root.as_deref() != Some(id)));

    // Clicking the group lists the folder's file; picking it opens it.
    let fx = page.toggle_group(id);
    go(&mut page, data, &ws, fx);
    assert!(page.group_open(id));
    assert_eq!(rows(&page, id), vec!["shared-notes.md"]);
    let tree = page
        .trees
        .iter()
        .find(|t| t.root.as_deref() == Some(id))
        .unwrap()
        .id;
    let fx = page.click_row(tree, "shared-notes.md");
    let urls = go(&mut page, data, &ws, fx);
    assert_eq!(
        urls,
        vec![format!(
            "/{ws}/files?path=shared-notes.md&root={}",
            id.replace(':', "%3A")
        )]
    );
    let open = page.open.clone().expect("the file opened");
    assert_eq!(open.root, id);
    assert_eq!(open.rel_path, "shared-notes.md");
    assert_eq!(open.content, "# notes kept outside the repo\n");
    assert_eq!(page.error, None);

    // The route re-reads the file: with it gone, so is the root.
    std::fs::remove_file(&local).unwrap();
    let roots = block_on(data.roots(&ws)).unwrap();
    assert_eq!(
        roots.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["primary"]
    );

    // The temp world is all it touched.
    assert!(extra.starts_with(w.root.path().canonicalize().unwrap()));
    w.shutdown();
}
