//! `lib/server/write-file-replacing.ts` (CC 2.1.354, main's 1eff42cb,
//! 07694906 and 93474855): "Fixed saves over sshfs emptying or corrupting a
//! file when the server could not store the new content; the save now
//! fails and the old file is kept".
//!
//! `fs.writeFile(target, …)` truncates before it writes, so a write that
//! then fails (a full disk, a dropped mount, a network file system reporting
//! the server's ENOSPC late) leaves the file empty or cut off. [`write`]
//! writes a sibling temp file instead, `fsync`s and closes it, checks its
//! stored size, and only then renames it over the target. Any failure
//! before the rename removes the temp file and leaves the target as it was.
//!
//! Kept from the in-place write, step for step as the TS:
//! * the replaced file's permission bits go to the temp file (`open`'s mode,
//!   then an exact `fchmod`), and a read-only file is still refused
//!   (`access(W_OK)`, EACCES);
//! * a symlink is never replaced: the file it points at (`realpath`) is,
//!   beside itself; a dangling link is written through, creating its target;
//! * a file with more than one name (`nlink > 1`) is written in place;
//! * a folder that refuses the temp file (EACCES / EPERM / EROFS), or a
//!   rename refused by a lock (EACCES / EPERM / EBUSY), falls back to the
//!   in-place write with a `[save] <name>: …; wrote it in place, so a failed
//!   write could leave it partial` warning.
//!
//! Every caller names the folder its file belongs in (`within`); the
//! `node_path::resolve` + `starts_with("{base}/")` guard runs inline here,
//! right above the fs calls, and the temp path gets its own guard.
//!
//! `fsync` is libuv's: `fsync(2)`, but on macOS, where that leaves the data
//! in the drive's cache, `F_FULLFSYNC` first and its fallbacks (GF858). The
//! temp file is closed with `close(2)` so a failure a network file system
//! only reports there fails the save, as `FileHandle.close()` does.

use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::git::node_inspect_string;
use crate::node_fs::{self, FsError, NodeError, uv_exception};
use crate::node_path;

/// `tempSeq`: the module's temp-name counter.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `TEMP_REFUSED`: the folder won't take a sibling file, though the file may
/// be writable.
const TEMP_REFUSED: [&str; 3] = ["EACCES", "EPERM", "EROFS"];
/// `RENAME_REFUSED`: the rename was refused by a lock or permission, not by
/// the content.
const RENAME_REFUSED: [&str; 3] = ["EACCES", "EPERM", "EBUSY"];
/// `SYNC_UNSUPPORTED`: `fsync` isn't offered by this file system; the size
/// check still runs.
const SYNC_UNSUPPORTED: [&str; 4] = ["EINVAL", "ENOTSUP", "ENOSYS", "EOPNOTSUPP"];

/// `"path escapes its base directory"`: a target outside `within`.
pub const ESCAPES_BASE: &str = "path escapes its base directory";
/// `"temp path escapes the file's folder"`.
pub const TEMP_ESCAPES: &str = "temp path escapes the file's folder";

/// What a save rejects with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// An fs call's `SystemError` (`open`, `access`, `rename` name their
    /// paths; the temp file's `write` / `fsync` / `fstat` / `close` don't).
    Fs(NodeError),
    /// An error the helper (or Node's argument check) throws itself.
    Thrown {
        /// `err.name`: `Error`, `TypeError` or `ShortWriteError`.
        name: &'static str,
        /// `err.code`: `ESHORTWRITE` or `ERR_INVALID_ARG_VALUE`; none for
        /// the path guards.
        code: Option<&'static str>,
        message: String,
    },
}

impl SaveError {
    fn error(message: &str) -> SaveError {
        SaveError::Thrown {
            name: "Error",
            code: None,
            message: message.to_owned(),
        }
    }

    /// `ShortWriteError(path, wrote, expected)`.
    fn short_write(path: &str, wrote: u64, expected: usize) -> SaveError {
        SaveError::Thrown {
            name: "ShortWriteError",
            code: Some("ESHORTWRITE"),
            message: format!(
                "Couldn't save {}: the file system stored {wrote} of {expected} bytes. The old file was kept.",
                node_path::basename(path)
            ),
        }
    }

    /// `err.name`.
    pub fn name(&self) -> &'static str {
        match self {
            SaveError::Fs(_) => "Error",
            SaveError::Thrown { name, .. } => name,
        }
    }

    /// `err.code`.
    pub fn code(&self) -> Option<&str> {
        match self {
            SaveError::Fs(e) => Some(&e.code),
            SaveError::Thrown { code, .. } => *code,
        }
    }

    /// `err.path` (only an fs call that named one has it).
    pub fn path(&self) -> Option<&str> {
        match self {
            SaveError::Fs(e) => e.path.as_deref(),
            SaveError::Thrown { .. } => None,
        }
    }

    /// `err.message`.
    pub fn message(&self) -> &str {
        match self {
            SaveError::Fs(e) => &e.message,
            SaveError::Thrown { message, .. } => message,
        }
    }
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl From<NodeError> for SaveError {
    fn from(e: NodeError) -> SaveError {
        SaveError::Fs(e)
    }
}

impl From<SaveError> for FsError {
    fn from(e: SaveError) -> FsError {
        FsError {
            code: e.code().map(str::to_owned),
            message: e.message().to_owned(),
        }
    }
}

/// `writeFileReplacing(target, data, { within })`: replace `target`'s
/// content with `data`, keeping the old file when the new content can't be
/// fully stored. A `target` that resolves outside `within` is refused
/// before anything is touched.
pub fn write(target: &str, data: &[u8], within: &str) -> Result<(), SaveError> {
    let base = node_path::resolve(&[within]);
    let path = node_path::resolve(&[&base, target]);
    if !path.starts_with(&format!("{base}/")) {
        return Err(SaveError::error(ESCAPES_BASE));
    }

    // `fs.lstat(path).catch(() => null)`.
    let link = std::fs::symlink_metadata(&path).ok();
    let mut dest = path.clone();
    if link.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        match std::fs::canonicalize(&path) {
            Ok(real) => dest = real.to_string_lossy().into_owned(),
            // A dangling link: write through it, which creates its target.
            Err(_) => return write_in_place(&path, data),
        }
    }
    let existing = if dest == path {
        link
    } else {
        std::fs::metadata(&dest).ok()
    };
    if existing.as_ref().is_some_and(|m| nlink(m) > 1) {
        return write_in_place(&dest, data);
    }
    // A rename only needs the folder to be writable, so it would replace a
    // read-only file the in-place write refused. Keep refusing it.
    if existing.is_some() {
        access_writable(&dest)?;
    }

    let dir = node_path::dirname(&dest);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = node_path::resolve(&[
        &dir,
        &format!(
            ".{}.claudius-save-{}-{seq}",
            node_path::basename(&dest),
            std::process::id()
        ),
    ]);
    if !tmp.starts_with(&format!("{dir}/")) {
        return Err(SaveError::error(TEMP_ESCAPES));
    }

    let mode = existing.as_ref().map_or(0o666, mode_bits);
    let file = match open_exclusive(&tmp, mode) {
        Ok(f) => f,
        Err(SaveError::Fs(e)) if TEMP_REFUSED.contains(&e.code.as_str()) => {
            warn_in_place(
                &dest,
                &format!("its folder refused a temp file ({})", e.code),
            );
            return write_in_place(&dest, data);
        }
        Err(e) => return Err(e),
    };
    if let Err(e) = store(file, existing.is_some().then_some(mode), data, &dest) {
        // `fs.rm(tmp, { force: true }).catch(() => {})`
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    if let Err(e) = rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        if RENAME_REFUSED.contains(&e.code.as_str()) {
            warn_in_place(&dest, &format!("the rename was refused ({})", e.code));
            return write_in_place(&dest, data);
        }
        return Err(e.into());
    }
    Ok(())
}

/// `fs.writeFile(path, bytes)`: open `w` (create, truncate, mode 0o666
/// before the umask), then write.
fn write_in_place(path: &str, data: &[u8]) -> Result<(), SaveError> {
    Ok(node_fs::sys::write_file(Path::new(path), data)?)
}

/// `console.warn(...)` for a save that gave up the keep-the-old-file
/// guarantee.
fn warn_in_place(path: &str, why: &str) {
    tracing::warn!(
        "[save] {}: {why}; wrote it in place, so a failed write could leave it partial",
        node_path::basename(path)
    );
}

#[cfg(unix)]
fn nlink(m: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.nlink()
}

#[cfg(not(unix))]
fn nlink(_: &Metadata) -> u64 {
    1
}

/// `existing.mode & 0o777`.
#[cfg(unix)]
fn mode_bits(m: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode_bits(m: &Metadata) -> u32 {
    if m.permissions().readonly() {
        0o444
    } else {
        0o666
    }
}

/// `fs.access(dest, W_OK)`, rejecting as Node does (`EACCES: permission
/// denied, access '<dest>'`).
fn access_writable(dest: &str) -> Result<(), SaveError> {
    let fail =
        |e: io::Error| SaveError::Fs(uv_exception(&e, "access", Some(Path::new(dest)), None));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(Path::new(dest).as_os_str().as_bytes())
            .map_err(|_| fail(io::Error::from(io::ErrorKind::InvalidInput)))?;
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        if unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0 {
            Ok(())
        } else {
            Err(fail(io::Error::last_os_error()))
        }
    }
    #[cfg(not(unix))]
    {
        let md = std::fs::metadata(dest).map_err(fail)?;
        if md.permissions().readonly() {
            return Err(fail(io::Error::from(io::ErrorKind::PermissionDenied)));
        }
        Ok(())
    }
}

/// `fs.open(tmp, "wx", mode)`. A path holding a NUL fails Node's argument
/// check before any syscall.
fn open_exclusive(tmp: &str, mode: u32) -> Result<File, SaveError> {
    if tmp.contains('\0') {
        return Err(SaveError::Thrown {
            name: "TypeError",
            code: Some("ERR_INVALID_ARG_VALUE"),
            message: format!(
                "The argument 'path' must be a string, Uint8Array, or URL without null bytes. Received {}",
                node_inspect_string(tmp)
            ),
        });
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, mode);
    #[cfg(not(unix))]
    let _ = mode;
    o.open(tmp)
        .map_err(|e| uv_exception(&e, "open", Some(Path::new(tmp)), None).into())
}

/// The temp file's `try { chmod; writeFile; sync; stat } finally { close }`:
/// a failure on `close` wins over the body's outcome, as a `finally` that
/// throws does.
fn store(file: File, chmod: Option<u32>, data: &[u8], dest: &str) -> Result<(), SaveError> {
    let mut file = file;
    let body = (|| {
        if let Some(mode) = chmod {
            // `open`'s mode is masked by the umask; set the old file's bits exactly.
            set_mode(&file, mode)?;
        }
        write_all(&mut file, data)?;
        if let Err(e) = fsync(&file)
            && !SYNC_UNSUPPORTED.contains(&e.code.as_str())
        {
            return Err(SaveError::Fs(e));
        }
        let stored = stored_size(&file)?;
        if stored != data.len() as u64 {
            return Err(SaveError::short_write(dest, stored, data.len()));
        }
        Ok(())
    })();
    close(file)?;
    body
}

#[cfg(unix)]
fn set_mode(file: &File, mode: u32) -> Result<(), SaveError> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(mode))
        .map_err(|e| uv_exception(&e, "fchmod", None, None).into())
}

#[cfg(not(unix))]
fn set_mode(_: &File, _: u32) -> Result<(), SaveError> {
    Ok(())
}

fn write_all(file: &mut File, data: &[u8]) -> Result<(), SaveError> {
    #[cfg(test)]
    if let Some((code, partial)) = test_hooks::take_write_failure() {
        let _ = file.write_all(&partial);
        return Err(uv_exception(&test_hooks::os_error(code), "write", None, None).into());
    }
    file.write_all(data)
        .map_err(|e| uv_exception(&e, "write", None, None).into())
}

/// One way to ask for a file's data to be on the disk.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sync {
    /// Written out by the drive itself.
    #[cfg(target_vendor = "apple")]
    Full,
    /// In order with later writes, for a file system without the first.
    #[cfg(target_vendor = "apple")]
    Barrier,
    Plain,
}

/// `uv__fs_fsync`'s calls: each only if the one before it failed.
#[cfg(all(unix, target_vendor = "apple"))]
const SYNCS: &[Sync] = &[Sync::Full, Sync::Barrier, Sync::Plain];
#[cfg(all(unix, not(target_vendor = "apple")))]
const SYNCS: &[Sync] = &[Sync::Plain];

#[cfg(unix)]
fn sync_with(file: &File, how: Sync) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    #[cfg(test)]
    if let Some(code) = test_hooks::on_sync(how) {
        return Err(test_hooks::os_error(code));
    }
    let fd = file.as_raw_fd();
    // SAFETY: the descriptor is open for as long as `file` lives.
    let res = unsafe {
        match how {
            #[cfg(target_vendor = "apple")]
            Sync::Full => libc::fcntl(fd, libc::F_FULLFSYNC),
            #[cfg(target_vendor = "apple")]
            Sync::Barrier => libc::fcntl(fd, libc::F_BARRIERFSYNC),
            Sync::Plain => libc::fsync(fd),
        }
    };
    // `fcntl` may answer any value but -1.
    if res == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `handle.sync()`; the last call's error counts.
fn fsync(file: &File) -> Result<(), NodeError> {
    #[cfg(unix)]
    {
        let mut res = Ok(());
        for how in SYNCS {
            res = sync_with(file, *how);
            if res.is_ok() {
                break;
            }
        }
        res.map_err(|e| uv_exception(&e, "fsync", None, None))
    }
    #[cfg(not(unix))]
    {
        file.sync_all()
            .map_err(|e| uv_exception(&e, "fsync", None, None))
    }
}

/// `(await handle.stat()).size`.
fn stored_size(file: &File) -> Result<u64, SaveError> {
    let size = file
        .metadata()
        .map_err(|e| SaveError::Fs(uv_exception(&e, "fstat", None, None)))?
        .len();
    #[cfg(test)]
    if let Some(size) = test_hooks::take_size() {
        return Ok(size);
    }
    Ok(size)
}

/// `handle.close()`: `close(2)`, its failure reported.
fn close(file: File) -> Result<(), SaveError> {
    #[cfg(unix)]
    {
        use std::os::fd::IntoRawFd;
        let fd = file.into_raw_fd();
        // SAFETY: `fd` came out of `file`, which no longer owns it.
        if unsafe { libc::close(fd) } == 0 {
            Ok(())
        } else {
            Err(uv_exception(&io::Error::last_os_error(), "close", None, None).into())
        }
    }
    #[cfg(not(unix))]
    {
        drop(file);
        Ok(())
    }
}

/// `fs.rename(tmp, dest)`.
fn rename(tmp: &str, dest: &str) -> Result<(), NodeError> {
    #[cfg(test)]
    if let Some(code) = test_hooks::take_rename_failure() {
        return Err(uv_exception(
            &test_hooks::os_error(code),
            "rename",
            Some(Path::new(tmp)),
            Some(Path::new(dest)),
        ));
    }
    std::fs::rename(tmp, dest)
        .map_err(|e| uv_exception(&e, "rename", Some(Path::new(tmp)), Some(Path::new(dest))))
}

/// The TS test's `vi.spyOn` mocks, per thread: the next temp write fails
/// after writing part of it, the next stored-size check reads a short size,
/// the next rename is refused.
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::RefCell;

    #[derive(Default)]
    struct Hooks {
        write: Option<(&'static str, Vec<u8>)>,
        size: Option<u64>,
        rename: Option<&'static str>,
        #[cfg(unix)]
        syncs: Vec<super::Sync>,
        fail_syncs: Vec<&'static str>,
    }

    thread_local! {
        static HOOKS: RefCell<Hooks> = RefCell::default();
    }

    pub fn fail_next_write(code: &'static str, partial: &[u8]) {
        HOOKS.with(|h| h.borrow_mut().write = Some((code, partial.to_vec())));
    }

    pub fn short_next_size(size: u64) {
        HOOKS.with(|h| h.borrow_mut().size = Some(size));
    }

    pub fn refuse_next_rename(code: &'static str) {
        HOOKS.with(|h| h.borrow_mut().rename = Some(code));
    }

    /// The next syncs fail, one per code.
    #[cfg(unix)]
    pub fn fail_next_syncs(codes: &[&'static str]) {
        HOOKS.with(|h| h.borrow_mut().fail_syncs = codes.to_vec());
    }

    #[cfg(unix)]
    pub fn on_sync(how: super::Sync) -> Option<&'static str> {
        HOOKS.with(|h| {
            let mut h = h.borrow_mut();
            h.syncs.push(how);
            (!h.fail_syncs.is_empty()).then(|| h.fail_syncs.remove(0))
        })
    }

    /// The syncs asked for since the last call.
    #[cfg(unix)]
    pub fn take_syncs() -> Vec<super::Sync> {
        HOOKS.with(|h| std::mem::take(&mut h.borrow_mut().syncs))
    }

    pub fn take_write_failure() -> Option<(&'static str, Vec<u8>)> {
        HOOKS.with(|h| h.borrow_mut().write.take())
    }

    pub fn take_size() -> Option<u64> {
        HOOKS.with(|h| h.borrow_mut().size.take())
    }

    pub fn take_rename_failure() -> Option<&'static str> {
        HOOKS.with(|h| h.borrow_mut().rename.take())
    }

    pub fn os_error(code: &str) -> std::io::Error {
        std::io::Error::from_raw_os_error(match code {
            "ENOSPC" => libc::ENOSPC,
            "EBUSY" => libc::EBUSY,
            "EXDEV" => libc::EXDEV,
            "ENOTSUP" => libc::ENOTSUP,
            _ => libc::EIO,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::*;

    fn tmp_root() -> (tempfile::TempDir, String) {
        let t = tempfile::tempdir().unwrap();
        let dir = t
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        (t, dir)
    }

    /// Entries in `dir` other than `keep`: leftover temp files.
    fn strays(dir: &str, keep: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| !keep.contains(&n.as_str()))
            .collect();
        v.sort();
        v
    }

    fn read(p: &str) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn creates_a_new_file_and_replaces_an_existing_one_leaving_no_temp() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/notes.md");
        write(&p, b"first", &dir).unwrap();
        assert_eq!(read(&p), "first");
        let ino = std::fs::metadata(&p).unwrap().ino();
        write(&p, b"second", &dir).unwrap();
        assert_eq!(read(&p), "second");
        assert_ne!(std::fs::metadata(&p).unwrap().ino(), ino, "renamed over");
        assert!(strays(&dir, &["notes.md"]).is_empty());
    }

    #[test]
    fn a_write_that_fails_partway_keeps_the_old_file_and_removes_the_temp() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/CLAUDE.md");
        std::fs::write(&p, "the old, complete content\n").unwrap();
        test_hooks::fail_next_write("ENOSPC", b"the new con");
        let e = write(&p, b"the new content, which never fully lands\n", &dir).unwrap_err();
        assert_eq!(e.code(), Some("ENOSPC"));
        assert_eq!(e.message(), "ENOSPC: no space left on device, write");
        assert_eq!(e.path(), None);
        assert_eq!(read(&p), "the old, complete content\n");
        assert!(strays(&dir, &["CLAUDE.md"]).is_empty());
    }

    #[test]
    fn a_store_the_file_system_cut_short_fails_the_save() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/skill.md");
        std::fs::write(&p, "old").unwrap();
        test_hooks::short_next_size(2);
        let e = write(&p, b"brand new", &dir).unwrap_err();
        assert_eq!(e.name(), "ShortWriteError");
        assert_eq!(e.code(), Some("ESHORTWRITE"));
        assert_eq!(
            e.message(),
            "Couldn't save skill.md: the file system stored 2 of 9 bytes. The old file was kept."
        );
        assert_eq!(read(&p), "old");
        assert!(strays(&dir, &["skill.md"]).is_empty());
    }

    #[test]
    fn keeps_an_executable_script_executable() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/run.sh");
        std::fs::write(&p, "#!/bin/sh\necho old\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o750)).unwrap();
        write(&p, b"#!/bin/sh\necho new\n", &dir).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().mode() & 0o777, 0o750);
        assert!(read(&p).contains("echo new"));
    }

    #[test]
    fn a_symlinked_file_stays_a_link_and_its_target_is_replaced() {
        let (_t, dir) = tmp_root();
        let real = format!("{dir}/AGENTS.md");
        let link = format!("{dir}/CLAUDE.md");
        std::fs::write(&real, "old rules\n").unwrap();
        std::os::unix::fs::symlink("AGENTS.md", &link).unwrap();
        write(&link, b"new rules\n", &dir).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(read(&real), "new rules\n");
        assert!(strays(&dir, &["AGENTS.md", "CLAUDE.md"]).is_empty());
    }

    #[test]
    fn a_dangling_link_is_written_through_creating_its_target() {
        let (_t, dir) = tmp_root();
        let link = format!("{dir}/memo.md");
        std::os::unix::fs::symlink("target.md", &link).unwrap();
        write(&link, b"made\n", &dir).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(read(&format!("{dir}/target.md")), "made\n");
    }

    #[test]
    fn a_hard_linked_file_keeps_both_names_in_step() {
        let (_t, dir) = tmp_root();
        let a = format!("{dir}/a.md");
        let b = format!("{dir}/b.md");
        std::fs::write(&a, "old").unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        write(&a, b"new", &dir).unwrap();
        assert_eq!(read(&b), "new");
    }

    #[test]
    fn a_path_outside_within_is_refused_before_any_write() {
        let (_t, dir) = tmp_root();
        let base = format!("{dir}/ws");
        std::fs::create_dir(&base).unwrap();
        let e = write("../escape.md", b"x", &base).unwrap_err();
        assert_eq!(e.message(), "path escapes its base directory");
        assert_eq!((e.name(), e.code()), ("Error", None));
        assert_eq!(strays(&dir, &[]), ["ws"]);
        // The base itself is not inside it.
        assert_eq!(
            write(&base, b"x", &base).unwrap_err().message(),
            ESCAPES_BASE
        );
        write("notes/../ok.md", b"fine", &base).unwrap();
        assert_eq!(read(&format!("{base}/ok.md")), "fine");
    }

    #[test]
    fn a_rename_refused_by_a_lock_falls_back_to_the_in_place_write() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/locked-by-av.md");
        std::fs::write(&p, "old").unwrap();
        test_hooks::refuse_next_rename("EBUSY");
        write(&p, b"new", &dir).unwrap();
        assert_eq!(read(&p), "new");
        assert!(strays(&dir, &["locked-by-av.md"]).is_empty());
    }

    #[test]
    fn any_other_rename_failure_fails_the_save_and_keeps_the_old_file() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/x.md");
        std::fs::write(&p, "old").unwrap();
        test_hooks::refuse_next_rename("EXDEV");
        let e = write(&p, b"new", &dir).unwrap_err();
        let pid = std::process::id();
        assert!(
            e.message()
                .starts_with("EXDEV: cross-device link not permitted, rename '")
                && e.message()
                    .contains(&format!("/.x.md.claudius-save-{pid}-"))
                && e.message().ends_with(&format!("' -> '{p}'")),
            "{}",
            e.message()
        );
        assert_eq!(read(&p), "old");
        assert!(strays(&dir, &["x.md"]).is_empty());
    }

    #[test]
    fn overlapping_saves_leave_one_complete_version_and_no_temp_files() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/race.md");
        std::fs::write(&p, "seed").unwrap();
        let versions: Vec<String> = (0..8)
            .map(|i| format!("version {i} ").repeat(2000))
            .collect();
        std::thread::scope(|s| {
            for v in &versions {
                let (p, dir) = (&p, &dir);
                s.spawn(move || write(p, v.as_bytes(), dir).unwrap());
            }
        });
        assert!(versions.contains(&read(&p)));
        assert!(strays(&dir, &["race.md"]).is_empty());
    }

    /// GF858: each way to sync only after the one before it failed, and the
    /// save fails only when the last one does.
    #[test]
    fn a_save_syncs_as_libuv_does() {
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/x.md");
        #[cfg(target_vendor = "apple")]
        assert_eq!(SYNCS, [Sync::Full, Sync::Barrier, Sync::Plain]);
        let failures = vec!["ENOTSUP"; SYNCS.len()];
        for failed in 0..SYNCS.len() {
            test_hooks::take_syncs();
            test_hooks::fail_next_syncs(&failures[..failed]);
            write(&p, b"new", &dir).unwrap();
            assert_eq!(test_hooks::take_syncs(), SYNCS[..=failed]);
        }
        let failures = vec!["EIO"; SYNCS.len()];
        test_hooks::fail_next_syncs(&failures);
        let e = write(&p, b"newer", &dir).unwrap_err();
        assert_eq!(e.message(), "EIO: i/o error, fsync");
        assert_eq!(test_hooks::take_syncs(), SYNCS);
        assert_eq!(read(&p), "new");
    }

    fn is_root() -> bool {
        // SAFETY: no arguments, no side effects.
        unsafe { libc::geteuid() == 0 }
    }

    #[test]
    fn a_read_only_file_is_still_refused() {
        if is_root() {
            return;
        }
        let (_t, dir) = tmp_root();
        let p = format!("{dir}/locked.md");
        std::fs::write(&p, "keep me").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o444)).unwrap();
        let e = write(&p, b"overwrite", &dir).unwrap_err();
        assert_eq!(e.code(), Some("EACCES"));
        assert_eq!(
            e.message(),
            format!("EACCES: permission denied, access '{p}'")
        );
        assert_eq!(e.path(), Some(p.as_str()));
        assert_eq!(read(&p), "keep me");
    }

    #[test]
    fn a_folder_that_wont_take_a_temp_file_falls_back_to_the_in_place_write() {
        if is_root() {
            return;
        }
        let (_t, dir) = tmp_root();
        let sub = format!("{dir}/ro");
        std::fs::create_dir(&sub).unwrap();
        let p = format!("{sub}/MEMORY.md");
        std::fs::write(&p, "old index").unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = write(&p, b"new index", &dir);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.unwrap();
        assert_eq!(read(&p), "new index");
        assert_eq!(strays(&sub, &[]), ["MEMORY.md"]);
        // A new file there still fails, naming the file (the in-place open).
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
        let e = write(&format!("{sub}/new.md"), b"x", &dir).unwrap_err();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            e.message(),
            format!("EACCES: permission denied, open '{sub}/new.md'")
        );
    }

    #[test]
    fn a_nul_in_the_name_fails_nodes_argument_check_at_the_temp_open() {
        let (_t, dir) = tmp_root();
        let e = write(&format!("{dir}/a\0b.md"), b"x", &dir).unwrap_err();
        assert_eq!(
            (e.name(), e.code()),
            ("TypeError", Some("ERR_INVALID_ARG_VALUE"))
        );
        let pid = std::process::id();
        assert!(
            e.message().starts_with(&format!(
                "The argument 'path' must be a string, Uint8Array, or URL without null bytes. Received '{dir}/.a\\x00b.md.claudius-save-{pid}-"
            )),
            "{}",
            e.message()
        );
        assert!(strays(&dir, &[]).is_empty());
    }
}
