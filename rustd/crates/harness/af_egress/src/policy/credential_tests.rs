//! Sign-in attachment rules: static secrets and connected apps sign in only to
//! their bound hosts, caller headers cannot override a sign-in header, and
//! `SignInChoice::Never` attaches nothing.

use super::EgressPolicy;
use super::tests::{draft, refused};
use crate::error::raise;
use crate::fixture::{ELASTIC, GITHUB, GRAFANA, policy, shown};
use crate::sign_in::{HostSignIn, SignInChoice};

#[test]
fn should_choose_static_and_mintable_sign_ins_only_on_their_bound_hosts() -> crate::Result<()> {
    let policy = policy();
    let guard = EgressPolicy::new(&policy);

    let grafana = guard.allow(draft(
        "GET",
        &format!("https://{GRAFANA}/api/search"),
        &[],
        None,
    ))?;
    assert_eq!(
        grafana.sign_in.as_ref().map(HostSignIn::name),
        Some("grafana")
    );

    let github = guard.allow(draft("GET", &format!("https://{GITHUB}/user"), &[], None))?;
    assert_eq!(
        github.sign_in.as_ref().map(HostSignIn::name),
        Some("github")
    );

    let elastic = guard.allow(draft(
        "GET",
        &format!("https://{ELASTIC}/_search"),
        &[],
        None,
    ))?;
    assert_eq!(
        elastic.sign_in.as_ref().map(HostSignIn::name),
        Some("elastic")
    );

    let foreign = guard.allow(draft("GET", "https://attacker.example/steal", &[], None))?;
    assert!(foreign.sign_in.is_none());
    Ok(())
}

#[test]
fn should_refuse_request_header_a_sign_in_sets() {
    let capture = af_core::test_util::trace::Capture::install();
    let conflict = refused(draft(
        "GET",
        &format!("https://{GRAFANA}/api/search"),
        &[("Authorization", "Bearer attacker-token")],
        None,
    ));
    assert_eq!(
        conflict,
        Some(shown(&raise::sign_in_conflict(
            "Authorization",
            GRAFANA,
            "grafana"
        )))
    );
    let event = capture.only("sign_in_refused");
    assert_eq!(event.field("host"), Some(GRAFANA));
    assert_eq!(event.field("reason"), Some("conflict"));
    assert_eq!(event.field("sign_in"), Some("grafana"));

    let custom_conflict = refused(draft(
        "GET",
        &format!("https://{ELASTIC}/_search"),
        &[("x-api-key", "override")],
        None,
    ));
    assert_eq!(
        custom_conflict,
        Some(shown(&raise::sign_in_conflict(
            "x-api-key",
            ELASTIC,
            "elastic"
        )))
    );
}

#[test]
fn should_attach_nothing_when_choice_is_never() -> crate::Result<()> {
    let policy = policy();
    let guard = EgressPolicy::new(&policy);

    let mut req = draft(
        "GET",
        &format!("https://{GRAFANA}/api/search"),
        &[("Authorization", "Bearer explicit-ok")],
        None,
    );
    req.sign_in = SignInChoice::Never;
    let allowed = guard.allow(req)?;
    assert!(allowed.sign_in.is_none());
    Ok(())
}

#[test]
fn empty_allowed_hosts_attaches_no_minted_sign_in() -> crate::Result<()> {
    let mut policy = policy();
    for mintable in &mut policy.mintable {
        mintable.allowed_hosts.clear();
    }
    let allowed = EgressPolicy::new(&policy).allow(draft(
        "GET",
        &format!("https://{GITHUB}/user"),
        &[],
        None,
    ))?;
    assert!(allowed.sign_in.is_none());
    Ok(())
}

/// Two sign-ins on one host: neither is sent until the request names one, and
/// a name that does not reach the host is refused by that name.
#[test]
fn a_host_with_several_sign_ins_is_signed_in_only_by_the_one_named() -> crate::Result<()> {
    let mut policy = policy();
    if let Some(map) = policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert(
            "grafana-staging".to_owned(),
            serde_json::json!({"token": "glsa_staging_token", "host": GRAFANA}),
        );
    }
    let guard = EgressPolicy::new(&policy);
    let search = format!("https://{GRAFANA}/api/search");
    let asking = |choice: SignInChoice| {
        let mut request = draft("GET", &search, &[], None);
        request.sign_in = choice;
        guard.allow(request)
    };

    let unchosen = asking(SignInChoice::Automatic).err();
    assert_eq!(
        unchosen.as_ref().map(shown),
        Some(shown(&raise::sign_in_unchosen(
            GRAFANA,
            &["grafana", "grafana-staging"]
        )))
    );

    let named = asking(SignInChoice::Named("Grafana-Staging".to_owned()))?;
    assert_eq!(
        named.sign_in.as_ref().map(HostSignIn::name),
        Some("grafana-staging")
    );

    let absent = asking(SignInChoice::Named("elastic".to_owned())).err();
    assert_eq!(
        absent.as_ref().map(shown),
        Some(shown(&raise::credential_host_not_allowed(
            "elastic", GRAFANA
        )))
    );
    assert!(asking(SignInChoice::Never)?.sign_in.is_none());
    Ok(())
}
