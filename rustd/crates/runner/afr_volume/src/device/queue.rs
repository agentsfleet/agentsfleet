//! The device's one queue: each request answered from the volume, on a
//! thread of its own.
//!
//! ```text
//!   read   volume.read  ─► the bytes, or an input/output error
//!   write  volume.write ─► the bytes taken, or an input/output error
//!   flush  volume.flush ─► the cache synced to the host's disk
//! ```
//!
//! A request is answered before the next is taken, so a chunk being fetched
//! holds the requests behind it: the monitor issues one at a time.
//!
//! ```text
//!   the driver takes the queue down   every command came back ─► the queue is dropped
//!   any other end                     commands are still in flight
//!                                     ─► the ring is closed first ─► the queue is dropped
//! ```
//!
//! A queue that ends any other way, a test's hand among them, ends as a
//! killed server's does: its ring closes with commands in flight, the driver
//! takes them back and holds the device for the next server, and what the
//! queue had taken and not yet answered is the driver's to issue again.
//! Dropping the queue first would unregister the ring's files, which on the
//! kernels that wait for a ring's commands before they let its files go
//! never returns.

use std::cell::RefCell;
use std::io::ErrorKind;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;

use io_uring::IoUring;
use libublk::helpers::IoBuf;
use libublk::io::{BufDesc, BufDescList, UblkDev, UblkIOCtx, UblkQueue, with_task_io_ring_mut};
use libublk::{UblkError, UblkIORes, UblkUringData, sys};

use super::Shared;
use crate::Volume;

/// The one queue a device has: the monitor issues one request at a time.
pub(super) const QUEUE: u16 = 0;
/// The event a request the volume could not answer is logged under.
const EVENT_REQUEST_FAILED: &str = "volume_request_failed";
/// The event a queue that could not start is logged under.
const EVENT_QUEUE_FAILED: &str = "volume_queue_failed";
/// The event a ring that could not be closed ahead of its queue is logged
/// under.
const EVENT_RING_KEPT: &str = "volume_ring_kept";
/// The entries of the spare ring, which submits nothing, and the files its
/// table is registered with, which the queue's drop unregisters.
const SPARE_ENTRIES: u32 = 1;
const SPARE_FILES: u32 = 1;

/// Serves `dev`'s queue from `volume` until it ends, after telling `ready`
/// which thread serves it, and hands back the buffers its requests crossed
/// in.
///
/// The buffers leave with the thread's result, so they are freed only once
/// the thread has ended: the driver copies a request it was handing this
/// thread into them for as long as the thread lives, its ring closed or not.
pub(super) fn serve(
    volume: &Volume,
    shared: &Shared,
    dev: &Arc<UblkDev>,
    ready: &Sender<libc::pid_t>,
) -> Vec<IoBuf<u8>> {
    let thread = libublk::ctrl::UblkCtrl::init_queue_thread();
    if ready.send(thread).is_err() {
        return Vec::new();
    }
    let buffers = RefCell::new(dev.alloc_queue_io_bufs());
    let started = UblkQueue::new(QUEUE, dev).and_then(|queue| {
        let buffers = buffers.borrow();
        queue.submit_fetch_commands_unified(BufDescList::Slices(Some(&buffers)))
    });
    match started {
        Ok(queue) => answered(volume, shared, queue, &buffers),
        Err(refused) => {
            // The start waits on this queue's buffers: it is told none came.
            dev.notify_buffer_registration_complete(true);
            let (reason, event) = (refused.to_string(), EVENT_QUEUE_FAILED);
            tracing::warn!(reason, event);
        }
    }
    buffers.into_inner()
}

/// Answers `queue`'s requests until it ends, then drops it, its ring first
/// unless the driver took it down.
fn answered(
    volume: &Volume,
    shared: &Shared,
    queue: UblkQueue<'_>,
    buffers: &RefCell<Vec<IoBuf<u8>>>,
) {
    // Declared after the queue, so dropped before it.
    let queue = queue;
    let mut ring = Ring { down: false };
    while !shared.killed.load(Ordering::Acquire) {
        let taken = queue.flush_and_wake_io_tasks(
            |user_data, completion, _last| {
                let command = user_data & (UblkUringData::Target as u64) == 0;
                if command && completion.result() == sys::UBLK_IO_RES_OK.cast_signed() {
                    let tag = UblkIOCtx::user_data_to_tag(user_data);
                    answer(volume, shared, &queue, buffers, tag);
                }
            },
            1,
        );
        match taken {
            Ok(_handled) => {}
            // A signal this thread took ended the wait, not the queue.
            Err(UblkError::IOError(signal)) if signal.kind() == ErrorKind::Interrupted => {}
            Err(ended) => {
                ring.down = matches!(ended, UblkError::QueueIsDown);
                break;
            }
        }
    }
}

/// This thread's ring, closed ahead of the queue it serves unless the
/// driver took the queue `down`.
struct Ring {
    down: bool,
}

impl Drop for Ring {
    fn drop(&mut self) {
        if self.down {
            return;
        }
        if let Err(failure) = closed() {
            let (reason, event) = (failure.to_string(), EVENT_RING_KEPT);
            tracing::error!(reason, event);
        }
    }
}

/// Closes this thread's ring with its commands in flight, leaving a spare
/// in its place for the queue's drop to unregister its files from.
fn closed() -> std::io::Result<()> {
    let spare = IoUring::new(SPARE_ENTRIES)?;
    spare.submitter().register_files_sparse(SPARE_FILES)?;
    drop(with_task_io_ring_mut(|ring| std::mem::replace(ring, spare)));
    Ok(())
}

/// Answers the request the driver handed over as `tag`.
fn answer(
    volume: &Volume,
    shared: &Shared,
    queue: &UblkQueue<'_>,
    buffers: &RefCell<Vec<IoBuf<u8>>>,
    tag: u32,
) {
    let Ok(tag) = u16::try_from(tag) else {
        return;
    };
    let mut buffers = buffers.borrow_mut();
    let Some(buffer) = buffers.get_mut(usize::from(tag)) else {
        return;
    };
    let request = queue.get_iod(tag);
    let offset = request.start_sector << 9;
    let length = usize::try_from(request.nr_sectors << 9).unwrap_or(usize::MAX);
    let operation = request.op_flags & 0xff;
    let done = match (operation, buffer.as_mut_slice().get_mut(..length)) {
        (sys::UBLK_IO_OP_READ, Some(bytes)) => volume.read(offset, bytes).map(|()| length),
        (sys::UBLK_IO_OP_WRITE, Some(bytes)) => volume.write(offset, bytes).map(|()| length),
        (sys::UBLK_IO_OP_FLUSH, _) => volume.flush().map(|()| 0),
        _unsupported => Err(std::io::Error::from(ErrorKind::Unsupported).into()),
    };
    let result = match done {
        Ok(bytes) => i32::try_from(bytes).unwrap_or(-libc::EIO),
        Err(failure) => {
            let (error_code, event) = (failure.code().as_str(), EVENT_REQUEST_FAILED);
            tracing::warn!(operation, error_code, event);
            -libc::EIO
        }
    };
    let answered = queue.complete_io_cmd_unified(
        tag,
        BufDesc::Slice(buffer.as_slice()),
        Ok(UblkIORes::Result(result)),
    );
    if answered.is_ok() {
        shared.served.fetch_add(1, Ordering::Relaxed);
    }
}
