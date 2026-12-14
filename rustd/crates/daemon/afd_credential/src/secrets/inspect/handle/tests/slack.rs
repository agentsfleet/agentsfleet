use super::*;

fn slack_usable(raw: &str, team_id: Option<&str>) -> bool {
    af_core::json::object_from_slice::<Handle<'_>>(raw.as_bytes())
        .is_ok_and(|handle| handle.slack_usable(team_id))
}

#[test]
fn slack_requires_a_nonempty_install_team_id_and_bot_token() {
    for (raw, team_id) in [
        (r#"{"bot_token":"private"}"#, None),
        (r#"{"bot_token":"private"}"#, Some("")),
        (
            r#"{"integration":"slack","team_id":"TSLACKTEAM","bot_token":"private"}"#,
            None,
        ),
        ("{}", Some("TSLACKTEAM")),
        (r#"{"bot_token":42}"#, Some("TSLACKTEAM")),
        (r#"{"bot_token":""}"#, Some("TSLACKTEAM")),
        (r#"{"bot_token":null}"#, Some("TSLACKTEAM")),
        ("not-json", Some("TSLACKTEAM")),
    ] {
        assert!(!slack_usable(raw, team_id));
    }
}

#[test]
fn a_token_only_slack_handle_is_usable_when_paired_with_an_install_team_id() {
    assert!(slack_usable(
        r#"{"bot_token":"private"}"#,
        Some("TSLACKTEAM")
    ));
}
