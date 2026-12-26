//! A person's first message makes the fleet, its thread and its first turn.

use super::{access, input, render};
use crate::{
    auth::{PersonIdentity, WorkspaceContext},
    handler::connector::github::github_discovery_refusal,
    services::{GithubDirectory as _, TenantPlane},
};
use af_core::{error_code, id::Uuid7};
use af_observability::{FleetOrigin, FleetStep, Telemetry};
use afd_api_wire::access::{GitProvider, InitialFleetRepository};
use afd_api_wire::fleet::CreateFleetRequest;
use afd_approval::repository_basename;
use afd_auth::principal::PersonCredential;
use afd_fleet::upload::{StoreUploadInput, UploadConflictKind, Uploads};
use afd_fleet_lifecycle::{Access, types::CreatedFleet};
use afd_http::handler::{Refusal, fleet_refusal, multipart};
use axum::{
    extract::{Request, State},
    response::Response,
};
use garde::Valid;
use std::sync::Arc;

const EVENT_UPLOAD_CREATE: &str = "fleet_create_upload_failed";
const STATE_ACCEPTED: &str = "accepted";
const STATE_BASENAME_CONFLICT: &str = "basename_conflict";
const DETAIL_DUPLICATE_REPOSITORY: &str = "Each repository may only be selected once.";
const DETAIL_BASENAME_CONFLICT: &str = "Two selected repositories share the same folder name; choose repositories with distinct names.";

#[cfg_attr(feature = "openapi", utoipa::path(
    post, path = "/v1/workspaces/{workspace_id}/fleets", operation_id = "create_fleet",
    tag = afd_http::openapi::tag::FLEETS, summary = "Start a fleet with its first message",
    description = concat!(
        "Creates an active fleet, its thread and its first turn from JSON or `multipart/form-data`. ",
        "Multipart requests carry a leading `request` JSON part (with UUIDv7 `operation_id`) ",
        "followed by `file` parts up to 20 MiB each; `message` may be empty when files are attached. ",
        "The fleet runs on `model_ref`, or on the workspace's selected model when omitted. ",
        "Retry with the same `operation_id` and body to receive the same fleet with `replayed: true`. ",
        "The same key with another body or file answers 409 `UZ-FLEET-004`. ",
        "A key whose fleet was deleted answers 410 `UZ-FLEET-006`. ",
        "Files require object storage; deployments without it return 503 `UZ-AGT-028`.",
    ),
    params(afd_http::openapi::path::Workspace),
    request_body(content(
        (CreateFleetRequest = "application/json"),
        (afd_api_wire::fleet::CreateFleetMultipart = "multipart/form-data"),
    )),
    responses((status = 201, body = afd_api_wire::fleet::CreatedFleet<'_>, description = "The new fleet and its first turn", headers(("Location" = String), ("ETag" = String))),
        (status = 200, body = afd_api_wire::fleet::CreatedFleet<'_>, description = "A repeat of an earlier create: the same fleet and turn", headers(("Location" = String), ("ETag" = String))),
        (status = 400, description = "Invalid message, key, model, name, or multipart body"),
        (status = 409, description = "No usable model (`UZ-FLEET-005`), a taken name (`UZ-AGT-006`), or a key used with another body (`UZ-FLEET-004`)"),
        (status = 410, description = "The key's fleet was deleted (`UZ-FLEET-006`)"),
        (status = 413, description = "Body or uploaded file exceeds size limit"),
        (status = 502, description = "GitHub repository verification failed (`UZ-CONN-003`)"),
        (status = 503, description = "Upload storage unavailable (`UZ-AGT-028`) or datastore unavailable"),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn create<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    request: Request,
) -> Result<Response, Refusal> {
    if services.platform_admin_workspace() == Some(&owned.workspace) {
        let error = afd_fleet_lifecycle::Error::system_workspace();
        let (event, reason, error_code) = (
            &"system_workspace_write_refused",
            &"fleet_create",
            error.code().as_str(),
        );
        tracing::warn!(event, reason, error_code);
        return Err(fleet_refusal(error));
    }
    let created = if multipart::is_multipart(request.headers()) {
        create_multipart(services.as_ref(), &owned, &person, request).await?
    } else {
        let body =
            multipart::read_bounded_body(request.into_body(), af_wire::protocol::MESSAGE_BYTES_MAX)
                .await?;
        let parsed = input::create(&body)?;
        let who = access(&owned, &person);
        create_verified_json(services.as_ref(), &owned.tenant, who, &parsed).await?
    };
    if !created.replayed {
        services.analytics().report(&Telemetry::Fleet {
            actor: Some(person.subject().to_owned()),
            step: FleetStep::Created {
                fleet_id: created.fleet.id.clone(),
                origin: origin(person.person().credential()),
            },
        });
    }
    render::created(services.as_ref(), &owned.workspace, created).await
}

async fn create_verified_json<D: TenantPlane>(
    services: &D,
    tenant: &Uuid7,
    who: Access<'_>,
    parsed: &Valid<CreateFleetRequest>,
) -> Result<CreatedFleet, Refusal> {
    let github_repos = validate_initial_repositories(&parsed.repositories)?;
    let now = services.now();
    if !github_repos.is_empty() {
        if let Some(replayed) = services
            .creations()
            .try_replay(who, parsed, now)
            .await
            .map_err(fleet_refusal)?
        {
            return Ok(replayed);
        }
        services
            .github()
            .verify_repositories(tenant, &github_repos)
            .await
            .map_err(github_discovery_refusal)?;
    }
    services
        .creations()
        .create(who, parsed, now)
        .await
        .map_err(fleet_refusal)
}

async fn create_without_files<D: TenantPlane>(
    services: &D,
    tenant: &Uuid7,
    who: Access<'_>,
    parsed: &Valid<CreateFleetRequest>,
) -> Result<CreatedFleet, Refusal> {
    if parsed.message.is_empty() {
        return Err(Refusal::malformed(input::empty_message_detail()));
    }
    create_verified_json(services, tenant, who, parsed).await
}

async fn create_multipart<D: TenantPlane>(
    services: &D,
    owned: &crate::auth::Owned,
    person: &PersonIdentity,
    request: Request,
) -> Result<CreatedFleet, Refusal> {
    let (parsed, mut form) =
        multipart::open_multipart(request, input::create_allowing_empty).await?;
    let who = access(owned, person);
    let github_repos = validate_initial_repositories(&parsed.repositories)?;
    let Some(first_part) = multipart::next_file_part(&mut form, || {
        ensure_storage_ready(services.uploads(), &owned.workspace, None)
    })
    .await?
    else {
        return create_without_files(services, &owned.tenant, who, &parsed).await;
    };
    let operation = Uuid7::parse(&parsed.operation_id)
        .map_err(|_bad| Refusal::malformed(input::DETAIL_OPERATION_ID))?;
    let (fleet_id, replayed_shell) = if github_repos.is_empty() {
        services
            .creations()
            .ensure_fleet(who, &parsed, services.now())
            .await
            .map_err(fleet_refusal)?
    } else if let Some(existing_fleet) = services
        .creations()
        .try_replay_shell(who, &parsed)
        .await
        .map_err(fleet_refusal)?
    {
        (existing_fleet, true)
    } else {
        services
            .github()
            .verify_repositories(&owned.tenant, &github_repos)
            .await
            .map_err(github_discovery_refusal)?;
        services
            .creations()
            .ensure_fleet(who, &parsed, services.now())
            .await
            .map_err(fleet_refusal)?
    };
    let upload_ids = store_create_parts(
        services.uploads(),
        &owned.workspace,
        &fleet_id,
        &operation,
        first_part,
        &mut form,
    )
    .await?;
    services
        .creations()
        .finish_first_turn(
            who,
            &fleet_id,
            &operation,
            replayed_shell,
            &parsed.message,
            &upload_ids,
        )
        .await
        .map_err(fleet_refusal)
}

async fn store_create_parts(
    uploads: &Uploads,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    operation: &Uuid7,
    first_part: multipart::UploadedPart,
    form: &mut multipart::MultipartParts,
) -> Result<Vec<Uuid7>, Refusal> {
    let mut upload_ids =
        vec![store_create_part(uploads, workspace_id, fleet_id, operation, 0, first_part).await?];
    let mut index = 1_usize;
    while let Some(part) = multipart::next_file_part(form, || {
        ensure_storage_ready(uploads, workspace_id, Some(fleet_id))
    })
    .await?
    {
        upload_ids.push(
            store_create_part(uploads, workspace_id, fleet_id, operation, index, part).await?,
        );
        index += 1;
    }
    Ok(upload_ids)
}

fn ensure_storage_ready(
    uploads: &Uploads,
    workspace_id: &Uuid7,
    fleet_id: Option<&Uuid7>,
) -> Result<(), Refusal> {
    if uploads.is_configured() {
        Ok(())
    } else {
        uploads.log_storage_unavailable(workspace_id, fleet_id);
        Err(Refusal::coded(
            error_code::UPLOAD_STORAGE_UNAVAILABLE,
            afd_fleet::error::detail::DETAIL_UPLOAD_STORAGE_UNAVAILABLE,
        ))
    }
}

async fn store_create_part(
    uploads: &Uploads,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    operation_id: &Uuid7,
    part_index: usize,
    part: multipart::UploadedPart,
) -> Result<Uuid7, Refusal> {
    uploads
        .store_part(StoreUploadInput {
            workspace_id: workspace_id.clone(),
            fleet_id: fleet_id.clone(),
            operation_id: operation_id.clone(),
            part_index,
            conflict_kind: UploadConflictKind::Create,
            name: part.name,
            declared_media_type: part.declared_media_type,
            bytes: part.bytes,
        })
        .await
        .map(|stored| stored.id)
        .map_err(|error| {
            if error.code() == error_code::FLEET_REPLAY {
                Refusal::conflict_at(EVENT_UPLOAD_CREATE, STATE_ACCEPTED)(error)
            } else {
                Refusal::at(EVENT_UPLOAD_CREATE)(error)
            }
        })
}

/// Validates initial checkout repositories unconditionally before any replay
/// shortcut or fleet creation: rejects duplicate entries and checkout folder
/// basename collisions (`UZ-AGT-034`), and returns the GitHub repository names
/// requiring organization installation verification.
fn validate_initial_repositories(
    repositories: &[InitialFleetRepository],
) -> Result<Vec<String>, Refusal> {
    if repositories.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen_repos: std::collections::BTreeSet<(&'static str, String)> =
        std::collections::BTreeSet::new();
    let mut seen_basenames: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut github_repos = Vec::new();
    for entry in repositories {
        let trimmed = entry.repository.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !seen_repos.insert((entry.provider.as_str(), lower)) {
            return Err(Refusal::malformed(DETAIL_DUPLICATE_REPOSITORY));
        }
        let base = repository_basename(trimmed).to_ascii_lowercase();
        if !seen_basenames.insert(base) {
            return Err(Refusal::conflict(
                error_code::FLEET_REPOSITORY_CONFLICT,
                DETAIL_BASENAME_CONFLICT,
                STATE_BASENAME_CONFLICT,
            ));
        }
        if entry.provider == GitProvider::Github {
            github_repos.push(trimmed.to_owned());
        }
    }
    Ok(github_repos)
}

/// Where a first message came from, by the class of the credential that sent it.
const fn origin(credential: &PersonCredential) -> FleetOrigin {
    match credential {
        PersonCredential::SessionToken { .. } => FleetOrigin::Dashboard,
        PersonCredential::CliSession => FleetOrigin::Cli,
        // No tool creates a fleet; an app that did would be an API caller.
        PersonCredential::TenantApiKey | PersonCredential::McpGrant { .. } => FleetOrigin::Api,
    }
}

#[cfg(test)]
mod tests {
    use af_observability::FleetOrigin;
    use afd_auth::principal::PersonCredential;

    use super::origin;

    #[test]
    fn a_browser_session_is_the_dashboard_and_a_terminal_credential_the_command_line() {
        assert_eq!(
            origin(&PersonCredential::SessionToken {
                workspace_scope: None
            }),
            FleetOrigin::Dashboard
        );
        assert_eq!(origin(&PersonCredential::CliSession), FleetOrigin::Cli);
    }

    #[test]
    fn an_api_key_fleet_is_labelled_api() {
        let labelled = origin(&PersonCredential::TenantApiKey);
        assert_eq!(labelled, FleetOrigin::Api);
        assert_eq!(labelled.as_str(), "api");
    }
}
