//! A save is charged what it adds, and refused only once that passes its ceiling.

use super::save_ceilings::{Oversize, past};

#[test]
fn a_registration_adding_nothing_is_never_past_its_ceiling() {
    assert_eq!(past(100, 0, 100), None);
    assert_eq!(past(0, 0, 0), None);
}

#[test]
fn a_registration_carrying_the_save_past_its_ceiling_names_the_whole_save() {
    assert_eq!(
        past(60, 41, 100),
        Some(Oversize {
            new_bytes: 101,
            ceiling_bytes: 100
        })
    );
    assert_eq!(past(60, 40, 100), None, "the ceiling itself fits");
}

#[test]
fn a_sum_past_i64_is_past_every_ceiling() {
    assert_eq!(
        past(i64::MAX, 1, u64::MAX - 1),
        Some(Oversize {
            new_bytes: u64::MAX,
            ceiling_bytes: u64::MAX - 1
        })
    );
}
