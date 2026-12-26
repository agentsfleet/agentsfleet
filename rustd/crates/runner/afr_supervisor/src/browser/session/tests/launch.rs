//! How Chromium is started, how its address is read from what it prints, and
//! what is recorded of a profile folder that stays.

#![expect(
    clippy::unwrap_used,
    reason = "a failed fixture step should fail the test"
)]

use af_core::test_util::trace::Capture;
use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER, Ending, Stream};
use afr_guest_client::{Events, Process, ProcessId, Spawn};
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use bytes::Bytes;

use crate::browser::guest;

use super::{Fixture, code, scripted_peer};

/// The port the scripted Chromium listens on.
pub(super) const PORT: u16 = 9_223;
/// What it prints once it listens there, after a line of its own.
pub(super) const READY: &str =
    "\nDevTools listening on ws://127.0.0.1:9223/devtools/browser/test\n";

pub(super) fn process(events: Events) -> Process {
    Process {
        id: ProcessId::new(1),
        events,
    }
}

pub(super) fn assert_launches_chromium_over(asked: &Spawn, profile: &str) {
    assert_eq!(
        asked.argv(),
        [
            BROWSER_EXECUTABLE,
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--disable-background-networking",
            "--disable-quic",
            "--no-proxy-server",
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=0",
            &format!("--user-data-dir={profile}"),
            "about:blank",
        ]
    );
    let env = asked.environment();
    assert_eq!(env.get("HOME").map(String::as_str), Some(profile));
    assert_eq!(
        env.get("CHROME_DEVEL_SANDBOX").map(String::as_str),
        Some(BROWSER_SANDBOX_HELPER)
    );
}

/// Chromium says much else on standard error before its address, and the
/// address may arrive in pieces.
#[tokio::test]
async fn the_address_is_found_after_any_amount_of_other_output() {
    let fixture = Fixture::new();
    let noise = "[12:00:00:ERROR:dbus/bus.cc:408] Failed to connect to the bus\n".repeat(4_000);
    for announced in [
        vec![noise.as_bytes(), READY.as_bytes()],
        vec![
            b"DevTools listening on ws://127.0",
            b".0.1:9223/devtools/browser/test\n",
        ],
        vec![b"no newline yet", READY.as_bytes(), b"more"],
    ] {
        let (client, server) = scripted_peer([]);
        *fixture.guest.route.lock() = Some((PORT, client));
        let (feed, events) = Events::keeping(1 << 20);
        feed.output(
            Stream::Stdout,
            Bytes::from_static(b"DevTools listening on ws://127.0.0.1:1/devtools/browser/no\n"),
        );
        for piece in announced {
            feed.output(Stream::Stderr, Bytes::copy_from_slice(piece));
        }
        let mut process = process(events);
        let peer = guest::connect(&fixture.guest, &mut process).await.unwrap();
        drop(peer);
        server.await.unwrap();
    }
}

/// Output its reader fell behind on is dropped from the middle; the address
/// after the gap is still found, and what stood before the gap is no part of it.
#[tokio::test]
async fn the_address_is_found_after_output_that_was_dropped() {
    let fixture = Fixture::new();
    let (client, server) = scripted_peer([]);
    *fixture.guest.route.lock() = Some((PORT, client));
    let (feed, events) = Events::keeping(100);
    feed.output(Stream::Stderr, Bytes::from(vec![b'x'; 1_000]));
    feed.output(Stream::Stderr, Bytes::from_static(READY.as_bytes()));
    let mut process = process(events);
    drop(guest::connect(&fixture.guest, &mut process).await.unwrap());
    server.await.unwrap();
}

#[test]
fn only_chromiums_own_announcement_names_an_address() {
    assert_eq!(
        guest::announced(READY.trim_start().as_bytes()),
        Some((PORT, "/devtools/browser/test".to_owned()))
    );
    for line in [
        b"\xff\n".as_slice(),
        b"\n",
        b"9223 /devtools/browser/test\n",
        b"[ERROR] DevTools listening on ws://127.0.0.1:9223/devtools/browser/test\n",
        b"DevTools listening on ws://0.0.0.0:9223/devtools/browser/test\n",
        b"DevTools listening on ws://127.0.0.1:9223\n",
        b"DevTools listening on ws://127.0.0.1:none/devtools/browser/test\n",
        b"DevTools listening on ws://127.0.0.1:70000/devtools/browser/test\n",
    ] {
        assert_eq!(guest::announced(line), None, "{line:?}");
    }
}

#[tokio::test]
async fn a_browser_that_ends_without_its_address_is_refused_before_dialing() {
    let fixture = Fixture::new();
    for (ending, exited) in [(Ending::Exited(1), true), (Ending::Interrupted, false)] {
        let (feed, events) = Events::channel();
        feed.output(Stream::Stderr, Bytes::from_static(b"DevTools listening on"));
        feed.end(ending, false);
        let mut process = process(events);
        let failure = guest::connect(&fixture.guest, &mut process)
            .await
            .unwrap_err();
        let (confirmed, refusal) = match failure {
            guest::ConnectFailure::Exited(refusal) => (true, refusal),
            guest::ConnectFailure::Running(refusal) => (false, refusal),
        };
        assert_eq!(confirmed, exited, "{ending:?}");
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(refusal.detail, "The browser closed before it was ready.");
    }
}

#[tokio::test]
async fn a_guest_without_a_port_route_refuses_the_browser_connection() {
    let (feed, events) = Events::channel();
    feed.output(Stream::Stderr, Bytes::from_static(READY.as_bytes()));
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

// Value: protects=an operator learns why a closed browser still holds memory;
// fails_when=the refusal is dropped, or a field that has no value is written;
// seam=the removal's own record, over a command refused and one that failed.
#[tokio::test]
async fn a_profile_folder_that_stays_is_recorded_with_its_reason() {
    for (processes, reason, ending) in [
        (vec![], true, None),
        (
            vec![ScriptedProcess::exits("", 1)],
            false,
            Some("Exited(1)"),
        ),
        (vec![ScriptedProcess::vanishes("")], false, None),
    ] {
        let records = Capture::install();

        guest::remove(&ScriptedGuest::new(processes), "/dev/shm/chromium-held").await;

        let record = records.only("browser_profile_remove_failed");
        assert_eq!(record.level, tracing::Level::WARN);
        assert_eq!(record.field("error_code"), Some("UZ-INTERNAL-003"));
        assert_eq!(record.field("reason").is_some(), reason, "{record:?}");
        assert_eq!(record.field("ending"), ending, "{record:?}");
    }
}
