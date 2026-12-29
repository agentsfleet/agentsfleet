use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;

use crate::Vault;

#[tokio::test]
async fn uses_pool_matches_clones_and_distinguishes_distinct_pools() {
    let first = afd_db::test_util::unreachable_db();
    let cloned = first.clone();
    let second = afd_db::test_util::unreachable_db();
    let kek = Arc::new(Kek::from_bytes([7; af_crypto::KEY_LEN]));
    let vault = Vault::new(first, kek, Entropy::new());

    assert!(vault.uses_pool(&cloned));
    assert!(!vault.uses_pool(&second));
}
