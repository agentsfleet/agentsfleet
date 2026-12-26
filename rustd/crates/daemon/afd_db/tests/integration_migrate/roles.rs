//! What each runtime role may do to every product table (RULE SGR), and that
//! every money column stores an exact integer.
//!
//! The lane connects as the database owner, which meets no grant at all, so a
//! suite that only reads rows proves nothing about what a request may do. Each
//! probe here runs under `SET LOCAL ROLE <role>` inside a savepoint it always
//! rolls back, and asserts what Postgres then does — the method the purge's
//! privilege suite in `afd_fleet_lifecycle` set, never `has_table_privilege`.
//!
//! A probe is a zero-row statement (`WHERE false`). Postgres checks privileges
//! while it plans, so a verb the role lacks is refused on an empty match exactly
//! as on a full one, and a verb it holds changes nothing.

use sqlx::AssertSqlSafe;

use super::*;

/// SQLSTATE `insufficient_privilege`: the one refusal a probe may meet.
const INSUFFICIENT_PRIVILEGE: &str = "42501";

/// The schemas the product's tables live in.
const PRODUCT_SCHEMAS: [&str; 9] = [
    "identity",
    "fleet",
    "runner",
    "loops",
    "connector",
    "model",
    "billing",
    "vault",
    "memory",
];

/// A verb a request might run against a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Select,
    Insert,
    Update,
    Delete,
    Truncate,
}

const EVERY_VERB: [Verb; 5] = [
    Verb::Select,
    Verb::Insert,
    Verb::Update,
    Verb::Delete,
    Verb::Truncate,
];
/// Rows the request path edits in place and removes.
const READ_WRITE: &[Verb] = &[Verb::Select, Verb::Insert, Verb::Update, Verb::Delete];
/// Rows edited in place and never removed by a request; a purge cascades them.
const KEPT: &[Verb] = &[Verb::Select, Verb::Insert, Verb::Update];
/// Immutable rows a request may remove: swept receipts, consumed nonces.
const WRITE_ONCE: &[Verb] = &[Verb::Select, Verb::Insert, Verb::Delete];
/// Accounting and replay proof: appended and read, never edited or removed.
const APPEND_ONLY: &[Verb] = &[Verb::Select, Verb::Insert];
/// Trigger-maintained totals: read only.
const READ_ONLY: &[Verb] = &[Verb::Select];
/// The singleton catalogue counter: read and bumped.
const READ_BUMP: &[Verb] = &[Verb::Select, Verb::Update];

/// Every product table, the role that reaches it, and what that role may do, as
/// the slots grant it. No row grants `TRUNCATE`. `connector.channels` grants
/// UPDATE on its rebind columns only, which a whole-row probe does not reach;
/// so do `fleet.task_items` and `fleet.task_inputs` on their
/// receipt columns and `fleet.task_commits` on its acknowledgement and
/// private target.
const ROLE_PRIVILEGES: &[(&str, &str, &[Verb])] = &[
    ("identity.tenants", "api_runtime", WRITE_ONCE),
    ("identity.workspaces", "api_runtime", WRITE_ONCE),
    ("identity.users", "api_runtime", WRITE_ONCE),
    ("identity.memberships", "api_runtime", WRITE_ONCE),
    ("identity.invites", "api_runtime", READ_WRITE),
    ("identity.api_keys", "api_runtime", READ_WRITE),
    ("vault.secrets", "api_runtime", READ_WRITE),
    ("vault.tenant_secrets", "api_runtime", READ_WRITE),
    ("model.platform_models", "api_runtime", READ_WRITE),
    ("model.platform_model_prices", "api_runtime", READ_WRITE),
    ("model.decision_revisions", "api_runtime", APPEND_ONLY),
    ("model.revision", "api_runtime", READ_BUMP),
    ("model.platform_defaults", "api_runtime", READ_WRITE),
    ("model.tenant_models", "api_runtime", READ_WRITE),
    ("fleet.fleets", "api_runtime", READ_WRITE),
    ("fleet.task_items", "api_runtime", WRITE_ONCE),
    ("fleet.tasks", "api_runtime", READ_WRITE),
    ("fleet.task_inputs", "api_runtime", WRITE_ONCE),
    ("fleet.task_commits", "api_runtime", APPEND_ONLY),
    ("fleet.access_restrictions", "api_runtime", WRITE_ONCE),
    ("fleet.repositories", "api_runtime", READ_WRITE),
    ("connector.installs", "api_runtime", READ_WRITE),
    ("connector.person_links", "api_runtime", READ_WRITE),
    ("connector.oauth_nonces", "api_runtime", WRITE_ONCE),
    ("connector.channels", "api_runtime", APPEND_ONLY),
    ("connector.mcp_servers", "api_runtime", READ_WRITE),
    ("connector.apps", "api_runtime", READ_ONLY),
    ("loops.threads", "api_runtime", READ_WRITE),
    ("loops.subagent_roles", "api_runtime", READ_WRITE),
    ("loops.runs", "api_runtime", READ_WRITE),
    ("loops.active_turns", "api_runtime", READ_WRITE),
    ("loops.done_turns", "api_runtime", APPEND_ONLY),
    ("loops.items", "api_runtime", READ_WRITE),
    ("fleet.approvals", "api_runtime", KEPT),
    ("loops.done_connector_turns", "api_runtime", KEPT),
    ("fleet.schedules", "api_runtime", READ_WRITE),
    ("fleet.triggers", "api_runtime", WRITE_ONCE),
    ("fleet.uploads", "api_runtime", READ_WRITE),
    ("fleet.artifacts", "api_runtime", READ_WRITE),
    ("fleet.activity_counters", "api_runtime", READ_ONLY),
    ("runner.runners", "api_runtime", READ_WRITE),
    ("runner.connections", "api_runtime", READ_WRITE),
    ("runner.parks", "api_runtime", READ_WRITE),
    ("loops.run_web_calls", "api_runtime", KEPT),
    ("runner.decision_calls", "api_runtime", KEPT),
    ("runner.decision_payloads", "api_runtime", READ_WRITE),
    ("loops.timers", "api_runtime", READ_WRITE),
    ("loops.compactions", "api_runtime", READ_WRITE),
    ("runner.history", "api_runtime", APPEND_ONLY),
    ("runner.checkpoint_bases", "api_runtime", READ_WRITE),
    ("runner.checkpoints", "api_runtime", READ_WRITE),
    ("runner.checkpoint_heads", "api_runtime", READ_WRITE),
    ("runner.checkpoint_pages", "api_runtime", READ_WRITE),
    ("runner.checkpoint_purges", "api_runtime", READ_WRITE),
    ("runner.checkpoint_objects", "api_runtime", READ_WRITE),
    ("runner.checkpoint_object_refs", "api_runtime", WRITE_ONCE),
    ("runner.checkpoint_pins", "api_runtime", READ_WRITE),
    ("loops.replay_receipts", "api_runtime", WRITE_ONCE),
    ("billing.wallets", "api_runtime", READ_WRITE),
    ("billing.usage_events", "api_runtime", APPEND_ONLY),
    ("billing.usage_daily", "api_runtime", KEPT),
    ("memory.entries", "memory_runtime", READ_WRITE),
    ("memory.ingest_jobs", "memory_runtime", READ_WRITE),
];

/// Every runtime role. Each table is reached by exactly the one role its row
/// names; every other role is refused every verb.
const RUNTIME_ROLES: [&str; 4] = [
    "api_runtime",
    "memory_runtime",
    "ops_readonly_human",
    "ops_readonly_fleet",
];

/// Every table the product schemas hold, found in the catalog, so a table added
/// without a grant row fails the completeness check.
const PRODUCT_TABLES: &str = "\
SELECT n.nspname || '.' || c.relname AS name
  FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
 WHERE c.relkind = 'r' AND n.nspname = ANY($1)
 ORDER BY 1";

/// Columns in the product schemas whose type can hold a fraction.
const FRACTIONAL_COLUMNS: &str = "\
SELECT table_schema || '.' || table_name || '.' || column_name AS name
  FROM information_schema.columns
 WHERE table_schema = ANY($1) AND data_type IN ('double precision', 'real', 'numeric')";

/// Every money column, named by its unit, with its stored type.
const NANOS_COLUMNS: &str = "\
SELECT table_schema || '.' || table_name || '.' || column_name AS name, data_type
  FROM information_schema.columns
 WHERE table_schema = ANY($1) AND column_name LIKE '%nanos%'";

/// Every table's grants, probed role by role and verb by verb.
#[tokio::test(flavor = "multi_thread")]
async fn test_every_table_grants_exactly_its_role() {
    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.unwrap();

    assert_money_is_integral(&mut connection).await;
    assert_every_table_has_a_privilege_row(&mut connection).await;
    for &(table, owner, granted) in ROLE_PRIVILEGES {
        for role in RUNTIME_ROLES {
            for verb in EVERY_VERB {
                let allowed = probe(&mut connection, role, table, verb).await;
                let expected = role == owner && granted.contains(&verb);
                assert_eq!(allowed, expected, "{role} {verb:?} on {table}");
            }
        }
    }

    drop(connection);
    db.close().await;
    database.cleanup().await;
}

/// `M269_001` Dimension 1.1: `memory_runtime` can evaluate `pgvector` operators
/// on `memory.entries` while keeping zero access on `vault.secrets` or `identity.workspaces`.
#[tokio::test(flavor = "multi_thread")]
async fn integration_memory_pgvector_role_isolation() {
    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.unwrap();

    for forbidden in ["vault.secrets", "identity.workspaces"] {
        assert!(
            !probe(&mut connection, "memory_runtime", forbidden, Verb::Select).await,
            "memory_runtime must be refused SELECT on {forbidden}"
        );
    }

    execute(&mut connection, "BEGIN".to_owned()).await;
    execute(&mut connection, "SET LOCAL ROLE memory_runtime".to_owned()).await;
    let distance: f64 =
        sqlx::query_scalar("SELECT '[1,0,0]'::public.vector(3) <=> '[0,1,0]'::public.vector(3)")
            .fetch_one(&mut *connection)
            .await
            .expect("memory_runtime can evaluate pgvector cosine operators");
    assert!((distance - 1.0).abs() < 1e-6);
    execute(&mut connection, "ROLLBACK".to_owned()).await;

    drop(connection);
    db.close().await;
    database.cleanup().await;
}

/// No product column can hold a fraction, and every `*nanos*` column — the
/// unit every budget, price, wallet and charge is stored in — is a `bigint`.
async fn assert_money_is_integral(connection: &mut PgConnection) {
    let fractional: Vec<String> = sqlx::query_scalar(FRACTIONAL_COLUMNS)
        .bind(&PRODUCT_SCHEMAS[..])
        .fetch_all(&mut *connection)
        .await
        .unwrap();
    assert!(fractional.is_empty(), "fractional columns: {fractional:?}");

    let nanos: Vec<(String, String)> = sqlx::query_as(NANOS_COLUMNS)
        .bind(&PRODUCT_SCHEMAS[..])
        .fetch_all(&mut *connection)
        .await
        .unwrap();
    let names: BTreeSet<&str> = nanos.iter().map(|(name, _)| name.as_str()).collect();
    for expected in [
        "billing.usage_events.charged_nanos",
        "billing.wallets.balance_nanos",
    ] {
        assert!(
            names.contains(expected),
            "{expected} missing from {names:?}"
        );
    }
    assert!(
        !names.contains("billing.wallets.reserved_nanos"),
        "reserved_nanos must not exist on billing.wallets"
    );
    for (name, data_type) in &nanos {
        assert_eq!(data_type, "bigint", "{name} stores money as {data_type}");
    }
}

/// The catalog's product tables and the privilege rows above are the same set.
async fn assert_every_table_has_a_privilege_row(connection: &mut PgConnection) {
    let found: BTreeSet<String> = sqlx::query_scalar(PRODUCT_TABLES)
        .bind(&PRODUCT_SCHEMAS[..])
        .fetch_all(&mut *connection)
        .await
        .unwrap()
        .into_iter()
        .collect();
    let declared: BTreeSet<String> = ROLE_PRIVILEGES
        .iter()
        .map(|(table, _, _)| (*table).to_owned())
        .collect();
    assert_eq!(
        found, declared,
        "every product table carries one privilege row"
    );
}

/// Whether `role` may run `verb` on `table`: `true` when Postgres runs the
/// zero-row statement, `false` when it refuses for want of a privilege. Any
/// other failure is a broken probe and fails the test rather than reading as
/// either answer.
async fn probe(connection: &mut PgConnection, role: &str, table: &str, verb: Verb) -> bool {
    let column: String = sqlx::query_scalar(
        "SELECT attname::text FROM pg_attribute WHERE attrelid = $1::regclass AND attnum = 1",
    )
    .bind(table)
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    let statement = match verb {
        Verb::Select => format!("SELECT 1 FROM {table} WHERE false"),
        // OVERRIDING SYSTEM VALUE: a `GENERATED ALWAYS` identity column
        // (`sequence`) refuses a copied value before privileges are reached.
        Verb::Insert => {
            format!("INSERT INTO {table} OVERRIDING SYSTEM VALUE SELECT * FROM {table} WHERE false")
        }
        Verb::Update => format!("UPDATE {table} SET {column} = {column} WHERE false"),
        Verb::Delete => format!("DELETE FROM {table} WHERE false"),
        Verb::Truncate => format!("TRUNCATE {table}"),
    };
    // Every interpolated identifier is a constant of this file or a column
    // name the catalog just returned; nothing here is caller input.
    execute(connection, "BEGIN".to_owned()).await;
    execute(connection, format!("SET LOCAL ROLE {role}")).await;
    let outcome = sqlx::query(AssertSqlSafe(statement.clone()))
        .execute(&mut *connection)
        .await;
    execute(connection, "ROLLBACK".to_owned()).await;
    let Err(failure) = outcome else { return true };
    let code = failure
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code);
    assert_eq!(
        code.as_deref(),
        Some(INSUFFICIENT_PRIVILEGE),
        "{role} `{statement}` failed for another reason: {failure}"
    );
    false
}

async fn execute(connection: &mut PgConnection, statement: String) {
    let outcome = sqlx::query(AssertSqlSafe(statement.clone()))
        .execute(&mut *connection)
        .await;
    assert!(outcome.is_ok(), "`{statement}`: {:?}", outcome.err());
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_migrate_schema_excludes_tranches_and_holds() {
    let (database, db) = migrated().await;
    let mut connection = db.acquire().await.unwrap();
    let billing_tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_schema || '.' || table_name \
           FROM information_schema.tables \
          WHERE table_type = 'BASE TABLE' AND table_schema = 'billing' \
          ORDER BY 1",
    )
    .fetch_all(&mut *connection)
    .await
    .unwrap();
    assert_eq!(
        billing_tables,
        vec![
            "billing.usage_daily",
            "billing.usage_events",
            "billing.wallets"
        ],
        "billing schema must contain only wallets, usage_events, and usage_daily"
    );
    drop(connection);
    db.close().await;
    database.cleanup().await;
}
