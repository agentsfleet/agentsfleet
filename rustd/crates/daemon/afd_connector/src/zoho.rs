//! Zoho's multi-data-centre resolution: which accounts server issued the code.
//!
//! Zoho's authorize step always starts at the US accounts server whatever
//! region the person is in, and the callback appends `location` naming the data
//! centre that actually issued the `code`. That code is redeemable ONLY at that
//! centre's accounts server — exchanging or later refreshing at the wrong one
//! fails `invalid_grant` — so the token endpoint is a per-callback fact rather
//! than a per-provider one.
//!
//! Every centre's accounts server is `accounts.zoho.<tld>` except Canada, whose
//! server lives on a different apex domain entirely. That is Zoho's own
//! irregularity, documented in their multi-DC table, not a suffix guessed here.
//! The servers themselves are [`ZOHO_ACCOUNTS_SERVERS`], shared with the refresh
//! exchange that refuses every other host.

use af_core::credential::{ZOHO_ACCOUNTS_SERVERS, ZOHO_TOKEN_PATH};

/// One of Zoho's data centres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataCentre {
    /// The default, for a callback that names no centre this build knows.
    UnitedStates,
    Europe,
    India,
    Australia,
    China,
    Japan,
    Canada,
}

impl DataCentre {
    /// The centre a callback's `location` names, if this build knows it.
    fn named(location: &str) -> Option<Self> {
        Some(match location {
            "us" => Self::UnitedStates,
            "eu" => Self::Europe,
            "in" => Self::India,
            "au" => Self::Australia,
            "cn" => Self::China,
            "jp" => Self::Japan,
            "ca" => Self::Canada,
            _ => return None,
        })
    }

    /// [`Self::named`], or the United States when the callback names none.
    ///
    /// The fail-safe answer rather than a guess: it is where every authorize
    /// starts, so it is the centre a single-region tenant's code came from, and
    /// a wrong guess costs a refused exchange rather than a misplaced token.
    fn of(location: Option<&str>) -> Self {
        location.and_then(Self::named).unwrap_or(Self::UnitedStates)
    }

    /// This centre's accounts server, which is also where a refresh is minted.
    ///
    /// The pattern names every server in the shared list, so a server added
    /// there without a centre here, or the reverse, fails the build rather
    /// than refusing that region's mints at runtime.
    const fn accounts_base(self) -> &'static str {
        let [us, eu, india, au, cn, jp, ca] = ZOHO_ACCOUNTS_SERVERS;
        match self {
            Self::UnitedStates => us,
            Self::Europe => eu,
            Self::India => india,
            Self::Australia => au,
            Self::China => cn,
            Self::Japan => jp,
            Self::Canada => ca,
        }
    }
    /// This centre's Zoho Desk API base URL.
    const fn desk_base(self) -> &'static str {
        match self {
            Self::UnitedStates => "https://desk.zoho.com",
            Self::Europe => "https://desk.zoho.eu",
            Self::India => "https://desk.zoho.in",
            Self::Australia => "https://desk.zoho.com.au",
            Self::China => "https://desk.zoho.com.cn",
            Self::Japan => "https://desk.zoho.jp",
            Self::Canada => "https://desk.zohocloud.ca",
        }
    }
}

/// The accounts server a callback's `location` names.
///
/// Persisted on the grant so a later refresh mints at the same centre the
/// original code was issued by.
#[must_use]
pub fn accounts_base(location: Option<&str>) -> &'static str {
    DataCentre::of(location).accounts_base()
}

/// The Zoho Desk API base URL for `location`.
#[must_use]
pub fn desk_base(location: Option<&str>) -> &'static str {
    DataCentre::of(location).desk_base()
}

/// Resolves the Zoho Desk API base from OAuth `api_domain` and `location`.
///
/// Live Zoho OAuth returns `https://www.zohoapis.<tld>` in `api_domain`,
/// whereas Zoho Desk serves `/api/v1/{organizations,webhooks}` on
/// `https://desk.zoho.<tld>` (`desk.zohocloud.ca` for Canada). Only one of
/// Zoho's seven canonical regional Desk origins (`DESK_BASES`) is accepted;
/// any other or untrusted origin falls back to [`desk_base(location)`] so
/// OAuth access tokens can never be steered to an arbitrary host.
#[must_use]
pub fn resolve_desk_base<'a>(api_domain: Option<&'a str>, location: Option<&str>) -> &'a str {
    api_domain
        .map(|raw| raw.trim().trim_end_matches('/'))
        .and_then(|candidate| {
            DESK_BASES
                .iter()
                .copied()
                .find(|known| known.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or_else(|| desk_base(location))
}

/// Known canonical Zoho Desk regional API origins used to validate JWKS URLs
/// without ever making outbound requests to untrusted hosts.
const DESK_BASES: [&str; 7] = [
    DataCentre::UnitedStates.desk_base(),
    DataCentre::Europe.desk_base(),
    DataCentre::India.desk_base(),
    DataCentre::Australia.desk_base(),
    DataCentre::China.desk_base(),
    DataCentre::Japan.desk_base(),
    DataCentre::Canada.desk_base(),
];

/// Canonical regional Zoho Desk JWKS URL (`https://desk.zoho.<tld>/.well-known/jwks.json`).
///
/// Only accepts one of Zoho's seven documented regional Desk hosts; any
/// unknown or empty value falls back to the US default so stored metadata can
/// never steer outbound key fetches to an arbitrary origin.
#[must_use]
pub fn jwks_url(api_domain: Option<&str>) -> String {
    let origin = api_domain
        .map(|raw| raw.trim().trim_end_matches('/'))
        .and_then(|candidate| {
            DESK_BASES
                .iter()
                .copied()
                .find(|known| known.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or_else(|| DataCentre::UnitedStates.desk_base());
    format!("{origin}/.well-known/jwks.json")
}

/// Where a code issued at the data centre `location` names is redeemed.
///
/// `None` for a centre this build does not know, whose code is tried at the
/// address the app's row lists.
#[must_use]
pub(crate) fn token_url(location: &str) -> Option<String> {
    let base = DataCentre::named(location)?.accounts_base();
    Some(format!("{base}{ZOHO_TOKEN_PATH}"))
}

#[cfg(test)]
mod tests {
    use super::{accounts_base, desk_base, resolve_desk_base, token_url};

    #[test]
    fn zoho_desk_base_maps_generic_zohoapis_domains_to_regional_desk_host() {
        assert_eq!(desk_base(Some("us")), "https://desk.zoho.com");
        assert_eq!(desk_base(Some("eu")), "https://desk.zoho.eu");
        assert_eq!(desk_base(Some("in")), "https://desk.zoho.in");
        assert_eq!(desk_base(Some("au")), "https://desk.zoho.com.au");
        assert_eq!(desk_base(Some("cn")), "https://desk.zoho.com.cn");
        assert_eq!(desk_base(Some("jp")), "https://desk.zoho.jp");
        assert_eq!(desk_base(Some("ca")), "https://desk.zohocloud.ca");
        assert_eq!(
            resolve_desk_base(Some("https://www.zohoapis.com"), Some("us")),
            "https://desk.zoho.com"
        );
        assert_eq!(
            resolve_desk_base(Some("https://www.zohoapis.in"), Some("in")),
            "https://desk.zoho.in"
        );
        assert_eq!(
            resolve_desk_base(Some("https://WWW.ZOHOAPIS.COM"), Some("us")),
            "https://desk.zoho.com"
        );
        assert_eq!(
            resolve_desk_base(Some("https://desk.zoho.eu"), Some("eu")),
            "https://desk.zoho.eu"
        );
        assert_eq!(
            resolve_desk_base(Some("http://127.0.0.1:41234"), Some("us")),
            "https://desk.zoho.com"
        );
        assert_eq!(
            resolve_desk_base(Some("https://evil.example"), Some("eu")),
            "https://desk.zoho.eu"
        );
        assert_eq!(resolve_desk_base(None, Some("eu")), "https://desk.zoho.eu");
        assert_eq!(
            resolve_desk_base(Some(""), Some("in")),
            "https://desk.zoho.in"
        );
        assert_eq!(
            resolve_desk_base(Some("not-a-url"), Some("eu")),
            "https://desk.zoho.eu"
        );
        assert_eq!(
            resolve_desk_base(Some("mailto:ops@example.com"), Some("us")),
            "https://desk.zoho.com"
        );
    }

    #[test]
    fn jwks_url_accepts_only_canonical_zoho_desk_origins() {
        assert_eq!(
            super::jwks_url(Some("https://desk.zoho.in/")),
            "https://desk.zoho.in/.well-known/jwks.json"
        );
        assert_eq!(
            super::jwks_url(Some("https://desk.zoho.eu")),
            "https://desk.zoho.eu/.well-known/jwks.json"
        );
        assert_eq!(
            super::jwks_url(Some("https://evil.example")),
            "https://desk.zoho.com/.well-known/jwks.json"
        );
        assert_eq!(
            super::jwks_url(None),
            "https://desk.zoho.com/.well-known/jwks.json"
        );
    }

    /// Each documented centre resolves to its own accounts server.
    #[test]
    fn every_named_data_centre_resolves_to_its_own_accounts_server() {
        let expected = [
            ("us", "https://accounts.zoho.com"),
            ("eu", "https://accounts.zoho.eu"),
            ("in", "https://accounts.zoho.in"),
            ("au", "https://accounts.zoho.com.au"),
            ("cn", "https://accounts.zoho.com.cn"),
            ("jp", "https://accounts.zoho.jp"),
        ];
        for (location, base) in expected {
            assert_eq!(accounts_base(Some(location)), base, "`{location}`");
        }
    }

    /// Canada is the irregular one — a different apex domain, not `zoho.ca`.
    ///
    /// Pinned on its own because it is the entry a reader would "correct" into
    /// the pattern its six neighbours follow, and the correction would send
    /// every Canadian exchange to a host that refuses it.
    #[test]
    fn canada_lives_on_zohocloud_rather_than_under_the_zoho_apex() {
        assert_eq!(accounts_base(Some("ca")), "https://accounts.zohocloud.ca");
    }

    /// An absent or unrecognised location is the United States.
    #[test]
    fn an_unknown_or_absent_location_falls_back_to_the_united_states() {
        for location in [None, Some(""), Some("mars"), Some("EU")] {
            assert_eq!(accounts_base(location), "https://accounts.zoho.com");
        }
    }

    /// A named centre redeems at its own accounts server, and an unknown one
    /// names nowhere, so the listed address answers for it.
    #[test]
    fn only_a_known_centre_names_where_its_code_is_redeemed() {
        for (location, address) in [
            ("us", Some("https://accounts.zoho.com/oauth/v2/token")),
            ("eu", Some("https://accounts.zoho.eu/oauth/v2/token")),
            ("ca", Some("https://accounts.zohocloud.ca/oauth/v2/token")),
            ("mars", None),
            ("EU", None),
            ("", None),
        ] {
            assert_eq!(token_url(location).as_deref(), address, "`{location}`");
        }
    }
}
