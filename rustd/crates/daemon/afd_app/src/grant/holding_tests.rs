use serde_json::json;

use super::Connection;
use crate::Provider;

/// A handle with no label still names a connection.
///
/// Both Slack (token-only vault + empty install metadata) and brokered
/// connectors with no label read as connected-without-a-name rather than as no
/// connection, while the retired `{"app":"slack"}` shape without
/// `bot_token` is refused.
#[test]
fn a_labelless_handle_is_still_a_connection() {
    assert_eq!(
        Connection::from_slack(br#"{"bot_token":"xoxb-1"}"#, &json!({})),
        Some(Connection { label: None })
    );
    assert_eq!(
        Connection::from_slack(br#"{"app":"slack"}"#, &json!({})),
        None
    );
    assert_eq!(
        Connection::from_bytes_with_metadata(
            Provider::Linear,
            br#"{"app":"linear","refresh_token":"rt-1"}"#,
            None,
        ),
        Some(Connection { label: None })
    );
}
