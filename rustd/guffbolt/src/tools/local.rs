//! Everything a standalone harness builds its generic tools over, in one
//! place: this host's processes and files under one directory, HTTPS to the
//! public hosts an allowlist names, a memory that lives as long as the
//! process, and the sessions and wake a run keeps.
//!
//! An embedder that runs untrusted work, or holds what a command must not
//! read, builds its tools over its own sandbox instead.

use std::io;
use std::path::Path;

use crate::tools::outbound::Allowlist;
use crate::tools::{
    Context, ContextTool, LocalEnv, LocalMemory, LocalOutbound, Sessions, ToolsBuilder, Wake,
};
use crate::{CallRef, Tools};

/// A standalone run's environment, network, memory, sessions and wake.
///
/// Its environment is a [`LocalEnv`], which confines the file tools and
/// nothing a command does. A file tool's path is held under `root`, by name
/// and by where a link in it resolves. A process starts with a cleared
/// environment: a fixed search path and the variables its spawn names. A
/// command the model runs is otherwise unconfined, and can do whatever the
/// user running the program can. A process a command leaves behind after it
/// exits is not tracked. A program that runs untrusted work, or whose host
/// holds what a command must not read, builds its tools over its own sandbox
/// instead.
///
/// A run's background commands end when the program calls
/// [`Sessions::close_all`] with `env`, which also records how each ended.
/// Dropping a `Local` drops `env`, which ends every process it still tracks.
#[derive(Debug)]
pub struct Local {
    /// This host's processes and the files under the root.
    pub env: LocalEnv,
    /// HTTPS to the allowed hosts, never to a private address.
    pub outbound: LocalOutbound,
    /// The run's memory.
    pub memory: LocalMemory,
    /// The processes the run keeps open across calls.
    pub sessions: Sessions,
    /// What a new message pokes, so a sleeping call wakes.
    pub wake: Wake,
    /// What names the run: on the tools' log lines, and to a scheduler that
    /// tells a retried call from another run's. Give each run its own.
    pub run_id: String,
    /// Whether the model's wire takes an image with a call's result.
    pub image_input: bool,
}

impl Local {
    /// A run named `run_id` over the files under `root`, sending to the hosts
    /// `allowlist` names.
    ///
    /// # Errors
    /// `root` does not exist or cannot be resolved, or the TLS backend
    /// refused the HTTP client's configuration.
    pub fn new(
        run_id: impl Into<String>,
        root: impl AsRef<Path>,
        allowlist: Allowlist,
    ) -> io::Result<Self> {
        Ok(Self {
            env: LocalEnv::new(root)?,
            outbound: LocalOutbound::new(allowlist).map_err(io::Error::other)?,
            memory: LocalMemory::default(),
            sessions: Sessions::default(),
            wake: Wake::default(),
            run_id: run_id.into(),
            image_input: false,
        })
    }

    /// A builder over this run's environment, sessions, network and memory,
    /// `image` answering as `image_input` says; add a scheduler, a channel, a
    /// notifier, subagents or tools of your own before building.
    #[must_use]
    pub fn builder(&self) -> ToolsBuilder<'_> {
        Tools::<ContextTool<'_>>::builder()
            .with_env(&self.env)
            .with_sessions(&self.sessions)
            .with_image_input(self.image_input)
            .with_outbound(&self.outbound)
            .with_memory(&self.memory)
    }

    /// What the call at `call_ref` is lent.
    #[must_use]
    pub fn context<'a>(&'a self, call_ref: &'a CallRef) -> Context<'a> {
        Context {
            call_ref,
            run_id: &self.run_id,
            wake: Some(&self.wake),
        }
    }
}
