//! Prefix index for [`super::Scrub::pending`].

use zeroize::Zeroizing;

pub(super) struct PrefixIndex {
    /// 256-bit set of bytes appearing in `0..len-1` of any multi-byte pattern.
    bytes: [u64; 4],
    /// Multi-byte pattern indices (`0..secrets+markers`) bucketed by first byte.
    by_first: Vec<Vec<usize>>,
    /// Longest pattern in `secrets` + `markers`.
    max_len: usize,
}

impl PrefixIndex {
    pub(super) fn build(secrets: &[Zeroizing<String>], markers: &[String]) -> Self {
        let mut bytes = [0_u64; 4];
        let mut by_first = vec![Vec::new(); 256];
        let mut max_len = 0_usize;
        let patterns = secrets
            .iter()
            .map(|secret| secret.as_bytes())
            .chain(markers.iter().map(String::as_bytes));
        for (index, pat) in patterns.enumerate() {
            max_len = max_len.max(pat.len());
            if pat.len() <= 1 {
                continue;
            }
            pat.first()
                .and_then(|&first| by_first.get_mut(usize::from(first)))
                .into_iter()
                .for_each(|bucket| bucket.push(index));
            for &byte in pat.get(..pat.len() - 1).unwrap_or_default() {
                bytes
                    .get_mut(usize::from(byte >> 6))
                    .into_iter()
                    .for_each(|word| *word |= 1_u64 << (byte & 63));
            }
        }
        Self {
            bytes,
            by_first,
            max_len,
        }
    }

    pub(super) const fn max_len(&self) -> usize {
        self.max_len
    }

    pub(super) fn contains_byte(&self, byte: u8) -> bool {
        self.bytes
            .get(usize::from(byte >> 6))
            .is_some_and(|word| (word & (1_u64 << (byte & 63))) != 0)
    }

    pub(super) fn bucket(&self, first: u8) -> &[usize] {
        self.by_first
            .get(usize::from(first))
            .map_or(&[], Vec::as_slice)
    }
}
