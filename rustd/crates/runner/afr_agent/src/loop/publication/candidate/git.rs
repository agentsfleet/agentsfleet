//! The toolbox's own `git`, run in the sandbox over a checkout nobody trusts.
//!
//! The fleet writes everything in its checkout, `.git` included: a setting
//! there can name a program for Git to run (a filter, a hook, a file-system
//! monitor), another work tree or another object store. So no call here opens
//! that repository. Each opens a bare one of our own, made for this reading in
//! a scratch folder beside the checkout, with no setting, hook or attribute in
//! it. The checkout lends it only data: its files, its objects, its index and
//! its own list of ignored names. What a reading writes goes to the checkout's
//! own objects, because the tree it makes is the one the next publication is
//! compared with, after the scratch folder is gone.

use af_guest_wire::protocol::ImportEntryKind;
use af_guest_wire::tree::{TarStreamItem, feed_tar_stream};
use af_guest_wire::{Ending, Stream};
use afr_guest_client::{GuestAgent, ProcessEvent, Spawn};
use bytes::Bytes;
use guffbolt::ToolOutput;
use tokio::io::AsyncReadExt as _;
use tokio_util::sync::CancellationToken;

use crate::harness::publication::{interrupted, left_running, lost, refusal::Refusal, unavailable};

/// The scratch folder, at the workspace's root. No GitHub repository's name
/// holds a `+`, so it is never a checkout.
const SCRATCH: &str = ".agentsfleet+publication";
/// The scratch folder as a process in the checkout names it.
const FROM_CHECKOUT: &str = "../.agentsfleet+publication";
/// The checkout's own index, read only to learn what the fleet staged.
const STAGED_INDEX: &str = ".git/index";
/// Where a checkout keeps its objects.
const OBJECTS: &str = ".git/objects";
/// Where it names other folders it reads objects from.
const ALTERNATES: &str = ".git/objects/info/alternates";
/// What every call is told before its own arguments: take no lock it can do
/// without, run no hook and no monitor, and read modes, links and line ends
/// from the files and the repository's attributes alone.
const ALWAYS: [&str; 17] = [
    "--no-optional-locks",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.fileMode=true",
    "-c",
    "core.symlinks=true",
    "-c",
    "core.ignoreCase=false",
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.safecrlf=false",
    "-c",
    "core.excludesFile=.git/info/exclude",
];
/// A list goes in and an answer comes out through files, so neither is cut by
/// what a process's reader holds. The script is fixed; `"$@"` is only Git's
/// arguments.
const THROUGH_FILES: &str = r#"exec git "$@" <"$LIST" >"$ANSWER""#;
/// The names of those files, in the scratch folder.
const LIST: &str = "list";
const ANSWER: &str = "answer";
/// How much one read of an answer takes.
const PIPE_BYTES: usize = 64 * 1024;
/// More than a tar stream adds around one file: its header blocks and its end.
const TAR_BYTES: usize = 64 * 1024;
/// How a line that says why Git refused starts.
const REASONS: [&str; 2] = ["error: ", "fatal: "];

/// The longest answer the runner takes, and what a longer one means.
#[derive(Clone, Copy)]
pub(super) struct Bound {
    pub(super) bytes: usize,
    pub(super) past: fn(usize) -> Refusal,
}

/// Whose index a call reads.
#[derive(Clone, Copy)]
pub(super) enum Index {
    /// Ours, filled from the base tree.
    Ours,
    /// What the fleet staged.
    Staged,
}

/// One checkout, and how Git is run over it.
pub(super) struct Checkout<'a> {
    pub(super) agent: &'a dyn GuestAgent,
    /// The checkout's folder, at the workspace's root.
    pub(super) repository: &'a str,
    pub(super) stop: &'a CancellationToken,
}

impl Checkout<'_> {
    /// Makes the empty repository every later call opens, over a checkout that
    /// keeps its own objects.
    pub(super) async fn open(&self) -> Result<(), ToolOutput> {
        self.clear().await?;
        match self.agent.read_file(&self.inside(ALTERNATES), 1).await {
            Err(absent) if absent.is_not_found() => {}
            Err(failure) if !failure.is_path_refused() => return Err(unavailable(failure)),
            _elsewhere => return Err(Refusal::BorrowedObjects.into()),
        }
        let made = environment(Spawn::program("git")).args([
            "init",
            "--quiet",
            "--bare",
            "--template=",
            "--object-format=sha1",
            SCRATCH,
        ]);
        self.run(made).await.map(drop)
    }

    /// Removes the scratch folder and all in it.
    pub(super) async fn clear(&self) -> Result<(), ToolOutput> {
        let gone = Spawn::program("rm").args(["-rf", "--", SCRATCH]);
        self.run(gone).await.map(drop)
    }

    /// Runs one command over our index and answers the little it prints.
    pub(super) async fn git(&self, args: &[&str]) -> Result<Vec<u8>, ToolOutput> {
        let command = self
            .over(Spawn::program("git"), Index::Ours)
            .args(ALWAYS)
            .args(args.iter().copied());
        self.run(command).await
    }

    /// Hands one command `list` and answers all it says, however long, up to
    /// `bound`.
    pub(super) async fn ask(
        &self,
        index: Index,
        args: &[&str],
        list: Vec<u8>,
        bound: Bound,
    ) -> Result<Vec<u8>, ToolOutput> {
        self.agent
            .write_file(&format!("{SCRATCH}/{LIST}"), Bytes::from(list))
            .await
            .map_err(unavailable)?;
        let command = self
            .over(Spawn::program("/bin/sh"), index)
            .env("LIST", format!("{FROM_CHECKOUT}/{LIST}"))
            .env("ANSWER", format!("{FROM_CHECKOUT}/{ANSWER}"))
            .args(["-c", THROUGH_FILES, "git"])
            .args(ALWAYS)
            .args(args.iter().copied());
        self.run(command).await?;
        self.answer(bound).await
    }

    /// Whether the checkout holds an empty folder at `path`. A sandbox that
    /// does not answer says nothing of the folder, so it is no answer here.
    pub(super) async fn is_empty_folder(&self, path: &str) -> Result<bool, ToolOutput> {
        match self.agent.list_dir(&self.inside(path)).await {
            Ok(listing) => Ok(listing.entries.is_empty()),
            Err(failure)
                if failure.is_not_found()
                    || failure.is_path_refused()
                    || failure.is_wrong_kind() =>
            {
                Ok(false)
            }
            Err(failure) => Err(unavailable(failure)),
        }
    }

    fn inside(&self, path: &str) -> String {
        format!("{}/{path}", self.repository)
    }

    /// `command` in the checkout, over our repository and `index`.
    fn over(&self, command: Spawn, index: Index) -> Spawn {
        let index = match index {
            Index::Ours => format!("{FROM_CHECKOUT}/index"),
            Index::Staged => STAGED_INDEX.to_owned(),
        };
        environment(command)
            .cwd(self.repository)
            .env("GIT_DIR", FROM_CHECKOUT)
            .env("GIT_WORK_TREE", ".")
            .env("GIT_OBJECT_DIRECTORY", OBJECTS)
            .env("GIT_INDEX_FILE", index)
    }

    /// Runs `command` to its end and answers what it printed.
    async fn run(&self, command: Spawn) -> Result<Vec<u8>, ToolOutput> {
        if self.stop.is_cancelled() {
            return Err(interrupted());
        }
        let mut process = self.agent.spawn(&command).await.map_err(unavailable)?;
        tokio::select! {
            biased;
            () = self.stop.cancelled() => {
                if let Err(failure) = self.agent.kill(process.id).await {
                    left_running(failure.code().as_str(), &failure.wire_message());
                }
                return Err(interrupted());
            }
            () = process.events.finished() => {}
        }
        let (mut printed, mut said, mut whole) = (Vec::new(), Vec::new(), true);
        for event in process.events.take_ready().0 {
            match event {
                ProcessEvent::Output {
                    stream: Stream::Stdout,
                    data,
                } => printed.extend_from_slice(&data),
                ProcessEvent::Output { data, .. } => said.extend_from_slice(&data),
                ProcessEvent::Omitted { .. } => whole = false,
                ProcessEvent::Ended {
                    ending,
                    output_abandoned,
                } => {
                    whole &= !output_abandoned;
                    return ended(ending, whole, &said)
                        .map(|()| printed)
                        .map_err(Into::into);
                }
            }
        }
        Err(lost())
    }

    /// Reads the answer file out of the sandbox: whole, or not at all.
    async fn answer(&self, bound: Bound) -> Result<Vec<u8>, ToolOutput> {
        let path = format!("{SCRATCH}/{ANSWER}");
        let (mut into, from) = tokio::io::duplex(PIPE_BYTES);
        let sent = async move {
            let sent = self.agent.export(&[&path], &mut into).await;
            drop(into);
            sent
        };
        let most = u64::try_from(bound.bytes.saturating_add(TAR_BYTES)).unwrap_or(u64::MAX);
        let read = async move {
            let mut packed = Vec::new();
            // Past the bound the pipe hangs up, which ends the export. What
            // was read says how long the file is, and a file that did not
            // arrive whole is refused by that length.
            let _read = from.take(most).read_to_end(&mut packed).await;
            packed
        };
        let (sent, packed) = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Err(interrupted()),
            both = async { tokio::join!(sent, read) } => both,
        };
        match (unpacked(&packed, bound), sent) {
            (Err(Refusal::Incomplete), Err(lost)) => Err(unavailable(lost)),
            (answer, _sent) => answer.map_err(Into::into),
        }
    }
}

/// `command` reading no configuration, replacement or attribute of the
/// sandbox's own, and fetching nothing a partial clone left out.
fn environment(command: Spawn) -> Spawn {
    [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_ATTR_NOSYSTEM", "1"),
        ("GIT_NO_REPLACE_OBJECTS", "1"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("LC_ALL", "C"),
    ]
    .into_iter()
    .fold(command, |command, (key, value)| command.env(key, value))
}

/// What a command's ending means for the reading.
fn ended(ending: Ending, whole: bool, said: &[u8]) -> Result<(), Refusal> {
    match ending {
        Ending::Exited(0) if whole => Ok(()),
        Ending::Exited(0) => Err(Refusal::Incomplete),
        Ending::Exited(_) => Err(Refusal::Git(reason(said))),
        Ending::OutOfMemory => Err(Refusal::Killed("the sandbox ran out of memory")),
        Ending::Signaled(_) | Ending::TimedOut | Ending::Interrupted => {
            Err(Refusal::Killed("something in the sandbox ended it"))
        }
    }
}

/// The first reason Git gave, as the end of a sentence.
fn reason(said: &[u8]) -> String {
    let said = String::from_utf8_lossy(said);
    said.lines()
        .find_map(|line| REASONS.iter().find_map(|start| line.strip_prefix(start)))
        .map_or("it gave no reason", |line| line.trim_end_matches('.'))
        .to_owned()
}

/// The one file a tar stream holds, whose length the stream itself says.
fn unpacked(packed: &[u8], bound: Bound) -> Result<Vec<u8>, Refusal> {
    let (mut content, mut length) = (Vec::new(), None);
    let read = feed_tar_stream(packed, PIPE_BYTES, |item| {
        match item {
            TarStreamItem::Entry {
                entry: ImportEntryKind::File { size },
                ..
            } => {
                let size = usize::try_from(size).unwrap_or(usize::MAX);
                length = Some(size);
                if size > bound.bytes {
                    return Err(af_guest_wire::error::not_a_file());
                }
            }
            TarStreamItem::Entry { .. } => return Err(af_guest_wire::error::not_a_file()),
            TarStreamItem::Chunk(data) => content.extend_from_slice(&data),
            // A run of zeros travels as its length alone.
            TarStreamItem::Hole(zeros) => {
                let zeros = usize::try_from(zeros).unwrap_or(usize::MAX);
                content.resize(content.len().saturating_add(zeros), 0);
            }
        }
        Ok(())
    });
    match length {
        Some(size) if size > bound.bytes => Err((bound.past)(size)),
        Some(size) if read.is_ok() && content.len() == size => Ok(content),
        _cut => Err(Refusal::Incomplete),
    }
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
