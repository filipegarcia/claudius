//! Folders that may not answer: a network share that hangs, a disk that is
//! still spinning up.

use std::path::Path;

/// Waits here while a test holds `path`, as a system call on a folder that
/// doesn't answer would. `CLAUDIUS_TEST_HANG` names a file that lists the
/// held folders, one a line; the file's removal lets every call go on. Each
/// call that has to wait adds its folder to `<that file>.asked`. Debug
/// builds only: a release build has no such switch.
#[doc(hidden)]
#[cfg(debug_assertions)]
pub fn test_hang(path: &Path) {
    if held(path).is_none() {
        return;
    }
    if let Some(file) = hang_file() {
        let mut log = file.clone().into_os_string();
        log.push(".asked");
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = std::io::Write::write_all(&mut log, format!("{}\n", path.display()).as_bytes());
        }
    }
    while held(path).is_some() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[doc(hidden)]
#[cfg(not(debug_assertions))]
#[inline(always)]
pub fn test_hang(_path: &Path) {}

#[cfg(debug_assertions)]
fn hang_file() -> Option<&'static std::path::PathBuf> {
    static FILE: std::sync::LazyLock<Option<std::path::PathBuf>> =
        std::sync::LazyLock::new(|| std::env::var_os("CLAUDIUS_TEST_HANG").map(Into::into));
    FILE.as_ref()
}

/// What the test's file says while it lists `path`.
#[cfg(debug_assertions)]
fn held(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(hang_file()?).ok()?;
    text.lines().any(|l| Path::new(l) == path).then_some(text)
}
