//! One supervisor-owned queue survives sandbox teardown, reconnects and process restarts.
//! Only a locally sealed snapshot can enter it. The server owns the resume cursor.
use super::window::Window;
use crate::{client::ControlPlane, run_loop::Lessee};
use af_core::{id::Uuid7, timing::TURN_RETENTION};
use af_wire::artifact::{Action, BLOCK_BYTES, Progress, State, Transfer};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use std::{
    convert::Infallible,
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    fs,
    io::{AsyncReadExt as _, AsyncSeekExt as _},
};

pub(super) fn directory(owner: &Lessee) -> PathBuf {
    owner.staging.root().with_file_name("deliveries")
}

pub(crate) async fn serve(owner: &Lessee) -> Infallible {
    let delay = Duration::from_millis(owner.plane.runtime.settings().daemon_max_backoff_ms);
    loop {
        if let Err(error) = drain(owner).await {
            tracing::warn!(event="artifact_queue_unavailable",kind=?error.kind());
        }
        tokio::select! {
            ()=owner.deliveries.notified()=>{},
            ()=tokio::time::sleep(delay)=>{},
        }
    }
}

pub(crate) async fn drain(owner: &Lessee) -> io::Result<()> {
    let mut entries = match fs::read_dir(directory(owner)).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let plane = &owner.plane;
    let mut window = Window::new(plane.runtime.settings().max_concurrent_file_operations);
    let mut active = FuturesUnordered::new();
    loop {
        while active.len() < window.available() {
            let Some(entry) = entries.next_entry().await? else {
                break;
            };
            if entry.file_type().await?.is_file() {
                active.push(deliver(plane, entry.path()));
            }
        }
        let Some(result) = active.next().await else {
            break;
        };
        match result {
            Ok(Some((size, busy))) => window.observe(size, busy),
            Ok(None) => {}
            Err(error) => tracing::warn!(event="artifact_queue_io",kind=?error.kind()),
        }
    }
    Ok(())
}

struct Job<'a> {
    plane: &'a ControlPlane,
    run: Uuid7,
    fencing_token: u64,
    slot: u64,
}

impl Job<'_> {
    async fn send(
        &self,
        action: Action,
        data: &[u8],
        attempts: &mut usize,
    ) -> crate::Result<Progress> {
        let header = Transfer {
            fencing_token: self.fencing_token,
            slot: self.slot,
            action,
        };
        let mut encoded = serde_json::to_vec(&header).map_err(crate::error::encode)?;
        encoded.push(b'\n');
        encoded.extend_from_slice(data);
        let bytes = Bytes::from(encoded);
        let response = self
            .plane
            .retrying(|| {
                *attempts += 1;
                self.plane.publish_artifact(&self.run, bytes.clone())
            })
            .await?;
        response.decode()
    }
}

fn identify<'a>(plane: &'a ControlPlane, path: &Path) -> Option<Job<'a>> {
    let mut parts = path.file_name()?.to_str()?.split('.');
    let run = Uuid7::parse(parts.next()?).ok()?;
    let fencing_token = parts.next()?.parse().ok()?;
    let slot = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some(Job {
        plane,
        run,
        fencing_token,
        slot,
    })
}

async fn deliver(plane: &ControlPlane, path: PathBuf) -> io::Result<Option<(u64, bool)>> {
    let meta = fs::metadata(&path).await?;
    if meta
        .modified()?
        .elapsed()
        .is_ok_and(|age| age >= TURN_RETENTION)
    {
        fs::remove_file(path).await?;
        return Ok(None);
    }
    let Some(job) = identify(plane, &path) else {
        return Ok(None);
    };
    let mut attempts = 0;
    let mut response = job.send(Action::Probe, &[], &mut attempts).await;
    let mut busy = attempts > 2;
    let mut file = fs::File::open(&path).await?;
    loop {
        match response {
            Ok(Progress {
                state: State::Ready | State::Cancelled | State::Expired,
                ..
            }) => {
                fs::remove_file(path).await?;
                return Ok(Some((meta.len(), busy)));
            }
            Ok(Progress {
                state: State::Preparing | State::Interrupted,
                ..
            }) => return Ok(None),
            Ok(Progress {
                state: State::Uploading,
                received_bytes: offset,
            }) => {
                let remaining = meta
                    .len()
                    .checked_sub(offset)
                    .ok_or(io::ErrorKind::InvalidData)?;
                let len = usize::try_from(remaining.min(BLOCK_BYTES))
                    .map_err(|_size| io::ErrorKind::InvalidData)?;
                let mut data = vec![0; len];
                file.seek(io::SeekFrom::Start(offset)).await?;
                file.read_exact(&mut data).await?;
                attempts = 0;
                response = job.send(Action::Append(offset), &data, &mut attempts).await;
                // A timed-out append may win while its retry is still in flight.
                // Only a fresh probe can distinguish a lost race from a stale fence.
                if response
                    .as_ref()
                    .is_err_and(|error| matches!(error.refusal_status(), Some(404 | 409)))
                {
                    response = job.send(Action::Probe, &[], &mut attempts).await;
                }
                busy |= attempts > 2;
                if matches!(&response,Ok(progress) if progress.state==State::Uploading && progress.received_bytes<=offset)
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
            Err(error) => {
                if matches!(error.refusal_status(), Some(404 | 409)) {
                    // A lost turn or superseded fence can never publish.
                    fs::remove_file(path).await?;
                } else {
                    tracing::warn!(event="artifact_delivery_interrupted",run_id=%job.run,error_code=%error.code().as_str());
                    let _interrupted = job.send(Action::Interrupt, &[], &mut attempts).await;
                }
                return Ok(Some((0, true)));
            }
        }
    }
}
