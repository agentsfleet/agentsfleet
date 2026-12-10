//! Task deployment policy rejects unsafe values before opening services.

use std::io::Write as _;

use af_core::env::MapEnv;

use super::{ConfigBuilder, FILE_KNOB};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn durable_task_admission_settings_refuse_zero() -> TestResult {
    let environment = MapEnv::default();
    for (setting, field) in [
        ("max_objective_bytes = 0", "max_objective_bytes"),
        ("max_title_bytes = 0", "max_title_bytes"),
        ("max_question_text_bytes = 0", "max_question_text_bytes"),
        (
            "max_authored_question_bytes = 0",
            "max_authored_question_bytes",
        ),
    ] {
        let mut file = tempfile::NamedTempFile::new()?;
        writeln!(file, "[fleet.durable_tasks]\n{setting}")?;
        let result = ConfigBuilder::new(&environment)
            .file(Some(file.path()))
            .build();
        let failure = result
            .err()
            .ok_or("unsafe task policy must refuse startup")?;
        assert_eq!(failure.knobs(), [FILE_KNOB]);
        assert!(failure.to_string().contains(field), "{failure}");
    }
    Ok(())
}

#[test]
fn durable_task_cap_table_is_refused_because_tasks_carry_no_caps() -> TestResult {
    let environment = MapEnv::default();
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(file, "[fleet.durable_tasks.defaults]\nmax_runs = 12")?;
    let result = ConfigBuilder::new(&environment)
        .file(Some(file.path()))
        .build();
    let failure = result
        .err()
        .ok_or("a removed task cap table must refuse startup")?;
    assert_eq!(failure.knobs(), [FILE_KNOB]);
    assert!(failure.to_string().contains("defaults"), "{failure}");
    Ok(())
}
