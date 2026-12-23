//! Native multipart sessions share checkpoint credentials, paths and SDK policy.
use super::{StorageSession, transfer::object_path};
use crate::{Result, durable_task::DurableTaskRefusal};
use af_core::id::Uuid7;
use bytes::Bytes;
use object_store::{
    GetOptions, GetResult, MultipartId, ObjectStore as _,
    multipart::{MultipartStore as _, PartId},
    path::Path,
};
use std::ops::Range;

pub(crate) struct Object<'a> {
    path: Path,
    backend: &'a object_store::aws::AmazonS3,
}

impl StorageSession<'_> {
    pub(crate) fn object(&self, workspace: &Uuid7, id: &Uuid7) -> Object<'_> {
        Object {
            path: object_path(workspace, id),
            backend: &self.backend,
        }
    }

    pub(crate) async fn begin_upload(&self, workspace: &Uuid7, id: &Uuid7) -> Result<String> {
        self.verify_bucket().await?;
        Ok(self
            .backend
            .create_multipart(&object_path(workspace, id))
            .await?)
    }
}

impl Object<'_> {
    pub(crate) async fn abort(&self, upload: &MultipartId) -> Result<()> {
        match self.backend.abort_multipart(&self.path, upload).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) async fn part(
        &self,
        upload: &MultipartId,
        index: usize,
        bytes: Bytes,
        previous: Option<Vec<String>>,
    ) -> object_store::Result<Option<String>> {
        let receipt = self
            .backend
            .put_part(&self.path, upload, index, bytes.into())
            .await?;
        let Some(etags) = previous else {
            return Ok(Some(receipt.content_id));
        };
        let mut parts: Vec<_> = etags
            .into_iter()
            .map(|content_id| PartId { content_id })
            .collect();
        parts.push(receipt);
        self.backend
            .complete_multipart(&self.path, upload, parts)
            .await?;
        Ok(None)
    }

    pub(crate) async fn read(&self, size: u64, range: Range<u64>) -> Result<Option<GetResult>> {
        let options = GetOptions {
            range: (range != (0..size)).then(|| range.clone().into()),
            ..Default::default()
        };
        match self.backend.get_opts(&self.path, options).await {
            Ok(result) if result.meta.size == size && result.range == range => Ok(Some(result)),
            Ok(_) => Err(DurableTaskRefusal::StorageUnavailable.into()),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
