//! Which model a fleet runs on: the one a person names, else the workspace
//! owner's selection, resolved and stored at create.

use af_core::id::Uuid7;
use afd_api_wire::fleet::CreateFleetRequest;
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

/// Resolves the model and effort carried by either fleet creation path.
pub(super) async fn for_create(
    connection: &mut PgConnection,
    tenant: &Uuid7,
    request: &CreateFleetRequest,
) -> Result<Option<Uuid7>> {
    resolve(
        connection,
        tenant,
        request.model_ref.as_deref(),
        request.reasoning_effort,
    )
    .await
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
    effort: Option<af_wire::reasoning::Effort>,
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
    if let Some(level) = effort.or(model.configured_effort) {
        let options =
            af_wire::reasoning::options(&model.provider, &model.model, &model.inference, None);
        if !options.is_some_and(|options| options.levels.contains(&level)) {
            let detail = if effort.is_none() {
                "Choose an available effort or another model because the shared default reasoning effort is unavailable."
            } else if options.is_none() {
                "This model has no adjustable reasoning effort."
            } else {
                "Choose a reasoning effort listed for the selected model."
            };
            return Err(crate::error::invalid(detail));
        }
    }
    Ok(model_id)
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
