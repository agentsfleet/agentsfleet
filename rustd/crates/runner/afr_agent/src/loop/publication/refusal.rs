//! Why a workspace's change cannot be published, as the fleet reads it: one
//! sentence that names the file. A value a call answers with, never a failure
//! the crate raises, so it holds no cause.

use std::fmt;

use af_wire::protocol::MESSAGE_BYTES_MAX;
use afr_tools::ToolErrorCode;
use guffbolt::ToolOutput;

/// A size as it is told, rounded up so a change past the most never reads as
/// one that fits.
struct Mebibytes(usize);

impl fmt::Display for Mebibytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} MiB", self.0.div_ceil(1024 * 1024))
    }
}

/// What stands between a workspace and its publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The path is, or was, a submodule, or a submodule's folder holds files.
    Submodule(String),
    /// The path is, or was, a symbolic link.
    Link(String),
    /// The path is, or was, an executable file.
    Executable(String),
    /// The path sets submodules up.
    SubmoduleSettings(String),
    /// The path's name is one GitHub or the daemon does not take.
    Name(String),
    /// The path was a file and became a folder, or the reverse, in one change.
    FileAndFolder(String),
    /// The path is missing only because the checkout leaves it out.
    LeftOut(String),
    /// The change takes `bytes`, more than one publication carries; its largest
    /// file and that file's size, once the files were measured.
    TooLarge {
        bytes: usize,
        largest: Option<(String, usize)>,
    },
    /// The repository has more folders than can be searched for submodules.
    TooManyFolders,
    /// The repository reads its objects from another folder.
    BorrowedObjects,
    /// Git refused, in its own words.
    Git(String),
    /// Git was ended from outside, by what is named.
    Killed(&'static str),
    /// Git's answer did not arrive whole.
    Incomplete,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Submodule(path) => write!(
                f,
                "{path:?} is a submodule, and a submodule cannot be changed, removed or filled with files in a publication."
            ),
            Self::Link(path) => write!(
                f,
                "{path:?} is a symbolic link, and only ordinary files can be added, changed or deleted."
            ),
            Self::Executable(path) => write!(
                f,
                "{path:?} is an executable file, and only files without the executable bit can be added, changed or deleted."
            ),
            Self::SubmoduleSettings(path) => write!(
                f,
                "{path:?} sets up submodules, and it cannot be added, changed or deleted in a publication."
            ),
            Self::Name(path) => write!(
                f,
                "{path:?} has a name that cannot be published: a name must be UTF-8 text without a backslash or a control character."
            ),
            Self::FileAndFolder(path) => write!(
                f,
                "{path:?} is a file on one side of the change and a folder on the other; publish its removal first, then what replaces it."
            ),
            Self::LeftOut(path) => write!(
                f,
                "{path:?} is in the repository but was left out of this checkout, so publishing would delete it; run `git sparse-checkout disable`, or restore the file."
            ),
            Self::TooLarge { bytes, largest } => {
                write!(
                    f,
                    "the change is {} once encoded, and one publication carries at most {}",
                    Mebibytes(*bytes),
                    Mebibytes(MESSAGE_BYTES_MAX)
                )?;
                match largest {
                    Some((path, size)) => {
                        write!(f, "; its largest file is {path:?}, {}.", Mebibytes(*size))
                    }
                    None => f.write_str("."),
                }
            }
            Self::TooManyFolders => f.write_str(
                "the repository has too many folders to search them all for submodules.",
            ),
            Self::BorrowedObjects => f.write_str(
                "the repository keeps its Git objects in another folder (.git/objects/info/alternates), so its files cannot be read safely; clone it whole.",
            ),
            Self::Git(said) => write!(f, "Git could not read the workspace: {said}."),
            Self::Killed(by) => write!(f, "Git did not finish reading the workspace: {by}."),
            Self::Incomplete => f.write_str(
                "part of Git's answer was lost on the way out of the sandbox; ask for the publication again.",
            ),
        }
    }
}

impl From<Refusal> for ToolOutput {
    fn from(refusal: Refusal) -> Self {
        let detail = format!("The change could not be published: {refusal}");
        Self::failed(ToolErrorCode::AgentsfleetdRefused, &detail)
    }
}
