//! Before releasing the guest, bind only completed assistant links to successful
//! local calls. A path by itself is never permission to read a workspace file.
use super::Run;
use crate::browser::RunBrowser;
use af_wire::{
    artifact::{self, Manifest},
    memory::INDEXED_TEXT_MAX_BYTES,
    tool_detail::{ItemStatus, ToolCallRecord},
    turn::TurnKind,
};
use afr_agent::{ResultOutcome, RunOutput};
use afr_guest_client::AgentSource;
use bytes::Bytes;
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use std::collections::{HashMap, HashSet};

mod capture;
mod links;
mod window;
pub(crate) mod worker;

const SCREENSHOT: &str = "screenshot.png";

impl Run<'_> {
    pub(super) async fn deliver(
        &self,
        output: &mut RunOutput,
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
        let answer = std::mem::take(&mut output.result.content);
        let (paths, too_long): (Vec<_>, Vec<_>) = links::references(&answer)
            .into_iter()
            .partition(|path| path.len() <= INDEXED_TEXT_MAX_BYTES);
        output.result.content = links::with_undelivered(&answer, &too_long).into();
        if paths.is_empty() {
            return;
        }
        let request = af_wire::turn::message_of(&self.payload.event.request_json);
        let screenshot = if let Some(browser) = browser {
            browser.capture().await
        } else {
            None
        };
        let Some(scrub) = capture::Filter::new(&self.payload.policy) else {
            return;
        };
        let mut writes = HashMap::new();
        let mut other = Vec::new();
        for record in &output.records {
            if record.turn_id != self.payload.event.turn_id
                || record.status != ItemStatus::Succeeded
                || record.truncated_arguments
            {
                continue;
            }
            if let Some(name) = written_path(record) {
                writes.insert(name, record);
            } else if matches!(record.tool.as_ref(), "run_command" | "screenshot") {
                other.push(record);
            }
        }
        let parallel = self
            .lessee
            .plane
            .runtime
            .settings()
            .max_concurrent_file_operations;
        let root = worker::directory(self.lessee);
        let sources = Sources {
            writes,
            other,
            agent,
            request: &request,
            screenshot,
            scrub,
            inputs: self
                .payload
                .uploads
                .iter()
                .map(|item| item.sha256.as_str())
                .collect(),
        };
        // Positions are stable across retries, even when transfers finish out of order.
        let jobs = async {
            tokio::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&root)
                .await?;
            let mut files = Vec::new();
            let mut window = window::Window::new(parallel);
            let mut pending = (0_u64..).zip(paths);
            let mut active = FuturesUnordered::new();
            loop {
                for (slot, reference) in pending
                    .by_ref()
                    .take(window.available().saturating_sub(active.len()))
                {
                    active.push(self.stage_file(&root, &sources, slot, reference.into_owned()));
                }
                let Some(sample) = active.next().await else {
                    break;
                };
                if let Some(file) = sample {
                    window.observe(file.size_bytes, false);
                    files.push(file);
                }
            }
            // Persist all renames together before advertising the snapshots.
            tokio::fs::File::open(&root).await?.sync_all().await?;
            Ok::<_, std::io::Error>(files)
        };
        tokio::select! {
            biased;
            () = self.interrupt.cancelled() => {},
            result = jobs => match result {
                Ok(files) => *self.artifacts.lock() = files,
                Err(error) => tracing::warn!(event="artifact_stage_unavailable",run_id=%self.ids.run,kind=?error.kind()),
            },
        }
    }

    async fn stage_file(
        &self,
        root: &std::path::Path,
        sources: &Sources<'_>,
        slot: u64,
        reference: String,
    ) -> Option<Manifest> {
        // The temporary name never enters the queue, even if validation is interrupted.
        let temp = tempfile::Builder::new()
            .prefix("capture-")
            .tempfile_in(root)
            .ok()?;
        let (handle, path) = temp.into_parts();
        let mut dest = tokio::fs::File::from_std(handle);
        let (call_number, file) = sources.snapshot(self, &reference, &mut dest).await?;
        if sources.inputs.contains(file.sha256.as_str()) {
            return None;
        }
        tokio::io::AsyncWriteExt::flush(&mut dest).await.ok()?;
        dest.sync_all().await.ok()?;
        let name = format!("{}.{}.{}", self.ids.run, self.payload.fencing_token, slot);
        path.persist_noclobber(root.join(name)).ok()?;
        Some(Manifest {
            slot,
            call_number,
            reference,
            size_bytes: file.size,
            sha256: file.sha256,
        })
    }
}

struct Sources<'a> {
    writes: HashMap<&'a str, &'a ToolCallRecord<'static>>,
    other: Vec<&'a ToolCallRecord<'static>>,
    inputs: HashSet<&'a str>,
    agent: &'a dyn AgentSource,
    request: &'a str,
    screenshot: Option<Bytes>,
    scrub: capture::Filter,
}

impl Sources<'_> {
    async fn snapshot(
        &self,
        run: &Run<'_>,
        reference: &str,
        dest: &mut (impl tokio::io::AsyncWrite + Unpin + Send),
    ) -> Option<(u64, capture::Snapshot)> {
        let path = artifact::relative(reference)?;
        let write = self.writes.get(path).copied();
        let other = if path == SCREENSHOT || path.starts_with("outputs/") {
            self.other
                .iter()
                .rev()
                .copied()
                .find(|record| produces(record, path, &run.payload.run_id, self.request))
        } else {
            None
        };
        let record = write
            .into_iter()
            .chain(other)
            .max_by_key(|record| record.call_number)?;
        let original = if record.tool == "file_write" {
            Some(record.arguments.get("content")?.as_str()?.as_bytes())
        } else {
            None
        };
        let file = if record.tool == "screenshot" {
            capture::screenshot(&self.scrub, self.screenshot.as_ref()?, dest).await?
        } else {
            capture::copy(
                self.agent.peek()?,
                path,
                original,
                &self.scrub,
                dest,
                artifact::MAX_FILE_BYTES,
            )
            .await?
        };
        Some((record.call_number, file))
    }
}

fn written_path<'a>(record: &'a ToolCallRecord<'_>) -> Option<&'a str> {
    if record.tool != "file_write" {
        return None;
    }
    let name = record.arguments.get("path")?.as_str()?;
    Some(
        name.strip_prefix("/workspace/")
            .or_else(|| name.strip_prefix("./"))
            .unwrap_or(name),
    )
}

fn produces(record: &ToolCallRecord<'_>, path: &str, run_id: &str, request: &str) -> bool {
    let arg = |key: &str| {
        record
            .arguments
            .get(key)
            .and_then(serde_json::Value::as_str)
    };
    match record.tool.as_ref() {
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
