#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]
use af_core::paging::{Boundary as _, Cursor, Page, SortOrder as _};
use af_crypto::secret::SecretString;
use jiff::Timestamp;

use super::{ApiKeySort, KeyRow, Listing, Revealed};

const MINTED: Timestamp = Timestamp::constant(1_724_800_000, 0);

fn row(id: &str, name: &str, secs_offset: i64) -> KeyRow {
    KeyRow {
        id: id.to_owned(),
        name: name.to_owned(),
        display_suffix: None,
        created_at: Timestamp::constant(1_724_800_000 + secs_offset, 0),
        revoked_at: None,
    }
}

#[test]
fn a_cursor_carries_the_boundary_its_own_sort_seeks_on() {
    let sample = row("ak_01", "zeta-deploy", 0);
    for sort in [
        ApiKeySort::CreatedAscending,
        ApiKeySort::CreatedDescending,
        ApiKeySort::NameAscending,
        ApiKeySort::NameDescending,
    ] {
        assert_eq!(sample.cursor(sort).kind(), sort.boundary());
    }
}

#[test]
fn a_name_cursor_round_trips_through_the_wire() {
    let sample = row("ak_01", "zeta-deploy", 0);
    let rendered = sample.cursor(ApiKeySort::NameAscending).to_string();
    let parsed = Cursor::parse(&rendered).expect("issued cursor parses");

    match parsed {
        Cursor::Text { value, id } => {
            assert_eq!(value, sample.name);
            assert_eq!(id, sample.id);
        }
        Cursor::Timestamp { .. } => panic!("name walk must emit text cursor"),
    }
}

#[test]
fn paginate_walks_all_four_sorts_with_stable_total_and_refuses_bad_cursors() {
    let rows = vec![
        row("ak_1", "charlie", 10),
        row("ak_2", "alpha", 20),
        row("ak_3", "bravo", 30),
    ];

    for (sort, expected_ids) in [
        (ApiKeySort::CreatedAscending, ["ak_1", "ak_2", "ak_3"]),
        (ApiKeySort::CreatedDescending, ["ak_3", "ak_2", "ak_1"]),
        (ApiKeySort::NameAscending, ["ak_2", "ak_3", "ak_1"]),
        (ApiKeySort::NameDescending, ["ak_1", "ak_3", "ak_2"]),
    ] {
        let p1 = Listing::paginate(
            rows.clone(),
            &Page {
                limit: 2,
                sort,
                cursor: None,
            },
        )
        .expect("page 1");
        assert_eq!(p1.total, 3);
        let cursor = p1.keys.last().expect("page 1 non-empty").cursor(sort);
        let p2 = Listing::paginate(
            rows.clone(),
            &Page {
                limit: 2,
                sort,
                cursor: Some(cursor),
            },
        )
        .expect("page 2");
        assert_eq!(p2.total, 3);
        let walked: Vec<&str> = p1
            .keys
            .iter()
            .chain(p2.keys.iter())
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(walked, expected_ids, "{sort:?}");
    }

    let forged = Page {
        limit: 10,
        sort: ApiKeySort::CreatedDescending,
        cursor: Some(Cursor::Timestamp {
            at: MINTED,
            id: "../escape".to_owned(),
        }),
    };
    let _forged_err =
        Listing::paginate(rows.clone(), &forged).expect_err("forged cursor id must fail");

    let mismatched = Page {
        limit: 10,
        sort: ApiKeySort::CreatedDescending,
        cursor: Some(Cursor::Text {
            value: "alpha".to_owned(),
            id: "ak_1".to_owned(),
        }),
    };
    let _mismatch_err =
        Listing::paginate(rows, &mismatched).expect_err("mismatched cursor kind must fail");
}

#[test]
fn a_key_is_active_until_revoked_and_revealed_redacts_debug() {
    let live = row("ak_1", "live", 0);
    let revoked = KeyRow {
        revoked_at: Some(MINTED),
        ..live.clone()
    };
    assert!(live.active());
    assert!(!revoked.active());

    let revealed = Revealed {
        id: "ak_1".to_owned(),
        name: "ci".to_owned(),
        credential: SecretString::new("ak_super_secret_value".to_owned()),
        created_at: MINTED,
    };
    let debug = format!("{revealed:?}");
    assert!(!debug.contains("ak_super_secret_value"));
    assert!(debug.contains("<redacted>"));
}
