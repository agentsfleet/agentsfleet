//! Each response field's stability class, as `x-stability`, per the REST standard's stability rule.
//!
//! `utoipa` field extensions do not survive a reference-valued field. The
//! table keeps field classes together and tests every declared property in
//! the published document. A field left out is `stable`, which is the
//! guidelines' binding default.

use utoipa::openapi::extensions::Extensions;
use utoipa::openapi::schema::OneOf;
use utoipa::openapi::{OpenApi, RefOr, Schema};

/// The extension a field's class is published under.
const STABILITY: &str = "x-stability";

/// May change shape or go away without the deprecation clock.
const BETA: &str = "beta";

/// What a `beta` field's description says, so a reader of the rendered
/// reference sees the class the extension carries, per the REST standard's stability rule.
const BETA_NOTE: &str = "Beta: this field may change shape before it is stable.";

/// The response fields published `beta`: each schema, with its properties.
///
/// The tool-call fields are read by the chat while its rendering is still
/// being built, and the runner that fills them is new; both may reshape them.
pub(super) const BETA_FIELDS: &[(&str, &[&str])] = &[
    (
        "CatalogueEntry",
        &["description", "keywords", "retired", "mcp"],
    ),
    ("HostedSetup", &["resource", "token"]),
    ("TokenSetup", &["header", "hint", "read_only"]),
    ("NetworkPolicy", &["http_egress", "package_manager_domains"]),
    ("WorkspaceModel", &["reasoning"]),
    ("FleetResponse", &["reasoning_effort"]),
    ("FleetResponse_Value", &["reasoning_effort"]),
    ("PlatformKeyItem", &["reasoning_effort"]),
    ("PlatformKeySetResponse", &["reasoning_effort"]),
    ("Mintable", &["allowed_hosts"]),
    (
        "TurnDetail",
        &["tool_calls", "uploads", "continued_by_turn_id"],
    ),
    ("TurnUpload", &["id", "name", "media_type", "size_bytes"]),
    (
        "ToolCallDetail",
        &[
            "call_id",
            // The item's words grow with the thread model's later kinds and
            // its `running` status.
            "kind",
            "tool",
            "status",
            "arguments",
            "truncated_arguments",
            "output",
            "output_line_count",
            "truncated",
        ],
    ),
    ("ToolCallRecordsStored", &["stored_count", "skipped_count"]),
    ("DurableTaskEffect", &["refusal"]),
    ("TimerListResponse", &["items", "next_cursor", "total"]),
    ("SubagentListResponse", &["items", "next_cursor", "total"]),
    // The runner's schedules and messages verbs are new, and so is the Rust
    // runner that reads them; either may reshape what a reply carries.
    ("ScheduleRun", &["turn_id"]),
    ("MessagePosted", &["delivered"]),
    // A schedule's view gained who made it and whether it retires after one
    // fire. `source` grew a third value with the fleet as an author, and both
    // are read by that same new runner.
    ("View", &["source", "once"]),
    // The memory window, upload descriptors, completed task checkpoints, and root checkpoint owner travel in native assignments and may still change shape.
    (
        "RunPayload",
        &["memory", "uploads", "checkpoint_turn_id", "completed_tasks"],
    ),
    (
        "CompletedDurableTaskSummary",
        &["durable_task_id", "title", "state", "last_commit"],
    ),
    ("DurableTaskInputCandidate", &["checkpoint_available"]),
    (
        "DurableTaskFilesResponse",
        &["items", "total", "next_cursor"],
    ),
    (
        "DurableTaskFileEntry",
        &["kind", "path", "size_bytes", "executable", "tier", "target"],
    ),
    ("Turn", &["uploads"]),
    (
        "RunUpload",
        &["id", "name", "media_type", "size_bytes", "sha256", "url"],
    ),
    // Where a steer went is new, and folding may reshape it.
    ("SteerAccepted", &["disposition", "folded_into_turn_id"]),
    // A run assigned the messages its fleet receives is new, and so is the
    // runner release that reads the assignment.
    ("FoldResponse", &["inputs"]),
    ("FoldedInput", &["turn_id", "sequence", "text"]),
    // A runner's host facts are new, and the facts a beat reads may grow.
    ("RunnerItem", &["host"]),
    // The fleet-to-fleet verbs are new, and so is the runner release that
    // calls them; their replies may still reshape.
    (
        "FleetItem",
        &["events_processed", "fleet_id", "name", "status"],
    ),
    (
        "FleetTurnItem",
        &[
            "actor",
            "created_at",
            "turn_id",
            "event_type",
            "failure_label",
            "request_excerpt",
            "response_excerpt",
            "status",
        ],
    ),
    (
        "FleetSteerAccepted",
        &["disposition", "turn_id", "replayed"],
    ),
    ("FleetsPage", &["items", "next_cursor", "total"]),
    ("FleetTurnsPage", &["items", "next_cursor", "total"]),
];

/// Publishes `fields` as `beta`, answering the entries the document lacks.
pub(super) fn declare_beta<'a>(
    document: &mut OpenApi,
    fields: &[(&'a str, &[&'a str])],
) -> Vec<(&'a str, &'a str)> {
    let mut missing = Vec::new();
    for &(schema, properties) in fields {
        for &property in properties {
            if !publish_property(document, schema, property) {
                missing.push((schema, property));
            }
        }
    }
    missing
}

/// Mark the property on every response variant that carries it.
fn publish_property(document: &mut OpenApi, schema: &str, property: &str) -> bool {
    let Some(component) = document
        .components
        .as_mut()
        .and_then(|all| all.schemas.get_mut(schema))
    else {
        return false;
    };
    let variants = match component {
        RefOr::T(Schema::OneOf(union)) => union.items.as_mut_slice(),
        single => std::slice::from_mut(single),
    };
    let mut found = false;
    for variant in variants {
        if let RefOr::T(Schema::Object(object)) = variant
            && let Some(field) = object.properties.get_mut(property)
        {
            if !publish_beta(field) {
                return false;
            }
            found = true;
        }
    }
    found
}

/// A reference needs an inline wrapper to publish field metadata beside its target.
fn publish_beta(field: &mut RefOr<Schema>) -> bool {
    match field {
        RefOr::T(schema) => annotate_beta(schema),
        RefOr::Ref(reference) => {
            let mut reference = reference.clone();
            let description = (!reference.description.is_empty())
                .then(|| std::mem::take(&mut reference.description));
            let mut wrapper = Schema::OneOf(
                OneOf::builder()
                    .item(reference)
                    .description(description)
                    .build(),
            );
            let published = annotate_beta(&mut wrapper);
            *field = wrapper.into();
            published
        }
    }
}

fn annotate_beta(schema: &mut Schema) -> bool {
    let Some((extensions, description)) = parts_of(schema) else {
        return false;
    };
    extensions
        .get_or_insert_with(Extensions::default)
        .insert(STABILITY.to_owned(), BETA.into());
    *description = Some(description.take().map_or_else(
        || BETA_NOTE.to_owned(),
        |text| format!("{text} {BETA_NOTE}"),
    ));
    true
}

/// Where a field's schema keeps its extensions and its description.
///
/// The three shapes a response field takes here: an inline object, the
/// `oneOf` a nullable reference becomes, and an array. Any other shape is
/// answered as missing, so the test naming every declared field fails on it.
const fn parts_of(schema: &mut Schema) -> Option<(&mut Option<Extensions>, &mut Option<String>)> {
    match schema {
        Schema::Object(object) => Some((&mut object.extensions, &mut object.description)),
        Schema::OneOf(one_of) => Some((&mut one_of.extensions, &mut one_of.description)),
        Schema::Array(array) => Some((&mut array.extensions, &mut array.description)),
        Schema::AllOf(_) | Schema::AnyOf(_) | _ => None,
    }
}

#[cfg(test)]
mod tests;
