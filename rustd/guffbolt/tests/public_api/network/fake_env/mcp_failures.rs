//! An MCP server over stdio that fails, never answers or never starts.

use tracing::instrument::WithSubscriber as _;

use super::*;
use crate::logged::{Logged, warning};

/// A server's error answers the call that asked, as `mcp_failed`; the run
/// goes on.
#[tokio::test]
async fn a_servers_error_fails_the_call_that_asked_as_mcp_failed() {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        failing: vec![
            "tools/call",
            "resources/list",
            "resources/templates/list",
            "resources/read",
        ],
        ..Behaviour::default()
    }));
    let server = started(&env).await;
    let listed = server.tools().await.expect("the server lists its tools");
    let offered: Vec<Box<ContextTool<'_>>> = listed
        .into_iter()
        .map(|tool| Box::new(tool) as Box<ContextTool<'_>>)
        .collect();
    let tools = mcp_tools(&server, offered);

    let outputs = [
        dispatch(&tools, "mcp__docs__stats", json!({})).await,
        dispatch(&tools, "list_mcp_resources", json!({})).await,
        dispatch(&tools, "list_mcp_resource_templates", json!({})).await,
        dispatch(
            &tools,
            "read_mcp_resource",
            json!({"server": "docs", "uri": "file:///x"}),
        )
        .await,
    ];

    for (output, method) in outputs.iter().zip([
        "tools/call",
        "resources/list",
        "resources/templates/list",
        "resources/read",
    ]) {
        assert_eq!(output.error_code, Some(code::MCP_FAILED), "{}", output.text);
        assert!(
            output.text.contains(&format!("{method} broke")),
            "{}",
            output.text
        );
    }
}

/// What a listing or a read that `server` never answered reads.
fn unanswered(server: &str) -> String {
    format!(
        "[mcp_failed] The MCP server \"{server}\" did not answer within 300 seconds. Nothing was \
         changed, so you can try again."
    )
}

/// A server that never answers fails each call once the call's time is up;
/// the clock is paused, so the wait costs nothing.
#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_fails_each_call_at_its_timeout() {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        silent: vec![
            "tools/call",
            "resources/list",
            "resources/templates/list",
            "resources/read",
        ],
        ..Behaviour::default()
    }));
    let server = started(&env).await;
    let listed = server.tools().await.expect("the server lists its tools");
    let offered: Vec<Box<ContextTool<'_>>> = listed
        .into_iter()
        .map(|tool| Box::new(tool) as Box<ContextTool<'_>>)
        .collect();
    let tools = mcp_tools(&server, offered);

    let called = dispatch(&tools, "mcp__docs__stats", json!({})).await;
    let listed = dispatch(&tools, "list_mcp_resources", json!({})).await;
    let templates = dispatch(&tools, "list_mcp_resource_templates", json!({})).await;
    let read = dispatch(
        &tools,
        "read_mcp_resource",
        json!({"server": "docs", "uri": "file:///x"}),
    )
    .await;

    assert_eq!(
        called.text,
        "[mcp_failed] The MCP server \"docs\" did not answer within 300 seconds. The call may or \
         may not have run. Check before you repeat it."
    );
    for output in [listed, templates, read] {
        assert_eq!(output.text, unanswered("docs"));
    }
}

/// One server that fails a listing, and one that never answers it, leave
/// the others' answers readable: each stands as one line naming it.
#[tokio::test(start_paused = true)]
async fn a_listing_reads_each_server_that_answered_and_names_each_that_did_not() {
    let methods = vec!["resources/list", "resources/templates/list"];
    let failing = Arc::new(FakeEnv::serving(Behaviour {
        failing: methods.clone(),
        ..Behaviour::default()
    }));
    let silent = Arc::new(FakeEnv::serving(Behaviour {
        silent: methods,
        ..Behaviour::default()
    }));
    let healthy = Arc::new(FakeEnv::serving(Behaviour::default()));
    let servers = vec![
        started_as(&failing, "wiki").await,
        started_as(&healthy, "docs").await,
        started_as(&silent, "tickets").await,
    ];
    let mut tools: Tools<ContextTool<'_>> = Tools::new(Vec::new());
    tools.offer(Box::new(Typed::new(ListMcpResources::new(servers.clone()))));
    tools.offer(Box::new(Typed::new(ListMcpResourceTemplates::new(servers))));

    let resources = dispatch(&tools, "list_mcp_resources", json!({})).await;
    let templates = dispatch(&tools, "list_mcp_resource_templates", json!({})).await;

    assert_eq!(
        (resources.error_code, resources.text.as_str()),
        (
            None,
            "wiki: [mcp_failed] Mcp error: -32603: resources/list broke\n\
             docs: {\"uri\":\"file:///guide.md\",\"name\":\"guide\"}\n\
             tickets: [mcp_failed] The MCP server \"tickets\" did not answer within 300 seconds. \
             Nothing was changed, so you can try again."
        )
    );
    assert_eq!(
        (templates.error_code, templates.text.as_str()),
        (
            None,
            "wiki: [mcp_failed] Mcp error: -32603: resources/templates/list broke\n\
             docs: {\"uriTemplate\":\"file:///{path}\",\"name\":\"files\"}\n\
             tickets: [mcp_failed] The MCP server \"tickets\" did not answer within 300 seconds. \
             Nothing was changed, so you can try again."
        )
    );
}

/// With no server answering, the call fails as the first server did,
/// whichever failed soonest.
#[tokio::test(start_paused = true)]
async fn a_listing_no_server_answered_fails_as_the_first_server_did() {
    let methods = vec!["resources/list"];
    let silent = Arc::new(FakeEnv::serving(Behaviour {
        silent: methods.clone(),
        ..Behaviour::default()
    }));
    let failing = Arc::new(FakeEnv::serving(Behaviour {
        failing: methods,
        ..Behaviour::default()
    }));
    let servers = vec![
        started_as(&silent, "tickets").await,
        started_as(&failing, "wiki").await,
    ];
    let mut tools: Tools<ContextTool<'_>> = Tools::new(Vec::new());
    tools.offer(Box::new(Typed::new(ListMcpResources::new(servers))));

    let listed = dispatch(&tools, "list_mcp_resources", json!({})).await;

    assert_eq!(listed.error_code, Some(code::MCP_FAILED));
    assert_eq!(listed.text, unanswered("tickets"));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_never_lists_its_tools_fails_at_the_timeout() {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        silent: vec!["tools/list"],
        ..Behaviour::default()
    }));
    let server = started(&env).await;

    let refused = server.tools().await.expect_err("no listing came");

    assert_eq!(refused.to_string(), "the server did not answer within 300s");
}

#[tokio::test]
async fn a_server_that_lists_no_tools_on_error_says_why() {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        failing: vec!["tools/list"],
        ..Behaviour::default()
    }));
    let server = started(&env).await;

    let refused = server.tools().await.expect_err("the listing failed");

    let cause = std::error::Error::source(&refused).map(ToString::to_string);
    assert!(
        cause.is_some_and(|cause| cause.contains("tools/list broke")),
        "{refused:?}"
    );
}

/// A server that exits with a request unanswered ends its session: the
/// request fails then, and does not wait out its timeout.
#[tokio::test(start_paused = true)]
async fn a_server_that_exits_mid_request_fails_the_request() {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        exits_on: vec!["tools/list"],
        ..Behaviour::default()
    }));
    let server = started(&env).await;

    let refused = server.tools().await.expect_err("the server is gone");

    assert_ne!(
        refused.to_string(),
        "the server did not answer within 300s",
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_stdio_server_that_will_not_start_or_initialize_is_refused() {
    let unstartable = Arc::new(FakeEnv {
        refuse_spawn: true,
        ..FakeEnv::default()
    });
    let refusing = Arc::new(FakeEnv::serving(Behaviour {
        refuse_initialize: true,
        ..Behaviour::default()
    }));
    let spawn = Spawn::program("docs-mcp");

    let not_started = Server::stdio("docs", Arc::<FakeEnv>::clone(&unstartable), &spawn)
        .await
        .expect_err("no process");
    let not_initialized = Server::stdio("docs", Arc::<FakeEnv>::clone(&refusing), &spawn)
        .await
        .expect_err("refused");

    let started_cause = std::error::Error::source(&not_started).map(ToString::to_string);
    let initialized_cause = std::error::Error::source(&not_initialized).map(ToString::to_string);
    assert_eq!(
        not_started.to_string(),
        "the server's process would not start"
    );
    assert_eq!(started_cause.as_deref(), Some("no such program"));
    assert!(
        initialized_cause.is_some_and(|cause| cause.contains("initialize refused")),
        "{not_initialized:?}"
    );
    assert_eq!(lock(&unstartable.spawned).len(), 1);
    assert_eq!(
        *lock(&refusing.killed),
        [0],
        "a process that started and is no server is ended"
    );
}

/// A program that starts and never answers the handshake is given up on
/// when a request's time is up, and its process is ended; the clock is
/// paused, so the wait costs nothing.
#[tokio::test(start_paused = true)]
async fn a_stdio_server_that_never_answers_the_handshake_times_out_and_is_killed() {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        silent: vec!["initialize"],
        ..Behaviour::default()
    }));
    let spawn = Spawn::program("docs-mcp");

    let started = tokio::time::timeout(
        CALL_TIMEOUT * 2,
        Server::stdio("docs", Arc::<FakeEnv>::clone(&env), &spawn),
    )
    .await
    .expect("the handshake has a deadline of its own");

    let refused = started.expect_err("no handshake came");
    assert_eq!(refused.to_string(), "the server did not answer within 300s");
    assert_eq!(refused.error_class(), "timeout");
    assert_eq!(lock(&env.killed).clone(), [0]);
}

/// A process that is no server and will not end may run on. The caller still
/// reads why there is no server, and the operator which process it is.
#[tokio::test]
async fn a_process_that_failed_the_handshake_and_will_not_end_is_warned_of() {
    let env = Arc::new(FakeEnv {
        refuse_kill: true,
        ..FakeEnv::serving(Behaviour {
            refuse_initialize: true,
            ..Behaviour::default()
        })
    });
    let logged = Arc::new(Logged::default());
    let spawn = Spawn::program("docs-mcp");

    let refused = Server::stdio("docs", Arc::<FakeEnv>::clone(&env), &spawn)
        .with_subscriber(Arc::clone(&logged))
        .await
        .expect_err("no server");

    assert_eq!(refused.error_class(), "initialize");
    let kept = warning([
        ("event", "exec_session_kill_refused"),
        ("session_id", "0"),
        ("error_code", "env_failed"),
        ("reason", "the fake refused the kill"),
    ]);
    assert_eq!(logged.take(), [kept]);
}

/// Dropping the last handle to a server ends its process through the
/// environment.
#[tokio::test]
async fn a_dropped_server_is_killed_through_its_environment() {
    let env = Arc::new(FakeEnv::serving(Behaviour::default()));
    let server = started(&env).await;
    let killed = env.killed_note.notified();

    drop(server);
    killed.await;

    assert_eq!(lock(&env.killed).clone(), [0]);
}
