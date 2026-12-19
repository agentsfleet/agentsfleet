//! A compact accessibility snapshot tied to one set of live DOM nodes.

use std::collections::HashMap;

use af_core::clock;
use af_crypto::entropy::Entropy;
use af_wire::tool_trace::WebSource;
use afr_guest_client::GuestAgent;
use chromiumoxide_cdp::cdp::browser_protocol::{accessibility as ax, dom, page};
use guffbolt::Source;
use guffbolt::tools::Refusal;
use guffbolt::tools::browser::Snapshot;

use super::{session::Session, unavailable};

/// The page output budget measured on the real guest.
const SNAPSHOT_MAX_BYTES: usize = 40_000;
/// Upper bound on document-change retries so a continuously navigating page never loops forever.
const MAX_SNAPSHOT_ATTEMPTS: usize = 5;

impl Session<'_> {
    pub(super) async fn snapshot(
        &mut self,
        guest: &dyn GuestAgent,
        find: Option<&str>,
    ) -> Result<Snapshot, Refusal> {
        let mut attempt = 0_usize;
        let (history, nodes) = loop {
            attempt = attempt.saturating_add(1);
            self.settled(guest).await?;
            let document = self.document;
            let history = self
                .on_page(guest, page::GetNavigationHistoryParams::default())
                .await?;
            let nodes = self
                .on_page(guest, ax::GetFullAxTreeParams::default())
                .await?;
            self.settled(guest).await?;
            if document == self.document {
                break (history, nodes);
            }
            if attempt >= MAX_SNAPSHOT_ATTEMPTS {
                return Err(unavailable(
                    "The page kept navigating before a stable snapshot could be read.",
                ));
            }
        };
        let entry = usize::try_from(history.current_index)
            .ok()
            .and_then(|index| history.entries.get(index));
        let entry = entry.ok_or_else(|| unavailable("There is no open browser page."))?;
        let generation = Entropy::new().uuid7(clock::now()).map_err(|error| {
            tracing::debug!(
                code = error.code().as_str(),
                "could not identify a browser snapshot"
            );
            unavailable("The browser could not identify this snapshot.")
        })?;
        let raw_url = entry.url.clone();
        let title = WebSource::displayable_title(&entry.title).then(|| entry.title.clone());
        let mut text = format!(
            "{}\n{}\n",
            title.as_deref().unwrap_or("[redacted title]"),
            raw_url
        );
        self.refs = render(&mut text, nodes.nodes, generation.as_str(), find);
        Ok(Snapshot {
            text,
            source: Source {
                url: raw_url,
                title,
            },
        })
    }
}

fn render(
    snapshot: &mut String,
    nodes: Vec<ax::AxNode>,
    generation: &str,
    find: Option<&str>,
) -> HashMap<String, dom::BackendNodeId> {
    let mut references = HashMap::new();
    let find = find.map(str::to_lowercase);
    for node in nodes.into_iter().filter(|node| !node.ignored) {
        let role = text(node.role.as_ref()).unwrap_or("node");
        let label = text(node.name.as_ref()).unwrap_or_default();
        if find
            .as_ref()
            .is_some_and(|needle| !label.to_lowercase().contains(needle))
        {
            continue;
        }
        let target = actionable(&node, role);
        if label.is_empty() && target.is_none() {
            continue;
        }
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        let reference = target
            .as_ref()
            .map(|_| format!("{generation}/e{}", references.len() + 1));
        let line = reference.as_ref().map_or_else(
            || format!("{role} {label}\n"),
            |reference| format!("{role} {label} [{reference}]\n"),
        );
        if snapshot.len().saturating_add(line.len()) > SNAPSHOT_MAX_BYTES {
            snapshot.push_str("[Snapshot shortened. Read with find to narrow it.]\n");
            break;
        }
        snapshot.push_str(&line);
        if let (Some(reference), Some(target)) = (reference, target) {
            references.insert(reference, target);
        }
    }
    references
}

fn text(value: Option<&ax::AxValue>) -> Option<&str> {
    value?.value.as_ref()?.as_str()
}

fn actionable(node: &ax::AxNode, role: &str) -> Option<dom::BackendNodeId> {
    let focusable = node.properties.iter().flatten().any(|property| {
        property.name == ax::AxPropertyName::Focusable
            && property
                .value
                .value
                .as_ref()
                .and_then(serde_json::Value::as_bool)
                == Some(true)
    });
    (focusable
        || matches!(
            role,
            "button" | "link" | "textbox" | "combobox" | "checkbox" | "radio"
        ))
    .then_some(node.backend_dom_node_id)
    .flatten()
}
