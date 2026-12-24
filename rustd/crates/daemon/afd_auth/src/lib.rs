//! Who the caller is, and what they may do.
//!
//! Two independent axes decide a request. This crate owns both halves of the
//! first — proving a credential, and checking the CAPABILITY it resolves to
//! against the scope catalogue in [`scope`]. Ownership — whether the
//! principal's tenant owns the target workspace — is a separate check that
//! composes with it, because holding `fleet:write` must not let a caller touch
//! a workspace they do not own.
//!
//! There is no role ladder and no capability flag: a role is an undocumented
//! bundle, and "what may this principal do" has to have an enumerable answer.
//! See `docs/AUTH.md` §Scope catalogue for the vocabulary and the provisioning
//! grants.
//!
//! # The shape
//!
//! Routing with a chain of `if` to three hand-written procedures differing
//! only in constants has one root cause, so one shape fixes both: a prefix
//! table and one procedure driven by per-class constants.
//!
//! ```text
//!   Authorization: Bearer …
//!         │
//!         ▼
//!   Presented                 non-empty · redacting Debug · zeroed on drop
//!         │
//!         ▼
//!   CredentialKind::of        a prefix TABLE, proven prefix-free at build time
//!         │
//!         ▼
//!   Plane::admits             the runner/tenant boundary, as data not wiring
//!         │
//!         ▼
//!   Registry::authenticate    a TOTAL match — a new class fails the build
//!         │
//!         ├── stored ─── one procedure + a HashedClass const per class
//!         │                 RunnerLookup · AccountResolver · CapabilitySource
//!         └── token  ─── TokenVerifier; the claim rides the credential
//!         │
//!         ▼
//!   Principal                 enum-with-data — illegal states unspellable
//!         │
//!         ▼
//!   require_scope             any-of, hierarchy-expanded, 403 UZ-AUTH-022
//! ```
//!
//! The three traits are the seams, and they are seams for one reason: each
//! reaches a network or a datastore, and an authentication decision must be
//! provable without either.
//! Under `test-util` this crate ships in-memory implementations of all three,
//! so every branch above is exercised with no runtime dependency at all.

// A dependency listed but unused is a supply-chain and compile-time cost with
// no offsetting benefit. Gated on `not(test)` because the test build links
// dev-dependencies into this same target, where a test-only crate legitimately
// goes unused by the library's own code.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod account;
pub mod api_key;
pub mod authenticate;
pub mod capability;
pub mod credential;
pub mod digest;
pub mod error;
pub mod gate;
pub mod minted;
pub mod plane;
pub mod principal;
pub mod runner;
pub mod scope;
pub mod scope_grant;
pub mod verifier;

#[cfg(feature = "test-util")]
pub mod mock;

pub use crate::account::{AccountResolver, SubjectContext};
pub use crate::api_key::{ApiKeyVerifier, ApiKeyVerifyError, NoApiKeyVerifier, VerifiedApiKey};
pub use crate::authenticate::Registry;
pub use crate::capability::{CapabilitySource, NoCapabilitySource};
pub use crate::credential::{Blank, CredentialKind, Presented};
pub use crate::digest::{DIGEST_HEX_LEN, Digest};
pub use crate::error::{Error, Unavailable};
pub use crate::gate::{Denied, require_scope};
pub use crate::plane::Plane;
pub use crate::principal::{Person, PersonCredential, Principal, Runner, Subject};
pub use crate::runner::{Liveness, RunnerLookup, RunnerRecord};
pub use crate::scope::{Scope, ScopeSet};
pub use crate::verifier::{NoVerifier, TokenUse, TokenVerifier, VerifiedClaims, VerifyError};
