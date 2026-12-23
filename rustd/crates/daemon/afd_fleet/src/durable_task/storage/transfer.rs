//! Exact immutable objects, signed descriptor headers and the bucket's probes.

use super::{R2CheckpointStore, bounded};
use crate::{Result, durable_task::DurableTaskRefusal};
use af_core::{clock, id::Uuid7};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bytes::Bytes;
use futures_util::StreamExt as _;
use object_store::{
    Attribute, Attributes, ObjectStore as _, ObjectStoreExt as _, PutMode, PutOptions,
    aws::AmazonS3,
    path::Path,
    signer::{Method, Signer as _},
};
use serde::Serialize;
use std::{collections::BTreeMap, time::Duration};

const SHA256_HEADER: &str = "x-amz-checksum-sha256";

/// Transfer material is supervisor-only, never model-visible activity.
#[derive(Serialize)]
pub(crate) struct Authorization {
    pub url: String,
    pub headers: BTreeMap<String, String>,
}

impl std::fmt::Debug for Authorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Authorization(redacted)")
    }
}

pub(crate) struct StorageSession<'a> {
    pub(super) store: &'a R2CheckpointStore,
    pub(super) backend: AmazonS3,
}

#[cfg(all(test, feature = "test-util"))]
impl<'a> StorageSession<'a> {
    pub(crate) const fn for_test(store: &'a R2CheckpointStore, backend: AmazonS3) -> Self {
        Self { store, backend }
    }
}

impl R2CheckpointStore {
    /// Proves, once, before checkpoints activate, that the configured private
    /// bucket refuses a second create of one name and a body unlike the
    /// checksum its link binds. Nothing reads an object back, so those two
    /// answers are what stand behind every accepted upload.
    ///
    /// # Errors
    /// A backend that accepts a replacement or ignores a bound checksum stays
    /// unavailable for checkpoints.
    pub async fn verify_bucket(&self) -> Result<()> {
        self.session().await?.verify_bucket().await
    }

    /// Writes `bytes` create-only (`If-None-Match: *`) under `workspaces/<workspace>/objects/<upload_id>`.
    pub(crate) async fn put_upload(
        &self,
        workspace: &Uuid7,
        upload_id: &Uuid7,
        bytes: Bytes,
    ) -> Result<()> {
        self.session()
            .await?
            .put_upload(workspace, upload_id, bytes)
            .await
    }

    /// Verify a bounded, immutable input before releasing any of its bytes.
    pub(crate) async fn read_upload(
        &self,
        workspace: &Uuid7,
        upload: &crate::upload::StoredUpload,
    ) -> Result<Option<Vec<u8>>> {
        let session = self.session().await?;
        bounded::operation("read_upload", async {
            let path = object_path(workspace, &upload.id);
            let bytes = read_with_limit(
                &session.backend,
                &path,
                upload.size_bytes,
                crate::upload::MAX_UPLOAD_BYTES,
            )
            .await?;
            if let Some(body) = &bytes
                && af_core::etag::sha256_hex(body) != upload.sha256
            {
                return Err(DurableTaskRefusal::StorageUnavailable.into());
            }
            Ok(bytes)
        })
        .await
    }

    /// Signs a GET download URL for `workspaces/<workspace>/objects/<upload_id>` valid for `lifetime`.
    pub(crate) async fn sign_upload_download(
        &self,
        workspace: &Uuid7,
        upload_id: &Uuid7,
        lifetime: Duration,
    ) -> Result<String> {
        let auth = self
            .session()
            .await?
            .download(workspace, upload_id, lifetime)
            .await?;
        Ok(auth.url)
    }
}

impl StorageSession<'_> {
    pub(super) async fn verify_bucket(&self) -> Result<()> {
        bounded::operation("verify_bucket", async {
            self.store
                .verified
                .get_or_try_init(async || {
                    self.verify_create_only().await?;
                    self.verify_checksum().await
                })
                .await
                .copied()
        })
        .await
    }

    async fn verify_create_only(&self) -> Result<()> {
        let path = probe_path()?;
        let initial = Bytes::from_static(b"create-only-one");
        let create = || PutOptions {
            mode: PutMode::Create,
            ..PutOptions::default()
        };
        let first = self
            .backend
            .put_opts(&path, initial.clone().into(), create())
            .await?;
        let second = self
            .backend
            .put_opts(
                &path,
                Bytes::from_static(b"replacement-two").into(),
                create(),
            )
            .await;
        let rejected = matches!(
            second,
            Err(object_store::Error::AlreadyExists { .. }
                | object_store::Error::Precondition { .. })
        );
        let bytes = read_bounded(
            &self.backend,
            &path,
            u64::try_from(initial.len()).unwrap_or(u64::MAX),
        )
        .await?;
        self.backend.delete(&path).await?;
        if !rejected || bytes.as_deref() != Some(initial.as_ref()) || first.e_tag.is_none() {
            return Err(DurableTaskRefusal::StorageUnavailable.into());
        }
        Ok(())
    }

    /// Sends, through a link signed as every upload's is, a body whose
    /// SHA-256 is not the one the link binds. A bucket that stores it would
    /// store whatever a runner sent, so checkpoints stay unavailable.
    async fn verify_checksum(&self) -> Result<()> {
        let path = probe_path()?;
        let (bound, sent) = (b"checksum-bound-one", b"checksum-other-two");
        let length = u64::try_from(sent.len()).unwrap_or(u64::MAX);
        let headers = upload_headers(&af_core::etag::sha256_hex(bound), length)?;
        let url =
            super::signing::upload(self, &path, &headers, crate::durable_task::checkpoint::LINK)
                .await?;
        let response = self
            .put_signed(&Authorization { url, headers }, Bytes::from_static(sent))
            .await?;
        if response.status().is_success() {
            self.backend.delete(&path).await?;
            let error_code = af_core::error_code::DURABLE_TASK_STORAGE_UNAVAILABLE;
            tracing::error!(event = "checkpoint_bucket_ignores_checksum", %error_code);
            return Err(DurableTaskRefusal::StorageUnavailable.into());
        }
        Ok(())
    }

    async fn put_signed(&self, auth: &Authorization, bytes: Bytes) -> Result<reqwest::Response> {
        let mut put = self
            .store
            .client
            .put(&auth.url)
            .header(http::header::CONTENT_TYPE, "application/octet-stream")
            .header(http::header::CONTENT_DISPOSITION, "attachment")
            .body(bytes);
        for (name, value) in &auth.headers {
            put = put.header(name, value);
        }
        Ok(put.send().await.map_err(reqwest::Error::without_url)?)
    }

    /// Only a new object with a matching storage checksum can skip readback.
    pub(crate) async fn put_artifact(
        &self,
        workspace: &Uuid7,
        object: &Uuid7,
        digest: &str,
        bytes: Bytes,
    ) -> Result<bool> {
        let length =
            u64::try_from(bytes.len()).map_err(|_overflow| DurableTaskRefusal::LimitExhausted)?;
        let auth = self
            .upload(
                workspace,
                object,
                digest,
                length,
                crate::durable_task::checkpoint::LINK,
            )
            .await?;
        let response = self.put_signed(&auth, bytes).await?;
        match response.status() {
            http::StatusCode::PRECONDITION_FAILED => return Ok(false),
            http::StatusCode::OK => {}
            _ => return Err(DurableTaskRefusal::StorageUnavailable.into()),
        }
        let Some(actual) = response.headers().get(SHA256_HEADER) else {
            return Ok(false);
        };
        if auth.headers.get(SHA256_HEADER).map(String::as_bytes) != Some(actual.as_bytes()) {
            return Err(DurableTaskRefusal::StorageUnavailable.into());
        }
        Ok(true)
    }

    pub(crate) async fn upload(
        &self,
        workspace: &Uuid7,
        object: &Uuid7,
        ciphertext_digest: &str,
        ciphertext_length: u64,
        lifetime: Duration,
    ) -> Result<Authorization> {
        bounded::operation("authorize_upload", async {
            self.verify_bucket().await?;
            let headers = upload_headers(ciphertext_digest, ciphertext_length)?;
            let url =
                super::signing::upload(self, &object_path(workspace, object), &headers, lifetime)
                    .await?;
            Ok(Authorization { url, headers })
        })
        .await
    }

    pub(crate) async fn put_upload(
        &self,
        workspace: &Uuid7,
        upload_id: &Uuid7,
        bytes: Bytes,
    ) -> Result<()> {
        bounded::operation("put_upload", async {
            self.verify_bucket().await?;
            let path = object_path(workspace, upload_id);
            let mut attributes = Attributes::new();
            attributes.insert(Attribute::ContentType, "application/octet-stream".into());
            attributes.insert(Attribute::ContentDisposition, "attachment".into());
            let opts = PutOptions {
                mode: PutMode::Create,
                attributes,
                ..PutOptions::default()
            };
            match self.backend.put_opts(&path, bytes.into(), opts).await {
                Ok(_result) => Ok(()),
                Err(
                    object_store::Error::AlreadyExists { .. }
                    | object_store::Error::Precondition { .. },
                ) => Ok(()),
                Err(error) => Err(error.into()),
            }
        })
        .await
    }

    pub(crate) async fn download(
        &self,
        workspace: &Uuid7,
        object: &Uuid7,
        lifetime: Duration,
    ) -> Result<Authorization> {
        bounded::operation("authorize_download", async {
            let url = self
                .backend
                .signed_url(Method::GET, &object_path(workspace, object), lifetime)
                .await?;
            Ok(Authorization {
                url: url.to_string(),
                headers: BTreeMap::new(),
            })
        })
        .await
    }

    /// Deletes `objects`, each a workspace and its object, in one S3
    /// `DeleteObjects` request; one outcome per object, in order. A key the
    /// bucket lists under `<Errors>` is that object's error; a request that
    /// failed whole is the outer error, and no object counts as deleted.
    ///
    /// # Errors
    /// More objects than one request names, or the request failed whole.
    pub(crate) async fn delete_batch(&self, objects: &[(Uuid7, Uuid7)]) -> Result<Vec<Result<()>>> {
        bounded::operation("delete_objects", async {
            if objects.len() > DELETE_OBJECTS_KEYS {
                return Err(DurableTaskRefusal::LimitExhausted.into());
            }
            let paths: Vec<Path> = objects
                .iter()
                .map(|(workspace, object)| object_path(workspace, object))
                .collect();
            let requested = futures_util::stream::iter(paths.clone().into_iter().map(Ok)).boxed();
            let outcomes: Vec<_> = self.backend.delete_stream(requested).collect().await;
            if outcomes.len() != paths.len() {
                // One request names every key, so a reply short of one
                // outcome per key is the request's own failure.
                let failure = outcomes.into_iter().find_map(std::result::Result::err);
                return Err(failure
                    .map_or_else(|| DurableTaskRefusal::StorageUnavailable.into(), Into::into));
            }
            Ok(outcomes
                .into_iter()
                .zip(&paths)
                .map(|(outcome, path)| match outcome {
                    Ok(deleted) if &deleted == path => Ok(()),
                    Ok(_other) => Err(DurableTaskRefusal::StorageUnavailable.into()),
                    Err(object_store::Error::NotFound { .. }) => Ok(()),
                    Err(error) => Err(error.into()),
                })
                .collect())
        })
        .await
    }
}

/// The most keys one S3 `DeleteObjects` request may name (the S3 API's limit).
pub(crate) const DELETE_OBJECTS_KEYS: usize = 1_000;

async fn read_bounded(backend: &AmazonS3, path: &Path, length: u64) -> Result<Option<Vec<u8>>> {
    read_with_limit(backend, path, length, af_chunk_store::MAX_OBJECT_BYTES).await
}

async fn read_with_limit(
    backend: &AmazonS3,
    path: &Path,
    length: u64,
    maximum: u64,
) -> Result<Option<Vec<u8>>> {
    if length > maximum {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let response = match backend.get(path).await {
        Ok(response) => response,
        Err(object_store::Error::NotFound { .. }) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if response.meta.size != length {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let mut stream = response.into_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if u64::try_from(bytes.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX))
            > length
        {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != length {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(Some(bytes))
}

/// What every upload link binds: a create-only write of exactly
/// `length` bytes whose SHA-256 is `digest`, given in hexadecimal.
fn upload_headers(digest: &str, length: u64) -> Result<BTreeMap<String, String>> {
    let digest =
        hex::decode(digest).map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    Ok(BTreeMap::from([
        ("if-none-match".to_owned(), "*".to_owned()),
        ("content-length".to_owned(), length.to_string()),
        (SHA256_HEADER.to_owned(), BASE64_STANDARD.encode(digest)),
    ]))
}

/// A fresh name under which a probe writes, and then removes, its bytes.
fn probe_path() -> Result<Path> {
    let id = af_crypto::entropy::Entropy::new().uuid7(clock::now())?;
    Ok(Path::from(format!("capability-probes/{}", id.as_str())))
}

pub(super) fn object_path(workspace: &Uuid7, object: &Uuid7) -> Path {
    Path::from(format!(
        "workspaces/{}/objects/{}",
        workspace.as_str(),
        object.as_str()
    ))
}

#[cfg(test)]
#[path = "transfer_tests.rs"]
mod tests;
