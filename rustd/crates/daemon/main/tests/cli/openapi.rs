//! The two commands that print a generated document read no environment, and
//! report writer failures.

use af_core::env::MapEnv;
use agentsfleetd::cli::{FAILURE, SUCCESS};

use super::status;

/// Both answer from the route table, not from the environment.
///
/// Each dispatch arm is behind `#[cfg(feature = "openapi")]`, so losing it is not
/// a compile error: the parse still succeeds and `run` falls through to
/// `None => check(env)`. An empty environment separates the two. `check` cannot
/// resolve a datastore and exits 1, so SUCCESS is reachable only through the arm
/// that writes the document — which is also the subcommand's own claim, that it
/// needs no datastore and no runtime to answer.
#[cfg(feature = "openapi")]
#[test]
fn test_the_printing_subcommands_answer_without_an_environment() {
    for command in ["openapi", "mcp-tools"] {
        let status = status(
            &["agentsfleetd", command],
            &MapEnv::from_pairs(std::iter::empty()),
        );

        assert_eq!(
            status, SUCCESS,
            "{command} is a function of the route table, so an empty environment still answers"
        );
    }
}

/// The document reaches its writer whole, as JSON ending in one newline.
#[cfg(feature = "openapi")]
#[test]
fn test_the_openapi_document_reaches_its_writer_whole() {
    let mut written = Vec::new();

    let status = agentsfleetd::cli::openapi_to(&mut written);

    assert_eq!(status, SUCCESS);
    let text = String::from_utf8(written).expect("the document is UTF-8");
    let document: serde_json::Value = serde_json::from_str(&text).expect("the document is JSON");
    assert!(document.get("paths").is_some(), "{text}");
    assert!(
        text.ends_with("}\n"),
        "one closing newline, as `println!` wrote"
    );
}

/// The tools reach their writer as they were generated.
#[cfg(feature = "openapi")]
#[test]
fn the_mcp_tools_reach_their_writer_whole() {
    let mut written = Vec::new();

    let status = agentsfleetd::cli::mcp_tools_to(&mut written);

    assert_eq!(status, SUCCESS);
    assert_eq!(
        String::from_utf8(written).expect("the tools are UTF-8"),
        afd_api::openapi::mcp_tools::render().expect("the marked operations generate")
    );
}

/// A writer that takes nothing, as stdout redirected to a full disk does.
#[cfg(feature = "openapi")]
struct Full;

#[cfg(feature = "openapi")]
impl std::io::Write for Full {
    fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::StorageFull.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A document that cannot be written exits 1 rather than claiming it answered.
#[cfg(feature = "openapi")]
#[test]
fn test_an_openapi_document_that_cannot_be_written_fails() {
    assert_eq!(agentsfleetd::cli::openapi_to(&mut Full), FAILURE);
}
