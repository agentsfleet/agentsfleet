//! The connection policy this daemon serves under, on both protocol versions.
//!
//! # The same number, for the opposite reason
//!
//! 16 KiB is a FLOOR because anything tighter refuses real traffic: a session
//! bearer runs past a kilobyte on its own, every proxy the request crosses
//! appends forwarding and tracing headers, and the dashboard proxy passes an
//! upstream status through verbatim — so a refusal born in the daemon surfaces
//! in a browser as a 431 against a request whose own headers were small.
//!
//! It is also a CEILING, because hyper's default is the other extreme. Its
//! connection buffer is ~400 KB, so nothing legitimate is ever refused — and a
//! client that opens connections and dribbles header bytes into each one can
//! hold four hundred kilobytes apiece before the server gives up. At the
//! thousand-odd connections this daemon accepts, that is hundreds of megabytes
//! of buffer a caller chooses to allocate.
//!
//! The number is a fact about the deployment — the Node proxy in front of this
//! server already tolerates 16 KiB, and a server should be neither the tightest
//! limit in a chain nor unbounded.
//!
//! # What else the buffer bounds
//!
//! `max_buf_size` is the connection's whole read buffer, not a header-only one,
//! so bodies are read in chunks no larger than this too. That costs a syscall
//! per 16 KiB on a large upload and changes nothing about what is accepted:
//! bodies stream, and their own limit is a separate concern from this one.
//!
//! # The read timeout: how long a client gets to send a request
//!
//! `[server] read_timeout_seconds` bounds the request, never the response.
//! hyper's `header_read_timeout` closes an HTTP/1 connection whose head has not
//! arrived in time, and tower-http's `RequestBodyDeadline` fails a body still
//! arriving when the same time has passed since its head, after which hyper
//! closes the connection rather than drain the rest. Neither runs while a
//! response is being written, so a live stream stays open for as long as it
//! sends. tower-http's `TimeoutLayer` is the wrong tool: it times the whole
//! response future and would cut a stream.
//!
//! An idle HTTP/1 keep-alive connection waits on its next head, so it is
//! closed after the same time; the client opens another.

use std::time::Duration;

use hyper_util::rt::{TokioExecutor, TokioTimer};
use hyper_util::server::conn::auto;
use tower_http::timeout::RequestBodyDeadline;

/// How long a client gets to send a request's head, and then its body, when
/// the daemon's file names no `[server] read_timeout_seconds`.
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(300);

/// Maximum time an HTTP/1 client has to transmit the request head.
///
/// Distinct from [`DEFAULT_READ_TIMEOUT`] (sized for large upload bodies) so
/// slowloris peers cannot hold sockets open for five minutes sending headers.
pub const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum concurrent HTTP/2 streams permitted on a single connection.
const MAX_CONCURRENT_H2_STREAMS: u32 = 128;

/// Interval between HTTP/2 keep-alive pings to detect half-open peer sockets.
const H2_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(30);

/// Timeout waiting for an HTTP/2 keep-alive ping acknowledgement.
const H2_KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(20);

/// Room for a request's status line and headers.
///
/// A request whose head does not fit is answered
/// `431 Request Header Fields Too Large` rather than read without bound.
pub const MAX_REQUEST_HEADER_BYTES: usize = 16 * 1024;

/// The largest frame this server will read on an HTTP/2 stream.
///
/// The HTTP/1 ceiling above, applied to the protocol that has its own word for
/// it. Not the same GUARANTEE — h2 bounds headers with
/// `SETTINGS_MAX_HEADER_LIST_SIZE` and this bounds a DATA frame — but the same
/// posture: a client must not be able to make this server allocate without a
/// stated bound.
///
/// Spelled as its own literal rather than cast from the sibling above, because
/// h2's settings are 32-bit by protocol and a cast would be a truncation the
/// compiler is right to flag. The two are asserted equal below, so they cannot
/// drift.
pub const MAX_FRAME_BYTES: u32 = 16 * 1024;

// The one fact both constants state, checked at compile time rather than
// written twice and hoped about.
const _: () = assert!(MAX_FRAME_BYTES as usize == MAX_REQUEST_HEADER_BYTES);

/// The connection builder every listener in this daemon serves with.
///
/// Exposed as a builder rather than applied inside an accept loop because the
/// accept loop belongs to boot, and the POLICY belongs here with the route
/// table and the admission ceiling — the three facts about how this server
/// answers before a handler is chosen.
///
/// # Why the protocol is detected rather than fixed
///
/// A browser opens at most six concurrent HTTP/1.1 connections per origin, and
/// every live event stream holds one of them for as long as a tab is open. A
/// dashboard with a handful of tabs therefore starves its own origin — the
/// stream surface would work and everything else on the page would queue behind
/// it. HTTP/2 multiplexes every request onto one connection and the cap stops
/// being a fact about the product.
///
/// So this is `auto`, not `http1`: it reads the connection preface and serves
/// whichever protocol arrived. HTTP/1.1 clients are unaffected — the curl in
/// every runbook, the stock runner, the Node proxy — and a browser that offers
/// h2 gets it. Prior-knowledge h2c, which is what a proxy terminating TLS in
/// front of this server forwards.
///
/// `read_timeout` is the time an HTTP/1 client gets to send a request's head;
/// past it hyper closes the connection.
#[must_use]
pub fn connection_builder(read_timeout: Duration) -> auto::Builder<TokioExecutor> {
    let mut builder = auto::Builder::new(TokioExecutor::new());
    let header_timeout = read_timeout.min(DEFAULT_HEADER_READ_TIMEOUT);
    builder
        .http1()
        .max_buf_size(MAX_REQUEST_HEADER_BYTES)
        .timer(TokioTimer::new())
        .header_read_timeout(header_timeout);
    builder
        .http2()
        .max_header_list_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .max_concurrent_streams(Some(MAX_CONCURRENT_H2_STREAMS))
        .timer(TokioTimer::new())
        .keep_alive_interval(Some(H2_KEEP_ALIVE_INTERVAL))
        .keep_alive_timeout(H2_KEEP_ALIVE_TIMEOUT);
    // hyper's own default is ~400 KB and nothing announces that it changed, so
    // a bound this important is worth one line an operator can grep for when a
    // client starts getting 431s.
    {
        let read_timeout_seconds = read_timeout.as_secs();
        let (max_request_header_bytes, max_frame_bytes, event, message) = (
            &MAX_REQUEST_HEADER_BYTES,
            &MAX_FRAME_BYTES,
            &"http_connection_policy_set",
            format_args!("connection policy set for both protocol versions"),
        );
        tracing::debug!(
            message,
            max_request_header_bytes,
            max_frame_bytes,
            read_timeout_seconds,
            event
        );
    };
    builder
}

/// `service` with every request body bounded by `read_timeout`, counted from
/// the moment its head arrived.
///
/// A body still arriving past it fails, the handler reading it answers, and
/// hyper closes the connection instead of draining the rest. Only the request
/// body is wrapped; the response is never timed.
#[must_use]
pub fn read_bounded<S>(service: S, read_timeout: Duration) -> RequestBodyDeadline<S> {
    RequestBodyDeadline::new(service, read_timeout)
}
