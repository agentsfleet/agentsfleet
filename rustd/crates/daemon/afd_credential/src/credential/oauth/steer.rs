//! Where a stored refresh handle sends the platform's client secret.
//!
//! A refresh grant posts this deployment's `client_id` and `client_secret`, and
//! a Zoho handle names the accounts server that post lands on. The handle is
//! bytes the workspace wrote, and the generic secrets route accepts any of
//! them, so the server is held HERE, at the code that posts: [`endpoint`] dials
//! only the app's published address or one of [`ZOHO_ACCOUNTS_SERVERS`], and
//! refuses everything else before a byte leaves the process. The SSRF guard a
//! tenant `base_url` passes is not enough for this, because it admits any
//! public `https` host.
//!
//! [`steer`] is the one reader of the field, shared with the run plane's mint
//! admission, which refuses the same handles earlier and under the provider
//! they claim to be.

use af_core::credential::{FIELD_ACCOUNTS_BASE, ZOHO_ACCOUNTS_SERVERS, ZOHO_TOKEN_PATH};
use serde_json::{Map, Value};

/// Where a stored handle asks its refresh to be posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steer<'a> {
    /// Where the app's published row says; the handle names no server.
    Declared,
    /// To the accounts server `base` the handle names.
    To(&'a str),
}

/// Where `handle` asks its refresh to be posted.
///
/// A base that is not a string is no override at all, as the exchange has
/// always read it: the post goes where the app's published row says.
#[must_use]
pub fn steer(handle: &Value) -> Steer<'_> {
    handle.as_object().map_or(Steer::Declared, fields)
}

/// Whether `base` is one of Zoho's accounts servers, exactly as written.
#[must_use]
pub fn is_zoho_accounts_server(base: &str) -> bool {
    ZOHO_ACCOUNTS_SERVERS.contains(&base)
}

/// [`steer`], over a handle already known to be an object.
fn fields(handle: &Map<String, Value>) -> Steer<'_> {
    handle
        .get(FIELD_ACCOUNTS_BASE)
        .and_then(Value::as_str)
        .map_or(Steer::Declared, Steer::To)
}

/// Where this exchange posts, or `None` to refuse the mint unsent.
///
/// The handle's own accounts server wins over the published address, because a
/// refresh token is redeemable at one data centre and posting it at another
/// fails `invalid_grant`. It wins only when it is one of the servers a callback
/// writes, so no address dialled is ever one a tenant wrote.
pub(super) fn endpoint(
    handle: &Map<String, Value>,
    declared: &str,
    allowed_accounts_bases: &[&str],
) -> Option<Box<str>> {
    match fields(handle) {
        Steer::Declared => Some(declared.into()),
        Steer::To(base) => allowed_accounts_bases
            .contains(&base)
            .then(|| format!("{base}{ZOHO_TOKEN_PATH}").into()),
    }
}

#[cfg(test)]
#[path = "steer_tests.rs"]
mod tests;
