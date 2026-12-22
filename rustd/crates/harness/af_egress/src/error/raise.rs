//! How a failure becomes an [`Error`](super::Error): the lift, and a raiser
//! for each refusal that carries data.

use super::{Error, ErrorKind};

// A client reqwest would not build is the one lift: `?` meets it in
// `Network::new` (`docs/RUST_ERROR_STANDARD.md` rule 2).
af_core::error_lifts!(Error, ErrorKind:
    reqwest::Error => Client,
);

/// The URL does not parse, for `reason`.
pub(crate) fn invalid_url(reason: url::ParseError) -> Error {
    Error::from(ErrorKind::InvalidUrl { reason })
}

/// The URL carries credentials in its userinfo.
pub(crate) fn userinfo_not_allowed() -> Error {
    Error::from(ErrorKind::UserinfoNotAllowed)
}

/// Header `name` cannot be sent.
pub(crate) fn invalid_header(name: &str) -> Error {
    Error::from(ErrorKind::InvalidHeader {
        name: name.to_owned(),
    })
}

/// The URL is not HTTPS.
pub(crate) fn https_required() -> Error {
    Error::from(ErrorKind::HttpsRequired)
}

/// `method` is not sent here.
pub(crate) fn method_not_allowed(method: &str) -> Error {
    Error::from(ErrorKind::MethodNotAllowed {
        method: method.to_owned(),
    })
}

/// `host` is not in the fleet's network allowlist.
pub(crate) fn host_not_allowed(host: &str) -> Error {
    Error::from(ErrorKind::HostNotAllowed {
        host: host.to_owned(),
    })
}

/// `host` is, or resolves to, an address this runner never reaches.
pub(crate) fn egress_denied(host: &str) -> Error {
    Error::from(ErrorKind::EgressDenied {
        host: host.to_owned(),
    })
}

/// Request set `header` on `host`, colliding with sign-in `sign_in`.
pub(crate) fn sign_in_conflict(header: &str, host: &str, sign_in: &str) -> Error {
    Error::from(ErrorKind::SignInConflict {
        header: header.to_owned(),
        host: host.to_owned(),
        sign_in: sign_in.to_owned(),
    })
}

/// `host` has the sign-ins `names`, and the request chose none.
pub(crate) fn sign_in_unchosen(host: &str, names: &[&str]) -> Error {
    Error::from(ErrorKind::SignInUnchosen {
        host: host.to_owned(),
        names: names.join(", "),
    })
}

/// Credential `name` is not sent to `host`.
pub(crate) fn credential_host_not_allowed(name: &str, host: &str) -> Error {
    Error::credential_host_not_allowed(name, host)
}

/// A minted token the masker would not take, for `source`.
pub(crate) fn unmaskable(source: af_secrets::Error) -> Error {
    Error::from(ErrorKind::Unmaskable { source })
}

/// `host` could not be reached, for `reason`, a fixed phrase with no URL.
pub(crate) fn upstream_unreachable(host: &str, reason: &'static str) -> Error {
    Error::from(ErrorKind::UpstreamUnreachable {
        host: host.to_owned(),
        reason,
    })
}

/// One error of each kind, named, for the suites that read every refusal the
/// way the model does. `Unmaskable` is not among them: no input makes the
/// masker refuse a token, so none can be built here.
///
/// # Panics
/// When reqwest builds a request from a URL that does not parse, which would
/// be a change in reqwest rather than a runtime condition.
#[cfg(any(test, feature = "test-util"))]
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
pub fn one_of_each_kind() -> Vec<(&'static str, Error)> {
    #[expect(
        clippy::disallowed_methods,
        reason = "a sample client that only builds a request from a bad URL; it never sends, so neither the egress guard nor a proxy rule applies"
    )]
    let unbuilt = reqwest::Client::new()
        .get("not a url")
        .build()
        .expect_err("reqwest refuses a URL that does not parse");
    vec![
        ("client", Error::from(unbuilt)),
        ("invalid url", invalid_url(url::ParseError::EmptyHost)),
        ("userinfo not allowed", userinfo_not_allowed()),
        ("invalid header", invalid_header("x")),
        ("https required", https_required()),
        ("method not allowed", method_not_allowed("TRACE")),
        ("host not allowed", host_not_allowed("h.example")),
        ("egress denied", egress_denied("10.0.0.1")),
        (
            "sign in conflict",
            sign_in_conflict("Authorization", "h.example", "grafana"),
        ),
        (
            "sign in unchosen",
            sign_in_unchosen("h.example", &["live", "test"]),
        ),
        (
            "credential host not allowed",
            credential_host_not_allowed("n", "h.example"),
        ),
        ("secret not found", Error::secret_not_found("n", "f")),
        (
            "secret field not found",
            Error::secret_field_not_found("n", "f", &["token"]),
        ),
        (
            "mint refused",
            Error::mint_refused(af_core::error_code::GH_MINT_FAILED, "d"),
        ),
        (
            "upstream unreachable",
            upstream_unreachable("h.example", "r"),
        ),
    ]
}
