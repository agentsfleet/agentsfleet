//! A paused request must finish admission before Chromium can send it.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a failed fixture step should fail the test"
)]

use std::net::{IpAddr, Ipv4Addr};

use af_core::test_util::trace::Capture;
use af_egress::testing::FakeResolver;
use af_wire::policy::{
    HttpJsonFieldRule, HttpMethod, HttpOriginPolicy, HttpPathMatch, HttpRequestRule,
};
use afr_tools::sandbox::ScriptedGuest;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::{
    Action, FIRST, FRAME, Fixture, Step, TAB, Value, code, frame_tree, json, open_page, reference,
    snapshot,
};

const HOST: &str = "example.org";
const PAGE: &str = "https://example.org/page";
const FORM: &str = "https://example.org/form";
const PUBLIC: IpAddr = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));

fn paused(id: &str, url: &str, method: &str, resource: &str) -> Value {
    json!({
        "method": "Fetch.requestPaused", "sessionId": TAB,
        "params": {
            "requestId": id, "frameId": FRAME, "resourceType": resource,
            "request": {"url": url, "method": method, "headers": {},
                        "initialPriority": "High", "referrerPolicy": "no-referrer"}
        }
    })
}

fn navigate(url: &str, requests: Vec<Value>) -> Step {
    Step::reply("Page.navigate", json!({"frameId": FRAME}))
        .on_session(TAB)
        .with_params(json!({"url": url}))
        .before_reply(requests)
}

fn continued(id: &str) -> Step {
    Step::reply("Fetch.continueRequest", json!({}))
        .on_session(TAB)
        .with_params(json!({"requestId": id}))
}

fn blocked(id: &str) -> Step {
    Step::reply("Fetch.failRequest", json!({}))
        .on_session(TAB)
        .with_params(json!({"requestId": id, "errorReason": "BlockedByClient"}))
}

#[tokio::test]
async fn approved_requests_use_the_pinned_hosts_map_and_refused_assets_stay_blocked() {
    let mut fixture = Fixture::new();
    fixture.resolver = FakeResolver::answering(&[(HOST, &[PUBLIC, PUBLIC])]);
    let steps = [
        navigate(
            PAGE,
            vec![
                paused("document", PAGE, "GET", "Document"),
                paused("same-host", "https://example.org/icon", "GET", "Image"),
                paused("blocked-image", "http://127.0.0.1/icon", "GET", "Image"),
            ],
        ),
        continued("document"),
        continued("same-host"),
        blocked("blocked-image"),
    ]
    .into_iter()
    .chain(snapshot(PAGE, "Approved page"));
    let (mut session, server) = fixture.start(steps).await;
    let opened = session.open(&fixture.guest, PAGE).await.unwrap();
    assert_eq!(opened.source.url, PAGE);
    assert_eq!(opened.source.title.as_deref(), Some("Approved page"));
    assert_eq!(
        fixture.guest.host_writes.lock().as_slice(),
        ["127.0.0.1 localhost\n::1 localhost\n93.184.216.34 example.org\n",]
    );
    assert_eq!(fixture.mint.asked(), 0);
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn a_paused_form_post_is_allowed_only_after_its_complete_body_matches_policy() {
    for allowed in [true, false] {
        let mut fixture = Fixture::new();
        fixture.resolver = FakeResolver::answering(&[(HOST, &[PUBLIC])]);
        fixture.policy.http_origin_policies = vec![HttpOriginPolicy {
            host: HOST.into(),
            credential_names: Vec::new(),
            requests: vec![HttpRequestRule {
                method: HttpMethod::Post,
                path: "/form".into(),
                path_match: HttpPathMatch::Exact,
                json_fields: vec![HttpJsonFieldRule {
                    name: "allowed".into(),
                    string_value: None,
                    boolean_value: Some(true),
                }],
                permitted_fields: Some(Vec::new()),
            }],
        }];
        let mut request = paused("form", FORM, "POST", "Document");
        request["params"]["request"]["hasPostData"] = json!(true);
        request["params"]["request"]["postDataEntries"] = json!([
            {"bytes": STANDARD.encode(b"{\"allowed\":" )},
            {"bytes": STANDARD.encode(format!("{allowed}}}"))}
        ]);
        let mut steps = vec![navigate(FIRST, vec![request])];
        if allowed {
            steps.push(continued("form"));
            steps.extend(snapshot(FORM, "Result"));
        } else {
            steps.push(blocked("form"));
        }
        let (mut session, server) = fixture.start(steps).await;
        let result = session.open(&fixture.guest, FIRST).await;
        if allowed {
            assert_eq!(result.unwrap().source.url, FORM);
            assert_eq!(fixture.guest.host_writes.lock().len(), 1);
        } else {
            let refused = result.unwrap_err();
            assert_eq!(refused.code.as_str(), "request_policy_not_allowed");
            assert!(fixture.guest.host_writes.lock().is_empty());
        }
        drop(session);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_main_document_with_unreadable_post_data_reports_the_policy_refusal() {
    let capture = Capture::install();
    for body in [
        None,
        Some(json!([{}])),
        Some(json!([{"bytes":"?"}])),
        Some(json!([{"bytes":"/w=="}])),
    ] {
        let fixture = Fixture::new();
        let mut request = paused("document", FORM, "POST", "Document");
        request["params"]["request"]["hasPostData"] = json!(true);
        if let Some(body) = body {
            request["params"]["request"]["postDataEntries"] = body;
        }
        let (mut session, server) = fixture
            .start([navigate(FIRST, vec![request]), blocked("document")])
            .await;
        let refusal = session.open(&fixture.guest, FIRST).await.unwrap_err();
        assert_eq!(refusal.code.as_str(), "request_policy_not_allowed");
        assert_eq!(
            refusal.detail,
            "The browser could not read the full request body for the policy check."
        );
        assert!(fixture.guest.host_writes.lock().is_empty());
        drop(session);
        server.await.unwrap();
    }
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("valid_up_to") == Some("0"))
    );
}

#[tokio::test]
async fn an_unwritable_hosts_map_stops_navigation_before_the_browser_sends_it() {
    let capture = Capture::install();
    let mut fixture = Fixture::new();
    fixture.resolver = FakeResolver::answering(&[(HOST, &[PUBLIC])]);
    let (mut session, server) = fixture.start([]).await;
    let refusal = session
        .open(&ScriptedGuest::default(), PAGE)
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(
        refusal.detail,
        "The browser could not set the destination address."
    );
    assert!(fixture.guest.host_writes.lock().is_empty());
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("code").is_some())
    );
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn a_paused_request_without_page_ownership_or_details_is_never_resumed() {
    let mut no_session = paused("document", PAGE, "GET", "Document");
    no_session.as_object_mut().unwrap().remove("sessionId");
    let mut bad_request = paused("document", PAGE, "GET", "Document");
    bad_request["params"]["request"] = json!({});
    for (event, detail) in [
        (no_session, "The browser lost the request's page."),
        (bad_request, "The browser gave an unreadable reply."),
    ] {
        let fixture = Fixture::new();
        let (mut session, server) = fixture.start([navigate(FIRST, vec![event])]).await;
        let refusal = session.open(&fixture.guest, FIRST).await.unwrap_err();
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(refusal.detail, detail);
        drop(session);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_blocked_link_navigation_returns_the_request_refusal() {
    let fixture = Fixture::new();
    let request = paused("navigation", "http://127.0.0.1/private", "GET", "Document");
    let steps = open_page(FIRST, "Page").chain([
        frame_tree(FIRST),
        Step::reply(
            "DOM.resolveNode",
            json!({"object":{"type":"object","objectId":"link"}}),
        ),
        Step::reply(
            "Runtime.callFunctionOn",
            json!({"result":{"type":"boolean","value":true}}),
        )
        .with_events(vec![request]),
        blocked("navigation"),
    ]);
    let (mut session, server) = fixture.start(steps).await;
    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    let refusal = session
        .act(
            &fixture.guest,
            Action::Click {
                target: reference(&opened, "link Next"),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::BLOCKED_ADDRESS);
    session.settled(&fixture.guest).await.unwrap();
    drop(session);
    server.await.unwrap();
}
