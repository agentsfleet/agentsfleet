//! Trigger parsing and set-level uniqueness.

use serde_json::json;

use super::raw::WEBHOOK_SOURCE_MAX_BYTES;
use super::{Trigger, VERIFIED_WEBHOOK_SOURCES, WebhookVerifier, parse_set, parse_triggers, raw};
use crate::Error;
use crate::error::ErrorKind;

#[test]
fn two_webhooks_on_one_source_are_refused() {
    assert!(matches!(
        parse_set(vec![webhook("github", None), webhook("github", None)]),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::InvalidTriggerSet { .. })
    ));
}

/// A name another product gave is taken at any length; only the source has a
/// bound, the one the index that holds it has.
#[test]
fn long_names_are_taken_and_only_the_source_is_bounded() -> Result<(), Error> {
    let trigger = |source: &str| {
        json!([{
            "type": "webhook",
            "source": source,
            "events": ["e".repeat(300)],
            "repositories": [format!("acme/{}", "r".repeat(300))],
            "credential_name": "c".repeat(300),
            "verifier": {"scheme": "body-hex", "header": "X".repeat(300)},
        }])
        .to_string()
    };
    let longest = "s".repeat(WEBHOOK_SOURCE_MAX_BYTES);
    assert_eq!(WEBHOOK_SOURCE_MAX_BYTES, 2_566);

    assert_eq!(parse_triggers(&trigger(&longest))?.len(), 1);
    assert!(matches!(
        parse_triggers(&trigger(&format!("{longest}s"))),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::OutOfBounds { .. })
    ));
    Ok(())
}

/// Schedules have routes of their own, so a trigger list names none.
#[test]
fn a_cron_trigger_is_an_unknown_kind() {
    assert!(matches!(
        parse_triggers(r#"[{"type": "cron", "schedule": "0 9 * * *"}]"#),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::InvalidFieldType { .. })
    ));
}

/// The exported source names are exactly the scheme table's, in its order, so
/// the prompt and the refusal built from them cannot drift from the ingress.
#[test]
fn verified_sources_are_the_schemes() {
    let schemes: Vec<_> = af_webhook::Scheme::ALL
        .iter()
        .map(|scheme| scheme.source())
        .collect();
    assert_eq!(VERIFIED_WEBHOOK_SOURCES.as_slice(), schemes.as_slice());
}

/// A source with a scheme this daemon ships needs nothing more; any other
/// source is verifiable only on the Svix route, so it must name its secret.
#[test]
fn a_webhook_is_valid_only_when_some_route_can_verify_it() -> Result<(), Error> {
    for source in VERIFIED_WEBHOOK_SOURCES {
        parse_set(vec![webhook(source, None)])?;
    }

    let svix = parse_set(vec![webhook("stripe", Some(raw::Verifier::SvixV1 {}))])?;
    assert!(matches!(
        svix.first(),
        Some(Trigger::Webhook(hook))
            if hook.verifier.as_ref().map(WebhookVerifier::family) == Some(af_webhook::Family::SvixV1)
    ));

    assert!(matches!(
        parse_set(vec![webhook("stripe", None)]),
        Err(ref refused) if matches!(
            refused.kind(),
            ErrorKind::UnverifiableWebhookSource { provider } if &**provider == "stripe"
        )
    ));
    Ok(())
}

/// Source-addressed routing makes declaration order irrelevant.
#[test]
fn a_svix_signed_source_can_follow_another_webhook() -> Result<(), Error> {
    let parsed = parse_set(vec![
        webhook("github", None),
        webhook("clerk", Some(raw::Verifier::SvixV1 {})),
    ])?;
    assert_eq!(parsed.len(), 2);
    Ok(())
}

/// An empty set is a fleet only ever talked to: it parses, and declares
/// nothing that could wake it besides a message.
#[test]
fn an_empty_trigger_set_is_a_message_only_fleet() -> Result<(), Error> {
    assert!(parse_set(Vec::new())?.is_empty());
    Ok(())
}

#[test]
fn arity_and_required_trigger_fields_fail_closed() {
    assert!(matches!(
        parse_set(vec![webhook("", None)]),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::InvalidTriggerSet { .. })
    ));

    assert!(matches!(
        parse_set(vec![webhook("stripe", Some(raw::Verifier::BodyHex { header: None }))]),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::InvalidSignatureConfig { .. })
    ));
    assert_eq!(
        super::ChannelId::parse_direct_message("C01234567").ok(),
        None
    );
    assert!(
        super::ChannelId::parse_direct_message("D01234567").is_ok_and(|id| id.is_direct_message())
    );
    assert!(
        serde_json::from_str::<raw::Verifier>(r#"{"scheme":"slack-v0","header":"X-Sig"}"#)
            .err()
            .is_some()
    );
    for mention in [
        raw::Trigger::Mention {
            source: None,
            channels: Some(vec!["C01234567".to_owned()]),
        },
        raw::Trigger::Mention {
            source: Some("slack".to_owned()),
            channels: None,
        },
    ] {
        assert!(matches!(
            parse_set(vec![mention]),
            Err(ref refusal) if matches!(refusal.kind(), ErrorKind::InvalidTriggerSet { .. })
        ));
    }
    assert_eq!(WebhookVerifier::SvixV1.header(), None);
    assert!(
        parse_set(vec![webhook("github", Some(raw::Verifier::SvixV1))])
            .err()
            .is_some()
    );
    let mention = || raw::Trigger::Mention {
        source: Some("slack".to_owned()),
        channels: Some(vec!["C01234567".to_owned()]),
    };
    assert!(parse_set(vec![mention(), mention()]).err().is_some());
    assert!(
        parse_set(vec![mention(), webhook("github", None)])
            .ok()
            .is_some()
    );
}

#[test]
fn a_mention_trigger_accepts_multiple_channels_and_refuses_empty() -> Result<(), Error> {
    let multi = parse_triggers(
        r#"[{"type":"mention","source":"slack","channels":["C01234567","C09876543"]}]"#,
    )?;
    assert!(matches!(
        &*multi,
        [Trigger::Mention(mention)]
            if mention
                .channels
                .iter()
                .map(super::ChannelId::as_str)
                .eq(["C01234567", "C09876543"])
    ));
    assert!(matches!(
        parse_triggers(r#"[{"type":"mention","source":"slack","channels":[]}]"#),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::OutOfBounds { .. })
    ));
    assert!(matches!(
        parse_triggers(
            r#"[{"type":"mention","source":"slack","channels":["C01234567","not-a-channel"]}]"#
        ),
        Err(ref refusal) if matches!(refusal.kind(), ErrorKind::InvalidTriggerSet { .. })
    ));
    Ok(())
}

fn webhook(source: &str, verifier: Option<raw::Verifier>) -> raw::Trigger {
    raw::Trigger::Webhook {
        source: Some(source.to_owned()),
        events: Some(vec!["push".to_owned()]),
        repositories: Some(vec!["agentsfleet/agentsfleet".to_owned()]),
        credential_name: Some("github-webhook".to_owned()),
        verifier,
    }
}
