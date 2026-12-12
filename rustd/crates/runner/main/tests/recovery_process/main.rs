//! Separate supervisor process for crash tests; only model transport uses the pinned TLS fixture.
//! Its sandboxes are Firecracker microVMs, so it runs on a KVM host.

use std::{net::SocketAddr, path::PathBuf, process::ExitCode};

use af_core::env::ProcessEnv;
use clap::Parser;
use tokio_util::sync::CancellationToken;

type Result<T> = core::result::Result<T, ExitCode>;

#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    model_address: SocketAddr,
    #[arg(long)]
    model_root: PathBuf,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .init();
    let arguments = Arguments::parse();
    let runtime = match checked(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build(),
    ) {
        Ok(runtime) => runtime,
        Err(status) => return status,
    };
    match runtime.block_on(serve(arguments)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(status) => status,
    }
}

async fn serve(arguments: Arguments) -> Result<()> {
    let (config, home) = checked(afr_supervisor::boot(&ProcessEnv))?;
    let client = checked(guffbolt_ai::testing::tls::client_from_file(
        &arguments.model_root,
        arguments.model_address,
    ))?;
    // Every run is offered the published catalog, so the fixture hosts it as
    // the runner does; an empty catalog refuses the run before any model call.
    let network = checked(af_egress::Network::new())?;
    let agent = afr_agent::Loop::new(
        afr_tools::Catalog::hosted(std::sync::Arc::new(network)),
        af_providers::Connector::with_client(client),
    );
    // Every run holds a sandbox, so the respawn checkpoint is a workspace
    // checkpoint: it needs the toolbox both processes name, which the same
    // image gives each, and a freeze.
    let (engine, probe, held) = kvm()?;
    let shutdown = CancellationToken::new();
    let signal = shutdown.clone();
    let owner = tokio::spawn(async move {
        af_core::signal::shutdown().await;
        signal.cancel();
    });
    let result = afr_supervisor::run(&config, home, engine, Box::new(agent), probe, shutdown).await;
    owner.abort();
    let _joined = owner.await;
    checked(result)?;
    checked(release(held))
}

fn checked<T>(result: core::result::Result<T, impl std::fmt::Display>) -> Result<T> {
    result.map_err(|failure| {
        tracing::error!(event = "recovery_fixture_failed",
            error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(), reason = %failure);
        ExitCode::FAILURE
    })
}

/// What keeps the engine's host standing: its toolbox mount and state.
#[cfg(target_os = "linux")]
type Held = afr_engine_firecracker::test_util::HostGuard;
/// Firecracker boots on Linux alone, so there is nothing to hold.
#[cfg(not(target_os = "linux"))]
type Held = ();

/// The engine, the host its boot measured and what keeps the host standing.
type Booted = (Box<dyn afr_engine::Engine>, afr_engine::HostProbe, Held);

#[cfg(target_os = "linux")]
fn kvm() -> Result<Booted> {
    let host = checked(afr_engine_firecracker::test_util::boot_host())?;
    Ok((Box::new(host.engine), host.probe, host.guard))
}

#[cfg(not(target_os = "linux"))]
fn kvm() -> Result<Booted> {
    checked(Err(
        "the recovery fixture builds microVMs on a Linux KVM host",
    ))
}

/// Unmounts the toolbox once the engine is gone; a killed process leaves it to
/// the host.
#[cfg(target_os = "linux")]
fn release(held: Held) -> core::result::Result<(), afr_engine::Error> {
    held.close()
}

/// No host stood, so nothing is released.
#[cfg(not(target_os = "linux"))]
fn release((): Held) -> core::result::Result<(), &'static str> {
    Err("no microVM host stood")
}
