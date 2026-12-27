use super::INSERT_FLEET;

/// The text between `open` and the next `close`, when the statement has both.
fn between<'a>(text: &'a str, open: &str, close: char) -> Option<&'a str> {
    let (_, rest) = text.split_once(open)?;
    rest.split_once(close).map(|(inside, _)| inside)
}

/// Each distinct `$N` in `text`, in the order it first appears.
fn placeholders(text: &str) -> Vec<usize> {
    let mut seen = Vec::new();
    for piece in text.split('$').skip(1) {
        let digits: String = piece.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(number) = digits.parse::<usize>()
            && !seen.contains(&number)
        {
            seen.push(number);
        }
    }
    seen
}

#[test]
fn every_named_column_has_exactly_one_placeholder_in_order() {
    let columns = between(INSERT_FLEET, "fleet.fleets (", ')').map(|list| list.split(',').count());
    let values = INSERT_FLEET
        .split_once("VALUES (")
        .and_then(|(_, rest)| rest.split_once("RETURNING"))
        .map(|(inside, _)| placeholders(inside));

    assert!(columns.is_some_and(|count| count > 0), "{INSERT_FLEET}");
    assert_eq!(
        values,
        columns.map(|count| (1..=count).collect()),
        "{INSERT_FLEET}"
    );
}

/// The network a seeded fleet takes is spelled as the crate that owns the
/// column's vocabulary spells a new fleet's.
#[test]
fn the_seeded_network_is_a_new_fleets() {
    assert_eq!(
        super::FIXTURE_HTTP_EGRESS,
        af_fleet_runtime::config::HttpEgress::default().as_str()
    );
}
