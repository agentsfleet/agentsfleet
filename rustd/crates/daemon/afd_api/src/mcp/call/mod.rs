//! Turning a tool call into the request its operation expects.
//!
//! The one place an argument could change which route is called, so every path
//! value is encoded into the single segment its template gives it.

use axum::body::Body;
use http::{HeaderValue, Request, header};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmcp::model::JsonObject;
use serde_json::Value;
use url::form_urlencoded;

use super::catalogue::Operation;

/// The input that carries an operation's JSON body, as the generator names it.
const REQUEST_BODY: &str = "request_body";

/// An address is all these inputs form, and its length is all that can break it.
const DETAIL_TOO_LONG: &str = "The inputs are too long for a request";

/// All but RFC 3986's unreserved characters. The `url` crate's own segment
/// writer drops a `..` in silence, which would shift every later value.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// The request `operation` expects, carrying `arguments`. What a value may be
/// is the route's own decision.
///
/// A call that forms no request is answered with a sentence naming the input at
/// fault, which the model that made the call reads.
pub(super) fn request(
    operation: &Operation,
    mut arguments: JsonObject,
) -> Result<Request<Body>, String> {
    if let Some(unknown) = arguments.keys().find(|name| !takes(operation, name)) {
        return Err(format!("{unknown} is not an input of this tool"));
    }
    let mut uri = path(operation.route.meta().template, &mut arguments)?;
    let body = arguments.remove(REQUEST_BODY);
    let query = query(arguments)?;
    if !query.is_empty() {
        uri = format!("{uri}?{query}");
    }

    let request = Request::builder().method(&operation.method).uri(uri);
    let request = match body {
        Some(body) => request
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    };
    request.map_err(|_malformed| DETAIL_TOO_LONG.to_owned())
}

/// Whether the tool's published inputs include `name`.
fn takes(operation: &Operation, name: &str) -> bool {
    operation
        .tool
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|inputs| inputs.contains_key(name))
}

/// `template` with each parameter replaced by its argument, which it consumes.
fn path(template: &str, arguments: &mut JsonObject) -> Result<String, String> {
    let mut path = String::with_capacity(template.len());
    for segment in template.split('/').skip(1) {
        path.push('/');
        let parameter = segment
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'));
        let Some(name) = parameter else {
            path.push_str(segment);
            continue;
        };
        let value = arguments.remove(name).unwrap_or_default();
        let text = scalar(name, value)?
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("{name} is required"))?;
        path.extend(utf8_percent_encode(&text, ESCAPED));
    }
    Ok(path)
}

/// Whatever the path and the body did not take, as a query. Empty for none.
fn query(arguments: JsonObject) -> Result<String, String> {
    let mut query = form_urlencoded::Serializer::new(String::new());
    for (name, value) in arguments {
        if let Some(text) = scalar(&name, value)? {
            query.append_pair(&name, &text);
        }
    }
    Ok(query.finish())
}

/// `value` as a URL carries it, or `None` for a null, which is no value.
fn scalar(name: &str, value: Value) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text)),
        Value::Bool(_) | Value::Number(_) => Ok(Some(value.to_string())),
        Value::Array(_) | Value::Object(_) => {
            Err(format!("{name} must be a string, a number or a boolean"))
        }
    }
}

#[cfg(test)]
mod tests;
