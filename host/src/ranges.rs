//! Ranges of a list, in units: range-alloc's allocator with this crate's rules around it (W711).
//!
//! A user keeps a list (a `Vec`, and a GPU buffer of the same size) and takes a range of it for
//! each run of values. A range stays where it is until the user gives it back, so a growth of
//! the list moves no range. The rules of this crate around range-alloc:
//!
//! - A range of length 0 is an empty range at 0: range-alloc panics on a length of 0, so the
//!   wrapper makes no call for it ([`Ranges::take`], [`Ranges::give`]).
//! - The growth rule is in one place ([`Ranges::grow_for`]).
//! - The live units and the end of the last range in use are counted for the user's report.
//!
//! W-C (W773) moves the allocators of pool.rs and render-link's cull.rs to this type.

use std::ops::Range;

use range_alloc::RangeAllocator;

/// The ranges of a list of `size` units.
#[derive(Debug)]
pub struct Ranges {
    allocator: RangeAllocator<u32>,
    /// The units of the ranges in use.
    live: u32,
}

impl Ranges {
    /// A list of `size` units, all of them free.
    pub fn new(size: u32) -> Ranges {
        Ranges {
            allocator: RangeAllocator::new(0..size),
            live: 0,
        }
    }

    /// The units of the list.
    pub fn size(&self) -> u32 {
        self.allocator.initial_range().end
    }

    /// The units of the ranges in use.
    pub fn live(&self) -> u32 {
        self.live
    }

    /// True when no range is in use.
    pub fn is_empty(&self) -> bool {
        self.live == 0 && self.allocator.is_empty()
    }

    /// The end of the last range in use: the user writes the list up to it. 0 when no range is
    /// in use. This walks the free ranges.
    pub fn end(&self) -> u32 {
        self.allocator.allocated_ranges().last().map_or(0, |range| range.end)
    }

    /// Takes a range of `len` units: the smallest free range that holds it (range-alloc's best
    /// fit; an exact fit ends the search). [`None`] when no free range holds it: grow the list
    /// with [`Ranges::grow_for`] and take again. A `len` of 0 gives the empty range 0..0.
    pub fn take(&mut self, len: u32) -> Option<Range<u32>> {
        if len == 0 {
            return Some(0..0);
        }
        let range = self.allocator.allocate_range(len).ok()?;
        self.live += len;
        Some(range)
    }

    /// Gives a range back. Its units are free at once. An empty range does nothing.
    pub fn give(&mut self, range: Range<u32>) {
        if range.is_empty() {
            return;
        }
        self.live -= range.end - range.start;
        self.allocator.free_range(range);
    }

    /// Grows the list so that a range of `len` units fits after the ranges in use. The new size
    /// is the next power of two of the larger of 2 x the size and the size + `len`. Returns the
    /// new size: the user grows its list and its GPU buffer to it. No range moves.
    pub fn grow_for(&mut self, len: u32) -> u32 {
        let size = self.size();
        let new_size = (size.saturating_mul(2)).max(size.saturating_add(len)).next_power_of_two();
        self.allocator.grow_to(new_size);
        new_size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// C1 of verdict 1043: a length of 0 makes no call to range-alloc, which panics on it.
    #[test]
    fn an_empty_range_is_taken_and_given_without_a_call() {
        let mut ranges = Ranges::new(8);
        assert_eq!(ranges.take(0), Some(0..0));
        ranges.give(0..0);
        ranges.give(5..5);
        assert!(ranges.is_empty());
        assert_eq!(ranges.live(), 0);
        // A list of size 0 takes an empty range too.
        let mut none = Ranges::new(0);
        assert_eq!(none.take(0), Some(0..0));
        assert_eq!(none.take(1), None);
    }

    /// C2 of verdict 1043: the take is a best fit. With free ranges of 10 units at 0 and of 4
    /// units at 20, a range of 4 units comes from the range at 20; a first fit takes 0..4.
    #[test]
    fn a_take_is_the_best_fit_and_not_the_first_fit() {
        let mut ranges = Ranges::new(64);
        let a = ranges.take(10).unwrap();
        let _b = ranges.take(10).unwrap();
        let c = ranges.take(4).unwrap();
        let _d = ranges.take(40).unwrap();
        assert_eq!((a.clone(), c.clone()), (0..10, 20..24));
        ranges.give(a);
        ranges.give(c);
        assert_eq!(ranges.take(4), Some(20..24));
        assert_eq!(ranges.take(4), Some(0..4));
    }

    /// Ranges given back join their neighbours: two given ranges side by side hold one range of
    /// their sum.
    #[test]
    fn given_ranges_join_their_neighbours() {
        let mut ranges = Ranges::new(30);
        let a = ranges.take(10).unwrap();
        let b = ranges.take(10).unwrap();
        let _c = ranges.take(10).unwrap();
        ranges.give(a);
        ranges.give(b);
        assert_eq!(ranges.take(20), Some(0..20));
        assert_eq!(ranges.live(), 30);
    }

    /// A full list grows by the rule, the ranges in use stay where they are, and the new range
    /// comes after them. The end and the live units follow the ranges in use.
    #[test]
    fn a_growth_keeps_every_range_in_place() {
        let mut ranges = Ranges::new(16);
        let a = ranges.take(10).unwrap();
        let b = ranges.take(6).unwrap();
        assert_eq!(ranges.take(5), None);
        assert_eq!(ranges.grow_for(5), 32);
        let c = ranges.take(5).unwrap();
        assert_eq!((a, b.clone(), c.clone()), (0..10, 10..16, 16..21));
        assert_eq!((ranges.size(), ranges.live(), ranges.end()), (32, 21, 21));
        // A range larger than the list: the size + len wins over 2 x the size.
        assert_eq!(ranges.grow_for(100), 256);
        ranges.give(c);
        assert_eq!(ranges.end(), 16);
        ranges.give(b);
        assert_eq!((ranges.live(), ranges.end()), (10, 10));
    }

    /// A list of size 0 grows to the next power of two of the first range.
    #[test]
    fn an_empty_list_grows_for_its_first_range() {
        let mut ranges = Ranges::new(0);
        assert_eq!(ranges.grow_for(5), 8);
        assert_eq!(ranges.take(5), Some(0..5));
    }
}
