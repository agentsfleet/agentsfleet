//! Where the migrations put an extension, whatever search path the database
//! hands its sessions.

use super::*;

/// A product schema the migrations create before `vector`, named first.
const PRODUCT_FIRST: &str = "DO $$ BEGIN EXECUTE format(
    'ALTER DATABASE %I SET search_path = fleet, public', current_database()); END $$";

/// The schema an installed extension lives in.
const EXTENSION_SCHEMA: &str = "SELECT n.nspname FROM pg_extension e
    JOIN pg_namespace n ON n.oid = e.extnamespace WHERE e.extname = 'vector'";

/// A database whose sessions start with a product schema on their search path
/// still gets `vector` in `public`: `memory_runtime` resolves the `<=>`
/// operator through `memory, public` alone, and the memory statements name
/// `public.vector`.
#[tokio::test(flavor = "multi_thread")]
async fn vector_lands_in_public_under_a_product_first_search_path() {
    let database = TestDatabase::create().await;
    let setup = database.open(DbRole::Migrator, &[]).await;
    let mut connection = setup.acquire().await.unwrap();
    sqlx::query(PRODUCT_FIRST)
        .execute(&mut *connection)
        .await
        .unwrap();
    drop(connection);
    setup.close().await;

    let db = database.open(DbRole::Migrator, &[]).await;
    Migrator::new()
        .run(&db)
        .await
        .expect("migrates whatever schema the search path names first");
    let mut connection = db.acquire().await.unwrap();
    let schema: String = sqlx::query_scalar(EXTENSION_SCHEMA)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    assert_eq!(schema, "public");

    drop(connection);
    db.close().await;
    database.cleanup().await;
}
