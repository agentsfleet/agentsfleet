//! The two shapes a schema derive over THIS crate's types could have failed on.
//!
//! # Why a spike, and why it is over real types
//!
//! The external review that settled the derive left exactly one papercut open:
//! a standalone top-level `Cow<'a, str>` as a reusable component is suspect,
//! because the impl is `impl<'a, T: ToSchema + Clone> ToSchema for Cow<'a, T>`
//! with `T: Sized` implied. As a FIELD it is documented to work. Borrowed wire
//! types were never the problem — utoipa 5 removed the trait's lifetime
//! parameter, and its own documentation derives on a `Cow`-carrying struct.
//!
//! What IS a real difference is `RawValue`. It has no `ToSchema` impl and can
//! have none: it is an unparsed slice whose serialized form is an arbitrary
//! JSON value. That is precisely what `value_type` is for, and this file is
//! what proves the override produces the shape the contract publishes.
//!
//! The types below are the crate's own, not fixtures. A spike type invented to
//! be spiked would be dead code the moment it passed (RULE NDC), and it would
//! prove a shape nothing serves (RULE TVR).
#![cfg(feature = "openapi")]
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_wire::{policy, runner};
use afd_api_wire::ingress::IdentityAnswer;
use utoipa::{PartialSchema, ToSchema};

/// The schema `T` emits, as JSON a test can read field by field.
fn schema_of<T: PartialSchema>() -> serde_json::Value {
    serde_json::to_value(T::schema()).expect("a derived schema serializes")
}

/// The two `NetworkPolicy` types publish under two names.
///
/// utoipa keys components by name alone, so two types spelled alike collapse
/// into one entry and whichever registered second wins. The run's egress
/// rules were published as the runner's three-word posture that way, and the
/// reference-resolves gate could not see it: the name resolved.
#[test]
fn the_two_network_policies_publish_under_two_names() {
    let rules = policy::NetworkPolicy::name();
    let posture = runner::NetworkPolicy::name();

    assert_ne!(rules, posture, "two shapes under one component name");
    assert_eq!(
        schema_of::<policy::NetworkPolicy>()["type"],
        "object",
        "the egress rules are an object"
    );
    assert_eq!(
        schema_of::<runner::NetworkPolicy>()["type"],
        "string",
        "the posture is an enum"
    );
}

/// A `oneOf` over two documents is exact only while their required keys are
/// disjoint.
///
/// The derive publishes the untagged answers as `oneOf`, which a strict client
/// reads as "exactly one branch matches". That holds while each branch has a
/// required key the other lacks; a field made optional later would make an
/// `Ignored` answer match both branches, and nothing but this would notice.
#[test]
fn the_derived_one_of_answers_have_disjoint_required_keys() {
    /// The component a branch names, resolved to the keys it requires.
    fn required_keys(branch: &serde_json::Value) -> Vec<String> {
        let component = branch["$ref"]
            .as_str()
            .and_then(|target| target.rsplit('/').next())
            .expect("a branch is a reference to a component");
        let schema = match component {
            "Ignored" => schema_of::<afd_api_wire::ingress::Ignored<'_>>(),
            "AccountOpened" => schema_of::<afd_api_wire::ingress::AccountOpened<'_>>(),
            _unknown => serde_json::Value::Null,
        };
        schema["required"].as_array().map_or_default(|keys| {
            keys.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
    }

    let schema = schema_of::<IdentityAnswer<'_>>();
    let branches = schema["oneOf"]
        .as_array()
        .expect("an untagged answer publishes a oneOf");
    let resolved: Vec<Vec<String>> = branches.iter().map(required_keys).collect();

    assert_eq!(
        resolved.len(),
        2,
        "IdentityAnswer has two branches: {schema}"
    );
    assert!(
        resolved.iter().all(|keys| !keys.is_empty()),
        "IdentityAnswer: every branch requires at least one key, and this test \
         knows every branch: {resolved:?}"
    );
    let shared: Vec<&String> = resolved[0]
        .iter()
        .filter(|key| resolved[1].contains(key))
        .collect();
    assert!(
        shared.is_empty(),
        "IdentityAnswer: a key required by both branches makes the oneOf ambiguous: {shared:?}"
    );
}
