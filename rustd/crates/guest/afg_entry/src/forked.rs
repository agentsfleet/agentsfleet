//! A test body run in a child process of its own.
//!
//! The child of a threaded test process is a copy of the calling thread
//! alone, so it may change what a test process must not: its namespaces, its
//! mounts, its children. It ends by `exit`, not `_exit`, which is what has
//! the coverage instrument write the counters of the lines it ran.

use std::io;

/// Whether `body` answered true in a forked child that ended by `exit`; a
/// body that panics answers false.
pub(crate) fn in_child(body: impl FnOnce() -> bool) -> bool {
    // SAFETY: the child is a copy of this thread alone and runs only `body`,
    // which makes system calls and answers; it never returns into the harness.
    let child = unsafe { libc::fork() };
    assert!(child >= 0, "fork: {}", io::Error::last_os_error());
    if child == 0 {
        let answered =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or(false);
        // SAFETY: `exit` ends the child at once, after the handlers that
        // write its coverage counters.
        unsafe { libc::exit(i32::from(!answered)) };
    }
    let mut status = 0;
    // SAFETY: `status` is a live integer the call writes for its duration.
    let reaped = unsafe { libc::waitpid(child, &raw mut status, 0) };
    assert_eq!(reaped, child);
    libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
}
