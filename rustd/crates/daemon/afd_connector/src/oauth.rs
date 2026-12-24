//! Where a person is sent to consent.
//!
//! Pure: composing a URL, with no store and no client in reach. Redeeming the
//! code that comes back is [`crate::exchange`], which is what keeps the two
//! provably testable apart — a URL builder that needed a network to exercise is
//! one that gets exercised in production.
//!
//! # The encoder is `url`'s, not this crate's
//!
//! There is no hand-written percent-encoder here. RFC 6749 specifies the
//! authorization request's parameters as `application/x-www-form-urlencoded`
//! in the query, which is exactly what [`url::Url::query_pairs_mut`] writes.
//! One encoder, and it is not ours to get wrong.

use url::Url;

use crate::registry::catalogue::Oauth2Flow;

/// The `response_type` an authorization-code flow asks for.
const RESPONSE_TYPE_CODE: &str = "code";

/// Parameter names, named once each.
const PARAM_RESPONSE_TYPE: &str = "response_type";
/// See [`PARAM_RESPONSE_TYPE`].
const PARAM_CLIENT_ID: &str = "client_id";
/// See [`PARAM_RESPONSE_TYPE`].
const PARAM_SCOPE: &str = "scope";
/// See [`PARAM_RESPONSE_TYPE`].
const PARAM_REDIRECT_URI: &str = "redirect_uri";
/// See [`PARAM_RESPONSE_TYPE`].
const PARAM_STATE: &str = "state";

/// Where the browser is sent to consent.
///
/// `None` for a flow whose authorize address is not a URL — which cannot
/// happen for a row [`crate::registry::catalogue`] answers with, and is an
/// `Option` rather than a panic so one that slipped through refuses the connect
/// instead of the process.
#[must_use]
pub(crate) fn authorize_url(
    flow: &Oauth2Flow,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
) -> Option<String> {
    let mut url = Url::parse(&flow.authorize_url).ok()?;
    let scope = flow.scope();
    {
        let mut query = url.query_pairs_mut();
        query.append_pair(PARAM_RESPONSE_TYPE, RESPONSE_TYPE_CODE);
        query.append_pair(PARAM_CLIENT_ID, client_id);
        // Omitted rather than sent empty for an app that lists none: a GitHub
        // App carries its own permissions, and `scope=` is a request for
        // nothing rather than a request for the default.
        if !scope.is_empty() {
            query.append_pair(PARAM_SCOPE, &scope);
        }
        query.append_pair(PARAM_REDIRECT_URI, redirect_uri);
        query.append_pair(PARAM_STATE, state);
        for (name, value) in &flow.authorize_params {
            query.append_pair(name, value);
        }
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
    )]

    use super::authorize_url;
    use crate::App;
    use crate::provider::Provider;
    use crate::registry::catalogue::{Flow, Hosted, Oauth2Flow};
    use crate::registry::test_apps::{app_entry, native_app, read};

    /// The callback this deployment publishes, as a connect would build it.
    const REDIRECT: &str = "https://app.example.test/api/connectors/callback";

    /// The flow `app`'s row lists.
    fn flow(app: &'static App) -> &'static Oauth2Flow {
        match &app.flow {
            Flow::Oauth2(flow) | Flow::Hosted(Hosted { sign_in: flow, .. }) => flow,
            Flow::Subscription(_) => unreachable!("{} signs in", app.id),
        }
    }

    /// Each app's consent address, to the byte. The vendor reads the separator,
    /// the order and the escapes, and the redirect has to come back whole.
    #[test]
    fn each_app_is_sent_to_the_consent_address_its_row_lists() {
        // An app that lists no separator asks with spaces.
        let hosted = read(app_entry("example-mcp")).expect("a well-formed entry");
        for (app, address) in [
            (
                hosted,
                "https://mcp.example.com/authorize?response_type=code&client_id=CID&scope=read+write&redirect_uri=https%3A%2F%2Fapp.example.test%2Fapi%2Fconnectors%2Fcallback&state=st.mac",
            ),
            (
                native_app(Provider::Slack),
                "https://slack.com/oauth/v2/authorize?response_type=code&client_id=CID&scope=app_mentions%3Aread%2Cchat%3Awrite%2Cchannels%3Ahistory%2Cchannels%3Aread%2Cgroups%3Ahistory%2Cgroups%3Aread%2Cim%3Ahistory%2Cim%3Aread&redirect_uri=https%3A%2F%2Fapp.example.test%2Fapi%2Fconnectors%2Fcallback&state=st.mac",
            ),
            (
                native_app(Provider::GitHub),
                "https://github.com/login/oauth/authorize?response_type=code&client_id=CID&redirect_uri=https%3A%2F%2Fapp.example.test%2Fapi%2Fconnectors%2Fcallback&state=st.mac",
            ),
            (
                native_app(Provider::Zoho),
                "https://accounts.zoho.com/oauth/v2/auth?response_type=code&client_id=CID&scope=Desk.organization.READ%2CDesk.basic.READ%2CDesk.tickets.READ%2CDesk.tickets.WRITE%2CDesk.settings.WRITE&redirect_uri=https%3A%2F%2Fapp.example.test%2Fapi%2Fconnectors%2Fcallback&state=st.mac&access_type=offline&prompt=consent",
            ),
            (
                native_app(Provider::Jira),
                "https://auth.atlassian.com/authorize?response_type=code&client_id=CID&scope=read%3Ajira-work+read%3Ajira-user+write%3Ajira-work+manage%3Ajira-webhook+read%3Aservicedesk-request+write%3Aservicedesk-request+offline_access&redirect_uri=https%3A%2F%2Fapp.example.test%2Fapi%2Fconnectors%2Fcallback&state=st.mac&audience=api.atlassian.com&prompt=consent",
            ),
            (
                native_app(Provider::Linear),
                "https://linear.app/oauth/authorize?response_type=code&client_id=CID&scope=read%2Ccomments%3Acreate&redirect_uri=https%3A%2F%2Fapp.example.test%2Fapi%2Fconnectors%2Fcallback&state=st.mac",
            ),
        ] {
            assert_eq!(
                authorize_url(flow(app), "CID", REDIRECT, "st.mac").as_deref(),
                Some(address),
            );
        }
    }

    /// A state carrying reserved characters survives the round trip.
    ///
    /// The state is base64url and hex by construction, so this is defence
    /// rather than a live case — but it is the parameter an attacker controls
    /// the least and the encoder is what keeps that true.
    #[test]
    fn a_state_with_reserved_characters_does_not_escape_its_parameter() {
        let url = authorize_url(flow(native_app(Provider::Slack)), "CID", REDIRECT, "a&b=c")
            .expect("a listed address is a URL");

        assert!(url.contains("state=a%26b%3Dc"));
        assert!(!url.contains("state=a&b=c"));
    }
}
