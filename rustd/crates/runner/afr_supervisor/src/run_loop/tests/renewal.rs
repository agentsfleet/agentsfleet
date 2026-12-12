use super::*;

#[tokio::test(start_paused = true)]
async fn renewal_keeps_the_run_through_a_slow_settle_and_stops_once_answered() {
    let reports = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let attempts = std::sync::Arc::clone(&reports);
    let slow_report = move |call: &Call| {
        if call.verb != Verb::Report {
            return None;
        }
        (attempts.fetch_add(1, Ordering::SeqCst) < 2).then_some(Answer::Stall)
    };
    let mut rig = Rig::new(
        daemon(slow_report),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let calls = rig.calls();
    assert_eq!(
        reports.load(Ordering::SeqCst),
        3,
        "the same report survives two lost acknowledgements"
    );
    tokio::time::sleep(ROUND * 4).await;
    assert!(
        rig.calls().iter().all(|call| call.verb != Verb::Heartbeat),
        "no host heartbeat beat after acknowledgement"
    );
    let heartbeats: Vec<_> = calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call.verb == Verb::Heartbeat)
        .map(|(at, _)| at)
        .collect();
    assert!(
        heartbeats.len() >= 2,
        "the push outlasted two ticks: {heartbeats:?}"
    );
    assert!(position(&calls, Verb::Report).is_some());
}

#[tokio::test(start_paused = true)]
async fn a_4xx_renewal_mid_run_ends_it_and_still_tears_down() {
    let mut rig = rig(renewal_lost, FakeEngine::default(), Behaviour::Hang);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let calls = rig.calls();
    assert_eq!(reported(&calls)[FAILURE_REASON], RENEWAL_TERMINATE);
    assert_eq!(
        rig.destroyed.load(Ordering::SeqCst),
        1,
        "torn down exactly once"
    );
    assert_eq!(
        position(&calls, Verb::Capture),
        None,
        "no fenced push for an ended run"
    );
}

/// A cut keeps what the run handed back: the daemon bills its tokens and
/// keeps its memory, and the report names the cut as the reason it ended.
#[tokio::test(start_paused = true)]
async fn a_run_cut_by_its_renewal_reports_its_tokens_and_memory() {
    let mut rig = rig(renewal_lost, FakeEngine::default(), Behaviour::Stops);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let calls = rig.calls();
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], RENEWAL_TERMINATE);
    assert_eq!(report[TOKENS], 8, "the run's total, for the history");
    let line = &report[REQUESTS][0];
    assert_eq!(line[INPUT_TOKENS], 3, "the run's tokens are billed");
    assert_eq!(line[OUTPUT_TOKENS], 4);
    assert_eq!(
        report["memory"][0]["key"], "k",
        "memory stays with the report"
    );
    assert_eq!(rig.destroyed.load(Ordering::SeqCst), 1);
}

/// A run the daemon cut before it answered has only the meter to bill: the
/// renewal that ended it carried its spend, and so does the failed report.
#[tokio::test(start_paused = true)]
async fn a_run_cut_before_it_answered_bills_the_meter_at_renewal_and_in_its_report() {
    let mut rig = rig(renewal_lost, FakeEngine::default(), Behaviour::Spends);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let calls = rig.calls();
    let renewal = position(&calls, Verb::Renew).unwrap();
    let renewed: serde_json::Value =
        serde_json::from_slice(calls[renewal].body.as_ref().unwrap()).unwrap();
    let sent = &renewed["lines"][0];
    assert_eq!(
        sent[INPUT_TOKENS], 3,
        "the renewal carried the meter's line"
    );
    assert_eq!(sent[CACHED_INPUT_TOKENS], 1);
    assert_eq!(sent[OUTPUT_TOKENS], 4);
    let report = reported(&calls);
    assert_eq!(report[FAILURE_REASON], RENEWAL_TERMINATE);
    assert_eq!(report[TOKENS], 8);
    assert_eq!(
        &report[REQUESTS][0], sent,
        "the refused renewal recorded nothing, so the report sends the same line again"
    );
}

#[tokio::test(start_paused = true)]
async fn a_hard_stop_ends_the_run_and_its_delivery_then_tears_down() {
    let mut rig = rig(healthy, FakeEngine::default(), Behaviour::Hang);
    let stopping = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        rig.lessee.halt.stop();
    };

    let granted = payload(RUN_ID, FLEET_ID);
    let (ran, ()) = tokio::join!(rig.run(&granted), stopping);

    let failure = ran.unwrap_err();
    assert_eq!(failure.code(), af_core::error_code::RUN_STREAM_DISCONNECTED);
    assert!(
        rig.calls().iter().all(|call| call.verb != Verb::Report),
        "a stopped owner cannot deliver a result"
    );
    assert_eq!(rig.destroyed.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_renewal_refused_before_the_fleet_is_free_never_starts_the_run() {
    let mut rig = rig(renewal_lost, FakeEngine::default(), Behaviour::Answer);
    let (turns, coordinator) = FleetTurns::start();
    tokio::spawn(coordinator);
    let _busy = turns.assign(&Uuid7::parse(FLEET_ID).unwrap()).await;

    rig.lessee
        .run(
            &turns,
            &payload(RUN_ID, FLEET_ID),
            &Egress::closed(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();

    assert_eq!(reported(&rig.calls())[FAILURE_REASON], RENEWAL_TERMINATE);
    assert_eq!(rig.prepared.load(Ordering::SeqCst), 0);
}

/// The renewal answer a Stop's cancel mark earns.
fn renewal_cancelled(call: &Call) -> Option<Answer> {
    matches!(call.verb, Verb::Heartbeat | Verb::Renew).then(|| {
        Answer::Fail(error::refused(
            call.verb,
            409,
            Some(af_core::error_code::RUN_CANCELLED),
        ))
    })
}

/// A Stop whose Cancel was lost reaches the run as a refused renewal: the run
/// reports `stopped`, keeps its tokens for billing, and gives no answer.
#[tokio::test(start_paused = true)]
async fn a_run_the_daemon_stopped_reports_stopped_with_its_tokens() {
    let mut rig = rig(renewal_cancelled, FakeEngine::default(), Behaviour::Stops);
    let run = Uuid7::parse(RUN_ID).unwrap();
    let _registered = rig.lessee.plane.stream.running.assign(run, false).unwrap();

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let report = reported(&rig.calls());
    assert_eq!(report["outcome"], "stopped", "{report}");
    assert!(report[FAILURE_REASON].is_null(), "{report}");
    assert_eq!(report["response_text"], "", "a stopped turn gets no answer");
    assert_eq!(report[TOKENS], 8, "the run's total, for the history");
    assert_eq!(
        report[REQUESTS][0][INPUT_TOKENS], 3,
        "its tokens are billed"
    );
}

/// A renewal refused for any other reason is a cut, not a Stop.
#[tokio::test(start_paused = true)]
async fn a_run_cut_for_another_reason_is_not_stopped() {
    let mut rig = rig(renewal_lost, FakeEngine::default(), Behaviour::Stops);
    let run = Uuid7::parse(RUN_ID).unwrap();
    let _registered = rig.lessee.plane.stream.running.assign(run, false).unwrap();

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();

    let report = reported(&rig.calls());
    assert_eq!(report["outcome"], "fleet_error", "{report}");
    assert_eq!(report[FAILURE_REASON], RENEWAL_TERMINATE);
}
