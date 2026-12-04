//! The workspace's layer rule, enforced: every edge obeys its
//! layer, no crate dev-depends on a crate that depends on it, each folder and
//! prefix names its layer, the runner links no datastore client and, as
//! released, no guest crate, lower layers
//! hold no SQL, each item has one public path, each handler crate names its
//! own plane, each crate runs in exactly one test shard, and only the
//! cryptographic home names a cryptographic crate and only `af_stream` QUIC,
//! and only the named sites branch on a person's credential class.
//!
//! Every proof reads manifests, sources or make files: no subprocess, no
//! network, no datastore, so the file runs in `make test-unit-all`. Each rule
//! has a twin that plants the violation and expects it named.
#![expect(
    clippy::expect_used,
    reason = "a workspace file the rule cannot read fails the proof loudly"
)]

#[path = "layers/credential_class.rs"]
mod credential_class;
#[path = "layers/crypto.rs"]
mod crypto;
#[path = "layers/edge_tests.rs"]
mod edge_tests;
#[path = "layers/release.rs"]
mod release;
#[path = "layers/rules.rs"]
mod rules;
#[path = "layers/runner_tests.rs"]
mod runner_tests;
#[path = "layers/shard_tests.rs"]
mod shard_tests;
#[path = "layers/shards.rs"]
mod shards;
#[path = "layers/source_tests.rs"]
mod source_tests;
#[path = "layers/sources.rs"]
mod sources;
#[path = "layers/workspace.rs"]
mod workspace;
