//! An effort selection and the hosted deployments that support it.

use serde::{Deserialize, Serialize};

use crate::inference::{InferenceApi, ModelInference};

/// A request's explicit reasoning setting. Absence leaves the choice to the provider.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// Disable provider reasoning.
    Off,
    /// The least reasoning the model offers.
    Minimal,
    /// Low effort.
    Low,
    /// Medium effort.
    Medium,
    /// High effort.
    High,
    /// Extra high effort.
    XHigh,
    /// The most reasoning the model offers.
    Max,
}

impl Effort {
    const ALL: [Self; 7] = [
        Self::Off,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
        Self::Max,
    ];

    /// The stable name in fleet settings and the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    /// Read a configured effort by its stable name.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.as_str() == value)
    }
}

/// Records a run that used its model default instead of the requested effort.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffortFallback {
    /// The effort unavailable on the route that handled this turn.
    pub requested: Effort,
    /// The effective default when the deployment documents it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_level: Option<Effort>,
}

/// An explicit reset in a settings update.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Reset {
    /// Inherit the configured or provider default.
    Default,
}

/// An update either selects a level or clears the previous override.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Choice {
    /// Use this effort from the next run.
    Level(Effort),
    /// Clear the override.
    Inherit(Reset),
}

impl Choice {
    /// The override a write stores.
    #[must_use]
    pub const fn effort(self) -> Option<Effort> {
        match self {
            Self::Level(level) => Some(level),
            Self::Inherit(_) => None,
        }
    }
}

/// The choices and defaults shown for a workspace model.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Options {
    /// Supported explicit levels.
    pub levels: &'static [Effort],
    /// Documented provider behavior when effort is omitted.
    pub provider_default: Effort,
    /// Inherited level shown when a fleet has no override.
    pub effective_default: Effort,
}

const DEEPSEEK_LEVELS: &[Effort] = &[Effort::Low, Effort::High, Effort::Max];

/// Return the verified choices for the exact deployed endpoint.
///
/// The two hosted `DeepSeek` routes use the top-level Chat Completions effort
/// field. The provider guides document High on omission and Low, High and Max
/// as distinct settings. Arbitrary compatible endpoints get no profile.
#[must_use]
pub fn options(
    provider: &str,
    model: &str,
    inference: &ModelInference,
    configured: Option<Effort>,
) -> Option<Options> {
    if inference.api != InferenceApi::Chat || inference.dialect.is_some() {
        return None;
    }
    let endpoint = inference.base_url.trim_end_matches('/');
    let reviewed = matches!(
        (provider, model, endpoint),
        (
            "fireworks",
            "accounts/fireworks/models/deepseek-v4p1-flash",
            "https://api.fireworks.ai/inference/v1"
        ) | (
            "blazeinfer",
            "deepseek-ai/deepseek-v4.1-flash-1214",
            "https://blaze.e2enetworks.net/v1"
        )
    );
    reviewed.then_some(Options {
        levels: DEEPSEEK_LEVELS,
        provider_default: Effort::High,
        effective_default: configured
            .filter(|level| DEEPSEEK_LEVELS.contains(level))
            .unwrap_or(Effort::High),
    })
}
