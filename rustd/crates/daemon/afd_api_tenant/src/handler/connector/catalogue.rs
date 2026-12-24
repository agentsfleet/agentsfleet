//! `GET /v1/workspaces/{workspace_id}/connectors` — what this workspace can
//! connect to, and what it already has.
//!
//! The dashboard renders its connector cards from this and from no hard-coded
//! list, which is the whole reason the endpoint exists: a published app appears
//! here with no release of anything, and a retired one leaves the same way.
//!
//! # `configured` and `connected` are different facts and stay apart
//!
//! One is about the DEPLOYMENT — has an operator vaulted the `<provider>-app`
//! bag — and the other about this workspace. A single "available" flag would
//! collapse two states a person acts on differently: nothing to press versus a
//! button that starts a connect. It would also hide the real combination where
//! a workspace holds a live grant whose app bag was later removed, which still
//! works for the fleets spending it and can no longer be reconnected.

use std::borrow::Cow;
use std::sync::Arc;

use afd_api_wire::connector::{
    ARCHETYPE_APP_INSTALL, ARCHETYPE_OAUTH2, ARCHETYPE_SUBSCRIPTION, CatalogueEntry, HostedSetup,
    TokenSetup,
};
use afd_connector::{Archetype, Catalogued};
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse as _, Response};

use super::EVENT_READ;
use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _};

/// One catalogue row, as the wire renders it.
///
/// The shape and its two archetype spellings are `afd_api_wire::connector`'s.
/// Both strings are a wire shape the dashboard switches on rather than a
/// description this surface is free to improve.
fn entry(row: Catalogued) -> CatalogueEntry<'static> {
    let app = row.app;
    let archetype = match app.provider().archetype() {
        Archetype::AppInstall => ARCHETYPE_APP_INSTALL,
        Archetype::Oauth2 => ARCHETYPE_OAUTH2,
        Archetype::Subscription => ARCHETYPE_SUBSCRIPTION,
    };
    CatalogueEntry {
        id: Cow::Borrowed(&app.id),
        archetype: Cow::Borrowed(archetype),
        display_name: Cow::Borrowed(&app.name),
        description: Cow::Borrowed(&app.description),
        keywords: app
            .keywords
            .iter()
            .map(|word| Cow::Borrowed(word.as_str()))
            .collect(),
        retired: app.retired,
        configured: row.configured,
        connected: row.connected,
        label: row.label.map(Cow::Owned),
        mcp: app.hosted().map(|server| HostedSetup {
            resource: Cow::Borrowed(&server.resource),
            token: server.token.as_ref().map(|token| TokenSetup {
                header: token.header.as_deref().map(Cow::Borrowed),
                hint: Cow::Borrowed(&token.hint),
                read_only: token.read_only,
            }),
        }),
    }
}

/// `GET …/connectors`.
///
/// A bare array rather than an envelope: the list is as long as the published
/// apps, so there is nothing to page and no cursor for an envelope to carry.
///
/// # Errors
/// Reports a datastore that would not answer.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/connectors",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "connector_catalog",
    summary = "List connectors for a workspace",
    description = concat!(
        "Returns the providers available to the workspace. Each item shows ",
        "whether its application is configured and the workspace holds a saved ",
        "connection, plus the connected account label when available. ",
        "This read does not contact providers to check authorization health. ",
        "Requires the `connector:read` scope.",
    ),
    params(
        afd_http::openapi::path::Workspace,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = Vec<CatalogueEntry<'_>>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
) -> Result<Response, Refusal> {
    let catalogue = services
        .connectors()
        .catalogue(services.platform_admin_workspace(), &owned.workspace)
        .await
        .map_err(Refusal::at(EVENT_READ))?;

    let entries: Vec<CatalogueEntry<'_>> = catalogue.into_iter().map(entry).collect();
    Ok(Json(entries).into_response())
}

#[cfg(test)]
mod tests {
    use super::{
        ARCHETYPE_APP_INSTALL, ARCHETYPE_OAUTH2, ARCHETYPE_SUBSCRIPTION, Catalogued, entry,
    };
    use afd_connector::registry::test_apps::{app_entry, native_app, read, with};
    use afd_connector::{App, Provider};
    use serde_json::{Value, json};

    /// A row for one app, in the two states the dashboard acts on.
    const fn row(app: &'static App, configured: bool, connected: bool) -> Catalogued {
        Catalogued {
            app,
            configured,
            connected,
            label: None,
        }
    }

    /// What a client reads for `app`.
    fn rendered(app: &'static App) -> Value {
        serde_json::to_value(entry(row(app, true, false))).unwrap_or_default()
    }

    /// An app's card is its published row, whatever kind of app it is, and only
    /// one reached over an MCP server says anything more.
    #[test]
    fn every_app_renders_what_its_row_lists() {
        assert_eq!(
            rendered(native_app(Provider::Zoho)),
            json!({
                "id": "zoho", "archetype": ARCHETYPE_OAUTH2, "display_name": "Zoho Desk",
                "description": "Answer support tickets", "keywords": ["support"], "retired": false,
                "configured": true, "connected": false, "label": null,
            })
        );

        let changes = json!({
            "keywords": ["docs"], "retired": true,
            "token": {"header": "X-Api-Key", "hint": "Acts as you", "read_only": false},
        });
        let hosted = read(with(app_entry("example-mcp"), &changes));
        assert_eq!(
            hosted.map(rendered),
            Some(json!({
                "id": "example-mcp", "archetype": ARCHETYPE_OAUTH2, "display_name": "example",
                "description": "A fixture app", "keywords": ["docs"], "retired": true,
                "configured": true, "connected": false, "label": null,
                "mcp": {
                    "resource": "https://mcp.example.com/mcp",
                    "token": {"header": "X-Api-Key", "hint": "Acts as you", "read_only": false},
                },
            }))
        );
    }

    /// The archetype is the registry's, spelled as the wire shape.
    ///
    /// The dashboard switches on these strings to decide which connect flow to
    /// start, so a GitHub row rendered as `oauth2` would start a consent
    /// round-trip for a connector that installs an App instead.
    #[test]
    fn each_app_renders_the_kind_of_flow_its_code_runs() {
        for (provider, archetype) in [
            (Provider::GitHub, ARCHETYPE_APP_INSTALL),
            (Provider::Pushover, ARCHETYPE_SUBSCRIPTION),
            (Provider::Slack, ARCHETYPE_OAUTH2),
            (Provider::Zoho, ARCHETYPE_OAUTH2),
            (Provider::Jira, ARCHETYPE_OAUTH2),
            (Provider::Linear, ARCHETYPE_OAUTH2),
        ] {
            let card = entry(row(native_app(provider), true, true));
            assert_eq!(card.archetype, archetype, "`{provider}`");
        }
    }

    /// `configured` and `connected` survive as two independent facts.
    ///
    /// The module note's reason, pinned: one is about the deployment and the
    /// other about this workspace. Collapsing them would hide the combination
    /// that actually happens — a workspace holding a live grant whose app bag
    /// was later removed, which still works for the fleets spending it and can
    /// no longer be reconnected.
    #[test]
    fn the_deployment_fact_and_the_workspace_fact_do_not_collapse() {
        for configured in [false, true] {
            for connected in [false, true] {
                let card = entry(row(native_app(Provider::Slack), configured, connected));
                assert_eq!(card.configured, configured);
                assert_eq!(card.connected, connected);
            }
        }
    }
}
