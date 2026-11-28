//! The two custodies an origin reads through, each owning what it sends
//! under: a turn's commands on the stream, a durable task's on its routes.
//!
//! ```text
//!   turn   Authorize { one object } · PinRenew · PinRelease   under the turn's reader pin
//!   task   authorizations { one object } · pin                under the task's reader pin
//! ```
//!
//! A durable task's routes offer no release: its pin ends with its lease
//! once nothing renews it.

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::durable_task::{
    CheckpointAuthorizationInput, CheckpointPin, CheckpointPinInput, CheckpointTransferPurpose,
    DecisionDurableTaskVersion,
};
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAuthorize, TurnCheckpointPinRelease,
    TurnCheckpointPinRenew, TurnCheckpointRef, TurnCheckpointRequest,
};
use garde::Validate as _;

use super::{Object, Reader};
use crate::client::{ControlPlane, TurnCommand};
use crate::{Result, error};

const DETAIL_SCOPE: &str = "checkpoint authorization differs from the object asked for";
/// The kind a workspace's content is registered as.
const FILE: &str = "file";

/// The one object an authorization for `asked` answered with, held to the
/// `repository` its checkpoint keeps its objects in.
fn one(objects: Vec<Object>, asked: &str, repository: &str) -> Result<Object> {
    let mut objects = objects.into_iter();
    match (objects.next(), objects.next()) {
        (Some(object), None)
            if object.object_id == asked
                && object.repository == repository
                && object.plaintext.kind == FILE =>
        {
            Ok(object)
        }
        _other => Err(error::config(DETAIL_SCOPE)),
    }
}

/// A turn checkpoint's reader: its commands go up the run's stream.
#[derive(Debug)]
pub(in crate::recovery) struct TurnReader {
    pub(in crate::recovery) plane: ControlPlane,
    pub(in crate::recovery) run: Uuid7,
    pub(in crate::recovery) fence: u64,
    pub(in crate::recovery) reference: TurnCheckpointRef,
    pub(in crate::recovery) namespace: String,
}

impl TurnReader {
    async fn command<R: TurnCheckpointRequest>(&self, request: R) -> Result<R::Response> {
        let operation = Entropy::new().uuid7(clock::now())?.to_string();
        let command = TurnCommand::new(self.fence, CheckpointOperationId(operation), request);
        self.plane.turn_checkpoint(&self.run, &command).await
    }
}

#[async_trait::async_trait]
impl Reader for TurnReader {
    async fn authorize(&self, object: &str) -> Result<Object> {
        let authorized = self.command(TurnCheckpointAuthorize {
            checkpoint: self.reference.clone(),
            purpose: CheckpointTransferPurpose::Restore,
            object_ids: vec![CheckpointOperationId(object.to_owned())],
        });
        let objects = authorized.await?.into_iter().map(Object::from);
        one(objects.collect(), object, &self.namespace)
    }

    async fn renew(&self, pin: &CheckpointPin) -> Result<CheckpointPin> {
        let renewed = self.command(TurnCheckpointPinRenew {
            checkpoint: self.reference.clone(),
            resource_version: pin.resource_version,
        });
        let renewed = renewed.await?;
        renewed.validate()?;
        Ok(renewed)
    }

    async fn release(&self) {
        let released = self.command(TurnCheckpointPinRelease {
            checkpoint: self.reference.clone(),
        });
        if let Err(failure) = released.await {
            let error_code = failure.code().as_str();
            tracing::debug!(error_code, event = "checkpoint_origin_release_failed");
        }
    }
}

/// A durable task checkpoint's reader: its calls go to the task's routes.
#[derive(Debug)]
pub(in crate::recovery) struct TaskReader {
    pub(in crate::recovery) plane: ControlPlane,
    pub(in crate::recovery) run: Uuid7,
    pub(in crate::recovery) checkpoint: Uuid7,
    pub(in crate::recovery) fence: u64,
    pub(in crate::recovery) task: DecisionDurableTaskVersion,
    pub(in crate::recovery) pin: Uuid7,
    pub(in crate::recovery) repository: String,
}

#[async_trait::async_trait]
impl Reader for TaskReader {
    async fn authorize(&self, object: &str) -> Result<Object> {
        let input = CheckpointAuthorizationInput {
            fencing_token: self.fence,
            durable_task: self.task.clone(),
            purpose: CheckpointTransferPurpose::Restore,
            pin_id: Some(self.pin.to_string()),
            object_ids: vec![object.to_owned()],
        };
        let (plane, run) = (&self.plane, &self.run);
        let authorized =
            plane.durable_task_checkpoint_authorizations(run, &self.checkpoint, &input);
        let objects = authorized.await?.objects.into_iter().map(Object::from);
        one(objects.collect(), object, &self.repository)
    }

    async fn renew(&self, pin: &CheckpointPin) -> Result<CheckpointPin> {
        let input = CheckpointPinInput {
            fencing_token: self.fence,
            durable_task: self.task.clone(),
            resource_version: pin.resource_version,
        };
        let (plane, run) = (&self.plane, &self.run);
        plane
            .durable_task_checkpoint_pin(run, &self.checkpoint, &self.pin, &input)
            .await
    }

    async fn release(&self) {}
}
