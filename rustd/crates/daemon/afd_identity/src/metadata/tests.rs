//! Behavioural coverage for the signup metadata writeback.

use super::ProviderMetadata;
use crate::error::MetadataUnwritten;

/// The three outcomes an operator acts on differently.
///
/// A 401 is theirs to fix and a 404 is nobody's, which is why neither is
/// folded into the general failure: an operator reading `Unreachable` waits,
/// and one reading `Unauthorized` goes and looks at `CLERK_SECRET_KEY`.
#[test]
fn every_status_class_maps_to_the_outcome_it_is_repaired_by() {
    for ok in [200_u16, 201, 204, 299] {
        assert_eq!(ProviderMetadata::classify(ok), None, "{ok} is a success");
    }
    for refused in [401_u16, 403] {
        assert_eq!(
            ProviderMetadata::classify(refused),
            Some(MetadataUnwritten::Unauthorized),
            "{refused} is this daemon's own credential"
        );
    }
    assert_eq!(
        ProviderMetadata::classify(404),
        Some(MetadataUnwritten::UnknownSubject)
    );
    for outage in [300_u16, 400, 429, 500, 502, 503] {
        assert_eq!(
            ProviderMetadata::classify(outage),
            Some(MetadataUnwritten::Unreachable),
            "{outage} has no other reading"
        );
    }
}
