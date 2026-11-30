//! A toolbox image's unmount: refused by the kernel, raced by a removal, and
//! done when a host's guard drops or closes.

#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::fs;
use std::sync::atomic::Ordering;

use af_core::test_util::trace::Capture;

use super::tests::release;
use crate::toolbox::testing::{Signer, open};
use crate::toolbox::{MountedToolboxes, image_name};

#[test]
fn should_keep_an_image_whose_unmount_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let [one, two, three] = [1, 2, 3].map(|n| release(&signer, dir.path(), n));
    let (toolboxes, recorder) = open(dir.path());
    toolboxes.verify(&one.manifest, &one.source).unwrap();
    toolboxes.verify(&two.manifest, &two.source).unwrap();
    recorder.refuse_unmounts.store(true, Ordering::SeqCst);
    let capture = Capture::install();

    toolboxes.verify(&three.manifest, &three.source).unwrap();

    let refused = capture.only("sandbox_toolbox_release_failed");
    assert!(
        refused
            .field("reason")
            .is_some_and(|reason| reason.contains("busy")),
        "the unmount's refusal"
    );
    assert_eq!(
        toolboxes.digests().len(),
        3,
        "the new release is verified, and nothing is forgotten"
    );
    toolboxes.close().unwrap_err();
    assert_eq!(
        toolboxes.digests().len(),
        3,
        "a close the kernel refuses forgets nothing"
    );
    recorder.refuse_unmounts.store(false, Ordering::SeqCst);
    toolboxes.verify(&three.manifest, &three.source).unwrap();
    assert_eq!(
        toolboxes.digests(),
        [two.manifest.sha256(), three.manifest.sha256()],
        "the next verification lets the oldest go"
    );
    toolboxes.close().unwrap();
    assert_eq!(toolboxes.digests(), [] as [String; 0]);
}

#[test]
fn should_release_an_image_already_removed_and_keep_one_it_cannot_remove() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let [one, two, three, four] = [1, 2, 3, 4].map(|n| release(&signer, dir.path(), n));
    let (toolboxes, recorder) = open(dir.path());
    let images = dir.path().join("images");
    let held = [&one, &two, &three].map(|release| {
        toolboxes
            .verify(&release.manifest, &release.source)
            .unwrap()
    });
    fs::remove_file(images.join(image_name(one.manifest.sha256()))).unwrap();
    let stuck = images.join(image_name(two.manifest.sha256()));
    fs::remove_file(&stuck).unwrap();
    fs::create_dir(&stuck).unwrap();
    fs::write(stuck.join("in the way"), b"").unwrap();
    drop(held);
    let capture = Capture::install();

    toolboxes.verify(&four.manifest, &four.source).unwrap();

    capture
        .only("sandbox_toolbox_release_failed")
        .assert_uncoded_reason();
    assert_eq!(
        *recorder.unmounted.lock().unwrap(),
        [one.manifest.sha256()],
        "an image already gone is released; one whose file stays is not unmounted"
    );
    assert_eq!(
        toolboxes.digests(),
        [
            two.manifest.sha256(),
            three.manifest.sha256(),
            four.manifest.sha256()
        ],
        "the one whose image would not go stays verified"
    );
}

/// Images still verified when a host's guard drops are unmounted, and one the
/// kernel will not unmount is logged and left mounted.
#[test]
fn should_unmount_on_drop_and_log_an_image_that_stays() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let [one, two] = [1, 2].map(|n| release(&signer, dir.path(), n));
    let (closing, closed_by) = open(&dir.path().join("closing"));
    closing.verify(&one.manifest, &one.source).unwrap();
    let (stuck, stuck_by) = open(&dir.path().join("stuck"));
    stuck.verify(&two.manifest, &two.source).unwrap();
    stuck_by.refuse_unmounts.store(true, Ordering::SeqCst);
    let capture = Capture::install();

    drop(MountedToolboxes::from(closing));
    drop(MountedToolboxes::from(stuck));

    assert_eq!(
        *closed_by.unmounted.lock().unwrap(),
        [one.manifest.sha256()]
    );
    assert!(stuck_by.unmounted.lock().unwrap().is_empty());
    let stayed = capture.only("sandbox_toolbox_unmount_failed");
    assert!(
        stayed
            .field("reason")
            .is_some_and(|reason| reason.contains("busy"))
    );
}

/// A host's guard closed on purpose unmounts every image once, so its drop
/// has nothing left to unmount or log.
#[test]
fn should_unmount_once_when_the_guard_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let one = release(&signer, dir.path(), 1);
    let (toolboxes, recorder) = open(dir.path());
    toolboxes.verify(&one.manifest, &one.source).unwrap();
    let capture = Capture::install();

    MountedToolboxes::from(toolboxes).close().unwrap();

    assert_eq!(*recorder.unmounted.lock().unwrap(), [one.manifest.sha256()]);
    assert!(
        capture
            .events()
            .iter()
            .all(|event| event.field("event") != Some("sandbox_toolbox_unmount_failed"))
    );
}
