//! The trait's calls refuse by default, each file call the same way and each
//! environment call as what it lacks.

use bytes::Bytes;

use super::{GuestAgent, Process, ProcessId, Search, Spawn};
use af_guest_wire::error::{Result, file_calls_unsupported, no_inner_environment, no_tenant_leaf};
use af_guest_wire::protocol::ImportEntryKind;

/// A guest agent that serves processes and inherits every file call.
#[derive(Debug)]
struct ProcessesOnly;

#[async_trait::async_trait]
impl GuestAgent for ProcessesOnly {
    async fn spawn(&self, _spawn: &Spawn) -> Result<Process> {
        Err(af_guest_wire::error::unknown_process())
    }

    async fn write(&self, _process: ProcessId, _data: Bytes) -> Result<()> {
        Err(af_guest_wire::error::unknown_process())
    }

    async fn kill(&self, _process: ProcessId) -> Result<()> {
        Err(af_guest_wire::error::unknown_process())
    }
}

/// The path every call names; the refusal never reads it.
const PATH: &str = "notes.txt";

#[tokio::test]
async fn an_agent_that_serves_no_files_refuses_every_file_call_alike() {
    let agent = ProcessesOnly;
    let refusals = [
        agent.read_file(PATH, 1).await.err(),
        agent.read_artifact(PATH, 0, 1).await.err(),
        agent.write_file(PATH, Bytes::new()).await.err(),
        agent.delete_file(PATH).await.err(),
        agent.list_dir(PATH).await.err(),
        agent
            .search(&Search {
                path: PATH.to_owned(),
                glob: None,
                pattern: None,
                limit: 1,
            })
            .await
            .err(),
        agent.recovery_idle().await.err(),
        agent.calls_idle().await.err(),
        agent.import(PATH, &mut tokio::io::empty()).await.err(),
        agent.import_stream_open(PATH, false).await.err(),
        agent
            .import_stream_entry(0, PATH, 0o644, ImportEntryKind::Directory)
            .await
            .err(),
        agent.import_stream_chunk(0, Bytes::new()).await.err(),
        agent.import_stream_hole(0, 1).await.err(),
        agent.import_stream_commit(0).await.err(),
        agent.import_stream_abort(0).await.err(),
        agent.export(&[PATH], &mut tokio::io::sink()).await.err(),
        agent.quiesce_walk(None, &mut tokio::io::sink()).await.err(),
        agent.quiesce_release(1, None).await.err(),
    ];

    let expected = file_calls_unsupported();
    for refused in refusals {
        let refused = refused.map(|failure| (failure.wire_message(), failure.rpc_code()));
        assert_eq!(
            refused,
            Some((expected.wire_message(), expected.rpc_code())),
            "every inherited file call refuses as unsupported"
        );
    }
}

/// A stand-in with no tenant leaf and no inner environment refuses to freeze,
/// thaw or renew, saying which it lacks, and has refused no fork.
#[tokio::test]
async fn an_agent_without_a_tenant_leaf_or_inner_environment_refuses_to_freeze_thaw_or_renew() {
    let agent = ProcessesOnly;
    let leaf = no_tenant_leaf();
    let environment = no_inner_environment();

    let frozen = agent.freeze_tenant().await.err();
    let thawed = agent.thaw_tenant().await.err();
    let renewed = agent.renew().await.err();

    for refused in [frozen, thawed] {
        let refused = refused.map(|failure| (failure.wire_message(), failure.rpc_code()));
        assert_eq!(
            refused,
            Some((leaf.wire_message(), leaf.rpc_code())),
            "a tenant call without a leaf names the missing leaf"
        );
    }
    assert_eq!(
        renewed.map(|failure| (failure.wire_message(), failure.rpc_code())),
        Some((environment.wire_message(), environment.rpc_code()))
    );
    assert!(leaf.is_no_tenant_leaf());
    assert_ne!(leaf.wire_message(), environment.wire_message());
    assert_eq!(agent.pids_refused().await.ok(), Some(0));
}

/// A stand-in that names no sizes holds the ones an unconfigured link holds.
#[test]
fn an_agent_that_names_no_sizes_holds_the_unconfigured_ones() {
    let sizes = ProcessesOnly.sizes();
    assert_eq!(sizes, af_guest_wire::Sizes::DEFAULT);
    assert_eq!(sizes.max_read_bytes, af_guest_wire::MAX_READ_BYTES);
    assert_eq!(sizes.edge_bytes, af_guest_wire::EDGE_BYTES);
}
