use serde_json::json;

use crate::Provider;
use crate::registry::test_apps::{app_entry, hosted_app, native_app, read, with};

/// `Provider` is a map key, so one entry read twice has to be one provider, and
/// an edited entry another.
#[test]
fn an_entry_is_one_provider_until_it_is_edited() {
    let first = hosted_app("example-mcp");
    assert_eq!(first, hosted_app("example-mcp"));
    let renamed = read(with(app_entry("example-mcp"), &json!({"name": "Renamed"})));
    assert!(renamed.is_some_and(|app| app.provider() != first && app.id == first.id()));
}

/// The code an app has is found by its id, whatever its row says.
#[test]
fn a_row_for_an_app_with_code_of_its_own_is_that_provider() {
    for provider in Provider::ALL.iter().copied() {
        assert_eq!(native_app(provider).provider(), provider);
    }
}

/// An operator may publish an app before the release that knows it, or one with
/// an address nothing may be sent to. Each is left out, and says so once.
#[cfg(feature = "test-util")]
#[test]
fn an_entry_this_daemon_cannot_use_is_left_out_with_one_warning() {
    use af_core::error_code;
    use af_core::test_util::trace::Capture;

    use crate::registry::test_apps::native_entry;

    let hosted = |changes| with(app_entry("example-mcp"), &changes);
    let slack = |changes| with(native_entry(Provider::Slack), &changes);
    let pushover = |changes| with(native_entry(Provider::Pushover), &changes);
    for (entry, id) in [
        // No code for it, or a setup that is not the one its code runs.
        (slack(json!({"id": "dropbox"})), "dropbox"),
        (slack(json!({"id": "pushover"})), "pushover"),
        (slack(json!({"id": "example-mcp"})), "example-mcp"),
        (hosted(json!({"id": "slack"})), "slack"),
        (hosted(json!({"id": "Upper-mcp"})), "Upper-mcp"),
        (pushover(json!({"id": "github"})), "github"),
        // A value this daemon does not know.
        (
            hosted(json!({"client_auth": "private_key_jwt"})),
            "example-mcp",
        ),
        (slack(json!({"scopes": "chat:write"})), "slack"),
        // An address that is not a public https one.
        (
            hosted(json!({"resource": "http://mcp.example.com/mcp"})),
            "example-mcp",
        ),
        (
            hosted(json!({"token_url": "https://10.0.0.1/token"})),
            "example-mcp",
        ),
        (
            slack(json!({"authorize_url": "https://localhost/authorize"})),
            "slack",
        ),
        (
            pushover(json!({"validate_url": "http://api.pushover.net/validate"})),
            "pushover",
        ),
    ] {
        let capture = Capture::install();
        assert_eq!(read(entry.clone()), None, "{entry}");
        let warned = capture.only(super::EVENT_ROW_UNUSABLE);
        assert_eq!(warned.field("app"), Some(id));
        assert_eq!(
            warned.field("error_code"),
            Some(error_code::CONNECTOR_UNKNOWN.as_str())
        );
    }
}
