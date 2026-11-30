#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::Arc;

use crate::error::ToolboxRefusal;
use crate::toolbox::testing::{Signer, facts, manifest_bytes, open};
use crate::toolbox::{Manifest, image_name};

/// An image, its download, and the manifest naming it.
pub(super) struct Release {
    pub(super) manifest: Manifest,
    pub(super) source: std::path::PathBuf,
}

/// Rewrites the published image at `path` in place, as rot or an edit would.
fn edit_in_place(path: &Path, bytes: Vec<u8>) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Image `n`, downloaded under `dir`.
pub(super) fn release(signer: &Signer, dir: &Path, n: u8) -> Release {
    let bytes = vec![n; 64];
    let source = dir.join(format!("download-{n}"));
    fs::write(&source, &bytes).unwrap();
    Release {
        manifest: signer.manifest(&bytes),
        source,
    }
}

/// A bad signature, a wrong length, the wrong architecture
/// and a half-written download are each refused, with its own code, before
/// anything is mounted.
#[test]
fn test_toolbox_verify_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let (toolboxes, recorder) = open(dir.path());
    let (signer, stranger) = (Signer::new(), Signer::new());
    let image = vec![7_u8; 64];
    let bytes = manifest_bytes(&facts(&image));
    let manifest = signer.manifest(&image);
    let staged = |download: Vec<u8>| {
        let source = dir.path().join("download");
        fs::write(&source, download).unwrap();
        toolboxes.verify(&manifest, &source).err()
    };
    let mut half = image;
    half.iter_mut().skip(32).for_each(|byte| *byte = 0);

    let refusals = [
        signer
            .release()
            .verify(&bytes, &stranger.sign(&bytes))
            .err(),
        staged(vec![7; 65]),
        signer
            .release()
            .on("amd64")
            .verify(&bytes, &signer.sign(&bytes))
            .err(),
        staged(half),
    ]
    .map(|refused| {
        let refused = refused?;
        refused.toolbox_refusal()
    });

    assert_eq!(
        refusals,
        [
            Some(ToolboxRefusal::Signature),
            Some(ToolboxRefusal::Length),
            Some(ToolboxRefusal::Architecture),
            Some(ToolboxRefusal::Digest),
        ]
    );
    assert!(recorder.mounted.lock().unwrap().is_empty(), "0 mounts");
    assert_eq!(toolboxes.digests(), [] as [String; 0]);
}

/// A held image is never unmounted, the current and previous
/// are kept, and a runner killed mid-stage verifies cleanly on restart.
#[test]
fn test_toolbox_holds_and_retention() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let [one, two, three, four] = [1, 2, 3, 4].map(|n| release(&signer, dir.path(), n));
    let partial = dir.path().join("images/.stage").join("killed.partial");
    fs::create_dir_all(partial.parent().unwrap()).unwrap();
    fs::write(&partial, b"half a copy").unwrap();
    let (toolboxes, recorder) = open(dir.path());
    assert!(
        !partial.exists(),
        "the restart swept the killed run's stage"
    );

    let first = toolboxes.verify(&one.manifest, &one.source).unwrap();
    let (run, slot) = (Arc::clone(&first), Arc::clone(&first));
    drop(first);
    toolboxes.verify(&two.manifest, &two.source).unwrap();
    toolboxes.verify(&three.manifest, &three.source).unwrap();
    drop(run);
    toolboxes.verify(&three.manifest, &three.source).unwrap();
    let held_by_the_slot = toolboxes.digests();
    drop(slot);
    toolboxes.verify(&three.manifest, &three.source).unwrap();
    let after_the_last_hold = recorder.unmounted.lock().unwrap().clone();
    toolboxes.verify(&four.manifest, &four.source).unwrap();

    let digest = |release: &Release| release.manifest.sha256().to_owned();
    assert_eq!(
        held_by_the_slot,
        [digest(&one), digest(&two), digest(&three)],
        "two holds, one released: still mounted"
    );
    assert_eq!(
        after_the_last_hold,
        [digest(&one)],
        "the last hold gone, the image goes at the next verification"
    );
    assert_eq!(
        *recorder.unmounted.lock().unwrap(),
        [digest(&one), digest(&two)],
        "a fourth image: the oldest unheld goes"
    );
    assert_eq!(toolboxes.digests(), [digest(&three), digest(&four)]);
    let images = dir.path().join("images");
    assert!(!images.join(image_name(&digest(&one))).exists());
    assert!(images.join(image_name(&digest(&four))).exists());
    assert!(
        fs::read_dir(images.join(".stage"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn should_verify_a_published_image_without_staging_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let one = release(&signer, dir.path(), 1);
    let (toolboxes, recorder) = open(dir.path());
    let first = toolboxes.verify(&one.manifest, &one.source).unwrap();
    fs::remove_file(&one.source).unwrap();

    let again = toolboxes
        .verify(&one.manifest, &dir.path().join("gone"))
        .unwrap();

    assert!(
        Arc::ptr_eq(&first, &again),
        "the verified image, not a second"
    );
    assert_eq!(recorder.mounted.lock().unwrap().len(), 1);
}

/// A published image that is no longer the manifest's, rotted or edited in
/// place, is removed and staged again from the download, once; it does not
/// refuse every later verification of its release.
#[test]
fn should_stage_again_a_published_image_that_is_not_the_manifests() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let one = release(&signer, dir.path(), 1);
    let (toolboxes, recorder) = open(dir.path());
    toolboxes.verify(&one.manifest, &one.source).unwrap();
    toolboxes.close().unwrap();
    let published = dir
        .path()
        .join("images")
        .join(image_name(one.manifest.sha256()));
    edit_in_place(&published, vec![9_u8; 64]);

    toolboxes.verify(&one.manifest, &one.source).unwrap();

    assert_eq!(fs::read(&published).unwrap(), vec![1_u8; 64]);
    assert_eq!(recorder.mounted.lock().unwrap().len(), 2);
    fs::write(&one.source, vec![9_u8; 64]).unwrap();
    toolboxes.close().unwrap();
    edit_in_place(&published, vec![9_u8; 64]);
    assert_eq!(
        toolboxes
            .verify(&one.manifest, &one.source)
            .unwrap_err()
            .toolbox_refusal(),
        Some(ToolboxRefusal::Digest),
        "a download that is not the image either is refused, once"
    );
}

/// A restart of the same release mounts the image the last start published,
/// without its download: closing unmounts and keeps the file.
#[test]
fn should_verify_after_a_restart_without_copying_again() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let one = release(&signer, dir.path(), 1);
    let (toolboxes, _recorder) = open(dir.path());
    toolboxes.verify(&one.manifest, &one.source).unwrap();
    toolboxes.close().unwrap();
    fs::remove_file(&one.source).unwrap();

    let (restarted, recorder) = open(dir.path());
    restarted
        .verify(&one.manifest, &dir.path().join("gone"))
        .unwrap();

    assert_eq!(
        recorder.mounted.lock().unwrap().len(),
        1,
        "mounted in place"
    );
    assert_eq!(restarted.digests(), [one.manifest.sha256()]);
}

/// A start that verifies a new release removes the image an earlier start kept
/// for the old one, so kept files never pile up across deploys.
#[test]
fn should_remove_an_image_no_verified_release_names() {
    let dir = tempfile::tempdir().unwrap();
    let signer = Signer::new();
    let [one, two] = [1, 2].map(|n| release(&signer, dir.path(), n));
    let (toolboxes, _recorder) = open(dir.path());
    toolboxes.verify(&one.manifest, &one.source).unwrap();
    toolboxes.close().unwrap();

    let (restarted, _recorder) = open(dir.path());
    restarted.verify(&two.manifest, &two.source).unwrap();

    let images = dir.path().join("images");
    assert!(!images.join(image_name(one.manifest.sha256())).exists());
    assert!(images.join(image_name(two.manifest.sha256())).exists());
}
