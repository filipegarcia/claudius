//! SIGINT and SIGTERM for the server's exit, on a thread of their own, so
//! they are seen while calls that never return hold the async workers
//! (GF936).
//!
//! Not on a second tokio runtime: tokio's runtimes share one pipe for all
//! signals, SIGCHLD too, and whichever reads it first wakes the listeners of
//! both. A child's exit could then be seen before its last output.

use tokio::sync::oneshot;

/// The first of the two to arrive, by name. Later ones do nothing.
#[cfg(unix)]
pub fn watch() -> std::io::Result<oneshot::Receiver<&'static str>> {
    use std::io::{ErrorKind, Read};
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicI32, Ordering};

    static SOCKET: AtomicI32 = AtomicI32::new(-1);

    /// Only a `write`, which a signal handler may call. It can't fail (both
    /// ends stay open and the thread below empties it), so `errno` stays as
    /// it was.
    extern "C" fn on_signal(sig: libc::c_int) {
        let byte = sig as u8;
        // SAFETY: one readable byte, to a socket that is never closed.
        unsafe { libc::write(SOCKET.load(Ordering::SeqCst), (&raw const byte).cast(), 1) };
    }

    let (mut reader, writer) = UnixStream::pair()?;
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            let mut tx = Some(tx);
            let mut sig = [0u8];
            loop {
                match reader.read(&mut sig) {
                    Ok(0) => return,
                    Ok(_) => {
                        let name = match i32::from(sig[0]) {
                            libc::SIGINT => "SIGINT",
                            _ => "SIGTERM",
                        };
                        if let Some(tx) = tx.take() {
                            let _ = tx.send(name);
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => return,
                }
            }
        })?;
    SOCKET.store(writer.into_raw_fd(), Ordering::SeqCst);
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: a zeroed `sigaction` with its handler, mask and flags set;
        // the handler is async-signal-safe.
        let set = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigfillset(&mut action.sa_mask);
            libc::sigaction(sig, &action, std::ptr::null_mut())
        };
        if set != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(rx)
}

/// Ctrl-C.
#[cfg(not(unix))]
pub fn watch() -> std::io::Result<oneshot::Receiver<&'static str>> {
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            if rt.block_on(tokio::signal::ctrl_c()).is_ok() {
                let _ = tx.send("Ctrl-C");
            }
        })?;
    Ok(rx)
}
