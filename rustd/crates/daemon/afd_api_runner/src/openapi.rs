//! This plane's half of the `OpenAPI` document.
//!
//! # Why the collector is per plane and not per daemon
//!
//! utoipa resolves `paths(...)` to a `__path_*` item generated beside each
//! handler, and those items cannot be named across a crate boundary when the
//! handler's module is private. This daemon's handlers are `pub(crate)` across
//! four plane crates, so a single collector at the composition root would mean
//! making 10 handlers public to serve a build-time tool. One collector per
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
        crate::handler::runner::credential::handle,
        crate::handler::runner::durable_task_checkpoints::plan::handle,
        crate::handler::runner::durable_task_checkpoints::page_write::handle,
        crate::handler::runner::durable_task_checkpoints::page_read::handle,
        crate::handler::runner::durable_task_checkpoints::objects_register::handle,
        crate::handler::runner::durable_task_checkpoints::objects_read::handle,
        crate::handler::runner::durable_task_checkpoints::uploads::handle,
        crate::handler::runner::durable_task_checkpoints::authorize::handle,
        crate::handler::runner::durable_task_checkpoints::pin::handle,
        crate::handler::runner::durable_task_checkpoints::pin_release::handle,
        crate::handler::runner::durable_task_checkpoints::commit::handle,
        crate::handler::runner::durable_task_input_receipts::handle,
        crate::handler::runner::durable_task_inputs::read,
        crate::handler::runner::durable_task_bindings::accept,
        crate::handler::runner::durable_task_control::handle,
        crate::handler::runner::durable_task_files::list,
        crate::handler::runner::durable_task_files::download,
        crate::handler::runner::durable_task_effects::publish,
        crate::handler::runner::durable_task_effects::read,
        crate::handler::runner::durable_task_effects::list,
        crate::handler::runner::decisions::reserve,
        crate::handler::runner::decisions::record,
        crate::handler::runner::memory::capture,
        crate::handler::runner::tool_call::handle,
        crate::handler::runner::artifact::handle,
        crate::handler::runner::memory::load,
        crate::handler::runner::memory::recall,
        crate::handler::runner::message::handle,
        crate::handler::runner::notify::handle,
        crate::handler::runner::fleet_steer::handle,
        crate::handler::runner::fleets::list,
        crate::handler::runner::fleets::events,
        crate::handler::runner::schedule::create,
        crate::handler::runner::schedule::list,
        crate::handler::runner::schedule_edit::remove,
        crate::handler::runner::schedule_edit::update,
        crate::handler::runner::schedule_run::run,
        crate::handler::runner::schedule_run::runs,
        crate::handler::runner::timers::create,
        crate::handler::runner::timers::list,
        crate::handler::runner::timers::cancel,
        crate::handler::runner::trigger::add,
        crate::handler::runner::trigger::list,
        crate::handler::runner::trigger::remove,
        crate::handler::runner::access::request,
        crate::handler::runner::web::search,
        crate::handler::runner::web::extract,
        crate::handler::runner::self_record::handle,
        crate::handler::runner::stream::handle,
        crate::handler::runner::subagents::define::handle,
        crate::handler::runner::subagents::invoke::handle,
        crate::handler::runner::subagents::message::handle,
        crate::handler::runner::subagents::manage::list,
        crate::handler::runner::subagents::manage::kill_one,
        crate::handler::runner::subagents::manage::kill_all,
    )
}

/// What the runner plane serves, as an `OpenAPI` document.
///
/// A runner speaking for itself: liveness, the run it runs, and what it reports back.
#[must_use]
pub fn document() -> utoipa::openapi::OpenApi {
    Plane::openapi()
}
