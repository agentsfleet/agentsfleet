//! This plane's half of the `OpenAPI` document.
//!
//! # Why the collector is per plane and not per daemon
//!
//! utoipa resolves `paths(...)` to a `__path_*` item generated beside each
//! handler, and those items cannot be named across a crate boundary when the
//! handler's module is private. This daemon's handlers are `pub(crate)` across
//! four plane crates, so a single collector at the composition root would mean
//! making 65 handlers public to serve a build-time tool. One collector per
//! plane instead, merged by [`afd_api`], and nothing is published that the
//! router does not already serve.
//!
//! # Why the list is hand-kept and what stops it drifting
//!
//! It is a roster, and a roster is the thing somebody forgets. `mistral.rs`
//! keeps the same shape and its list has drifted; utoipa's own answer to that
//! is `OpenApiRouter`, which this daemon rejects because the total match in
//! `mount.rs` is the stronger invariant. What closes the gap here is the
//! coverage gate: a handler annotated and left out of this list is a served
//! route the document does not carry, and the gate names it.

use utoipa::OpenApi as _;

afd_http::plane_collector! {
    /// The collector. Private: [`document`] is the whole of what this module offers.
    struct Plane;
    paths(
        crate::handler::fleet::durable_tasks::read::list,
        crate::handler::fleet::durable_tasks::read::one,
        crate::handler::fleet::durable_tasks::control::change,
        crate::handler::fleet::durable_tasks::files::list,
        crate::handler::fleet::durable_tasks::files::download,
        crate::handler::approval::detail,
        crate::handler::approval::list,
        crate::handler::approval::resolve::resolve,
        crate::handler::auth::cli_config,
        crate::handler::app::callback::complete,
        crate::handler::app::catalogue::list,
        crate::handler::app::connect::start,
        crate::handler::app::github::branches,
        crate::handler::app::github::repositories,
        crate::handler::app::status::disconnect,
        crate::handler::app::status::read,
        crate::handler::mcp::probe::probe,
        crate::handler::mcp::read::list,
        crate::handler::mcp::read::one,
        crate::handler::mcp::write::create,
        crate::handler::mcp::write::remove,
        crate::handler::mcp::write::update,
        crate::handler::models::list,
        crate::handler::turn::detail,
        crate::handler::turn::download::read,
        crate::handler::turn::download::generated,
        crate::handler::turn::download::control,
        crate::handler::turn::stop::fleet,
        crate::handler::turn::tool_call::read,
        crate::handler::turn::fleet_list,
        crate::handler::turn::workspace_list,
        crate::handler::fleet::native::patch::change,
        crate::handler::fleet::detail::purge,
        crate::handler::fleet::native::read::one,
        crate::handler::fleet::native::create::create,
        crate::handler::fleet::native::triggers::list,
        crate::handler::fleet::native::triggers::remove,
        crate::handler::fleet::list,
        crate::handler::fleet::memory::forget,
        crate::handler::fleet::memory::list,
        crate::handler::fleet::memory_access::set,
        crate::handler::fleet::message_steer::steer,
        crate::handler::fleet::message::thread,
        crate::handler::fleet::subagents::list,
        crate::handler::access::create_restriction,
        crate::handler::access::list,
        crate::handler::access::restore_restriction,
        crate::handler::repository::add,
        crate::handler::repository::list,
        crate::handler::repository::remove,
        crate::handler::repository::update,
        crate::handler::onboarding::read,
        crate::handler::schedule::read::list,
        crate::handler::schedule::read::one,
        crate::handler::schedule::write::create,
        crate::handler::schedule::write::patch,
        crate::handler::schedule::write::purge,
        crate::handler::secret::list,
        crate::handler::secret::remove,
        crate::handler::secret::replace,
        crate::handler::secret::store,
        crate::handler::stream::fleet,
        crate::handler::stream::workspace,
        crate::handler::tenant::api_key::delete,
        crate::handler::tenant::api_key::list,
        crate::handler::tenant::api_key::mint,
        crate::handler::tenant::api_key::revoke,
        crate::handler::tenant::billing::charges,
        crate::handler::tenant::billing::snapshot,
        crate::handler::tenant::billing_report::report,
        crate::handler::tenant::billing_report::removed,
        crate::handler::tenant::identity::current,
        crate::handler::tenant::invite::accept,
        crate::handler::tenant::invite::create,
        crate::handler::tenant::invite::list,
        crate::handler::tenant::invite::revoke,
        crate::handler::tenant::invite::waiting,
        crate::handler::tenant::invite_email::send,
        crate::handler::tenant::member::in_workspace,
        crate::handler::tenant::member::list,
        crate::handler::tenant::member::remove,
        crate::handler::tenant::model_entry::list,
        crate::handler::tenant::model_entry::write::create,
        crate::handler::tenant::model_entry::write::remove,
        crate::handler::tenant::model_entry::write::update,
        crate::handler::tenant::models::catalogue,
        crate::handler::tenant::provider::view,
        crate::handler::tenant::provider::write::apply,
        crate::handler::tenant::provider::write::reset,
        crate::handler::tenant::workspace::create,
        crate::handler::tenant::workspace::list,
    )
}

/// What the tenant plane serves, as an `OpenAPI` document.
///
/// Everything a person or their terminal reaches: the device-flow login, the tenant's own surface, its workspaces, its fleets, and the connector consent round trip.
#[must_use]
pub fn document() -> utoipa::openapi::OpenApi {
    Plane::openapi()
}
