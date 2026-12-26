//! HTTP substrate and composition-root regression suite.

mod harness;

mod build_stamp;

#[path = "credential_header_text.rs"]
mod credential_header_text;

#[path = "header_limit.rs"]
mod header_limit;
#[path = "in_flight_ceiling.rs"]
mod in_flight_ceiling;
#[path = "problem_json_envelope.rs"]
mod problem_json_envelope;
#[path = "protocol_negotiation.rs"]
mod protocol_negotiation;
#[path = "request_id.rs"]
mod request_id;
// Gated on the feature that generates the document it grades.
#[cfg(feature = "openapi")]
#[path = "openapi_activity_frames.rs"]
mod openapi_activity_frames;
#[cfg(feature = "openapi")]
#[path = "openapi_codes.rs"]
mod openapi_codes;
#[cfg(feature = "openapi")]
#[path = "openapi_coverage.rs"]
mod openapi_coverage;
#[cfg(feature = "openapi")]
#[path = "openapi_durable_task_shapes.rs"]
mod openapi_durable_task_shapes;
#[cfg(feature = "openapi")]
#[path = "openapi_problem.rs"]
mod openapi_problem;
#[cfg(feature = "openapi")]
#[path = "openapi_stream_frames.rs"]
mod openapi_stream_frames;

#[path = "mcp_tools.rs"]
mod mcp_tools;
#[path = "openapi_balance.rs"]
mod openapi_balance;
#[path = "openapi_contract.rs"]
mod openapi_contract;
#[path = "openapi_contract_schemas.rs"]
mod openapi_contract_schemas;
#[path = "openapi_instants.rs"]
mod openapi_instants;
#[path = "route_inventory.rs"]
mod route_inventory;
#[path = "route_inventory_mcp.rs"]
mod route_inventory_mcp;
#[path = "route_meta_policy.rs"]
mod route_meta_policy;
#[path = "route_meta_scopes.rs"]
mod route_meta_scopes;
#[path = "route_meta_total.rs"]
mod route_meta_total;
#[path = "route_verbs.rs"]
mod route_verbs;
#[path = "router.rs"]
mod router;
#[path = "router_probes.rs"]
mod router_probes;
#[path = "span_route_template.rs"]
mod span_route_template;
