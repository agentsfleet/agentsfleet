//! `[memory.hybrid]` reaches the runtime, and each unsafe value names its key.

use std::time::Duration;

use af_core::env::MapEnv;

use super::{Checked, configured, written};
use crate::config::settings::HybridMemorySettings;

fn hybrid(text: &str) -> Result<HybridMemorySettings, Box<dyn std::error::Error>> {
    let (file, environment) = (written(text)?, MapEnv::default());
    Ok(configured(&file, &environment)?
        .runtime
        .operations
        .hybrid_memory
        .clone())
}

/// A lookup ends inside the runner's 20 s call, and nobody waits on an
/// extraction.
#[test]
fn an_unset_file_gives_a_lookup_twelve_seconds_and_an_extraction_two_minutes() -> Checked {
    let settings = hybrid("")?;
    assert_eq!(settings.recall_timeout(), Duration::from_secs(12));
    assert_eq!(settings.ingest_timeout(), Duration::from_mins(2));
    Ok(())
}

/// The provider decides which models and addresses exist, however long.
#[test]
fn a_provider_address_and_model_names_of_any_length_reach_the_runtime() -> Checked {
    let (address, model) = (
        format!("https://proxy.example/{}", "a".repeat(600)),
        "m".repeat(200),
    );
    let settings = hybrid(&format!(
        "[memory.hybrid]\nopenai_base_url=\"{address}\"\nllm_model=\"{model}\"\n\
         embed_model=\"{model}\"\nrecall_timeout_ms=15000"
    ))?;
    assert_eq!(settings.openai_base_url, address);
    assert_eq!(
        (&settings.llm_model, &settings.embed_model),
        (&model, &model)
    );
    assert_eq!(settings.recall_timeout(), Duration::from_secs(15));
    Ok(())
}

#[test]
fn an_unusable_memory_value_refuses_startup_and_names_its_key() -> Checked {
    for (line, key) in [
        ("llm_model=\"\"", "llm_model"),
        ("embed_model=\"\"", "embed_model"),
        ("openai_base_url=\"proxy.example\"", "openai_base_url"),
        ("recall_timeout_ms=99", "recall_timeout_ms"),
        // The runner would give up its call before the lookup ended.
        ("recall_timeout_ms=15001", "recall_timeout_ms"),
        ("ingest_timeout_ms=499", "ingest_timeout_ms"),
    ] {
        let refused = hybrid(&format!("[memory.hybrid]\n{line}"))
            .err()
            .ok_or(line)?;
        assert!(refused.to_string().contains(key), "{line}: {refused}");
    }
    Ok(())
}
