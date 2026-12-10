//! The GPU time of a frame's made levels, and a model of it (W770; the design
//! `designs/w762-addendum-1-time-budget-2026-12-10.md`, verdict 1033).
//!
//! A pair of time stamps around the made-level work of a frame gives a reading of its GPU time
//! ([`GpuClock`]). The readings fit the cost model `c + a * u + b * n` ([`CostModel`]): c for a
//! frame with any work, a for each unit (a level of the per-level path, or a tail in a batch),
//! b for each block that the encoder writes. With the model, the fill of a frame stops at a
//! predicted time ([`super::Limit::Time`]); before the first reading and on a device without
//! the stamps it stops at a number of blocks ([`super::Limit::Blocks`]).
//!
//! The stamps go into a ring of [`RING`] slots: a frame with work takes a free slot, the slot is
//! resolved and copied in the frame's encoder, mapped after the submit, and read at the start of
//! a later frame with no wait for the GPU. A frame with no free slot gets no reading. Each slot
//! keeps the units and the blocks of its own frame, so a late reading still fits the model.

use std::collections::VecDeque;
use std::sync::mpsc;

use crate::objects::Create;

/// The readings that the estimator fits: the last ones only, so a change of the mix of work
/// takes at most this many readings to show fully (verdict 1033 C2).
pub(crate) const WINDOW: usize = 16;

/// The ridge of the fit, a share of the diagonal of the normal equations. It keeps the solve
/// stable when the readings are alike (the units fixed, or the units in a fixed ratio to the
/// blocks); a share has no unit and no figure of a GPU.
const RIDGE: f64 = 1e-3;

/// The slots of the ring of readings.
const RING: usize = 4;

/// How far the model is trusted: up to this many times the most units and the most blocks of the
/// readings in its window ([`CostModel::reach`], the owner's option A after W770 M4). Past that
/// the fit extrapolates: in M4 the first fit, from fallback frames of one mix, was 10 to 47 % low
/// at 3.6 to 5 times their blocks. So the first timed frames grow by this factor for each reading.
/// A factor of the estimator, not a figure of a GPU.
const REACH: u32 = 2;

/// Bad readings in a row (an end before its begin, or 0) after which the fill of the session
/// stops at the blocks again ([`super::MadeLevels::run`]).
pub(crate) const BAD_IN_A_ROW: u32 = 8;

/// One reading: the units and the blocks of a frame's work, and its GPU time in ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    pub(crate) units: u32,
    pub(crate) blocks: u32,
    pub(crate) ms: f64,
}

/// The terms of the cost model, in ms: c for a frame with work, a for a unit, b for a block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Terms {
    pub(crate) c: f64,
    pub(crate) a: f64,
    pub(crate) b: f64,
}

impl Terms {
    /// The predicted GPU time in ms of a frame with `units` units and `blocks` blocks.
    pub(crate) fn predict(self, units: u32, blocks: u32) -> f64 {
        self.c + self.a * f64::from(units) + self.b * f64::from(blocks)
    }
}

/// The most units and blocks of a frame that the model's prediction covers ([`REACH`]), with a
/// floor of blocks: the time budget never does less in a frame than the fallback of blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reach {
    pub(crate) units: u32,
    pub(crate) blocks: u32,
    /// The blocks of the fallback ([`super::BLOCKS_PER_FRAME`]): the reach in blocks is never
    /// under them, and up to them the units have no bound (verdict 1051 C1: after a quiet
    /// stretch the window can hold only small readings, and the reach grows once per reading).
    pub(crate) floor: u32,
}

impl Reach {
    /// No bound: the tests of the prediction alone.
    #[cfg(test)]
    pub(crate) const ANY: Reach = Reach {
        units: u32::MAX,
        blocks: u32::MAX,
        floor: u32::MAX,
    };

    /// Whether a frame of `units` units and `blocks` blocks is inside the reach.
    pub(crate) fn covers(self, units: u32, blocks: u32) -> bool {
        blocks <= self.blocks && (blocks <= self.floor || units <= self.units)
    }
}

/// The estimator of the cost model: least squares over the last [`WINDOW`] readings.
#[derive(Default)]
pub(crate) struct CostModel {
    readings: VecDeque<Reading>,
    terms: Option<Terms>,
}

impl CostModel {
    /// The terms of the readings so far, or [`None`] before the first reading.
    pub(crate) fn terms(&self) -> Option<Terms> {
        self.terms
    }

    /// How far the terms are trusted: [`REACH`] times the most units and the most blocks of the
    /// readings in the window, and in blocks at least `floor`.
    pub(crate) fn reach(&self, floor: u32) -> Reach {
        let most = |of: fn(&Reading) -> u32| self.readings.iter().map(of).max().unwrap_or(0).saturating_mul(REACH);
        Reach {
            units: most(|reading| reading.units),
            blocks: most(|reading| reading.blocks).max(floor),
            floor,
        }
    }

    /// Adds a reading of a frame with work and fits the terms again.
    pub(crate) fn add(&mut self, reading: Reading) {
        if self.readings.len() == WINDOW {
            self.readings.pop_front();
        }
        self.readings.push_back(reading);
        self.terms = Some(fit(&self.readings));
    }
}

/// The terms of `readings` (at least one). With one reading all the cost goes on the blocks.
/// With more, the normal equations of `ms = c + a * u + b * n` with the ridge; a term that solves
/// below 0 is set to 0.
fn fit(readings: &VecDeque<Reading>) -> Terms {
    if readings.len() == 1 {
        let only = readings[0];
        return if only.blocks > 0 {
            Terms {
                b: only.ms / f64::from(only.blocks),
                ..Terms::default()
            }
        } else {
            Terms {
                c: only.ms,
                ..Terms::default()
            }
        };
    }
    let mut normal = [[0.0f64; 3]; 3];
    let mut right = [0.0f64; 3];
    for reading in readings {
        let x = [1.0, f64::from(reading.units), f64::from(reading.blocks)];
        for i in 0..3 {
            right[i] += x[i] * reading.ms;
            for j in 0..3 {
                normal[i][j] += x[i] * x[j];
            }
        }
    }
    for (i, row) in normal.iter_mut().enumerate() {
        row[i] *= 1.0 + RIDGE;
    }
    let [c, a, b] = solve(normal, right).unwrap_or_else(|| {
        // No solve (all readings without blocks and units): the mean time on the frame.
        let mean = readings.iter().map(|r| r.ms).sum::<f64>() / readings.len() as f64;
        [mean, 0.0, 0.0]
    });
    Terms {
        c: c.max(0.0),
        a: a.max(0.0),
        b: b.max(0.0),
    }
}

/// The solution of the 3 x 3 system `matrix * x = right`, by elimination with the largest pivot
/// of each column; [`None`] for a singular matrix.
fn solve(mut matrix: [[f64; 3]; 3], mut right: [f64; 3]) -> Option<[f64; 3]> {
    for column in 0..3 {
        let pivot = (column..3).max_by(|&p, &q| matrix[p][column].abs().total_cmp(&matrix[q][column].abs()))?;
        if matrix[pivot][column].abs() <= f64::MIN_POSITIVE {
            return None;
        }
        matrix.swap(column, pivot);
        right.swap(column, pivot);
        let pivot_row = matrix[column];
        for row in column + 1..3 {
            let factor = matrix[row][column] / pivot_row[column];
            for (value, pivot_value) in matrix[row][column..].iter_mut().zip(&pivot_row[column..]) {
                *value -= factor * pivot_value;
            }
            right[row] -= factor * right[column];
        }
    }
    let mut x = [0.0f64; 3];
    for row in (0..3).rev() {
        let known: f64 = (row + 1..3).map(|k| matrix[row][k] * x[k]).sum();
        x[row] = (right[row] - known) / matrix[row][row];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// What a slot of the ring holds for its frame until its reading arrives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pending {
    /// The frame of the stamps, for the delay of the reading.
    pub(crate) frame: u32,
    pub(crate) units: u32,
    pub(crate) blocks: u32,
    /// The model's time of the frame's work when the fill stopped at a time, in ms.
    pub(crate) predicted: Option<f64>,
}

/// A slot of the ring: the resolve buffer, the staging buffer, and its frame while it is busy.
struct Slot {
    resolve: wgpu::Buffer,
    staging: wgpu::Buffer,
    pending: Option<Pending>,
}

/// The time stamps of the made levels: a pair for each frame with work, in a ring of [`RING`]
/// slots, read with no wait for the GPU.
pub(crate) struct GpuClock {
    set: wgpu::QuerySet,
    slots: Vec<Slot>,
    /// The slots whose map is done, with its result.
    sender: mpsc::Sender<(usize, bool)>,
    ready: mpsc::Receiver<(usize, bool)>,
    /// Nanoseconds for each stamp step.
    period: f64,
    /// The slot of the frame in progress (its first stamp is written), and the slot to map after
    /// the frame's submit.
    open: Option<usize>,
    to_map: Option<usize>,
}

impl GpuClock {
    /// The clock of `device`, or [`None`] without stamps in an encoder
    /// (`TIMESTAMP_QUERY_INSIDE_ENCODERS`; the helper asks for it where the adapter has it).
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<GpuClock> {
        let needed = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !device.features().contains(needed) {
            return None;
        }
        let set = device.counted_query_set(&wgpu::QuerySetDescriptor {
            label: Some("made levels, the time stamps"),
            ty: wgpu::QueryType::Timestamp,
            count: 2 * RING as u32,
        });
        let buffer = |label, usage| {
            device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let slots = (0..RING)
            .map(|_| Slot {
                resolve: buffer(
                    "made levels, the resolve of the time stamps",
                    wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                ),
                staging: buffer(
                    "made levels, the read of the time stamps",
                    wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                ),
                pending: None,
            })
            .collect();
        let (sender, ready) = mpsc::channel();
        Some(GpuClock {
            set,
            slots,
            sender,
            ready,
            period: f64::from(queue.get_timestamp_period()),
            open: None,
            to_map: None,
        })
    }

    /// The first stamp of a frame's work, in a free slot. With no free slot the frame gets no
    /// reading.
    pub(crate) fn begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        // A slot that was not mapped since its frame: that frame's encoder had no submit.
        if let Some(stale) = self.to_map.take() {
            self.slots[stale].pending = None;
        }
        let Some(slot) = self.slots.iter().position(|slot| slot.pending.is_none()) else {
            return;
        };
        encoder.write_timestamp(&self.set, 2 * slot as u32);
        self.open = Some(slot);
    }

    /// The last stamp of the frame's work, and the copy of the pair into the slot's staging
    /// buffer, in the same encoder. Nothing when [`GpuClock::begin`] found no free slot.
    pub(crate) fn end(&mut self, encoder: &mut wgpu::CommandEncoder, pending: Pending) {
        let Some(index) = self.open.take() else {
            return;
        };
        let first = 2 * index as u32;
        let slot = &mut self.slots[index];
        encoder.write_timestamp(&self.set, first + 1);
        encoder.resolve_query_set(&self.set, first..first + 2, &slot.resolve, 0);
        encoder.copy_buffer_to_buffer(&slot.resolve, 0, &slot.staging, 0, 16);
        slot.pending = Some(pending);
        self.to_map = Some(index);
    }

    /// After the submit of the frame's encoder: the map of the frame's slot.
    pub(crate) fn after_submit(&mut self) {
        let Some(index) = self.to_map.take() else {
            return;
        };
        let sender = self.sender.clone();
        self.slots[index]
            .staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send((index, result.is_ok()));
            });
    }

    /// Whether a slot waits for its reading.
    pub(crate) fn waits(&self) -> bool {
        self.slots.iter().any(|slot| slot.pending.is_some())
    }

    /// The readings that have arrived, with no wait: each slot's frame and its time in ms, or
    /// [`None`] for a bad reading (an end before its begin, or 0). A failed map frees its slot
    /// with no reading.
    pub(crate) fn arrived(&mut self, device: &wgpu::Device) -> Vec<(Pending, Option<f64>)> {
        if !self.waits() {
            return Vec::new();
        }
        let _ = device.poll(wgpu::PollType::Poll);
        let mut readings = Vec::new();
        while let Ok((index, mapped)) = self.ready.try_recv() {
            let slot = &mut self.slots[index];
            let Some(pending) = slot.pending.take() else {
                continue;
            };
            if !mapped {
                continue;
            }
            let ms = {
                let bytes = slot
                    .staging
                    .slice(..)
                    .get_mapped_range()
                    .expect("the time stamps of the made levels");
                let stamp = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("8 bytes"));
                let (begin, end) = (stamp(0), stamp(1));
                (begin > 0 && end > begin).then(|| (end - begin) as f64 * self.period / 1e6)
            };
            slot.staging.unmap();
            readings.push((pending, ms));
        }
        readings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reading of known terms with a noise of `noise` (a share of the time, from a fixed
    /// sequence, so the test is the same each run).
    fn reading(terms: Terms, units: u32, blocks: u32, noise: f64) -> Reading {
        Reading {
            units,
            blocks,
            ms: terms.predict(units, blocks) * (1.0 + noise),
        }
    }

    /// A fixed sequence of noise shares in -0.05..0.05.
    fn noise(i: usize) -> f64 {
        (((i * 7919) % 101) as f64 / 100.0 - 0.5) * 0.1
    }

    const TRUE: Terms = Terms {
        c: 0.02,
        a: 0.004,
        b: 0.16 / 65536.0,
    };

    fn within(got: f64, want: f64, share: f64) -> bool {
        (got - want).abs() <= share * want.abs()
    }

    /// T5: readings of known terms with noise give the terms within 10 % after 20 readings,
    /// for a mix whose units and blocks change on their own.
    #[test]
    fn the_fit_finds_the_terms_of_mixed_readings() {
        let mut model = CostModel::default();
        for i in 0..20 {
            let units = 1 + (i as u32 * 13) % 40;
            let blocks = 2000 + (i as u32 * 26017) % 120_000;
            model.add(reading(TRUE, units, blocks, noise(i)));
        }
        let terms = model.terms().expect("terms");
        // The prediction of a new mix, and the terms that carry most of the time.
        for (units, blocks) in [(1, 65536), (30, 20_000), (10, 100_000)] {
            let want = TRUE.predict(units, blocks);
            assert!(
                within(terms.predict(units, blocks), want, 0.1),
                "{units} units, {blocks} blocks: {} against {want}",
                terms.predict(units, blocks)
            );
        }
        assert!(within(terms.a, TRUE.a, 0.1), "a {} against {}", terms.a, TRUE.a);
        assert!(within(terms.b, TRUE.b, 0.1), "b {} against {}", terms.b, TRUE.b);
    }

    /// T5: readings with the units fixed keep finite terms of 0 or more, and predict that mix.
    #[test]
    fn readings_with_fixed_units_keep_stable_terms() {
        let mut model = CostModel::default();
        for i in 0..40 {
            model.add(reading(TRUE, 1, 10_000 + (i as u32 * 3001) % 60_000, noise(i)));
            let terms = model.terms().expect("terms");
            assert!(terms.c >= 0.0 && terms.a >= 0.0 && terms.b >= 0.0, "{terms:?}");
            assert!(terms.c.is_finite() && terms.a.is_finite() && terms.b.is_finite());
        }
        let terms = model.terms().expect("terms");
        assert!(within(terms.predict(1, 40_000), TRUE.predict(1, 40_000), 0.1), "{terms:?}");
    }

    /// T5: a term that solves below 0 is 0. The readings fall with the units, which the model
    /// cannot give with a >= 0.
    #[test]
    fn no_term_goes_below_0() {
        let mut model = CostModel::default();
        for i in 0..16u32 {
            model.add(Reading {
                units: i + 1,
                blocks: 50_000,
                ms: 1.0 - 0.05 * f64::from(i),
            });
        }
        let terms = model.terms().expect("terms");
        assert!(terms.c >= 0.0 && terms.a >= 0.0 && terms.b >= 0.0, "{terms:?}");
        assert_eq!(terms.a, 0.0);
    }

    /// T5 (verdict 1033 C2): 100 readings of one mix, then a change of mix and of cost: the
    /// prediction of the new mix is within 10 % after [`WINDOW`] readings or fewer.
    #[test]
    fn a_change_of_mix_shows_within_the_window() {
        let mut model = CostModel::default();
        // Large first levels: one unit, many blocks.
        for i in 0..100 {
            model.add(reading(TRUE, 1, 60_000 + (i as u32 * 911) % 5000, noise(i)));
        }
        // Many tails: many units, few blocks each, and a dearer unit.
        let after = Terms { a: 0.01, ..TRUE };
        let mut settled = None;
        for i in 0..WINDOW {
            let units = 30 + (i as u32 * 7) % 20;
            let blocks = units * 300;
            model.add(reading(after, units, blocks, noise(100 + i)));
            let terms = model.terms().expect("terms");
            if settled.is_none() && within(terms.predict(40, 12_000), after.predict(40, 12_000), 0.1) {
                settled = Some(i + 1);
            }
        }
        let settled = settled.expect("the prediction of the new mix within 10 %");
        println!("the prediction of the new mix is within 10 % after {settled} readings");
        assert!(settled <= WINDOW);
    }

    /// One reading puts all the time on the blocks; a reading with no blocks on the frame.
    #[test]
    fn one_reading_puts_the_time_on_the_blocks() {
        let mut model = CostModel::default();
        model.add(Reading {
            units: 3,
            blocks: 65536,
            ms: 0.5,
        });
        assert_eq!(
            model.terms(),
            Some(Terms {
                c: 0.0,
                a: 0.0,
                b: 0.5 / 65536.0
            })
        );
    }

    #[test]
    fn the_solve_gives_a_known_solution() {
        let matrix = [[2.0, 1.0, -1.0], [-3.0, -1.0, 2.0], [-2.0, 1.0, 2.0]];
        let x = solve(matrix, [8.0, -11.0, -3.0]).expect("a solution");
        for (got, want) in x.iter().zip([2.0, 3.0, -1.0]) {
            assert!((got - want).abs() < 1e-9, "{x:?}");
        }
        assert_eq!(
            solve([[1.0, 2.0, 3.0], [2.0, 4.0, 6.0], [0.0, 0.0, 0.0]], [1.0, 2.0, 0.0]),
            None
        );
    }
}
