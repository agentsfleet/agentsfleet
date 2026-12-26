//! MCP tools that would be offered under one name are left out, since a call
//! by that name could mean any of them; a server's other tools stay. Two
//! servers' tools that clash refuse the build, which alone sees both.

use super::*;

/// A server listing `tools`, started under `name`.
async fn listing(name: &str, tools: &[&'static str]) -> Arc<Server> {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        tools: tools.to_vec(),
        ..Behaviour::default()
    }));
    started_as(&env, name).await
}

/// The names `server`'s tools are offered under.
async fn offered(server: &Arc<Server>) -> Vec<String> {
    let tools = server.tools().await.expect("the server lists its tools");
    let names = tools.iter().map(guffbolt::Describe::name);
    names.map(str::to_owned).collect()
}

#[tokio::test]
async fn tools_of_one_server_that_spell_one_name_are_left_out_and_the_rest_stay() {
    let server = listing(
        "docs",
        &["get.user", "stats", "get_user", "get user", "search"],
    )
    .await;

    assert_eq!(
        offered(&server).await,
        ["mcp__docs__stats", "mcp__docs__search"]
    );
}

/// One tool listed twice is one tool: a call by its name reaches it.
#[tokio::test]
async fn a_tool_the_server_lists_twice_is_offered_once() {
    let server = listing("docs", &["stats", "stats"]).await;

    assert_eq!(offered(&server).await, ["mcp__docs__stats"]);
}

#[tokio::test]
async fn long_tool_names_get_distinct_hashed_names_and_all_stay() {
    let server = listing(
        "docs",
        &[
            "a_tool_whose_name_runs_well_past_what_a_function_wire_takes_first",
            "a_tool_whose_name_runs_well_past_what_a_function_wire_takes_second",
            "stats",
        ],
    )
    .await;

    let names = offered(&server).await;
    assert_eq!(names.len(), 3);
    assert!(names.iter().all(|name| name.len() <= 64));
    assert_ne!(names.first(), names.get(1));
    assert_eq!(names.get(2).map(String::as_str), Some("mcp__docs__stats"));
}

/// Server `a` with tool `b__c` and server `a__b` with tool `c` spell one
/// name between them, which only the builder that holds both can see.
#[tokio::test]
async fn two_servers_whose_tools_spell_one_name_refuse_the_build() {
    let first = listing("a", &["b__c"]).await;
    let second = listing("a__b", &["c"]).await;
    let mut builder = Tools::builder();
    for server in [&first, &second] {
        for tool in server.tools().await.expect("each server lists one tool") {
            builder = builder.with_tool(tool);
        }
    }

    let refused = builder
        .build(&ToolsConfig::new(["mcp__*"]).expect("a pattern"))
        .expect_err("one name would call two tools");

    assert_eq!(tool_name("a", "b__c"), tool_name("a__b", "c"));
    assert_eq!(
        refused,
        BuildError::DuplicateTool("mcp__a__b__c".to_owned())
    );
}
