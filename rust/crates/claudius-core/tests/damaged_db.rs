//! GF652: a damaged workspace database is moved aside, kept, and said.

use claudius_core::damaged_db::repair;
use claudius_core::db::{Mode, open_db};
use claudius_core::notifications_db::{ListOpts, list_notifications};
use claudius_core::{paths, workspaces};

#[test]
fn a_file_that_is_no_database_makes_way_for_a_new_one() {
    let root = tempfile::tempdir().unwrap();
    assert!(paths::set_home_override(root.path().to_owned()));
    let cwd = root.path().join("project").to_str().unwrap().to_owned();
    std::fs::create_dir(&cwd).unwrap();
    let input = workspaces::CreateInput {
        name: "P".into(),
        root_path: cwd.clone(),
        icon: None,
        defaults: None,
    };
    let made = workspaces::create_raw(input).unwrap();
    let id = made["id"].as_str().unwrap();
    let path = paths::db_path(&cwd);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let garbage = "no database, but long enough to be looked at as one\n".repeat(20);
    std::fs::write(&path, &garbage).unwrap();

    // Only when a chat opens.
    assert!(open_db(&cwd, Mode::ReadWrite).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), garbage);
    repair(&cwd);
    open_db(&cwd, Mode::ReadWrite).expect("a new database");
    let kept: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_str().unwrap().contains(".damaged-"))
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| t == garbage))
        .collect();
    assert_eq!(kept.len(), 1);
    let rows = list_notifications(&cwd, id, &ListOpts::default()).unwrap();
    assert_eq!(rows.len(), 1);
    let said = rows[0].body.as_str().unwrap();
    assert!(said.contains(kept[0].to_str().unwrap()), "{said}");

    // A good one stays.
    repair(&cwd);
    assert_eq!(
        list_notifications(&cwd, id, &ListOpts::default()).unwrap(),
        rows
    );
}
