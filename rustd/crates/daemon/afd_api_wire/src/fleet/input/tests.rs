#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_wire::policy::HttpEgress;
use garde::Validate as _;

use super::{CreateFleetRequest, PatchFleetRequest};

const OPERATION: &str = "019a0000-0000-7000-8000-000000000001";

fn create(body: &str) -> Result<CreateFleetRequest, serde_json::Error> {
    serde_json::from_str(body)
}

#[test]
fn an_explicit_null_is_refused_rather_than_read_as_absent() {
    for body in [
        format!(r#"{{"message": "m", "operation_id": "{OPERATION}", "model_ref": null}}"#),
        format!(r#"{{"message": "m", "operation_id": "{OPERATION}", "name": null}}"#),
        r#"{"http_egress": null}"#.to_owned(),
    ] {
        assert!(
            create(&body).is_err() && serde_json::from_str::<PatchFleetRequest>(&body).is_err(),
            "{body}"
        );
    }
}

#[test]
fn a_patch_reads_the_model_and_both_network_toggles() {
    let patch: PatchFleetRequest = serde_json::from_str(
        r#"{"model_ref": "platform:kimi", "http_egress": "public", "package_domains": true}"#,
    )
    .expect("a patch");

    patch.validate().expect("a patch holds its bounds");
    assert_eq!(patch.http_egress, Some(HttpEgress::Public));
    assert_eq!(patch.package_domains, Some(true));
    assert!(patch.opens_network());

    let rename: PatchFleetRequest =
        serde_json::from_str(r#"{"name": "support-triage"}"#).expect("a rename");
    assert!(!rename.opens_network());
}
