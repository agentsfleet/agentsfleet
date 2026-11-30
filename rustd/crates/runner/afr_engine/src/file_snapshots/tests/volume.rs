//! A guest volume's hold on the tenant leaf: kept until a thaw succeeds.

use super::guest::{Fault, Guest};
use crate::engine::volume::WorkspaceVolume as _;
use crate::file_snapshots::GuestVolume;

/// A resume whose thaw failed leaves the leaf held as far as the volume
/// knows, so the next resume thaws it; once one has, a resume asks nothing.
#[tokio::test]
async fn a_resume_whose_thaw_failed_thaws_when_asked_again() {
    let guest = Guest {
        fault: Fault::ThawFailsOnce,
        ..Guest::default()
    };
    let spools = tempfile::tempdir().unwrap();
    let volume = GuestVolume::new(&guest, spools.path());

    volume.pause().await.unwrap();
    let failed = volume.resume().await;
    let retried = volume.resume().await;
    let after = volume.resume().await;

    assert!(failed.is_err());
    assert!(retried.is_ok() && after.is_ok(), "{retried:?} {after:?}");
    let held = guest.held();
    assert_eq!(
        (held.frozen, held.thaws_refused, held.thawed),
        (1, 1, 1),
        "one freeze, one refused thaw, one thaw"
    );
}
