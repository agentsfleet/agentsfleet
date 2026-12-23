//! What the builder builds, refuses and offers from a config.

use super::*;

#[derive(Debug)]
struct NotifyFixture;

impl guffbolt::tools::Notifier for NotifyFixture {
    fn notify<'a>(
        &'a self,
        call: &'a guffbolt::CallRef,
        note: guffbolt::tools::notify::Notification<'a>,
    ) -> guffbolt::tools::notify::NotifyFuture<'a> {
        Box::pin(std::future::ready(Ok(format!(
            "{} at {}",
            note.message, call.call_id
        ))))
    }
}

#[tokio::test]
async fn builder_routes_a_notification_and_its_call_id_to_the_given_notifier() {
    let notifier = NotifyFixture;
    let config = ToolsConfig::new(["notify"]).expect("a tool name");
    let tools = Tools::builder()
        .with_notifier(&notifier)
        .build(&config)
        .expect("notifier provided");
    let call_ref = guffbolt::CallRef {
        step: 1,
        index: 1,
        call_id: "notify-test".to_owned(),
    };
    let context = Context {
        call_ref: &call_ref,
        run_id: "run-1",
        wake: None,
    };

    let output = tools
        .dispatch("notify", &json!({"message": "ready"}), context)
        .await;

    assert_eq!(output.text, "ready at notify-test");
    assert_eq!(output.error_code, None);
}

/// Every built-in named whose backend the builder was not given stops the
/// build, naming the tool and the backend.
#[test]
fn a_missing_backend_refuses_at_build() {
    let cases = [
        ("git", Backend::Env),
        ("file_read", Backend::Env),
        ("run_command", Backend::Env),
        ("http_request", Backend::Outbound),
        ("web_fetch", Backend::Outbound),
        ("web_search", Backend::Search),
        ("memory_store", Backend::Memory),
        ("schedule", Backend::Scheduler),
        ("message", Backend::Channel),
        ("notify", Backend::Notifier),
        ("spawn_agent", Backend::Agents),
        ("invoke_subagent", Backend::Subagents),
    ];

    let refused: Vec<(String, Option<Backend>)> = cases
        .iter()
        .map(|(name, backend)| {
            let config = ToolsConfig::new([*name]).expect("a name");
            let missing = Tools::builder()
                .build(&config)
                .expect_err("no backend was given");
            assert_eq!(
                missing.to_string(),
                format!("{name} needs a {backend} backend, and the builder was given none")
            );
            (missing.tool().to_owned(), missing.backend())
        })
        .collect();

    let expected: Vec<(String, Option<Backend>)> = cases
        .iter()
        .map(|(name, backend)| ((*name).to_owned(), Some(*backend)))
        .collect();
    assert_eq!(refused, expected);
}

#[test]
fn a_missing_backend_names_the_tool_and_backend_in_words() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let env = LocalEnv::new(directory.path()).expect("the directory exists");

    for tool in ["run_command", "manage_process"] {
        let config = ToolsConfig::new(["git", tool]).expect("two names");
        let missing = Tools::builder()
            .with_env(&env)
            .build(&config)
            .expect_err("no sessions");

        assert_eq!(
            (missing.tool(), missing.backend()),
            (tool, Some(Backend::Sessions))
        );
        assert_eq!(
            missing.to_string(),
            format!("{tool} needs a sessions backend, and the builder was given none")
        );
    }
    let sessions = Sessions::default();
    let built = Tools::builder()
        .with_env(&env)
        .with_sessions(&sessions)
        .build(&ToolsConfig::new(["run_command", "manage_process"]).expect("two names"))
        .expect("env and sessions are given");
    assert_eq!(
        built.names().collect::<Vec<_>>(),
        ["run_command", "manage_process"]
    );
    assert_eq!(Backend::Sessions.to_string(), "sessions");
    assert_eq!(Backend::Subagents.to_string(), "subagents");
    let config = ToolsConfig::new(["web_search"]).expect("a tool name");
    let missing = Tools::builder()
        .build(&config)
        .expect_err("no search backend");
    assert_eq!(
        missing.to_string(),
        "web_search needs a search backend, and the builder was given none"
    );
}

/// A family pattern passes over tools whose backend is missing instead of
/// refusing, so it offers only what the builder can build.
#[test]
fn a_pattern_offers_only_what_the_builder_can_build() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("an empty directory opens");
    let channel = LocalChannel::new(|_line| {});
    let sessions = Sessions::default();

    let none = Tools::builder()
        .build(&ToolsConfig::new(["memory_*", "schedule*"]).expect("two patterns"))
        .expect("a pattern never refuses");
    let given = Tools::builder()
        .with_scheduler(&scheduler)
        .with_channel(&channel)
        .with_sessions(&sessions)
        .build(&ToolsConfig::new(["schedule*", "message", "manage_*"]).expect("three entries"))
        .expect("built");

    assert_eq!(none.names().count(), 0);
    assert_eq!(
        given.names().collect::<Vec<_>>(),
        ["schedule", "message"],
        "manage_process needs an env too, so the pattern passes over it"
    );
}

/// A tool added with `with_tool` is offered ahead of a built-in of the same
/// name, and a call reaches it.
#[tokio::test]
async fn an_added_tool_is_offered_ahead_of_a_built_in_of_its_name() {
    let memory = LocalMemory::default();
    let tools = Tools::builder()
        .with_memory(&memory)
        .with_tool(echo("memory_store"))
        .build(&ToolsConfig::new(["memory_store", "memory_list"]).expect("two names"))
        .expect("built");
    let call_ref = guffbolt::CallRef {
        step: 4,
        index: 2,
        call_id: "c".to_owned(),
    };
    let context = Context {
        call_ref: &call_ref,
        run_id: "run-1",
        wake: None,
    };

    let output = tools.dispatch("memory_store", &json!({}), context).await;

    assert_eq!(
        tools.names().collect::<Vec<_>>(),
        ["memory_store", "memory_list"]
    );
    assert_eq!(output.text, "memory_store {} at step 4 call 2");
    assert_eq!(memory.entries(), Vec::new(), "the built-in never ran");
}

#[test]
fn a_config_entry_that_is_no_name_or_pattern_is_refused() {
    let refused: Vec<String> = ["", "memory_**", "*_*"]
        .iter()
        .map(|entry| {
            ToolsConfig::new(["git", entry])
                .expect_err("not an entry")
                .entry()
                .to_owned()
        })
        .collect();

    assert_eq!(refused, ["", "memory_**", "*_*"]);
    assert_eq!(
        ToolsConfig::new(["a**"])
            .expect_err("two stars")
            .to_string(),
        r#""a**" is neither a tool name nor a pattern with one `*`"#
    );
}

#[test]
fn built_in_names_each_tool_the_builder_builds_and_what_it_needs() {
    let git = built_in("git").expect("git is built in");
    let run_cmd = built_in("run_command").expect("run_command is built in");
    let clock = built_in("current_time").expect("current_time is built in");

    assert_eq!((git.name, git.needs), ("git", &[Backend::Env][..]));
    assert_eq!(run_cmd.needs, [Backend::Env, Backend::Sessions]);
    assert!(clock.needs.is_empty(), "{clock:?}");
    assert_eq!(built_in("teleport"), None);
    assert_eq!(built_in(""), None);
}
