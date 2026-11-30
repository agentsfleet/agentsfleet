//! What the agent proves before it touches anything: that it is a microVM's
//! first process, with a vsock device to serve the host on.
//!
//! It mounts over `/`, reaps every orphan and powers the machine off when it
//! ends, so anywhere else it would wreck the system it ran on. The check
//! takes what the process and the kernel say, so a test states a machine
//! rather than needing one.

use crate::error::{Result, not_init};

/// The identifier the kernel gives the first process it starts.
const INIT_PID: u32 = 1;

/// Whether this kernel offers vsock: a socket of that family can be made.
#[cfg(target_os = "linux")]
pub(crate) fn offers_vsock() -> bool {
    use rustix::net::{AddressFamily, SocketType, socket};

    socket(AddressFamily::VSOCK, SocketType::STREAM, None).is_ok()
}

/// Only a Linux guest kernel has the vsock device the host dials.
#[cfg(not(target_os = "linux"))]
pub(crate) const fn offers_vsock() -> bool {
    false
}

/// Refuses unless `pid` is the kernel's first process and `vsock` says its
/// kernel offers a vsock device, naming which it is not.
///
/// # Errors
/// The process is not process 1, or the kernel offers no vsock.
pub fn admit(pid: u32, vsock: bool) -> Result<()> {
    if pid != INIT_PID {
        return Err(not_init(format!(
            "it is process {pid}, not process {INIT_PID}: it runs only as a microVM's /init"
        )));
    }
    if !vsock {
        return Err(not_init(
            "the kernel offers no vsock device, the host's only way in".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{admit, offers_vsock};

    /// Run on a host, or as any process but the first, the agent refuses
    /// before it mounts anything, naming the process it is.
    #[test]
    fn test_the_agent_refuses_unless_it_is_process_one() {
        let refused = admit(4242, true).err().map(|refused| refused.told());

        assert!(
            refused
                .as_deref()
                .is_some_and(|told| told.contains("process 4242, not process 1")),
            "{refused:?}"
        );
    }

    /// The first process of a kernel with no vsock has no host to serve.
    #[test]
    fn test_the_agent_refuses_a_kernel_without_vsock() {
        let refused = admit(1, false).err().map(|refused| refused.told());

        assert!(
            refused
                .as_deref()
                .is_some_and(|told| told.contains("no vsock device")),
            "{refused:?}"
        );
    }

    /// The first process of a kernel with vsock is admitted.
    #[test]
    fn test_the_first_process_with_vsock_is_admitted() {
        assert!(admit(1, true).err().is_none());
    }

    /// This test process is never process 1, so what it and its kernel say
    /// refuses it, whether or not the kernel offers vsock.
    #[test]
    fn test_the_real_machine_refuses_a_test_process() {
        let refused = admit(std::process::id(), offers_vsock())
            .err()
            .map(|refused| refused.told());

        assert!(
            refused
                .as_deref()
                .is_some_and(|told| told.contains("not process 1")),
            "{refused:?}"
        );
    }
}
