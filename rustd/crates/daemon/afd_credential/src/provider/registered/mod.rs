//! An explicit owner model reference, independent of the owner's runtime default.
//!
//! The caller supplies its connection so dispatch authorization and the pinned
//! model read can share one transaction. This read never opens a credential.

mod key;
mod sql;

pub use key::RegisteredRoute;

use std::time::Duration;

use af_core::id::Uuid7;
use af_wire::inference::ModelInference;
use sqlx::types::Json;
use sqlx::{Connection as _, PgConnection};

use crate::error::{Result, query};

/// Stable reference to the deployment's currently configured platform default.
pub const PLATFORM_MODEL_REF: &str = "platform-default";
pub(super) const CONTEXT: &str = "resolve registered owner model";

/// A reference that routes: its non-secret facts, the credential that calls it,
/// and the host its saved settings dial.
pub(super) struct Registration {
    pub(super) model: RegisteredModel,
    pub(super) workspace_id: Uuid7,
    pub(super) key_name: String,
    pub(super) inference_host: Box<str>,
    /// What a platform read returned, which keys its cache entry; a tenant
    /// entry carries none and is never cached.
    pub(super) observed: Option<super::cache::Observed>,
}

/// Non-secret facts selected by an explicit reference.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RegisteredModel {
    /// Opaque tenant registry reference, or the explicit platform reference.
    pub reference: Box<str>,
    /// Provider whose approved transport must support this model.
    pub provider: Box<str>,
    /// Provider model identifier, never supplied separately by a runner.
    pub model: Box<str>,
    /// Optional endpoint restriction carried by the credential.
    pub base_url: Option<Box<str>>,
    /// Persisted non-secret settings, pinned by the catalogue generation.
    pub inference: Option<ModelInference>,
    /// Priced catalogue context window.
    pub context_window_tokens: i32,
    /// Fresh input nanos per million tokens.
    pub input_nanos_per_million: i64,
    /// Output nanos per million tokens.
    pub output_nanos_per_million: i64,
    /// The selected model/credential/catalogue generation.
    pub resolution_version: Box<str>,
    /// Whether provider costs are paid by the platform wallet.
    pub platform_managed: bool,
    /// Explicit effort configured for the shared platform model, if any.
    pub configured_effort: Option<af_wire::reasoning::Effort>,
}

/// One [`sql::ENTRY`] or [`sql::PLATFORM`] row, by the names both give.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct RegisteredRow {
    provider: String,
    model: String,
    context_window_tokens: i32,
    input_nanos_per_million: i64,
    output_nanos_per_million: i64,
    resolution_version: String,
    workspace_id: Uuid7,
    key_name: String,
    base_url: Option<String>,
    inference: Option<Json<ModelInference>>,
    /// Returned by the platform read only: `entry.sql` leaves them out.
    #[sqlx(default)]
    catalogue_version: Option<i64>,
    #[sqlx(default)]
    reasoning_effort: Option<Json<af_wire::reasoning::Effort>>,
    #[sqlx(default)]
    secret_id: Option<Uuid7>,
    /// The digest of what the secret holds, and of the endpoint beside it.
    #[sqlx(default)]
    secret_digest: Option<String>,
    /// What is left of the matched price window, in whole milliseconds on the
    /// database's clock; absent when the window has no end.
    #[sqlx(default)]
    valid_for_ms: Option<i64>,
}

impl RegisteredRow {
    /// The non-secret facts, as selected by `reference`.
    fn metadata(&self, reference: &str) -> RegisteredModel {
        RegisteredModel {
            reference: reference.into(),
            provider: self.provider.as_str().into(),
            model: self.model.as_str().into(),
            base_url: self.base_url.as_deref().map(Into::into),
            inference: self.inference.as_ref().map(|settings| settings.0.clone()),
            context_window_tokens: self.context_window_tokens,
            input_nanos_per_million: self.input_nanos_per_million,
            output_nanos_per_million: self.output_nanos_per_million,
            resolution_version: self.resolution_version.as_str().into(),
            platform_managed: reference == PLATFORM_MODEL_REF,
            configured_effort: self.reasoning_effort.as_ref().map(|level| level.0),
        }
    }

    /// Converts a decoded row into a routable [`Registration`], or `None` when
    /// saved settings are absent or do not route within the model's context and
    /// the credential's endpoint.
    pub(super) fn into_registration(self, reference: &str) -> Option<Registration> {
        let model = self.metadata(reference);
        let inference = model.inference.as_ref()?;
        let context = u32::try_from(model.context_window_tokens).unwrap_or_default();
        let route = match af_providers::settings::Configured::new(inference, context) {
            Ok(route) if route.accepts_endpoint(model.base_url.as_deref()) => route,
            _ => return None,
        };
        let inference_host = route.into_host();
        let observed = match (self.catalogue_version, self.secret_id, self.secret_digest) {
            (Some(catalogue), Some(secret), Some(digest)) => Some(super::cache::Observed {
                key: super::cache::PlatformKeyKey::observed(catalogue, secret, digest),
                window: self.valid_for_ms.map(window_left),
            }),
            _ => None,
        };
        Some(Registration {
            model,
            workspace_id: self.workspace_id,
            key_name: self.key_name,
            inference_host,
            observed,
        })
    }
}

/// Resolves exactly `reference` for the workspace owner, without fallback.
///
/// # Errors
/// Reports a failed statement; missing credentials, entries, prices and
/// inference settings answer `None`. The reference is opaque even when today's
/// entries use UUIDs.
pub async fn registered_model(
    connection: &mut PgConnection,
    owner: &Uuid7,
    reference: &str,
) -> Result<Option<RegisteredModel>> {
    Ok(read(connection, owner, reference)
        .await?
        .map(|registration| registration.model))
}

/// The routable registration for `reference`, or nothing when the row is
/// absent, carries no saved settings, or its settings do not route within the
/// model's context and the credential's endpoint.
pub(super) async fn read(
    connection: &mut PgConnection,
    owner: &Uuid7,
    reference: &str,
) -> Result<Option<Registration>> {
    // An entry is named by its id, a UUIDv7: any other reference names none.
    let entry = if reference == PLATFORM_MODEL_REF {
        None
    } else {
        let Ok(entry) = Uuid7::parse(reference) else {
            return Ok(None);
        };
        Some(entry)
    };
    // A savepoint inside the caller's transaction, a transaction of its own
    // on a bare connection: either way the locks below are taken in order and
    // held together. See `sql`'s lock order.
    let mut ordered = connection.begin().await.map_err(query(CONTEXT))?;
    sqlx::query(sql::LOCK_CATALOGUE)
        .execute(&mut *ordered)
        .await
        .map_err(query(CONTEXT))?;
    let (credential, statement) = if entry.is_none() {
        (sqlx::query(sql::LOCK_PLATFORM_CREDENTIAL), sql::PLATFORM)
    } else {
        let credential = sqlx::query(sql::LOCK_ENTRY_CREDENTIAL)
            .bind(owner)
            .bind(entry.as_ref());
        (credential, sql::ENTRY)
    };
    credential
        .execute(&mut *ordered)
        .await
        .map_err(query(CONTEXT))?;
    let row = entry
        .as_ref()
        .map_or_else(
            || {
                sqlx::query_as::<_, RegisteredRow>(statement)
                    .bind(owner)
                    .bind(afd_billing::nanos::MS_PER_SEC)
            },
            |entry| {
                sqlx::query_as::<_, RegisteredRow>(statement)
                    .bind(owner)
                    .bind(entry)
            },
        )
        .fetch_optional(&mut *ordered)
        .await
        .map_err(query(CONTEXT))?;
    ordered.commit().await.map_err(query(CONTEXT))?;
    Ok(row.and_then(|row| row.into_registration(reference)))
}

/// The span the database measured, as a duration.
///
/// A negative reading cannot come from a window the statement found open, and
/// reads as no time left: the entry it keys would be a miss at once, the safe
/// side of a value that should not exist.
fn window_left(millis: i64) -> Duration {
    Duration::from_millis(u64::try_from(millis).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::window_left;

    /// A reading the statement should never produce still ends the entry.
    #[test]
    fn a_negative_window_reading_leaves_no_time() {
        assert_eq!(window_left(-1), Duration::ZERO);
        assert_eq!(window_left(0), Duration::ZERO);
        assert_eq!(window_left(1_500), Duration::from_millis(1_500));
    }

    /// Fixture fleets seeded through `afd_db` run on this reference, so the
    /// two spellings are one.
    #[test]
    fn a_fixture_fleet_runs_on_the_platform_default() {
        assert_eq!(
            super::PLATFORM_MODEL_REF,
            afd_db::test_util::FIXTURE_MODEL_REF
        );
    }
}
