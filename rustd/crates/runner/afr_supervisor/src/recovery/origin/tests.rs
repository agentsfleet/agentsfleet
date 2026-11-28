//! An origin's pin is renewed before it ends, a refused renewal ends every
//! later read, and a pin nothing reads under is released.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use af_chunk_store::{BlockMap, ChunkSource as _};
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::CheckpointPin;

use super::{Mapped, Object, Origin, Reader};
use crate::recovery::{RENEW_WITHIN, Transfers};
use crate::{Result, error};

const CHECKPOINT: &str = "0198f0c2-7a3e-7c1d-9b2e-000000000041";
const PIN: &str = "0198f0c2-7a3e-7c1d-9b2e-000000000042";

/// A reader that counts its renewals, refuses them once told to, and
/// remembers its release.
#[derive(Debug, Default)]
struct Scripted {
    renewals: AtomicU64,
    refuses: AtomicBool,
    released: AtomicBool,
}

#[async_trait::async_trait]
impl Reader for Arc<Scripted> {
    async fn authorize(&self, _object: &str) -> Result<Object> {
        Err(error::config("no bucket in this test"))
    }

    async fn renew(&self, pin: &CheckpointPin) -> Result<CheckpointPin> {
        self.renewals.fetch_add(1, Ordering::SeqCst);
        if self.refuses.load(Ordering::SeqCst) {
            return Err(error::config("the fence moved"));
        }
        // A reader's renewal moves both of its deadlines on.
        Ok(pin_ending_in(2 * RENEW_WITHIN, pin.resource_version + 1))
    }

    async fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
    }
}

fn pin_ending_in(left: Duration, resource_version: u64) -> CheckpointPin {
    let ends = clock::now() + left;
    CheckpointPin {
        id: PIN.to_owned(),
        resource_version,
        operation_deadline: ends,
        expires_at: ends,
    }
}

fn origin(reader: &Arc<Scripted>, left: Duration) -> Arc<Origin<Arc<Scripted>>> {
    let mapped = Mapped {
        checkpoint: Uuid7::parse(CHECKPOINT).unwrap(),
        generation: 7,
        map: BlockMap::default(),
        pin: pin_ending_in(left, 1),
        transfers: Transfers::new().unwrap(),
        workspace: Uuid7::parse(CHECKPOINT).unwrap(),
    };
    Origin::new(mapped, Arc::clone(reader))
}

/// A pin with more than the renewal margin left is read under as it is;
/// one within the margin is renewed first, and is then good for longer.
#[tokio::test]
async fn a_pin_near_its_end_is_renewed_before_it_is_read_under() {
    let reader = Arc::new(Scripted::default());
    let fresh = origin(&reader, 2 * RENEW_WITHIN);
    fresh.live().await.unwrap();
    assert_eq!(reader.renewals.load(Ordering::SeqCst), 0);

    let ending = origin(&reader, RENEW_WITHIN / 2);
    ending.live().await.unwrap();
    ending.live().await.unwrap();

    assert_eq!(reader.renewals.load(Ordering::SeqCst), 1, "renewed once");
    assert_eq!(ending.pin.lock().await.resource_version, 2);
}

/// A renewal the daemon refuses, as it does once the run's fence moved,
/// ends the origin: every later read is refused before anything is
/// authorized or fetched, so the volume that reads it ends closed.
#[tokio::test]
async fn a_refused_renewal_ends_every_later_read() {
    let reader = Arc::new(Scripted::default());
    reader.refuses.store(true, Ordering::SeqCst);
    let ending = origin(&reader, RENEW_WITHIN / 2);

    let refused = ending.read("0198f0c2-7a3e-7c1d-9b2e-000000000043").await;
    let again = ending.read("0198f0c2-7a3e-7c1d-9b2e-000000000043").await;

    refused.unwrap_err();
    again.unwrap_err();
    assert_eq!(
        reader.renewals.load(Ordering::SeqCst),
        1,
        "an ended origin asks the daemon nothing more"
    );
}

/// An origin answers for its own generation's map alone, and holds no tree
/// of files.
#[tokio::test]
async fn an_origin_maps_its_own_generation_only() {
    let reader = Arc::new(Scripted::default());
    let held = origin(&reader, 2 * RENEW_WITHIN);
    let own = Uuid7::parse(CHECKPOINT).unwrap();
    let other = Uuid7::parse(PIN).unwrap();

    assert_eq!(held.blocks(&own).await.unwrap().generation, 7);
    held.blocks(&other).await.unwrap_err();
    held.tree(&own).await.unwrap_err();
}

/// While a volume holds the origin its pin is renewed as it comes due; once
/// nothing holds it, the pin is released.
#[tokio::test(start_paused = true)]
async fn a_kept_pin_is_renewed_while_held_and_released_after() {
    let reader = Arc::new(Scripted::default());
    let held = origin(&reader, RENEW_WITHIN / 2);
    Origin::keep(&held);

    tokio::time::sleep(RENEW_WITHIN).await;
    assert!(
        reader.renewals.load(Ordering::SeqCst) >= 1,
        "renewed while held"
    );
    assert!(!reader.released.load(Ordering::SeqCst));

    drop(held);
    tokio::time::sleep(3 * RENEW_WITHIN).await;
    assert!(
        reader.released.load(Ordering::SeqCst),
        "released once dropped"
    );
}
