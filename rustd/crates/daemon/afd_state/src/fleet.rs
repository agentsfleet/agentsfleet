//! Where a fleet stands in its life: the `fleet.fleets.status` spellings every
//! crate that reads or binds the column shares, so turn intake, approval,
//! ingress and the lifecycle name one word, not copies of it.

/// Where a fleet stands in its life.
///
/// A closed enum rather than a string: the statements here bind these as
/// parameters, so a typo is a compile error rather than a predicate that
/// silently matches no row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FleetStatus {
    /// Leasable, and the status every fleet is born in. The only status the
    /// runner's candidate query admits.
    Active,
    /// Terminal. Reached by an operator's archive or by the platform gate's
    /// trip; history stays readable, every further transition is refused, and
    /// nothing returns it to `active`.
    Archived,
}

impl FleetStatus {
    /// Every status, in lifecycle order.
    ///
    /// What [`FleetStatus::parse`] searches and what the census label set is
    /// held equal to; a member added here without its label fails that test.
    pub const ALL: [Self; 2] = [Self::Active, Self::Archived];

    /// The stored spelling — the bytes in the column, and on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }

    /// Whether this fleet will take new work.
    ///
    /// `active` and nothing else, exactly as `isRunnable`. The distinction is
    /// load-bearing on the steer: a message accepted for an archived fleet is a
    /// 202 whose run never happens, so the surface refuses loudly instead —
    /// see the ingress refusal in `handler::fleet::message_steer`.
    #[must_use]
    pub const fn is_runnable(self) -> bool {
        matches!(self, Self::Active)
    }

    /// The status a stored spelling names, if this daemon knows it.
    ///
    /// `None` rather than a default, because a row holding a status this build
    /// does not know is a fact worth refusing over: defaulting it would let a
    /// state this build cannot act on read as one it can.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.as_str() == raw)
    }
}

#[cfg(test)]
mod tests {
    use super::FleetStatus;

    /// `active` is the only runnable status, so the spelling turn intake binds
    /// for a runnable send cannot go stale.
    #[test]
    fn only_active_is_runnable() {
        let runnable: Vec<FleetStatus> = FleetStatus::ALL
            .into_iter()
            .filter(|status| status.is_runnable())
            .collect();
        assert_eq!(runnable, [FleetStatus::Active]);
    }

    #[test]
    fn every_status_round_trips_through_its_stored_spelling() {
        for status in FleetStatus::ALL {
            assert_eq!(FleetStatus::parse(status.as_str()), Some(status));
        }
    }

    /// A fleet is born active and ends archived; nothing waits in between.
    #[test]
    fn a_fleet_is_active_or_archived() {
        assert_eq!(
            FleetStatus::ALL,
            [FleetStatus::Active, FleetStatus::Archived]
        );
        assert_eq!(FleetStatus::parse("installing"), None);
    }

    #[test]
    fn an_unknown_spelling_is_refused_rather_than_defaulted() {
        assert_eq!(FleetStatus::parse("draining"), None);
        assert_eq!(FleetStatus::parse(""), None);
        assert_eq!(FleetStatus::parse("ACTIVE"), None);
    }
}
