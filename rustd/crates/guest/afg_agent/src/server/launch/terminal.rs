//! The pseudo-terminal launcher: one terminal carrying input and merged output.
//!
//! The terminal is opened through `rustix::pty` and its process started on
//! the terminal's far end, so it takes the same placement hook a process on
//! pipes does. Its last act before exec is to lead a new session the terminal
//! controls, which also makes it its group's leader. The near end is read and
//! written without blocking, by the tasks a process on pipes is read and
//! written by.

use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::Arc;

use bytes::Bytes;
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::pty::OpenptFlags;
use rustix::termios::Winsize;
use tokio::net::unix::pipe;
use tokio::process::Child;
use tokio::sync::mpsc;
use tokio_util::task::AbortOnDropHandle;

use super::{
    OUTPUT_BACKLOG, Plan, ProcessPlacement, Spawned, ending_of, feed, leader, pump, tenant,
};
use af_guest_wire::Stream;
use af_guest_wire::error::Result;

/// The pseudo-terminal's geometry.
const TERMINAL_SIZE: Winsize = Winsize {
    ws_row: 40,
    ws_col: 160,
    ws_xpixel: 0,
    ws_ypixel: 0,
};
/// Both ends: read and written, never a controlling terminal of the
/// guest agent's, and closed across every exec.
#[cfg(target_os = "linux")]
const END_FLAGS: OpenptFlags = OpenptFlags::RDWR
    .union(OpenptFlags::NOCTTY)
    .union(OpenptFlags::CLOEXEC);
/// Both ends, where `openpt` takes no close-on-exec flag and it is set after.
#[cfg(not(target_os = "linux"))]
const END_FLAGS: OpenptFlags = OpenptFlags::RDWR.union(OpenptFlags::NOCTTY);

/// Starts `plan` on one pseudo-terminal carrying its input and merged output.
/// The process is the runtime's from its start: dropped before its end is
/// waited for, its leader is killed and reaped, as a pipe leader is.
pub(super) fn launch(
    plan: &Plan,
    placement: &Arc<dyn ProcessPlacement>,
    input: mpsc::Receiver<Bytes>,
) -> Result<Spawned> {
    let (near, far) = open_terminal()?;
    let mut child = start(plan, placement, far)?;
    let pid = leader(child.id())?;
    let reader = pipe::Receiver::from_owned_fd_unchecked(near.try_clone()?)?;
    let writer = pipe::Sender::from_owned_fd_unchecked(near)?;
    let (sender, output) = mpsc::channel(OUTPUT_BACKLOG);
    // Stopped with the process: a descendant that left the session can keep
    // the terminal open long after the leader has been reported ended.
    let tasks = vec![
        AbortOnDropHandle::new(tokio::spawn(pump(reader, Stream::Terminal, sender))),
        AbortOnDropHandle::new(tokio::spawn(feed(writer, input))),
    ];
    let exit = Box::pin(async move { ending_of(child.wait().await) });
    Ok(Spawned {
        pid,
        exit,
        output,
        tasks,
    })
}

/// A new terminal: the near end the guest agent reads and writes, and the far
/// end a process runs on. Only the near end never blocks: the far end is an
/// open of its own, so a process reads and writes it as it would any terminal.
fn open_terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    let near = rustix::pty::openpt(END_FLAGS)?;
    rustix::pty::grantpt(&near)?;
    rustix::pty::unlockpt(&near)?;
    let far = far_end(&near)?;
    rustix::termios::tcsetwinsize(&far, TERMINAL_SIZE)?;
    fcntl_setfl(&near, fcntl_getfl(&near)? | OFlags::NONBLOCK)?;
    Ok((near, far))
}

/// The far end of the terminal whose near end is `near`, opened through the
/// near end itself, so no path under `/dev/pts` is looked up.
#[cfg(target_os = "linux")]
fn far_end(near: &OwnedFd) -> io::Result<OwnedFd> {
    Ok(rustix::pty::ioctl_tiocgptpeer(near, END_FLAGS)?)
}

/// The far end of the terminal whose near end is `near`, opened by its name.
#[cfg(not(target_os = "linux"))]
fn far_end(near: &OwnedFd) -> io::Result<OwnedFd> {
    use rustix::fs::Mode;
    use rustix::io::FdFlags;

    rustix::io::fcntl_setfd(near, FdFlags::CLOEXEC)?;
    let name = rustix::pty::ptsname(near, Vec::new())?;
    let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
    Ok(rustix::fs::open(name.as_c_str(), flags, Mode::empty())?)
}

/// Starts `plan` on the terminal's far end `far`, placed by `placement`, as
/// the leader of a new session the terminal controls. Every copy of `far`
/// this process holds is closed on return, or reading the near end would
/// never see the process finish.
fn start(plan: &Plan, placement: &Arc<dyn ProcessPlacement>, far: OwnedFd) -> Result<Child> {
    let controlling = far.try_clone()?;
    let mut command = Command::new(&plan.program);
    command
        .args(&plan.arguments)
        .env_clear()
        .envs(&plan.env)
        .current_dir(&plan.cwd)
        .stdin(Stdio::from(far.try_clone()?))
        .stdout(Stdio::from(far.try_clone()?))
        .stderr(Stdio::from(far));
    tenant::place(&mut command, placement)?;
    let readied = plan.enter(&mut command)?;
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe calls are sound. `setsid` and the `TIOCSCTTY` ioctl
    // are single system calls, the second on a descriptor opened before the
    // fork, and nothing is allocated.
    unsafe { command.pre_exec(move || lead(&controlling)) };
    let mut command = tokio::process::Command::from(command);
    // A session dropped without stopping its processes still ends their
    // leaders; a stop reaches the rest of the group.
    let spawned = command.kill_on_drop(true).spawn();
    drop(readied);
    Ok(spawned?)
}

/// Makes the calling process lead a new session whose controlling terminal is
/// `terminal`.
fn lead(terminal: &OwnedFd) -> io::Result<()> {
    rustix::process::setsid()?;
    rustix::process::ioctl_tiocsctty(terminal)?;
    Ok(())
}

// The guest is a Linux microVM, and the session and terminal calls this proves
// are the Linux kernel's.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
    )]

    use super::{lead, open_terminal};
    use crate::forked::in_child;

    /// A process that leads a new session takes the terminal as its
    /// controlling one, and one that already leads a session cannot lead
    /// another.
    #[test]
    fn a_process_leads_a_session_its_terminal_controls_and_only_one() {
        let (_near, far) = open_terminal().unwrap();

        let led = in_child(|| lead(&far).is_ok());
        let twice = in_child(|| lead(&far).is_ok() && lead(&far).is_err());

        assert!(led);
        assert!(twice, "a session's leader cannot lead another");
    }
}
