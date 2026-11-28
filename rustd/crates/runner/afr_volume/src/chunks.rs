//! One bit a chunk: which chunks of a volume a set names.

use bit_vec::BitVec;

/// A set of a volume's chunks, by index.
#[derive(Debug, Clone)]
pub(crate) struct Chunks(BitVec);

impl Chunks {
    /// No chunk of a volume of `count`.
    pub(crate) fn none(count: u64) -> Self {
        Self(BitVec::from_elem(place(count), false))
    }

    /// Every chunk of a volume of `count`.
    pub(crate) fn all(count: u64) -> Self {
        Self(BitVec::from_elem(place(count), true))
    }

    /// Whether it names chunk `index`; a chunk past the volume is never named.
    pub(crate) fn holds(&self, index: u64) -> bool {
        self.0.get(place(index)).unwrap_or(false)
    }

    /// Names chunk `index`; a chunk past the volume is left out.
    pub(crate) fn add(&mut self, index: u64) {
        let place = place(index);
        if place < self.0.len() {
            self.0.set(place, true);
        }
    }

    /// Names every chunk `other` names as well.
    pub(crate) fn merge(&mut self, other: &Self) {
        // Both are of one volume, so of one length.
        if self.0.len() == other.0.len() {
            self.0.or(&other.0);
        }
    }

    /// What it names, leaving it naming nothing.
    pub(crate) fn take(&mut self) -> Self {
        let taken = self.clone();
        self.0.fill(false);
        taken
    }

    /// Makes it the set of a volume of `count` chunks, each chunk it gains
    /// named when `named` says so; a set never loses a chunk.
    pub(crate) fn grow(&mut self, count: u64, named: bool) {
        if let Some(more) = place(count).checked_sub(self.0.len()) {
            self.0.grow(more, named);
        }
    }

    /// Each chunk it names, in volume order.
    pub(crate) fn each(&self) -> impl Iterator<Item = u64> + '_ {
        (0_u64..)
            .zip(self.0.iter())
            .filter_map(|(index, named)| named.then_some(index))
    }
}

/// A chunk's index as a position in the set; one no host addresses names
/// no chunk.
fn place(index: u64) -> usize {
    usize::try_from(index).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::Chunks;

    #[test]
    fn a_set_names_what_was_added_and_nothing_past_the_volume() {
        let mut set = Chunks::none(10);
        set.add(3);
        set.add(9);
        set.add(10);
        let mut other = Chunks::none(10);
        other.add(0);
        let mut another = Chunks::none(11);
        another.add(5);

        set.merge(&other);
        set.merge(&another);

        assert_eq!(set.each().collect::<Vec<_>>(), [0, 3, 9]);
        assert!(set.holds(3) && !set.holds(4) && !set.holds(10));
        assert!(!set.holds(u64::MAX));
        let taken = set.take();
        assert_eq!(taken.each().count(), 3);
        assert_eq!(set.each().count(), 0);
        assert_eq!(Chunks::all(4).each().collect::<Vec<_>>(), [0, 1, 2, 3]);
        let mut grown = Chunks::none(2);
        grown.add(1);
        grown.grow(4, true);
        grown.grow(3, false);
        assert_eq!(grown.each().collect::<Vec<_>>(), [1, 2, 3]);
        assert!(
            !grown.holds(4),
            "a set never shrinks, nor grows past what was asked"
        );
    }
}
