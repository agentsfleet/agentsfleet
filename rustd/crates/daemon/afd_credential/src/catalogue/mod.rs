//! The workspace owner's model choices: one bounded statement over the owner's
//! configured, priced models, and no key reads.
//!
//! The caller proves the person's membership and binds the walk; this reads
//! one page of it on the caller's transaction.

mod project;
mod sql;
mod types;

pub use self::types::{
    ModelEligibility, ModelPricing, ModelPurpose, ModelsQuery, Page, WorkspaceModel,
};

/// Default per-second active runtime billing rate advertised on workspace model choices.
pub const DEFAULT_RUN_NANOS_PER_SEC: i64 = afd_billing::RUN_NANOS_PER_SEC;

use af_core::{id::Uuid7, paging::Cursor};
use sqlx::PgConnection;

use crate::Result;
use crate::error::{ErrorKind, query};
use crate::provider::PLATFORM_MODEL_REF;

const CONTEXT: &str = "list workspace owner's model choices";

/// One page of `owner`'s model choices for `request`, at most `limit` rows
/// scanned, continuing only a walk bound to `binding`.
///
/// # Errors
/// A continuation bound to another walk (`UZ-MODELS-005`), and datastore
/// failures.
pub async fn page(
    connection: &mut PgConnection,
    owner: &Uuid7,
    binding: &str,
    request: &garde::Valid<ModelsQuery>,
    limit: u32,
) -> Result<Page<WorkspaceModel>> {
    page_with_runtime_rate(
        connection,
        owner,
        binding,
        request,
        limit,
        afd_billing::RUN_NANOS_PER_SEC,
    )
    .await
}

/// [`page`], reporting `run_nanos_per_sec` as each choice's runtime fee.
///
/// # Errors
/// As [`page`].
pub async fn page_with_runtime_rate(
    connection: &mut PgConnection,
    owner: &Uuid7,
    binding: &str,
    request: &garde::Valid<ModelsQuery>,
    limit: u32,
    run_nanos_per_sec: i64,
) -> Result<Page<WorkspaceModel>> {
    let after = boundary(request.starting_after.as_deref(), binding)?;
    let rows: Vec<project::Row> = sqlx::query_as(sql::PAGE)
        .bind(owner)
        .bind(PLATFORM_MODEL_REF)
        .bind(after)
        .bind(i64::from(limit) + 1)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT))?;
    Ok(paged(
        rows,
        limit,
        request.purpose,
        binding,
        run_nanos_per_sec,
    ))
}

fn boundary(raw: Option<&str>, binding: &str) -> Result<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    match Cursor::parse(raw).map_err(|_invalid| ErrorKind::CatalogueCursor)? {
        Cursor::Text { value, id } if value == binding => Ok(Some(id)),
        Cursor::Timestamp { .. } | Cursor::Text { .. } => Err(ErrorKind::CatalogueCursor.into()),
    }
}

fn paged(
    rows: Vec<project::Row>,
    limit: u32,
    purpose: Option<ModelPurpose>,
    binding: &str,
    run_nanos_per_sec: i64,
) -> Page<WorkspaceModel> {
    let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    let mut items = Vec::new();
    let mut last = None;
    for row in rows
        .into_iter()
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
    {
        last = Some(
            Cursor::Text {
                value: binding.to_owned(),
                id: row.reference.clone(),
            }
            .to_string(),
        );
        if let Some(item) = project::eligible(row, purpose, run_nanos_per_sec) {
            items.push(item);
        }
    }
    Page {
        items,
        total: None,
        next_cursor: if more { last } else { None },
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::boundary;
    use af_core::{error_code, paging::Cursor};

    const BINDING: &str = "models:tenant";

    fn text(value: &str, id: &str) -> String {
        Cursor::Text {
            value: value.to_owned(),
            id: id.to_owned(),
        }
        .to_string()
    }

    #[test]
    fn a_model_page_continues_only_from_its_own_walk_and_key_kind() {
        let next = text(BINDING, "gpt-5");
        assert_eq!(
            boundary(Some(&next), BINDING).ok(),
            Some(Some("gpt-5".to_owned()))
        );
        let instant = Cursor::Timestamp {
            at: jiff::Timestamp::UNIX_EPOCH,
            id: "gpt-5".to_owned(),
        }
        .to_string();
        for raw in [text("models:other", "gpt-5"), instant] {
            let refused = boundary(Some(&raw), BINDING).err();
            assert_eq!(
                refused.map(|error| error.code()),
                Some(error_code::MODELS_CURSOR),
                "{raw}"
            );
        }
    }
}
