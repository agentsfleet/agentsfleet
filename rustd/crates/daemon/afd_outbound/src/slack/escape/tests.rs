//! What a post looks like once it is literal Slack text.

use super::literal_parts;

#[test]
fn test_a_line_naming_the_channel_notifies_nobody() {
    assert_eq!(
        literal_parts("<!channel> deploy is down, ping <@U024BE7LH>"),
        vec!["&lt;!channel&gt; deploy is down, ping &lt;@U024BE7LH&gt;"]
    );
}

#[test]
fn test_an_ampersand_is_escaped_once() {
    assert_eq!(literal_parts("R&D <b>"), vec!["R&amp;D &lt;b&gt;"]);
    assert_eq!(
        literal_parts("&lt;"),
        vec!["&amp;lt;"],
        "an entity the fleet typed shows as typed"
    );
}

#[test]
fn test_a_line_without_markup_is_unchanged() {
    let line = "fix pushed as a draft; «secret:github.token» masked";
    assert_eq!(literal_parts(line), vec![line]);
}

#[test]
fn test_an_answer_past_slack_s_limit_splits_between_whole_entities() {
    // 13,334 `<` escape to 53,336 characters, past Slack's 40,000.
    let parts = literal_parts(&"<".repeat(13_334));

    assert_eq!(parts.len(), 2);
    for part in &parts {
        let length = part.chars().count();
        assert!(
            length <= super::TEXT_MAX_CHARS,
            "{length} is past the limit"
        );
        assert_eq!(part.replace("&lt;", ""), "", "no entity was cut in half");
    }
    assert_eq!(parts.concat(), "&lt;".repeat(13_334));
}

#[test]
fn test_an_answer_at_the_limit_stays_a_single_part() {
    let exact = "a".repeat(super::TEXT_MAX_CHARS);
    assert_eq!(literal_parts(&exact), vec![exact]);
}

#[test]
fn test_astral_characters_count_as_two_utf16_units() {
    // 20,001 astral emojis take 40,002 UTF-16 units, splitting across 2 parts.
    let emojis = "😀".repeat(20_001);
    let parts = literal_parts(&emojis);
    assert_eq!(parts.len(), 2);
    assert_eq!(
        parts.first().map(|part| part.encode_utf16().count()),
        Some(super::TEXT_MAX_CHARS)
    );
    assert_eq!(
        parts.get(1).map(|part| part.encode_utf16().count()),
        Some(2)
    );
    assert_eq!(parts.concat(), emojis);
}
