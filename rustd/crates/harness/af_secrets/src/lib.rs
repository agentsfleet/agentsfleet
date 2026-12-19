//! The runner's secrets, and the one masker every output passes.
//!
//! A [`Secret`] is a token held in memory: the runner's own, or one minted for
//! a run. [`StaticSecrets`] is a run's `secrets_map`, read one way.
//! [`Scrub`] masks every known secret value as `«secret:NAME»` before text
//! reaches a frame, the trace, a record, the model or the report; the egress
//! guard masks the tokens it mints with the same type, so there is one masker
//! (`docs/architecture/runner_execution.md` §Credentials).

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod error;
pub mod json;
pub mod sign_in;

mod scrub;
mod secret;
mod statics;

pub use self::error::{Error, Result};
pub use self::scrub::{Carry, Clean, Scrub};
pub use self::secret::Secret;
pub use self::sign_in::{Shape, SignIn, canonical_host};
pub use self::statics::{FIELD_HOST, FIELD_TOKEN, SecretValue, StaticSecrets};
