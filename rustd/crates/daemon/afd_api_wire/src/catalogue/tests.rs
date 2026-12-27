//! The price schedule's bounds and the wire spelling of both shapes.

use std::borrow::Cow;

use garde::Validate as _;

use super::{BASE_TIER, CataloguePrice, NO_BASE_TIER, price_schedule};

const DAY: i64 = 86_400;
const START: jiff::Timestamp = jiff::Timestamp::constant(1_760_000_000, 0);
const TIER: i32 = 200_000;

fn price(tier: i32, from: i64, until: Option<i64>) -> CataloguePrice<'static> {
    CataloguePrice {
        effective_from: jiff::Timestamp::constant(START.as_second() + from, 0),
        effective_until: until.map(|until| jiff::Timestamp::constant(START.as_second() + until, 0)),
        prompt_tokens_above: tier,
        input_nanos_per_mtok: 3_000_000_000,
        cached_input_nanos_per_mtok: 300_000_000,
        cache_write_nanos_per_mtok: None,
        cache_write_5m_nanos_per_mtok: Some(3_750_000_000),
        cache_write_1h_nanos_per_mtok: None,
        output_nanos_per_mtok: 15_000_000_000,
        source_url: Cow::Borrowed("https://example.test/pricing"),
        verified_at: START,
        conditions: Cow::Borrowed(""),
    }
}

fn refusal(prices: &[CataloguePrice<'_>]) -> Option<String> {
    price_schedule(prices, &())
        .err()
        .map(|error| error.message().to_owned())
}

#[test]
fn a_base_tier_with_dated_successors_and_a_higher_tier_is_a_schedule() {
    let prices = [
        price(BASE_TIER, 0, Some(DAY)),
        price(BASE_TIER, DAY, None),
        price(TIER, 0, None),
    ];
    assert_eq!(refusal(&prices), None);
    assert!(prices.iter().all(|price| price.validate().is_ok()));
}

#[test]
fn a_schedule_needs_a_base_tier_and_disjoint_ranges() {
    assert_eq!(
        refusal(&[price(TIER, 0, None)]).as_deref(),
        Some(NO_BASE_TIER)
    );
    assert_eq!(refusal(&[]).as_deref(), Some(NO_BASE_TIER));
    assert!(refusal(&[price(BASE_TIER, 0, None), price(BASE_TIER, DAY, None)]).is_some());
    assert!(refusal(&[price(BASE_TIER, DAY, Some(0))]).is_some());
}
