//! A write through a shared mapping, on a real microVM, is saved by the next
//! quiesce, whichever way the tenant holds the file.
//!
//! The tenant writes a page through `MAP_SHARED` before one quiesce and writes
//! the same page again after it. A page still dirty would take no fault on
//! the second write and move no file time, and the walk trusts an entry
//! whose stat fields did not move; the quiesce writes the workspace back first,
//! so the second write faults. The kernel sends no event for a write through
//! a mapping either, so a quiesce that reads only what was touched reads each
//! file a tenant holds mapped or open again, at that quiesce and the next:
//!
//! ```text
//!   held      mapped and open across both quiesces
//!   unmapped  mapped, its descriptor closed, before the first quiesce; written
//!             and unmapped between the two: nothing holds it at the second
//!   open      open across both quiesces, with no mapping at either: mapped,
//!             written and unmapped between the two
//! ```
//!
//! Each trial passes when the second quiesce's export carries the new bytes,
//! and when that quiesce read fewer entries than the workspace holds: it read
//! what was touched, not everything.

use std::time::{Duration, Instant};

use af_guest_wire::protocol::QuiesceWalked;
use afr_engine::Engine as _;
use afr_guest_client::GuestAgent;
use bytes::Bytes;
use libtest_mimic::Failed;

use crate::lane::{Lane, id_of, isolated};
use crate::run::{expect, run, runtime, shell};
use crate::trials::Body;

/// Files nothing touches, so a quiesce that reads every entry reads more than
/// this many and one that reads what was touched reads far fewer.
pub(crate) const UNTOUCHED: u64 = 300;
/// Makes the untouched files.
pub(crate) const SEED: &str = "mkdir -p /workspace/seed && cd /workspace/seed && \
     for i in $(seq 300); do echo untouched > f$i; done";
/// A detached tenant that writes a page of `mapped` and holds it the way
/// its first argument says, says `ready`, waits for `go`, writes the same
/// page through a mapping, says `done` and sleeps on. It maps through the C
/// library, since Python's own mapping keeps a descriptor of its own. The
/// starting shell waits for `ready`: the guest agent ends a leader's group
/// the moment the leader exits, and a leader that exited at once killed the
/// tenant before `setsid` took it out of the group.
const MAPPER: &str = "
import ctypes, os, sys, time
libc = ctypes.CDLL(None, use_errno=True)
libc.mmap.restype = ctypes.c_void_p
libc.mmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_long]
libc.munmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
def mapped(fd):
    at = libc.mmap(None, 4096, 3, 1, fd, 0)
    assert at != ctypes.c_void_p(-1).value, os.strerror(ctypes.get_errno())
    return at
held = sys.argv[1]
with open('/workspace/mapped', 'wb') as f:
    f.write(b'a' * 4096)
fd = os.open('/workspace/mapped', os.O_RDWR)
at = None if held == 'open' else mapped(fd)
if at is not None:
    ctypes.memmove(at, b'before', 6)
if held == 'unmapped':
    os.close(fd)
open('/workspace/ready', 'w').close()
while not os.path.exists('/workspace/go'):
    time.sleep(0.01)
if at is None:
    at = mapped(fd)
ctypes.memmove(at, b'after!', 6)
if held != 'held':
    libc.munmap(at, 4096)
open('/workspace/done', 'w').close()
time.sleep(600)
";
/// The bytes the second write puts through the mapping.
const AFTER: &[u8] = b"after!";
/// Past a tick of the coarse clock file times come from, so the first quiesce's
/// tick falls after the first write and the racy-clean guard cannot be what
/// saves the second.
const PAST_A_TICK: Duration = Duration::from_millis(50);
/// How long the tenant has to say each step.
const STEP_WITHIN: Duration = Duration::from_secs(10);

/// The trials, by the names the lane reports them under.
pub(crate) const TRIALS: &[(&str, Body)] = &[
    (
        "test_a_shared_mapping_write_is_saved_by_the_next_save",
        |lane| saved_by_the_next_save(lane, "held"),
    ),
    (
        "test_a_write_through_a_mapping_dropped_before_the_save_is_saved",
        |lane| saved_by_the_next_save(lane, "unmapped"),
    ),
    (
        "test_a_write_through_a_mapping_of_a_file_held_open_is_saved",
        |lane| saved_by_the_next_save(lane, "open"),
    ),
];

/// The second quiesce, against the first's committed generation, exports the
/// page the tenant wrote through its mapping after the first, having read
/// only what was touched.
fn saved_by_the_next_save(lane: &Lane, held: &str) -> Result<(), Failed> {
    let id = id_of(&format!("quiesce-mapping-{held}"));
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let sandbox = engine.prepare(isolated(&engine, &id)?).await?;
        let agent = sandbox.agent();
        let observed = mapped_twice(agent, held).await;
        sandbox.destroy().await?;
        let (second, stream) = observed?;
        expect(second.delta, "the second quiesce reads against the first")?;
        expect(
            second.entries < UNTOUCHED,
            format!(
                "the second quiesce read {} entries: every one, not what was touched",
                second.entries
            ),
        )?;
        expect(
            stream.windows(AFTER.len()).any(|window| window == AFTER),
            "the next save holds the write through the mapping",
        )
    })
}

/// Quiesces once after the first mapped write and once after the second, and
/// gives the second quiesce's answer and export.
async fn mapped_twice(
    agent: &dyn GuestAgent,
    held: &str,
) -> Result<(QuiesceWalked, Vec<u8>), Failed> {
    run(agent, shell(SEED)).await?;
    let start = format!(
        "setsid python3 -c \"$1\" {held} >/dev/null 2>&1 </dev/null & \
         until [ -e /workspace/ready ]; do sleep 0.02; done"
    );
    let _mapper = agent
        .spawn(&shell(&start).arg("sh").arg(MAPPER).daemon())
        .await?;
    said(agent, "ready").await?;
    tokio::time::sleep(PAST_A_TICK).await;
    let (first, _whole) = quiesce(agent, None).await?;
    agent.quiesce_release(first.quiesce, Some("g1")).await?;
    agent.write_file("go", Bytes::new()).await?;
    said(agent, "done").await?;
    quiesce(agent, Some("g1")).await
}

/// One quiesce as a save takes it: the tenant frozen for the walk alone.
pub(crate) async fn quiesce(
    agent: &dyn GuestAgent,
    parent: Option<&str>,
) -> Result<(QuiesceWalked, Vec<u8>), Failed> {
    agent.freeze_tenant().await?;
    let mut stream = Vec::new();
    let walked = agent.quiesce_walk(parent, &mut stream).await;
    agent.thaw_tenant().await?;
    Ok((walked?, stream))
}

/// Waits until the tenant has made the file `name`.
async fn said(agent: &dyn GuestAgent, name: &str) -> Result<(), Failed> {
    let deadline = Instant::now() + STEP_WITHIN;
    while Instant::now() < deadline {
        if agent.read_file(name, 0).await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(format!("the tenant never said {name}").into())
}
