//! The engine the host and the entry suites hold in place of Firecracker.

/// An engine that answers what a host asks of it before any run and builds
/// nothing: the host suite proves what a host keeps, not what an engine builds.
/// It reports the admission bound it holds.
#[derive(Debug)]
pub(crate) struct Idle(pub(crate) Option<afr_engine::AdmissionBound>);

#[async_trait::async_trait]
impl afr_engine::Engine for Idle {
    fn capabilities(&self) -> afr_engine::Capabilities {
        afr_engine_firecracker::FIRECRACKER_CAPABILITIES
    }

    fn grant(&self, limits: afr_engine::Limits) -> afr_engine::Result<afr_engine::Granted> {
        self.capabilities().grant(limits)
    }

    fn admission_bound(&self) -> Option<afr_engine::AdmissionBound> {
        self.0
    }

    async fn prepare(
        &self,
        _spec: afr_engine::SandboxSpec<'_>,
    ) -> afr_engine::Result<Box<dyn afr_engine::Sandbox>> {
        Err(afr_engine::error::refused("an idle engine builds nothing"))
    }

    async fn sweep(&self, _scope: afr_engine::Sweep<'_>) -> afr_engine::Result<afr_engine::Swept> {
        Ok(afr_engine::Swept::default())
    }
}

/// The most sandboxes a 28 GiB host admits at 4 to 1 for a 2 GiB guest and
/// its monitor's overhead, with disk to spare: 55.
pub(crate) fn bound() -> afr_engine::AdmissionBound {
    use std::num::NonZeroU64;

    use afr_engine::{AdmissionBound, Overcommitted};

    const GIB: u64 = 1024 * 1024 * 1024;
    let Some(sandbox_bytes) = NonZeroU64::new(2 * GIB + 16 * 1024 * 1024) else {
        unreachable!("a non-zero reservation")
    };
    let memory = Overcommitted::of(28 * GIB, 4, sandbox_bytes);
    AdmissionBound::lesser(memory, Overcommitted::of(u64::MAX, 1, sandbox_bytes))
}
