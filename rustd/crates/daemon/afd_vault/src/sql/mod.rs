//! Every statement this crate runs, and nothing else.
//!
//! Each is a `.sql` file beside this module, schema-qualified (RULE NSQ), with a
//! `::uuid` cast wherever `sqlx` would otherwise send a parameter Postgres
//! cannot type, and checked against the rebuilt schema by
//! `afd_db`'s `test_every_sql_file_prepares`.
//!
//! # Every statement carries the workspace in its predicate
//!
//! Not one of them trusts the handler to have checked first. A name belonging
//! to another workspace resolves NO ROW rather than the wrong row, which is
//! what makes the 404 in front of it honest. The ownership LAYER is a
//! capability question and this is the tenancy boundary; the two are
//! independent on purpose, and a fault in either alone still leaves the other
//! standing.
//!
//! # The projection is written by the same statement as the ciphertext
//!
//! Both write arms carry all four `meta_*` columns. Not one of them is left to
//! a follow-up UPDATE, because an interval during which a row's stated provider
//! belongs to its previous body is an interval in which the list lies. Every
//! value comes from one [`crate::SecretBody`], which produced them from the one
//! parse of the bytes being sealed.

/// Claims a name, or reports that somebody already holds it.
///
/// `$1` id · `$2` workspace · `$3` name · `$4`–`$10` the envelope ·
/// `$11`–`$14` the projection. Both stamps are the database's `now()`.
///
/// `DO NOTHING` makes the uniqueness decision Postgres's rather than the
/// caller's: a read-then-write in the handler leaves a window in which two
/// requests both find the name free and the second silently buries the first
/// one's credential. The affected-row count is the answer — zero means the name
/// was taken, and no ciphertext was written.
///
/// Replacing a held name is [`UPDATE_SECRET`]; a create that finds the name
/// occupied must not quietly become one.
pub(crate) const INSERT_SECRET_IF_ABSENT: &str = include_str!("insert_secret_if_absent.sql");

/// Replaces the body of a secret this workspace already holds.
///
/// `$1` workspace · `$2` name · `$3`–`$9` the envelope · `$10`–`$13` the
/// projection. `updated_at` is the database's `now()`.
///
/// An UPDATE, deliberately not an upsert. The distinction is a safety property
/// rather than a style choice: zero affected rows means the name is not held,
/// which the caller reports as 404. An upsert would instead CREATE the row — so
/// a replace racing a delete would resurrect a credential the operator just
/// removed, and claiming a name would stop being create's sole job.
///
/// The row keeps its `id` and `created_at`; everything the envelope and the
/// projection describe is rewritten together, so the `meta_*` columns can never
/// describe a body other than the ciphertext beside them.
pub(crate) const UPDATE_SECRET: &str = include_str!("update_secret.sql");

/// Every credential a workspace holds, as the non-secret projection alone.
///
/// `$1` workspace.
///
/// **No ciphertext column appears here, and that is the statement's whole
/// point.** Answering this page by reading every envelope and projecting the
/// decrypted body per row would cost one key unwrap and one AES-GCM open per
/// credential on every dashboard load and put plaintext in the process for a
/// request that displays none of it. The four `meta_*` columns exist precisely
/// so this read does not have to, and spec
/// Invariant 3 says a list performs zero decrypts. A projection this statement
/// cannot return is one the list does not serve — see [`crate::projection`] on
/// `model`.
///
/// Ordered by name so two pages of the same workspace read the same way, which
/// is what `SELECT_SECRETS_FOR_WORKSPACE` orders by too.
pub(crate) const SELECT_SECRET_PROJECTIONS: &str = include_str!("select_secret_projections.sql");

/// The descriptors for a NAMED SET of credentials, in one read.
///
/// `$1` workspace · `$2` the names.
///
/// The same never-decrypt property as [`SELECT_SECRET_PROJECTIONS`] and none of
/// its shape: that statement walks a workspace, this one answers exactly the
/// names a caller already holds. The tenant model registry renders at most a
/// page of entries and would otherwise read every credential the tenant owns to
/// do it.
///
/// `meta_has_key` appears here and on no other read. Key PRESENCE is the
/// registry page's question — a credential holding no key renders differently —
/// and the secrets list has never displayed it, so the column is projected by
/// the one statement whose caller shows it.
///
/// No ORDER BY: the caller matches rows back by name, so an order would be a
/// guarantee nothing consumes.
pub(crate) const SELECT_SECRET_DESCRIPTORS: &str = include_str!("select_secret_descriptors.sql");

/// Metadata for explicit workspace/name pairs; no ciphertext is projected.
pub(crate) const SELECT_SCOPED_SECRET_DESCRIPTORS: &str =
    include_str!("select_scoped_secret_descriptors.sql");

/// The sealed envelope of one secret, for the daemon's own use.
///
/// `$1` workspace · `$2` name.
///
/// A single named read. The bounded batch beside it opens only the names its
/// caller supplies. Both are internal vault reads, and the keyless directory
/// still lists public projections alone.
pub(crate) const SELECT_SECRET_ENVELOPE: &str = include_str!("select_secret_envelope.sql");

/// Removes the credential in one statement; Postgres's `fk_tenant_models_secret`
/// refuses the delete with SQLSTATE `23503` if any model registry entry still
/// references the secret.
///
/// `$1` workspace · `$2` name.
pub(crate) const DELETE_SECRET: &str = include_str!("delete_secret.sql");

/// Envelopes for a validated set of names in exactly one workspace.
pub(crate) const SELECT_NAMED_ENVELOPES: &str = include_str!("select_named_envelopes.sql");

/// The named envelopes under a share lock, each with a generation digest bound
/// to its ciphertext: what inspection reads on its caller's transaction.
///
/// `$1` workspace · `$2` the names.
pub(crate) const SELECT_SHARED_GENERATIONS: &str = include_str!("select_shared_generations.sql");

/// One envelope under a row lock, for a rewrite in the same transaction.
///
/// `$1` workspace · `$2` name.
pub(crate) const LOCK_SECRET_ENVELOPE: &str = include_str!("lock_secret_envelope.sql");

/// Locks a row and reads its stored `meta_kind` for a kind-preserving replace.
///
/// `$1` workspace · `$2` name.
pub(crate) const LOCK_SECRET_KIND: &str = include_str!("lock_secret_kind.sql");

/// Atomically deletes a `custom_secret` row holding a given host before inserting
/// its replacement in the same transaction.
///
/// `$1` workspace · `$2` replaced name · `$3` expected kind · `$4` expected canonical host.
pub(crate) const DELETE_SECRET_IF_HELD: &str = include_str!("delete_secret_if_held.sql");

/// Finds the secret holding a canonical host in one workspace; no ciphertext projected.
///
/// `$1` workspace · `$2` canonical host.
pub(crate) const SELECT_HOST_HOLDER: &str = include_str!("select_host_holder.sql");

/// Finds any secrets holding any of a connector's hosts in one workspace; no ciphertext projected.
///
/// `$1` workspace · `$2` canonical hosts array.
pub(crate) const SELECT_HOST_HOLDERS: &str = include_str!("select_host_holders.sql");

/// Repoints MCP servers in `workspace` referencing a replaced secret to its replacement.
///
/// `$1` workspace · `$2` replaced name · `$3` replacement name.
pub(crate) const REPOINT_MCP_SECRET: &str = include_str!("repoint_mcp_secret.sql");

/// Clears any pre-existing grant for the replacement name on fleets that revoked the replaced name.
///
/// `$1` workspace · `$2` replaced name · `$3` replacement name · `$4` grant type · `$5` revoked status.
pub(crate) const CLEAR_SUPERSEDED_GRANTS: &str = include_str!("clear_superseded_grants.sql");

/// Carries over revoked secret grants from a replaced name to its replacement.
///
/// `$1` workspace · `$2` replaced name · `$3` replacement name · `$4` grant type · `$5` revoked status.
pub(crate) const CARRY_REVOKED_GRANTS: &str = include_str!("carry_revoked_grants.sql");
