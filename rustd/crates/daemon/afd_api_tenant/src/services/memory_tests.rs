use super::*;

#[derive(Debug)]
struct DefaultPurgeStub;

impl FleetMemories for DefaultPurgeStub {
    fn page(
        &self,
        _: &Uuid7,
        _: &Uuid7,
        _: View<'_>,
        _: Option<After<'_>>,
        _: i64,
    ) -> impl Future<Output = MemoryResult<Vec<Record>>> + Send {
        std::future::ready(Ok(Vec::new()))
    }
    fn forget(
        &self,
        _: &Uuid7,
        _: &Uuid7,
        _: &str,
    ) -> impl Future<Output = MemoryResult<()>> + Send {
        std::future::ready(Ok(()))
    }
    fn set_access(
        &self,
        _: &Uuid7,
        _: &Uuid7,
        _: MemoryAccessRequest,
    ) -> impl Future<Output = MemoryResult<MemoryAccess>> + Send {
        std::future::ready(Ok(MemoryAccess {
            publish: false,
            read: false,
        }))
    }
}

#[tokio::test]
async fn default_purge_fleet_is_a_noop() {
    let id =
        Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").unwrap_or_else(|_| unreachable!());
    DefaultPurgeStub.purge_fleet(&id, &id).await;
}
