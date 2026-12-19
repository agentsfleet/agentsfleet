use std::sync::Arc;

use super::{PHYSICAL, TestResult, subject};
use crate::nats::hub::{Channels, Pump};

#[test]
fn concurrent_openers_make_exactly_one_pump() -> TestResult {
    const OPENERS: usize = 16;
    let channels = Arc::new(Channels::new(8));
    let barrier = Arc::new(std::sync::Barrier::new(OPENERS));
    let mut threads = Vec::new();
    for _ in 0..OPENERS {
        let channels = Arc::clone(&channels);
        let barrier = Arc::clone(&barrier);
        threads.push(std::thread::spawn(move || {
            barrier.wait();
            let opened = channels.open(PHYSICAL);
            (opened.pump.is_some(), opened.reader)
        }));
    }
    let mut pumps = 0;
    let mut readers = Vec::new();
    for thread in threads {
        let (pump, reader) = thread
            .join()
            .map_err(|panic| format!("an opener panicked: {panic:?}"))?;
        pumps += usize::from(pump);
        readers.push(reader);
    }
    assert_eq!(pumps, 1, "one native subscription per subject");
    assert_eq!(channels.readers(PHYSICAL), OPENERS);
    drop(readers);
    assert_eq!(channels.readers(PHYSICAL), 0);
    Ok(())
}

#[tokio::test]
async fn joiners_wait_for_the_openers_subscription_then_all_pass() -> TestResult {
    const JOINERS: usize = 16;
    let channels = Arc::new(Channels::new(8));
    let opened = channels.open(PHYSICAL);
    let pump = opened.pump.ok_or("the first reader opens the channel")?;
    let barrier = Arc::new(tokio::sync::Barrier::new(JOINERS + 1));
    let mut joiners = tokio::task::JoinSet::new();
    for _ in 0..JOINERS {
        let channels = Arc::clone(&channels);
        let barrier = Arc::clone(&barrier);
        joiners.spawn(async move {
            barrier.wait().await;
            let mut joined = channels.open(PHYSICAL);
            let queued = joined.subscribed.wait_for(|queued| *queued).await.is_ok();
            (joined.pump.is_none() && queued, joined.reader)
        });
    }
    barrier.wait().await;
    while channels.readers(PHYSICAL) < JOINERS + 1 {
        tokio::task::yield_now().await;
    }
    assert!(
        joiners.try_join_next().is_none(),
        "every joiner waits while the subscription is unqueued"
    );
    pump.subscribed.send_replace(true);
    let mut readers = Vec::new();
    while let Some(joined) = joiners.join_next().await {
        let (passed, reader) = joined?;
        assert!(
            passed,
            "each joiner shares the channel and passes once it is queued"
        );
        readers.push(reader);
    }
    assert_eq!(readers.len(), JOINERS);
    drop(pump);
    let mut late = channels.open(PHYSICAL);
    late.subscribed.wait_for(|queued| *queued).await?;
    Ok(())
}

#[tokio::test]
async fn joiners_fail_when_their_opener_gives_up() -> TestResult {
    let channels = Arc::new(Channels::new(8));
    let opened = channels.open(PHYSICAL);
    let mut first = channels.open(PHYSICAL);
    let mut second = channels.open(PHYSICAL);
    drop(opened.pump);
    for joined in [&mut first, &mut second] {
        let Err(source) = joined.subscribed.wait_for(|queued| *queued).await else {
            return Err("a joiner whose opener gave up must fail".into());
        };
        assert_eq!(crate::Error::from(source).reason(), "backend");
    }
    Ok(())
}

/// A native subscription that ends — its client gave up on the server —
/// stops the pump and ends the channel, so its readers see it close.
#[tokio::test]
async fn a_pump_whose_native_subscription_ends_closes_its_channel() -> TestResult {
    // Port 1 is reserved and unbound: one dial, then the client gives up and
    // every subscription it opened ends.
    let client = async_nats::ConnectOptions::new()
        .retry_on_initial_connect()
        .max_reconnects(1)
        .connect("nats://127.0.0.1:1")
        .await?;
    let native = client.subscribe(PHYSICAL).await?;
    let channels = Arc::new(Channels::new(8));
    let opened = channels.open(PHYSICAL);
    let Pump {
        sender, generation, ..
    } = opened.pump.ok_or("opened")?;
    let mut reader = opened.reader;

    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        crate::nats::hub::pump(
            native,
            sender,
            crate::nats::Reads::One(subject()?),
            Arc::clone(&channels),
            PHYSICAL.to_owned(),
            generation,
        ),
    )
    .await?;

    let Err(_) = reader.recv().await else {
        return Err("an ended pump closes its readers".into());
    };
    assert!(
        channels.open(PHYSICAL).pump.is_some(),
        "the ended channel is gone, so the next reader starts a pump"
    );
    Ok(())
}
