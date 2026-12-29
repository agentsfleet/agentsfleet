//! The environment's own types: endings, spawns and errors.

use super::*;

#[test]
fn an_ending_names_its_kind_and_the_exit_status_a_shell_reports() {
    let endings = [
        Ending::Exited(3),
        Ending::Signaled(15),
        Ending::Signaled(i32::MAX),
        Ending::TimedOut,
        Ending::OutOfMemory,
        Ending::Interrupted,
    ];

    let read: Vec<(&str, Option<i32>)> = endings
        .iter()
        .map(|ending| (ending.kind(), ending.exit_code()))
        .collect();

    assert_eq!(
        read,
        [
            ("exited", Some(3)),
            ("signaled", Some(143)),
            ("signaled", Some(i32::MAX)),
            ("timed_out", None),
            ("out_of_memory", Some(137)),
            ("interrupted", None),
        ]
    );
}
