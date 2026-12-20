#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::collections::BTreeSet;

use guffbolt::tools::subagents::SUBAGENT_TOOLS as TOOLS;

use super::*;
use crate::stub::Stub;

fn catalog() -> Catalog {
    Catalog::new(vec![
        Stub::boxed(&HTTP_REQUEST),
        Stub::boxed(&MEMORY_RECALL),
        Stub::boxed(&UPDATE_PLAN),
        Stub::boxed(&FILE_READ),
    ])
}

fn names(selection: &Selection<'_>) -> Vec<&'static str> {
    selection.offered().map(Offered::name).collect()
}

#[test]
fn test_catalog_offers_policy_tools() {
    let catalog = catalog();

    let selection = catalog.select(&["http_request", "memory_recall"]).unwrap();

    assert_eq!(names(&selection), ["http_request", "memory_recall"]);
    for name in names(&selection) {
        let spec = selection.tool(name).unwrap().spec();
        assert_eq!(spec.name, name);
        assert_eq!(
            spec.description, name,
            "each handler carries its own schema"
        );
        assert_eq!(spec.parameters["type"], "object");
    }
    assert!(
        selection.tool("update_plan").is_none(),
        "nothing outside the policy"
    );
}

/// A published tool no run builds, such as a fleet tool, needs its handler.
#[test]
fn a_tool_without_a_handler_refuses_the_selection() {
    let failure = catalog()
        .select(&["http_request", "fleet_steer"])
        .unwrap_err();

    assert_eq!(failure.unhosted_tool(), Some("fleet_steer"));
    assert_eq!(
        failure.code(),
        af_core::error_code::AGENTSFLEET_INVALID_CONFIG
    );
    assert!(failure.to_string().contains("fleet_steer"));
}

/// Unpublished names (including dropped file tools, vendor names and
/// non-exact spellings) and unhosted published tools are refused, naming
/// the first unhosted tool in the requested list.
#[test]
fn unhosted_and_unpublished_names_refuse_the_selection() {
    let catalog = catalog();
    let cases: &[(&[&str], &str, bool)] = &[
        (&["teleport"], "teleport", false),
        (
            &[FILE_READ.name(), "file_read_hashed"],
            "file_read_hashed",
            false,
        ),
        (
            &[FILE_READ.name(), "file_edit_hashed"],
            "file_edit_hashed",
            false,
        ),
        (&[FILE_READ.name(), "file_append"], "file_append", false),
        (&[FILE_READ.name(), "file_delete"], "file_delete", false),
        (&[""], "", false),
        (&["HTTP_REQUEST"], "HTTP_REQUEST", false),
        (&[" http_request"], " http_request", false),
        (&["http_request\n"], "http_request\n", false),
        (&["http_requ\u{0435}st"], "http_requ\u{0435}st", false),
        (&["pager_alert"], "pager_alert", false),
        (
            &["update_plan", "fleet_steer", "fleet_activity"],
            "fleet_steer",
            true,
        ),
    ];

    for &(requested, expected, is_published) in cases {
        assert_eq!(published(expected).is_some(), is_published, "{expected:?}");
        let failure = catalog.select(requested).unwrap_err();
        assert_eq!(failure.unhosted_tool(), Some(expected), "{expected:?}");
    }
}

#[test]
fn web_search_is_a_supervisor_function() {
    let catalog = catalog();
    let selected = catalog.select(&["web_search", "update_plan"]).unwrap();
    assert_eq!(names(&selected), ["web_search", "update_plan"]);
    assert_eq!(WEB_SEARCH.runtime(), Runtime::Supervisor);
}

#[test]
fn a_name_the_policy_repeats_is_offered_once() {
    let catalog = catalog();

    let selection = catalog
        .select(&["update_plan", "update_plan", "web_search", "web_search"])
        .unwrap();

    assert_eq!(names(&selection), ["update_plan", "web_search"]);
}

#[test]
fn only_a_sandbox_side_tool_needs_a_sandbox() {
    let catalog = catalog();

    assert!(
        !catalog
            .select(&["http_request", "update_plan"])
            .unwrap()
            .needs_sandbox()
    );
    assert!(!catalog.select(&["web_search"]).unwrap().needs_sandbox());
    let two = [MESSAGE.name(), SCHEDULE.name()];
    let selection = catalog.select(&two).unwrap();
    assert_eq!(names(&selection), two);
    assert!(!selection.needs_sandbox());
    assert!(!catalog.select::<&str>(&[]).unwrap().needs_sandbox());
    assert!(
        catalog
            .select(&["update_plan", "file_read"])
            .unwrap()
            .needs_sandbox()
    );
}

#[test]
fn the_first_handler_for_a_tool_is_the_one_used() {
    let catalog = Catalog::new(vec![Stub::boxed(&UPDATE_PLAN), Stub::boxed(&UPDATE_PLAN)]);

    let selection = catalog.select(&["update_plan"]).unwrap();

    assert_eq!(names(&selection), ["update_plan"]);
}

#[test]
fn every_published_name_is_distinct() {
    let distinct: BTreeSet<&str> = PUBLISHED.iter().map(|entry| entry.name()).collect();

    assert_eq!(distinct.len(), PUBLISHED.len());
    assert!(
        PUBLISHED
            .iter()
            .all(|entry| published(entry.name()) == Some(*entry))
    );
}

/// The name a test-built entry carries; no published tool has it.
const UNPUBLISHED: &str = "an_unpublished_tool";

/// Every published entry is built in a `const`, so this is the one build the
/// runtime sees: an entry reads back the name and runtime it was given.
#[test]
fn an_entry_reads_back_the_name_and_runtime_it_was_built_with() {
    let entry = Entry::new(UNPUBLISHED, Runtime::Sandbox);

    assert_eq!(entry.name(), UNPUBLISHED);
    assert_eq!(entry.runtime(), Runtime::Sandbox);
}

/// `guffbolt`'s subagent tools are offered under `guffbolt`'s own names,
/// which this catalog publishes nowhere, and run beside the loop.
#[test]
fn guffbolts_subagent_tools_are_offered_by_their_own_names() {
    let catalog = Catalog::new(Vec::new());
    let selection = catalog.select(&TOOLS).unwrap();

    assert_eq!(names(&selection), TOOLS);
    for offered in selection.offered() {
        assert!(matches!(offered, Offered::Built(_)), "{offered:?}");
        assert_eq!(offered.runtime(), Runtime::Supervisor);
        assert_eq!(published(offered.name()), None);
        assert!(
            selection.tool(offered.name()).is_none(),
            "the catalog hosts no handler for {offered:?}"
        );
    }
    assert!(!selection.needs_sandbox());
}

/// Every published entry a handler serves is hosted, so a policy naming any
/// of them is admitted; one left out of `hosted` would refuse every run
/// naming it at admission, which is how a tool goes dark.
#[test]
fn every_published_handler_entry_is_hosted() {
    let (transport, _sent) = crate::testing::replying(200, "");
    let catalog = Catalog::hosted(transport);
    let served: Vec<&str> = PUBLISHED.iter().map(|entry| entry.name()).collect();

    let unhosted: Vec<&str> = served
        .iter()
        .copied()
        .filter(|name| catalog.select(&[*name]).is_err())
        .collect();

    assert_eq!(served.len(), PUBLISHED.len());
    assert!(
        unhosted.is_empty(),
        "published but not hosted: {unhosted:?}"
    );
}

/// The tools this runner hosts over its verbs are offered only to a run
/// whose policy names them, and every one is hosted here.
#[test]
fn fleet_tools_are_offered_only_when_declared() {
    let (transport, _sent) = crate::testing::replying(200, "");
    let catalog = Catalog::hosted(transport);
    let hosted = [
        "fleet_steer",
        "fleet_activity",
        "trigger_add",
        "trigger_list",
        "trigger_remove",
        "request_access",
        "task_start",
        "task_input",
        "task_control",
    ];

    let without = catalog.select(&["message"]).unwrap();
    assert!(hosted.iter().all(|name| !without.offers(name)));

    let with = catalog.select(&hosted).unwrap();
    assert!(hosted.iter().all(|name| with.offers(name)));
    assert_eq!(PUBLISHED.len(), 32);
}

/// A tool a run builds over its own backends is offered with no handler, and
/// a handler the catalog hosts under its name is offered in its place.
#[test]
fn a_backed_tool_is_offered_without_a_handler_unless_one_is_hosted() {
    let (empty, stubbed) = (Catalog::new(Vec::new()), catalog());
    let built = empty
        .select(&[NOTIFY.name(), MEMORY_RECALL.name()])
        .unwrap();
    let hosted = stubbed.select(&[MEMORY_RECALL.name()]).unwrap();

    let built: Vec<Offered<'_>> = built.offered().collect();
    assert!(
        matches!(built.as_slice(), [Offered::Backed(first), Offered::Backed(second)]
            if **first == NOTIFY && **second == MEMORY_RECALL),
        "{built:?}"
    );
    let hosted: Vec<Offered<'_>> = hosted.offered().collect();
    assert!(
        matches!(hosted.as_slice(), [Offered::Handler(entry, _)] if **entry == MEMORY_RECALL),
        "{hosted:?}"
    );
}

/// Every backed entry is published, runs beside the loop or in the sandbox,
/// and is built by a run that names it.
#[test]
fn every_backed_entry_is_published_and_built_by_its_run() {
    let run = crate::run::Run::default();
    let slot = crate::testing::no_sandbox();
    let backends = crate::Backends::new(&run, &slot, None);
    let names: Vec<&str> = BACKED.iter().map(|entry| entry.name()).collect();
    let tools = backends.tools(&names).unwrap();

    for entry in BACKED {
        assert_eq!(published(entry.name()), Some(entry));
        assert!(
            tools.tool(entry.name()).is_some(),
            "{} is built",
            entry.name()
        );
    }
}
