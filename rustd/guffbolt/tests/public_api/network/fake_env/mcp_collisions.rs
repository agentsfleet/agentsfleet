//! Two MCP tools that would be offered under one name refuse loudly: a call
//! by that name could only reach one of them.

use super::*;

/// A server listing `tools`, started under `name`.
async fn listing(name: &str, tools: &[&'static str]) -> Arc<Server> {
    let env = Arc::new(FakeEnv::serving(Behaviour {
        tools: tools.to_vec(),
        ..Behaviour::default()
    }));
    started_as(&env, name).await
}

#[tokio::test]
async fn two_tools_of_one_server_that_spell_one_name_refuse_the_listing() {
    let server = listing("docs", &["get.user", "stats", "get_user"]).await;

    let refused = server.tools().await.expect_err("two tools share a name");

    assert_eq!(
        refused.to_string(),
        "the server's tools get.user and get_user would both be named mcp__docs__get_user"
    );
    assert_eq!(refused.error_class(), "shared_name");
    assert_eq!(refused.http_status(), None);
    assert!(std::error::Error::source(&refused).is_none());
    assert!(
        matches!(&refused, McpError::SharedName { name, first, second }
            if name == "mcp__docs__get_user" && first == "get.user" && second == "get_user"),
        "{refused:?}"
    );
}

/// One tool listed twice is one tool: a call by its name reaches it.
#[tokio::test]
async fn a_tool_the_server_lists_twice_is_offered_once() {
    let server = listing("docs", &["stats", "stats"]).await;

    let offered = server.tools().await.expect("no two tools share a name");

    let names: Vec<&str> = offered.iter().map(guffbolt::Describe::name).collect();
    assert_eq!(names, ["mcp__docs__stats"]);
}

#[tokio::test]
async fn two_long_tool_names_cut_to_one_name_refuse_the_listing() {
    let server = listing(
        "docs",
        &[
            "a_tool_whose_name_runs_well_past_what_a_function_wire_takes_first",
            "a_tool_whose_name_runs_well_past_what_a_function_wire_takes_second",
        ],
    )
    .await;

    let refused = server.tools().await.expect_err("two tools share a name");

    assert!(
        matches!(&refused, McpError::SharedName { name, first, second }
            if name == "mcp__docs__a_tool_whose_name_runs_well_past_what_a_function_wire"
                && first.ends_with("_first")
                && second.ends_with("_second")),
        "{refused:?}"
    );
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
