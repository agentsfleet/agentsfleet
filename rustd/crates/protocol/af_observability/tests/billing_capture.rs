//! The billing family as it reaches the wire: unpriced tokens.

use af_observability::metrics::declared::billing::BILLING_UNPRICED_TOKENS_TOTAL;
use af_observability::metrics::label::fleet::AttemptsBucket;
use af_observability::producers::billing;
use af_observability::semconv;
use af_observability::test_util::Capture;

/// A known provider and synthetic model so its series is isolated to this test.
const PROVIDER: &str = "openai";
const MODEL: &str = "billing-capture-model";

/// Tokens a settlement carried with no published price.
const UNPRICED: u64 = 1_250;

/// Unpriced tokens count under their normalized provider and model; an unknown
/// private provider omits `gen_ai.provider.name` to avoid unbounded series.
#[test]
fn should_count_unpriced_tokens_under_their_model() {
    let capture = Capture::install();
    let series = [
        (semconv::ATTR_PROVIDER_NAME, PROVIDER),
        (semconv::ATTR_REQUEST_MODEL, MODEL),
    ];
    let family = BILLING_UNPRICED_TOKENS_TOTAL.wire_name();

    billing::unpriced_tokens(PROVIDER, MODEL, 0);
    let after_none = capture.sum(family, &series);
    billing::unpriced_tokens(PROVIDER, MODEL, UNPRICED);
    billing::unpriced_tokens("private-tenant-provider", MODEL, 42);

    assert_eq!(after_none, 0, "a fully priced settlement adds no series");
    assert_eq!(capture.sum(family, &series), UNPRICED);
    assert_eq!(
        capture.sum(
            family,
            &[
                (semconv::ATTR_PROVIDER_NAME, "private-tenant-provider"),
                (semconv::ATTR_REQUEST_MODEL, MODEL),
            ]
        ),
        0,
        "unmapped private provider names must not enter metric labels"
    );
    assert_eq!(AttemptsBucket::from_count(1), AttemptsBucket::One);
    assert_eq!(AttemptsBucket::from_count(9), AttemptsBucket::NinePlus);
}
