//! How much memory this process holds, for the resident-set gauge.
//!
//! The rest of what a process says about itself — its service identity on
//! every signal — moved to `af_otlp`, which both binaries build through.

/// How many bytes of memory this process is holding, where that is readable.
///
/// Linux only, and absent everywhere else rather than approximated. Reads
/// `VmRSS:` in KiB from `/proc/self/status`, which is page-size independent
/// across 4 KiB, 16 KiB, and 64 KiB kernels.
pub(crate) fn resident_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    parse_vm_rss_bytes(&status)
}

pub(super) fn parse_vm_rss_bytes(status: &str) -> Option<u64> {
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kib.saturating_mul(1_024))
}
