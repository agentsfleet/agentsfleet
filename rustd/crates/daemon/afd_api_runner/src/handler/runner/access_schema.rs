//! `OpenAPI` schema wrapper for `AccessRequest`.

use std::borrow::Cow;

use af_wire::access_verb::AccessRequest;
use utoipa::openapi::RefOr;
use utoipa::openapi::schema::{AllOfBuilder, ObjectBuilder, Schema, Type};
use utoipa::{PartialSchema, ToSchema};

#[derive(Debug)]
pub(super) struct AccessRequestSchema;

impl PartialSchema for AccessRequestSchema {
    fn schema() -> RefOr<Schema> {
        let credential = ObjectBuilder::new()
            .property(
                "name",
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .min_length(Some(1)),
            )
            .required("name");
        AllOfBuilder::new()
            .item(AccessRequest::schema())
            .item(credential)
            .description(Some(
                "Provide one workspace secret, connected app, or enabled MCP server name.",
            ))
            .into()
    }
}

impl ToSchema for AccessRequestSchema {
    fn name() -> Cow<'static, str> {
        AccessRequest::name()
    }

    fn schemas(schemas: &mut Vec<(String, RefOr<Schema>)>) {
        AccessRequest::schemas(schemas);
    }
}
