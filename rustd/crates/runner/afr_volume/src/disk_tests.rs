//! The seam a layer answers its requests through, proved with a backend
//! that keeps every request for another thread.

use std::sync::{Arc, Mutex, PoisonError};

use super::{Completed, DiskBackend, DiskInfo, Request, Signal, Status, Submitted, answered};
use crate::error::Result;

/// A backend that keeps each request until `finish` answers it.
#[derive(Debug, Default)]
struct Keeping {
    kept: Mutex<Vec<(u32, Request)>>,
    finished: Mutex<Vec<Completed>>,
    signal: Signal,
}

impl Keeping {
    /// Answers every kept request, a read with `byte`, and raises the signal.
    fn finish(&self, byte: u8) {
        let kept = std::mem::take(&mut *self.kept.lock().unwrap_or_else(PoisonError::into_inner));
        let done = kept.into_iter().map(|(token, mut request)| {
            if let Request::In { buf, .. } = &mut request {
                buf.fill(byte);
            }
            Completed {
                token,
                status: Status::Done,
                request,
            }
        });
        let mut finished = self.finished.lock().unwrap_or_else(PoisonError::into_inner);
        finished.extend(done);
        drop(finished);
        self.signal.raise();
    }

    fn keeps(&self) -> usize {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

impl DiskBackend for Keeping {
    fn disk_info(&self) -> DiskInfo {
        DiskInfo {
            capacity_bytes: 0,
            read_only: true,
            discard_alignment_bytes: 0,
        }
    }

    fn resize_grow(&self, _bytes: u64) -> Result<DiskInfo> {
        Ok(self.disk_info())
    }

    fn submit(&self, token: u32, request: Request) -> Submitted {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.push((token, request));
        Submitted::Pending
    }

    fn completions(&self, out: &mut Vec<Completed>) {
        let mut finished = self.finished.lock().unwrap_or_else(PoisonError::into_inner);
        out.append(&mut finished);
    }

    fn signal(&self) -> &Signal {
        &self.signal
    }

    fn flush(&self) -> Result<()> {
        Ok(())
    }

    fn detached(&self) {}

    fn closed(&self) -> bool {
        false
    }
}

/// A request its backend kept is answered once the backend finishes it on
/// another thread and raises its signal: the layer waits, and the read's
/// bytes come back in the request's own buffer.
#[test]
fn a_kept_request_is_answered_when_its_backend_signals() {
    let disk = Arc::new(Keeping::default());
    let serving = Arc::clone(&disk);
    let layer = std::thread::spawn(move || {
        let request = Request::In {
            offset: 512,
            buf: vec![0; 4],
        };
        answered(&*serving, 7, request)
    });
    while disk.keeps() == 0 {
        std::thread::yield_now();
    }
    // A signal with nothing finished for the token is waited through.
    disk.signal.raise();
    disk.finish(9);

    let done = layer
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));

    assert_eq!((done.token, done.status), (7, Status::Done));
    let read = Request::In {
        offset: 512,
        buf: vec![9; 4],
    };
    assert_eq!(done.request, read);
    assert!(disk.signal.count() >= 2);
    assert!(disk.disk_info().read_only && disk.flush().is_ok());
    let grown = disk.resize_grow(0).map(|info| info.capacity_bytes);
    assert_eq!(grown.ok(), Some(0));
    disk.detached();
    assert!(
        !disk.closed(),
        "a disk that keeps requests is told, and decides"
    );
}
