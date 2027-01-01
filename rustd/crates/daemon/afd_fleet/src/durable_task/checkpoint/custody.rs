//! Shared object and page custody primitives used by both durable-task and
//! turn checkpoints so the two paths cannot drift apart.
//!
//! Nothing reads an object back. Its upload link binds `If-None-Match: *` and
//! the ciphertext's SHA-256, and the bucket proved before activation that it
//! refuses a body unlike that checksum, so a PUT the bucket accepted stored
//! exactly the frozen ciphertext. The commit records that as `verified_at`.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use jiff_sqlx::ToSqlx as _;
use serde::Serialize;
use sqlx::{PgConnection, types::Json};

use super::object_row::Object as StoredObject;
use crate::{
    Result,
    durable_task::storage::registration::{NewObject, ObjectScope},
    error::query,
};

/// The pin kind an upload is signed under.
const WRITER: &str = "writer";

/// The plan an object's upload belongs to: its checkpoint, run and fence.
pub(crate) type Owner<'a> = (&'a Uuid7, &'a Uuid7, i64);

/// One ciphertext descriptor frozen before presigning an upload URL.
#[derive(Serialize)]
pub(crate) struct CiphertextDescriptor<'a> {
    pub(crate) id: &'a Uuid7,
    pub(crate) digest: &'a str,
    pub(crate) length: i64,
}

/// One manifest page after an UPDATE-first write or replay lock, with the
/// post-lock database clock instant.
#[derive(sqlx::FromRow)]
pub(crate) struct WrittenPage {
    #[sqlx(rename = "page_number")]
    pub(crate) ordinal: i32,
    pub(crate) digest: Option<String>,
    pub(crate) body: Option<Vec<u8>>,
    pub(crate) wrote: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(crate) checked_at: jiff::Timestamp,
}

/// Inserts missing encrypted objects and accounts their unique upload bytes on
/// the owning plan in one statement.
pub(crate) async fn allocate_objects(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    owner: Owner<'_>,
    bucket: &str,
    orphan_seconds: i32,
    new: &[NewObject],
    bytes: i64,
) -> Result<Vec<StoredObject>> {
    sqlx::query_as(include_str!("sql/objects_insert_and_bytes.sql"))
        .bind(Json(new))
        .bind(workspace)
        .bind(owner.0)
        .bind(owner.1)
        .bind(owner.2)
        .bind(bucket)
        .bind(orphan_seconds)
        .bind(bytes)
        .fetch_all(connection)
        .await
        .map_err(query("allocate encrypted chunks and account upload budget"))
}

/// Freezes immutable ciphertext descriptors and extends object reclaim
/// deadlines in one `UPDATE`, applies the frozen descriptors to `objects` in
/// memory, and returns the post-write database clock instant.
pub(crate) async fn freeze_and_protect(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    orphan_seconds: i32,
    pin_expires_at: jiff::Timestamp,
    descriptors: &[CiphertextDescriptor<'_>],
    objects: &mut [StoredObject],
) -> Result<jiff::Timestamp> {
    let checked_at: jiff_sqlx::Timestamp =
        sqlx::query_scalar(include_str!("sql/descriptors_protect.sql"))
            .bind(Json(descriptors))
            .bind(workspace)
            .bind(orphan_seconds.saturating_add(60))
            .bind(pin_expires_at.to_sqlx())
            .fetch_one(connection)
            .await
            .map_err(query("freeze ciphertext descriptors and extend custody"))?;
    let by_id: BTreeMap<_, _> = descriptors
        .iter()
        .map(|item| (item.id.as_str(), (item.digest, item.length)))
        .collect();
    for object in objects {
        if let Some(&(digest, length)) = by_id.get(object.id.as_str()) {
            object.ciphertext_digest = Some(digest.to_owned());
            object.ciphertext_length = Some(length);
        }
    }
    Ok(checked_at.to_jiff())
}

/// Extends object reclaim deadlines beyond `pin_expires_at` (or database
/// `clock_timestamp()` when `None`) and returns the post-write database clock.
pub(crate) async fn protect_objects(
    connection: &mut PgConnection,
    ids: &[Uuid7],
    orphan_seconds: i32,
    pin_expires_at: Option<jiff::Timestamp>,
) -> Result<jiff::Timestamp> {
    let checked_at: jiff_sqlx::Timestamp =
        sqlx::query_scalar(include_str!("sql/objects_protect.sql"))
            .bind(ids)
            .bind(orphan_seconds.saturating_add(60))
            .bind(pin_expires_at.map(jiff_sqlx::ToSqlx::to_sqlx))
            .fetch_one(connection)
            .await
            .map_err(query(
                "retain objects beyond all admitted URLs and in-flight requests",
            ))?;
    Ok(checked_at.to_jiff())
}

/// Freezes an unpopulated manifest page in place, or locks and returns the
/// existing row on replay or ordinal mismatch, with the post-lock database
/// clock instant.
pub(crate) async fn write_page(
    connection: &mut PgConnection,
    page: &Uuid7,
    checkpoint: &Uuid7,
    base: Option<&Uuid7>,
    digest: &str,
    body: &[u8],
    ordinal: i32,
) -> Result<Option<WrittenPage>> {
    sqlx::query_as(include_str!("sql/page_write.sql"))
        .bind(page)
        .bind(checkpoint)
        .bind(base)
        .bind(digest)
        .bind(body)
        .bind(ordinal)
        .fetch_optional(connection)
        .await
        .map_err(query("freeze immutable manifest page"))
}

/// Records `verified_at` for the objects of `owner` in `uploaded` whose
/// ciphertext an upload froze: the runner saw each one's bound PUT accepted.
/// An identifier of another plan, or of an object no upload froze, records
/// nothing, and the commit's completeness check then refuses.
pub(crate) async fn accept(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    owner: Owner<'_>,
    uploaded: &[Uuid7],
) -> Result<()> {
    sqlx::query(include_str!("sql/objects_accept.sql"))
        .bind(uploaded)
        .bind(workspace)
        .bind(owner.0)
        .bind(owner.1)
        .bind(owner.2)
        .execute(connection)
        .await
        .map_err(query("record the uploads the runner saw accepted"))?;
    Ok(())
}

/// Gives back the content of every unverified object of another plan that can
/// no longer upload, because no writer pin of its plan is unreleased and
/// outlives now: a publication abandoned or dead after its PUTs left them so. Deleting the row
/// records its purge, which waits out every link it was signed for, and the
/// registration that follows makes a new object in its place.
pub(crate) async fn supersede(
    connection: &mut PgConnection,
    (workspace, scope): (&Uuid7, ObjectScope<'_>),
    content: &[String],
    owner: Owner<'_>,
) -> Result<()> {
    let (repository, scope_id) = scope.columns();
    sqlx::query(include_str!("sql/objects_supersede.sql"))
        .bind(workspace)
        .bind(repository)
        .bind(scope_id)
        .bind(content)
        .bind(owner.0)
        .bind(owner.1)
        .bind(owner.2)
        .bind(WRITER)
        .execute(connection)
        .await
        .map_err(query("give back content no live writer can upload"))?;
    Ok(())
}
