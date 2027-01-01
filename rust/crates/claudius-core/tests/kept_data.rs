//! What is saved stays: an image whose upload was cut (GF190), and the
//! changes two processes make to one file at the same time (GF426).
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, OnceLock};

use claudius_core::accounts::{AccountsStore, NewAccount};
use claudius_core::scheduler_store::SchedulerStore;
use claudius_core::settings::{self, Scope};
use claudius_core::{asset_store, customizations, paths, workspaces};
use serde_json::{Value, json};

const CHILD_HOME: &str = "KEPT_DATA_HOME";
const CHILD_NAME: &str = "KEPT_DATA_NAME";
const CHANGES: usize = 60;

/// The home of this process: a parent's, or a temp one.
fn home() -> &'static PathBuf {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = match std::env::var_os(CHILD_HOME) {
            Some(home) => PathBuf::from(home),
            None => tempfile::tempdir().unwrap().keep(),
        };
        assert!(paths::set_home_override(home.clone()));
        paths::set_config_dir_override(home.join(".claude"));
        home
    })
}

fn jobs() -> SchedulerStore {
    SchedulerStore::new(
        home().join(".claude/claudius/schedule"),
        Arc::new(claudius_core::scheduler::SystemClock),
    )
}

fn accounts() -> AccountsStore {
    let home = home().to_str().unwrap();
    AccountsStore::new(format!("{home}/.claude/.claudius"), home)
}

/// One of the two processes of the test below; alone it does nothing.
#[test]
fn a_process_that_changes_every_store() {
    let Ok(me) = std::env::var(CHILD_NAME) else {
        return;
    };
    let project = home().join("project").to_str().unwrap().to_owned();
    for i in 0..CHANGES {
        let name = format!("{me}{i}");
        workspaces::create_raw(workspaces::CreateInput {
            name: name.clone(),
            root_path: format!("/w/{name}"),
            icon: None,
            defaults: None,
        })
        .unwrap();
        customizations::Store::from_env()
            .create_customization_record(&name)
            .unwrap();
        let account = NewAccount {
            label: Some(json!(name)),
            kind: Some(json!("api-key")),
            secret: Some(json!("not-a-secret")),
            ..Default::default()
        };
        assert!(accounts().add_account(&account).is_ok());
        jobs().save_job(json!({ "id": name })).unwrap();
        settings::with_settings_lock(Scope::Project, &project, || {
            let mut next = settings::read_settings(Scope::Project, &project).unwrap();
            next.insert(name.clone(), json!(true));
            settings::write_settings(Scope::Project, &project, &next).unwrap();
        });
    }
}

#[test]
fn two_processes_lose_no_change() {
    let home = home();
    std::fs::create_dir_all(home.join("project")).unwrap();
    let mut kids: Vec<_> = ["a", "b"]
        .iter()
        .map(|name| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "a_process_that_changes_every_store"])
                .env(CHILD_HOME, home)
                .env(CHILD_NAME, name)
                .spawn()
                .unwrap()
        })
        .collect();
    let ended: Vec<bool> = kids
        .iter_mut()
        .map(|k| k.wait().unwrap().success())
        .collect();
    assert_eq!(ended, [true, true]);
    let project = home.join("project");
    let own = settings::read_settings(Scope::Project, project.to_str().unwrap()).unwrap();
    let public = accounts().read_public().ok().unwrap();
    let kept = [
        workspaces::list_raw().unwrap().len(),
        customizations::list_customizations().unwrap().len(),
        public["profiles"].as_array().map_or(0, Vec::len),
        jobs().list_jobs().unwrap().len(),
        own.len(),
    ];
    assert_eq!(kept, [2 * CHANGES; 5]);
}

/// The first save ever, which makes the folder: a save that comes while it
/// runs waits for it.
#[test]
fn the_first_save_holds_its_folder_too() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("new/store");
    let held = claudius_core::store_lock::store(&root);
    let (began, free) = (
        std::sync::Barrier::new(2),
        std::sync::atomic::AtomicBool::new(false),
    );
    std::thread::scope(|s| {
        s.spawn(|| {
            began.wait();
            let _next = claudius_core::store_lock::store(&root);
            assert!(free.load(std::sync::atomic::Ordering::SeqCst));
            // The one before saved nothing and took its folder away.
            assert!(root.is_dir());
        });
        began.wait();
        std::thread::sleep(std::time::Duration::from_millis(200));
        free.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(held);
    });
    // Nothing was saved: nothing is left.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// A TS server takes no lock: what it wrote after we read is still there
/// after our save.
#[test]
fn a_change_made_between_our_read_and_our_save_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(claudius_core::scheduler::SystemClock);
    let store = SchedulerStore::new(dir.path().to_owned(), clock);
    store.save_job(json!({"id": "old", "n": 1})).unwrap();
    let file = store.root().join("jobs.json");
    let _held = claudius_core::store_lock::store(store.root());
    store.stored_jobs().unwrap();
    std::fs::write(&file, r#"{"jobs":[{"id":"old","n":2},{"id":"theirs"}]}"#).unwrap();
    let merged = claudius_core::store_lock::settle(
        &file,
        json!({"jobs": [{"id": "old", "n": 1}, {"id": "ours"}]}),
    );
    let ids: Vec<&Value> = merged["jobs"].as_array().unwrap().iter().collect();
    assert_eq!(
        ids,
        [
            &json!({"id": "old", "n": 2}),
            &json!({"id": "ours"}),
            &json!({"id": "theirs"})
        ]
    );
}

/// GF190: half an image left by a quit is made whole by the next upload.
#[test]
fn an_upload_that_was_cut_is_repaired() {
    home();
    let image = b"the whole image";
    let first = asset_store::write_if_absent("/w/p", image, "image/png").unwrap();
    assert!(first.created);
    std::fs::write(&first.path, &image[..4]).unwrap();
    let again = || asset_store::write_if_absent("/w/p", image, "image/png").unwrap();
    assert!(again().created);
    assert_eq!(std::fs::read(&first.path).unwrap(), image);
    assert!(!again().created);
    let folder = std::path::Path::new(&first.path).parent().unwrap();
    assert_eq!(
        std::fs::read_dir(folder).unwrap().count(),
        1,
        "a temp is left"
    );
}
