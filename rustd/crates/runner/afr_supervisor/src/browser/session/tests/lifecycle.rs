//! The run starts a browser on demand and reaps its process before capture.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a failed fixture step should fail the test"
)]

use af_core::test_util::trace::Capture;
use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER, Ending, Stream};
use afr_guest_client::{AgentSlot, AgentSource, Events, Process, ProcessId, Unavailable};
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use bytes::Bytes;
use guffbolt::tools::browser::{Action, Browser};

use crate::browser::{Held, RunBrowser, guest};

use super::{FIRST, Fixture, SECOND, Step, code, open_page, scripted_peer, snapshot, startup};

const PORT: u32 = 9_223;
const READY: &str = "9223 /devtools/browser/test\n";

fn browser<'a>(fixture: &'a Fixture, source: &'a dyn AgentSource) -> RunBrowser<'a> {
    RunBrowser::new(
        source,
        &fixture.resolver,
        &fixture.policy,
        &fixture.mint,
        "browser-test",
    )
}

#[tokio::test]
async fn artifact_capture_keeps_only_the_latest_image_and_consumes_it_once() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::stays_open(READY)]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let steps =
        startup()
            .into_iter()
            .chain(open_page(FIRST, "Page"))
            .chain(["Zmlyc3Q=", "c2Vjb25k"].map(|data| {
                Step::reply("Page.captureScreenshot", serde_json::json!({"data":data}))
                    .on_session(super::TAB)
            }));
    let (client, peer) = scripted_peer(steps);
    *fixture.guest.route.lock() = Some((PORT, client));
    browser.open(FIRST).await.unwrap();
    assert_eq!(browser.screenshot().await.unwrap().as_ref(), b"first");
    assert_eq!(browser.screenshot().await.unwrap().as_ref(), b"second");
    let debug = format!("{:?}", *browser.held.lock().await);
    assert!(debug.contains("has_capture: true"));
    assert!(!debug.contains("second"));
    assert_eq!(browser.capture().await.unwrap().as_ref(), b"second");
    assert!(browser.capture().await.is_none());
    assert!(browser.close().await);
    peer.await.unwrap();
}

#[tokio::test]
async fn starting_over_reaps_the_disconnected_browser_before_opening_another() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([
        ScriptedProcess::stays_open(READY),
        ScriptedProcess::stays_open(READY),
    ]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let first = startup()
        .into_iter()
        .chain(open_page(FIRST, "First launch"))
        .chain(snapshot(FIRST, "Reading"))
        .chain(open_page(SECOND, "Same browser"))
        .chain([Step::disconnect("Page.captureScreenshot")]);
    let (client, first_peer) = scripted_peer(first);
    *fixture.guest.route.lock() = Some((PORT, client));

    let opened = browser.open(FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("First launch"));
    let requests = fixture.guest.processes.spawned();
    assert_eq!(requests.len(), 1);
    let argv = requests.first().unwrap().argv();
    assert_eq!(&argv[..3], ["/usr/bin/python3", "-I", "-c"]);
    assert_eq!(&argv[4..], [BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER]);
    let read = browser.act(Action::Read { find: None }).await.unwrap();
    assert_eq!(read.source.title.as_deref(), Some("Reading"));
    let opened = browser.open(SECOND).await.unwrap();
    assert_eq!(opened.source.url, SECOND);
    assert_eq!(fixture.guest.processes.spawned().len(), 1);
    let refused = browser.screenshot().await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    first_peer.await.unwrap();

    let second = startup()
        .into_iter()
        .chain(open_page(FIRST, "Second launch"));
    let (client, second_peer) = scripted_peer(second);
    *fixture.guest.route.lock() = Some((PORT, client));
    let opened = browser.open(FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("Second launch"));
    assert_eq!(fixture.guest.processes.spawned().len(), 2);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
    assert!(browser.close().await);
    assert_eq!(
        fixture.guest.processes.killed(),
        [ProcessId::new(1), ProcessId::new(2)]
    );
    assert!(browser.close().await);
    second_peer.await.unwrap();
}

#[tokio::test]
async fn input_without_an_open_page_never_launches_the_browser() {
    let fixture = Fixture::new();
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    for action in [
        Action::Click {
            target: "old/e1".into(),
        },
        Action::Type {
            target: "old/e1".into(),
            text: "hello".into(),
            submit: false,
        },
    ] {
        let refusal = browser.act(action).await.unwrap_err();
        assert_eq!(refusal.code, code::STALE_REF);
        assert!(refusal.detail.contains("old/e1"));
    }
    let refused = browser.act(Action::Back).await.unwrap_err();
    assert_eq!(refused.code, code::INVALID_ARGUMENTS);
    let refused = browser.screenshot().await.unwrap_err();
    assert_eq!(refused.code, code::INVALID_ARGUMENTS);
    assert_eq!(refused.detail, "Open a page in the browser first.");
    let spawned = fixture.guest.processes.spawned();
    assert!(
        spawned.is_empty(),
        "a page-free operation launched a browser: {spawned:?}"
    );
    assert!(browser.close().await);
}

#[tokio::test]
async fn a_browser_without_a_guest_reports_that_the_sandbox_is_unavailable() {
    let fixture = Fixture::new();
    let slot = AgentSlot::unavailable(Unavailable::Prepare);
    let refused = browser(&fixture, &slot).open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser's sandbox is unavailable.");
}

#[tokio::test]
async fn an_unconfirmed_browser_launch_never_authorizes_capture_or_a_second_launch() {
    let capture = Capture::install();
    let fixture = Fixture::new();
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(
        refused.detail,
        "The browser could not start in this sandbox."
    );
    assert!(!browser.close().await);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(
        refused.detail,
        "The previous browser process has not exited."
    );
    assert_eq!(fixture.guest.processes.spawned().len(), 1);
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("code").is_some())
    );
}

#[tokio::test(start_paused = true)]
async fn a_launch_that_never_announces_a_port_times_out_and_is_reaped() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::TIMED_OUT);
    assert_eq!(refused.detail, "The browser did not become ready.");
    assert!(browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn a_missing_process_ending_cannot_authorize_final_capture() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::vanishes("")]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser closed before it was ready.");
    assert!(!browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
}

fn process(events: Events) -> Process {
    Process {
        id: ProcessId::new(1),
        events,
    }
}

#[tokio::test]
async fn an_interrupted_browser_launch_cannot_authorize_final_capture() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::ends("", Ending::Interrupted)]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);

    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser closed before it was ready.");
    assert!(!browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn cleanup_refuses_an_interrupted_process_ending() {
    let guest = ScriptedGuest::default();
    let (feed, events) = Events::channel();
    feed.end(Ending::Interrupted, false);
    let mut held = Held {
        process: Some(process(events)),
        ..Held::default()
    };
    assert!(!held.reap(&guest).await);
    assert!(held.process.is_some());
    assert_eq!(guest.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn cleanup_reads_past_stdout_until_it_receives_the_process_ending() {
    let guest = ScriptedGuest::default();
    let (feed, events) = Events::channel();
    feed.output(Stream::Stdout, Bytes::from_static(b"final output\n"));
    feed.end(Ending::Exited(0), false);
    let mut held = Held {
        process: Some(process(events)),
        ..Held::default()
    };
    assert!(held.reap(&guest).await);
    assert!(held.process.is_none());
    assert_eq!(guest.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn the_port_announcement_accepts_stdout_chunks_and_ignores_stderr() {
    let fixture = Fixture::new();
    let (client, server) = scripted_peer([]);
    *fixture.guest.route.lock() = Some((PORT, client));
    let (feed, events) = Events::channel();
    feed.output(Stream::Stderr, Bytes::from_static(b"Chromium startup\n"));
    feed.output(Stream::Stdout, Bytes::from_static(b"9223 /devtools/"));
    feed.output(Stream::Stdout, Bytes::from_static(b"browser/test\n"));
    let mut process = process(events);
    let peer = guest::connect(&fixture.guest, &mut process).await.unwrap();
    drop(peer);
    server.await.unwrap();
}

#[tokio::test]
async fn an_early_confirmed_exit_still_authorizes_final_capture_and_relaunch() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([
        ScriptedProcess::exits("", 133),
        ScriptedProcess::stays_open(READY),
    ]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);

    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser closed before it was ready.");
    assert!(browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), []);

    let (client, server) =
        scripted_peer(startup().into_iter().chain(open_page(FIRST, "Recovered")));
    *fixture.guest.route.lock() = Some((PORT, client));
    let opened = browser.open(FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("Recovered"));
    assert!(browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(2)]);
    server.await.unwrap();
}

#[tokio::test]
async fn bad_announcements_and_an_early_exit_are_refused_before_dialing() {
    let fixture = Fixture::new();
    for (output, expect_exited) in [
        (b"\xff\n".as_slice(), false),
        (b"9223\n", false),
        (b"none /devtools/browser/test\n", false),
        (b"", true),
    ] {
        let (feed, events) = Events::channel();
        feed.output(Stream::Stdout, Bytes::from_static(output));
        feed.end(Ending::Exited(1), false);
        let mut process = process(events);
        let failure = guest::connect(&fixture.guest, &mut process)
            .await
            .unwrap_err();
        let (exited, refusal) = match failure {
            guest::ConnectFailure::Exited(refusal) => (true, refusal),
            guest::ConnectFailure::Running(refusal) => (false, refusal),
        };
        assert_eq!(exited, expect_exited, "output={output:?}");
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(refusal.detail, "The browser closed before it was ready.");
    }
    let (feed, events) = Events::channel();
    feed.output(Stream::Stdout, Bytes::from(vec![b'x'; 5_000]));
    let mut oversized = process(events);
    assert!(matches!(
        guest::connect(&fixture.guest, &mut oversized).await,
        Err(guest::ConnectFailure::Running(refusal)) if refusal.code == code::BROWSER_UNAVAILABLE
    ));

    let (feed, events) = Events::keeping(4);
    feed.output(Stream::Stderr, Bytes::from_static(b"1234567890abcdef"));
    let mut omitted = process(events);
    assert!(matches!(
        guest::connect(&fixture.guest, &mut omitted).await,
        Err(guest::ConnectFailure::Running(refusal)) if refusal.code == code::BROWSER_UNAVAILABLE
    ));
}

#[tokio::test]
async fn a_guest_without_a_port_route_refuses_the_browser_connection() {
    let (feed, events) = Events::channel();
    feed.output(Stream::Stdout, Bytes::from_static(READY.as_bytes()));
    let mut process = process(events);
    let failure = guest::connect(&ScriptedGuest::default(), &mut process)
        .await
        .unwrap_err();
    let (exited, refusal) = match failure {
        guest::ConnectFailure::Exited(refusal) => (true, refusal),
        guest::ConnectFailure::Running(refusal) => (false, refusal),
    };
    assert!(!exited);
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refusal.detail, "The browser connection did not open.");
}
