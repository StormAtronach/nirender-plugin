//! The GPU time of a frame's made levels, and a price of each part of it (W770; the design
//! `designs/w762-addendum-1-time-budget-2026-12-10.md`, verdict 1033, its addendum 2, a price
//! for each part, verdict 1058, and its addendum 3, a price per level, verdict 1061).
//!
//! A frame's made levels have two parts: the per-level path ([`super::MadeLevels::run`], the loop
//! of the front jobs) and the tail batches. A pair of time stamps goes around each part
//! ([`GpuClock`]), so each part gives its own reading. Each part has prices over its last
//! [`WINDOW`] readings ([`CostModel`]), each a ratio of sums: ms per level and ms per encoded
//! block for the per-level path ([`LevelPrice`]), ms per tail for the batches. A level costs
//! mostly per level, not per block: in the replays of M4, ms per level varied by 10 %, and ms per
//! block by 66 % (addendum 3, section 1). A fit of the two terms could not tell them apart
//! (addendum 2, section 1), so a level takes the larger of the two ratios. With the prices, the
//! fill of a frame stops at the target less a margin ([`CostModel::margin`]) from the window's
//! own error ([`super::Limit::Time`]); before the first reading of the per-level part and on a
//! device without the stamps the fill stops at a number of blocks ([`super::Limit::Blocks`]).
//!
//! The stamps go into a ring of [`RING`] slots: a frame with work takes a free slot, the slot is
//! resolved and copied in the frame's encoder, mapped after the submit, and read at the start of
//! a later frame with no wait for the GPU. A frame with no free slot gets no reading. Each slot
//! keeps the counts of its own frame, so a late reading still prices its own work.

use std::collections::VecDeque;
use std::sync::mpsc;

use crate::objects::Create;

/// The readings of each part that its price averages, and the errors that the margin takes: the
/// last ones only, so a change of the mix of work takes at most this many readings to show fully
/// (verdict 1033 C2).
pub(crate) const WINDOW: usize = 16;

/// The slots of the ring of readings.
const RING: usize = 4;

/// The stamps of a slot: a pair around the per-level part, then a pair around the batches.
const STAMPS: u32 = 4;

/// How far a price is trusted: up to this many times the most levels and the most blocks (the
/// per-level part) or the most tails (the batches) of a reading in its window
/// ([`CostModel::reach`], the owner's option A after W770 M4, D1183). Past that the price
/// extrapolates. So the first timed frames grow by this factor for each reading. A factor of the
/// estimator, not a figure of a GPU.
const REACH: u32 = 2;

/// The confidence factor of the margin ([`CostModel::margin`]): the margin is this many standard
/// deviations of the error of a mean of [`SEGMENT`] frames. Not a figure of a GPU.
const CONFIDENCE: f64 = 2.0;

/// The frames of a segment of the criterion of M4 (a 5-frame mean at most the target): the
/// margin is for the mean of this many frames.
const SEGMENT: f64 = 5.0;

/// Bad readings in a row (an end before its begin, or 0) after which the fill of the session
/// stops at the blocks again ([`super::MadeLevels::run`]).
pub(crate) const BAD_IN_A_ROW: u32 = 8;

/// One reading of a part: its items (the levels of the per-level part, or the tails of the
/// batches), their encoded blocks (the per-level part only; 0 for the batches), and its GPU time
/// in ms.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PartReading {
    items: u32,
    blocks: u32,
    ms: f64,
}

/// The two prices of the per-level part in ms, from the same readings: a level, and an encoded
/// block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LevelPrice {
    pub(crate) level: f64,
    pub(crate) block: f64,
}

impl LevelPrice {
    /// The predicted time of a level of `blocks` encoded blocks: the larger of the two prices
    /// (addendum 3, rule 3). A level smaller than the window's mean takes the price of a level,
    /// and a larger one the price of its blocks, so a move of the mix to smaller or to larger
    /// levels than the window's stays on the careful side.
    pub(crate) fn of(self, blocks: u32) -> f64 {
        self.level.max(self.block * f64::from(blocks))
    }
}

/// The prices of the two parts in ms: a level of the per-level path, and a tail of a batch.
/// [`None`] for a part before its first reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Prices {
    pub(crate) levels: Option<LevelPrice>,
    pub(crate) tail: Option<f64>,
}

/// The most work of each part that its prices cover ([`REACH`]): the per-level part's levels,
/// with no floor (addendum 3, rule 5), and its blocks, never under a floor (the fallback's
/// blocks); the batches' tails, with no floor (verdict 1051 follow-up 2, D1: the floor is for
/// blocks only). A part with no reading has 0 levels or tails: the limit does not apply the reach
/// of a part with no price of its own ([`super::Limit::over`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reach {
    pub(crate) levels: u32,
    pub(crate) blocks: u32,
    pub(crate) tails: u32,
}

impl Reach {
    /// No bound: the tests of the prices alone.
    #[cfg(test)]
    pub(crate) const ANY: Reach = Reach {
        levels: u32::MAX,
        blocks: u32::MAX,
        tails: u32::MAX,
    };
}

/// The last [`WINDOW`] readings of one part.
#[derive(Default)]
struct PartWindow {
    readings: VecDeque<PartReading>,
}

impl PartWindow {
    fn add(&mut self, reading: PartReading) {
        if self.readings.len() == WINDOW {
            self.readings.pop_front();
        }
        self.readings.push_back(reading);
    }

    /// The sum of the times over the sum of a count of the readings, or [`None`] with no count.
    fn ratio(&self, count: impl Fn(&PartReading) -> u32) -> Option<f64> {
        let count: u64 = self.readings.iter().map(|reading| u64::from(count(reading))).sum();
        let ms: f64 = self.readings.iter().map(|reading| reading.ms).sum();
        (count > 0).then(|| ms / count as f64)
    }

    /// The most of a count of a reading in the window, 0 with none.
    fn most(&self, count: impl Fn(&PartReading) -> u32) -> u32 {
        self.readings.iter().map(count).max().unwrap_or(0)
    }
}

/// The estimator: a price for each part, and the errors of the frames whose fill the prices
/// predicted.
#[derive(Default)]
pub(crate) struct CostModel {
    levels: PartWindow,
    tails: PartWindow,
    /// The measured less the predicted time of the frames that stopped at a time, in ms.
    errors: VecDeque<f64>,
}

impl CostModel {
    /// The prices of each part, from its first reading on.
    pub(crate) fn prices(&self) -> Prices {
        let level = self.levels.ratio(|reading| reading.items);
        let block = self.levels.ratio(|reading| reading.blocks);
        Prices {
            levels: level.zip(block).map(|(level, block)| LevelPrice { level, block }),
            tail: self.tails.ratio(|reading| reading.items),
        }
    }

    /// The margin under the target, in ms (addendum 2, rule 4): [`CONFIDENCE`] times the standard
    /// deviation of the errors in the window, over the square root of [`SEGMENT`]. 0 with fewer
    /// than 2 errors: the reach bounds the first frames.
    pub(crate) fn margin(&self) -> f64 {
        let n = self.errors.len();
        if n < 2 {
            return 0.0;
        }
        let mean = self.errors.iter().sum::<f64>() / n as f64;
        let variance = self.errors.iter().map(|error| (error - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
        CONFIDENCE * variance.sqrt() / SEGMENT.sqrt()
    }

    /// How far the prices are trusted: [`REACH`] times the most levels of a reading of the
    /// per-level part, and [`REACH`] times its most blocks, at least `floor`; [`REACH`] times the
    /// most tails of a reading of the batches.
    pub(crate) fn reach(&self, floor: u32) -> Reach {
        Reach {
            levels: self.levels.most(|reading| reading.items).saturating_mul(REACH),
            blocks: self.levels.most(|reading| reading.blocks).saturating_mul(REACH).max(floor),
            tails: self.tails.most(|reading| reading.items).saturating_mul(REACH),
        }
    }

    /// A reading of the per-level part: its levels, their encoded blocks and its time.
    pub(crate) fn add_levels(&mut self, levels: u32, blocks: u32, ms: f64) {
        self.levels.add(PartReading {
            items: levels,
            blocks,
            ms,
        });
    }

    /// A reading of the batches: their tails and their time.
    pub(crate) fn add_tails(&mut self, tails: u32, ms: f64) {
        self.tails.add(PartReading {
            items: tails,
            blocks: 0,
            ms,
        });
    }

    /// The error of a frame that stopped at a time: its measured less its predicted time.
    pub(crate) fn add_error(&mut self, error: f64) {
        if self.errors.len() == WINDOW {
            self.errors.pop_front();
        }
        self.errors.push_back(error);
    }
}

/// What a slot of the ring holds for its frame until its reading arrives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pending {
    /// The frame of the stamps, for the delay of the reading.
    pub(crate) frame: u32,
    /// The per-level part: its levels and their encoded blocks.
    pub(crate) levels: u32,
    pub(crate) blocks: u32,
    /// The batches: their tails and their encoded blocks.
    pub(crate) tails: u32,
    pub(crate) tail_blocks: u32,
    /// Where the frame's fill stopped, and the predicted time of its work when every item of it
    /// had a price, in ms.
    pub(crate) limit: super::Limit,
    pub(crate) predicted: Option<f64>,
}

/// The times of a frame's two parts in ms: the per-level part and the batches. [`None`] for a
/// part whose pair is not a time (an end before its begin, or 0), which a part with no work can
/// give.
pub(crate) type PartTimes = [Option<f64>; 2];

/// A slot of the ring: the resolve buffer, the staging buffer, and its frame while it is busy.
struct Slot {
    resolve: wgpu::Buffer,
    staging: wgpu::Buffer,
    pending: Option<Pending>,
}

/// The time stamps of the made levels: two pairs for each frame with work, in a ring of [`RING`]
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
            count: STAMPS * RING as u32,
        });
        let buffer = |label, usage| {
            device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 8 * u64::from(STAMPS),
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

    /// The first stamp of the per-level part, in a free slot. With no free slot the frame gets no
    /// reading.
    pub(crate) fn begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        // A slot that was not mapped since its frame: that frame's encoder had no submit.
        if let Some(stale) = self.to_map.take() {
            self.slots[stale].pending = None;
        }
        let Some(slot) = self.slots.iter().position(|slot| slot.pending.is_none()) else {
            return;
        };
        encoder.write_timestamp(&self.set, STAMPS * slot as u32);
        self.open = Some(slot);
    }

    /// Between the parts: the last stamp of the per-level part and the first of the batches.
    pub(crate) fn split(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(index) = self.open {
            let first = STAMPS * index as u32;
            encoder.write_timestamp(&self.set, first + 1);
            encoder.write_timestamp(&self.set, first + 2);
        }
    }

    /// The last stamp of the batches, and the copy of the stamps into the slot's staging buffer,
    /// in the same encoder. Nothing when [`GpuClock::begin`] found no free slot.
    pub(crate) fn end(&mut self, encoder: &mut wgpu::CommandEncoder, pending: Pending) {
        let Some(index) = self.open.take() else {
            return;
        };
        let first = STAMPS * index as u32;
        let slot = &mut self.slots[index];
        encoder.write_timestamp(&self.set, first + 3);
        encoder.resolve_query_set(&self.set, first..first + STAMPS, &slot.resolve, 0);
        encoder.copy_buffer_to_buffer(&slot.resolve, 0, &slot.staging, 0, 8 * u64::from(STAMPS));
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

    /// The readings that have arrived, with no wait: each slot's frame and the times of its two
    /// parts. A failed map frees its slot with no reading.
    pub(crate) fn arrived(&mut self, device: &wgpu::Device) -> Vec<(Pending, PartTimes)> {
        if !self.waits() {
            return Vec::new();
        }
        crate::gpu::poll(device, wgpu::PollType::Poll);
        let mut readings = Vec::new();
        while let Ok((index, mapped)) = self.ready.try_recv() {
            let slot = &mut self.slots[index];
            let Some(pending) = slot.pending.take() else {
                continue;
            };
            if !mapped {
                continue;
            }
            let times = {
                let bytes = slot
                    .staging
                    .slice(..)
                    .get_mapped_range()
                    .expect("the time stamps of the made levels");
                let stamp = |i: usize| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("8 bytes"));
                let span =
                    |begin: u64, end: u64| (begin > 0 && end > begin).then(|| (end - begin) as f64 * self.period / 1e6);
                [span(stamp(0), stamp(1)), span(stamp(2), stamp(3))]
            };
            slot.staging.unmap();
            readings.push((pending, times));
        }
        readings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T5: each price is the sum of its part's times over the sum of a count, from the first
    /// reading on, over the last [`WINDOW`] readings: the per-level part's levels and blocks, the
    /// batches' tails. A part with no reading has no price.
    #[test]
    fn each_price_is_the_ratio_of_its_readings() {
        let mut model = CostModel::default();
        assert_eq!(model.prices(), Prices::default());
        // Powers of 2, so that the sums are exact.
        model.add_levels(4, 1024, 0.125);
        assert_eq!(
            model.prices().levels,
            Some(LevelPrice {
                level: 0.125 / 4.0,
                block: 0.125 / 1024.0
            })
        );
        assert_eq!(model.prices().tail, None, "the batches have no reading yet");
        model.add_levels(12, 3072, 0.375);
        model.add_tails(8, 0.0625);
        model.add_tails(24, 0.125);
        assert_eq!(
            model.prices(),
            Prices {
                levels: Some(LevelPrice {
                    level: 0.5 / 16.0,
                    block: 0.5 / 4096.0
                }),
                tail: Some(0.1875 / 32.0),
            }
        );
        // After the window only the last readings count: 16 dearer tails replace the two.
        for _ in 0..WINDOW {
            model.add_tails(4, 0.125);
        }
        assert_eq!(model.prices().tail, Some(0.125 / 4.0));
    }

    /// T5 (addendum 3, rule 3): a level costs the larger of the price of a level and the price of
    /// its blocks. In the window's own mix the sum of the predictions is at or above the measured
    /// sum.
    #[test]
    fn a_level_costs_the_larger_of_its_two_prices() {
        let mut model = CostModel::default();
        // A large level of 7168 blocks in 0.015 ms and a small one of 1024 blocks in 0.012 ms.
        model.add_levels(1, 7168, 0.015);
        model.add_levels(1, 1024, 0.012);
        let price = model.prices().levels.expect("a price of the levels");
        assert!((price.level - 0.0135).abs() < 1e-12);
        assert!((price.block - 0.027 / 8192.0).abs() < 1e-15);
        // The mean level has 4096 blocks: a smaller level takes the price of a level, a larger
        // one the price of its blocks.
        assert_eq!(price.of(1024), price.level);
        assert_eq!(price.of(4096), price.level);
        assert_eq!(price.of(8192), price.block * 8192.0);
        let predicted = price.of(7168) + price.of(1024);
        assert!(predicted >= 0.027, "{predicted}");
    }

    /// T5: the margin is 2 standard deviations of the errors over the square root of 5; 0 with
    /// fewer than 2 errors, and 0 for a constant error (no spread).
    #[test]
    fn the_margin_comes_from_the_spread_of_the_errors() {
        let mut model = CostModel::default();
        assert_eq!(model.margin(), 0.0);
        model.add_error(0.25);
        assert_eq!(model.margin(), 0.0, "one error");
        model.add_error(0.25);
        assert_eq!(model.margin(), 0.0, "a constant error");
        // A known noise: +s and -s in turn. Over 16 errors the mean is 0 and the sample variance
        // is 16 s^2 / 15.
        let s = 0.05;
        for i in 0..WINDOW {
            model.add_error(if i % 2 == 0 { s } else { -s });
        }
        let want = 2.0 * (16.0 * s * s / 15.0f64).sqrt() / 5.0f64.sqrt();
        assert!((model.margin() - want).abs() < 1e-12, "{} against {want}", model.margin());
        // [I] About 0.046 ms: the Architect's figure for night r1 (about 0.05 ms).
        assert!((0.04..0.05).contains(&model.margin()));
    }

    /// T5: the reach of each part: 2 times its most count in the window; the blocks never under
    /// the floor, the levels and the tails with no floor (D1; addendum 3, rule 5).
    #[test]
    fn the_reach_of_each_part_is_twice_its_most() {
        let mut model = CostModel::default();
        assert_eq!(
            model.reach(65536),
            Reach {
                levels: 0,
                blocks: 65536,
                tails: 0
            }
        );
        model.add_levels(9, 64512, 0.125);
        model.add_tails(3, 0.0625);
        assert_eq!(
            model.reach(65536),
            Reach {
                levels: 18,
                blocks: 129_024,
                tails: 6
            }
        );
        model.add_levels(30, 1000, 0.125);
        model.add_tails(40, 0.25);
        assert_eq!(
            model.reach(65536),
            Reach {
                levels: 60,
                blocks: 129_024,
                tails: 80
            }
        );
        // Only small readings: the blocks keep the floor, the levels and the tails do not.
        for _ in 0..WINDOW {
            model.add_levels(1, 1000, 0.0625);
            model.add_tails(2, 0.0625);
        }
        assert_eq!(
            model.reach(65536),
            Reach {
                levels: 2,
                blocks: 65536,
                tails: 4
            }
        );
    }

    /// T5 (verdict 1033 C2): a change of a part's cost shows fully within [`WINDOW`] readings,
    /// and the other part's price does not move with it (no shared intercept).
    #[test]
    fn a_change_of_cost_shows_within_the_window() {
        let mut model = CostModel::default();
        for _ in 0..100 {
            model.add_levels(8, 65536, 0.125);
            model.add_tails(40, 0.25);
        }
        let levels = model.prices().levels;
        for i in 0..WINDOW {
            model.add_tails(40, 0.5);
            if i + 1 < WINDOW {
                assert!(model.prices().tail < Some(0.5 / 40.0), "{i}");
            }
        }
        assert_eq!(model.prices().tail, Some(0.5 / 40.0));
        assert_eq!(model.prices().levels, levels);
    }
}
