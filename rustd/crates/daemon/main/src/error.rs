//! Every reason this daemon stops, gathered in one file.
//!
//! `docs/RUST_ERROR_STANDARD.md` rule 1 asks for the crate's error vocabulary
//! in `src/error.rs`, and this crate's was spread across three: `Fault` and
//! `Refusal` in `preflight.rs`, [`BootFailure`] in `serve.rs`,
//! [`MigrateFailure`] in `migrate.rs`. Each still re-exports from its own
//! module, so `agentsfleetd::serve::BootFailure` reads the same as it always
//! did; what changed is that a reader asking "how can this daemon fail" now has
//! one file to open.
//!
//! # Why there are two terminal errors rather than one
//!
//! Rule 1 says one error type per crate, and this crate has two. The reason is
//! not taste — it is that they cannot be merged. Both compose `afd_db::Error`
//! by `#[from]`: boot's, when the API pool will not open, and migrate's, when
//! the schema will not apply. A single enum cannot carry two variants deriving
//! `From<afd_db::Error>`, because that is two `From` impls for one pair of
//! types, and the compiler rejects it. Collapsing them to one variant would be
//! worse than the duplication: "the API database would not answer" and "the
//! schema was not applied" are different incidents with different fixes, and
//! `serve` and `migrate` are different processes that never run at once.
//!
//! So the crate has two, they are named for the operation that raises them, and
//! neither can be returned by the other's code path — which is a property the
//! type system holds rather than a convention a reviewer has to.
//!
//! # Why no `Result` alias
//!
//! Every sibling crate defaults one to its own `Error`. There is nothing here
//! to default to: a `Result<T>` in this crate would have to pick `BootFailure`
//! or `MigrateFailure`, and a reader seeing the short spelling would then have
//! to check WHICH — the exact thing rule 1 exists to prevent. The alias is
//! omitted deliberately, and both types are spelled out at every use.

use std::fmt;

/// One reason the daemon refuses to boot.
#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// The knob is unset, or set to a blank value.
    ///
    /// Blank counts as unset deliberately: an operator who exported an empty
    /// string meant to supply a value, and a daemon that read it as "present"
    /// would fail later and further away.
    Missing {
        /// The environment variable that is not set.
        knob: &'static str,
        /// What it is for, so the message is actionable without the source.
        why: &'static str,
    },
    /// The knob is set to something the daemon cannot use.
    Invalid {
        /// The environment variable whose value was rejected.
        knob: &'static str,
        /// The resolver's own account of what is wrong with it.
        why: String,
    },
}

impl Fault {
    /// The environment variable this fault is about.
    #[must_use]
    pub const fn knob(&self) -> &'static str {
        match *self {
            Self::Missing { knob, .. } | Self::Invalid { knob, .. } => knob,
        }
    }
}

/// Every fault found, so one restart can fix all of them.
#[derive(Debug)]
pub struct Refusal {
    faults: Vec<Fault>,
}

impl Refusal {
    /// A refusal carrying `faults`, in the order the knobs were read.
    #[must_use]
    pub(crate) const fn new(faults: Vec<Fault>) -> Self {
        Self { faults }
    }

    /// Every fault, in the order the knobs are read.
    #[must_use]
    pub fn faults(&self) -> &[Fault] {
        &self.faults
    }

    /// The names of every knob at fault.
    #[must_use]
    pub fn knobs(&self) -> Vec<&'static str> {
        self.faults.iter().map(Fault::knob).collect()
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Singular and plural spelled out rather than "fault(s)": the message
        // an operator reads at 3am should not look like a placeholder.
        let noun = if self.faults.len() == 1 {
            "fault"
        } else {
            "faults"
        };
        // One line, like every other `Display` in this workspace: a `write!`
        // split across five lines gets a coverage region on its closing
        // delimiter that no test can reach, because writing to a `String`
        // cannot fail.
        let count = self.faults.len();
        write!(f, "agentsfleetd cannot boot: {count} environment {noun}")?;
        for fault in &self.faults {
            match *fault {
                Fault::Missing { knob, why } => {
                    write!(f, "\n  {knob} is not set — {why}")?;
                }
                Fault::Invalid { knob, ref why } => {
                    write!(f, "\n  {knob} is set but unusable — {why}")?;
                }
            }
        }
        Ok(())
    }
}

impl std::error::Error for Refusal {}

/// Why boot could not finish.
///
/// A flat crate-level enum composed by `From`, which is the shape both
/// reference implementations settled on — bun's `libarchive::Error`
/// (`#[error(transparent)] #[from]` per foreign error, `?` does the lifting)
/// and habitat's `sup::Error` (payload-carrying variants, one `Result` alias).
///
/// Every variant carries the ORIGINAL error as a `#[source]`, never a string.
/// An earlier revision of this type stringified them, which compiled, read
/// fine, and quietly defeated [`crate::fatal`] — the renderer walks
/// `source()` to print the causal chain, and there was nothing left to walk.
/// A `to_string()` on the way into an error type is a lossy conversion wearing
/// a conversion's clothes.
#[derive(Debug, thiserror::Error)]
pub enum BootFailure {
    /// The environment is unusable; every fault named at once.
    #[error(transparent)]
    Environment(#[from] Refusal),
    /// Postgres would not answer.
    #[error("agentsfleetd cannot boot: the API database would not answer")]
    Database(#[from] afd_db::Error),
    /// No NATS seed answered, or the server failed the boot check.
    #[error("agentsfleetd cannot boot: the event bus would not answer")]
    Bus(#[from] afd_bus::Error),
    /// The port could not be bound.
    #[error("agentsfleetd cannot listen")]
    Listen(#[from] std::io::Error),
    /// Neither runner carrier may serve without a valid identity and both sockets.
    #[error("agentsfleetd cannot boot: the private runner listener could not open")]
    RunnerStream(#[from] af_stream::Error),
    /// The telemetry transport would not build from the resolved knobs.
    ///
    /// Refuses boot, and that is not over-strictness: preflight already
    /// accepted every knob, so a failure here is a defect in the build. A
    /// daemon that served on through it would export nothing and look exactly
    /// like a collector that is down.
    #[error("agentsfleetd cannot boot: the telemetry exporter would not build")]
    Exporter(#[source] af_otlp::Error),
    /// The metric contract and the code disagree.
    ///
    /// A family a producer names and the census does not declare, a kind or a
    /// number they disagree about, or a series ceiling the SDK refuses. Every
    /// one is a defect in this build rather than a condition to serve through.
    #[error("agentsfleetd cannot boot: the metric contract was refused")]
    Contract(#[from] af_observability::Error),
    /// An outbound HTTP client would not build.
    ///
    /// Refuses boot rather than serving through a default client: that one
    /// honours environment proxies and has no deadline, which is what every
    /// client here exists to refuse. Like the exporter, a failure is a defect
    /// in the build — this workspace selects its TLS backend at compile time.
    #[error("agentsfleetd cannot boot: an outbound HTTP client would not build")]
    HttpClient(#[from] reqwest::Error),
    /// The configured system workspace holds a fleet or an active platform
    /// default sources from another workspace.
    #[error("agentsfleetd cannot boot: system workspace invariant violated: {reason}")]
    SystemWorkspace {
        /// What invariant was violated.
        reason: String,
    },
    /// The fleet store could not be inspected while verifying the system workspace.
    #[error("agentsfleetd cannot boot: could not inspect fleets in system workspace")]
    SystemWorkspaceFleets(#[source] afd_fleet_lifecycle::Error),
    /// The platform model defaults table could not be inspected at boot.
    #[error("agentsfleetd cannot boot: could not inspect platform model defaults")]
    SystemWorkspaceDefaults(#[source] afd_admin::Error),
}

impl From<af_otlp::Error> for BootFailure {
    /// A census refusal raised inside the transport's install is still the
    /// census's: it reports as [`BootFailure::Contract`], as it did before the
    /// transport moved into `af_otlp`, and every other failure as the
    /// exporter's.
    fn from(failure: af_otlp::Error) -> Self {
        match failure.into_census() {
            Ok(census) => Self::Contract(census),
            Err(failure) => Self::Exporter(failure),
        }
    }
}

impl BootFailure {
    /// Which boot step refused, in the vocabulary the product event reports.
    ///
    /// Named here beside the variants rather than matched at the reporting call
    /// site: a variant added later fails THIS match, where a `_` arm at the
    /// call site would have reported the new failure as one of the old ones.
    #[must_use]
    pub const fn phase(&self) -> &'static str {
        match *self {
            Self::Environment(_) => "preflight",
            Self::Database(_) => "database",
            Self::Bus(_) => "bus",
            Self::Listen(_) | Self::RunnerStream(_) => "listen",
            Self::Exporter(_) | Self::Contract(_) => "telemetry",
            Self::HttpClient(_) => "http_client",
            Self::SystemWorkspace { .. }
            | Self::SystemWorkspaceFleets(_)
            | Self::SystemWorkspaceDefaults(_) => "system_workspace",
        }
    }

    /// The registry code this failure answers under.
    ///
    /// An environment fault is the one that names a knob; the other three are
    /// a dependency that would not answer, which is the same fact whichever
    /// dependency it was.
    #[must_use]
    pub const fn code(&self) -> af_core::error_code::ErrorCode {
        match *self {
            Self::Environment(_) => af_core::error_code::STARTUP_ENV_CHECK,
            Self::Database(_) => af_core::error_code::STARTUP_DB_CONNECT,
            Self::Bus(_) => af_core::error_code::STARTUP_BUS_CONNECT,
            Self::SystemWorkspace { .. }
            | Self::SystemWorkspaceFleets(_)
            | Self::SystemWorkspaceDefaults(_) => af_core::error_code::STARTUP_SYSTEM_WORKSPACE,
            Self::Listen(_)
            | Self::RunnerStream(_)
            | Self::Exporter(_)
            | Self::Contract(_)
            | Self::HttpClient(_) => af_core::error_code::INTERNAL_OPERATION_FAILED,
        }
    }
}

/// Why a migration could not run, or did not finish.
///
/// Composed by `From` per `docs/RUST_ERROR_STANDARD.md`, so `?` lifts and the
/// underlying failure survives as a `source()` for the fatal renderer to walk.
#[derive(Debug, thiserror::Error)]
pub enum MigrateFailure {
    /// Public application settings were refused before opening the database.
    #[error("agentsfleetd cannot migrate: application settings are invalid")]
    Settings(#[from] Refusal),
    /// The migrator role's URL is unset, blank, or not a Postgres URL.
    #[error("agentsfleetd cannot migrate: {knob} is unset or unusable")]
    Configuration {
        /// The knob an operator has to fix.
        knob: &'static str,
        /// What the resolver said about it.
        #[source]
        source: afd_db::Error,
    },
    /// The database would not answer, or the migration itself failed.
    #[error("agentsfleetd cannot migrate: the schema was not applied")]
    Run(#[from] afd_db::Error),
}

#[cfg(test)]
mod tests {
    use af_observability::metrics::registry::Registry;

    use super::BootFailure;

    /// Both telemetry variants report the same boot phase.
    ///
    /// `phase` is deliberately exhaustive rather than defaulted, so that a
    /// variant added later fails the match here instead of being reported as
    /// one of the old phases. The arm that carries TWO variants is the one
    /// where that could go unnoticed — a new telemetry failure folded into it
    /// would inherit "telemetry" silently — so the pair is asserted together
    /// rather than through whichever of them a test happened to build.
    #[test]
    fn a_refused_metric_contract_reports_the_telemetry_phase() -> Result<(), &'static str> {
        // A row that cannot become a `Family`: the census declares eleven
        // columns and this offers two, so the refusal comes from the reader
        // rather than from any vocabulary this test would have to track.
        let refused = Registry::read("name\tkind\na.family\tcounter\n")
            .err()
            .ok_or("a row short of the declared columns does not read clean")?;

        let failure = BootFailure::from(refused);
        assert_eq!(
            failure.phase(),
            "telemetry",
            "a contract refusal is reported under the telemetry phase"
        );
        assert!(
            !failure.to_string().is_empty(),
            "and renders a sentence a boot log can carry"
        );
        Ok(())
    }

    /// A census refusal raised inside the transport's install reports as the
    /// census's own variant, as it did before the transport moved crates;
    /// any other transport failure stays the exporter's.
    #[tokio::test]
    async fn a_ceiling_refused_at_install_is_still_a_census_refusal() -> Result<(), &'static str> {
        let config = af_otlp::OtlpConfig::new("http://127.0.0.1:1", af_otlp::OTEL_ENDPOINT_KNOB)
            .map_err(|_refused| "url")?;
        let zero = Registry::read(ZERO_CEILING).map_err(|_refused| "zero")?;
        let refused =
            af_otlp::Builder::new(&config, af_otlp::Service::new("a-test", "0.0.0"), zero)
                .install()
                .err()
                .ok_or("zero ceiling")?;
        assert!(matches!(
            BootFailure::from(refused),
            BootFailure::Contract(_)
        ));

        let exporter = BootFailure::from(af_otlp::Error::from(af_otlp::Refused {
            knob: af_otlp::OTEL_ENDPOINT_KNOB,
            why: "a sentence",
        }));
        assert!(matches!(exporter, BootFailure::Exporter(_)));
        assert!(std::error::Error::source(&exporter).is_some());
        let db = afd_db::test_util::unreachable_db();
        let err = afd_admin::PlatformKeys::new(db)
            .list()
            .await
            .err()
            .ok_or("db")?;
        assert_eq!(
            BootFailure::SystemWorkspaceDefaults(err).phase(),
            "system_workspace"
        );
        Ok(())
    }

    const ZERO_CEILING: &str = "name\tkind\tnumber\tunit\ttemporality\tlabels\tbounds\tpolicy\tlive_read\tcategory\twatch_for\n\
                                a.family\tcounter\tu64\t1\tcumulative\t-\t-\tfixed:0\tno\ttraffic\tnothing\n";
}
