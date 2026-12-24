//! The vendor answers in the format this daemon parses — asked of the real
//! endpoints, with no credentials and nothing redeemed.
//!
//! # Why this suite exists
//!
//! `crate::complete` reads every provider's answer with `serde_json`. GitHub's
//! token endpoint answers `application/x-www-form-urlencoded` unless a caller
//! asks for JSON, so a daemon that sends no `Accept` redeems the code, gets the
//! grant issued, and then cannot read it — `UZ-CONN-006` over a connection the
//! provider considers made. That is what shipped, and 409 integration tests
//! held green over it, because the fake provider answered JSON whatever the
//! request asked for. A stub cannot hold this property. Only the vendor can.
//!
//! # Why junk credentials prove anything
//!
//! The format is chosen from the request's `Accept` before the credentials are
//! judged: GitHub answers `{"error":"Not Found"}` as JSON to a bogus client id
//! and `Not Found` as `text/plain` to the same request without the header. So a
//! refusal is exactly as good a witness as a grant, and it needs no secret, no
//! valid code, and redeems nothing. Nothing here can create or spend a grant.
//!
//! # Why it sends the daemon's own request
//!
//! Through [`Exchange::probe_request`], not a hand-rolled `reqwest` call. A
//! test that rebuilt the request would assert its own spelling of the headers,
//! which is the failure mode this suite exists to close.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "the live probes reach the vendors through any proxy the lane's environment sets, which `direct` would refuse"
)]

use afd_connector::exchange::Exchange;
use afd_connector::provider::Provider;
use afd_db::config::DbRole;
use afd_db::test_util::TestDatabase;

/// A redemption whose values cannot redeem anything, and do not need to.
const FORM: [(&str, &str); 5] = [
    ("grant_type", "authorization_code"),
    ("client_id", "vendor-contract-probe-not-a-client"),
    ("client_secret", "vendor-contract-probe-not-a-secret"),
    ("code", "vendor-contract-probe-not-a-code"),
    (
        "redirect_uri",
        "https://example.invalid/vendor-contract-probe",
    ),
];

/// The media type [`afd_connector::complete`] can read.
const JSON_MEDIA_TYPE: &str = "application/json";
const HEADER_CONTENT_TYPE: &str = "content-type";
/// A vendor call that hangs is an environment fact, not a contract failure —
/// the suite says which by timing out rather than blocking the lane.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
/// A throttle is the environment answering, not the contract (RULE ECL).
const TOO_MANY_REQUESTS: reqwest::StatusCode = reqwest::StatusCode::TOO_MANY_REQUESTS;

/// A token that authorizes nothing — see the listing test's note on why that
/// is the right credential for a rule judged before the credential.
const NO_TOKEN: &str = "vendor-contract-probe-not-a-token";

/// GitHub's answer to a request it declines to process at all, as opposed to
/// one it processed and would not authorize (401).
const ADMINISTRATIVE_REFUSAL: u16 = 403;

/// Where each app with code of its own has its code redeemed, as the lane's
/// rows list it. A subscription redeems none.
async fn token_urls() -> Vec<(Provider, String)> {
    let database = TestDatabase::shared().open(DbRole::Api, &[]).await;
    let mut connection = database.acquire().await.expect("a pooled connection");
    let mut listed = Vec::new();
    for &provider in Provider::ALL {
        let token_url: Option<String> = sqlx::query_scalar(
            "SELECT manifest->>'token_url' FROM connector.apps WHERE provider = $1",
        )
        .bind(provider.id())
        .fetch_one(&mut *connection)
        .await
        .expect("the lane publishes every app with code of its own");
        listed.extend(token_url.map(|address| (provider, address)));
    }
    listed
}

/// Every shipped provider answers the daemon's exchange request in JSON.
///
/// Walks [`Provider::ALL`] rather than naming five endpoints, so a sixth
/// provider cannot land without this proof covering it.
///
/// # A vendor being down is not a defect (RULE ECL)
///
/// This runs in a REQUIRED lane against five endpoints nobody here operates, so
/// it must tell a broken contract from a bad afternoon. A transport failure, a
/// throttle, or a vendor 5xx says nothing about the header the daemon sends:
/// each is reported by name and SKIPPED. Only an endpoint that answered
/// normally and answered in a format `complete` cannot read fails the lane.
///
/// The lane's own doctrine applies to the skip too — "0 tests ran" reads
/// exactly like a pass — so a run where every provider was unreachable fails
/// rather than reporting a green it did not earn.
#[tokio::test]
async fn every_provider_answers_the_exchange_in_the_format_the_daemon_parses() {
    let client = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .build()
        .expect("a client");
    let exchange = Exchange::new(client);
    let mut graded = 0_usize;

    for (provider, endpoint) in token_urls().await {
        let answer = match exchange.probe_request(&endpoint, &FORM).send().await {
            Ok(answer) => answer,
            Err(source) => {
                eprintln!(
                    "environment: {} at {endpoint} could not be reached ({source}); \
                     the request contract is ungraded for it this run",
                    provider.id(),
                );
                continue;
            }
        };

        let status = answer.status();
        if status == TOO_MANY_REQUESTS || status.is_server_error() {
            eprintln!(
                "environment: {} answered {status} at {endpoint}; a throttle or a \
                 vendor fault says nothing about the header we send",
                provider.id(),
            );
            continue;
        }

        let media_type = answer
            .headers()
            .get(HEADER_CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();

        assert!(
            media_type.starts_with(JSON_MEDIA_TYPE),
            "{} answered `{media_type}` at {endpoint}; `complete` reads every \
             answer with serde_json, so anything else is a grant the daemon \
             cannot read. Check the `Accept` header the exchange sends.",
            provider.id(),
        );
        graded += 1;
    }

    assert!(
        graded > 0,
        "no provider could be reached, so this run graded nothing — a green here \
         would be indistinguishable from a proof, which is the failure the lane's \
         own zero-test guard exists for",
    );
}

/// GitHub accepts the daemon's installation-listing request at all.
///
/// # The second half of the same lesson
///
/// The suite above proves the token endpoint answers in a format the daemon
/// parses. It cannot see the call AFTER the exchange, and that is where the
/// next header went missing: `api.github.com` refuses a request carrying no
/// `User-Agent` with **403 "Request forbidden by administrative rules"**,
/// before it reads `Authorization` at all. `reqwest` sends no default one.
///
/// So every live GitHub connect got its grant, spent it on the installation
/// listing, and was refused — while the fake provider, which enforces no such
/// rule, held the suite green. Same shape as the `Accept` defect, one call
/// later.
///
/// # What a bogus token proves
///
/// The administrative rule is judged BEFORE the credential: with a
/// `User-Agent` the vendor answers 401 "Requires authentication", and without
/// one it answers 403 regardless of the token. So a junk token separates the
/// two answers exactly, redeems nothing, and needs no secret.
///
/// A 403 here is the defect. Anything else — including the 401 this expects —
/// means the request cleared the rule.
#[tokio::test]
async fn github_accepts_the_installation_listing_this_daemon_sends() {
    let client = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .build()
        .expect("a client");

    let answer = match afd_connector::github::probe_listing_request(&client, NO_TOKEN)
        .send()
        .await
    {
        Ok(answer) => answer,
        Err(source) => {
            // The lane's doctrine: a transport failure says nothing about the
            // headers we send, so it is reported and skipped rather than
            // failing a contract it did not test.
            eprintln!(
                "environment: api.github.com could not be reached ({source});                  the listing contract is ungraded this run",
            );
            return;
        }
    };

    let status = answer.status();
    if status == TOO_MANY_REQUESTS || status.is_server_error() {
        eprintln!(
            "environment: api.github.com answered {status}; a throttle or a vendor              fault says nothing about the header we send",
        );
        return;
    }

    assert_ne!(
        status.as_u16(),
        ADMINISTRATIVE_REFUSAL,
        "api.github.com refused the daemon's own listing request with 403. That is          the administrative-rules refusal, not an authorization one: the request          is missing a header the vendor requires — `User-Agent` is the one that          has gone missing before. Every GitHub connect fails at the installation          listing while this holds.",
    );
}
