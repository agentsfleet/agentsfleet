use super::{Draft, EgressPolicy};
use crate::error::raise;
use crate::fixture::{Shown, policy, shown};
use crate::refusal::Refusal;
use crate::sign_in::SignInChoice;

pub(super) fn draft(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Draft {
    Draft {
        method: method.to_owned(),
        url: url.to_owned(),
        headers: headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        body: body.map(str::to_owned),
        sign_in: SignInChoice::Automatic,
    }
}

/// The URL `draft` is allowed to under the fixture policy, or why not.
pub(super) fn allow(draft: Draft) -> Result<String, Shown> {
    let policy = policy();
    EgressPolicy::new(&policy)
        .allow(draft)
        .map(|allowed| allowed.url.to_string())
        .map_err(|error| shown(&error))
}

pub(super) fn refused(draft: Draft) -> Option<Shown> {
    allow(draft).err()
}

#[test]
fn should_send_only_the_listed_methods_in_any_case() {
    let url = "https://api.github.com/repos/acme/widgets/pulls";

    assert_eq!(allow(draft("get", url, &[], None)), Ok(url.to_owned()));
    assert_eq!(
        refused(draft("TRACE", url, &[], None)),
        Some(shown(&raise::method_not_allowed("TRACE")))
    );
}

#[test]
fn should_refuse_an_unlisted_host_when_restricted_and_any_scheme_but_https() {
    let mut restricted = policy();
    restricted.network_policy.http_egress = af_wire::policy::HttpEgress::Restricted;
    assert_eq!(
        EgressPolicy::new(&restricted)
            .allow(draft("GET", "https://evil.example/x", &[], None))
            .err()
            .as_ref()
            .map(shown),
        Some(shown(&raise::host_not_allowed("evil.example")))
    );
    assert_eq!(
        refused(draft(
            "GET",
            "http://api.github.com/repos/acme/widgets/",
            &[],
            None
        )),
        Some(shown(&raise::https_required()))
    );
}

#[test]
fn should_refuse_an_allowlisted_address_literal_in_a_private_range() {
    assert_eq!(
        refused(draft("GET", "https://127.0.0.1/admin", &[], None)),
        Some(shown(&raise::egress_denied("127.0.0.1")))
    );
}

#[test]
fn should_refuse_a_host_header_and_credentials_in_the_userinfo() {
    assert_eq!(
        refused(draft(
            "GET",
            "https://demo-grafana.internal/",
            &[("Host", "evil.example")],
            None
        )),
        Some(shown(&raise::invalid_header("Host")))
    );
    assert_eq!(
        refused(draft(
            "GET",
            "https://user:pass@demo-grafana.internal/",
            &[],
            None
        )),
        Some(shown(&raise::userinfo_not_allowed()))
    );
}

#[test]
fn should_allow_any_path_on_listed_host_without_origin_rules() {
    let url = "https://api.github.com/repos/acme/other/pulls";
    assert_eq!(allow(draft("GET", url, &[], None)), Ok(url.to_owned()));
}

#[test]
fn should_refuse_a_url_that_does_not_parse() {
    let refusal = refused(draft("GET", "https://[::1", &[], None));

    assert!(
        matches!(refusal, Some((Some(Refusal::InvalidUrl), _))),
        "{refusal:?}"
    );
}

#[test]
fn should_allow_a_read_to_a_listed_host() {
    let github = "https://api.github.com/repos/acme/widgets/pulls";
    let elastic = "https://demo.es.example/index";

    assert_eq!(
        allow(draft("GET", github, &[], None)),
        Ok(github.to_owned())
    );
    assert_eq!(
        allow(draft("HEAD", elastic, &[], None)),
        Ok(elastic.to_owned())
    );
}

// `::1`, and the metadata address spelt IPv4-mapped must still fail closed under public egress.
#[test]
fn should_refuse_a_v6_literal_in_a_private_range() {
    let literals = [
        ("[::1]", "[::1]"),
        ("[::ffff:169.254.169.254]", "[::ffff:a9fe:a9fe]"),
    ];
    for (written, host) in literals {
        let policy = policy();
        let url = format!("https://{written}/admin");
        let refusal = EgressPolicy::new(&policy)
            .allow(draft("GET", &url, &[], None))
            .err()
            .as_ref()
            .map(shown);

        let refused = shown(&raise::egress_denied(host));
        assert_eq!(refusal, Some(refused), "{written}");
    }
}

#[test]
fn should_refuse_userinfo_carrying_only_a_name_or_only_a_password() {
    for userinfo in [
        "https://user@demo-grafana.internal/",
        "https://:secret@demo-grafana.internal/",
    ] {
        assert_eq!(
            refused(draft("GET", userinfo, &[], None)),
            Some(shown(&raise::userinfo_not_allowed())),
            "{userinfo}"
        );
    }
}

// A tool may build a body holding a credential it read for itself, so a
// draft's debug output names its method and sign_in choice and nothing it carries.
#[test]
fn should_debug_a_draft_as_its_method_and_sign_in_choice_alone() {
    let drafted = draft(
        "POST",
        "https://api.github.com/repos?sig=url-secret",
        &[("authorization", "Bearer header-secret")],
        Some("body-secret"),
    );

    assert_eq!(
        format!("{drafted:?}"),
        "Draft { method: \"POST\", sign_in: Automatic, .. }"
    );
}
