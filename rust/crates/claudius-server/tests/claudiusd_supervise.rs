//! `bin/claudiusd`'s supervisor stops what it started, whatever happens to
//! its output (GF857): closing the terminal of `make run`, or the reader of
//! `make run | tee log`, used to leave the server and Next running.
//!
//! A copy of the script in a temporary folder (it derives its state folder
//! from its own path) supervises two stand-ins that only sleep.
#![cfg(unix)]

mod common;

use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use common::{process_alive, read_pid, wait_until};

/// Two stand-ins and the script's own steps: far under the 10 s after which
/// it would send SIGKILL.
const LONG: Duration = Duration::from_secs(40);

/// What both stand-ins turn into.
const STAND_IN: &str = "sleep 317";

struct Rig {
    root: tempfile::TempDir,
    child: Child,
}

impl Rig {
    fn new(out: Stdio, err: Stdio, terminal: bool) -> Rig {
        let root = tempfile::tempdir().unwrap();
        let at = |p: &str| root.path().join(p);
        std::fs::create_dir_all(at("bin")).unwrap();
        std::fs::create_dir_all(at(".claudius/logs")).unwrap();
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../bin/claudiusd");
        std::fs::copy(script, at("bin/claudiusd")).unwrap();
        // Each says who it is and sleeps, whatever its arguments.
        let stand_in = |name: &str| {
            let (path, pid) = (at(name), at(&format!("{name}.pid")));
            let text = format!(
                "#!/bin/sh\necho $$ > '{}'\nexec {STAND_IN}\n",
                pid.display()
            );
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let mut cmd = Command::new("bash");
        cmd.arg(at("bin/claudiusd"))
            .args(["_supervise", "run", "rust", "127.0.0.1", "1", "2"])
            .arg(stand_in("front"))
            .arg("off")
            .env("CLAUDIUS_NEXT_CMD", stand_in("next"))
            .env("HOME", root.path())
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        // SAFETY: only system calls, in the child before exec.
        unsafe {
            cmd.pre_exec(move || {
                // A session of its own: no signal of its terminal reaches us.
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if terminal && libc::ioctl(1, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // A shell can't trap what it was started ignoring, as a
                // test run in the background is.
                for sig in [libc::SIGINT, libc::SIGHUP] {
                    libc::signal(sig, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        let child = cmd.spawn().unwrap();
        let rig = Rig { root, child };
        wait_until("both stand-ins", LONG, || {
            rig.pid("front").is_some()
                && rig.pid("next").is_some()
                && rig.file("claudiusd.state").exists()
        });
        rig
    }

    fn pid(&self, name: &str) -> Option<u32> {
        read_pid(&self.root.path().join(format!("{name}.pid")))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.path().join(".claudius").join(name)
    }

    fn signal(&self, sig: libc::c_int) {
        // SAFETY: our own child, not waited for yet.
        assert_eq!(unsafe { libc::kill(self.child.id() as i32, sig) }, 0);
    }

    fn exit(&mut self) -> ExitStatus {
        let mut status = None;
        wait_until("the supervisor's exit", LONG, || {
            status = self.child.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap()
    }

    /// Both stand-ins are gone, and so is the state; the reason is there.
    fn assert_stopped(&mut self, why: &str) {
        let status = self.exit();
        for name in ["front", "next"] {
            let pid = self.pid(name).unwrap();
            assert!(!process_alive(pid), "{name} ({pid}) still runs");
        }
        assert!(!self.file("claudiusd.state").exists(), "state left");
        let last = std::fs::read_to_string(self.file("claudiusd.last")).unwrap_or_default();
        assert_eq!(last.lines().count(), 1, "{last:?}");
        assert!(
            last.contains(&format!("stop requested ({why})")),
            "{last:?}"
        );
        assert!(status.success(), "{status}");
    }
}

/// Whatever a failed test leaves: only pids this rig started.
impl Drop for Rig {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            // Not waited for: on macOS its exit waits for a reader of the
            // terminal the test still holds.
            let _ = self.child.kill();
        }
        for pid in ["front", "next"].iter().filter_map(|n| self.pid(n)) {
            let ps = Command::new("ps")
                .args(["-o", "command=", "-p", &pid.to_string()])
                .output();
            // Still the stand-in, not another process with its old pid.
            if ps.is_ok_and(|o| o.stdout.starts_with(STAND_IN.as_bytes())) {
                // SAFETY: a plain system call.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
        }
    }
}

fn cloexec(fd: &OwnedFd) {
    // SAFETY: `fd` is open.
    unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
}

#[test]
fn closing_the_terminal_stops_the_server_and_next() {
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: fills the two descriptors; no name, settings or size.
    let made = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: both were just opened, and nothing else owns them.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    // The script must not hold the end whose closing is the terminal's.
    cloexec(&master);
    cloexec(&slave);
    let err = slave.try_clone().unwrap();
    let mut rig = Rig::new(slave.into(), err.into(), true);
    drop(master);
    rig.assert_stopped("SIGHUP");
}

#[test]
fn a_closed_output_pipe_does_not_keep_them_running() {
    let (read, write) = UnixStream::pair().unwrap();
    let (out, err) = (write.try_clone().unwrap(), write);
    let mut rig = Rig::new(OwnedFd::from(out).into(), OwnedFd::from(err).into(), false);
    drop(read);
    rig.signal(libc::SIGTERM);
    rig.assert_stopped("SIGTERM");
}

/// With working output, as before.
#[test]
fn sigterm_and_ctrl_c_stop_both_and_say_so() {
    for (sig, why) in [(libc::SIGTERM, "SIGTERM"), (libc::SIGINT, "SIGINT")] {
        let log = tempfile::NamedTempFile::new().unwrap();
        let out = File::create(log.path()).unwrap();
        let err = out.try_clone().unwrap();
        let mut rig = Rig::new(out.into(), err.into(), false);
        rig.signal(sig);
        rig.assert_stopped(why);
        let log = std::fs::read_to_string(log.path()).unwrap();
        assert!(log.contains("— stopping"), "{log}");
        assert!(log.contains("] stopped"), "{log}");
    }
}
