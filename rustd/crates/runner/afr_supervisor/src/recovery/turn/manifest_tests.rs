//! A turn's manifest is read whole, in order and against its assigned root
//! before anything of it lands.

use super::*;

/// What a file restore sent and left behind.
struct Restored {
    result: Result<()>,
    sent: Vec<Action>,
    lander: Lander,
}

/// An id for each of `count` pages.
fn page_ids(count: usize) -> Vec<CheckpointOperationId> {
    (0..count)
        .map(|index| CheckpointOperationId(format!("019f0000-0000-7000-8000-{:012}", index + 200)))
        .collect()
}

/// Restores `pages`, each read under its own id, against `assigned`, or
/// against the pages' own manifest root when `assigned` is `None`.
async fn restore_pages(pages: Vec<CheckpointPage>, assigned: Option<String>) -> Checked<Restored> {
    let ids = page_ids(pages.len());
    let mut digests = Vec::with_capacity(pages.len());
    for (id, page) in ids.iter().zip(&pages) {
        digests.push((
            id.0.clone(),
            af_core::etag::sha256_hex(&serde_json::to_vec(page)?),
        ));
    }
    let digest = assigned.unwrap_or_else(|| {
        af_crypto::checkpoint_digest::manifest_root(
            digests
                .iter()
                .map(|(id, digest)| (id.as_str(), digest.as_str())),
        )
    });
    let served: BTreeMap<_, _> = ids.iter().map(|id| id.0.clone()).zip(pages).collect();
    let (plane, mut calls) = scripted(move |action| match action {
        Action::PageRead(TurnCheckpointPageRead { page_id, .. }) => served
            .get(&page_id.0)
            .cloned()
            .map(Response::PageRead)
            .ok_or_else(|| error::config("the restore read a page it was not assigned")),
        _ => Err(error::config("unexpected manifest request")),
    });
    let run = Uuid7::parse(ID)?;
    let transfers = Transfers::new()?;
    let native = NativeTurn::new(&plane, &run, 1, &transfers);
    let stop = CancellationToken::new();
    let mut session = TurnSession::new(&native, &scope(), reference(), pin(), &stop)?;
    let lander = Lander::on(&"a".repeat(64)).await;
    let reading = TurnReading {
        session: &mut session,
        chain: &[],
        pages: &ids,
        digest: &digest,
    };
    let result = land(
        reading,
        (run.clone(), 1),
        lander.environment(),
        lander.landing(),
    )
    .await
    .map(drop);
    Ok(Restored {
        result,
        sent: sent(&mut calls)?,
        lander,
    })
}

fn directory(path: &str) -> CheckpointEntry {
    CheckpointEntry::Directory {
        path: path.to_owned(),
    }
}

fn numbered(page_number: u32, entries: Vec<CheckpointEntry>) -> CheckpointPage {
    CheckpointPage {
        page_number,
        entries,
        history_objects: Vec::new(),
        cache_trimmed: false,
    }
}

#[tokio::test]
async fn a_file_restore_without_manifest_pages_reads_nothing() -> Checked {
    let restored = restore_pages(Vec::new(), None).await?;

    assert_eq!(
        test_support::detail(&restored.result),
        Some("file recovery has no complete manifest")
    );
    assert!(restored.sent.is_empty(), "no page is read");
    assert_eq!(std::fs::read_dir(restored.lander.workspace())?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn a_page_out_of_position_or_carrying_history_is_refused() -> Checked {
    let mut with_history = numbered(0, vec![directory("dir")]);
    with_history.history_objects = vec![ID.to_owned()];
    for (case, page) in [
        ("out of position", numbered(1, vec![directory("dir")])),
        ("carrying history", with_history),
    ] {
        let restored = restore_pages(vec![page], None).await?;

        assert_eq!(
            test_support::detail(&restored.result),
            Some("turn manifest page has invalid layout or size"),
            "{case}"
        );
        assert_eq!(restored.sent.len(), 1, "{case}: only the page is read");
        assert_eq!(std::fs::read_dir(restored.lander.workspace())?.count(), 0);
    }
    Ok(())
}

#[tokio::test]
async fn a_manifest_other_than_the_assigned_root_restores_nothing() -> Checked {
    let pages = vec![numbered(0, vec![directory("dir")])];
    let restored = restore_pages(pages.clone(), Some("e".repeat(64))).await?;

    assert_eq!(
        test_support::detail(&restored.result),
        Some("turn manifest differs from the assigned root")
    );
    assert_eq!(restored.sent.len(), 1);
    assert!(!restored.lander.workspace().join("dir").exists());

    // The same page under its own root restores its directory.
    let accepted = restore_pages(pages, None).await?;
    accepted.result?;
    assert!(accepted.lander.workspace().join("dir").is_dir());
    Ok(())
}

#[tokio::test]
async fn a_manifest_that_reorders_orphans_or_removes_a_path_restores_nothing() -> Checked {
    let orphan = CheckpointEntry::File(CheckpointFile {
        path: "dir/file".to_owned(),
        executable: false,
        size: 0,
        content: CheckpointContent::Chunked {
            objects: Vec::new(),
        },
        tier: af_wire::durable_task::CheckpointTier::Required,
    });
    let removal = CheckpointEntry::Remove {
        path: "gone".to_owned(),
    };
    for (case, pages, expected) in [
        (
            "paths out of order",
            vec![numbered(0, vec![directory("b"), directory("a")])],
            "turn manifest paths repeat or change order",
        ),
        (
            "a repeated path",
            vec![numbered(0, vec![directory("a"), directory("a")])],
            "turn manifest paths repeat or change order",
        ),
        (
            "out of order across pages",
            vec![
                numbered(0, vec![directory("b")]),
                numbered(1, vec![directory("a")]),
            ],
            "turn manifest paths repeat or change order",
        ),
        (
            "a file without its directory",
            vec![numbered(0, vec![orphan])],
            "turn manifest omitted a parent directory",
        ),
        (
            "an overlay removal",
            vec![numbered(0, vec![removal])],
            "turn manifest is not a full snapshot",
        ),
    ] {
        let restored = restore_pages(pages, None).await?;

        assert_eq!(
            test_support::detail(&restored.result),
            Some(expected),
            "{case}"
        );
        assert!(
            restored
                .sent
                .iter()
                .all(|action| matches!(action, Action::PageRead(_))),
            "{case}: nothing is authorized"
        );
        assert_eq!(
            std::fs::read_dir(restored.lander.workspace())?.count(),
            0,
            "{case}"
        );
    }
    Ok(())
}

/// Files that together name more bytes than any count holds are refused with
/// the manifest, before a directory or file lands.
#[tokio::test]
async fn a_manifest_naming_more_file_bytes_than_can_be_counted_restores_nothing() -> Checked {
    let unbounded = |path: &str| {
        CheckpointEntry::File(CheckpointFile {
            path: path.to_owned(),
            executable: false,
            size: u64::MAX,
            content: CheckpointContent::Chunked {
                objects: Vec::new(),
            },
            tier: af_wire::durable_task::CheckpointTier::Required,
        })
    };
    let pages = vec![numbered(0, vec![unbounded("first"), unbounded("second")])];

    let restored = restore_pages(pages, None).await?;

    assert_eq!(
        test_support::detail(&restored.result),
        Some("turn expanded size overflow")
    );
    assert_eq!(std::fs::read_dir(restored.lander.workspace())?.count(), 0);
    Ok(())
}

// Value: protects=whatever a chat saved comes back; fails_when=a file list
// longer than some total is refused only once a restore reads it; seam=66
// full pages, past the 64 that once ended a restore.
#[tokio::test]
async fn a_file_list_of_any_length_resolves() -> Checked {
    const PAGES: usize = 66;
    // A link's target is the longest text one entry holds, so few entries fill
    // a page: 126 of 4,000 bytes and their names.
    const LINKS: usize = 126;
    let entry = |number: usize| CheckpointEntry::Symlink {
        path: format!("link-{number:05}"),
        target: "x".repeat(4_000),
    };
    let ids = page_ids(PAGES);
    let mut served = BTreeMap::new();
    let mut digests = Vec::new();
    for (number, id) in ids.iter().enumerate() {
        let entries = (number * LINKS..(number + 1) * LINKS).map(entry).collect();
        let page = numbered(u32::try_from(number)?, entries);
        let encoded = serde_json::to_vec(&page)?;
        assert!(encoded.len() > af_wire::run::TURN_CHECKPOINT_PAGE_BYTES * 97 / 100);
        digests.push(af_core::etag::sha256_hex(&encoded));
        served.insert(id.0.clone(), page);
    }
    let named = ids.iter().map(|id| id.0.as_str());
    let digest =
        af_crypto::checkpoint_digest::manifest_root(named.zip(digests.iter().map(String::as_str)));
    let (plane, _calls) = scripted(move |action| match action {
        Action::PageRead(TurnCheckpointPageRead { page_id, .. }) => served
            .get(&page_id.0)
            .cloned()
            .map(Response::PageRead)
            .ok_or_else(|| error::config("the restore read a page it was not assigned")),
        _ => Err(error::config("unexpected manifest request")),
    });
    let run = Uuid7::parse(ID)?;
    let transfers = Transfers::new()?;
    let native = NativeTurn::new(&plane, &run, 1, &transfers);
    let stop = CancellationToken::new();
    let mut session = TurnSession::new(&native, &scope(), reference(), pin(), &stop)?;
    let mut reading = TurnReading {
        session: &mut session,
        chain: &[],
        pages: &ids,
        digest: &digest,
    };

    let tree = reading.tree().await?;

    assert_eq!(tree.entries().len(), PAGES * LINKS);
    Ok(())
}
