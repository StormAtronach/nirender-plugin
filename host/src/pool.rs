//! Pools of GPU buffers for the geometry of the game: the vertices of all meshes in a few
//! large buffers, the indexes in others, so that a draw binds no vertex or index buffer of
//! its own (the draw names its base vertex and first index). A
//! range goes back to its pool when the geometry record that took it is replaced, one frame
//! later, when the GPU is done with the draws that used it. The ranges of a chunk are
//! [`Ranges`] in bytes (W773).

use crate::objects::Create;
use crate::ranges::Ranges;
use std::rc::Rc;

/// A range of a buffer of a pool, taken for one geometry record.
pub struct Range {
    pub buffer: Rc<wgpu::Buffer>,
    pub offset: u64,
    pub size: u64,
}

struct Chunk {
    buffer: Rc<wgpu::Buffer>,
    /// The ranges of the buffer, in bytes.
    ranges: Ranges,
}

pub struct Pool {
    label: &'static str,
    usage: wgpu::BufferUsages,
    chunk_size: u64,
    chunks: Vec<Chunk>,
    /// The bytes in use.
    pub used: u64,
    /// The most bytes in use since the last memory report.
    pub peak_used: crate::gpu::Peak,
    /// The gives of a range of a buffer that is not a chunk of this pool: they do nothing.
    pub ignored_gives: u64,
}

/// Writes `bytes` at `at`, with zeros after them up to `size` (a multiple of 4).
fn write_padded(queue: &wgpu::Queue, buffer: &wgpu::Buffer, at: u64, bytes: &[u8], size: u64) {
    if bytes.len() as u64 == size {
        queue.write_buffer(buffer, at, bytes);
    } else {
        let mut padded = bytes.to_vec();
        padded.resize(size as usize, 0);
        queue.write_buffer(buffer, at, &padded);
    }
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// The alignment of a range: a multiple of the stride of its vertices (so that the base
/// vertex is a whole number) and of 4 (a write of the queue needs it).
fn alignment(align: u64) -> u64 {
    let align = align.max(1);
    align * 4 / gcd(align, 4)
}

/// The bytes of a chunk as the units of its [`Ranges`].
fn chunk_units(bytes: u64) -> u32 {
    u32::try_from(bytes).expect("a chunk of a pool has fewer than 2^32 bytes")
}

/// Takes `size` bytes at a multiple of `align` in the first chunk that holds them (the best fit
/// in that chunk): the index of the chunk and the offset, or [`None`] when no chunk has room.
fn take_in<'a>(chunks: impl Iterator<Item = &'a mut Ranges>, size: u32, align: u32) -> Option<(usize, u32)> {
    chunks
        .enumerate()
        .find_map(|(index, ranges)| ranges.take_aligned(size, align).map(|range| (index, range.start)))
}

impl Pool {
    pub fn new(label: &'static str, usage: wgpu::BufferUsages, chunk_size: u64) -> Pool {
        Pool {
            label,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            chunk_size,
            chunks: Vec::new(),
            used: 0,
            peak_used: crate::gpu::Peak::default(),
            ignored_gives: 0,
        }
    }

    pub fn chunks(&self) -> usize {
        self.chunks.len()
    }

    pub fn capacity(&self) -> u64 {
        self.chunks.iter().map(|chunk| chunk.buffer.size()).sum()
    }

    /// Takes a range for `bytes` at an offset that is a multiple of `align` and of 4, writes
    /// the bytes there, and returns the range. A new chunk when no chunk has room.
    pub fn take(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8], align: u64) -> Range {
        let align = alignment(align);
        let size = (bytes.len() as u64).next_multiple_of(4).max(4);
        let (size_units, align_units) = (chunk_units(size), chunk_units(align));
        let found = take_in(self.chunks.iter_mut().map(|chunk| &mut chunk.ranges), size_units, align_units);
        let (index, at) = match found {
            Some(found) => found,
            None => {
                let chunk_size = self.chunk_size.max(size + align);
                let buffer = device.counted_buffer(&wgpu::BufferDescriptor {
                    label: Some(self.label),
                    size: chunk_size,
                    usage: self.usage,
                    mapped_at_creation: false,
                });
                let mut ranges = Ranges::new(chunk_units(chunk_size));
                let range = ranges
                    .take_aligned(size_units, align_units)
                    .expect("a new chunk has room for its first range");
                self.chunks.push(Chunk {
                    buffer: Rc::new(buffer),
                    ranges,
                });
                (self.chunks.len() - 1, range.start)
            }
        };
        let at = at as u64;
        let buffer = &self.chunks[index].buffer;
        write_padded(queue, buffer, at, bytes, size);
        self.used += size;
        self.peak_used.note(self.used);
        Range {
            buffer: buffer.clone(),
            offset: at,
            size,
        }
    }

    /// Writes `bytes` into a range it took before, when they take the same room. False, and
    /// nothing written, when they do not.
    pub fn rewrite(queue: &wgpu::Queue, range: &Range, bytes: &[u8]) -> bool {
        if (bytes.len() as u64).next_multiple_of(4).max(4) != range.size {
            return false;
        }
        write_padded(queue, &range.buffer, range.offset, bytes, range.size);
        true
    }

    /// Gives a range back. A range of a buffer that is not a chunk of this pool is ignored, and
    /// counted in [`Pool::ignored_gives`].
    pub fn give(&mut self, range: &Range) {
        let Some(chunk) = self.chunks.iter_mut().find(|chunk| Rc::ptr_eq(&chunk.buffer, &range.buffer)) else {
            self.ignored_gives += 1;
            return;
        };
        let start = chunk_units(range.offset);
        chunk.ranges.give(start..start + chunk_units(range.size));
        self.used -= range.size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alignment_is_a_multiple_of_the_stride_and_of_four() {
        assert_eq!(alignment(36), 36);
        assert_eq!(alignment(28), 28);
        assert_eq!(alignment(30), 60);
        assert_eq!(alignment(1), 4);
        assert_eq!(alignment(2), 4);
        assert_eq!(alignment(0), 4);
    }

    /// Takes one range in one chunk: its offset.
    fn take_one(ranges: &mut Ranges, size: u32, align: u32) -> Option<u32> {
        take_in(std::iter::once(ranges), size, align).map(|(_, at)| at)
    }

    #[test]
    fn ranges_come_out_aligned_and_apart() {
        let mut ranges = Ranges::new(1000);
        let a = take_one(&mut ranges, 100, 36).unwrap();
        let b = take_one(&mut ranges, 100, 36).unwrap();
        let c = take_one(&mut ranges, 8, 4).unwrap();
        assert_eq!(a % 36, 0);
        assert_eq!(b % 36, 0);
        assert_eq!(c % 4, 0);
        let taken = [(a, 100), (b, 100), (c, 8)];
        for (i, &(x, n)) in taken.iter().enumerate() {
            for &(y, m) in &taken[i + 1..] {
                assert!(x + n <= y || y + m <= x, "{taken:?}");
            }
        }
        assert_eq!(ranges.free_units() + 208, 1000);
    }

    /// N1 of verdict 1052: in a chunk the take is the best fit. Free ranges of 400 bytes at 0
    /// and of 100 bytes at 500: a range of 100 bytes comes from 500; a first fit takes 0.
    #[test]
    fn a_take_in_a_chunk_is_the_best_fit() {
        let mut ranges = Ranges::new(1000);
        let a = take_one(&mut ranges, 400, 4).unwrap();
        let _b = take_one(&mut ranges, 100, 4).unwrap();
        let c = take_one(&mut ranges, 100, 4).unwrap();
        let _d = take_one(&mut ranges, 400, 4).unwrap();
        assert_eq!((a, c), (0, 500));
        ranges.give(0..400);
        ranges.give(500..600);
        assert_eq!(take_one(&mut ranges, 100, 4), Some(500));
        assert_eq!(take_one(&mut ranges, 100, 4), Some(0));
    }

    /// The first chunk with room takes the range; a later chunk only when the earlier ones
    /// have none.
    #[test]
    fn the_first_chunk_with_room_takes_the_range() {
        let mut chunks = vec![Ranges::new(100), Ranges::new(100)];
        assert_eq!(take_in(chunks.iter_mut(), 80, 4), Some((0, 0)));
        assert_eq!(take_in(chunks.iter_mut(), 40, 4), Some((1, 0)));
        assert_eq!(take_in(chunks.iter_mut(), 20, 4), Some((0, 80)));
        assert_eq!(take_in(chunks.iter_mut(), 80, 4), None);
    }

    /// Every range given back leaves every chunk empty, with the ranges joined.
    #[test]
    fn every_range_given_back_leaves_the_chunks_empty() {
        let mut chunks = vec![Ranges::new(1000), Ranges::new(1000)];
        let mut taken = Vec::new();
        for (size, align) in [(100, 36), (500, 4), (300, 28), (600, 60), (8, 4), (200, 4)] {
            let (index, at) = take_in(chunks.iter_mut(), size, align).unwrap();
            taken.push((index, at, size));
        }
        assert!(taken.iter().any(|&(index, ..)| index == 1), "{taken:?}");
        for (index, at, size) in taken.into_iter().rev() {
            chunks[index].give(at..at + size);
        }
        for ranges in &mut chunks {
            assert!(ranges.is_empty());
            assert_eq!(ranges.take(1000), Some(0..1000));
        }
    }

    #[test]
    fn no_room_gives_none() {
        let mut ranges = Ranges::new(100);
        assert_eq!(take_one(&mut ranges, 101, 4), None);
        assert_eq!(take_one(&mut ranges, 100, 4), Some(0));
        assert_eq!(ranges.free_units(), 0);
        assert_eq!(take_one(&mut ranges, 4, 4), None);
    }
}
