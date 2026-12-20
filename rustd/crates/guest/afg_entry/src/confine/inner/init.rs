//! An inner environment's init: PID 1 of a process namespace of its own, in
//! a mount namespace and an inter-process communication (IPC) namespace of
//! its own, reaping every orphan inside until it is killed.
//!
//! ```text
//!   this thread: unshare(PID) ─► fork ─► restore its next children to ours
//!   init:        unshare(MOUNT, IPC) ─► / downstream ─► /proc of the new
//!                process namespace ─► /dev/mqueue of the new IPC namespace,
//!                where one is mounted ─► ready ─► close every descriptor it
//!                inherited ─► reap forever
//! ```
//!
//! The kernel frees an IPC namespace with its last process, and every
//! System V segment, semaphore and queue and every POSIX queue made in it
//! goes then: what a tenant made dies with its environment's init.

use std::ffi::CStr;
use std::io::{self, Read as _};
use std::os::fd::{AsFd as _, OwnedFd};

use rustix::fs::{AtFlags, CWD, StatxAttributes, StatxFlags, statx};
use rustix::mount::{MountFlags, MountPropagationFlags, mount, mount_change};
use rustix::process::{Pid, PidfdFlags, WaitId, WaitIdOptions, WaitOptions};
use rustix::thread::{ThreadNameSpaceType, UnshareFlags};

use crate::confine::error::{Result, unusable};

/// Why an init that ended before it said it was ready is refused.
const DETAIL_UNBUILT: &str = "the inner environment's init ended before it was ready";
/// What the init writes once its namespaces stand.
const READY: [u8; 1] = [1];
/// Where a system that mounts the POSIX message queues' file system keeps it.
pub(super) const MQUEUE: &CStr = c"/dev/mqueue";

/// Starts an init and answers its process descriptor once its namespaces
/// stand. `ours` is the guest agent's own process descriptor: the calling
/// thread's next children are born in its process namespace again, whatever
/// the start answers.
///
/// # Errors
/// A namespace or the fork was refused, or the init ended before it was
/// ready; it is reaped then.
pub(super) fn start(ours: &OwnedFd) -> Result<OwnedFd> {
    // Back to our own namespace first: only from there may a thread make a
    // new one.
    rustix::thread::move_into_thread_name_spaces(ours.as_fd(), ThreadNameSpaceType::PROCESS_ID)?;
    let (mut ready, said) = io::pipe()?;
    // SAFETY: a new process namespace changes only which namespace this
    // thread's next children are born in; no descriptor table or file-system
    // state is unshared.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWPID) }?;
    // SAFETY: the child makes only system calls until it ends, as the child
    // of a process with other threads must, and never returns from `run`.
    let child = unsafe { libc::fork() };
    if child == 0 {
        run(&said);
    }
    let forked = io::Error::last_os_error();
    let restore =
        rustix::thread::move_into_thread_name_spaces(ours.as_fd(), ThreadNameSpaceType::PROCESS_ID);
    let init_pid = match born(child, forked) {
        Ok(pid) => pid,
        Err(error) => {
            restore?;
            return Err(error.into());
        }
    };
    let mut guard = KillOnDrop(Some(init_pid));
    restore?;
    let init = rustix::process::pidfd_open(init_pid, PidfdFlags::empty())?;
    drop(said);
    let mut heard = [0; 1];
    let read = loop {
        match ready.read(&mut heard) {
            Ok(n) => break n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    };
    if read == READY.len() {
        guard.0 = None;
        return Ok(init);
    }
    guard.0 = None;
    wait_exited(&init)?;
    Err(unusable(DETAIL_UNBUILT))
}

/// Kills and reaps a forked inner `init` if startup fails before returning it.
struct KillOnDrop(Option<Pid>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let Some(pid) = self.0.take() else {
            return;
        };
        let _killed = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        loop {
            match rustix::process::waitpid(Some(pid), WaitOptions::empty()) {
                Ok(_) => break,
                Err(rustix::io::Errno::INTR) => {}
                Err(_) => break,
            }
        }
    }
}

fn wait_exited(init: &OwnedFd) -> io::Result<()> {
    loop {
        match rustix::process::waitid(WaitId::PidFd(init.as_fd()), WaitIdOptions::EXITED) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// The init a fork answered `child` for, or `forked`, the error it set when
/// it answered negative. A negative answer is read first: `Pid::from_raw`
/// takes `-1` for a process in a release build and panics on it in a debug
/// one, so the descriptor opened next would report its own error, not the
/// fork's.
pub(super) fn born(child: libc::pid_t, forked: io::Error) -> io::Result<Pid> {
    Some(child)
        .filter(|child| *child > 0)
        .and_then(Pid::from_raw)
        .ok_or(forked)
}

/// The init itself: its namespaces, the word on `ready`, then reaping.
fn run(ready: &io::PipeWriter) -> ! {
    let built = isolate();
    announce(built, ready);
    close_descriptors();
    if built.is_err() {
        // SAFETY: `_exit` ends the child at once, as a forked one must.
        unsafe { libc::_exit(1) };
    }
    reap()
}

/// Says on `ready` that the namespaces stand, when they do.
pub(super) fn announce(built: rustix::io::Result<()>, ready: &io::PipeWriter) {
    if built.is_ok() {
        let _unheard = rustix::io::write(ready, &READY);
    }
}

/// Closes every descriptor, standard ones included, so no pipe, socket or
/// terminal of the guest agent's stays open in a process that reads and
/// writes none; nothing here uses one again.
pub(super) fn close_descriptors() {
    // SAFETY: the call takes three typed unsigned integers and touches no memory.
    let rc = unsafe { libc::syscall(libc::SYS_close_range, 0_u32, u32::MAX, 0_u32) };
    if rc != 0 {
        for fd in 0_i32..1024 {
            // SAFETY: closing inherited descriptor numbers in a forked child.
            unsafe { libc::close(fd) };
        }
    }
}

/// An IPC namespace of its own, holding no object yet, and a mount namespace
/// of its own whose `/proc` shows the new process namespace alone, nothing
/// it mounts reaching the guest agent's: downstream of the guest agent's, so a
/// mount the guest agent swaps in, a new hosts file, reaches it. A queue file
/// system shows the IPC namespace of whoever mounted it, so one already at
/// [`MQUEUE`] would show, and take, the guest agent's queues: a new one covers
/// it.
pub(super) fn isolate() -> rustix::io::Result<()> {
    // SAFETY: this process has one thread, so it shares its file-system
    // state with no other.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWNS | UnshareFlags::NEWIPC) }?;
    mount_change(
        c"/",
        MountPropagationFlags::REC | MountPropagationFlags::DOWNSTREAM,
    )?;
    let quiet = MountFlags::NOSUID | MountFlags::NODEV | MountFlags::NOEXEC;
    mount(c"proc", c"/proc", c"proc", quiet, None)?;
    if mounted(MQUEUE)? {
        mount(c"mqueue", MQUEUE, c"mqueue", quiet, None)?;
    }
    Ok(())
}

/// Whether a file system is mounted at `path`: none is where nothing is.
pub(super) fn mounted(path: &CStr) -> rustix::io::Result<bool> {
    match statx(CWD, path, AtFlags::empty(), StatxFlags::empty()) {
        Ok(found) => Ok(found.stx_attributes.contains(StatxAttributes::MOUNT_ROOT)),
        Err(rustix::io::Errno::NOENT) => Ok(false),
        Err(refused) => Err(refused),
    }
}

/// Reaps every child the kernel hands the namespace's init, forever.
fn reap() -> ! {
    let children = block_child_signals();
    loop {
        reap_ready(&children);
    }
}

/// Blocks `SIGCHLD` and answers the set holding it, which [`reap_ready`]
/// waits on: a signal that arrives between a reap and the wait stays
/// pending and wakes it.
pub(super) fn block_child_signals() -> libc::sigset_t {
    // SAFETY: a signal set is plain integers, so all-zero bytes are one.
    let mut children: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: the set lives on this stack for the call, which fills it.
    unsafe { libc::sigemptyset(&raw mut children) };
    // SAFETY: as above.
    unsafe { libc::sigaddset(&raw mut children, libc::SIGCHLD) };
    // SAFETY: the set lives on this stack for the call; a null old mask asks
    // for no copy of it.
    unsafe { libc::sigprocmask(libc::SIG_BLOCK, &raw const children, std::ptr::null_mut()) };
    children
}

/// Reaps every child that has ended, then waits for the next to end.
pub(super) fn reap_ready(children: &libc::sigset_t) {
    while let Ok(Some(_reaped)) = rustix::process::waitpid(None, WaitOptions::NOHANG) {}
    // SAFETY: as above; a null record asks for no details of the signal.
    unsafe { libc::sigwaitinfo(children, std::ptr::null_mut()) };
}
