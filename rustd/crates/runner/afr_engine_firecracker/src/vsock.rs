//! How the host reaches a guest's agent: the monitor's vsock Unix socket,
//! then a `CONNECT <port>` line, which the monitor answers `OK <port>` once a
//! guest process listens on that port, and closes otherwise.
//!
//! A guest that is still booting has no listener yet, so a dial retries until
//! the guest answers or the boot's time is up. Each boot is a fresh guest,
//! and the guest agent client dials again after every one (`afr_guest_client`'s
//! [`AgentRoute`]).
//!
//! The socket sits in the jail, which its monitor's user owns, and the root
//! runner dials it. So every dial opens the name beneath the jail with no
//! link followed, proves what it opened is a socket that jail's user owns,
//! and connects to that very inode: a monitor that swaps the name for a link
//! to another guest's socket is refused, never followed.

use std::io;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_guest_wire::AgentStream;
use afr_guest_client::route::AgentRoute;
use backon::{ConstantBuilder, Retryable as _};
use rustix::fs::{FileType, Mode, OFlags, ResolveFlags};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;

/// What the monitor's answer starts with when a guest listens on the port.
const ACCEPTED: &str = "OK ";
/// The longest answer the monitor gives: `OK `, a 32-bit port in decimal and
/// its newline, as Firecracker's hybrid vsock writes it.
const REPLY_BYTES_MAX: usize = ACCEPTED.len() + 10 + 1;
/// The pause between two dials of a guest that is not listening yet.
const DIAL_RETRY_DELAY: Duration = Duration::from_millis(10);
/// Where the kernel names each of this process's descriptors.
const SELF_DESCRIPTORS: &str = "/proc/self/fd";
/// What a guest that closed the dial without an answer is reported as.
const UNANSWERED: &str = "the guest's monitor closed the connection without accepting it";
/// What a name in the jail that is no socket of its monitor's is refused as.
const NOT_ITS_SOCKET: &str = "the jail's vsock name is not a socket its monitor's user owns";
/// How the name is resolved: inside the jail, through no symbolic link and
/// no `/proc` magic link.
const BENEATH: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_MAGICLINKS);

/// One guest's agent, through its monitor's vsock socket.
#[derive(Debug, Clone)]
pub struct VsockRoute {
    jail: PathBuf,
    socket: &'static str,
    owner: u32,
    port: u32,
    within: Duration,
}

impl VsockRoute {
    /// The guest agent on guest `port`, through the monitor socket named
    /// `socket` in the jail at `jail`, whose monitor runs as user `owner`;
    /// each dial retried until the guest answers or `within` has passed.
    #[must_use]
    pub const fn new(
        jail: PathBuf,
        socket: &'static str,
        owner: u32,
        port: u32,
        within: Duration,
    ) -> Self {
        Self {
            jail,
            socket,
            owner,
            port,
            within,
        }
    }

    /// One dial: the socket proved this jail's, then the handshake over it.
    async fn dial_once(&self) -> io::Result<UnixStream> {
        connect(&self.socket()?, self.port, self.within).await
    }

    /// The monitor's socket, opened as a path only: a descriptor on the
    /// inode itself, which no later swap of its name changes.
    ///
    /// # Errors
    /// The name is absent, is or crosses a link, leaves the jail, or names
    /// anything but a socket the jail's user owns.
    fn socket(&self) -> io::Result<OwnedFd> {
        let directory = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let jail = rustix::fs::open(&self.jail, directory, Mode::empty())?;
        let named = OFlags::PATH | OFlags::CLOEXEC;
        let socket = rustix::fs::openat2(&jail, self.socket, named, Mode::empty(), BENEATH)?;
        let found = rustix::fs::fstat(&socket)?;
        if FileType::from_raw_mode(found.st_mode) == FileType::Socket && found.st_uid == self.owner
        {
            Ok(socket)
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                NOT_ITS_SOCKET,
            ))
        }
    }
}

#[async_trait::async_trait]
impl AgentRoute for VsockRoute {
    async fn dial(&self) -> io::Result<Box<dyn AgentStream>> {
        let attempts = self
            .within
            .as_millis()
            .div_euclid(DIAL_RETRY_DELAY.as_millis());
        let policy = ConstantBuilder::new()
            .with_delay(DIAL_RETRY_DELAY)
            .with_max_times(usize::try_from(attempts).unwrap_or(usize::MAX));
        let stream = (|| self.dial_once()).retry(policy).when(booting).await?;
        Ok(Box::new(stream))
    }

    async fn dial_port(&self, port: u32) -> io::Result<Box<dyn AgentStream>> {
        let stream = connect(&self.socket()?, port, self.within).await?;
        Ok(Box::new(stream))
    }
}

/// Dials the monitor whose socket `socket` holds and asks it for guest
/// `port`, bounded by `within`. The dial names the descriptor, so it reaches
/// the inode that was checked, whatever its name in the jail says by now.
///
/// # Errors
/// The socket refuses, the handshake times out, or the monitor answers
/// anything but a newline-terminated acceptance.
async fn connect(socket: &OwnedFd, port: u32, within: Duration) -> io::Result<UnixStream> {
    tokio::time::timeout(within, connect_inner(socket, port))
        .await
        .map_err(|_elapsed| io::Error::new(io::ErrorKind::TimedOut, "vsock handshake timed out"))?
}

async fn connect_inner(socket: &OwnedFd, port: u32) -> io::Result<UnixStream> {
    let held = Path::new(SELF_DESCRIPTORS).join(socket.as_raw_fd().to_string());
    let mut stream = UnixStream::connect(held).await?;
    stream
        .write_all(format!("CONNECT {port}\n").as_bytes())
        .await?;
    // One byte at a time: what follows the newline is the guest agent's.
    let mut reply = Vec::with_capacity(REPLY_BYTES_MAX);
    let mut newline = false;
    while reply.len() < REPLY_BYTES_MAX {
        match stream.read_u8().await {
            Ok(b'\n') => {
                newline = true;
                break;
            }
            Ok(byte) => reply.push(byte),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(io::Error::new(io::ErrorKind::ConnectionRefused, UNANSWERED));
            }
            Err(error) => return Err(error),
        }
    }
    if !newline {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the guest's monitor sent an unterminated vsock handshake reply",
        ));
    }
    let reply = String::from_utf8_lossy(&reply);
    match reply.strip_prefix(ACCEPTED).map(str::parse::<u32>) {
        Some(Ok(_host_port)) => Ok(stream),
        _refused => Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("the guest's monitor answered {reply:?}"),
        )),
    }
}

/// Whether `failure` is a guest still booting: its monitor's socket not made
/// yet, or no guest process listening yet.
fn booting(failure: &io::Error) -> bool {
    matches!(
        failure.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
#[path = "vsock_tests.rs"]
mod tests;
