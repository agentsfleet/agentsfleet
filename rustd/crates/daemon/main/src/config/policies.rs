//! Resolve component-owned public policies before any service is opened.

use super::{invalid, settings::ConfigToml};
use crate::preflight::runtime::OperationalSettings;

pub(super) fn read(
    settings: &garde::Valid<ConfigToml>,
) -> Result<OperationalSettings, crate::preflight::Refusal> {
    Ok(OperationalSettings {
        outbound_retries: afd_outbound::retry::RetryPolicy::new(
            &garde::Unvalidated::new(settings.outbound.retries)
                .validate()
                .map_err(|report| invalid(format!("outbound.retries: {report}")))?,
        ),
        telemetry: garde::Unvalidated::new(settings.telemetry.pipeline_settings())
            .validate()
            .map_err(|report| invalid(format!("telemetry: {report}")))?,
        tuning: super::tuning::Tuning::from(&**settings),
        hybrid_memory: settings.memory.hybrid.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::ConfigBuilder;
    use af_core::env::MapEnv;
    use std::io::Write as _;

    /// Out-of-range retry and export settings refuse startup, naming their section.
    #[test]
    fn out_of_range_retry_and_export_settings_refuse_startup_by_section()
    -> Result<(), Box<dyn std::error::Error>> {
        for (contents, section) in [
            ("[outbound.retries]\nmax_attempts = 0", "outbound.retries"),
            (
                "[telemetry]\nmetrics_export_interval_seconds = 0",
                "telemetry",
            ),
            (
                "[telemetry]\ntrace_queue_capacity = 8\ntrace_batch_size = 9",
                "telemetry",
            ),
        ] {
            let mut file = tempfile::NamedTempFile::new()?;
            write!(file, "{contents}")?;
            let environment = MapEnv::default();
            let refusal = ConfigBuilder::new(&environment)
                .file(Some(file.path()))
                .build()
                .err()
                .ok_or("an out-of-range setting was accepted")?;
            assert_eq!(refusal.knobs(), [super::super::FILE_KNOB], "{contents}");
            assert!(
                refusal.to_string().contains(&format!("{section}: ")),
                "{contents}: {refusal}"
            );
        }
        Ok(())
    }
}
