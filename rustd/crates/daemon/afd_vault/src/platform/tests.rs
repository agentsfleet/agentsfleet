#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{
    ANALYTICS_POSTHOG, APPROVAL_SIGNING, DEFAULT_STORAGE_CREDENTIAL, FIXED_NAMES, MAIL_SMTP,
    MEMORY_OPENAI, PlatformName, app_key, decision_key, is_storage_name, model_key, search_key,
};
use crate::SecretName;

const SAMPLE_APPS: &[&str] = &[
    "github",
    "slack",
    "linear",
    "jira",
    "zoho",
    "notion-mcp",
    "sentry-mcp",
    "pushover",
];
const SAMPLE_DECISIONS: &[&str] = &["typesafe", "openai", "perplexity", "cloudflare"];
const SAMPLE_SEARCH: &[&str] = &["parallel", "exa"];

#[test]
fn every_platform_name_is_a_purpose_then_a_vendor() {
    for fixed in FIXED_NAMES {
        SecretName::parse(fixed).expect("fixed name is a valid SecretName");
        PlatformName::parse_known(
            fixed,
            SAMPLE_APPS,
            SAMPLE_DECISIONS,
            SAMPLE_SEARCH,
            Some(DEFAULT_STORAGE_CREDENTIAL),
        )
        .expect("fixed name is in the closed platform list");
    }
    for app in SAMPLE_APPS {
        let name = app_key(app);
        SecretName::parse(&name).expect("app name is a valid SecretName");
        PlatformName::parse_known(
            &name,
            SAMPLE_APPS,
            SAMPLE_DECISIONS,
            SAMPLE_SEARCH,
            Some(DEFAULT_STORAGE_CREDENTIAL),
        )
        .expect("derived app name is in the closed list");
    }
    for decision in SAMPLE_DECISIONS {
        let name = decision_key(decision);
        SecretName::parse(&name).expect("decision name is a valid SecretName");
        PlatformName::parse_known(
            &name,
            SAMPLE_APPS,
            SAMPLE_DECISIONS,
            SAMPLE_SEARCH,
            Some(DEFAULT_STORAGE_CREDENTIAL),
        )
        .expect("derived decision name is in the closed list");
    }
    for vendor in SAMPLE_SEARCH {
        let name = search_key(vendor);
        SecretName::parse(&name).expect("search name is a valid SecretName");
        PlatformName::parse_known(
            &name,
            SAMPLE_APPS,
            SAMPLE_DECISIONS,
            SAMPLE_SEARCH,
            Some(DEFAULT_STORAGE_CREDENTIAL),
        )
        .expect("derived search name is in the closed list");
    }
    assert!(is_storage_name(DEFAULT_STORAGE_CREDENTIAL));
    PlatformName::parse_storage(DEFAULT_STORAGE_CREDENTIAL).expect("storage-r2 parses");
    PlatformName::parse_known(
        DEFAULT_STORAGE_CREDENTIAL,
        SAMPLE_APPS,
        SAMPLE_DECISIONS,
        SAMPLE_SEARCH,
        Some(DEFAULT_STORAGE_CREDENTIAL),
    )
    .expect("configured storage name is in the closed list");

    for provider in ["anthropic", "openai", "openrouter", "blazeinfer"] {
        SecretName::parse(&model_key(provider)).expect("model-<provider> is a valid SecretName");
    }
}

#[test]
fn should_refuse_platform_name_outside_the_list() {
    for refused in [
        "posthog-analytics",
        "github-app",
        "smtp-relay",
        "cloudflare-r2",
        "exa",
        "search-exaa",
        "app-unknown",
        "decision-unknown",
        "model-anthropic",
        "storage-",
        "storage-other",
        "anything",
        "",
    ] {
        assert!(
            PlatformName::parse_known(
                refused,
                SAMPLE_APPS,
                SAMPLE_DECISIONS,
                SAMPLE_SEARCH,
                Some(DEFAULT_STORAGE_CREDENTIAL),
            )
            .is_err(),
            "{refused} must be refused"
        );
    }
    assert_eq!(MAIL_SMTP, "mail-smtp");
    assert_eq!(MEMORY_OPENAI, "memory-openai");
    assert_eq!(ANALYTICS_POSTHOG, "analytics-posthog");
    assert_eq!(APPROVAL_SIGNING, "approval-signing");
}

#[test]
fn should_refuse_storage_name_without_prefix_or_suffix() {
    for bad in ["cloudflare-r2", "storage-", "storage_r2", "Storage-r2", ""] {
        assert!(!is_storage_name(bad), "{bad}");
        assert!(PlatformName::parse_storage(bad).is_err(), "{bad}");
    }
    let parsed = PlatformName::parse_storage("storage-s3");
    assert_eq!(
        parsed.ok().as_ref().map(PlatformName::as_str),
        Some("storage-s3")
    );
}
