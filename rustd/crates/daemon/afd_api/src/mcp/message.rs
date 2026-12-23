//! Reading one message before the library does, so that it cannot grow.
//!
//! The library copies every JSON value of a message several times while it
//! parses. A body of small values therefore costs far more than its size:
//! 12.6 MB of zeros took 2 GB when measured. A long text costs only itself.

use afd_http::handler::Refusal;
use afd_http::handler::multipart::read_bounded_body;
use afd_http::handler::setup_input::TEXT_BODY_BYTES_MAX;
use axum::body::{Body, Bytes};
use serde::Deserialize;
use serde::de::{Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// The most the library spends on one value: 611 bytes when measured, for an
/// entry of an object.
const PARSED_VALUE_BYTES: usize = 640;

/// The most values a message may hold: as many as cost what the longest text
/// does. A tool call holds about ten.
const VALUES_MAX: usize = TEXT_BODY_BYTES_MAX / PARSED_VALUE_BYTES;

const DETAIL_NOT_JSON: &str = "Send one JSON-RPC message as JSON";
const DETAIL_TOO_MANY_VALUES: &str = "The message holds too many values";

/// The message in `body`, once it is known to be JSON of a bearable shape.
pub(super) async fn read(body: Body) -> Result<Bytes, Refusal> {
    let message = read_bounded_body(body, TEXT_BODY_BYTES_MAX).await?;
    let Values(count) = serde_json::from_slice(&message)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_NOT_JSON))?;
    if count > VALUES_MAX {
        return Err(Refusal::malformed(DETAIL_TOO_MANY_VALUES));
    }
    Ok(message)
}

/// How many values a document holds, itself among them. Counting keeps none.
struct Values(usize);

impl<'de> Deserialize<'de> for Values {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Count)
    }
}

struct Count;

impl<'de> Visitor<'de> for Count {
    type Value = Values;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(self) -> Result<Values, E> {
        Ok(Values(1))
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<Values, E> {
        Ok(Values(1))
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<Values, E> {
        Ok(Values(1))
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<Values, E> {
        Ok(Values(1))
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<Values, E> {
        Ok(Values(1))
    }

    fn visit_str<E: Error>(self, _: &str) -> Result<Values, E> {
        Ok(Values(1))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Values, A::Error> {
        let mut total = 1;
        while let Some(Values(count)) = seq.next_element()? {
            total += count;
        }
        Ok(Values(total))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Values, A::Error> {
        let mut total = 1;
        while let Some((IgnoredAny, Values(count))) = map.next_entry()? {
            total += count;
        }
        Ok(Values(total))
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "test target: an unmet precondition should fail the test loudly"
    )]

    use axum::response::IntoResponse as _;
    use http::StatusCode;

    use super::*;

    async fn verdict(message: String) -> StatusCode {
        match read(Body::from(message)).await {
            Ok(_read) => StatusCode::OK,
            Err(refusal) => refusal.into_response().status(),
        }
    }

    #[test]
    fn every_value_is_counted_at_any_depth() {
        let document = r#"{"a":[0,-1,1.5,true,null,"x"],"b":{"c":[[]]}}"#;
        let Values(count) = serde_json::from_str(document).expect("a document");
        assert_eq!(count, 11);
    }

    #[tokio::test]
    async fn a_message_of_many_small_values_is_refused_and_a_long_text_is_not() {
        let zeros = |count: usize| format!("[{}0]", "0,".repeat(count - 1));
        assert_eq!(verdict(zeros(VALUES_MAX - 1)).await, StatusCode::OK);
        assert_eq!(verdict(zeros(VALUES_MAX)).await, StatusCode::BAD_REQUEST);

        let text = |bytes: usize| format!("\"{}\"", "x".repeat(bytes - 2));
        assert_eq!(verdict(text(TEXT_BODY_BYTES_MAX)).await, StatusCode::OK);
        assert_eq!(
            verdict(text(TEXT_BODY_BYTES_MAX + 1)).await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    /// The library would hold everything before the fault as it looks for it.
    #[tokio::test]
    async fn a_message_broken_at_its_end_never_reaches_the_library() {
        let broken = format!("[{}", "0,".repeat(VALUES_MAX * 2));
        assert_eq!(verdict(broken).await, StatusCode::BAD_REQUEST);
    }
}
