//! What each failure says about itself, which of them are the seam's own,
//! and the code each is logged under.
#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;

use af_core::error_code::{
    Coded, ErrorCode, INTERNAL_OPERATION_FAILED, RUN_CHECKPOINT_INCOMPATIBLE,
};
use afr_engine::EngineFailure;

use super::{Error, ToolboxRefusal, program, toolbox_refused, toolbox_unreadable};

/// A failure of the seam's, under a code of its own, so a test tells it from
/// the registry's internal one.
#[derive(Debug, thiserror::Error)]
#[error("the checkpoint will not restore here")]
struct Incompatible;

impl Coded for Incompatible {
    fn code(&self) -> ErrorCode {
        RUN_CHECKPOINT_INCOMPATIBLE
    }

    fn told(&self) -> String {
        self.to_string()
    }
}

impl EngineFailure for Incompatible {
    fn seam(&self) -> Option<&afr_engine::Error> {
        None
    }
}

/// Every failure this crate raises on its own says its sentence and is logged
/// under the registry's internal code; none of them is the seam's.
#[tokio::test]
async fn test_each_failure_keeps_its_sentence_and_its_internal_code() {
    let ended = tokio::spawn(std::future::pending::<()>());
    ended.abort();
    let joined = ended.await.unwrap_err();
    let failures = [
        (
            Error::from(io::Error::from(io::ErrorKind::NotFound)),
            "an input/output call failed",
            None,
        ),
        (
            toolbox_refused(ToolboxRefusal::Digest, "the image differs"),
            "the toolbox release was refused (digest_mismatch): the image differs",
            Some(ToolboxRefusal::Digest),
        ),
        (
            toolbox_unreadable(ToolboxRefusal::Manifest, "the manifest")(io::Error::other("bad")),
            "the toolbox release was refused (manifest_invalid): the manifest could not be read",
            Some(ToolboxRefusal::Manifest),
        ),
        (
            program(
                "mke2fs",
                ExitStatus::from_raw(3 << 8),
                "no space".to_owned(),
            ),
            "mke2fs exited with exit status: 3: no space",
            None,
        ),
        (Error::from(joined), "a task did not finish", None),
        #[cfg(target_os = "linux")]
        (
            Error::from(rustix::io::Errno::PERM),
            "a system call was refused",
            None,
        ),
    ];

    for (failure, sentence, refusal) in failures {
        assert_eq!(failure.detail(), sentence);
        assert_eq!(failure.code(), INTERNAL_OPERATION_FAILED, "{sentence}");
        assert_eq!(failure.toolbox_refusal(), refusal, "{sentence}");
        assert!(failure.seam().is_none(), "{sentence}");
        assert!(EngineFailure::seam(&failure).is_none(), "{sentence}");
    }
}

/// A refusal in the seam's words is carried as itself: its sentence, its
/// code and the mechanism it names are the seam's, and it crosses the seam
/// again as the failure it was.
#[test]
fn test_a_seam_refusal_keeps_its_own_sentence_and_code() {
    let missing = Error::from(afr_engine::error::refused("loop"));
    let incompatible = Error::from(afr_engine::Error::engine(Incompatible));

    assert_eq!(
        missing.detail(),
        "this host cannot build a sandbox: loop is unavailable"
    );
    assert_eq!(missing.code(), INTERNAL_OPERATION_FAILED);
    assert_eq!(
        incompatible.code(),
        RUN_CHECKPOINT_INCOMPATIBLE,
        "the carried failure's own code"
    );
    assert_eq!(
        missing
            .seam()
            .and_then(afr_engine::Error::missing_mechanism),
        Some("loop")
    );
    assert_eq!(missing.toolbox_refusal(), None);
    let crossed = afr_engine::Error::from(missing);
    assert_eq!(crossed.missing_mechanism(), Some("loop"));
}
