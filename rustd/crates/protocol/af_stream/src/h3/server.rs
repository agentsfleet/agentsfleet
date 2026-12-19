use std::{convert::Infallible, ops::ControlFlow};

use futures_util::{SinkExt, StreamExt};
use http::{Request, Response};
use tokio::{net::UdpSocket, task::JoinSet};
use tokio_quiche::{
    ServerH3Controller, ServerH3Driver,
    http3::driver::{H3Event, IncomingH3Headers, OutboundFrame, ServerH3Event},
    metrics::DefaultMetrics,
    settings::{CertificateKind, TlsCertificatePaths},
};
use tokio_util::sync::{CancellationToken, DropGuard};
use tower::{Service, ServiceExt};

use crate::{
    Incoming, Outgoing, Result, Stage, Transport, error::ErrorKind, server::ConnectionInfo,
    tls::Identity,
};

type Accepted = tokio_quiche::InitialQuicConnection<UdpSocket, DefaultMetrics>;

pub(crate) async fn serve<M, S>(
    socket: UdpSocket,
    identity: Identity,
    datagram: usize,
    make: M,
    accepting: CancellationToken,
    abort: CancellationToken,
) -> Result<()>
where
    M: Fn(ConnectionInfo) -> S + Send + Sync,
    S: Service<Request<Incoming>, Response = Response<Outgoing>, Error = Infallible>
        + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
{
    let mut incoming = listen(socket, &identity, datagram)?;
    let mut workers = JoinSet::new();
    let result = loop {
        tokio::select! {
            biased;
            () = accepting.cancelled() => break Ok(()),
            () = abort.cancelled() => break Ok(()),
            result = workers.join_next(), if !workers.is_empty() => {
                if let Some(Err(source)) = result { crate::server::observe(Err(source.into()), Transport::H3); }
            }
            accepted = incoming.next(), if workers.len() < 512 => match accepted {
                Some(Ok(accepted)) => match Session::new(accepted, &make, accepting.clone(), abort.child_token()) {
                    Ok(session) => { workers.spawn(session.serve()); }
                    Err(error) => crate::server::observe(Err(error), Transport::H3),
                },
                Some(Err(source)) => crate::server::observe(Err(ErrorKind::QuicListener { source }.into()), Transport::H3),
                None => break Err(ErrorKind::Closed { stage: Stage::Connect }.into()),
            }
        }
    };
    drop(incoming);
    if result.is_err() {
        abort.cancel();
    }
    crate::server::finish(&mut workers, &abort, Transport::H3).await;
    result
}

fn listen(
    socket: UdpSocket,
    identity: &Identity,
    datagram: usize,
) -> Result<tokio_quiche::QuicConnectionStream<DefaultMetrics>> {
    let paths = TlsCertificatePaths {
        cert: identity.chain.to_str().ok_or(ErrorKind::IdentityPath)?,
        private_key: identity.key.to_str().ok_or(ErrorKind::IdentityPath)?,
        kind: CertificateKind::X509,
    };
    let params = tokio_quiche::ConnectionParams::new_server(
        super::trust::server(datagram),
        paths,
        tokio_quiche::settings::Hooks::default(),
    );
    let mut listeners = tokio_quiche::listen([socket], params, DefaultMetrics)
        .map_err(|source| ErrorKind::QuicListener { source })?;
    listeners.pop().ok_or_else(|| ErrorKind::Protocol.into())
}

struct Session<S> {
    controller: ServerH3Controller,
    service: S,
    stop: CancellationToken,
    accepting: CancellationToken,
    abort: CancellationToken,
    driver_stop: CancellationToken,
    completion: tokio::sync::oneshot::Receiver<()>,
    observed: tokio_util::task::AbortOnDropHandle<()>,
    handlers: JoinSet<Result<()>>,
    opened: u32,
    _guard: DropGuard,
}

impl<S> Session<S>
where
    S: Service<Request<Incoming>, Response = Response<Outgoing>, Error = Infallible>
        + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
{
    fn new(
        mut accepted: Accepted,
        make: &impl Fn(ConnectionInfo) -> S,
        accepting: CancellationToken,
        abort: CancellationToken,
    ) -> Result<Self> {
        crate::tls::key_exchange::require_session(accepted.ssl_mut())?;
        let stop = abort.child_token();
        let driver_stop = abort.child_token();
        let guard = abort.clone().drop_guard();
        let (driver, controller) = ServerH3Driver::new(super::settings());
        let (driver, completion, stats, security) =
            super::driver::Driver::new(driver, driver_stop.clone());
        let observed = super::telemetry::observe(
            stats.clone(),
            security,
            af_observability::metrics::label::fleet::StreamPeer::Server,
        );
        let service = make(ConnectionInfo {
            transport: Transport::H3,
            peer: accepted.peer_addr(),
            stop: stop.clone(),
            native_stats: Some(stats),
        });
        let _native = accepted.start(driver);
        Ok(Self {
            controller,
            service,
            stop,
            accepting,
            abort,
            driver_stop,
            completion,
            observed,
            handlers: JoinSet::new(),
            opened: 0,
            _guard: guard,
        })
    }

    async fn serve(mut self) {
        let result = self.run().await;
        self.stop.cancel();
        let finished = async {
            while let Some(done) = self.handlers.join_next().await {
                match done {
                    Ok(result) => crate::server::observe(result, Transport::H3),
                    Err(source) => crate::server::observe(Err(source.into()), Transport::H3),
                }
            }
        };
        tokio::select! {
            () = finished => {},
            () = self.abort.cancelled() => self.handlers.shutdown().await,
        }
        // Dropping the controller asks the native driver to close once its streams are done.
        // Enqueuing an HTTP body is not evidence that QUIC has consumed its final bytes.
        drop(self.controller);
        tokio::select! {
            _worker_dropped = &mut self.completion => {},
            () = self.abort.cancelled() => {
                self.driver_stop.cancel();
                let _worker_dropped = self.completion.await;
            }
        }
        if let Err(error) = self.observed.await {
            crate::server::observe(Err(error.into()), Transport::H3);
        }
        crate::server::observe(result, Transport::H3);
    }

    async fn run(&mut self) -> Result<()> {
        let mut draining = false;
        loop {
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return Ok(()),
                () = self.accepting.cancelled(), if !draining => {
                    draining = true;
                    if self.opened == 0 { return Ok(()); }
                }
                result = crate::jobs::completed(&mut self.handlers), if !self.handlers.is_empty() => result?,
                event = self.controller.event_receiver_mut().recv() => {
                    let event = event.ok_or(ErrorKind::Closed { stage: Stage::Read })?;
                    if self.dispatch(event)?.is_break() { return Ok(()); }
                }
            }
        }
    }

    fn dispatch(&mut self, event: ServerH3Event) -> Result<ControlFlow<()>> {
        match event {
            ServerH3Event::Headers {
                incoming_headers,
                is_in_early_data,
                ..
            } => {
                if self.opened == crate::STREAMS || *is_in_early_data {
                    return Err(ErrorKind::Protocol.into());
                }
                self.opened += 1;
                self.handlers.spawn(answer(
                    incoming_headers,
                    self.service.clone(),
                    self.stop.clone(),
                ));
                Ok(ControlFlow::Continue(()))
            }
            ServerH3Event::Core(H3Event::ConnectionError(source)) => Err(source.into()),
            ServerH3Event::Core(H3Event::ConnectionShutdown(Some(source))) => Err(source.into()),
            ServerH3Event::Core(
                H3Event::ConnectionShutdown(None)
                | H3Event::GoAway { .. }
                | H3Event::ResetStream { .. }
                | H3Event::StreamClosed { .. },
            ) => Ok(ControlFlow::Break(())),
            ServerH3Event::Core(
                H3Event::IncomingSettings { .. } | H3Event::BodyBytesReceived { .. },
            ) => Ok(ControlFlow::Continue(())),
            ServerH3Event::Core(H3Event::IncomingHeaders(_)) => Err(ErrorKind::Protocol.into()),
        }
    }
}

async fn answer<S>(headers: IncomingH3Headers, service: S, stop: CancellationToken) -> Result<()>
where
    S: Service<Request<Incoming>, Response = Response<Outgoing>, Error = Infallible>,
{
    let request = super::headers::RequestHead::try_from(headers.headers.as_slice())?
        .attach(Incoming::h3(headers.recv, stop));
    let response = match service.oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let (parts, body) = response.into_parts();
    let mut output = headers.send;
    let response = super::headers::Encoded::from(parts).into();
    output.send(OutboundFrame::Headers(response, None)).await?;
    super::upload(body, output).await
}

#[cfg(test)]
mod tests {
    use tokio_quiche::http3::driver::H3ConnectionError;
    use tokio_quiche::quiche::h3::Error as H3Err;

    use super::*;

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
    }
}
