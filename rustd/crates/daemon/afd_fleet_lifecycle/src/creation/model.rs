//! Which model a fleet runs on: the one a person names, else the workspace
//! owner's selection, resolved and stored at create.

use af_core::id::Uuid7;
use afd_credential::provider::{PLATFORM_MODEL_REF, runtime_model};
use sqlx::PgConnection;

use super::{CONTEXT, sql};
use crate::{
    Result,
    error::{ErrorKind, query},
};

/// The wire spelling for a fleet's stored `tenant_model_id`: the entry's id,
/// or [`PLATFORM_MODEL_REF`] when `None`.
pub(super) fn display_ref(id: Option<&Uuid7>) -> String {
    id.map_or_else(|| PLATFORM_MODEL_REF.to_owned(), ToString::to_string)
}

/// Parses a client-supplied `model_ref` into the typed `tenant_model_id`
/// column (`None` = platform default).
pub(super) fn parse_ref(reference: &str) -> Result<Option<Uuid7>> {
    if reference == PLATFORM_MODEL_REF {
        Ok(None)
    } else {
        Uuid7::parse(reference)
            .map(Some)
            .map_err(|_invalid| ErrorKind::Model.into())
    }
}

/// The model `requested` names, else the owner's selected model, else the
/// platform default (`None`), refused unless it resolves for `tenant`.
///
/// # Errors
/// [`ErrorKind::Model`] when the reference resolves to no runtime model, and
/// datastore failures.
pub(super) async fn resolve(
    connection: &mut PgConnection,
    tenant: &Uuid7,
    requested: Option<&str>,
    has_images: bool,
) -> Result<Option<Uuid7>> {
    let model_id = match requested {
        Some(reference) => parse_ref(reference)?,
        None => sqlx::query_scalar(sql::DEFAULT_MODEL)
            .bind(tenant)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT))?,
    };
    let reference = model_id.as_ref().map_or(PLATFORM_MODEL_REF, Uuid7::as_str);
    let model = runtime_model(connection, tenant, reference)
        .await?
        .ok_or(ErrorKind::Model)?;
    if has_images && model.inference.api == af_wire::inference::InferenceApi::Chat {
        return Err(ErrorKind::ImageModel { model: model.model }.into());
    }
    Ok(model_id)
}

/// Refuses `reference` unless it resolves to a runtime model for `tenant`:
/// configured, priced and credentialed, returning its typed `tenant_model_id`.
///
/// # Errors
/// [`ErrorKind::Model`] for a reference that resolves to nothing, and
/// datastore failures.
pub(super) async fn eligible(
    connection: &mut PgConnection,
    tenant: &Uuid7,
    reference: &str,
) -> Result<Option<Uuid7>> {
    let model_id = parse_ref(reference)?;
    runtime_model(connection, tenant, reference)
        .await?
        .ok_or(ErrorKind::Model)?;
    Ok(model_id)
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
