//! How each vendor's comments are posted, paged and scanned for a marker.

use af_crypto::secret::SecretString;

use super::*;

#[test]
fn github_and_linear_scanners_handle_malformed_empty_and_post_bodies() {
    let turn =
        Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").unwrap_or_else(|_| unreachable!());
    let gh = GitHubProtocol {
        api_base: GITHUB_API_BASE.into(),
    };
    assert!(matches!(
        gh.scan_check_page(None, &turn, &1),
        PageScan::Failed("github_check_unreadable", Verdict::Retryable)
    ));
    assert!(matches!(
        gh.scan_check_page(Some(&json!([])), &turn, &1),
        PageScan::Absent
    ));

    let lin = LinearProtocol {
        api_base: LINEAR_API_BASE.into(),
    };
    assert!(matches!(
        lin.scan_check_page(None, &turn, &None),
        PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
    ));
    assert!(matches!(
        lin.scan_check_page(Some(&json!({"data":{}})), &turn, &None),
        PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
    ));
    // A page that does not say whether another follows proves nothing.
    let unended = json!({"data":{"issue":{"comments":{"nodes":[]}}}});
    assert!(matches!(
        lin.scan_check_page(Some(&unended), &turn, &None),
        PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
    ));
    assert_eq!(
        LinearProtocol::check_post_body(r#"{"data":{"commentCreate":{"success":true}}}"#),
        None
    );
    assert_eq!(
        LinearProtocol::check_post_body(r#"{"data":{"commentCreate":{"success":false}}}"#),
        Some(("linear_post_rejected", Verdict::Permanent))
    );
    assert_eq!(
        LinearProtocol::check_post_body("not json"),
        Some(("linear_post_unreadable", Verdict::Retryable))
    );
    assert_eq!(
        LinearProtocol::check_post_body(r#"{"errors":[{"message":"boom"}]}"#),
        Some(("linear_graphql_error", Verdict::Permanent))
    );
    assert_eq!(
        LinearProtocol::check_post_body(r#"{"errors":[{"extensions":{"code":"RATELIMITED"}}]}"#),
        Some(("linear_graphql_error", Verdict::Retryable))
    );
}

#[test]
fn jira_and_zoho_scanners_and_destination_guards_reject_injection()
-> Result<(), Box<dyn std::error::Error>> {
    let turn = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01")?;
    let jira = JiraProtocol::for_test(JIRA_API_BASE);
    assert!(matches!(
        jira.scan_check_page(None, &turn, &0),
        PageScan::Failed("jira_check_unreadable", Verdict::Retryable)
    ));
    assert!(matches!(
        jira.scan_check_page(Some(&json!({"comments":[]})), &turn, &0),
        PageScan::Failed("jira_check_unreadable", Verdict::Retryable)
    ));
    assert!(matches!(
        jira.scan_check_page(Some(&json!({"comments":[],"total":0})), &turn, &0),
        PageScan::Absent
    ));

    assert!(!GitHubProtocol::validate_destination(&GitHubDestination {
        repository: "org/../admin".into(),
        number: 1,
    }));
    assert!(GitHubProtocol::validate_destination(&GitHubDestination {
        repository: "acme/app-1.0".into(),
        number: 7,
    }));

    let zoho = ZohoProtocol::for_test();
    let auth = OutboundAuth {
        token: SecretString::new("t".into()),
        cloud_id: None,
        org_id: None,
        api_base: None,
    };
    let dest: ZohoDestination = serde_json::from_str(r#"{"ticket_id":"42"}"#)?;
    #[expect(
        clippy::disallowed_methods,
        reason = "unit test inspects a built request without sending"
    )]
    let client = reqwest::Client::new();
    assert!(
        zoho.build_check_page(&client, &dest, &auth, &0)
            .err()
            .is_none()
    );
    assert!(matches!(
        zoho.scan_check_page(Some(&json!({"data":[{"content":"other"}]})), &turn, &0),
        PageScan::Absent
    ));
    let make_auth =
        |api_base: Option<&str>, org_id: Option<&str>, cloud_id: Option<&str>| OutboundAuth {
            token: SecretString::new("t".into()),
            api_base: api_base.map(str::to_owned),
            org_id: org_id.map(str::to_owned),
            cloud_id: cloud_id.map(str::to_owned),
        };
    let evil_auth = make_auth(Some("https://evil.example"), None, None);
    assert_eq!(
        zoho.build_check_page(&client, &dest, &evil_auth, &0).err(),
        Some("zoho_api_base_untrusted")
    );
    let trusted_auth = make_auth(Some("https://desk.zoho.com/"), Some("bad org"), None);
    assert_eq!(
        zoho.build_check_page(&client, &dest, &trusted_auth, &0)
            .err(),
        Some("zoho_org_id_invalid")
    );
    let jdest: JiraDestination =
        serde_json::from_value(json!({"issue_key": "ENG-1", "cloud_id": "cid-a"}))?;
    let mismatch = make_auth(None, None, Some("cid-b"));
    assert_eq!(
        jira.build_check_page(&client, &jdest, &mismatch, &0).err(),
        Some("jira_cloud_id_mismatch")
    );
    assert!(
        jira.build_check_page(&client, &jdest, &auth, &0)
            .err()
            .is_none()
    );
    let no_cid: JiraDestination = serde_json::from_value(json!({"issue_key": "ENG-1"}))?;
    assert_eq!(
        jira.build_check_page(&client, &no_cid, &auth, &0).err(),
        Some("jira_cloud_id_missing")
    );
    let bad_cid: JiraDestination =
        serde_json::from_value(json!({"issue_key": "ENG-1", "cloud_id": "../bad"}))?;
    assert_eq!(
        jira.build_check_page(&client, &bad_cid, &auth, &0).err(),
        Some("jira_cloud_id_invalid")
    );
    Ok(())
}
