#![expect(
    clippy::expect_used,
    clippy::assertions_on_result_states,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]
use super::{FleetName, MAX_NAME_LEN, REASON_EMPTY, REASON_NAME_CHARSET, REASON_TOO_LONG};

#[test]
fn a_kebab_slug_is_a_fleet_name() {
    assert_eq!(
        FleetName::parse("lead-hunter-7")
            .expect("a kebab slug is a name")
            .as_str(),
        "lead-hunter-7"
    );
}

#[test]
fn an_upper_case_name_is_refused() {
    assert!(
        FleetName::parse("Lead-Hunter").is_err(),
        "one spelling of canonical, and it is lower case"
    );
}

#[test]
fn a_name_at_the_bound_is_accepted_and_one_past_it_is_not() {
    let at_bound = "a".repeat(MAX_NAME_LEN);
    let past_bound = "a".repeat(MAX_NAME_LEN + 1);

    assert!(
        FleetName::parse(&at_bound).is_ok(),
        "the bound is inclusive"
    );
    assert!(FleetName::parse(&past_bound).is_err());
}

#[test]
fn an_empty_name_is_refused() {
    assert!(FleetName::parse("").is_err());
}

#[test]
fn validated_names_display_as_authored() {
    let fleet = FleetName::parse("reviewer").expect("fleet name is valid");

    assert_eq!(fleet.to_string(), "reviewer");
}

#[test]
fn a_refused_fleet_name_says_which_rule_it_broke() {
    let empty = FleetName::parse("").expect_err("empty is refused");
    let too_long =
        FleetName::parse(&"a".repeat(MAX_NAME_LEN + 1)).expect_err("past the bound is refused");
    let charset = FleetName::parse("Lead-Hunter").expect_err("upper case is refused");

    assert!(
        empty.to_string().ends_with(REASON_EMPTY),
        "the author is told which rule to fix, not merely that one broke: {empty}"
    );
    assert!(
        too_long.to_string().ends_with(REASON_TOO_LONG),
        "{too_long}"
    );
    assert!(
        charset.to_string().ends_with(REASON_NAME_CHARSET),
        "{charset}"
    );
}

#[test]
fn the_length_rule_is_asked_before_the_charset_rule() {
    let long_and_mis_spelled = "A".repeat(MAX_NAME_LEN + 1);

    let name = FleetName::parse(&long_and_mis_spelled).expect_err("it breaks two rules");

    assert!(
        name.to_string().ends_with(REASON_TOO_LONG),
        "length is asked first, so the author shortens before re-spelling: {name}"
    );
}
