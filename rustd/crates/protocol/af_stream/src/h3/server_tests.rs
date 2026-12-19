use std::convert::Infallible;
use std::ops::ControlFlow;
use std::sync::Arc;

use http::{Request, Response};
use tokio::task::JoinSet;
use tokio_quiche::ServerH3Driver;
use tokio_quiche::http3::H3AuditStats;
use tokio_quiche::http3::driver::{H3ConnectionError, H3Event, IncomingH3Headers, ServerH3Event};
use tokio_quiche::quiche::h3::Error as H3Err;
use tokio_util::sync::{CancellationToken, PollSender};
use tower::ServiceExt as _;

use super::Session;
use crate::{Incoming, Outgoing};

fn blank_headers(stream_id: u64) -> IncomingH3Headers {
    let (send, _recv_out) = tokio::sync::mpsc::channel(1);
    let (_send_in, recv) = tokio::sync::mpsc::channel(1);
    IncomingH3Headers {
        stream_id,
        headers: Vec::new(),
        send: PollSender::new(send),
        recv,
        read_fin: true,
        h3_audit_stats: Arc::new(H3AuditStats::new(stream_id)),
        dgram_flow: None,
    }
}

#[tokio::test]
async fn server_session_dispatch_maps_errors_and_rejects_client_headers() {
    let (_driver, controller) = ServerH3Driver::new(super::super::settings());
    let (_tx, completion) = tokio::sync::oneshot::channel();
    let abort = CancellationToken::new();
    let mut session = Session {
        controller,
        service: tower::service_fn(async |_req: Request<Incoming>| {
            Ok::<_, Infallible>(Response::new(Outgoing::new(http_body_util::Empty::new())))
        }),
        stop: abort.child_token(),
        accepting: CancellationToken::new(),
        abort: abort.clone(),
        driver_stop: abort.child_token(),
        completion,
        observed: tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async {})),
        handlers: JoinSet::new(),
        opened: 0,
        _guard: abort.drop_guard(),
    };
    let (_in_tx, in_rx) = tokio::sync::mpsc::channel(1);
    assert!(
        session
            .service
            .oneshot(Request::new(Incoming::h3(in_rx, CancellationToken::new())))
            .await
            .is_ok()
    );
    assert!(
        session
            .dispatch(ServerH3Event::Core(H3Event::ConnectionError(
                H3Err::FrameError
            )))
            .err()
            .is_some()
    );
    assert!(
        session
            .dispatch(ServerH3Event::Core(H3Event::ConnectionShutdown(Some(
                H3ConnectionError::H3(H3Err::ClosedCriticalStream)
            ))))
            .err()
            .is_some()
    );
    assert!(matches!(
        session.dispatch(ServerH3Event::Core(H3Event::ConnectionShutdown(None))),
        Ok(ControlFlow::Break(()))
    ));
    assert!(matches!(
        session.dispatch(ServerH3Event::Core(H3Event::IncomingSettings {
            settings: Vec::new()
        })),
        Ok(ControlFlow::Continue(()))
    ));
    assert!(matches!(
        session.dispatch(ServerH3Event::Core(H3Event::BodyBytesReceived {
            stream_id: 0,
            num_bytes: 0,
            fin: false,
        })),
        Ok(ControlFlow::Continue(()))
    ));
    assert!(
        session
            .dispatch(ServerH3Event::Core(H3Event::IncomingHeaders(
                blank_headers(0)
            )))
            .err()
            .is_some()
    );
}
