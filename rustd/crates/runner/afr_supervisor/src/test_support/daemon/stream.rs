//! The scripted daemon answers current session frames through the real correlator.

use std::{borrow::Cow, sync::Arc};

use af_stream::{Budget, MemoryLimits, OwnedFrame};
use af_wire::{
    paths::RUNNER_STREAM,
    protocol::{Down, Up},
};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use crate::{
    Result,
    client::{Call, RunnerApi, Verb},
    downlink::{pending::Requests, running::Running},
    error,
    uplink::{
        SessionSender, StreamHandle,
        queues::{Outbound, Queues, Receivers},
    },
};

/// The scripted stream, reading daemon policy frames a test pushes through `policy`;
/// each connection's welcome announces `interval`.
pub(super) fn start(
    api: &Arc<dyn RunnerApi>,
    stop: CancellationToken,
    policy: Arc<watch::Sender<Option<Arc<OwnedFrame>>>>,
    interval: std::time::Duration,
) -> StreamHandle {
    let initial = session(&stop, interval);
    let (current, session) = watch::channel(Some(Arc::clone(&initial.0)));
    let (renewal_owner, renewal_session) = watch::channel(Some(Arc::clone(&initial.0)));
    let policies = policy.subscribe();
    let handle = StreamHandle::new(session, Arc::new(Running::default()), policies);
    let mut renewal_handle = StreamHandle::new(
        renewal_session,
        Arc::clone(&handle.running),
        handle.policies.clone(),
    );
    renewal_handle.renewing = Arc::clone(&handle.renewing);
    let api = Arc::clone(api);
    tokio::spawn(async move {
        let _policy = policy;
        let batching = async {
            let _stop_on_exit = stop.clone().drop_guard();
            if let Err(error) = renewal_handle
                .renewing
                .run(&renewal_handle, stop.clone())
                .await
            {
                let error_code = error.code().as_str();
                tracing::warn!(event = "scripted_renewal_failed", error_code);
            }
        };
        tokio::join!(
            connections(api, stop.clone(), current, renewal_owner, initial),
            batching,
        );
    });
    handle
}

fn session(
    stop: &CancellationToken,
    interval: std::time::Duration,
) -> (Arc<SessionSender>, Receivers) {
    let (queues, receivers) = Queues::new();
    let (budget, _) = Budget::duplex(MemoryLimits::default());
    #[expect(clippy::expect_used, reason = "constant test fixture id is valid")]
    let connection_id = af_core::id::Uuid7::parse(crate::test_util::RUNNER_ID)
        .expect("test fixture runner id is a valid Uuid7");
    (
        Arc::new(SessionSender {
            connection_id,
            queues,
            budget,
            requests: Requests::new(),
            ceilings: af_stream::Ceilings::PROTOCOL,
            interval,
            stop: stop.child_token(),
        }),
        receivers,
    )
}

async fn connections(
    api: Arc<dyn RunnerApi>,
    stop: CancellationToken,
    current: watch::Sender<Option<Arc<SessionSender>>>,
    renewal: watch::Sender<Option<Arc<SessionSender>>>,
    mut connected: (Arc<SessionSender>, Receivers),
) {
    let _stop_on_exit = stop.clone().drop_guard();
    loop {
        let (sender, receivers) = connected;
        let mut workers = tokio::task::JoinSet::new();
        let Receivers {
            priority,
            control,
            work,
            reports,
            progress,
        } = receivers;
        for queue in [priority, control, work, reports, progress] {
            workers.spawn(serve(
                queue,
                Arc::clone(&api),
                Arc::clone(&sender.requests),
                sender.budget.clone(),
                sender.stop.clone(),
                stop.clone(),
            ));
        }
        current.send_replace(Some(Arc::clone(&sender)));
        renewal.send_replace(Some(Arc::clone(&sender)));
        tokio::select! {
            () = stop.cancelled() => {},
            () = current.closed() => {},
            () = sender.stop.cancelled() => {},
        }
        sender.stop.cancel();
        sender.requests.close();
        workers.shutdown().await;
        if stop.is_cancelled() || current.is_closed() {
            return;
        }
        connected = session(&stop, sender.interval);
    }
}

async fn serve(
    mut queue: mpsc::Receiver<Outbound>,
    api: Arc<dyn RunnerApi>,
    requests: Arc<Requests>,
    budget: Budget,
    stop: CancellationToken,
    lifetime: CancellationToken,
) {
    let mut workers = tokio::task::JoinSet::<Result<()>>::new();
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            done = workers.join_next(), if !workers.is_empty() => match done {
                Some(Ok(Ok(()))) => {},
                Some(Ok(Err(error))) => {
                    if !error.is_retryable() { lifetime.cancel(); }
                    stop.cancel();
                    break;
                }
                Some(Err(_)) | None => { lifetime.cancel(); stop.cancel(); break; }
            },
            outbound = queue.recv(), if workers.len() < af_wire::protocol::PENDING_MAX => {
                let Some(outbound) = outbound else { break; };
                workers.spawn(respond(Arc::clone(&api), Arc::clone(&requests), budget.clone(), stop.clone(), outbound));
            }
        }
    }
    requests.close();
    workers.shutdown().await;
}

async fn respond(
    api: Arc<dyn RunnerApi>,
    requests: Arc<Requests>,
    budget: Budget,
    stop: CancellationToken,
    outbound: Outbound,
) -> Result<()> {
    if let Some(message) = response(api.as_ref(), &outbound.frame).await? {
        let frame = af_stream::encode(
            &message,
            &budget,
            outbound.frame.decode::<Up<'_>>()?.stream_kind(),
            &stop,
            Instant::now() + af_core::timing::STREAM_ANSWER_TIMEOUT,
        )
        .await?;
        let message: Down<'_> = frame.decode()?;
        let reply = requests.reply(&message)?;
        if let Some(reply) = reply {
            reply.send(frame);
        }
    }
    Ok(())
}

async fn response(api: &dyn RunnerApi, frame: &OwnedFrame) -> Result<Option<Value>> {
    let reply = match frame.decode::<Up<'_>>()? {
        Up::LeaseHeartbeat {
            request_id,
            mut host_facts,
            parked,
            closing,
            ..
        } => {
            host_facts.parked = parked;
            host_facts.closing = closing;
            lease_heartbeat_reply(api, request_id, &host_facts).await?
        }
        Up::UsageReport {
            request_id,
            attempt_id,
            fencing_token,
            seq,
            lines,
        } => usage_report_reply(api, request_id, &attempt_id, fencing_token, seq, &lines).await?,
        Up::Report {
            request_id,
            request,
        } => report_reply(api, request_id, &request).await?,
        Up::Folds {
            request_id,
            run_id,
            request,
        } => folds_reply(api, request_id, &run_id, &request).await?,
        Up::TurnCheckpoint {
            request_id,
            run_id,
            request,
        } => checkpoint_reply(api, request_id, &run_id, request.as_ref()).await?,
        Up::ContextLoad {
            request_id,
            run_id,
            request,
        } => json!({"type":"context_loaded", "request_id":request_id, "run_id":run_id,
            "answer":answer(api, Verb::ContextLoad, &request).await?}),
        Up::ContextSave {
            request_id,
            run_id,
            request,
        } => json!({"type":"context_saved", "request_id":request_id, "run_id":run_id,
            "answer":answer(api, Verb::ContextSave, request.as_ref()).await?}),
        Up::Ping { request_id } => json!({"type":"pong", "request_id":request_id}),
        Up::Progress { request, .. } => return activity_reply(api, &request).await,
        Up::Ready { .. } => return Ok(None),
        Up::Hello { .. } | Up::Confirm { .. } => {
            panic!("opening is tested by the native connection fixtures")
        }
    };
    Ok(Some(reply))
}

async fn checkpoint_reply(
    api: &dyn RunnerApi,
    request_id: std::num::NonZeroU64,
    run_id: &str,
    request: &af_wire::run::TurnCheckpointCommand,
) -> Result<Value> {
    let mut reply = answer(api, Verb::TurnCheckpoint, request).await?;
    if reply.get("response").is_some_and(Value::is_null) {
        reply = json!({"status":"refused","error_code":af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE.as_str(),
            "detail":"This scripted peer has no durable checkpoint store.","retryable":false});
    }
    Ok(
        json!({"type":"turn_checkpoint","request_id":request_id,"run_id":run_id,
        "operation_id":request.operation_id,"kind":request.action.kind(),"answer":reply}),
    )
}

async fn answer(
    api: &dyn RunnerApi,
    verb: Verb,
    request: &(impl Serialize + Sync),
) -> Result<Value> {
    let body = Some(bytes::Bytes::from(
        serde_json::to_vec(request).map_err(error::encode)?,
    ));
    match api
        .send(Call {
            verb,
            path: Cow::Borrowed(RUNNER_STREAM),
            body,
        })
        .await
    {
        Ok(reply) => Ok(json!({"status":"ok", "response":
            af_core::json::object_from_slice::<Value>(&reply.bytes).map_err(error::malformed(verb))?})),
        Err(failure) => Ok(
            json!({"status":"refused", "error_code":failure.code().as_str(),
            "detail":"scripted daemon refusal", "retryable":failure.is_retryable()}),
        ),
    }
}

async fn activity_reply(
    api: &dyn RunnerApi,
    request: &af_wire::activity::ActivityRequest<'_>,
) -> Result<Option<Value>> {
    answer(api, Verb::Progress, request).await?;
    Ok(None)
}

async fn lease_heartbeat_reply(
    api: &dyn RunnerApi,
    request_id: std::num::NonZeroU64,
    request: &af_wire::runner::HeartbeatRequest<'_>,
) -> Result<Value> {
    let raw = answer(api, Verb::Heartbeat, request).await?;
    let wrapped = match raw.get("status").and_then(Value::as_str) {
        Some("ok") if raw.pointer("/response/lease_expires_at").is_none() => {
            let policy = raw.get("response").cloned().unwrap_or(Value::Null);
            json!({"status": "ok", "response": {"lease_expires_at": "2030-01-01T00:00:00Z", "cancel_attempts": [], "policy": policy}})
        }
        _ => raw,
    };
    Ok(json!({"type":"lease_ack", "request_id":request_id, "answer":wrapped}))
}

async fn usage_report_reply(
    api: &dyn RunnerApi,
    request_id: std::num::NonZeroU64,
    attempt_id: &str,
    fencing_token: u64,
    seq: u32,
    lines: &af_wire::usage::RequestLines,
) -> Result<Value> {
    let payload = json!({"attempt_id": attempt_id, "fencing_token": fencing_token, "seq": seq, "lines": lines});
    let raw = answer(api, Verb::Renew, &payload).await?;
    Ok(json!({"type":"usage_ack", "request_id":request_id, "attempt_id":attempt_id, "answer":raw}))
}

async fn report_reply(
    api: &dyn RunnerApi,
    request_id: std::num::NonZeroU64,
    request: &af_wire::report::ReportRequest<'_>,
) -> Result<Value> {
    Ok(json!({"type":"report_ack", "request_id":request_id,
        "run_id":request.run_id, "answer":answer(api, Verb::Report, request).await?}))
}

async fn folds_reply(
    api: &dyn RunnerApi,
    request_id: std::num::NonZeroU64,
    run_id: &str,
    request: &af_wire::fold::FoldRequest,
) -> Result<Value> {
    Ok(json!({"type":"folded", "request_id":request_id,
        "run_id":run_id, "answer":answer(api, Verb::Folds, request).await?}))
}
