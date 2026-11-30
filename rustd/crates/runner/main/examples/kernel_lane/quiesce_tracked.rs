//! A quiesce that reads only what was touched, on a real microVM, saves what a
//! quiesce that reads every entry saves.
//!
//! ```text
//!   quiesce 1, every entry        committed as g1
//!   the tenant changes the workspace: writes, cuts, modes, moves, removals,
//!     a directory replaced under its own name, names added to one file
//!   quiesce 2 against g1          only what the guest's kernel reported
//!   quiesce 3 against nothing     every entry, the same frozen workspace
//!   g1 with quiesce 2's delta applied  ==  quiesce 3
//! ```
//!
//! The three exports are unpacked by the guest agent itself, and compared
//! inside the guest, by path, kind, mode and content.

use std::io::Cursor;

use afr_engine::Engine as _;
use afr_guest_client::GuestAgent;
use libtest_mimic::Failed;

use crate::lane::{Lane, id_of, isolated};
use crate::quiesce_mapping::{SEED, UNTOUCHED, quiesce};
use crate::run::{expect, run, runtime, shell};
use crate::trials::Body;

/// What the first quiesce saves beside the untouched files.
const BEFORE: &str = "cd /workspace && mkdir -p src/deep build/old keep && \
     echo one > src/a && echo one > src/deep/b && echo one > build/old/c && \
     echo one > build/kept && echo one > keep/first && ln keep/first keep/second && \
     echo one > was_file && mkdir was_directory && echo one > was_directory/inside && \
     echo one > moved && echo one > mode && echo one > cut && ln -s src/a link";
/// Every kind of change a save tracks, made by the tenant between the quiesces.
const CHANGES: &str = "cd /workspace && \
     echo two > src/a && echo more >> src/deep/b && : > cut && chmod 600 mode && \
     mv moved src/landed && mv src/deep src/deeper && \
     rm -r build && mkdir -p build/new && echo two > build/kept && echo two > build/new/d && \
     echo two > keep/second && ln keep/first keep/third && rm keep/first && \
     rm was_file && mkdir was_file && echo two > was_file/inside && \
     rm -r was_directory && echo two > was_directory && \
     ln -sfn src/landed link && mkdir -p fresh/tree && echo two > fresh/tree/e && \
     echo gone > made_and_removed && rm made_and_removed";
/// Applies the delta in `$2` to the tree in `$1`, less the paths in `$4`,
/// and says `same` when that is the tree in `$3`, by path, kind, mode and
/// content; otherwise the paths that differ.
const COMPARE: &str = "
import hashlib, json, os, shutil, sys
chain, delta, whole, removed = sys.argv[1], sys.argv[2], sys.argv[3], json.loads(sys.argv[4])
def plain_directory(path):
    return os.path.isdir(path) and not os.path.islink(path)
def drop(path):
    shutil.rmtree(path) if plain_directory(path) else os.unlink(path)
for path in removed:
    drop(os.path.join(chain, path))
for at, directories, files in os.walk(delta):
    for name in directories + files:
        source = os.path.join(at, name)
        target = os.path.join(chain, os.path.relpath(source, delta))
        if plain_directory(source):
            if os.path.lexists(target) and not plain_directory(target):
                os.unlink(target)
            os.makedirs(target, exist_ok=True)
            continue
        if os.path.lexists(target):
            drop(target)
        if os.path.islink(source):
            os.symlink(os.readlink(source), target)
        else:
            shutil.copy2(source, target)
def shape(root):
    found = {}
    for at, directories, files in os.walk(root):
        for name in directories + files:
            path = os.path.join(at, name)
            key = os.path.relpath(path, root)
            if os.path.islink(path):
                found[key] = ('link', os.readlink(path))
            elif os.path.isdir(path):
                found[key] = ('directory',)
            else:
                with open(path, 'rb') as file:
                    digest = hashlib.sha256(file.read()).hexdigest()
                found[key] = ('file', os.stat(path).st_mode & 0o777, digest)
    return found
ours, theirs = shape(chain), shape(whole)
differ = sorted(key for key in set(ours) | set(theirs) if ours.get(key) != theirs.get(key))
print('same' if not differ else 'differ: ' + ' '.join(differ))
";
/// Where the guest unpacks the three exports, inside the workspace, after
/// the last quiesce.
const CHECK: &str = ".check";

/// The trial, by the name the lane reports it under.
pub(crate) const TRIALS: &[(&str, Body)] = &[(
    "test_a_save_of_what_was_touched_holds_what_a_save_of_every_entry_holds",
    tracked_equals_whole,
)];

/// The delta a tracked quiesce exports, applied to the generation it was read
/// against, is the tree a quiesce of every entry exports of the same workspace.
fn tracked_equals_whole(lane: &Lane) -> Result<(), Failed> {
    let id = id_of("quiesce-tracked");
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let sandbox = engine.prepare(isolated(&engine, &id)?).await?;
        let compared = compared(sandbox.agent()).await;
        sandbox.destroy().await?;
        let (entries, said) = compared?;
        expect(
            entries < UNTOUCHED,
            format!("the second quiesce read {entries} entries: every one, not what was touched"),
        )?;
        expect(
            said == "same",
            format!("the tracked save and the whole save hold different trees: {said}"),
        )
    })
}

/// The entries the tracked quiesce read, and what the guest says of the two
/// trees.
async fn compared(agent: &dyn GuestAgent) -> Result<(u64, String), Failed> {
    run(agent, shell(SEED)).await?;
    run(agent, shell(BEFORE)).await?;
    let (first, base) = quiesce(agent, None).await?;
    agent.quiesce_release(first.quiesce, Some("g1")).await?;
    let changed = run(agent, shell(CHANGES)).await?;
    expect(
        changed.output.trim().is_empty(),
        format!("the tenant's changes failed: {}", changed.output),
    )?;
    agent.freeze_tenant().await?;
    let mut delta = Vec::new();
    let tracked = agent.quiesce_walk(Some("g1"), &mut delta).await;
    let mut whole = Vec::new();
    let every = agent.quiesce_walk(None, &mut whole).await;
    agent.thaw_tenant().await?;
    let (tracked, _every) = (tracked?, every?);
    expect(tracked.delta, "the second quiesce reads against the first")?;
    for (name, stream) in [("chain", base), ("delta", delta), ("whole", whole)] {
        agent
            .import(&format!("{CHECK}/{name}"), &mut Cursor::new(stream))
            .await?;
    }
    let removed = serde_json::to_string(&tracked.removed)?;
    let compare = shell("cd /workspace/.check && python3 -c \"$1\" chain delta whole \"$2\"")
        .arg("sh")
        .arg(COMPARE)
        .arg(removed);
    let said = run(agent, compare).await?.output.trim().to_owned();
    Ok((tracked.entries, said))
}
