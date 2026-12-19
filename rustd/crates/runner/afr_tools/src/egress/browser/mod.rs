//! Browser requests meet the same request policy as `http_request`.

use std::net::Ipv4Addr;

use af_egress::{Draft, Egress, Resolve, SignInChoice, blocked_literal, unblocked};
use guffbolt::tools::{Refusal, code};
use url::{Host, Url};

/// Addresses a guest can bind for one admitted browser destination.
#[derive(Debug, PartialEq, Eq)]
pub struct BrowserHost {
    /// The URL's validated domain, as the guest's hosts map expects it.
    pub name: String,
    /// Every IPv4 address from its resolution, with no blocked answer.
    pub addresses: Vec<Ipv4Addr>,
}

/// Checks the browser's actual request, with no credential placement. A
/// literal needs no hosts entry. Domain answers are checked as a whole.
///
/// # Errors
/// The shared egress policy or the sandbox's address rules refuse the request.
pub async fn check_browser_request(
    egress: &mut Egress<'_>,
    resolver: &dyn Resolve,
    method: String,
    url: String,
    body: Option<String>,
) -> Result<Option<BrowserHost>, Refusal> {
    if Url::parse(&url).is_ok_and(|parsed| blocked_literal(&parsed)) {
        return Err(blocked());
    }
    let outcome = egress
        .prepare(Draft {
            method,
            url,
            headers: Vec::new(),
            body,
            sign_in: SignInChoice::Never,
        })
        .await;
    let outbound = outcome.map_err(|error| {
        let refusal = super::refused(crate::catalog::BROWSER.name(), egress.run_id(), &error);
        Refusal::new(refusal.code, refusal.detail)
    })?;
    let Some(Host::Domain(name)) = outbound.url().host() else {
        return Ok(None);
    };
    let answer = resolver.resolve(name).await.map_err(|error| {
        let error_kind = format!("{:?}", error.kind());
        let event = "browser_dns_failed";
        tracing::debug!(event, error_kind, "browser address resolution failed");
        unresolved()
    })?;
    let addresses = unblocked(answer).map_err(|error| {
        let reason = error.to_string();
        let event = "browser_address_blocked";
        tracing::debug!(event, reason, "browser destination address was refused");
        blocked()
    })?;
    let addresses = addresses
        .into_iter()
        .filter_map(|address| match address {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        })
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        return Err(unresolved());
    }
    Ok(Some(BrowserHost {
        name: name.to_owned(),
        addresses,
    }))
}

fn blocked() -> Refusal {
    Refusal::new(
        code::BLOCKED_ADDRESS,
        "The browser destination has a private or reserved address.",
    )
}

fn unresolved() -> Refusal {
    Refusal::new(
        code::UPSTREAM_UNREACHABLE,
        "The browser destination has no reachable IPv4 address.",
    )
}

#[cfg(test)]
mod tests;
