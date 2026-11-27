//! One guarded native session per saturation host, sharing the daemon's domain handles.

use super::requester::{Assigned, Held, Host};
use super::stage::WORKERS;
use crate::lane::runs::{
    drain::{connection, native},
    seed::{self, RunnerIdentity},
};
use crate::{
    datastores::Datastores,
    error::{ErrorKind, Result},
};
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_wire::{
    protocol::{Down, Renewal, Up},
    report::RenewRequest,
    run::TaggedRun,
    usage::RequestLines,
};
use afd_fleet_lifecycle::Creations;
use afd_gateway::{Gateway, test_util::RunnerConnection};
use std::{collections::BTreeMap, num::NonZeroU64, sync::Arc};
use tokio::sync::{Mutex, watch};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub(super) struct Production {
    gateway: Gateway,
    pub(super) creations: Creations,
}

pub(super) struct Connected {
    hosts: BTreeMap<Uuid7, ConnectedHost>,
    stop: CancellationToken,
    listeners: Mutex<tokio::task::JoinSet<()>>,
}

struct ConnectedHost {
    session: Mutex<RunnerConnection>,
    generations: Mutex<watch::Receiver<afd_bus::wake::Generation>>,
}

impl Production {
    pub(super) fn new(stores: &Datastores, kek: &Arc<Kek>) -> Self {
        let gateway = connection::gateway(stores, kek);
        let turns =
            afd_turns::Turns::new(stores.database.clone(), stores.bus.clone(), Entropy::new());
        let creations = Creations::new(stores.database.clone(), Entropy::new(), turns);
        Self { gateway, creations }
    }

    pub(super) async fn connect(
        &self,
        stores: &Datastores,
        runners: &[RunnerIdentity],
    ) -> Result<Connected> {
        let wake = afd_bus::wake::Wake::default();
        let stop = CancellationToken::new();
        let listeners = wake.listen(&stores.bus, &stop).await?;
        let mut hosts = BTreeMap::new();
        for runner in runners {
            let session =
                connection::open(&self.gateway, runner, usize::try_from(WORKERS)?).await?;
            hosts.insert(
                runner.id.clone(),
                ConnectedHost {
                    session: Mutex::new(session),
                    generations: Mutex::new(wake.generations()),
                },
            );
        }
        Ok(Connected {
            hosts,
            stop,
            listeners: Mutex::new(listeners),
        })
    }
}

impl Connected {
    fn host(&self, runner: &Uuid7) -> Result<&ConnectedHost> {
        self.hosts.get(runner).ok_or_else(|| {
            ErrorKind::TaskLost {
                role: "native saturation host",
            }
            .into()
        })
    }

    pub(super) async fn close(&self) {
        self.stop.cancel();
        self.listeners.lock().await.shutdown().await;
        for host in self.hosts.values() {
            host.session.lock().await.shutdown().await;
        }
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Host for Connected {
    async fn assign(&self, runner: &Uuid7) -> Result<Assigned> {
        let host = self.host(runner)?;
        let mut session = host.session.lock().await;
        let Some(frame) = session.assign().await? else {
            return Ok(Assigned::Nothing);
        };
        // A chat fleet's first turn is a person's message; a ready fleet's
        // turn is the seed's own, under its own actor.
        match native::decode(&frame)? {
            Down::Run {
                run: TaggedRun::Fleet(run),
            } if run.event.actor == seed::BENCH_ACTOR => Ok(Assigned::Fleet),
            Down::Run {
                run: TaggedRun::Fleet(run),
            } => Ok(Assigned::Chat(Held {
                run: Uuid7::parse(&run.run_id)?,
                fence: run.fencing_token.to_string(),
            })),
            _ => Err(ErrorKind::StreamAnswer.into()),
        }
    }

    async fn wait(&self, runner: &Uuid7) -> Result<()> {
        self.host(runner)?
            .generations
            .lock()
            .await
            .changed()
            .await?;
        Ok(())
    }

    async fn renew(&self, runner: &Uuid7, held: &Held) -> Result<()> {
        let frame = self
            .host(runner)?
            .session
            .lock()
            .await
            .request(&Up::RenewBatch {
                request_id: NonZeroU64::MIN,
                runs: vec![Renewal {
                    run_id: held.run.as_str().into(),
                    request: RenewRequest {
                        requests: RequestLines(Vec::new()),
                    },
                }],
            })
            .await?;
        let Down::Renewed { runs, .. } = native::decode(&frame)? else {
            return Err(ErrorKind::StreamAnswer.into());
        };
        let [renewed] = <[_; 1]>::try_from(runs).map_err(|_count| ErrorKind::StreamAnswer)?;
        if renewed.run_id != held.run.as_str() {
            return Err(ErrorKind::StreamAnswer.into());
        }
        native::accepted(renewed.answer)?;
        Ok(())
    }
}
