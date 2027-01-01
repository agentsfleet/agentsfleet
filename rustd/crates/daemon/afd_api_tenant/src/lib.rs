//! Tenant-facing HTTP adapters.
//!
//! API-key, command-line credential, workspace, billing, and model handlers
//! live here so changes to tenant surfaces compile independently of runner and
//! operator handlers.

#![deny(unused_crate_dependencies)]
#![deny(clippy::self_named_module_files)]

use afd_http::{auth, request_id, route};

pub mod services;

pub(crate) mod handler;

// The document generator, compiled only when it is asked for.
#[cfg(feature = "openapi")]
pub mod openapi;
pub use handler::{fleet, secret, tenant};

use std::sync::Arc;

use afd_http::handler::setup_input::TEXT_BODY_BYTES_MAX;
use axum::extract::DefaultBodyLimit;
use axum::routing::{MethodRouter, delete, get, patch, post, put};
use route::{AppRoute, AuthRoute, FleetRoute, TenantRoute, WorkspaceRoute};
use services::TenantPlane;

/// `router`, reading request bodies up to `max` bytes in place of axum's
/// 2 MiB default: a route whose body carries text at the one ceiling
/// (`af_validate::TEXT_MAX_CHARS`), every character at its widest escape.
fn reading<D: TenantPlane>(router: MethodRouter<Arc<D>>, max: usize) -> MethodRouter<Arc<D>> {
    router.layer(DefaultBodyLimit::max(max))
}

/// Selects the tenant-owned handler for an authentication route.
pub fn auth_handler_for<D: TenantPlane>(verb: AuthRoute) -> Option<MethodRouter<Arc<D>>> {
    match verb {
        AuthRoute::CliConfig => Some(get(handler::auth::cli_config::<D>)),
        AuthRoute::IdentityEventClerk => None,
    }
}

/// Selects the handler for a tenant-owned route.
pub fn tenant_handler_for<D: TenantPlane>(verb: TenantRoute) -> Option<MethodRouter<Arc<D>>> {
    match verb {
        TenantRoute::ApiKeys => Some(get(tenant::list::<D>).post(tenant::mint::<D>)),
        TenantRoute::ApiKey => Some(patch(tenant::revoke::<D>).delete(tenant::delete::<D>)),
        TenantRoute::CurrentUser => Some(get(tenant::current_user::<D>)),
        TenantRoute::Invites => {
            Some(get(tenant::invite::list::<D>).post(tenant::invite::create::<D>))
        }
        TenantRoute::Invite => Some(delete(tenant::invite::revoke::<D>)),
        TenantRoute::InviteEmail => Some(post(tenant::invite_email::send::<D>)),
        TenantRoute::Members => Some(get(tenant::member::list::<D>)),
        TenantRoute::Member => Some(delete(tenant::member::remove::<D>)),
        TenantRoute::InvitesForMe => Some(get(tenant::invite::waiting::<D>)),
        TenantRoute::InviteAcceptance => Some(post(tenant::invite::accept::<D>)),
        TenantRoute::Billing => Some(get(tenant::billing_snapshot::<D>)),
        TenantRoute::BillingCharges => Some(get(tenant::billing_charges::<D>)),
        TenantRoute::BillingReport => Some(get(tenant::billing_report::report::<D>)),
        TenantRoute::BillingActivityCharges => Some(get(tenant::billing_report::removed)),
        TenantRoute::Workspaces => Some(get(tenant::list_workspaces::<D>)),
        TenantRoute::CreateWorkspace => Some(post(tenant::create_workspace::<D>)),
        TenantRoute::ModelLibrary => Some(get(tenant::catalogue::<D>)),
        TenantRoute::Provider => Some(
            get(tenant::provider_view::<D>)
                .put(tenant::provider_apply::<D>)
                .delete(tenant::provider_reset::<D>),
        ),
        TenantRoute::ModelEntries => Some(reading(
            get(tenant::list_model_entries::<D>).post(tenant::create_model_entry::<D>),
            TEXT_BODY_BYTES_MAX,
        )),
        TenantRoute::ModelEntry => Some(reading(
            patch(tenant::update_model_entry::<D>).delete(tenant::remove_model_entry::<D>),
            TEXT_BODY_BYTES_MAX,
        )),
    }
}

/// Selects the handler for a workspace collection or item route.
pub fn workspace_handler_for<D: TenantPlane>(verb: WorkspaceRoute) -> Option<MethodRouter<Arc<D>>> {
    match verb {
        WorkspaceRoute::Models => Some(handler::models::private(get(handler::models::list::<D>))),
        WorkspaceRoute::Fleets => Some(
            get(fleet::list::<D>)
                .merge(post(fleet::native::create::create::<D>).layer(DefaultBodyLimit::disable())),
        ),
        WorkspaceRoute::Secrets => {
            let router = get(secret::list::<D>).post(secret::store::<D>);
            Some(reading(router, TEXT_BODY_BYTES_MAX))
        }
        WorkspaceRoute::Secret => {
            let router = put(secret::replace::<D>).delete(secret::remove::<D>);
            Some(reading(router, TEXT_BODY_BYTES_MAX))
        }
        WorkspaceRoute::Onboarding => Some(get(handler::onboarding::read::<D>)),
        WorkspaceRoute::Approvals => Some(get(handler::approval::list::<D>)),
        WorkspaceRoute::Approval => Some(get(handler::approval::detail::<D>)),
        WorkspaceRoute::ApprovalResolve => {
            let router = post(handler::approval::resolve::resolve::<D>);
            Some(reading(router, TEXT_BODY_BYTES_MAX))
        }
        WorkspaceRoute::Turns => Some(get(handler::turn::workspace_list::<D>)),
        WorkspaceRoute::TurnsStream => Some(get(handler::stream::workspace::<D>)),
        WorkspaceRoute::Members => Some(get(tenant::member::in_workspace::<D>)),
    }
}

/// Selects the handler for a route scoped to one fleet.
pub fn fleet_handler_for<D: TenantPlane>(verb: FleetRoute) -> Option<MethodRouter<Arc<D>>> {
    match verb {
        FleetRoute::Detail => Some(reading(
            get(fleet::native::read::one::<D>)
                .patch(fleet::native::patch::change::<D>)
                .delete(fleet::detail::purge::<D>),
            TEXT_BODY_BYTES_MAX,
        )),
        FleetRoute::Turns => Some(get(handler::turn::fleet_list::<D>)),
        FleetRoute::DurableTasks => Some(get(fleet::durable_tasks::list::<D>)),
        FleetRoute::DurableTask => Some(durable_task()),
        FleetRoute::DurableTaskFiles => Some(get(fleet::durable_tasks::files::list::<D>)),
        FleetRoute::DurableTaskFileDownload => {
            Some(get(fleet::durable_tasks::files::download::<D>))
        }
        FleetRoute::Turn => {
            Some(get(handler::turn::detail::<D>).patch(handler::turn::stop::fleet::<D>))
        }
        FleetRoute::UploadDownload => Some(get(handler::turn::download::read::<D>)),
        FleetRoute::ArtifactDownload => Some(
            get(handler::turn::download::generated::<D>)
                .patch(handler::turn::download::control::<D>),
        ),
        FleetRoute::Item => Some(get(handler::turn::tool_call::read::<D>)),
        FleetRoute::Access => Some(get(handler::access::list::<D>)),
        FleetRoute::AccessRestrictions => Some(post(handler::access::create_restriction::<D>)),
        FleetRoute::AccessRestriction => Some(delete(handler::access::restore_restriction::<D>)),
        FleetRoute::Repositories => {
            Some(get(handler::repository::list::<D>).post(handler::repository::add::<D>))
        }
        FleetRoute::Repository => {
            Some(patch(handler::repository::update::<D>).delete(handler::repository::remove::<D>))
        }
        FleetRoute::Triggers => Some(get(fleet::native::triggers::list::<D>)),
        FleetRoute::Trigger => Some(delete(fleet::native::triggers::remove::<D>)),
        FleetRoute::Memories => Some(get(fleet::memory::list::<D>)),
        FleetRoute::Memory => Some(delete(fleet::memory::forget::<D>)),
        FleetRoute::MemoryAccess => Some(patch(fleet::memory_access::set::<D>)),
        FleetRoute::Messages => Some(
            get(fleet::message::thread::<D>)
                .merge(post(fleet::message_steer::steer::<D>).layer(DefaultBodyLimit::disable())),
        ),
        FleetRoute::TurnsStream => Some(get(handler::stream::fleet::<D>)),
        FleetRoute::Schedules => Some(schedules()),
        FleetRoute::Schedule => Some(schedule()),
        FleetRoute::Subagents => Some(get(fleet::subagents::list::<D>)),
    }
}

/// One durable task: read or update its statements and control state.
fn durable_task<D: TenantPlane>() -> MethodRouter<Arc<D>> {
    let router = get(fleet::durable_tasks::one::<D>).patch(fleet::durable_tasks::change::<D>);
    reading(router, TEXT_BODY_BYTES_MAX)
}

/// A fleet's schedules: the list, and one more of them.
fn schedules<D: TenantPlane>() -> MethodRouter<Arc<D>> {
    let router = get(handler::schedule::list::<D>).post(handler::schedule::create::<D>);
    reading(router, TEXT_BODY_BYTES_MAX)
}

/// One schedule of a fleet.
fn schedule<D: TenantPlane>() -> MethodRouter<Arc<D>> {
    let router = get(handler::schedule::one::<D>)
        .patch(handler::schedule::patch::<D>)
        .delete(handler::schedule::purge::<D>);
    reading(router, TEXT_BODY_BYTES_MAX)
}

/// Selects the handler for a connector route the caller proves with a bearer.
///
/// `Events` is `None` here on purpose: it is the one route in this family
/// proven by a signature over its body rather than by a credential of ours,
/// and it belongs to the ingress plane. Splitting the family this way is what
/// keeps "every handler in that crate is signature-walled" a fact about a
/// compilation unit rather than a per-route claim.
pub fn app_handler_for<D: TenantPlane>(verb: AppRoute) -> Option<MethodRouter<Arc<D>>> {
    match verb {
        AppRoute::Catalog => Some(get(handler::app::catalogue::list::<D>)),
        // GET reads and DELETE forgets, on one template: two verbs on one
        // resource, and there is no PUT beside them because a connection is
        // produced by a consent round-trip and cannot be asserted.
        AppRoute::Status => {
            Some(get(handler::app::status::read::<D>).delete(handler::app::status::disconnect::<D>))
        }
        AppRoute::Connect => Some(post(handler::app::connect::start::<D>)),
        AppRoute::GithubRepositories => Some(get(handler::app::github::repositories::<D>)),
        AppRoute::GithubRepositoryBranches => Some(get(handler::app::github::branches::<D>)),
        AppRoute::Complete => Some(post(handler::app::callback::complete::<D>)),
        AppRoute::Events => None,
        AppRoute::McpServers => {
            let router = get(handler::mcp::read::list::<D>).post(handler::mcp::write::create::<D>);
            Some(reading(router, TEXT_BODY_BYTES_MAX))
        }
        AppRoute::McpServer => {
            let router = get(handler::mcp::read::one::<D>)
                .patch(handler::mcp::write::update::<D>)
                .delete(handler::mcp::write::remove::<D>);
            Some(reading(router, TEXT_BODY_BYTES_MAX))
        }
        AppRoute::McpServerProbe => Some(post(handler::mcp::probe::probe::<D>)),
    }
}
