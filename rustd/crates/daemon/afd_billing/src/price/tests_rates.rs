use af_core::id::Uuid7;

use super::{
    BASE_ID, DECEMBER, DIME, LAST_NOVEMBER_INSTANT, LATER_ID, MIDYEAR, MILLION, RUNTIME_MS,
    SUB_CENT_RATES, TEN_DOLLARS, TENTH, THRESHOLD, UPPER_ID, YEAR_START, at, line, price, tier,
    tiered, usd_per_mtok, wide,
};
use crate::biller::Funds;
use crate::price::{PriceBook, Rater, Window};
use crate::{Nanos, Posture};

/// A provider's free window is a priced zero up to its `effective_until`,
/// and the paid rate takes over at that instant: the window's last request is
/// free and attributed to the free tier, the cutover instant bills the paid one.
#[test]
fn a_free_window_hands_over_to_the_paid_rate_at_its_end() {
    let book = PriceBook::from_tiers(vec![
        tier(BASE_ID, price(YEAR_START, Some(DECEMBER), 0, 0, 0, 0)),
        tier(
            LATER_ID,
            price(
                DECEMBER,
                None,
                0,
                usd_per_mtok(DIME),
                usd_per_mtok(100),
                usd_per_mtok(TEN_DOLLARS),
            ),
        ),
    ]);
    let rater = Rater::new(&book, Posture::Platform, wide());
    let free = rater
        .rate(&line(LAST_NOVEMBER_INSTANT, MILLION, MILLION))
        .expect("prices");
    let paid = rater
        .rate(&line(DECEMBER, MILLION, MILLION))
        .expect("prices");
    let free_id = Uuid7::parse(BASE_ID).expect("the fixture id is a UUIDv7");
    let paid_id = Uuid7::parse(LATER_ID).expect("the fixture id is a UUIDv7");
    assert_eq!(
        (free.price, free.charged.as_i64(), free.unpriced_tokens),
        (Some(free_id), 0, 0)
    );
    // A million input at 0.10 and a million output at 10.00 USD per million.
    assert_eq!(
        (paid.price, paid.charged.as_i64(), paid.unpriced_tokens),
        (Some(paid_id), 10_100_000_000, 0)
    );
}

#[test]
fn test_cache_writes_bill_at_their_rate() {
    let book = tiered();
    let rater = Rater::new(&book, Posture::Platform, wide());
    let mut writes = line(MIDYEAR, 0, 0);
    // 200,000 write tokens stay under the threshold, so the base tier applies.
    writes.cache_write_5m_tokens = TENTH;
    writes.cache_write_1h_tokens = TENTH;
    let priced = rater.rate(&writes).expect("prices");
    // A tenth of a million each, at 2.50 × 1.25 and at 2.50 × 2, never at the
    // uncached input rate.
    assert_eq!(
        priced.charged.as_i64(),
        (usd_per_mtok(31_250) + usd_per_mtok(50_000)) / 10
    );
    assert_eq!(priced.unpriced_tokens, 0);

    // OpenAI names no lifetime and publishes one write rate per prompt tier,
    // 1.25 × that tier's input: 2.50 USD under 272K, 5.00 USD over it.
    let lifetimeless = |above: i32, input: i64| {
        let mut price = price(YEAR_START, None, above, input, input / 10, input * 6);
        price.cache_write_nanos_per_mtok = Some(input * 5 / 4);
        price.cache_write_5m_nanos_per_mtok = None;
        price.cache_write_1h_nanos_per_mtok = None;
        price
    };
    let openai = PriceBook::from_tiers(vec![
        tier(BASE_ID, lifetimeless(0, usd_per_mtok(20_000))),
        tier(UPPER_ID, lifetimeless(THRESHOLD, usd_per_mtok(40_000))),
    ]);
    let rater = Rater::new(&openai, Posture::Platform, wide());
    let mut under = line(MIDYEAR, 0, 0);
    under.cache_write_tokens = MILLION / 10;
    let mut over = line(MIDYEAR, 0, 0);
    over.cache_write_tokens = 3 * MILLION / 10;
    let under = rater.rate(&under).expect("prices");
    let over = rater.rate(&over).expect("prices");
    assert_eq!(under.charged.as_i64(), usd_per_mtok(25_000) / 10);
    assert_eq!(over.charged.as_i64(), 3 * usd_per_mtok(50_000) / 10);
    assert_eq!(over.price, Some(Uuid7::parse(UPPER_ID).expect("id")));
    assert_eq!(over.unpriced_tokens, 0, "never as uncached input");
}

#[test]
fn a_cache_write_with_no_published_rate_is_unpriced_not_free() {
    let book = tiered();
    let rater = Rater::new(&book, Posture::Platform, wide());
    let mut writes = line(MIDYEAR, 0, 0);
    writes.cache_write_tokens = 1_234;
    let priced = rater.rate(&writes).expect("prices");
    assert_eq!(priced.unpriced_tokens, 1_234);
    assert_eq!(priced.charged.as_i64(), 0);
}

#[test]
fn test_sub_cent_rates_bill_exactly() {
    for (hundredths_of_a_cent, expected_nanos) in SUB_CENT_RATES {
        let per_mtok = usd_per_mtok(hundredths_of_a_cent);
        assert_eq!(per_mtok, expected_nanos);
        let book = PriceBook::from_tiers(vec![tier(
            BASE_ID,
            price(YEAR_START, None, 0, per_mtok, 0, 0),
        )]);
        let rater = Rater::new(&book, Posture::Platform, wide());
        let million = rater.rate(&line(MIDYEAR, MILLION, 0)).expect("prices");
        assert_eq!(million.charged.as_i64(), expected_nanos);
    }
}

#[test]
fn every_category_rounds_up_on_its_own() {
    // 37.5 nanos per token: one token of input and one of output each round up.
    let per_mtok = usd_per_mtok(375);
    let book = PriceBook::from_tiers(vec![tier(
        BASE_ID,
        price(YEAR_START, None, 0, per_mtok, 0, per_mtok),
    )]);
    let rater = Rater::new(&book, Posture::Platform, wide());
    let priced = rater.rate(&line(MIDYEAR, 1, 1)).expect("prices");
    assert_eq!(priced.charged.as_i64(), 76);
}

#[test]
fn test_request_time_is_clamped_to_the_work() {
    let book = PriceBook::from_tiers(vec![
        tier(
            BASE_ID,
            price(YEAR_START, Some(DECEMBER), 0, usd_per_mtok(10_000), 0, 0),
        ),
        tier(
            LATER_ID,
            price(DECEMBER, None, 0, usd_per_mtok(90_000), 0, 0),
        ),
    ]);
    let window = Window {
        from: at("2026-12-01T10:00:00Z"),
        until: at("2026-12-01T10:05:00Z"),
    };
    let rater = Rater::new(&book, Posture::Platform, window);
    let backdated = rater
        .rate(&line("2026-11-01T00:00:00Z", MILLION, 0))
        .expect("prices");
    assert_eq!(backdated.usage.at, window.from);
    assert_eq!(backdated.price, Some(Uuid7::parse(LATER_ID).expect("id")));
    let late = rater
        .rate(&line("2027-01-01T00:00:00Z", 1, 0))
        .expect("prices");
    assert_eq!(late.usage.at, window.until);
}

#[test]
fn self_managed_work_charges_runtime_only() {
    let book = tiered();
    let rater = Rater::new(&book, Posture::SelfManaged, wide());
    let mut ran = line(MIDYEAR, 900_000, 900_000);
    ran.runtime_ms = RUNTIME_MS;
    let priced = rater.rate(&ran).expect("prices");
    assert_eq!(priced.price, None);
    assert_eq!(priced.unpriced_tokens, 0);
    assert_eq!(
        priced.charged.as_i64(),
        i64::from(RUNTIME_MS) * crate::RUN_NANOS_PER_SEC / crate::nanos::MS_PER_SEC
    );
}

#[test]
fn a_request_no_published_range_covers_is_entirely_unpriced() {
    let book = PriceBook::default();
    let rater = Rater::new(&book, Posture::Platform, wide());
    let priced = rater.rate(&line(MIDYEAR, 10, 3)).expect("prices");
    assert_eq!(priced.price, None);
    assert_eq!(priced.unpriced_tokens, 13);
    assert_eq!(priced.charged.as_i64(), 0);
}

#[test]
fn a_charge_past_a_signed_64_bit_count_or_negative_rate_is_refused() {
    let mut extreme = price(YEAR_START, None, 0, 0, 0, 0);
    extreme.input_nanos_per_mtok = i64::MAX;
    extreme.output_nanos_per_mtok = i64::MAX;
    let book = PriceBook::from_tiers(vec![tier(BASE_ID, extreme)]);
    let rater = Rater::new(&book, Posture::Platform, wide());
    rater
        .rate(&line(MIDYEAR, u32::MAX, u32::MAX))
        .expect_err("an overflowing charge is refused");

    let mut negative = price(YEAR_START, None, 0, -100, 0, 0);
    negative.output_nanos_per_mtok = 0;
    let neg_book = PriceBook::from_tiers(vec![tier(BASE_ID, negative)]);
    let neg_rater = Rater::new(&neg_book, Posture::Platform, wide());
    neg_rater
        .rate(&line(MIDYEAR, 10, 0))
        .expect_err("a negative rate is refused");

    // An indebted wallet is never covered even if a caller passes a negative ask.
    assert!(matches!(
        Funds::of(Nanos::from_i64(-10), Nanos::from_i64(-20)),
        Funds::Short { .. }
    ));
}
