//! Before releasing the guest, bind only completed assistant links to successful
//! local calls. A path by itself is never permission to read a workspace file.
use super::Run;
use crate::browser::RunBrowser;
use af_wire::{
    artifact::{self, Publish},
    tool_detail::{ItemStatus, ToolCallRecord},
    turn::TurnKind,
};
use afr_agent::{ResultOutcome, RunOutput};
use afr_guest_client::AgentSource;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use std::time::Duration;

mod links;

const SCREENSHOT: &str = "screenshot.png";

impl Run<'_> {
    pub(super) async fn deliver(
        &self,
        output: &RunOutput,
        agent: &dyn AgentSource,
        browser: Option<&RunBrowser<'_>>,
    ) {
        if !matches!(output.result.outcome, ResultOutcome::Completed(_))
            || self.payload.event.event_type != TurnKind::Chat
            || self.payload.durable_task.is_some()
            || self.payload.subagent.is_some()
            || self.interrupt.is_cancelled()
        {
            return;
        }
        let paths = links::references(&output.result.content);
        if paths.is_empty() {
            return;
        }
        let request = af_wire::turn::message_of(&self.payload.event.request_json);
        let screenshot = if let Some(browser) = browser {
            browser.capture().await
        } else {
            None
        };
        let Ok(scrub) = af_secrets::Scrub::new(&self.payload.policy) else {
            return;
        };
        let sources = Sources {
            records: &output.records,
            agent,
            request: &request,
            screenshot,
            scrub,
        };
        let jobs = stream::iter((0..artifact::SLOTS).zip(paths))
            .for_each_concurrent(2, |(slot, reference)| {
                self.publish_file(&sources, slot, reference)
            });
        tokio::select! {
            biased;
            () = self.interrupt.cancelled() => {},
            result = tokio::time::timeout(Duration::from_secs(45), jobs) => {
                if result.is_err() {
                    tracing::warn!(event = "artifact_delivery_timeout", run_id = %self.ids.run);
                }
            }
        }
    }

    async fn publish_file(&self, sources: &Sources<'_>, slot: u8, reference: String) {
        let Some((call_number, bytes)) = sources.snapshot(self, &reference).await else {
            return;
        };
        let sha256 = af_core::etag::sha256_hex(&bytes);
        if self
            .payload
            .uploads
            .iter()
            .any(|item| item.sha256 == sha256)
        {
            return;
        }
        let input = Publish {
            fencing_token: self.payload.fencing_token,
            slot,
            call_number,
            reference,
            sha256,
            data: BASE64_STANDARD.encode(bytes),
        };
        let Ok(encoded) = serde_json::to_vec(&input) else {
            return;
        };
        drop(input);
        let body = Bytes::from(encoded);
        let plane = &self.lessee.plane;
        let result = plane
            .retrying(|| plane.publish_artifact(&self.ids.run, body.clone()))
            .await;
        if let Err(error) = result {
            tracing::warn!(
                event = "artifact_delivery_failed", run_id = %self.ids.run,
                call_number, error_code = %error.code().as_str()
            );
        }
    }
}

struct Sources<'a> {
    records: &'a [ToolCallRecord<'static>],
    agent: &'a dyn AgentSource,
    request: &'a str,
    screenshot: Option<Bytes>,
    scrub: af_secrets::Scrub,
}

impl Sources<'_> {
    async fn snapshot(&self, run: &Run<'_>, reference: &str) -> Option<(u64, Bytes)> {
        let path = artifact::relative(reference)?;
        let record = self.records.iter().rev().find(|record| {
            record.turn_id == run.payload.event.turn_id
                && record.status == ItemStatus::Succeeded
                && !record.truncated_arguments
                && produces(record, path, &run.payload.run_id, self.request)
        })?;
        let data = if record.tool == "screenshot" {
            self.screenshot.clone()?
        } else {
            let file = self
                .agent
                .peek()?
                .read_artifact(path, u64::try_from(artifact::MAX_BYTES).ok()?)
                .await
                .ok()?;
            if file.truncated {
                return None;
            }
            // A substituted file, or even a single scrubbed secret, breaks the witness.
            if record.tool == "file_write"
                && file.data.as_ref() != record.arguments.get("content")?.as_str()?.as_bytes()
            {
                return None;
            }
            file.data
        };
        if data.len() > artifact::MAX_BYTES || !clean(&self.scrub, &data) {
            return None;
        }
        Some((record.call_number, data))
    }
}

fn clean(scrub: &af_secrets::Scrub, bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    !text.contains("PRIVATE KEY-----") && scrub.text(&text) == text
}

fn produces(record: &ToolCallRecord<'_>, path: &str, run_id: &str, request: &str) -> bool {
    let arg = |key: &str| {
        record
            .arguments
            .get(key)
            .and_then(serde_json::Value::as_str)
    };
    match record.tool.as_ref() {
        "file_write" => arg("path").is_some_and(|name| {
            name.strip_prefix("/workspace/")
                .or_else(|| name.strip_prefix("./"))
                .unwrap_or(name)
                == path
        }),
        // Only the unpredictable output namespace for this run is eligible.
        // A command in an existing repository is not evidence about any other path.
        "run_command" => {
            path.starts_with(&format!("outputs/{run_id}/"))
                && arg("command_line").is_some_and(|cmd| {
                    cmd.contains(run_id)
                        && path
                            .rsplit('/')
                            .next()
                            .is_some_and(|name| cmd.contains(name))
                })
        }
        "screenshot" => {
            path == SCREENSHOT
                && ["screenshot", "screen shot", "screen capture"]
                    .iter()
                    .any(|word| request.to_lowercase().contains(word))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::produces;
    use crate::test_support::with_calls;

    #[test]
    fn artifact_selection_requires_the_producer_and_run() -> Result<(), &'static str> {
        let mut record = with_calls(1).records.pop().ok_or("missing record")?;
        record.tool = "run_command".into();
        record.arguments.insert(
            "command_line".into(),
            "zip outputs/run-a/results.zip report.csv".into(),
        );
        assert!(produces(&record, "outputs/run-a/results.zip", "run-a", ""));
        assert!(!produces(&record, "outputs/run-a/results.zip", "run-b", ""));
        assert!(!produces(&record, "outputs/run-a/another.zip", "run-a", ""));
        assert!(!produces(&record, "report.csv", "run-a", ""));
        record.tool = "screenshot".into();
        assert!(!produces(
            &record,
            "screenshot.png",
            "run-a",
            "Inspect the page"
        ));
        assert!(produces(
            &record,
            "screenshot.png",
            "run-a",
            "Send a screenshot"
        ));
        record.tool = "file_read".into();
        record.arguments.insert("path".into(), "report.csv".into());
        assert!(!produces(&record, "report.csv", "run-a", ""));
        Ok(())
    }
}
