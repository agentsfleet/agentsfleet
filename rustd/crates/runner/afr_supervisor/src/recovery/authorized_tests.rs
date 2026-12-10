//! Authorization batches run ahead of the read windows and refresh links
//! that would expire inside one read.

use super::{Authorized, READ_MARGIN};
use crate::recovery::Object;
use af_wire::durable_task::{
    CHECKPOINT_BATCH, CheckpointCipher, CheckpointObject, CheckpointObjectStatus,
    CheckpointPlaintext, CheckpointTransfer,
};
use std::collections::BTreeMap;

fn id(n: usize) -> String {
    format!("object-{n:05}")
}

fn object(id: &str, expires_at: jiff::Timestamp) -> Object {
    Object::from(CheckpointObject {
        object_id: id.to_owned(),
        repository: "acme/widgets".to_owned(),
        plaintext: CheckpointPlaintext {
            sha256: String::new(),
            size: 0,
            kind: "file".to_owned(),
        },
        status: CheckpointObjectStatus::Reused,
        cipher: CheckpointCipher::Plain,
        nonce: None,
        data_key: None,
        ciphertext_sha256: None,
        ciphertext_length: None,
        transfer: Some(CheckpointTransfer {
            url: "https://bucket.example/object".to_owned(),
            headers: BTreeMap::new(),
            expires_at,
        }),
    })
}

fn granted(ids: &[String], expires_at: jiff::Timestamp) -> Vec<Object> {
    ids.iter().map(|id| object(id, expires_at)).collect()
}

#[test]
fn six_hundred_objects_take_three_authorizations_in_windows_of_eight() -> crate::Result<()> {
    let now = jiff::Timestamp::UNIX_EPOCH + jiff::SignedDuration::from_hours(1);
    let link = now + jiff::SignedDuration::from_mins(5);
    let order: Vec<String> = (0..600).map(id).collect();
    let mut authorized = Authorized::default();
    authorized.expect(order.clone());
    let mut requests = Vec::new();
    for window in order.chunks(af_chunk_store::READ_WINDOW) {
        let wanted = authorized.wanted(window, now);
        if !wanted.is_empty() {
            assert!(wanted.len() <= CHECKPOINT_BATCH, "one batch per request");
            authorized.hold(granted(&wanted, link));
            requests.push(wanted.len());
        }
        let taken = authorized
            .take(window)
            .ok_or_else(|| crate::error::config("every link is held"))?;
        assert_eq!(taken.len(), window.len());
        assert!(
            authorized.held() <= CHECKPOINT_BATCH,
            "links held stay within a batch"
        );
    }
    assert_eq!(requests, vec![256, 256, 88]);
    Ok(())
}

#[test]
fn a_link_expiring_within_one_read_is_authorized_again() -> crate::Result<()> {
    let missing = || crate::error::config("a window the test declared");
    let now = jiff::Timestamp::UNIX_EPOCH + jiff::SignedDuration::from_hours(1);
    let order: Vec<String> = (0..16).map(id).collect();
    let mut authorized = Authorized::default();
    authorized.expect(order.clone());
    let first = order.get(..8).ok_or_else(missing)?;
    let wanted = authorized.wanted(first, now);
    assert_eq!(wanted.len(), 16, "the window and what follows");
    authorized.hold(granted(&wanted, now + jiff::SignedDuration::from_mins(5)));
    authorized.take(first).ok_or_else(missing)?;

    // Four minutes later the second window's links have one minute left:
    // no longer than one read may take, so they are fetched again.
    let later = now + jiff::SignedDuration::from_mins(4);
    let second = order.get(8..).ok_or_else(missing)?;
    assert_eq!(
        af_core::clock::elapsed(later, now + jiff::SignedDuration::from_mins(5)),
        READ_MARGIN
    );
    assert_eq!(authorized.wanted(second, later), second.to_vec());

    // Three minutes in they still outlive a read, and nothing is asked for.
    let mut fresh = Authorized::default();
    fresh.expect(order.clone());
    let wanted = fresh.wanted(first, now);
    fresh.hold(granted(&wanted, now + jiff::SignedDuration::from_mins(5)));
    fresh.take(first).ok_or_else(missing)?;
    let sooner = now + jiff::SignedDuration::from_mins(3);
    assert_eq!(fresh.wanted(second, sooner), Vec::<String>::new());
    Ok(())
}

#[test]
fn a_repeated_object_is_taken_once_and_an_absent_one_is_refused() {
    let now = jiff::Timestamp::UNIX_EPOCH + jiff::SignedDuration::from_hours(1);
    let mut authorized = Authorized::default();
    let window = vec![id(1), id(1), id(2)];
    let wanted = authorized.wanted(&window, now);
    assert_eq!(
        wanted,
        vec![id(1), id(2)],
        "without a declared order, only the window"
    );
    authorized.hold(granted(&wanted, now + jiff::SignedDuration::from_mins(5)));
    assert_eq!(authorized.take(&window).map(|taken| taken.len()), Some(2));
    assert!(authorized.take(&[id(3)]).is_none());
}
