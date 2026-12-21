//! Which instances the walk of the reach (`instance_stream::reach_walk`) visits in a frame.
//!
//! The walk reads each shape, its bound and the chain of nodes above it: too much for the whole
//! table in each frame (3 ms of a frame of 10.7 ms at Balmora, 2026-12-21). Most of the table is
//! statics, for which nothing changes. So a walk visits:
//! - every time: what can move by itself (the caller's [`Fate::Every`]) and what is new;
//! - the instances that left the main view's list since the walk before, and those that joined it
//!   with their cast off: a shape that the game hides in front of the camera loses its shadow at
//!   once;
//! - the rest in turns, one part of [`frames`] in each walk, in the order in which the instances
//!   were made, so that the shapes of one object are mostly in one part.
//!
//! So a change of a static out of the view (hidden, shown, another level of detail, a first move)
//! can come `frames - 1` walks late. [`ReachQueue::all_next`] asks for a walk of everything.
//!
//! The lists hold addresses that may be freed since: the caller looks each up in its table, with
//! the id, before it reads the shape.

use core::sync::atomic::{AtomicU32, Ordering};

/// The walks that visit the whole table once, without a setting.
const FRAMES: u32 = 8;
const MOST_FRAMES: u32 = 64;
/// 0 until the first read takes `NIRENDER_REACH_FRAMES`.
static SETTING: AtomicU32 = AtomicU32::new(0);

/// The walks in which the turns visit the whole table once: `NIRENDER_REACH_FRAMES` or
/// `nirender.reachFrames`, 1 to 64. With 1, each walk visits everything.
pub fn frames() -> u32 {
    let value = SETTING.load(Ordering::Relaxed);
    if value != 0 {
        return value;
    }
    let from_env = crate::switches::parsed("NIRENDER_REACH_FRAMES", "a number from 1 to 64", |text| {
        text.parse().ok().filter(|n| (1..=MOST_FRAMES).contains(n))
    });
    set_frames(from_env.unwrap_or(FRAMES));
    SETTING.load(Ordering::Relaxed)
}

pub fn set_frames(value: u32) {
    SETTING.store(value.clamp(1, MOST_FRAMES), Ordering::Relaxed);
}

/// Where a visit comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The list of every walk.
    Every,
    /// The turns, at this index.
    Turn(usize),
    /// The main view's list: the instance has its visit in one of the others too.
    View,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visit {
    pub shape: usize,
    pub id: u32,
    pub from: Source,
}

/// When an instance gets its next visit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// The table has no such instance now.
    Gone,
    Every,
    Turns,
}

#[derive(Default)]
pub struct ReachQueue {
    every: Vec<(usize, u32)>,
    /// A shape of 0 is an entry that left; [`ReachQueue::end`] removes them after a round.
    turns: Vec<(usize, u32)>,
    next: usize,
    /// The instances of the main view's list at the walk before, and those that joined it since
    /// (`true`: with the cast off).
    before: Vec<(usize, u32)>,
    joined: Vec<(usize, u32, bool)>,
    all: bool,
    visits: Vec<Visit>,
}

impl ReachQueue {
    /// A new instance: the next walk visits it.
    pub fn made(&mut self, shape: usize, id: u32) {
        self.every.push((shape, id));
    }

    /// The instance joined the main view's list.
    pub fn joined_view(&mut self, shape: usize, id: u32, cast_off: bool) {
        self.joined.push((shape, id, cast_off));
    }

    /// The next walk visits everything: what the walks know is old.
    pub fn all_next(&mut self) {
        self.all = true;
    }

    /// No walk at the end of a main view: the next one visits everything.
    pub fn no_walk(&mut self) {
        self.all = true;
        self.before.clear();
        self.joined.clear();
    }

    /// The visits of a walk, and whether it starts a round of the turns. An instance can be in
    /// them twice, the second time from the view. Each visit goes to [`ReachQueue::settle`], then
    /// the list to [`ReachQueue::end`].
    pub fn begin(&mut self, frames: u32) -> (Vec<Visit>, bool) {
        let whole = core::mem::take(&mut self.all) || frames <= 1;
        if whole {
            self.next = 0;
        }
        let frames = if whole { 1 } else { frames as usize };
        let mut visits = core::mem::take(&mut self.visits);
        visits.clear();
        let starts = self.next == 0;
        let list = self.every.drain(..);
        visits.extend(list.map(|(shape, id)| Visit {
            shape,
            id,
            from: Source::Every,
        }));
        let part = self.turns.len().div_ceil(frames);
        let end = (self.next + part).min(self.turns.len());
        for i in self.next..end {
            let (shape, id) = self.turns[i];
            if shape != 0 {
                visits.push(Visit {
                    shape,
                    id,
                    from: Source::Turn(i),
                });
            }
        }
        self.next = end;
        let view = |shape, id| Visit {
            shape,
            id,
            from: Source::View,
        };
        visits.extend(self.before.iter().map(|&(shape, id)| view(shape, id)));
        visits.extend(self.joined.iter().filter(|j| j.2).map(|&(shape, id, _)| view(shape, id)));
        (visits, starts)
    }

    pub fn settle(&mut self, visit: Visit, fate: Fate) {
        let entry = (visit.shape, visit.id);
        match (visit.from, fate) {
            (Source::View, _) | (Source::Turn(_), Fate::Turns) | (Source::Every, Fate::Gone) => {}
            (Source::Every, Fate::Every) => self.every.push(entry),
            (Source::Every, Fate::Turns) => self.turns.push(entry),
            (Source::Turn(i), Fate::Gone) => self.turns[i].0 = 0,
            (Source::Turn(i), Fate::Every) => {
                self.turns[i].0 = 0;
                self.every.push(entry);
            }
        }
    }

    /// The end of the walk of `visits`, which come back for their buffer.
    pub fn end(&mut self, visits: Vec<Visit>) {
        self.visits = visits;
        if self.next >= self.turns.len() {
            self.turns.retain(|entry| entry.0 != 0);
            self.next = 0;
        }
        self.before.clear();
        self.before.extend(self.joined.drain(..).map(|(shape, id, _)| (shape, id)));
    }

    /// The entries of each list, for the report.
    pub fn sizes(&self) -> [usize; 2] {
        [self.every.len(), self.turns.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One walk in which `fate` says where each instance goes: the shapes it visited.
    fn walk(q: &mut ReachQueue, frames: u32, fate: impl Fn(usize) -> Fate) -> Vec<usize> {
        let (visits, _) = q.begin(frames);
        for &visit in &visits {
            q.settle(visit, fate(visit.shape));
        }
        let shapes = visits.iter().map(|v| v.shape).collect();
        q.end(visits);
        shapes
    }

    /// 1 and 2 move, 11 to 26 do not.
    fn kind(shape: usize) -> Fate {
        if shape < 10 {
            Fate::Every
        } else {
            Fate::Turns
        }
    }

    fn filled() -> ReachQueue {
        let mut q = ReachQueue::default();
        for shape in [1, 2].into_iter().chain(11..27) {
            q.made(shape, shape as u32);
        }
        assert_eq!(walk(&mut q, 8, kind).len(), 18, "new instances get their visit at once");
        assert_eq!(q.sizes(), [2, 16]);
        q
    }

    #[test]
    fn a_round_visits_each_static_once_and_the_movers_every_time() {
        let mut q = filled();
        let mut statics = Vec::new();
        for _ in 0..8 {
            let shapes = walk(&mut q, 8, kind);
            assert_eq!(shapes[..2], [1, 2]);
            assert_eq!(shapes.len(), 4);
            statics.extend_from_slice(&shapes[2..]);
        }
        assert_eq!(statics, (11..27).collect::<Vec<_>>(), "in the order they were made");
    }

    #[test]
    fn one_frame_visits_everything_each_time() {
        let mut q = filled();
        walk(&mut q, 8, kind);
        for _ in 0..3 {
            assert_eq!(walk(&mut q, 1, kind).len(), 18);
        }
    }

    #[test]
    fn a_walk_of_everything_can_be_asked_for() {
        let mut q = filled();
        walk(&mut q, 8, kind);
        q.all_next();
        assert_eq!(walk(&mut q, 8, kind).len(), 18);
        assert_eq!(walk(&mut q, 8, kind).len(), 4, "and only once");
        q.joined_view(11, 11, true);
        q.no_walk();
        assert_eq!(walk(&mut q, 8, kind).len(), 18);
    }

    #[test]
    fn what_left_the_view_gets_a_visit_in_the_next_walk() {
        let mut q = filled();
        q.joined_view(26, 26, false);
        assert!(!walk(&mut q, 8, kind).contains(&26), "in the view, its cast on");
        assert!(walk(&mut q, 8, kind).contains(&26));
        assert!(!walk(&mut q, 8, kind).contains(&26));
        q.joined_view(25, 25, true);
        assert!(walk(&mut q, 8, kind).contains(&25), "its cast must go on again");
    }

    #[test]
    fn an_instance_changes_its_list_and_leaves() {
        let mut q = filled();
        // Everything starts to move, then 11 to 26 are gone.
        for _ in 0..8 {
            walk(&mut q, 8, |_| Fate::Every);
        }
        assert_eq!(q.sizes(), [18, 0]);
        walk(&mut q, 8, |shape| if shape < 10 { Fate::Turns } else { Fate::Gone });
        assert_eq!(q.sizes(), [0, 2]);
        for _ in 0..2 {
            walk(&mut q, 8, |_| Fate::Gone);
        }
        assert_eq!(q.sizes(), [0, 0]);
    }
}
