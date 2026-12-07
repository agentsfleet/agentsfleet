//! Unit tests for `model_ref` parsing into typed `tenant_model_id`.

use afd_credential::provider::PLATFORM_MODEL_REF;

use super::parse_ref;
use crate::error::ErrorKind;

#[test]
fn parse_ref_accepts_platform_default_and_refuses_non_uuid_strings() {
    assert!(matches!(parse_ref(PLATFORM_MODEL_REF), Ok(None)));
    let err = parse_ref("not-a-uuid").err();
    assert!(matches!(
        err.as_ref().map(crate::error::Error::kind),
        Some(ErrorKind::Model)
    ));
}
