//! The land grid of W811 (design w811-near-ground-v2, section 10.3): the texture of each
//! 512-unit square of the 3 x 3 loaded cells, from the plugin's [`tag::LAND_GRID`] record, as
//! slots of the frame's texture arrays in a storage buffer for the land's shader.
//!
//! The record is the one home of the grid's origin and of its textures. "None", or no record
//! yet, means no grid: the land draws as before the grid. The plugin sends a record only when the
//! grid changed, so the helper keeps the last one.
//!
//! The buffer: the origin in squares (2 i32), then [`tag::LAND_GRID_SQUARES`] slots, row by row
//! from the origin (index `(y - origin y) * 48 + (x - origin x)`). A slot of 0 is "no land": the
//! shader takes the own square's texture there. Slot 0 of the arrays is white, so no land
//! texture has it. A square whose handle got slot 0 (an unknown handle, or a full array:
//! [`Renderer::frame_texture_slot`]) is written as no land, never as white, and counted.
//!
//! The slots are taken at the start of the frame, before the first draw: each new slot makes the
//! frame's texture groups again ([`Renderer::forget_array_groups`]). A record that changes the
//! grid in the frame takes its slots at once (it comes at the start of the world scene).

use crate::objects::Create;
use crate::{tag, word, LandBlendMode, Renderer};

/// The bytes of the buffer: the origin, then the slots.
const BUFFER_BYTES: usize = 8 + tag::LAND_GRID_SQUARES * 4;

/// The grid, its slots and its buffer.
pub(crate) struct LandGrid {
    /// The origin and the texture handles of the last record; `None` for "none" or no record.
    grid: Option<([i32; 2], Box<[u32; tag::LAND_GRID_SQUARES]>)>,
    /// The bytes of the buffer as last written; empty when nothing was written.
    written: Vec<u8>,
    buffer: Option<wgpu::Buffer>,
    pub(crate) counts: Counts,
    /// The counts at the last mark ([`LandGrid::mark_line`]).
    mark: Counts,
}

/// The counts of the grid.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Counts {
    /// The records of a grid and of "none".
    pub(crate) grids: u64,
    pub(crate) nones: u64,
    /// The frames that took slots for a grid, and the time of it.
    pub(crate) frames: u64,
    pub(crate) slot_ticks: u64,
    /// The most ticks of one frame's slots.
    pub(crate) slot_ticks_most: u64,
    /// The writes of the buffer.
    pub(crate) writes: u64,
    /// The squares with a handle that got slot 0, in all frames, and in the last frame.
    pub(crate) no_slot: u64,
    pub(crate) no_slot_last: u32,
    /// The squares with no land in the last grid.
    pub(crate) no_land_last: u32,
}

impl LandGrid {
    pub(crate) fn new() -> LandGrid {
        LandGrid {
            grid: None,
            written: Vec::new(),
            buffer: None,
            counts: Counts::default(),
            mark: Counts::default(),
        }
    }

    /// A [`tag::LAND_GRID`] record. True when the grid changed, so that the caller takes the slots
    /// in this frame.
    pub(crate) fn record(&mut self, data: &[u8]) -> bool {
        let grid = if word(data, 0) == 1 {
            let origin = [word(data, 4) as i32, word(data, 8) as i32];
            let handles: Box<[u32; tag::LAND_GRID_SQUARES]> =
                Box::new(core::array::from_fn(|index| word(data, 12 + index * 4)));
            self.counts.grids += 1;
            self.counts.no_land_last = handles.iter().filter(|&&handle| handle == 0).count() as u32;
            Some((origin, handles))
        } else {
            self.counts.nones += 1;
            None
        };
        let changed = grid != self.grid;
        self.grid = grid;
        changed
    }

    /// Takes the frame's slots of the grid's textures and writes the buffer when they changed.
    /// Nothing while the blend is off or there is no grid: then no texture of the grid takes a
    /// slot.
    pub(crate) fn take_slots(&mut self, renderer: &mut Renderer, mode: LandBlendMode) {
        if mode == LandBlendMode::Off || renderer.tier == crate::request::TextureTier::C {
            return;
        }
        let Some((origin, handles)) = &self.grid else { return };
        let began = crate::ticks::now();
        let mut bytes = Vec::with_capacity(BUFFER_BYTES);
        bytes.extend_from_slice(&origin[0].to_le_bytes());
        bytes.extend_from_slice(&origin[1].to_le_bytes());
        let mut no_slot = 0;
        for &handle in handles.iter() {
            let slot = if handle != 0 { renderer.frame_texture_slot(handle) } else { 0 };
            no_slot += (handle != 0 && slot == 0) as u32;
            bytes.extend_from_slice(&slot.to_le_bytes());
        }
        if bytes != self.written {
            let buffer = self.buffer.get_or_insert_with(|| {
                renderer.device.counted_buffer(&wgpu::BufferDescriptor {
                    label: Some("land grid"),
                    size: BUFFER_BYTES as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            });
            renderer.queue.write_buffer(buffer, 0, &bytes);
            self.written = bytes;
            self.counts.writes += 1;
        }
        let ticks = crate::ticks::now().saturating_sub(began);
        self.counts.frames += 1;
        self.counts.slot_ticks += ticks;
        self.counts.slot_ticks_most = self.counts.slot_ticks_most.max(ticks);
        self.counts.no_slot += no_slot as u64;
        self.counts.no_slot_last = no_slot;
    }

    /// One line of the counts since the last mark, and the most textures of a frame
    /// (`most_frame_textures`, for the count with the setting off and on).
    pub(crate) fn mark_line(&mut self, most_frame_textures: u32) -> String {
        let (now, before) = (self.counts, core::mem::replace(&mut self.mark, self.counts));
        let frames = now.frames - before.frames;
        let micros = |ticks: u64| crate::ticks::duration(ticks).as_secs_f64() * 1e6;
        format!(
            "land grid: {} grids and {} nones; slots taken in {} frames, {:.1} us a frame (most {:.1} us since the start); \
             buffer writes {}; squares with no slot {} (last frame {}); squares with no land {}; the most textures of a frame {}",
            now.grids - before.grids,
            now.nones - before.nones,
            frames,
            micros(now.slot_ticks - before.slot_ticks) / frames.max(1) as f64,
            micros(now.slot_ticks_most),
            now.writes - before.writes,
            now.no_slot - before.no_slot,
            now.no_slot_last,
            now.no_land_last,
            most_frame_textures
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(origin: [i32; 2], handle: u32) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&origin[0].to_le_bytes());
        data.extend_from_slice(&origin[1].to_le_bytes());
        for _ in 0..tag::LAND_GRID_SQUARES {
            data.extend_from_slice(&handle.to_le_bytes());
        }
        data
    }

    #[test]
    fn a_record_keeps_the_grid_and_none_drops_it() {
        let mut grid = LandGrid::new();
        assert!(grid.record(&record([-48, -160], 7)));
        assert_eq!(grid.grid.as_ref().unwrap().0, [-48, -160]);
        // The same grid again is no change.
        assert!(!grid.record(&record([-48, -160], 7)));
        assert!(grid.record(&0u32.to_le_bytes()));
        assert!(grid.grid.is_none());
        assert_eq!((grid.counts.grids, grid.counts.nones), (2, 1));
    }

    #[test]
    fn the_squares_with_no_land_are_counted() {
        let mut grid = LandGrid::new();
        let mut data = record([0, 0], 7);
        data[12..16].copy_from_slice(&0u32.to_le_bytes());
        grid.record(&data);
        assert_eq!(grid.counts.no_land_last, 1);
    }
}
