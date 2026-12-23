//! [`ToolsBuilder`]: the one way a loop's tools are built. Each tool takes
//! its backend when it is built, and a startup [`ToolsConfig`] names the
//! tools the run offers.
//!
//! ```text
//!  Tools::builder()
//!    .with_env(&env)            files, git
//!    .with_browser(&browser)    browser_open, browser, screenshot
//!    .with_sessions(&sessions)  run_command, manage_process (with the env)
//!    .with_outbound(&outbound)  http_request, web_fetch
//!    .with_memory(&memory)      memory_*
//!    .with_scheduler(&jobs)     schedule
//!    .with_channel(&channel)    message
//!    .with_notifier(&vendor)    notify
//!    .with_agents(&agents)      in-process subagents (standalone)
//!    .with_subagents(&backend)  define_subagent, invoke_subagent, send_message, manage_subagents
//!    .with_limits(limits)       the bounds those tools hold a run's calls to
//!    .with_tool(tool)           a tool built with a backend of its own
//!    .build(&config) ─► Tools, or BuildError: MissingBackend { tool, backend }
//!                               or DuplicateTool(name)
//! ```

mod backend;
mod catalog;
mod config;

use crate::agents::Agents;
use crate::tool::{Tool, Tools};
use crate::tools::{
    Channel, Context, ContextTool, Env, Limits, MemoryStore, Notifier, Outbound, Scheduler,
    Sessions, SubagentBackend,
};
use crate::tools::{browser::Browser, web::SearchBackend};

pub use self::backend::{Backend, BuildError, BuiltIn, MissingBackend, Result, built_in};
use self::config::Pattern;
pub use self::config::{InvalidPattern, ToolsConfig};

/// The backends a builder was given, and the tools added already built.
#[derive(Debug, Default)]
pub struct ToolsBuilder<'run> {
    given: Given<'run>,
    added: Vec<Box<ContextTool<'run>>>,
}

impl<'run> Tools<ContextTool<'run>> {
    /// A builder with no backend and no tool.
    #[must_use]
    pub fn builder() -> ToolsBuilder<'run> {
        ToolsBuilder::default()
    }
}

impl<'run> ToolsBuilder<'run> {
    /// The builder, its environment tools running in `env`.
    #[must_use]
    pub const fn with_env(mut self, env: &'run dyn Env) -> Self {
        self.given.env = Some(env);
        self
    }

    /// The builder, its page tools driving this run's browser.
    #[must_use]
    pub const fn with_browser(mut self, browser: &'run dyn Browser) -> Self {
        self.given.browser = Some(browser);
        self
    }

    /// The builder, `run_command` and `manage_process` keeping their
    /// background processes in `sessions`, which the embedder closes when the run ends.
    #[must_use]
    pub const fn with_sessions(mut self, sessions: &'run Sessions) -> Self {
        self.given.sessions = Some(sessions);
        self
    }

    /// The builder, `git` running in `repository`, relative to the
    /// environment's root: the one repository the embedder checked out.
    /// Without it, `git` runs at the root.
    #[must_use]
    pub const fn with_repository(mut self, repository: &'run str) -> Self {
        self.given.repository = Some(repository);
        self
    }

    /// The builder, `image` showing the model what it reads when the model's
    /// wire takes an image with a call's result, and refusing before any read
    /// when it does not. Without it, `image` refuses.
    #[must_use]
    pub const fn with_image_input(mut self, image_input: bool) -> Self {
        self.given.image_input = image_input;
        self
    }

    /// The builder, its web tools sending through `outbound`.
    #[must_use]
    pub const fn with_outbound(mut self, outbound: &'run dyn Outbound) -> Self {
        self.given.outbound = Some(outbound);
        self
    }

    /// The builder with search and policy-routed page reading.
    #[must_use]
    pub const fn with_search(mut self, search: &'run dyn SearchBackend) -> Self {
        self.given.search = Some(search);
        self
    }

    /// The builder, its memory tools over `memory`.
    #[must_use]
    pub const fn with_memory(mut self, memory: &'run dyn MemoryStore) -> Self {
        self.given.memory = Some(memory);
        self
    }

    /// The builder, its schedule tools over `scheduler`.
    #[must_use]
    pub const fn with_scheduler(mut self, scheduler: &'run dyn Scheduler) -> Self {
        self.given.scheduler = Some(scheduler);
        self
    }

    /// The builder, `message` posting through `channel`.
    #[must_use]
    pub const fn with_channel(mut self, channel: &'run dyn Channel) -> Self {
        self.given.channel = Some(channel);
        self
    }

    /// The builder, `notify` sending through `notifier`.
    #[must_use]
    pub const fn with_notifier(mut self, notifier: &'run dyn Notifier) -> Self {
        self.given.notifier = Some(notifier);
        self
    }

    /// The builder, its standalone in-process subagent tools over `agents`.
    #[must_use]
    pub const fn with_agents(mut self, agents: &'run Agents) -> Self {
        self.given.agents = Some(agents);
        self
    }

    /// The builder, its cross-turn async subagent tools (`define_subagent`,
    /// `invoke_subagent`, `send_message`, `manage_subagents`) over `subagents`.
    #[must_use]
    pub const fn with_subagents(mut self, subagents: &'run dyn SubagentBackend) -> Self {
        self.given.subagents = Some(subagents);
        self
    }

    /// The builder, its tools holding a run's calls to `limits`; without
    /// it, to [`Limits::DEFAULT`].
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.given.limits = limits;
        self
    }

    /// The builder, also holding `tool`, built already with whatever backend
    /// it takes. A config entry matching its name offers it, ahead of a
    /// built-in tool of the same name. Two added tools of one name refuse the
    /// build that would offer it.
    #[must_use]
    pub fn with_tool<T>(mut self, tool: T) -> Self
    where
        T: for<'c> Tool<Context<'c>> + 'run,
    {
        self.added.push(Box::new(tool));
        self
    }

    /// The tools `config` names, in its order, each holding its backend.
    ///
    /// # Errors
    /// A name in `config` is a built-in tool whose backend this builder was
    /// not given, or an entry offers a name two added tools share; nothing
    /// is built.
    pub fn build(self, config: &ToolsConfig) -> Result<Tools<ContextTool<'run>>> {
        let given = self.given;
        let mut added: Vec<Option<Box<ContextTool<'run>>>> =
            self.added.into_iter().map(Some).collect();
        let mut offered: Vec<Box<ContextTool<'run>>> = Vec::new();
        for pattern in config.patterns() {
            for slot in &mut added {
                let Some(name) = slot.as_ref().map(|tool| tool.name()) else {
                    continue;
                };
                if !pattern.matches(name) {
                    continue;
                }
                // An added tool is offered before a built-in of its name, so
                // a name already held here is another added tool's.
                if holds(&offered, name) {
                    return Err(BuildError::DuplicateTool(name.to_owned()));
                }
                offered.extend(slot.take());
            }
            given.built_ins(pattern, &mut offered)?;
        }
        Ok(Tools::new(offered))
    }
}

/// Whether `offered` already holds a tool named `name`.
fn holds(offered: &[Box<ContextTool<'_>>], name: &str) -> bool {
    offered.iter().any(|held| held.name() == name)
}

/// The backends a builder was given.
#[derive(Debug, Default, Clone, Copy)]
struct Given<'run> {
    env: Option<&'run dyn Env>,
    browser: Option<&'run dyn Browser>,
    sessions: Option<&'run Sessions>,
    repository: Option<&'run str>,
    image_input: bool,
    outbound: Option<&'run dyn Outbound>,
    search: Option<&'run dyn SearchBackend>,
    memory: Option<&'run dyn MemoryStore>,
    scheduler: Option<&'run dyn Scheduler>,
    channel: Option<&'run dyn Channel>,
    notifier: Option<&'run dyn Notifier>,
    agents: Option<&'run Agents>,
    subagents: Option<&'run dyn SubagentBackend>,
    limits: Limits,
}

impl<'run> Given<'run> {
    /// Appends to `offered` each built-in tool `pattern` matches that it does
    /// not hold yet: a name whose backend is missing refuses, and a family
    /// pattern passes over it.
    fn built_ins(
        self,
        pattern: &Pattern,
        offered: &mut Vec<Box<ContextTool<'run>>>,
    ) -> Result<(), MissingBackend> {
        for built_in in &catalog::TOOLS {
            let name = built_in.name;
            if !pattern.matches(name) || holds(offered, name) {
                continue;
            }
            match built_in.needs.iter().find(|needed| !self.gives(**needed)) {
                None => offered.extend(catalog::tool(&self, name)),
                Some(&backend) if matches!(pattern, Pattern::Name(_)) => {
                    return Err(MissingBackend {
                        tool: name.to_owned(),
                        backend,
                    });
                }
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// Whether the builder was given `backend`.
    const fn gives(self, backend: Backend) -> bool {
        match backend {
            Backend::Env => self.env.is_some(),
            Backend::Browser => self.browser.is_some(),
            Backend::Sessions => self.sessions.is_some(),
            Backend::Outbound => self.outbound.is_some(),
            Backend::Search => self.search.is_some(),
            Backend::Memory => self.memory.is_some(),
            Backend::Scheduler => self.scheduler.is_some(),
            Backend::Channel => self.channel.is_some(),
            Backend::Notifier => self.notifier.is_some(),
            Backend::Agents => self.agents.is_some(),
            Backend::Subagents => self.subagents.is_some(),
        }
    }
}

#[cfg(test)]
mod tests;
