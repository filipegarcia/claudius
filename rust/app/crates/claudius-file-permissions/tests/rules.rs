//! The priming's rules (`electron/ipc/permission-priming.ts`), the modal's
//! state (`FilePermissionsModal.tsx`) and the gate's rule
//! (`FilePermissionsGate.tsx`), over temp dirs only: no test touches the
//! real home's protected folders or the app's data dir.

use std::path::Path;
use std::sync::Arc;

use claudius_core::tcc_protected::CATEGORY_DIRS;
use claudius_file_permissions::fixture::{FixturePriming, demo_results};
use claudius_file_permissions::modal::{
    self, ALLOW, BRIDGE_NOTE, EMPTY_NOTE, INTRO_1, INTRO_2, ModalModel, Phase, SETTINGS_HINT, gate,
    row_detail, runs_text,
};
use claudius_file_permissions::priming::{
    DiskPriming, MARKER_FILE, PROTECTED_FOLDERS, Priming, ScanResult, Status, app_marker_dir,
    folder_path, has_completed, marker_json, marker_path, read_marker, run_scan, write_marker,
};
use futures::executor::block_on;
use serde_json::{Value, json};

fn ok(category: &str, home: &Path) -> ScanResult {
    ScanResult {
        category: category.into(),
        path: home.join(category).to_string_lossy().into_owned(),
        ok: true,
        error: None,
    }
}

fn failed(category: &str, home: &Path, code: &str) -> ScanResult {
    let path = home.join(category).to_string_lossy().into_owned();
    ScanResult {
        category: category.into(),
        error: Some(format!("{code}, scandir '{path}'")),
        path,
        ok: false,
    }
}

// ---- the folders ---------------------------------------------------------------

#[test]
fn the_folders_are_category_dirs_in_order() {
    let categories: Vec<&str> = PROTECTED_FOLDERS.iter().map(|(c, _)| *c).collect();
    assert_eq!(categories, CATEGORY_DIRS);
    let keys: Vec<&str> = PROTECTED_FOLDERS.iter().map(|(_, k)| *k).collect();
    assert_eq!(
        keys,
        [
            "desktop",
            "documents",
            "downloads",
            "videos",
            "music",
            "pictures"
        ]
    );
}

#[test]
fn the_paths() {
    let home = Path::new("/Users/me");
    assert_eq!(
        folder_path(home, "Movies"),
        Path::new("/Users/me/Movies"),
        "app.getPath(\"videos\") is ~/Movies"
    );
    assert_eq!(
        folder_path(Path::new("/Users/me/"), "Desktop"),
        Path::new("/Users/me/Desktop")
    );
    assert_eq!(MARKER_FILE, "file-permissions.json");
    assert_eq!(
        app_marker_dir(Path::new("/Users/me/.claude/.claudius")),
        Path::new("/Users/me/.claude/.claudius/native-app")
    );
    assert_eq!(
        marker_path(Path::new("/data")),
        Path::new("/data/file-permissions.json")
    );
}

// ---- the scan ------------------------------------------------------------------

#[test]
fn off_macos_the_scan_is_empty_and_reads_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    for c in CATEGORY_DIRS {
        std::fs::create_dir(tmp.path().join(c)).unwrap();
    }
    for platform in ["linux", "win32", "freebsd", ""] {
        assert_eq!(run_scan(tmp.path(), platform), Vec::new(), "{platform}");
    }
}

// Unix modes make a folder unlistable (U21c2w2c: off unix it isn't built).
#[cfg(unix)]
#[test]
fn the_scan_reads_each_folder_once_and_independently() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    std::fs::create_dir(home.join("Desktop")).unwrap();
    std::fs::write(home.join("Desktop/notes.txt"), "x").unwrap();
    std::fs::create_dir(home.join("Documents")).unwrap();
    // Downloads is missing; Movies is a file.
    std::fs::write(home.join("Movies"), "not a folder").unwrap();
    std::fs::create_dir(home.join("Music")).unwrap();
    std::fs::create_dir(home.join("Pictures")).unwrap();
    // Music can't be listed (as a refused TCC folder can't).
    set_mode(&home.join("Music"), 0o000);
    let listable = std::fs::read_dir(home.join("Music")).is_ok();
    let results = run_scan(home, "darwin");
    set_mode(&home.join("Music"), 0o755);
    let music = if listable {
        ok("Music", home) // running as root
    } else {
        failed("Music", home, "EACCES: permission denied")
    };
    assert_eq!(
        results,
        vec![
            ok("Desktop", home),
            ok("Documents", home),
            failed("Downloads", home, "ENOENT: no such file or directory"),
            failed("Movies", home, "ENOTDIR: not a directory"),
            music,
            ok("Pictures", home),
        ]
    );
    // The scan only reads.
    assert!(!home.join("Downloads").exists());
    assert_eq!(std::fs::read_dir(home.join("Desktop")).unwrap().count(), 1);
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
#[cfg_attr(windows, ignore = "macOS paths")]
fn a_result_serializes_as_the_ts_object() {
    let home = Path::new("/h");
    assert_eq!(
        serde_json::to_string(&ok("Desktop", home)).unwrap(),
        r#"{"category":"Desktop","path":"/h/Desktop","ok":true}"#
    );
    assert_eq!(
        serde_json::to_string(&failed("Movies", home, "EPERM: operation not permitted")).unwrap(),
        r#"{"category":"Movies","path":"/h/Movies","ok":false,"error":"EPERM: operation not permitted, scandir '/h/Movies'"}"#
    );
    assert_eq!(
        serde_json::to_string(&Status {
            completed: false,
            platform: "darwin".into()
        })
        .unwrap(),
        r#"{"completed":false,"platform":"darwin"}"#
    );
}

// ---- the marker ----------------------------------------------------------------

#[test]
#[cfg_attr(windows, ignore = "macOS paths")]
fn the_marker_is_json_stringify_with_two_spaces() {
    let home = Path::new("/h");
    let results = vec![
        ok("Desktop", home),
        failed("Movies", home, "EPERM: operation not permitted"),
    ];
    assert_eq!(
        marker_json(1_700_000_000_000, Some(&results)),
        "{\n  \"completed\": true,\n  \"ts\": 1700000000000,\n  \"lastResult\": [\n    {\n      \"category\": \"Desktop\",\n      \"path\": \"/h/Desktop\",\n      \"ok\": true\n    },\n    {\n      \"category\": \"Movies\",\n      \"path\": \"/h/Movies\",\n      \"ok\": false,\n      \"error\": \"EPERM: operation not permitted, scandir '/h/Movies'\"\n    }\n  ]\n}"
    );
    // `markSeen`: no `lastResult`.
    assert_eq!(
        marker_json(5, None),
        "{\n  \"completed\": true,\n  \"ts\": 5\n}"
    );
    // An empty scan (off macOS) is still written: `[]` is truthy.
    assert_eq!(
        marker_json(5, Some(&[])),
        "{\n  \"completed\": true,\n  \"ts\": 5,\n  \"lastResult\": []\n}"
    );
}

#[test]
fn completed_is_exactly_true_in_an_object() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    assert!(!has_completed(dir), "no file");
    assert_eq!(read_marker(dir), None);
    let cases: [(&str, bool); 12] = [
        (r#"{"completed":true}"#, true),
        (r#"{"completed":true,"ts":1,"lastResult":[]}"#, true),
        (r#"{"completed":false,"ts":1}"#, false),
        (r#"{"completed":"true"}"#, false),
        (r#"{"completed":1}"#, false),
        (r#"{"ts":1}"#, false),
        (r#"[true]"#, false),
        ("null", false),
        ("true", false),
        ("\"completed\"", false),
        ("{\"completed\":true", false),
        ("\u{feff}{\"completed\":true}", false),
    ];
    for (text, done) in cases {
        std::fs::write(marker_path(dir), text).unwrap();
        assert_eq!(has_completed(dir), done, "{text:?}");
    }
    // `typeof [] === "object"`: an array is read (and isn't done).
    std::fs::write(marker_path(dir), "[1]").unwrap();
    assert_eq!(read_marker(dir), Some(json!([1])));
    std::fs::write(marker_path(dir), "7").unwrap();
    assert_eq!(read_marker(dir), None);
    // A marker that is a folder can't be read.
    std::fs::remove_file(marker_path(dir)).unwrap();
    std::fs::create_dir(marker_path(dir)).unwrap();
    assert!(!has_completed(dir));
}

#[test]
fn writing_the_marker_makes_its_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("a/b/native-app");
    write_marker(&dir, 42, None).unwrap();
    assert_eq!(
        std::fs::read_to_string(marker_path(&dir)).unwrap(),
        marker_json(42, None)
    );
    assert!(has_completed(&dir));
    // It replaces what was there.
    let r = vec![ok("Desktop", Path::new("/h"))];
    write_marker(&dir, 43, Some(&r)).unwrap();
    assert_eq!(
        std::fs::read_to_string(marker_path(&dir)).unwrap(),
        marker_json(43, Some(&r))
    );
}

#[test]
#[cfg_attr(windows, ignore = "Windows answers EPERM, not EISDIR")]
fn a_failed_write_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("data");
    std::fs::write(&file, "a file").unwrap();
    let err = write_marker(&file, 1, None).unwrap_err();
    assert!(
        err.starts_with("EEXIST: file already exists, mkdir"),
        "{err}"
    );
    // A folder where the marker goes.
    let dir = tmp.path().join("d");
    std::fs::create_dir_all(marker_path(&dir)).unwrap();
    let err = write_marker(&dir, 1, None).unwrap_err();
    assert_eq!(
        err,
        format!(
            "EISDIR: illegal operation on a directory, open '{}'",
            marker_path(&dir).display()
        )
    );
}

// ---- DiskPriming: the IPC handlers ---------------------------------------------

fn macos_home(root: &Path) -> std::path::PathBuf {
    let home = root.join("home");
    for c in CATEGORY_DIRS {
        std::fs::create_dir_all(home.join(c)).unwrap();
    }
    home
}

#[test]
fn status_mark_seen_and_run_scan_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let home = macos_home(tmp.path());
    let data = tmp.path().join("data");
    let p = DiskPriming::new(&home, &data, "darwin");
    assert_eq!(p.platform(), "darwin");
    assert_eq!(p.home(), home);
    assert_eq!(p.marker_dir(), data);
    assert_eq!(
        block_on(p.status()),
        Status {
            completed: false,
            platform: "darwin".into()
        }
    );
    assert!(!data.exists(), "status only reads");

    let before = claudius_core::now_ms();
    assert!(block_on(p.mark_seen()));
    let after = claudius_core::now_ms();
    let marker: Value =
        serde_json::from_str(&std::fs::read_to_string(marker_path(&data)).unwrap()).unwrap();
    let keys: Vec<&String> = marker.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["completed", "ts"]);
    let ts = marker["ts"].as_i64().unwrap();
    assert!((before..=after).contains(&ts), "Date.now()");
    assert!(block_on(p.status()).completed);

    let results = block_on(p.run_scan());
    assert_eq!(
        results,
        CATEGORY_DIRS
            .iter()
            .map(|c| ok(c, &home))
            .collect::<Vec<_>>()
    );
    let marker: Value =
        serde_json::from_str(&std::fs::read_to_string(marker_path(&data)).unwrap()).unwrap();
    assert_eq!(marker["completed"], json!(true));
    assert_eq!(
        marker["lastResult"],
        serde_json::to_value(&results).unwrap()
    );
}

#[test]
fn off_macos_the_scan_still_writes_the_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let home = macos_home(tmp.path());
    let data = tmp.path().join("data");
    let p = DiskPriming::new(&home, &data, "linux");
    assert_eq!(block_on(p.run_scan()), Vec::new());
    let marker: Value =
        serde_json::from_str(&std::fs::read_to_string(marker_path(&data)).unwrap()).unwrap();
    assert_eq!(marker["lastResult"], json!([]));
    assert_eq!(
        block_on(p.status()),
        Status {
            completed: true,
            platform: "linux".into()
        }
    );
}

#[test]
fn a_failed_write_is_only_a_warning() {
    let tmp = tempfile::tempdir().unwrap();
    let home = macos_home(tmp.path());
    let data = tmp.path().join("data");
    std::fs::write(&data, "a file, not a folder").unwrap();
    let p = DiskPriming::new(&home, &data, "darwin");
    assert!(block_on(p.mark_seen()), "markSeen resolves true");
    assert_eq!(block_on(p.run_scan()).len(), 6);
    assert!(!block_on(p.status()).completed, "the modal shows again");
}

#[test]
fn this_platform_is_process_platform() {
    let p = DiskPriming::this_platform("/nowhere", "/nowhere");
    assert_eq!(p.platform(), claudius_core::tcc_protected::platform());
}

// ---- the gate ------------------------------------------------------------------

#[test]
fn the_gate_opens_once_on_macos() {
    let f = FixturePriming::first_run();
    let p: Arc<dyn Priming> = f.clone();
    assert!(block_on(gate(p.clone())), "first launch");
    assert_eq!(f.seen(), 1, "marked seen as it opens");
    assert_eq!(f.scans(), 0);
    assert!(!block_on(gate(p)), "never again");
    assert_eq!(f.seen(), 1);
}

#[test]
fn the_gate_stays_quiet_when_done_or_off_macos() {
    let done = FixturePriming::demo();
    assert!(!block_on(gate(done.clone())));
    assert_eq!(done.seen(), 0);
    let linux = FixturePriming::linux();
    assert!(!block_on(gate(linux.clone())));
    assert_eq!(linux.seen(), 0, "not marked off macOS");
    assert!(!linux.completed());
}

#[test]
fn the_gate_over_disk_writes_the_marker_before_opening() {
    let tmp = tempfile::tempdir().unwrap();
    let home = macos_home(tmp.path());
    let data = tmp.path().join("data");
    let p: Arc<dyn Priming> = Arc::new(DiskPriming::new(&home, &data, "darwin"));
    assert!(block_on(gate(p.clone())));
    assert!(has_completed(&data));
    assert_eq!(read_marker(&data).unwrap().get("lastResult"), None);
    assert!(!block_on(gate(p)));
    // Off macOS nothing is written.
    let data2 = tmp.path().join("data2");
    let p: Arc<dyn Priming> = Arc::new(DiskPriming::new(&home, &data2, "win32"));
    assert!(!block_on(gate(p)));
    assert!(!data2.exists());
}

// ---- the modal -----------------------------------------------------------------

#[test]
fn the_modal_scans_then_shows_done() {
    let mut m = ModalModel::new(true);
    assert_eq!(m.phase(), Phase::Intro);
    assert!(m.bridge());
    assert!(!m.allow_disabled() && !m.not_now_disabled() && !m.spinner());
    assert!(!m.shows_done() && !m.shows_hint() && !m.shows_bridge_note());
    assert_eq!(m.list(), None);

    assert!(m.allow(), "the scan is due");
    assert_eq!(m.phase(), Phase::Scanning);
    assert!(m.allow_disabled() && m.not_now_disabled() && m.spinner());
    assert!(!m.shows_done() && !m.shows_hint());
    assert_eq!(m.list(), None);
    assert!(!m.allow(), "disabled while scanning");

    let results = demo_results();
    m.scanned(results.clone());
    assert_eq!(m.phase(), Phase::Done);
    assert_eq!(m.list(), Some(&results[..]));
    assert!(m.shows_done() && m.shows_hint());
    assert!(!m.spinner() && !m.not_now_disabled());
    assert!(!m.allow(), "no Allow once done");
    assert_eq!(m.phase(), Phase::Done);
}

#[test]
fn without_the_bridge_allow_does_nothing() {
    let mut m = ModalModel::new(false);
    assert!(m.shows_bridge_note());
    assert!(m.allow_disabled());
    assert!(!m.not_now_disabled());
    assert!(!m.allow());
    assert_eq!(m.phase(), Phase::Intro);
}

#[test]
fn an_empty_scan_lists_nothing() {
    let mut m = ModalModel::new(true);
    m.allow();
    m.scanned(Vec::new());
    assert_eq!(m.list(), Some(&[][..]));
}

#[test]
#[cfg_attr(windows, ignore = "macOS paths")]
fn a_refused_folder_says_not_granted() {
    let home = Path::new("/h");
    assert_eq!(row_detail(&ok("Desktop", home)), None);
    assert_eq!(
        row_detail(&failed("Movies", home, "EPERM: operation not permitted")).as_deref(),
        Some("\u{2014} not granted (EPERM: operation not permitted, scandir '/h/Movies')")
    );
    let mut r = failed("Music", home, "x");
    r.error = Some(String::new());
    assert_eq!(
        row_detail(&r).as_deref(),
        Some("\u{2014} not granted"),
        "an empty error is falsy"
    );
    r.error = None;
    assert_eq!(row_detail(&r).as_deref(), Some("\u{2014} not granted"));
}

#[test]
fn the_copy_is_the_tsx_s_as_jsx_joins_it() {
    assert_eq!(modal::TITLE, "File access for Claude Code");
    assert_eq!(modal::SUBTITLE, "Permissions");
    assert_eq!(modal::WIDTH, 520.);
    assert_eq!(
        runs_text(&INTRO_1),
        "Claudius runs Claude Code, which reads and writes files in whatever project folder you open. On macOS, the system asks permission the first time anything touches your Desktop, Documents, Downloads, Pictures, Music, or Movies folders."
    );
    let strong: Vec<&str> = INTRO_1.iter().filter(|r| r.1).map(|r| r.0).collect();
    assert_eq!(
        strong,
        [
            "Claude Code",
            "Desktop, Documents, Downloads, Pictures, Music,",
            "Movies"
        ]
    );
    assert_eq!(
        runs_text(&INTRO_2),
        "Those prompts normally appear at random, mid-task. Click Allow & set up and Claudius will touch each folder once now, so you can answer all the macOS prompts up front instead of being surprised later. Your files stay on your machine."
    );
    assert_eq!(
        INTRO_2
            .iter()
            .filter(|r| r.1)
            .map(|r| r.0)
            .collect::<Vec<_>>(),
        [ALLOW]
    );
    assert_eq!(
        EMPTY_NOTE,
        "Nothing to set up \u{2014} this isn't macOS, so there are no Files & Folders prompts to front-load."
    );
    assert_eq!(
        SETTINGS_HINT,
        "You can change these anytime in System Settings \u{2192} Privacy & Security \u{2192} Files and Folders."
    );
    assert_eq!(
        BRIDGE_NOTE,
        "File-permission setup only applies to the Claudius desktop app."
    );
    assert_eq!(
        (modal::DONE, modal::NOT_NOW, ALLOW),
        ("Done", "Not now", "Allow & set up")
    );
}

// ---- the fixture ---------------------------------------------------------------

#[test]
fn the_fixture_answers_as_the_bridge() {
    let f = FixturePriming::first_run();
    assert_eq!(
        block_on(f.status()),
        Status {
            completed: false,
            platform: "darwin".into()
        }
    );
    assert_eq!(block_on(f.run_scan()), demo_results());
    assert_eq!(f.scans(), 1);
    assert!(f.completed());
    let linux = FixturePriming::linux();
    assert_eq!(block_on(linux.run_scan()), Vec::new());
    let demo = demo_results();
    assert_eq!(demo.len(), 6);
    assert_eq!(demo.iter().filter(|r| !r.ok).count(), 1);
    assert_eq!(demo[3].category, "Movies");
}
