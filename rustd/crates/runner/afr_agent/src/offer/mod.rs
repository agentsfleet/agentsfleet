//! What the model is offered: the names a run selects from its policy, the
//! selection's functions as one loop's tools.
//!
//! The catalog and the providers each own their half; this is the one place
//! that reads both, so neither crate depends on the other.

use af_wire::run::RunPayload;
use afr_tools::catalog::{IMAGE, SCREENSHOT, is_browser_tool, is_task_tool};
use afr_tools::{Offered, RunTools, Runtime, Selection};
use guffbolt::{Inputs, Kind, Tools};

use crate::router::{LoopTool, Routed};

/// The names `run` is offered, in its policy's order: every one, less the
/// task tools when the run carries no decision profile, the browser tools
/// when its sandbox cannot start a browser, and picture tools when `inputs`
/// does not list [`Kind::Image`].
pub(crate) fn names<'p>(run: &'p RunPayload<'_>, browser: bool, inputs: Inputs) -> Vec<&'p str> {
    let images = inputs.contains(Kind::Image);
    run.policy
        .tools
        .iter()
        .map(AsRef::as_ref)
        .filter(|name| run.decision.is_some() || !is_task_tool(name))
        .filter(|name| browser || !is_browser_tool(name))
        .filter(|name| images || ![IMAGE.name(), SCREENSHOT.name()].contains(name))
        .collect()
}

/// The tools `selection` offers one loop, in the order its policy named
/// them: each handler as the router runs it, and each tool the run built
/// over its backends (`backed`), `guffbolt`'s subagent tools among them, the
/// same way. A backed name the run built no tool for is never offered: the
/// run builds one for every backed name its policy offers.
pub(crate) fn tools<'s, 'run>(
    selection: &'s Selection<'run>,
    backed: &'s RunTools<'run>,
) -> Tools<LoopTool<'s, 'run>> {
    let mut offered = Tools::new(
        selection
            .offered()
            .filter_map(|offered| -> Option<Box<LoopTool<'s, 'run>>> {
                let runtime = offered.runtime();
                Some(match offered {
                    Offered::Handler(_entry, handler) => Box::new(Routed::new(handler, runtime)),
                    Offered::Backed(_) | Offered::Built(_) => {
                        Box::new(Routed::new(backed.tool(offered.name())?, runtime))
                    }
                })
            })
            .collect(),
    );
    for held in backed.held() {
        offered.hold(Box::new(Routed::new(held.as_ref(), Runtime::Supervisor)));
    }
    offered
}

#[cfg(test)]
mod tests;
