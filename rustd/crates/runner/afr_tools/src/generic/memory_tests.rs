#![expect(
    clippy::expect_used,
    reason = "unit tests assert preconditions by panicking loudly"
)]

use afr_memory::Loaded;
use guffbolt::tools::memory::{Memory, MemoryStore, Reach};

use super::RunMemory;

#[tokio::test]
async fn store_without_mask_keeps_plain_entry() {
    let memory = RunMemory::new(Loaded::default());
    memory
        .store(Memory {
            key: "note".to_owned(),
            content: "plain value".to_owned(),
            category: "fact".to_owned(),
            reach: Reach::Private,
        })
        .await
        .expect("unmasked store succeeds");
    assert_eq!(memory.pending().await.len(), 1);
}
