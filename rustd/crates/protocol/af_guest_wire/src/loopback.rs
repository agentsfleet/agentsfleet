//! The way from the host to a server that listens on a guest's own
//! `127.0.0.1`.
//!
//! The host dials [`LOOPBACK_PORT`] on the guest's vsock and names the port it
//! wants in the first four bytes; every byte after them goes to that port and
//! back. One vsock port therefore reaches every loopback port, and no program
//! in the guest has to speak vsock.

/// The vsock port that passes a connection on to the guest's `127.0.0.1`: the
/// next one after the guest agent's own.
pub const LOOPBACK_PORT: u32 = crate::AGENT_PORT + 1;

/// The bytes that open a passed-on connection.
pub const LOOPBACK_REQUEST_BYTES: usize = size_of::<u32>();

/// The bytes that ask for loopback port `port`, most significant first.
#[must_use]
pub fn loopback_request(port: u16) -> [u8; LOOPBACK_REQUEST_BYTES] {
    u32::from(port).to_be_bytes()
}

/// The loopback port `request` asks for; `None` for a number that names no
/// port a server listens on.
#[must_use]
pub fn loopback_port(request: [u8; LOOPBACK_REQUEST_BYTES]) -> Option<u16> {
    u16::try_from(u32::from_be_bytes(request))
        .ok()
        .filter(|&port| port != 0)
}

#[cfg(test)]
mod tests {
    use super::{loopback_port, loopback_request};

    #[test]
    fn a_request_names_its_port_and_no_other_number_is_one() {
        for port in [1, 9_222, u16::MAX] {
            assert_eq!(loopback_port(loopback_request(port)), Some(port));
        }
        assert_eq!(loopback_request(9_222), [0, 0, 0x24, 0x06]);
        assert_eq!(loopback_port([0; 4]), None);
        assert_eq!(loopback_port([0, 1, 0, 0]), None, "past the last port");
    }
}
