//! Local stores and forgets survive without restoring permissions.

use af_wire::memory::{MemoryDelta, MemoryRecallResponse, Visibility};

use crate::{Loaded, MemoryRecovery, Recall, Seed};

type TestResult = crate::Result<(), Box<dyn std::error::Error>>;

fn entry(key: &str, content: &str) -> MemoryDelta<'static> {
    MemoryDelta {
        key: key.to_owned().into(),
        content: content.to_owned().into(),
        category: "core".into(),
        visibility: Visibility::Fleet,
    }
}

#[derive(Debug)]
struct Remote;

#[async_trait::async_trait]
impl Recall for Remote {
    async fn recall(
        &self,
        _query: &str,
        _limit: usize,
    ) -> crate::Result<MemoryRecallResponse<'static>> {
        Ok(MemoryRecallResponse {
            memory: vec![entry("forgotten", "old remote copy")],
            shared: vec![],
        })
    }
}

#[tokio::test]
async fn recovery_preserves_local_memory_changes() -> TestResult {
    let window = [
        entry("forgotten", "old copy"),
        entry("updated", "old value"),
    ];
    let mut original = Loaded::new(Seed::window(&window));
    original.forget("forgotten");
    original.store(entry("updated", "new private value"))?;
    original.store(entry("added", "new entry"))?;
    let encoded = serde_json::to_vec(&original.snapshot()?)?;
    let saved: MemoryRecovery = serde_json::from_slice(&encoded)?;
    let scrub = af_secrets::Scrub::of([("current-secret".to_owned(), "private")])?;
    let recovered = Loaded::recover(
        Seed {
            recall: Some(&Remote),
            ..Seed::window(&window)
        },
        saved,
        &scrub,
    )?;
    let listed = recovered.list(None);
    let keys: Vec<_> = listed.iter().map(|found| found.key.as_ref()).collect();
    assert_eq!(keys, ["added", "updated"]);
    assert!(
        listed
            .iter()
            .any(|found| found.content.contains("«secret:current-secret»"))
    );
    assert_eq!(recovered.pending().len(), 2);
    let recalled = recovered.recall("copy", 50).await?;
    assert_eq!(recalled.found, [], "the forgotten key stays forgotten");
    assert!(recalled.is_complete, "the replacement asks agentsfleetd");
    Ok(())
}

#[test]
fn recovery_refuses_a_revoked_shared_publish_grant() -> TestResult {
    let mut original = Loaded::new(Seed {
        publish: true,
        ..Seed::default()
    });
    let mut shared = entry("release_note", "confirmed outcome");
    shared.visibility = Visibility::Workspace;
    original.store(shared)?;
    let scrub = af_secrets::Scrub::of([])?;
    let refused = Loaded::recover(Seed::default(), original.snapshot()?, &scrub);
    assert!(refused.is_err_and(|failure| failure.is_not_granted()));
    Ok(())
}

#[test]
fn inconsistent_keys_cannot_restore() -> TestResult {
    let scrub = af_secrets::Scrub::of([])?;
    for invalid in [
        MemoryRecovery::new(vec![entry("missing_custody", "value")], vec![]),
        MemoryRecovery::new(vec![], vec!["z".to_owned(), "a".to_owned()]),
        MemoryRecovery::new(
            vec![entry("same", "one"), entry("same", "two")],
            vec!["same".to_owned()],
        ),
    ] {
        assert!(
            Loaded::recover(Seed::default(), invalid, &scrub)
                .is_err_and(|failure| failure.code() == af_core::error_code::INVALID_REQUEST)
        );
    }
    Ok(())
}

#[test]
fn an_overlay_larger_than_one_push_is_refused_by_its_bound() -> TestResult {
    use garde::Validate as _;
    let content = "a".repeat(af_validate::TEXT_MAX_CHARS);
    let one = crate::loaded::push_bytes(&entry("k00", &content));
    let past = crate::loaded::PUSH_BUDGET_BYTES / one + 1;
    let pending = (0..past)
        .map(|index| entry(&format!("k{index:02}"), &content))
        .collect();
    let Err(report) = MemoryRecovery::new(pending, vec![]).validate() else {
        return Err("one entry past the push frame still fit".into());
    };
    assert!(
        report
            .iter()
            .any(|(_, error)| error.message() == "the memory overlay exceeds one push"),
        "{report}"
    );
    Ok(())
}

#[test]
fn the_debug_view_counts_the_overlay_without_printing_it() {
    let recovery = MemoryRecovery::new(
        vec![entry("private-key", "private content")],
        vec!["hidden".to_owned()],
    );
    assert_eq!(
        format!("{recovery:?}"),
        "MemoryRecovery { pending_count: 1, hidden_count: 1 }"
    );
}

/// Two hidden keys the current scrub masks to one key are one key twice, and
/// recovery refuses them rather than keep either.
#[test]
fn hidden_keys_that_scrub_to_one_key_cannot_restore() -> TestResult {
    let scrub = af_secrets::Scrub::of([
        ("rotated".to_owned(), "first-value"),
        ("rotated".to_owned(), "second-value"),
    ])?;
    let saved = MemoryRecovery::new(
        vec![],
        vec![
            "token_first-value".to_owned(),
            "token_second-value".to_owned(),
        ],
    );
    let refused = Loaded::recover(Seed::default(), saved, &scrub);
    assert!(refused.is_err_and(|failure| failure.code() == af_core::error_code::INVALID_REQUEST));
    Ok(())
}
