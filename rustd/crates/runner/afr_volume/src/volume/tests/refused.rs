//! A chunk that cannot be read ends the volume closed, and serves no byte.

use std::sync::Arc;

use af_chunk_store::{BLOCK_BYTES, BlockMap, ChunkSource};
use af_core::error_code::{RUN_CHECKPOINT_INCOMPATIBLE, RUN_CHECKPOINT_UNAVAILABLE};
use af_core::test_util::trace::Capture;

use super::sources::{Scripted, Sealed};
use super::{CHUNKS, Disk, filled, fresh, one};

/// The event a refused chunk is logged under.
const REFUSED: &str = "checkpoint_chunk_refused";

/// One flipped ciphertext byte fails the read: the buffer keeps what it
/// held, the refusal is logged naming the object and the check, and the
/// volume serves and saves nothing more.
#[test]
fn a_tampered_chunk_fails_its_read_and_serves_no_byte() {
    let capture = Capture::install();
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let secret = source.store(&filled(0x5E));
    let untouched = source.store(&filled(0x11));
    let map: BlockMap = [(2, secret.clone()), (3, untouched)].into_iter().collect();
    disk.restore(map, Arc::<Sealed>::clone(&source));
    source.tamper(&secret);

    let mut served = [0xEE_u8; 64];
    let refused = disk
        .volume
        .read(2 * BLOCK_BYTES + 100, &mut served)
        .unwrap_err();

    assert_eq!(
        served, [0xEE; 64],
        "no byte of the chunk reaches the device"
    );
    assert_eq!(refused.code(), RUN_CHECKPOINT_INCOMPATIBLE);
    assert!(disk.volume.ended(), "the volume ends closed");
    let logged = capture.only(REFUSED);
    assert_eq!(logged.field("object_id"), Some(secret.as_str()));
    assert_eq!(logged.field("check"), Some("ciphertext"));
    assert_eq!(
        logged.field("error_code"),
        Some(RUN_CHECKPOINT_INCOMPATIBLE.as_str())
    );
    // Ended closed: a chunk that would read is refused too, as is a write,
    // a flush, a fill and a save.
    let closed = disk.volume.read(3 * BLOCK_BYTES, &mut served).unwrap_err();
    assert!(closed.is_closed(), "{closed}");
    assert_eq!(closed.code(), RUN_CHECKPOINT_INCOMPATIBLE);
    assert!(disk.volume.write(0, b"x").unwrap_err().is_closed());
    assert!(disk.volume.flush().unwrap_err().is_closed());
    assert!(
        disk.runtime
            .block_on(disk.volume.fill())
            .unwrap_err()
            .is_closed()
    );
    assert!(disk.volume.switch(None).unwrap_err().is_closed());
    assert_eq!(source.reads(), 1, "nothing more is fetched");
    assert_eq!(disk.volume.counted().fetched, 0);
}

/// A source that stops answering, as a custody whose pin was refused does,
/// ends reads the same way: no stale byte is served, and the refusal names
/// the source.
#[test]
fn a_source_that_stops_answering_ends_reads_closed() {
    let capture = Capture::install();
    let disk = Disk::new();
    let object = fresh().to_string();
    let source: Arc<dyn ChunkSource> = Arc::new(Scripted::answering(&object, Err(())));
    disk.volume.write(BLOCK_BYTES, &filled(0xAA)).unwrap();
    disk.restore(one(1, object), source);

    let mut served = [0xEE_u8; 8];
    let refused = disk.volume.read(BLOCK_BYTES, &mut served).unwrap_err();
    let filling = disk.runtime.block_on(disk.volume.fill()).unwrap_err();

    assert_eq!(
        served, [0xEE; 8],
        "what the cache held before is not served"
    );
    assert_eq!(refused.code(), RUN_CHECKPOINT_UNAVAILABLE);
    assert!(disk.volume.ended() && filling.is_closed());
    assert_eq!(capture.only(REFUSED).field("check"), Some("source"));
}

/// A fill that meets a refused chunk ends the volume closed as a read does.
#[test]
fn a_fill_that_meets_a_refused_chunk_ends_the_volume_closed() {
    let capture = Capture::install();
    let disk = Disk::new();
    let object = fresh().to_string();
    let source: Arc<dyn ChunkSource> = Arc::new(Scripted::answering(&object, Err(())));
    disk.restore(one(4, object), source);

    let refused = disk.runtime.block_on(disk.volume.fill()).unwrap_err();

    assert_eq!(refused.code(), RUN_CHECKPOINT_UNAVAILABLE);
    assert!(disk.volume.ended());
    assert_eq!(capture.only(REFUSED).field("check"), Some("source"));
}

/// A chunk that passed its source's check but is not the length of its
/// place is no chunk of this volume: it is refused naming its length.
#[test]
fn a_chunk_of_another_length_ends_the_volume_closed() {
    let capture = Capture::install();
    let disk = Disk::new();
    let object = fresh().to_string();
    let short = Scripted::answering(&object, Ok(vec![7; 512]));
    disk.restore(one(0, object), Arc::new(short));

    let mut served = [0xEE_u8; 8];
    let refused = disk.volume.read(0, &mut served).unwrap_err();

    assert!(refused.is_closed());
    assert_eq!(served, [0xEE; 8]);
    assert_eq!(capture.only(REFUSED).field("check"), Some("length"));
}

/// A generation that names a chunk past the volume is refused before
/// anything is staged, and one that cannot be read whole is never adopted:
/// either way the volume is as it was.
#[test]
fn a_generation_that_does_not_fit_or_cannot_be_read_leaves_the_volume_as_it_was() {
    let disk = Disk::new();
    let object = fresh().to_string();
    disk.volume.write(0, &filled(0xAB)).unwrap();
    let too_large = one(CHUNKS, object.clone());
    let unreadable = one(1, object.clone());
    let refusing = Scripted::answering(&object, Err(()));
    let short = Scripted::answering(&object, Ok(vec![7; 512]));

    let larger = disk
        .runtime
        .block_on(disk.volume.stage_whole(fresh(), &too_large, &refusing))
        .unwrap_err();
    let unread = disk
        .runtime
        .block_on(disk.volume.stage_whole(fresh(), &unreadable, &refusing))
        .unwrap_err();
    let misfit = disk
        .runtime
        .block_on(disk.volume.stage_whole(fresh(), &unreadable, &short))
        .unwrap_err();
    let lazily = disk
        .volume
        .stage_lazy(fresh(), too_large, Arc::new(refusing));

    assert!(
        larger.to_string().contains("past the volume's 12"),
        "{larger}"
    );
    assert_eq!(unread.code(), RUN_CHECKPOINT_UNAVAILABLE);
    assert!(misfit.to_string().contains("cache refused"), "{misfit}");
    assert!(lazily.is_err(), "a lazy stage refuses the same map");
    assert!(!disk.volume.ended());
    assert_eq!(disk.chunk(0), filled(0xAB));
    let outside = disk.volume.stage_lazy(fresh(), unreadable, Arc::new(short));
    assert!(outside.is_err(), "no runtime runs on this thread");
}

/// A chunk fetched for a generation the volume has since left is dropped:
/// the read is answered from the generation adopted meanwhile.
#[test]
fn a_fetch_that_straddles_a_restore_is_dropped() {
    let disk = Disk::new();
    let sealed = Arc::new(Sealed::default());
    let later = one(1, sealed.store(&filled(0x22)));
    let object = fresh().to_string();
    let volume = Arc::clone(&disk.volume);
    let handle = disk.runtime.handle().clone();
    let next: Arc<dyn ChunkSource> = Arc::<Sealed>::clone(&sealed);
    let stale = Scripted::answering(&object, Ok(filled(0x99))).after(move || {
        let _entered = handle.enter();
        let staged = volume.stage_lazy(fresh(), later, next).unwrap();
        volume.adopt(staged).unwrap();
    });
    disk.restore(one(1, object), Arc::new(stale));

    assert_eq!(disk.chunk(1), filled(0x22), "the later generation's chunk");
    assert_eq!(disk.volume.counted().fetched, 1);
}
