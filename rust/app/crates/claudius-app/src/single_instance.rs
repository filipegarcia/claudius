//! Single-instance lock and second-launch forwarding (U18b1).
//!
//! On Linux and Windows the OS delivers `claudius://` deep links by spawning a
//! new process with the URL in `argv`. Without a single-instance lock, a second
//! launch would start a second app (and a second embedded backend fighting over
//! SQLite). Electron avoids this with `app.requestSingleInstanceLock()` and the
//! `second-instance` event (`electron/main.ts`, `electron/ipc/deep-links.ts`).
//!
//! This module implements the native equivalent using only the standard library
//! plus `serde`/`serde_json`/`futures`/`uuid` (zero new crate dependencies):
//!
//! - **Linux (and Unix tests on macOS)**: a Unix domain socket
//!   (`UnixListener`/`UnixStream`). A primary binds the socket and spawns a
//!   lightweight accept thread; a second launch connects, sends any
//!   `claudius://` argv URLs as a JSON line, waits for an `"ok\n"` ack, and
//!   returns [`Acquire::Secondary`] so `main` can exit 0. Stale socket files
//!   left behind by a crashed process (`ConnectionRefused`) are removed and
//!   replaced cleanly. Dropping [`InstanceGuard`] wakes and joins the accept
//!   thread and removes the socket file.
//! - **Windows**: a loopback `TcpListener` on `127.0.0.1:0` paired with a
//!   per-instance random token written to a lock file. A second launch reads
//!   the port + token, forwards its URLs, and waits for `"ok\n"`; stale lock
//!   files are replaced cleanly.
//! - **macOS**: [`acquire_default`] is a no-op returning [`Acquire::Primary`]
//!   because macOS routes `claudius://` URLs directly to the running bundle via
//!   `application:openURLs:` (GPUI's `on_open_urls`). The Unix socket
//!   implementation remains compiled and unit-tested on macOS via
//!   [`acquire_unix_at`].

use std::ffi::OsStr;
use std::io;
#[cfg(any(unix, windows))]
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
#[cfg(any(unix, windows))]
use std::path::{Path, PathBuf};
#[cfg(any(unix, windows))]
use std::sync::Arc;
#[cfg(any(unix, windows))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(unix, windows))]
use std::thread::JoinHandle;
#[cfg(any(unix, windows))]
use std::time::Duration;

use futures::channel::mpsc::{self, UnboundedReceiver};
#[cfg(any(unix, windows))]
use serde::{Deserialize, Serialize};

/// Cap on a single forwarded payload so a misbehaving peer cannot exhaust
/// memory or stall the listener thread.
#[cfg(any(unix, windows))]
const MAX_PAYLOAD_BYTES: u64 = 64 * 1024;

/// I/O timeout for forwarding / accepting a single second-instance handoff.
#[cfg(any(unix, windows))]
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// Wire acknowledgement written by the primary once a message has been queued.
#[cfg(any(unix, windows))]
const ACK: &str = "ok";

/// Maximum bind/connect retry attempts when racing with another launch over a
/// stale socket or lock file.
#[cfg(any(unix, windows))]
const MAX_ACQUIRE_ATTEMPTS: usize = 3;

/// Message forwarded from a second launch to the primary instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondInstance {
    /// Any `claudius://` URLs extracted from the second launch's argv.
    /// Empty when the user launched the app again without a deep link
    /// (the primary should still activate / focus its window).
    pub urls: Vec<String>,
}

/// Outcome of attempting to acquire the single-instance lock.
pub enum Acquire {
    /// This process is the primary instance. Keep `guard` alive for the
    /// lifetime of the process and read forwarded events from `rx`.
    Primary {
        guard: InstanceGuard,
        rx: UnboundedReceiver<SecondInstance>,
    },
    /// Another instance is already running and received our forwarded payload.
    /// This process should exit cleanly with status 0.
    Secondary,
}

/// RAII guard for the primary instance's listener and socket/lock file.
///
/// Dropping the guard shuts down the accept thread and removes the socket or
/// lock file from disk.
pub struct InstanceGuard {
    inner: GuardInner,
}

enum GuardInner {
    #[cfg(target_os = "macos")]
    Noop,
    #[cfg(unix)]
    Unix {
        path: PathBuf,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    },
    #[cfg(windows)]
    Windows {
        lock_path: PathBuf,
        port: u16,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    },
}

impl InstanceGuard {
    #[cfg(target_os = "macos")]
    fn noop() -> Self {
        Self {
            inner: GuardInner::Noop,
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        match &mut self.inner {
            #[cfg(target_os = "macos")]
            GuardInner::Noop => {}
            #[cfg(unix)]
            GuardInner::Unix {
                path,
                shutdown,
                thread,
            } => {
                shutdown.store(true, Ordering::Release);
                // Wake the blocking `accept()` call so the thread exits promptly.
                let _ = std::os::unix::net::UnixStream::connect(&*path);
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                let _ = std::fs::remove_file(&*path);
            }
            #[cfg(windows)]
            GuardInner::Windows {
                lock_path,
                port,
                shutdown,
                thread,
            } => {
                shutdown.store(true, Ordering::Release);
                let _ = std::net::TcpStream::connect(("127.0.0.1", *port));
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                let _ = std::fs::remove_file(&*lock_path);
            }
        }
    }
}

/// Extracts `claudius://` URLs from a launch argv (ASCII case-insensitive
/// scheme check, ignoring flags, binary paths, other schemes, and non-UTF-8
/// arguments).
pub fn extract_urls<I, S>(args: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    const PREFIX: &str = "claudius://";
    args.into_iter()
        .filter_map(|a| a.as_ref().to_str().map(str::to_owned))
        .filter(|a| {
            a.get(..PREFIX.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(PREFIX))
        })
        .collect()
}

/// Acquires the platform's default single-instance lock using `args` (typically
/// `std::env::args_os()`).
///
/// - On macOS, returns a no-op [`Acquire::Primary`] immediately because the OS
///   routes `claudius://` URLs to the running bundle via `open-url`.
/// - On Linux / other Unix, uses [`default_socket_path`] with
///   [`acquire_unix_at`].
/// - On Windows, uses [`default_lock_path`] with [`acquire_tcp_at`].
pub fn acquire_default<I, S>(args: I, server: Option<&str>) -> io::Result<Acquire>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    #[cfg(target_os = "macos")]
    {
        let _ = (args, server);
        let (_tx, rx) = mpsc::unbounded();
        Ok(Acquire::Primary {
            guard: InstanceGuard::noop(),
            rx,
        })
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let urls = extract_urls(args);
        acquire_unix_at(&for_server(&default_socket_path(), server), urls)
    }

    #[cfg(windows)]
    {
        let urls = extract_urls(args);
        acquire_tcp_at(&for_server(&default_lock_path(), server), urls)
    }
}

/// The lock's path for the app on another computer's server: one app runs
/// for each (GF456).
pub fn for_server(path: &Path, server: Option<&str>) -> PathBuf {
    let (Some(server), Some(stem), Some(ext)) = (server, path.file_stem(), path.extension()) else {
        return path.to_owned();
    };
    path.with_file_name(format!(
        "{}-{}.{}",
        stem.to_string_lossy(),
        crate::remote::file_key(server),
        ext.to_string_lossy()
    ))
}

/// Default Unix domain socket path on Linux / Unix.
///
/// Prefers `$XDG_RUNTIME_DIR/claudius/single-instance.sock` when available
/// (short path, per-user `0700` tmpfs cleared on reboot), falling back to
/// `~/.claude/.claudius/native-app/single-instance.sock`.
#[cfg(unix)]
pub fn default_socket_path() -> PathBuf {
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return PathBuf::from(runtime_dir)
            .join("claudius")
            .join("single-instance.sock");
    }
    claudius_core::paths::claudius_root()
        .join("native-app")
        .join("single-instance.sock")
}

/// Default lock file path on Windows:
/// `~/.claude/.claudius/native-app/single-instance.lock`.
#[cfg(windows)]
pub fn default_lock_path() -> PathBuf {
    claudius_core::paths::claudius_root()
        .join("native-app")
        .join("single-instance.lock")
}

#[cfg(unix)]
#[derive(Serialize, Deserialize)]
struct UnixWireMessage {
    urls: Vec<String>,
}

/// Acquires the Unix domain socket single-instance lock at `socket_path`.
///
/// Exposed on all Unix platforms (including macOS) so the socket protocol,
/// stale-socket recovery, forwarding, and `Drop` cleanup are unit-tested
/// directly.
#[cfg(unix)]
pub fn acquire_unix_at(socket_path: &Path, urls: Vec<String>) -> io::Result<Acquire> {
    use std::os::unix::net::UnixListener;

    if let Some(parent) = socket_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    for attempt in 0..MAX_ACQUIRE_ATTEMPTS {
        match UnixListener::bind(socket_path) {
            Ok(listener) => {
                let (tx, rx) = mpsc::unbounded();
                let shutdown = Arc::new(AtomicBool::new(false));
                let thread_shutdown = Arc::clone(&shutdown);
                let thread = std::thread::Builder::new()
                    .name("claudius-single-instance".to_owned())
                    .spawn(move || run_unix_listener(listener, thread_shutdown, tx))?;
                return Ok(Acquire::Primary {
                    guard: InstanceGuard {
                        inner: GuardInner::Unix {
                            path: socket_path.to_path_buf(),
                            shutdown,
                            thread: Some(thread),
                        },
                    },
                    rx,
                });
            }
            Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
                match try_forward_unix(socket_path, &urls) {
                    Ok(()) => return Ok(Acquire::Secondary),
                    Err(ForwardError::Stale) => {
                        // No live process is listening on this socket file —
                        // remove the stale entry and retry binding.
                        let _ = std::fs::remove_file(socket_path);
                    }
                    Err(ForwardError::Io(io_err)) => {
                        if attempt + 1 == MAX_ACQUIRE_ATTEMPTS {
                            return Err(io_err);
                        }
                    }
                }
            }
            Err(err) => return Err(err),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!(
            "could not acquire or forward to single-instance socket at {}",
            socket_path.display()
        ),
    ))
}

#[cfg(unix)]
enum ForwardError {
    Stale,
    Io(io::Error),
}

#[cfg(unix)]
fn try_forward_unix(socket_path: &Path, urls: &[String]) -> Result<(), ForwardError> {
    use std::os::unix::net::UnixStream;

    let mut stream = match UnixStream::connect(socket_path) {
        Ok(s) => s,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            return Err(ForwardError::Stale);
        }
        Err(err) => return Err(ForwardError::Io(err)),
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let msg = UnixWireMessage {
        urls: urls.to_vec(),
    };
    let mut payload = serde_json::to_vec(&msg)
        .map_err(|e| ForwardError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
    payload.push(b'\n');
    stream.write_all(&payload).map_err(ForwardError::Io)?;
    stream.flush().map_err(ForwardError::Io)?;

    let mut ack = String::new();
    let mut reader = BufReader::new(stream.take(64));
    reader.read_line(&mut ack).map_err(ForwardError::Io)?;
    if ack.trim() == ACK {
        Ok(())
    } else {
        Err(ForwardError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "primary instance did not acknowledge forwarded message",
        )))
    }
}

#[cfg(unix)]
fn run_unix_listener(
    listener: std::os::unix::net::UnixListener,
    shutdown: Arc<AtomicBool>,
    tx: mpsc::UnboundedSender<SecondInstance>,
) {
    for incoming in listener.incoming() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut stream) = incoming else {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            continue;
        };
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

        let mut line = String::new();
        let read_ok = BufReader::new((&stream).take(MAX_PAYLOAD_BYTES))
            .read_line(&mut line)
            .is_ok();
        if !read_ok || line.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<UnixWireMessage>(line.trim()) else {
            continue;
        };
        if tx.unbounded_send(SecondInstance { urls: msg.urls }).is_ok() {
            let _ = stream.write_all(b"ok\n");
            let _ = stream.flush();
        }
    }
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsLockFile {
    port: u16,
    token: String,
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsWireMessage {
    token: String,
    urls: Vec<String>,
}

/// Acquires the Windows loopback-TCP + token single-instance lock at
/// `lock_path`.
#[cfg(windows)]
pub fn acquire_tcp_at(lock_path: &Path, urls: Vec<String>) -> io::Result<Acquire> {
    use std::fs::OpenOptions;
    use std::net::TcpListener;

    if let Some(parent) = lock_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    for attempt in 0..MAX_ACQUIRE_ATTEMPTS {
        if let Ok(raw) = std::fs::read_to_string(lock_path)
            && let Ok(lock) = serde_json::from_str::<WindowsLockFile>(&raw)
            && try_forward_tcp(lock.port, &lock.token, &urls).is_ok()
        {
            return Ok(Acquire::Secondary);
        }

        // Either no lock file exists or the previous owner is gone.
        let _ = std::fs::remove_file(lock_path);

        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = uuid::Uuid::new_v4().to_string();
        let lock_bytes = serde_json::to_vec(&WindowsLockFile {
            port,
            token: token.clone(),
        })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(lock_path)
        {
            Ok(mut file) => {
                file.write_all(&lock_bytes)?;
                file.flush()?;
                drop(file);

                let (tx, rx) = mpsc::unbounded();
                let shutdown = Arc::new(AtomicBool::new(false));
                let thread_shutdown = Arc::clone(&shutdown);
                let thread = std::thread::Builder::new()
                    .name("claudius-single-instance".to_owned())
                    .spawn(move || run_tcp_listener(listener, token, thread_shutdown, tx))?;
                return Ok(Acquire::Primary {
                    guard: InstanceGuard {
                        inner: GuardInner::Windows {
                            lock_path: lock_path.to_path_buf(),
                            port,
                            shutdown,
                            thread: Some(thread),
                        },
                    },
                    rx,
                });
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                // Lost a race to another starting instance; retry and forward.
                if attempt + 1 == MAX_ACQUIRE_ATTEMPTS {
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!(
            "could not acquire or forward to single-instance lock at {}",
            lock_path.display()
        ),
    ))
}

#[cfg(windows)]
fn try_forward_tcp(port: u16, token: &str, urls: &[String]) -> io::Result<()> {
    use std::net::{SocketAddr, TcpStream};

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, IO_TIMEOUT)?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let msg = WindowsWireMessage {
        token: token.to_owned(),
        urls: urls.to_vec(),
    };
    let mut payload =
        serde_json::to_vec(&msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    payload.push(b'\n');
    stream.write_all(&payload)?;
    stream.flush()?;

    let mut ack = String::new();
    let mut reader = BufReader::new(stream.take(64));
    reader.read_line(&mut ack)?;
    if ack.trim() == ACK {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "primary instance did not acknowledge forwarded message",
        ))
    }
}

#[cfg(windows)]
fn run_tcp_listener(
    listener: std::net::TcpListener,
    expected_token: String,
    shutdown: Arc<AtomicBool>,
    tx: mpsc::UnboundedSender<SecondInstance>,
) {
    for incoming in listener.incoming() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut stream) = incoming else {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            continue;
        };
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

        let mut line = String::new();
        let read_ok = BufReader::new((&stream).take(MAX_PAYLOAD_BYTES))
            .read_line(&mut line)
            .is_ok();
        if !read_ok || line.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<WindowsWireMessage>(line.trim()) else {
            continue;
        };
        if msg.token != expected_token {
            continue;
        }
        if tx.unbounded_send(SecondInstance { urls: msg.urls }).is_ok() {
            let _ = stream.write_all(b"ok\n");
            let _ = stream.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GF456: the app on another computer's server isn't this computer's.
    #[test]
    fn each_server_has_its_own_lock() {
        let path = Path::new("/run/user/1000/claudius/single-instance.sock");
        assert_eq!(for_server(path, None), path);
        let a = for_server(path, Some("http://a:3000"));
        assert_ne!(a, for_server(path, Some("http://b:3000")));
        assert_eq!(a.parent(), path.parent());
        assert_eq!(a.extension(), path.extension());
        assert!(a.as_os_str().len() < 100, "a socket's path is short");
    }

    #[test]
    fn extract_urls_picks_claudius_scheme_and_ignores_other_args() {
        let args = [
            "/usr/bin/claudius-app",
            "--flag",
            "https://example.com",
            "claudius://workspace/wks_0123456789ab?session=sess_1",
            "claudius:missing-slashes",
            "CLAUDIUS://session/sess_2",
            "plain-positional",
        ];
        assert_eq!(
            extract_urls(args),
            vec![
                "claudius://workspace/wks_0123456789ab?session=sess_1",
                "CLAUDIUS://session/sess_2",
            ]
        );
    }

    #[test]
    fn extract_urls_empty_when_no_claudius_url_present() {
        assert!(extract_urls(["claudius-app", "--version", "http://localhost:3000"]).is_empty());
        assert!(extract_urls(Vec::<&str>::new()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn extract_urls_skips_non_utf8_os_args() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;

        let args = vec![
            OsString::from("claudius-app"),
            OsString::from_vec(vec![0xff, 0xfe]),
            OsString::from("claudius://session/abc123"),
        ];
        assert_eq!(extract_urls(args), vec!["claudius://session/abc123"]);
    }

    #[cfg(unix)]
    #[test]
    fn primary_acquires_lock_and_receives_forwarded_url_and_focus_ping() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("single-instance.sock");

        let Acquire::Primary { guard, mut rx } = acquire_unix_at(&sock, vec![]).unwrap() else {
            panic!("first launch should be primary");
        };
        assert!(sock.exists(), "socket file should exist while primary runs");

        // Second launch with a deep-link URL.
        let deep_link = "claudius://workspace/wks_0123456789ab?session=s1".to_owned();
        let second = acquire_unix_at(&sock, vec![deep_link.clone()]).unwrap();
        assert!(
            matches!(second, Acquire::Secondary),
            "second launch should forward to primary"
        );

        let received = rx.try_recv().expect("expected forwarded URL");
        assert_eq!(
            received,
            SecondInstance {
                urls: vec![deep_link],
            }
        );

        // Third launch with no URL (bare focus / activate ping).
        let third = acquire_unix_at(&sock, vec![]).unwrap();
        assert!(matches!(third, Acquire::Secondary));

        let ping = rx.try_recv().expect("expected focus ping");
        assert_eq!(ping, SecondInstance { urls: vec![] });

        drop(guard);
        assert!(
            !sock.exists(),
            "socket file should be removed when guard drops"
        );
    }

    #[cfg(unix)]
    #[test]
    fn stale_socket_file_is_cleaned_up_and_replaced() {
        use std::os::unix::net::UnixListener;

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("stale.sock");

        // Bind and drop a listener without unlinking to simulate a crashed process.
        {
            let _dead_listener = UnixListener::bind(&sock).unwrap();
        }
        assert!(sock.exists(), "stale socket file should remain on disk");

        let Acquire::Primary { guard, mut rx } = acquire_unix_at(&sock, vec![]).unwrap() else {
            panic!("new launch should replace stale socket and become primary");
        };

        // Verify the new primary is live and accepts forwarded URLs.
        let url = "claudius://session/recovered_1".to_owned();
        assert!(matches!(
            acquire_unix_at(&sock, vec![url.clone()]).unwrap(),
            Acquire::Secondary
        ));
        let received = rx.try_recv().expect("expected forwarded URL");
        assert_eq!(received, SecondInstance { urls: vec![url] });

        drop(guard);
        assert!(!sock.exists());
    }

    #[cfg(unix)]
    #[test]
    fn drop_removes_socket_and_allows_new_primary() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("drop-test.sock");

        {
            let Acquire::Primary { guard, .. } = acquire_unix_at(&sock, vec![]).unwrap() else {
                panic!("first launch should be primary");
            };
            assert!(sock.exists());
            drop(guard);
        }
        assert!(!sock.exists());

        // A subsequent launch should acquire primary cleanly.
        let Acquire::Primary { guard, .. } = acquire_unix_at(&sock, vec![]).unwrap() else {
            panic!("launch after clean shutdown should be primary");
        };
        assert!(sock.exists());
        drop(guard);
        assert!(!sock.exists());
    }

    #[cfg(unix)]
    #[test]
    fn malformed_peer_payload_does_not_break_listener() {
        use std::os::unix::net::UnixStream;

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("malformed.sock");

        let Acquire::Primary { guard, mut rx } = acquire_unix_at(&sock, vec![]).unwrap() else {
            panic!("first launch should be primary");
        };

        // Send garbage from a rogue client.
        {
            let mut bad = UnixStream::connect(&sock).unwrap();
            let _ = bad.write_all(b"not-valid-json\n");
        }

        // Legitimate second launch still succeeds afterwards.
        let url = "claudius://session/after_bad".to_owned();
        assert!(matches!(
            acquire_unix_at(&sock, vec![url.clone()]).unwrap(),
            Acquire::Secondary
        ));
        let received = rx.try_recv().expect("expected forwarded URL");
        assert_eq!(received, SecondInstance { urls: vec![url] });

        drop(guard);
    }
}
