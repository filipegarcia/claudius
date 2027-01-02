//! Files the user asked for (an export, a patch, a settings backup), whole or
//! not there at all: the bytes go to a hidden file beside the final name,
//! which takes the name once it is complete. Something that stops the
//! write (a quit, a full disk) leaves no short file under the final name, and
//! the one it would have replaced as it was (GF186).

use std::io::{self, ErrorKind, Write as _};
use std::path::Path;

/// Writes `bytes` as `path`, replacing what has that name.
pub fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // As any new file's: the umask takes the rest.
    written(path, bytes, 0o666)?
        .persist(path)
        .map(drop)
        .map_err(|e| e.error)
}

/// Writes `bytes` as `path`, readable by its owner only. A file that has the
/// name stays: [`ErrorKind::AlreadyExists`].
pub fn save_new_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = match written(path, bytes, 0o600)?.persist_noclobber(path) {
        Ok(_) => return Ok(()),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => return Err(e.error),
        Err(e) => e.file,
    };
    // A disk without hard links.
    if path.symlink_metadata().is_ok() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    tmp.persist(path).map(drop).map_err(|e| e.error)
}

/// The complete file beside `path`; dropped, it is deleted.
fn written(path: &Path, bytes: &[u8], mode: u32) -> io::Result<tempfile::NamedTempFile> {
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let mut new = tempfile::Builder::new();
    new.prefix(".claudius-").suffix(".part");
    #[cfg(unix)]
    new.permissions(std::os::unix::fs::PermissionsExt::from_mode(mode));
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = new.tempfile_in(dir)?;
    file.write_all(bytes)?;
    Ok(file)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_is_replaced_whole_and_nothing_is_left_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.patch");
        save(&path, b"one").unwrap();
        save(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(names(dir.path()), ["a.patch"]);
    }

    /// The bytes are complete before the name exists.
    #[test]
    fn until_it_is_complete_the_file_has_another_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"old").unwrap();
        let part = written(&path, b"new", 0o666).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        drop(part);
        assert_eq!(names(dir.path()), ["a.txt"]);
    }

    #[test]
    fn a_new_file_replaces_none_and_is_its_owner_s() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.json");
        save_new_private(&path, b"{}").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let err = save_new_private(&path, b"[]").unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        assert_eq!(names(dir.path()), ["b.json"]);
    }

    #[test]
    fn a_folder_that_can_t_be_written_says_so() {
        let dir = tempfile::tempdir().unwrap();
        assert!(save(&dir.path().join("gone/a.txt"), b"x").is_err());
    }
}
