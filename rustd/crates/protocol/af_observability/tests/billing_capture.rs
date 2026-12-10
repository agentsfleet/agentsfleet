//! The billing families as they reach the wire: tranche replenishments, settler lag, and unpriced tokens.

use std::time::Duration;

use af_observability::metrics::declared::billing::{
    BILLING_SETTLER_LAG_SECONDS, BILLING_TRANCHE_REPLENISHMENTS_TOTAL,
    BILLING_UNPRICED_TOKENS_TOTAL,
};
use af_observability::metrics::label::billing::{SettlerBatchBucket, TrancheOutcome, TrancheTier};
use af_observability::metrics::label::fleet::AttemptsBucket;
use af_observability::producers::billing;
use af_observability::semconv;
use af_observability::test_util::Capture;

/// A provider and model no other case prices, so its series is this case's.
const PROVIDER: &str = "billing-capture-provider";
const MODEL: &str = "billing-capture-model";

/// Tokens a settlement carried with no published price.
const UNPRICED: u64 = 1_250;

/// Unpriced tokens count under the provider and model that carried them, and a
/// settlement that carried none adds nothing.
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

    assert_eq!(after_none, 0, "a fully priced settlement adds no series");
    assert_eq!(capture.sum(family, &series), UNPRICED);
}

/// Each credit-tranche transition counts under its tier and outcome, and settler
/// lag records under its batch-size bucket.
#[test]
fn should_record_tranche_replenishments_and_settler_lag() {
    let capture = Capture::install();
    let series = [
        (semconv::LABEL_TIER, TrancheTier::High.as_str()),
        (semconv::LABEL_OUTCOME, TrancheOutcome::Leased.as_str()),
    ];
    let family = BILLING_TRANCHE_REPLENISHMENTS_TOTAL.wire_name();
    let before = capture.sum(family, &series);

    billing::tranche_replenishment(TrancheTier::High, TrancheOutcome::Leased);
    assert_eq!(capture.sum(family, &series), before + 1);

    let lag_series = [(
        semconv::LABEL_BATCH_SIZE_BUCKET,
        SettlerBatchBucket::Small.as_str(),
    )];
    let lag_family = BILLING_SETTLER_LAG_SECONDS.wire_name();
    let lag_before = capture.sum(lag_family, &lag_series);

    billing::settler_lag(0, Duration::from_millis(10));
    billing::settler_lag(4, Duration::from_millis(250));
    assert_eq!(capture.sum(lag_family, &lag_series), lag_before + 1);

    assert_eq!(SettlerBatchBucket::of(50), SettlerBatchBucket::Medium);
    assert_eq!(SettlerBatchBucket::of(501), SettlerBatchBucket::Full);
    assert_eq!(AttemptsBucket::from_count(1), AttemptsBucket::One);
    assert_eq!(AttemptsBucket::from_count(9), AttemptsBucket::NinePlus);
}
