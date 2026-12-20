//! Unknown built-in names and builder limits reaching the tools built.

use super::*;

/// A name no built-in has builds nothing, even past every family the chain
/// asks, down to the agent tools'.
#[test]
fn a_name_no_built_in_has_builds_nothing() {
    let caps = crate::agents::Caps { depth: 1, open: 1 };
    let (agents, _requests) = crate::agents::Agents::new(caps);
    let given = super::super::Given {
        agents: Some(&agents),
        ..super::super::Given::default()
    };

    assert!(super::super::catalog::tool(&given, "no_such_tool").is_none());
}

/// The limits a builder is given reach the tools it builds: `file_read`
/// reads its chosen default of lines, and `sleep` waits no longer than its
/// chosen ceiling.
#[tokio::test(start_paused = true)]
async fn the_builders_limits_reach_the_tools_it_builds() {
    let root = tempfile::tempdir().expect("a scratch directory");
    std::fs::write(root.path().join("five.txt"), "1\n2\n3\n4\n5\n").expect("the fixture writes");
    let local = local_at(root.path());
    let limits = crate::tools::Limits {
        default_read_lines: 2,
        max_sleep: std::time::Duration::from_millis(5),
        ..crate::tools::Limits::DEFAULT
    };
    let tools = local
        .builder()
        .with_limits(limits)
        .build(&config(&["file_read", "sleep"]))
        .expect("the environment is given");
    let at = first_call();

    let read = tools
        .dispatch(
            "file_read",
            &json!({"path": "five.txt"}),
            local.context(&at),
        )
        .await;
    let slept = tools
        .dispatch("sleep", &json!({"duration_ms": 60_000}), local.context(&at))
        .await;

    assert!(read.text.contains("1\n2\n"), "{}", read.text);
    assert!(
        !read.text.contains("3\n"),
        "two lines, not five: {}",
        read.text
    );
    assert_eq!(slept.text, "Slept 5 ms");
}

/// What the model reads about each bounded tool states the limit the builder
/// was given, never the default it replaced.
#[test]
fn the_builders_limits_are_what_the_model_reads() {
    let root = tempfile::tempdir().expect("a scratch directory");
    let local = local_at(root.path());
    let (agents, _requests) = crate::agents::Agents::new(crate::agents::Caps { depth: 1, open: 1 });
    let limits = crate::tools::Limits {
        default_timeout: std::time::Duration::from_millis(4_321),
        min_yield: std::time::Duration::from_millis(111),
        max_yield: std::time::Duration::from_millis(7_777),
        default_read_lines: 1_234,
        max_image_dimension: 999,
        max_image_bytes: 1,
        max_sleep: std::time::Duration::from_hours(3),
        max_wait: std::time::Duration::from_millis(9_876),
    };
    let tools = local
        .builder()
        .with_agents(&agents)
        .with_limits(limits)
        .build(&config(&[
            "git",
            "run_command",
            "manage_process",
            "file_read",
            "image",
            "sleep",
            "wait_agent",
        ]))
        .expect("every backend is given");
    let told = |name: &str| -> String {
        let spec = tools
            .specs()
            .find(|spec| spec.name == name)
            .expect("the tool is offered");
        format!("{} {}", spec.description, spec.parameters)
    };

    for (tool, figure) in [
        ("git", "4321 when absent"),
        ("run_command", "5000 when absent, up to 7777"),
        ("file_read", "1234 when absent"),
        ("image", "longer than 999 pixels"),
        ("sleep", "at most 10800000 milliseconds (3 hours)"),
        ("sleep", "at most 10800000;"),
        ("wait_agent", "9876 when absent, at most 9876"),
    ] {
        let text = told(tool);
        assert!(text.contains(figure), "{tool} reads {figure:?}: {text}");
    }
    for stale in [
        "milliseconds: 10000 when absent",
        "2000 when absent",
        "2048",
        "twelve hours",
        "3600000",
    ] {
        assert!(
            tools
                .specs()
                .all(|spec| !format!("{} {}", spec.description, spec.parameters).contains(stale)),
            "no tool still reads {stale:?}"
        );
    }
}
