use std::path::PathBuf;

use super::{TOOLBOX_PREFIX, TOOLBOX_SUFFIX, Toolbox, ToolboxHome, image_name};

#[test]
fn an_image_is_published_under_its_digest() {
    let name = image_name("abc123");

    assert_eq!(name, "toolbox-abc123.erofs");
    assert!(name.starts_with(TOOLBOX_PREFIX) && name.ends_with(TOOLBOX_SUFFIX));
}

#[test]
fn an_adopted_root_is_used_as_given() {
    let toolbox = Toolbox::at(PathBuf::from("/srv/root"), "abc".to_owned());

    assert_eq!(toolbox.root(), PathBuf::from("/srv/root"));
    assert_eq!(toolbox.digest(), "abc");
}

/// A root on an ordinary file system is no loop device, so it has no drive to
/// hand a guest: asked for its device, it is refused naming where it is
/// mounted from.
#[cfg(target_os = "linux")]
#[test]
#[expect(clippy::unwrap_used, reason = "test setup and assertions")]
fn a_root_that_is_no_loop_device_is_refused_when_its_device_is_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let toolbox = Toolbox::at(dir.path().to_owned(), "abc".to_owned());

    let refused = toolbox.device().unwrap_err();

    let cause = std::error::Error::source(&refused).map(ToString::to_string);
    let cause = cause.unwrap();
    assert!(
        cause.starts_with(&*dir.path().display().to_string()),
        "{cause}"
    );
    assert!(cause.ends_with(", which is no loop device"), "{cause}");
}

/// Verification reads the image through one descriptor and refuses before any
/// loop device or mount is needed, so these run unprivileged.
#[cfg(target_os = "linux")]
mod refusals {
    #![expect(
        clippy::unwrap_used,
        reason = "test module: a failed precondition should fail the test loudly"
    )]

    use std::fs;
    use std::os::unix::fs::symlink;

    use crate::error::ToolboxRefusal;
    use crate::toolbox::Toolbox;
    use crate::toolbox::testing::Signer;
    use crate::workspace_disk::Caching;

    const IMAGE: &[u8] = b"an image";

    fn refusal(image: &std::path::Path) -> Option<ToolboxRefusal> {
        let mounts = tempfile::tempdir().unwrap();
        let manifest = Signer::new().manifest(IMAGE);
        let refused = Toolbox::verify_now(&manifest, image, mounts.path()).err()?;
        refused.toolbox_refusal()
    }

    #[test]
    fn should_refuse_a_link_a_directory_a_pipe_a_wrong_length_or_wrong_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::write(&real, IMAGE).unwrap();
        let link = dir.path().join("link");
        symlink(&real, &link).unwrap();
        let pipe = dir.path().join("pipe");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &pipe,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let long = dir.path().join("long");
        fs::write(&long, b"an image!").unwrap();
        let other = dir.path().join("other");
        fs::write(&other, b"an imagE").unwrap();

        assert_eq!(refusal(&link), Some(ToolboxRefusal::NotAFile));
        assert_eq!(refusal(dir.path()), Some(ToolboxRefusal::NotAFile));
        assert_eq!(refusal(&pipe), Some(ToolboxRefusal::NotAFile));
        assert_eq!(refusal(&long), Some(ToolboxRefusal::Length));
        assert_eq!(refusal(&other), Some(ToolboxRefusal::Digest));
    }

    /// A path with nothing at it fails the verification as an input/output
    /// failure, not a refusal: no image was offered to judge.
    #[test]
    fn should_fail_without_refusing_an_image_that_is_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let mounts = tempfile::tempdir().unwrap();
        let manifest = Signer::new().manifest(IMAGE);

        let failed = Toolbox::verify_now(&manifest, &dir.path().join("absent"), mounts.path());

        assert_eq!(failed.unwrap_err().toolbox_refusal(), None);
    }

    /// A descriptor that cannot be read fails its hash: nothing unread is
    /// ever called hashed.
    #[test]
    fn should_fail_a_hash_it_cannot_read() {
        let dir = tempfile::tempdir().unwrap();
        let written = fs::File::create(dir.path().join("write-only")).unwrap();

        crate::toolbox::verify::sha256_of(&written).unwrap_err();
    }

    /// A buffered device verifies its toolbox, and the verification names the
    /// caching it took.
    #[test]
    fn test_toolbox_buffered_fallback_is_logged() {
        let capture = af_core::test_util::trace::Capture::install();
        let toolbox = Toolbox::at(
            std::path::PathBuf::from("/mounts/digest"),
            "digest".to_owned(),
        );

        let verified =
            crate::toolbox::verify::logged("digest", Ok((toolbox, Some(Caching::Buffered))));

        assert_eq!(
            verified.unwrap().root(),
            std::path::Path::new("/mounts/digest")
        );
        assert_eq!(
            capture
                .only("sandbox_toolbox_verify_completed")
                .field("caching"),
            Some("buffered")
        );
    }
}

/// A home opened makes its three sibling directories, and opening it again
/// keeps them; one taken as it stands makes nothing.
#[test]
fn a_toolbox_home_opens_its_three_directories() {
    let Ok(dir) = tempfile::tempdir() else {
        unreachable!("a temporary directory")
    };
    let root = dir.path().join("toolbox");

    let taken = ToolboxHome::at(root.clone());
    let made = taken.incoming().exists();
    let opened = ToolboxHome::open(root.clone()).map(|home| home == taken);
    let again = ToolboxHome::open(root.clone()).is_ok();

    assert!(!made, "taking a home as it stands makes nothing");
    assert!(matches!(opened, Ok(true)), "{opened:?}");
    assert!(again, "an opened home opens again");
    for directory in [taken.incoming(), taken.images(), taken.mounts()] {
        assert_eq!(directory.parent(), Some(root.as_path()));
        assert!(directory.is_dir(), "{}", directory.display());
    }
}

/// A home whose root would sit under a file is refused with the host's own
/// reason, and nothing of it is made: the runner stops at boot rather than
/// staging a toolbox nowhere.
#[test]
fn a_toolbox_home_under_a_file_cannot_open() {
    let Ok(file) = tempfile::NamedTempFile::new() else {
        unreachable!("a temporary file")
    };
    let root = file.path().join("toolbox");

    let refused = ToolboxHome::open(root.clone());

    assert!(
        matches!(&refused, Err(error) if error.kind() == std::io::ErrorKind::NotADirectory),
        "{refused:?}"
    );
    assert!(!root.exists(), "no directory of the home is made");
}
