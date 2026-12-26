//! Every runtime `.sql` file `PREPARE`s against the rebuilt
//! schema, so a query naming a dropped table or column fails here, before
//! merge, rather than on the first request that runs it.
//!
//! The files are found on disk rather than listed: a `.sql` file under any
//! crate's `src/` is a statement some use case loads with `include_str!`, and a
//! list would let a new one go unchecked. The few statements still joined with
//! `const_format::concatcp!` have no file of their own, so [`JOINED`] names
//! them.

use std::path::{Path, PathBuf};

use sqlx::{AssertSqlSafe, Connection as _, Executor as _, SqlSafeStr as _};

use super::*;

/// The statements joined from parts with `const_format::concatcp!`, by path.
///
/// `afd_fleet`'s run read puts each locking clause between a shared head and
/// tail so the three variants cannot drift; the head alone is no statement, so
/// only the joined whole can be prepared. Enumerate with
/// `git grep -n 'concatcp!' -- rustd/crates/*/*/src` and keep the SQL ones here.
const JOINED: [(&str, &str); 4] = [
    (
        "afd_fleet::run::sql::standing::SELECT_STANDING",
        afd_fleet::run::sql::standing::SELECT_STANDING,
    ),
    (
        "afd_fleet::run::sql::standing::SELECT_STANDING_SHARED",
        afd_fleet::run::sql::standing::SELECT_STANDING_SHARED,
    ),
    (
        "afd_fleet::run::sql::tool_detail::SELECT_LIVE_RUN",
        afd_fleet::run::sql::tool_detail::SELECT_LIVE_RUN,
    ),
    (
        "afd_fleet::durable_task::LOCKED_DECISION_CALL_STATEMENT",
        afd_fleet::durable_task::LOCKED_DECISION_CALL_STATEMENT,
    ),
];

/// A column the rebuilt schema dropped, which the refusal must name.
const DROPPED: &str = "head_revision_id";

/// A statement naming [`DROPPED`].
const DROPPED_COLUMN: (&str, &str) = (
    "seeded/dropped_column.sql",
    const_format::concatcp!("SELECT ", DROPPED, " FROM fleet.fleets WHERE id = $1"),
);

/// `name: error` for every statement in `statements` that does not prepare.
async fn refusals(
    connection: &mut PgConnection,
    statements: impl IntoIterator<Item = (String, String)>,
) -> Vec<String> {
    let mut refused = Vec::new();
    for (name, sql) in statements {
        if let Err(error) = connection.prepare(AssertSqlSafe(sql).into_sql_str()).await {
            refused.push(format!("{name}: {error}"));
        }
    }
    refused
}

/// `name: error` for every statement in `statements` that does not prepare
/// inside a transaction (using a savepoint per statement so one failure never
/// aborts the transaction for subsequent checks).
async fn refusals_under_role(
    connection: &mut PgConnection,
    set_role_sql: &'static str,
    statements: impl IntoIterator<Item = (String, String)>,
) -> Vec<String> {
    let mut tx = connection.begin().await.unwrap();
    sqlx::query(set_role_sql).execute(&mut *tx).await.unwrap();
    let mut refused = Vec::new();
    for (name, sql) in statements {
        let mut sp = tx.begin().await.unwrap();
        if let Err(error) = sp.prepare(AssertSqlSafe(sql).into_sql_str()).await {
            refused.push(format!("{name}: {error}"));
            sp.rollback().await.unwrap();
        } else {
            sp.commit().await.unwrap();
        }
    }
    tx.rollback().await.unwrap();
    refused
}

/// `crates/`: every crate sits in a layer folder beside this one's.
fn crates_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("afd_fleet sits inside crates/daemon/")
        .to_path_buf()
}

/// Every directory one level below `dir`, in a stable order.
fn children(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

/// Every `.sql` file below `dir`, in a stable order.
fn sql_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sql_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "sql") {
            found.push(path);
        }
    }
}

/// The runtime statements: `.sql` files under each crate's `src/`.
fn runtime_statements() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for layer in children(&crates_root()) {
        for src in children(&layer).into_iter().map(|krate| krate.join("src")) {
            if src.is_dir() {
                sql_files(&src, &mut found);
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn test_every_sql_file_prepares() {
    let files = runtime_statements();
    assert!(
        !files.is_empty(),
        "no .sql file under any crate's src/; the walk is broken"
    );

    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.unwrap();
    let on_disk: Vec<(String, String)> = files
        .iter()
        .map(|file| {
            let name = file.strip_prefix(crates_root()).unwrap_or(file);
            (
                name.display().to_string(),
                std::fs::read_to_string(file).unwrap(),
            )
        })
        .collect();
    let joined: Vec<(String, String)> = JOINED
        .iter()
        .map(|(name, sql)| ((*name).to_owned(), (*sql).to_owned()))
        .collect();
    let total = on_disk.len() + joined.len();
    let refused = refusals(
        &mut connection,
        on_disk.iter().chain(joined.iter()).cloned(),
    )
    .await;
    assert!(
        refused.is_empty(),
        "{} of {total} statements do not prepare:\n{}",
        refused.len(),
        refused.join("\n")
    );

    // Every non-migrator statement must also PREPARE under its runtime role
    // (`api_runtime` or `memory_runtime`), catching schema/function privilege drift.
    let api_statements = on_disk
        .iter()
        .filter(|(name, sql)| {
            let migrator = name.starts_with("daemon/afd_db/src/migrate/")
                || name.starts_with("daemon/afd_db/src/test_util/");
            let memory_only =
                name.starts_with("daemon/afd_memory/") && sql.contains("memory.entries");
            !(migrator || memory_only)
        })
        .chain(joined.iter())
        .cloned();
    let api_refused = refusals_under_role(
        &mut connection,
        "SET LOCAL ROLE api_runtime",
        api_statements,
    )
    .await;
    assert!(
        api_refused.is_empty(),
        "{} statements refused under api_runtime:\n{}",
        api_refused.len(),
        api_refused.join("\n")
    );

    let mem_statements = on_disk
        .iter()
        .filter(|(name, sql)| {
            name.starts_with("daemon/afd_memory/") && sql.contains("memory.entries")
        })
        .cloned();
    let mem_refused = refusals_under_role(
        &mut connection,
        "SET LOCAL ROLE memory_runtime",
        mem_statements,
    )
    .await;
    assert!(
        mem_refused.is_empty(),
        "{} statements refused under memory_runtime:\n{}",
        mem_refused.len(),
        mem_refused.join("\n")
    );

    // The walk is only worth its green if it can go red: a statement naming a
    // dropped column is refused, and the refusal names it.
    let (name, sql) = DROPPED_COLUMN;
    let seeded = refusals(&mut connection, [(name.to_owned(), sql.to_owned())]).await;
    let named: Vec<&str> = seeded
        .iter()
        .filter_map(|line| line.split_once(": ").map(|(named, _)| named))
        .collect();
    assert_eq!(named, [name], "the refusal names the statement");
    let missing = format!(r#"column "{DROPPED}" does not exist"#);
    assert!(
        seeded.iter().all(|line| line.contains(&missing)),
        "{seeded:?}"
    );

    drop(connection);
    db.close().await;
    database.cleanup().await;
}
