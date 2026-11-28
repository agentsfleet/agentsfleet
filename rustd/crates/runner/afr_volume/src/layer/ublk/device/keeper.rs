//! A device's keeper: the thread that serves a disk as a device, and
//! attaches a new server when one ends under it.
//!
//! ```text
//!   serve         ADD_DEV ─► queue thread ─► START_DEV ─► /dev/ublkbN
//!   the queue thread ends
//!     removed     STOP_DEV ended it ─► DEL_DEV
//!     ended       the driver holds the device quiesced, every request with it
//!                 ─► START_USER_RECOVERY ─► a new queue thread ─► END_USER_RECOVERY
//!                 the requests the old one had taken are issued again
//!     not again   the driver stopped the device, the recovery was refused,
//!                 or the server ended again having answered nothing
//!                 ─► the disk is told it is detached, the device goes
//! ```
//!
//! The device is made with both recovery flags, so a server that ends is a
//! pause for the guest, never an error: a write issued twice lands on the
//! same bytes of the cache. While it is quiesced the whole guest waits, its
//! agent too, so the keeper recovers at once.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use backon::{BlockingRetryable as _, ConstantBuilder};
use libublk::ctrl::{UblkCtrl, UblkCtrlBuilder};
use libublk::io::UblkDev;
use libublk::{UblkError, UblkFlags, sys};

use super::leftover::OWNER;
use super::{Shared, number, queue};
use crate::disk::DiskBackend;
use crate::error::{Result, detached, device as device_refused};

/// The name the driver lists the device's target under.
const TARGET: &str = "agentsfleet";
/// The name the queue's thread carries.
const QUEUE_THREAD: &str = "volume-queue";
/// The events a server attached again, and one that was not, are logged
/// under.
const EVENT_RECOVERED: &str = "volume_server_recovered";
const EVENT_DETACHED: &str = "volume_server_detached";
/// How often the driver is asked again for a device whose old server it is
/// still letting go.
const RECOVERY_POLL: Duration = Duration::from_millis(10);

/// What a device's keeper serves: the disk, whom it is recorded as
/// serving, and how long a recovery waits on the driver.
pub(super) struct Serving {
    pub(super) disk: Arc<dyn DiskBackend>,
    pub(super) shared: Arc<Shared>,
    pub(super) owner: String,
    pub(super) within: Duration,
}

/// Serves the disk until the device is removed, attaching a new server
/// each time one ends under it, and tells `started` the device the first
/// shows.
pub(super) fn keep(serving: &Serving, started: &mpsc::Sender<Result<(u32, PathBuf)>>) {
    let shared = &serving.shared;
    let mut device = None;
    let mut answered = 0;
    loop {
        let id = match (serve(serving, device, started), device) {
            (Ok(id), _) => id,
            (Err(refused), None) => {
                // Nothing shows: the caller of `add` is told why.
                let _told = started.send(Err(refused));
                return;
            }
            (Err(_refused), Some(_)) => break,
        };
        if shared.removing.load(Ordering::Acquire) {
            return;
        }
        // A server that ended again with nothing answered since it was
        // attached would end on the same request once more.
        let served = shared.served.load(Ordering::Relaxed);
        let stuck = device.is_some() && served == answered;
        (device, answered) = (Some(id), served);
        shared.killed.store(false, Ordering::Release);
        if stuck || recovering(id, serving.within).is_err() {
            break;
        }
        shared.recovered.fetch_add(1, Ordering::Relaxed);
        let event = EVENT_RECOVERED;
        tracing::warn!(device = id, event);
    }
    // The guest waits on a device no server answers: it goes, so the wait
    // ends in an error and the monitor can be ended.
    if let Some(Ok(control)) = device.map(|id| UblkCtrl::new_simple(number(id))) {
        let _gone = control.del_dev_async();
    }
    shared.detached.store(true, Ordering::Release);
    serving.disk.detached();
    let event = EVENT_DETACHED;
    tracing::error!(event);
}

/// Has the driver hand device `id` to a new server, asked again while it
/// still lets the old one go, for at most `within`. A device the driver
/// stopped is handed to none: it is refused at once.
fn recovering(id: u32, within: Duration) -> std::result::Result<i32, UblkError> {
    let control = UblkCtrl::new_simple(number(id))?;
    let tries = within.as_millis().div_ceil(RECOVERY_POLL.as_millis());
    (|| {
        held(&control)?;
        control.start_user_recover()
    })
    .retry(
        ConstantBuilder::default()
            .with_delay(RECOVERY_POLL)
            .with_max_times(usize::try_from(tries).unwrap_or(usize::MAX)),
    )
    .sleep(std::thread::sleep)
    .when(|refused| matches!(refused, UblkError::OtherError(code) if *code == -libc::EBUSY))
    .call()
}

/// Whether the driver holds the device for a new server: busy while it
/// still shows the old one live, and gone once it stopped the device, which
/// it keeps listed for as long as the monitor has it open.
fn held(control: &UblkCtrl) -> std::result::Result<(), UblkError> {
    control.read_dev_info()?;
    match u32::from(control.dev_info().state) {
        sys::UBLK_S_DEV_QUIESCED => Ok(()),
        sys::UBLK_S_DEV_LIVE => Err(UblkError::OtherError(-libc::EBUSY)),
        _stopped => Err(UblkError::OtherError(-libc::ENODEV)),
    }
}

/// The control of a new device, or of `device` taken again, made with both
/// recovery flags.
fn control(device: Option<u32>) -> Result<UblkCtrl> {
    let recovery = u64::from(sys::UBLK_F_USER_RECOVERY | sys::UBLK_F_USER_RECOVERY_REISSUE);
    let (id, flags) = device.map_or((-1, UblkFlags::UBLK_DEV_F_ADD_DEV), |id| {
        (number(id), UblkFlags::UBLK_DEV_F_RECOVER_DEV)
    });
    UblkCtrlBuilder::default()
        .name(TARGET)
        .id(id)
        .ctrl_flags(recovery)
        .dev_flags(flags)
        .build()
        .map_err(device_refused("be made"))
}

/// One server's life: the control made, the queue started, the device
/// started or its recovery ended, and the queue joined. Answers the
/// device's number once its queue has ended.
fn serve(
    serving: &Serving,
    device: Option<u32>,
    started: &mpsc::Sender<Result<(u32, PathBuf)>>,
) -> Result<u32> {
    // Dropped before it is disowned below, a control that added the device
    // deletes it: a start that fails leaves nothing behind.
    let control = control(device)?;
    let (bytes, owner) = (
        serving.disk.disk_info().capacity_bytes,
        serving.owner.clone(),
    );
    let sized = move |target: &mut UblkDev| {
        target.set_default_params(bytes);
        target.set_target_json(serde_json::json!({ OWNER: owner }));
        Ok(())
    };
    let target = UblkDev::new(TARGET.to_owned(), sized, &control);
    let target = Arc::new(target.map_err(device_refused("be opened"))?);
    let (ready, readied) = mpsc::channel();
    let (disk, shared) = (Arc::clone(&serving.disk), Arc::clone(&serving.shared));
    let queued = Arc::clone(&target);
    let queue = std::thread::Builder::new()
        .name(QUEUE_THREAD.to_owned())
        .spawn(move || queue::serve(&*disk, &shared, &queued, &ready))?;
    let thread = readied.recv().map_err(|_ended| detached())?;
    control
        .configure_queue(&target, queue::QUEUE, thread)
        .map_err(device_refused("take its queue"))?;
    control
        .start_dev(&target)
        .map_err(device_refused("start"))?;
    let id = control.dev_info().dev_id;
    if device.is_none() {
        let _told = started.send(Ok((id, PathBuf::from(control.get_bdev_path()))));
    }
    // The queue's buffers, held until its thread has ended.
    let _buffers = queue.join();
    drop(target);
    if serving.shared.removing.load(Ordering::Acquire) {
        control.del_dev().map_err(device_refused("be deleted"))?;
    } else {
        // The server ended under a live device, which the next one takes.
        control.disown();
    }
    Ok(id)
}
