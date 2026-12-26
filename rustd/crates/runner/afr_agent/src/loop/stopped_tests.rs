//! Which reason a stopped run keeps for its report.

use super::{OUT_OF_CREDIT, TIME_SPENT, kept};

// Value: protects=a person reads why the run really stopped; fails_when=a stop
// that came after the cause clears it, or a later cause is not recorded;
// seam=the rule `stops_for` keeps its reason by.
#[test]
fn a_stop_from_outside_leaves_the_reason_already_kept() {
    assert_eq!(
        kept(Some(OUT_OF_CREDIT), true, TIME_SPENT),
        Some(OUT_OF_CREDIT)
    );
    assert_eq!(kept(None, true, TIME_SPENT), None);
    assert_eq!(
        kept(Some(OUT_OF_CREDIT), false, TIME_SPENT),
        Some(TIME_SPENT)
    );
    assert_eq!(kept(None, false, TIME_SPENT), Some(TIME_SPENT));
}
