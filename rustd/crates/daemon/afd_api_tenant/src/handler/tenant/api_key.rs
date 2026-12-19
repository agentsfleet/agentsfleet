//! The four verbs over a user's provider-managed (`ak_...`) API keys.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::paging::{Boundary as _, Page};
use afd_api_wire::tenant::{
    ApiKeySummary, MintApiKeyRequest, MintedApiKeyResponse, PageResponse, PatchApiKeyRequest,
    RevokedApiKeyResponse,
};
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, KeyName, KeyRow, Listing, MintRequest, Revealed, Revoked,
};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use http::{HeaderValue, StatusCode, header};

use crate::auth::PersonIdentity;
use crate::handler::Refusal;
use crate::services::{TenantKeys as _, TenantPlane};

use super::{DETAIL_MALFORMED_BODY, parameter, tenant_of};

const EVENT_MINT: &str = "apikey_mint_failed";
const EVENT_LIST: &str = "apikey_list_failed";
const EVENT_REVOKE: &str = "apikey_revoke_failed";
const EVENT_DELETE: &str = "apikey_delete_failed";
const EVENT_TENANT: &str = "apikey_tenant_unresolved";

const DETAIL_PATCH_BODY: &str = "PATCH body must be {\"active\": false}";
const DETAIL_NO_TENANT: &str =
    "Tenant context required; bootstrap principals cannot manage tenant API keys";

/// `POST /v1/api-keys` — create an identity-provider API key, revealing it once.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/api-keys",
    tag = afd_http::openapi::tag::API_KEYS,
    operation_id = "create_api_key",
    summary = "Create an account API key",
    description = concat!(
        "Creates an identity-provider API key beginning with `ak_` that acts as you. ",
        "The key secret is returned once; save it securely. No key hashes are stored ",
        "in the platform database.",
    ),
    request_body = MintApiKeyRequest<'_>,
    params(),
    responses(
        (status = 201, description = afd_http::openapi::CREATED, body = MintedApiKeyResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn mint<D: TenantPlane>(
    State(services): State<Arc<D>>,
    identity: PersonIdentity,
    body: Bytes,
) -> Result<Response, Refusal> {
    let person = identity.person();
    let request = afd_http::handler::read_body::<MintApiKeyRequest<'_>>(&body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_BODY))?;
    let name = KeyName::parse(&request.key_name).map_err(Refusal::at(EVENT_MINT))?;
    let _tenant = tenant_of(&services, person, DETAIL_NO_TENANT, EVENT_TENANT).await?;

    let mint = MintRequest {
        subject: person.subject(),
        name,
    };
    let revealed = services
        .api_keys()
        .mint(&mint, services.now())
        .await
        .map_err(Refusal::at(EVENT_MINT))?;
    Ok(revealed_response(&revealed))
}

/// `GET /v1/api-keys` — the caller's API keys, as metadata.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/api-keys",
    tag = afd_http::openapi::tag::API_KEYS,
    operation_id = "list_api_keys",
    summary = "List account API keys",
    description = concat!(
        "Lists your API key metadata from the identity provider without secrets. ",
        "Continue with `next_cursor`, keeping the same sort order.",
    ),
    params(
        ("starting_after" = Option<String>, Query, description = "Use the previous response's `next_cursor` unchanged, with the same sort order."),
        ("limit" = Option<String>, Query),
        ("sort" = Option<String>, Query),
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = PageResponse<'_, ApiKeySummary<'_>>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    identity: PersonIdentity,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let person = identity.person();
    let query = query.unwrap_or_default();
    let ceiling = services.pages().list;
    let decoded_cursor = afd_http::handler::decoded_parameter(&query, "starting_after")
        .map_err(|_bad| Refusal::malformed("Invalid starting_after cursor"))?;
    let page = Page::<ApiKeySort>::parse(
        |name| {
            if name == "starting_after" {
                decoded_cursor.as_deref()
            } else {
                parameter(&query, name)
            }
        },
        ceiling,
    )
    .map_err(|refusal| afd_http::paging::refused(refusal, ceiling))?;
    let _tenant = tenant_of(&services, person, DETAIL_NO_TENANT, EVENT_TENANT).await?;

    let listing = services
        .api_keys()
        .list(person.subject(), &page)
        .await
        .map_err(Refusal::at(EVENT_LIST))?;
    Ok(Json(page_response(&listing, &page)).into_response())
}

/// `PATCH /v1/api-keys/{id}` — revoke one.
#[cfg_attr(feature = "openapi", utoipa::path(
    patch,
    path = "/v1/api-keys/{id}",
    tag = afd_http::openapi::tag::API_KEYS,
    operation_id = "revoke_api_key",
    summary = "Revoke an account API key",
    description = concat!(
        "Set `active` to false to revoke the key at the identity provider and evict ",
        "it from cache immediately. Revoked keys cannot be reactivated; create a new key instead.",
    ),
    request_body = PatchApiKeyRequest,
    params(
        afd_http::openapi::path::ApiKeyId,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = RevokedApiKeyResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn revoke<D: TenantPlane>(
    State(services): State<Arc<D>>,
    identity: PersonIdentity,
    Path(key_id): Path<String>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let person = identity.person();
    let key = KeyId::parse(&key_id).map_err(Refusal::at(EVENT_REVOKE))?;
    let request = afd_http::handler::read_body::<PatchApiKeyRequest>(&body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_PATCH_BODY))?;
    let intent = Deactivation::parse(request.active).map_err(Refusal::at(EVENT_REVOKE))?;
    let _tenant = tenant_of(&services, person, DETAIL_NO_TENANT, EVENT_TENANT).await?;

    let revoked = services
        .api_keys()
        .revoke(person.subject(), key, intent)
        .await
        .map_err(Refusal::at(EVENT_REVOKE))?;
    Ok(Json(revoked_response(&revoked)).into_response())
}

/// `DELETE /v1/api-keys/{id}` — remove one that is already revoked.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/api-keys/{id}",
    tag = afd_http::openapi::tag::API_KEYS,
    operation_id = "delete_api_key",
    summary = "Delete a revoked account API key",
    description = concat!(
        "Deletes a revoked API key from the identity provider. An active key returns ",
        "409 `UZ-APIKEY-008`.",
    ),
    params(
        afd_http::openapi::path::ApiKeyId,
    ),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn delete<D: TenantPlane>(
    State(services): State<Arc<D>>,
    identity: PersonIdentity,
    Path(key_id): Path<String>,
) -> Result<Response, Refusal> {
    let person = identity.person();
    let key = KeyId::parse(&key_id).map_err(Refusal::at(EVENT_DELETE))?;
    let _tenant = tenant_of(&services, person, DETAIL_NO_TENANT, EVENT_TENANT).await?;

    services
        .api_keys()
        .delete(person.subject(), key)
        .await
        .map_err(Refusal::at(EVENT_DELETE))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn revealed_response(revealed: &Revealed) -> Response {
    (
        StatusCode::CREATED,
        [(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, max-age=0"),
        )],
        Json(MintedApiKeyResponse {
            id: Cow::Borrowed(revealed.id.as_str()),
            key_name: Cow::Borrowed(&revealed.name),
            key: Cow::Borrowed(revealed.credential.expose()),
            created_at: revealed.created_at,
        }),
    )
        .into_response()
}

fn revoked_response(revoked: &Revoked) -> RevokedApiKeyResponse<'_> {
    RevokedApiKeyResponse {
        id: Cow::Borrowed(revoked.id.as_str()),
        active: false,
        revoked_at: revoked.revoked_at,
    }
}

fn page_response<'rows>(
    listing: &'rows Listing,
    page: &Page<ApiKeySort>,
) -> PageResponse<'rows, ApiKeySummary<'rows>> {
    let full = u32::try_from(listing.keys.len()).is_ok_and(|count| count == page.limit);
    let next_cursor = full
        .then(|| listing.keys.last())
        .flatten()
        .map(|last| Cow::Owned(last.cursor(page.sort).to_string()));
    PageResponse {
        items: listing.keys.iter().map(summary).collect(),
        total: listing.total,
        next_cursor,
    }
}

fn summary(key: &KeyRow) -> ApiKeySummary<'_> {
    ApiKeySummary {
        id: Cow::Borrowed(&key.id),
        key_name: Cow::Borrowed(&key.name),
        display_suffix: None,
        active: key.active(),
        created_at: key.created_at,
        revoked_at: key.revoked_at,
    }
}
