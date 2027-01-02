//! A panic leaves one line in the log (GF853). The hook is the process's, so
//! this binary has one test.

use claudius_app::crash_log;

#[test]
fn a_panic_is_written_without_what_it_was_about() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("native-app/panic.log");
    crash_log::install(path.clone(), None, "9.9.9");
    let secret = String::from("caf\u{e9} `my` private `prompt`");
    let text = secret.clone();
    let caught = std::thread::spawn(move || text[..4].len()).join();
    assert!(caught.is_err());

    let log = std::fs::read_to_string(&path).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.contains(" 9.9.9 "), "{log}");
    assert!(log.contains("crash_log.rs:"), "the source line: {log}");
    assert!(log.contains("byte index 4"), "{log}");
    assert!(
        !log.contains("private") && !log.contains("caf") && !log.contains("my"),
        "{log}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // A run that panics over and over stops writing.
    for _ in 0..crash_log::MAX_ENTRIES + 10 {
        let _ = std::panic::catch_unwind(|| panic!("again"));
    }
    let log = std::fs::read_to_string(&path).unwrap();
    assert_eq!(log.lines().count(), crash_log::MAX_ENTRIES);
}
