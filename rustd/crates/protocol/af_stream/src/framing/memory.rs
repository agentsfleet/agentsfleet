//! Validated deployment limits; wire frame limits remain fixed by the protocol version.

use af_core::env::EnvSource;
use af_wire::protocol::{CONTROL_MESSAGE_BYTES_MAX, MESSAGE_BYTES_MAX};
use garde::{Unvalidated, Validate};

use crate::{Result, error::ErrorKind};

const MIB: usize = 1024 * 1024;
/// Total control-frame bytes for both directions across one daemon replica.
pub const CONTROL_BUFFER_BYTES_ENV: &str = "AGENTSFLEET_RUNNER_CONTROL_BUFFER_BYTES";
/// Total work, report and activity bytes for both directions across one daemon replica.
pub const DATA_BUFFER_BYTES_ENV: &str = "AGENTSFLEET_RUNNER_DATA_BUFFER_BYTES";
// Each direction gets half a budget, and each half must hold one maximum frame
// of its kind, or a frame that size would wait for room its pool never has.
const CONTROL_MIN_BYTES: usize = 12 * MIB;
const DATA_MIN_BYTES: usize = 2 * MESSAGE_BYTES_MAX;
// A pool is one tokio semaphore of bytes, which holds no more permits than this.
const MAX_BYTES: usize = tokio::sync::Semaphore::MAX_PERMITS;
const _: () = assert!(CONTROL_MIN_BYTES >= 2 * CONTROL_MESSAGE_BYTES_MAX);
const _: () = assert!(DATA_MIN_BYTES >= 2 * MESSAGE_BYTES_MAX && DATA_MIN_BYTES <= MAX_BYTES);

#[derive(Validate)]
#[garde(context(usize as floor))]
struct BufferBytes {
    #[garde(range(min = *floor, max = MAX_BYTES))]
    bytes: usize,
}

const DEFAULT_CONTROL_BYTES: usize = 16 * MIB;
const DEFAULT_DATA_BYTES: usize = DATA_MIN_BYTES;
// A default is a valid configuration, never a replacement for a failed parse.
const _: () =
    assert!(DEFAULT_CONTROL_BYTES >= CONTROL_MIN_BYTES && DEFAULT_CONTROL_BYTES <= MAX_BYTES);
const _: () = assert!(DEFAULT_DATA_BYTES >= DATA_MIN_BYTES && DEFAULT_DATA_BYTES <= MAX_BYTES);

/// Private fields guarantee that every allocation consumes already-validated limits.
#[derive(Debug, Clone, Copy)]
pub struct MemoryLimits {
    pub(super) control_bytes: usize,
    pub(super) data_bytes: usize,
}

impl Default for MemoryLimits {
    fn default() -> Self {
        Self {
            control_bytes: DEFAULT_CONTROL_BYTES,
            data_bytes: DEFAULT_DATA_BYTES,
        }
    }
}

impl MemoryLimits {
    /// Smallest control budget that holds a maximum control frame in each direction.
    pub const MIN_CONTROL_BUFFER_BYTES: usize = CONTROL_MIN_BYTES;
    /// Smallest data budget that holds a maximum work or report frame in each direction.
    pub const MIN_DATA_BUFFER_BYTES: usize = DATA_MIN_BYTES;
    /// Largest frame-buffer budget a tokio semaphore holds.
    pub const MAX_BUFFER_BYTES: usize = MAX_BYTES;

    /// Resolve once at boot; an invalid configured value is a startup fault.
    ///
    /// # Errors
    /// Names a nonnumeric setting or refuses an unsafe memory budget before allocation.
    pub fn from_env(env: &(impl EnvSource + ?Sized)) -> Result<Self> {
        Ok(Self {
            control_bytes: read_bytes(
                env,
                CONTROL_BUFFER_BYTES_ENV,
                DEFAULT_CONTROL_BYTES,
                CONTROL_MIN_BYTES,
            )?,
            data_bytes: read_bytes(
                env,
                DATA_BUFFER_BYTES_ENV,
                DEFAULT_DATA_BYTES,
                DATA_MIN_BYTES,
            )?,
        })
    }
}

fn read_bytes(
    env: &(impl EnvSource + ?Sized),
    byte_setting: &'static str,
    default_bytes: usize,
    floor: usize,
) -> Result<usize> {
    let bytes = match env.get(byte_setting) {
        Some(raw) => raw.parse().map_err(|source| ErrorKind::MemorySetting {
            setting: byte_setting,
            source,
        })?,
        None => default_bytes,
    };
    let count = Unvalidated::new(BufferBytes { bytes }).validate_with(&floor)?;
    Ok(count.bytes)
}

#[cfg(test)]
mod tests {
    use super::{CONTROL_BUFFER_BYTES_ENV, DATA_BUFFER_BYTES_ENV, MIB, MemoryLimits};
    use crate::Budget;
    use af_core::env::MapEnv;
    use af_wire::protocol::StreamKind;

    /// A deployment can change the total without coupling incoming and outgoing reservations.
    #[test]
    fn configured_memory_is_partitioned_between_independent_directions() -> crate::Result<()> {
        let control = (24 * MIB).to_string();
        let data = (64 * MIB).to_string();
        let env = MapEnv::from_pairs([
            (CONTROL_BUFFER_BYTES_ENV, control.as_str()),
            (DATA_BUFFER_BYTES_ENV, data.as_str()),
        ]);
        let limits = MemoryLimits::from_env(&env)?;
        let (incoming, outgoing) = Budget::duplex(limits);
        assert_eq!(incoming.available(StreamKind::Control), 12 * MIB);
        assert_eq!(outgoing.available(StreamKind::Control), 12 * MIB);
        assert_eq!(incoming.available(StreamKind::Reports), 32 * MIB);
        assert_eq!(outgoing.available(StreamKind::Reports), 32 * MIB);
        Ok(())
    }

    /// An operator who omits the settings gets the documented 16 MiB and 64 MiB budgets.
    #[test]
    fn unset_settings_resolve_to_the_documented_defaults() -> crate::Result<()> {
        let limits = MemoryLimits::from_env(&MapEnv::from_pairs([("UNRELATED", "1")]))?;
        assert_eq!(
            (limits.control_bytes, limits.data_bytes),
            (16 * MIB, 64 * MIB)
        );
        Ok(())
    }

    /// A non-numeric value names its setting rather than falling back to a default.
    #[test]
    fn a_nonnumeric_setting_is_refused_by_name() -> crate::Result<()> {
        for setting in [CONTROL_BUFFER_BYTES_ENV, DATA_BUFFER_BYTES_ENV] {
            let env = MapEnv::from_pairs([(setting, "lots")]);
            let refused = MemoryLimits::from_env(&env)
                .err()
                .ok_or(crate::error::ErrorKind::Protocol)?;
            assert_eq!(
                refused.code(),
                af_core::error_code::INTERNAL_OPERATION_FAILED
            );
            assert!(
                refused
                    .to_string()
                    .contains(&format!("Set {setting} to a whole number."))
            );
            assert!(
                std::error::Error::source(&refused)
                    .is_some_and(<dyn std::error::Error>::is::<std::num::ParseIntError>)
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod byte_tests {
    use super::{CONTROL_BUFFER_BYTES_ENV, DATA_BUFFER_BYTES_ENV, MemoryLimits};
    use af_core::env::MapEnv;

    #[test]
    fn buffer_settings_retain_the_exact_configured_byte_count() -> crate::Result<()> {
        let env = MapEnv::from_pairs([
            (CONTROL_BUFFER_BYTES_ENV, "16777216"),
            (DATA_BUFFER_BYTES_ENV, "150994945"),
        ]);
        let limits = MemoryLimits::from_env(&env)?;
        assert_eq!(limits.control_bytes, 16_777_216);
        assert_eq!(limits.data_bytes, 150_994_945);
        let (incoming, outgoing) = crate::Budget::duplex(limits);
        assert_eq!(
            incoming.available(af_wire::protocol::StreamKind::Control),
            8_388_608
        );
        assert_eq!(
            outgoing.available(af_wire::protocol::StreamKind::Work),
            75_497_472
        );
        Ok(())
    }

    #[test]
    fn byte_settings_refuse_impossible_and_overflowing_values() -> crate::Result<()> {
        for value in ["0", "12582911", "18446744073709551615", "bad"] {
            let env = MapEnv::from_pairs([(CONTROL_BUFFER_BYTES_ENV, value)]);
            assert!(MemoryLimits::from_env(&env).is_err(), "{value}");
        }
        for value in ["12582912", "67108863"] {
            let env = MapEnv::from_pairs([(DATA_BUFFER_BYTES_ENV, value)]);
            assert!(MemoryLimits::from_env(&env).is_err(), "{value}");
        }
        let floor = MapEnv::from_pairs([(DATA_BUFFER_BYTES_ENV, "67108864")]);
        assert_eq!(MemoryLimits::from_env(&floor)?.data_bytes, 67_108_864);
        Ok(())
    }
}
