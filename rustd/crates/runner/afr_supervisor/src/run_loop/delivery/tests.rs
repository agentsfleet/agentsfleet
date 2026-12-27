use super::{produces, select_producer};
use crate::test_support::with_calls;

#[test]
fn artifact_selection_requires_the_producer_and_run() -> Result<(), &'static str> {
    let mut record = with_calls(1).records.pop().ok_or("missing record")?;
    record.tool = "run_command".into();
    record.arguments.insert(
        "command_line".into(),
        "zip outputs/run-a/results.zip report.csv".into(),
    );
    assert!(produces(&record, "outputs/run-a/results.zip", "run-a", ""));
    assert!(!produces(&record, "outputs/run-a/results.zip", "run-b", ""));
    assert!(!produces(&record, "outputs/run-a/another.zip", "run-a", ""));
    assert!(!produces(&record, "report.csv", "run-a", ""));
    record.tool = "screenshot".into();
    assert!(!produces(
        &record,
        "screenshot.png",
        "run-a",
        "Inspect the page"
    ));
    assert!(produces(
        &record,
        "screenshot.png",
        "run-a",
        "Send a screenshot"
    ));
    record.tool = "file_read".into();
    record.arguments.insert("path".into(), "report.csv".into());
    assert!(!produces(&record, "report.csv", "run-a", ""));
    Ok(())
}

#[test]
fn screenshot_producer_prefers_live_capture_over_later_file_write() -> Result<(), &'static str> {
    let mut records = with_calls(3).records;
    let mut cmd_record = records.pop().ok_or("missing command record")?;
    let mut write_record = records.pop().ok_or("missing write record")?;
    let mut shot_record = records.pop().ok_or("missing screenshot record")?;
    shot_record.tool = "screenshot".into();
    shot_record.call_number = 1;
    write_record.tool = "file_write".into();
    write_record.call_number = 2;
    cmd_record.tool = "run_command".into();
    cmd_record.call_number = 1;

    let picked = select_producer("screenshot.png", Some(&write_record), Some(&shot_record))
        .ok_or("expected producer")?;
    assert_eq!(picked.tool, "screenshot");
    assert_eq!(picked.call_number, 1);

    let non_screenshot_other =
        select_producer("screenshot.png", Some(&write_record), Some(&cmd_record))
            .ok_or("expected write producer over non-screenshot other")?;
    assert_eq!(non_screenshot_other.tool, "file_write");
    assert_eq!(non_screenshot_other.call_number, 2);

    let without_screenshot_call = select_producer("screenshot.png", Some(&write_record), None)
        .ok_or("expected write producer")?;
    assert_eq!(without_screenshot_call.tool, "file_write");

    let other_path = select_producer(
        "outputs/run-a/report.zip",
        Some(&write_record),
        Some(&shot_record),
    )
    .ok_or("expected latest producer")?;
    assert_eq!(other_path.tool, "file_write");
    assert!(select_producer("screenshot.png", None, None).is_none());
    Ok(())
}
