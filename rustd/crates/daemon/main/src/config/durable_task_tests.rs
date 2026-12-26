//! Retired `[fleet.durable_tasks]` sections refuse startup rather than being silently ignored.

use std::io::Write as _;

use af_core::env::MapEnv;

use super::{ConfigBuilder, FILE_KNOB};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn retired_fleet_durable_tasks_sections_refuse_startup() -> TestResult {
    let environment = MapEnv::default();
    for section in [
        "[fleet.durable_tasks]\nmax_objective_bytes = 16384",
        "[fleet.durable_tasks]\nmax_title_bytes = 160",
        "[fleet.durable_tasks.defaults]\nmax_runs = 12",
    ] {
        let mut file = tempfile::NamedTempFile::new()?;
        writeln!(file, "{section}")?;
        let result = ConfigBuilder::new(&environment)
            .file(Some(file.path()))
            .build();
        let failure = result
            .err()
            .ok_or("retired fleet.durable_tasks section must refuse startup")?;
        assert_eq!(failure.knobs(), [FILE_KNOB]);
        assert!(failure.to_string().contains("durable_tasks"), "{failure}");
    }
    Ok(())
}
