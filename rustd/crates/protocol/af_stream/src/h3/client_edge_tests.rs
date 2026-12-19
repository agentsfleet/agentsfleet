use std::sync::Arc;
use std::time::Duration;

use http::Request;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_quiche::http3::H3AuditStats;
use tokio_quiche::http3::driver::IncomingH3Headers;
use tokio_util::{
    sync::{CancellationToken, PollSender},
    task::AbortOnDropHandle,
};

use super::{Client, Opening, negotiated, receiving};
use crate::{NetworkStats, Outgoing, Reason, Result, error::ErrorKind, tls::KeyExchange};

fn headers(stream_id: u64) -> IncomingH3Headers {
    let (send, _recv_out) = mpsc::channel(1);
    let (_send_in, recv) = mpsc::channel(1);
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
async fn client_open_refuses_stream_limit_and_closed_channel() {
    let (tx, rx) = mpsc::channel(1);
    let (_stats_tx, stats) = watch::channel(NetworkStats::default());
    let (_kx_tx, kx) = watch::channel(Some(KeyExchange::X25519MlKem768));
    let mut client = Client::new(tx, stats, kx);
    client.opened = crate::STREAMS;
    let at_limit = client
        .open(Request::new(Outgoing::new(http_body_util::Empty::new())))
        .await
        .err();
    assert!(matches!(at_limit, Some(e) if e.reason() == Reason::Protocol));

    drop(rx);
    client.opened = 0;
    let closed = client
        .open(Request::new(Outgoing::new(http_body_util::Empty::new())))
        .await
        .err();
    assert!(matches!(closed, Some(e) if e.reason() == Reason::Closed));
}

#[test]
fn opening_answer_rejects_unassigned_and_wrong_stream_id() {
    let stop = CancellationToken::new();
    let (reply, _rx) = oneshot::channel();
    let queued = Opening::Queued { id: 1, reply };
    assert!(matches!(
        queued.answer(headers(0), &stop),
        Err(e) if e.reason() == Reason::Protocol
    ));
    let (reply, _rx) = oneshot::channel();
    let assigned = Opening::Assigned { stream: 4, reply };
    assert!(matches!(
        assigned.answer(headers(8), &stop),
        Err(e) if e.reason() == Reason::Protocol
    ));
}

#[tokio::test]
async fn negotiated_refuses_non_pq_and_receiving_reports_clean_early_close() -> Result<()> {
    let (_tx, mut rx) = watch::channel(Some(KeyExchange::X25519));
    let refused = negotiated(&mut rx).await.err().ok_or(ErrorKind::Protocol)?;
    assert_eq!(refused.reason(), Reason::Tls);

    let (tx, mut rx_ok) = watch::channel(None);
    tx.send(Some(KeyExchange::X25519MlKem768))
        .map_err(|_closed| ErrorKind::Protocol)?;
    negotiated(&mut rx_ok).await?;

    let parent = CancellationToken::new();
    let native = parent.child_token();
    let mut receive = AbortOnDropHandle::new(tokio::spawn(async { Ok(()) }));
    let closed = receiving::<()>(
        &parent,
        &native,
        &watch::channel(None).1,
        Instant::now() + Duration::from_secs(1),
        &mut receive,
        std::future::pending(),
    )
    .await
    .err()
    .ok_or(ErrorKind::Protocol)?;
    assert_eq!(closed.reason(), Reason::Closed);
    Ok(())
}
