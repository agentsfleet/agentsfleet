//! Apply the fleet preference to the assigned model, without changing the saved choice.

use af_wire::reasoning::{self, Effort, EffortFallback, Options};

use super::CheckedFleetWork;

impl CheckedFleetWork {
    pub(in crate::run) fn effort(&self) -> (Option<Effort>, Option<EffortFallback>) {
        let own = match self.acquired.model_override.as_deref() {
            Some(model) if model != self.installed.model_ref => None,
            _ => self.installed.reasoning_effort,
        };
        let resolved = &self.resolved;
        let configured = resolved.configured_effort;
        let Some(requested) = own.or(configured) else {
            return (None, None);
        };
        let profile = resolved.inference.as_ref().and_then(|settings| {
            reasoning::options(&resolved.provider, &resolved.model, settings, configured)
        });
        select(requested, configured, profile)
    }
}

fn select(
    requested: Effort,
    configured: Option<Effort>,
    profile: Option<Options>,
) -> (Option<Effort>, Option<EffortFallback>) {
    let supported = |level: &Effort| profile.is_some_and(|options| options.levels.contains(level));
    if supported(&requested) {
        return (Some(requested), None);
    }
    // Omit effort entirely unless the workspace explicitly set a usable default.
    let fallback = EffortFallback {
        requested,
        default_level: profile.map(|options| options.effective_default),
    };
    (configured.filter(supported), Some(fallback))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_effort_uses_only_a_supported_shared_setting() {
        let profile = Options {
            levels: &[Effort::Low, Effort::High, Effort::Max],
            provider_default: Effort::High,
            effective_default: Effort::Max,
        };
        let (applied, fallback) = select(Effort::Medium, Some(Effort::Max), Some(profile));
        assert_eq!(applied, Some(Effort::Max));
        assert_eq!(
            fallback,
            Some(EffortFallback {
                requested: Effort::Medium,
                default_level: Some(Effort::Max)
            })
        );
        assert_eq!(
            select(Effort::Low, Some(Effort::Max), Some(profile)),
            (Some(Effort::Low), None)
        );
        let provider = Options {
            effective_default: Effort::High,
            ..profile
        };
        for configured in [Some(Effort::Medium), None] {
            let (applied, fallback) = select(Effort::Medium, configured, Some(provider));
            assert_eq!(applied, None);
            assert_eq!(
                fallback,
                Some(EffortFallback {
                    requested: Effort::Medium,
                    default_level: Some(Effort::High)
                }),
            );
        }
    }
}
