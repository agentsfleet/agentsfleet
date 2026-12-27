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
    // A statement cached by the migrator would bypass preparation under this role.
    connection.clear_cached_statements().await.unwrap();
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
fn runtime_statements() -> Vec<(String, String)> {
    let root = crates_root();
    let mut found = Vec::new();
    for layer in children(&root) {
        for src in children(&layer).into_iter().map(|krate| krate.join("src")) {
            if src.is_dir() {
                sql_files(&src, &mut found);
            }
        }
    }
    found
        .iter()
        .map(|file| {
            let name = file.strip_prefix(&root).unwrap_or(file);
            (
                name.display().to_string(),
                std::fs::read_to_string(file).unwrap(),
            )
        })
        .collect()
}

fn runs_as_memory(name: &str) -> bool {
    let Some(path) = name.strip_prefix("daemon/afd_memory/src/") else {
        return false;
    };
    // The window function and fleet access checks run as API callers.
    path.starts_with("backend/hybrid/sql/")
        || path.starts_with("ingest/sql/")
        || path.starts_with("postgres/sql/")
        || matches!(
            path,
            "sql/delete_entry_by_key.sql"
                | "sql/search_own.sql"
                | "sql/search_shared.sql"
                | "sql/upsert_entry.sql"
        )
}

async fn check_runtime_roles(
    connection: &mut PgConnection,
    on_disk: Vec<(String, String)>,
    joined: Vec<(String, String)>,
) {
    // The migration suite separately exercises the table grants under each
    // role. Here each statement must also parse under the role that runs it.
    let (mem_statements, mut api_statements): (Vec<_>, Vec<_>) = on_disk
        .into_iter()
        .filter(|(name, _)| {
            !name.starts_with("daemon/afd_db/src/migrate/")
                && !name.starts_with("daemon/afd_db/src/test_util/")
        })
        .partition(|(name, _)| runs_as_memory(name));
    for directory in ["backend/hybrid/sql/", "ingest/sql/", "postgres/sql/"] {
        let prefix = format!("daemon/afd_memory/src/{directory}");
        assert!(
            mem_statements
                .iter()
                .any(|(name, _)| name.starts_with(&prefix)),
            "{prefix} must be checked as memory_runtime"
        );
    }
    api_statements.extend(joined);
    for (role, statements) in [
        ("SET LOCAL ROLE api_runtime", api_statements),
        ("SET LOCAL ROLE memory_runtime", mem_statements),
    ] {
        let refused = refusals_under_role(connection, role, statements).await;
        assert!(
            refused.is_empty(),
            "{} statements refused after {role}:\n{}",
            refused.len(),
            refused.join("\n")
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_every_sql_file_prepares() {
    let on_disk = runtime_statements();
    assert!(
        !on_disk.is_empty(),
        "no .sql file under any crate's src/; the walk is broken"
    );

    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.unwrap();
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

    check_runtime_roles(&mut connection, on_disk, joined).await;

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
