//! A storage buffer of lists, one list for each geometry, that the vertex shader reads from one
//! binding: the bone influences of the shapes that a packed vertex cannot hold
//! (`influences.rs`), and the tangents of the vertices (`tangents.rs`, W767). A geometry finds
//! its list by its first entry, and [`StorageLists::put`] gives that entry.
//!
//! The buffer grows when no range has room. The offsets stay valid, and the frame group binds
//! the new buffer. A copy of the bytes stays here for that write, so the growth needs no
//! encoder (`queue.write_buffer` lands before the commands of the frame).

use crate::objects::Create;
use crate::pool;

/// The alignment of a list in bytes: an entry of the bone influences (a u32 and an f32). A
/// list of 4-byte words (the tangents) takes the same alignment.
pub(crate) const ALIGN: u64 = 8;
/// The room of the buffer at first: it grows when the game shows such geometries.
const FIRST_BYTES: u64 = 1 << 12;

/// A range of the lists, to give back: the offset and the size in bytes.
pub(crate) type ListRange = (u64, u64);

/// The room of the lists and a copy of their bytes.
struct ListSpace {
    bytes: Vec<u8>,
    free: Vec<(u64, u64)>,
    used: u64,
    grown: u32,
}

impl ListSpace {
    fn new(size: u64) -> ListSpace {
        ListSpace {
            bytes: vec![0; size as usize],
            free: vec![(0, size)],
            used: 0,
            grown: 0,
        }
    }

    /// Takes a range for the bytes and copies them there: the range, and true when the room
    /// grew. The old bytes keep their offsets.
    fn put(&mut self, list: &[u8]) -> (ListRange, bool) {
        let size = (list.len() as u64).max(ALIGN);
        let mut grew = false;
        let at = match pool::carve(&mut self.free, size, ALIGN) {
            Some(at) => at,
            None => {
                let old = self.bytes.len() as u64;
                let new = (old + size).next_power_of_two();
                self.bytes.resize(new as usize, 0);
                pool::merge(&mut self.free, old, new - old);
                self.grown += 1;
                grew = true;
                pool::carve(&mut self.free, size, ALIGN).expect("the new room has the range")
            }
        };
        self.bytes[at as usize..at as usize + list.len()].copy_from_slice(list);
        self.used += size;
        ((at, size), grew)
    }

    /// Writes the bytes again into their range, which they fill.
    fn rewrite(&mut self, range: ListRange, list: &[u8]) {
        self.bytes[range.0 as usize..range.0 as usize + list.len()].copy_from_slice(list);
    }

    fn give(&mut self, range: ListRange) {
        pool::merge(&mut self.free, range.0, range.1);
        self.used -= range.1;
    }
}

pub(crate) struct StorageLists {
    pub(crate) buffer: wgpu::Buffer,
    label: &'static str,
    space: ListSpace,
}

fn make_buffer(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl StorageLists {
    pub(crate) fn new(device: &wgpu::Device, label: &'static str) -> StorageLists {
        StorageLists {
            buffer: make_buffer(device, label, FIRST_BYTES),
            label,
            space: ListSpace::new(FIRST_BYTES),
        }
    }

    /// Takes a range for the list, and writes it. Returns the range, and the first entry of
    /// the list for entries of `entry_bytes` (a divisor of [`ALIGN`]).
    pub(crate) fn put(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        list: &[u8],
        entry_bytes: u64,
    ) -> (ListRange, u32) {
        debug_assert_eq!(ALIGN % entry_bytes, 0);
        let (range, grew) = self.space.put(list);
        if grew {
            self.buffer = make_buffer(device, self.label, self.space.bytes.len() as u64);
            queue.write_buffer(&self.buffer, 0, &self.space.bytes);
        } else if !list.is_empty() {
            queue.write_buffer(&self.buffer, range.0, list);
        }
        (range, (range.0 / entry_bytes) as u32)
    }

    /// Writes a list again into its range: a new version of a geometry with the same layout,
    /// whose draws keep their first entry. The list fills the range as the first put did.
    pub(crate) fn rewrite(&mut self, queue: &wgpu::Queue, range: ListRange, list: &[u8]) {
        self.space.rewrite(range, list);
        if !list.is_empty() {
            queue.write_buffer(&self.buffer, range.0, list);
        }
    }

    /// Gives a range back, after the frame that may still use it.
    pub(crate) fn give(&mut self, range: ListRange) {
        self.space.give(range);
    }

    /// The word at `index` (4 bytes each) of the copy of the bytes, for the tests.
    #[cfg(test)]
    pub(crate) fn word(&self, index: u32) -> u32 {
        let at = index as usize * 4;
        u32::from_le_bytes(self.space.bytes[at..at + 4].try_into().expect("four bytes"))
    }

    /// For the report: the bytes in use, the room of the buffer, and how many times it grew.
    pub(crate) fn report(&self) -> (u64, u64, u32) {
        (self.space.used, self.space.bytes.len() as u64, self.space.grown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(bytes: usize, fill: u8) -> Vec<u8> {
        vec![fill; bytes]
    }

    /// A list that does not fit grows the room, and the lists before it keep their offset and
    /// their bytes: the vertices that name them are not written again.
    #[test]
    fn the_room_grows_and_the_old_lists_stay() {
        let mut space = ListSpace::new(64);
        let (a, a_grew) = space.put(&list(32, 0xAA));
        assert_eq!((a, a_grew), ((0, 32), false));
        let (b, b_grew) = space.put(&list(800, 0xBB));
        assert!(b_grew);
        assert_eq!(space.grown, 1);
        assert_eq!(b.0 % ALIGN, 0);
        assert!(space.bytes.len() as u64 >= 32 + 800);
        assert!(space.bytes[..32].iter().all(|&byte| byte == 0xAA));
        assert!(space.bytes[b.0 as usize..(b.0 + b.1) as usize]
            .iter()
            .all(|&byte| byte == 0xBB));
        assert_eq!(space.used, 832);
    }

    /// A range given back serves the next list, with no growth.
    #[test]
    fn a_range_given_back_is_used_again() {
        let mut space = ListSpace::new(64);
        let (a, _) = space.put(&list(64, 1));
        space.give(a);
        assert_eq!(space.used, 0);
        let (b, grew) = space.put(&list(64, 2));
        assert!(!grew);
        assert_eq!(b, a);
        assert_eq!(space.grown, 0);
    }

    /// A list of 4-byte words of an odd count (the tangents of 3 vertices) takes a range at
    /// the alignment, and the next list starts at the alignment too.
    #[test]
    fn a_list_of_words_keeps_the_alignment() {
        let mut space = ListSpace::new(64);
        let (a, _) = space.put(&list(12, 3));
        let (b, _) = space.put(&list(8, 4));
        assert_eq!(a, (0, 12));
        assert_eq!(b.0 % ALIGN, 0);
        assert!(b.0 >= 12);
    }

    /// A rewrite changes the bytes of the range and of no other list.
    #[test]
    fn a_rewrite_changes_only_its_range() {
        let mut space = ListSpace::new(64);
        let (a, _) = space.put(&list(16, 1));
        let (b, _) = space.put(&list(16, 2));
        space.rewrite(a, &list(16, 9));
        assert!(space.bytes[a.0 as usize..(a.0 + 16) as usize].iter().all(|&byte| byte == 9));
        assert!(space.bytes[b.0 as usize..(b.0 + 16) as usize].iter().all(|&byte| byte == 2));
    }
}
