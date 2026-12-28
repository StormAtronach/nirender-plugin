//! The water of the extension in place of the water plane of the game
//! ([`Extension::draw_water_plane`]): when its call comes, and the split of the world's blends at
//! the plane, those of the engine's path and those of the retained table.
//!
//! The game's plane has no event of its own in the stream: its first draw of a frame marks the
//! place of the water in the order of the frame, and a frame without one (the engine culls the
//! plane out of the view) has the call before the sorted blends or at the world's end.

use crate::player::items::ExtensionPass;
use crate::retained::{EntryFilter, RetainedView, SCENE_SLOTS};
use crate::*;

/// The scene slot of one side of the water plane for the table's draws that blend and write no
/// depth ([`PipelineKey::translucent`]), as the engine path draws them (`Player::issue`): on the far
/// side before the water's call, on the camera's side after it. The other draws of the view keep
/// the view's own slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitSlot {
    pub slot: u32,
    /// Only the draws that blend and write no depth: a draw again of entries that drew before
    /// (the camera's side after the call), or ahead of their turn (the far side before it).
    pub only: bool,
}

/// A run of the table's entries drawn on the far side before the water's call, with its view: the
/// camera's side draws them again after it (`Player::split_table_behind`).
pub(crate) type SplitRun = (RetainedView, Vec<(u64, u32, u32, u32)>);

/// The two sides of the plane in [`WaterPlaneState::slots`]: before the water's call, and after it.
pub(crate) const SPLIT_FAR: usize = 0;
pub(crate) const SPLIT_NEAR: usize = 1;

/// The water plane of a picture.
#[derive(Default)]
pub(crate) struct WaterPlaneState {
    /// The call of the water is in the items of the picture.
    pub(crate) sent: bool,
    /// The plane of the split ([`WaterPlane::split`]) while its call is still to come in the
    /// items that run: the world draws that blend and write no depth draw on its far side only.
    pub(crate) ahead: Option<[f64; 4]>,
    /// The plane after the call: they draw on the side of the camera only.
    pub(crate) drawn: Option<[f64; 4]>,
    /// The scene slots of the split for the table: the far side and the camera's side, taken
    /// together at their first use in the picture ([`Player::split_slots`]).
    pub(crate) slots: Option<[u32; 2]>,
    /// The table's entries that blend and write no depth, drawn on the far side before the
    /// call, with their view: they draw again on the camera's side after it.
    pub(crate) kept: Vec<SplitRun>,
}

impl WaterPlaneState {
    /// The side of the plane that the world's blends take now, and the plane that keeps it:
    /// [`SPLIT_NEAR`] after the water's call, [`SPLIT_FAR`] before it in a frame whose items have
    /// the call. The same for the engine's path and for the table.
    pub(crate) fn side(&self) -> Option<(usize, [f64; 4])> {
        match (self.drawn, self.ahead) {
            (Some(plane), _) => Some((SPLIT_NEAR, plane)),
            (None, Some(plane)) => Some((SPLIT_FAR, plane.map(|v| -v))),
            (None, None) => None,
        }
    }
}

/// The word of the ring for the plugin (`RING_TAKES`): the bit of the class that the helper
/// draws itself.
fn takes_word(water_plane: bool) -> u32 {
    u32::from(water_plane) << scene::CLASS_WATER_PLANE
}

impl Player {
    /// The classes of the game that the helper draws itself in this frame, for the plugin.
    pub(crate) fn water_plane_takes(&self) -> u32 {
        takes_word(self.parameters.as_ref().is_some_and(|p| p.water_plane.is_some()))
    }

    /// True for a draw into the back buffer that the extension's answers take away: one of the
    /// water plane, where the first of a frame puts the call of the water into the items, or one
    /// of the sun's glare while it is hidden.
    pub(crate) fn extension_takes_draw(&mut self, class: u32) -> bool {
        let Some(parameters) = self.parameters.as_ref() else {
            return false;
        };
        match class {
            scene::CLASS_WATER_PLANE if parameters.water_plane.is_some() => {
                if !self.water_plane.sent {
                    let facts = self.world_facts(false);
                    self.send_water_plane(facts);
                }
                true
            }
            stream_records::CLASS_SUN_GLARE => parameters.hide_sun_glare,
            _ => false,
        }
    }

    /// The call of the water when no draw of the world camera's scenes brought it in this frame,
    /// with the camera of the world's end: the engine culls its water plane when the plane is out
    /// of the view (high above the sea), and the water of the extension must still draw. The
    /// Direct3D 9 path of MGE XE does the same at the end of the scene after the world
    /// (`renderStageWater` when `waterDrawn` is false).
    pub(crate) fn missing_water_plane(&mut self) {
        if self.takes == 0 || self.water_plane.sent || !self.drawing() {
            return;
        }
        if let Some(facts) = self.world_end_facts {
            self.send_water_plane(facts);
        }
    }

    fn send_water_plane(&mut self, facts: WorldFacts) {
        self.water_plane.sent = true;
        self.send_before_blends();
        self.items.push(Item::WaterPlane(Box::new(facts), self.world_draws.len()));
    }

    /// Gives the extension its call in place of the water plane of the game. `drawn` is the
    /// number of world draws before the call. With a split ([`WaterPlane::split`]): the world
    /// draws that blend, write no depth and come after the call go into the picture first, on
    /// the far side of the plane (those before the call are there already, on that side only);
    /// after the call each of them that came before it goes on the side of the camera, over the
    /// call's drawing. The table's blends take the same split.
    pub(crate) fn draw_water_plane(&mut self, facts: &WorldFacts, drawn: usize) {
        let Some(mut extension) = self.extension.take() else { return };
        let plane = self.parameters.as_ref().and_then(|p| p.water_plane?.split);
        let drawn = drawn.min(self.world_draws.len());
        if let Some(plane) = plane {
            self.replay_blended(drawn.., plane.map(|v| -v), facts.target_size);
            self.split_table_ahead();
            self.water_plane.ahead = None;
            self.water_plane.drawn = Some(plane);
        }
        let names = ("picture: the water plane", "depth: the water plane");
        pass_report::on_request(&[names.0, names.1]);
        let reads = extension.reads(ReadingCall::WaterPlane);
        let read = self.reading_scene(facts, extension.as_mut(), reads, false, names, false);
        let scene = read.scene(facts);
        let call = ExtensionPass {
            span: None,
            group: "extension: the water plane",
            time: TIME_EXT_CLASS,
            clamp: true,
            table: false,
        };
        self.in_extension_pass(facts.target, call, |pass, replayer| {
            extension.draw_water_plane(&scene, pass, replayer)
        });
        if let Some(plane) = plane {
            // The table's blends from before the call go after the engine path's: the two keep
            // their own orders, not one order between them.
            self.replay_blended(..drawn, plane, facts.target_size);
            self.split_table_behind();
        }
        self.extension = Some(extension);
    }

    /// Draws the world draws in `range` that blend and write no depth again, into the pass,
    /// only where they are on the positive side of `plane`.
    fn replay_blended(
        &mut self,
        range: impl std::slice::SliceIndex<[Rc<Draw>], Output = [Rc<Draw>]>,
        plane: [f64; 4],
        target_size: (u32, u32),
    ) {
        self.begin_pass();
        let Some(pass) = self.pass.as_mut() else { return };
        let world = std::mem::take(&mut self.world_draws);
        let samples = self.pass_samples;
        let mut replayer = Replayer {
            renderer: &mut self.renderer,
            target: pass_target(self.pass_target.is_some()),
            kept: &world[range],
            instances: &self.frame_instances,
            clamp: None,
            table: None,
        };
        replayer.replay(
            pass,
            &ReplayView {
                world: None,
                view: None,
                projection: None,
                target_size,
                samples,
                flip_cull: false,
                clip_plane: Some(plane),
                opaque_only: false,
                translucent_only: true,
                force_depth_test: false,
                classes: ReplayView::WORLD,
            },
        );
        self.world_draws = world;
    }

    /// A run of the table's sorted blends at the flush of the engine's queue, with the
    /// water-plane split of the main view: on the far side before the water's call (kept for
    /// the camera's side after it), on the camera's side after it. A view of its own has no split.
    pub(crate) fn draw_sorted_split(&mut self, view: Option<RetainedView>, entries: Vec<(u64, u32, u32, u32)>) {
        let main = view.is_some_and(|v| v.scene_slot == 0);
        let split = if main { self.split_now(false) } else { None };
        let view = view.map(|v| RetainedView {
            split: split.map(|(_, split)| split),
            ..v
        });
        if let (Some((SPLIT_FAR, _)), Some(view)) = (split, view) {
            self.keep_for_camera_side(view, &entries);
        }
        self.draw_sorted_run(view, entries);
    }

    /// The scene slots of the water-plane split in this picture: [`SPLIT_FAR`] the far side of
    /// the plane, [`SPLIT_NEAR`] the camera's side. Each is a copy of the main view's
    /// scene with the plane in the space of the table's instances. Both are taken together at
    /// the first use, so a draw on the far side always has its draw on the camera's side. [`None`]
    /// without a plane in the frame, or when the slots of the frame are full: the table's
    /// blends then draw as without a split (counted, and the first time in the log).
    fn split_slots(&mut self) -> Option<[u32; 2]> {
        if let Some(slots) = self.water_plane.slots {
            return Some(slots);
        }
        let plane = self.water_plane.drawn.or(self.water_plane.ahead)?;
        let used = self.renderer.scene_slots_used;
        let far = engine::views::take_slot(&mut self.renderer.scene_slots_used, SCENE_SLOTS);
        let near = engine::views::take_slot(&mut self.renderer.scene_slots_used, SCENE_SLOTS);
        let (Some(far), Some(near)) = (far, near) else {
            self.renderer.scene_slots_used = used;
            if self.renderer.counts.split_slots_dropped == 0 {
                println!(
                    "split: the scene slots of the frame are full: the table's blends draw without the water plane's split (frame {})",
                    self.renderer.counts.frames
                );
            }
            self.renderer.counts.split_slots_dropped += 1;
            return None;
        };
        for (slot, plane) in [(far, plane.map(|v| -v)), (near, plane)] {
            let mut scene = self.renderer.scene_main;
            scene.clip_plane = plane_of_draw(plane, self.retained.light_origin());
            self.renderer.write_scene(slot, &scene);
        }
        let slots = [far, near];
        self.water_plane.slots = Some(slots);
        Some(slots)
    }

    /// The side of the plane that the table's blends take now ([`WaterPlaneState::side`]), with
    /// its split for the main view.
    pub(crate) fn split_now(&mut self, only: bool) -> Option<(usize, SplitSlot)> {
        let (side, _) = self.water_plane.side()?;
        let slots = self.split_slots()?;
        Some((side, SplitSlot { slot: slots[side], only }))
    }

    /// Keeps the entries of `entries` that blend and write no depth, drawn with `view` on the far
    /// side before the water's call, for their draw on the camera's side after it.
    pub(crate) fn keep_for_camera_side(&mut self, view: RetainedView, entries: &[(u64, u32, u32, u32)]) {
        let kept: Vec<_> = entries
            .iter()
            .copied()
            .filter(|entry| self.retained.translucent(entry))
            .collect();
        if !kept.is_empty() {
            self.water_plane.kept.push((view, kept));
        }
    }

    /// Draws a run of the table's entries with the split slot of `side`, only the draws that blend
    /// and write no depth.
    fn draw_split_only(&mut self, view: RetainedView, entries: Vec<(u64, u32, u32, u32)>, side: usize) {
        let Some(slots) = self.split_slots() else { return };
        let split = SplitSlot {
            slot: slots[side],
            only: true,
        };
        self.draw_sorted_run(
            Some(RetainedView {
                split: Some(split),
                ..view
            }),
            entries,
        );
    }

    /// The table's part of the water-plane split at the water's call, before it: the blends of the
    /// flushes still to come draw on the far side now, as `replay_blended(drawn..)` does for the
    /// engine path; their own turn draws them on the camera's side. A place whose held draw waits
    /// for it goes to the extension, not here.
    fn split_table_ahead(&mut self) {
        let Some(view) = self.retained.sorted_view else { return };
        let mut entries = Vec::new();
        for (waiting, _) in &self.frame_sorted {
            if let crate::Waiting::Table(id) = *waiting {
                if !self.held_sorted_wait.iter().any(|held| held.0 == id) {
                    self.retained.entries_of(id, EntryFilter::PLACED, &mut entries);
                }
            }
        }
        entries.retain(|entry| self.retained.translucent(entry));
        if !entries.is_empty() {
            self.draw_split_only(view, entries, SPLIT_FAR);
        }
    }

    /// The table's part of the water-plane split at the water's call, after it: the blends that
    /// drew on the far side before the call draw again on the camera's side, in their order.
    fn split_table_behind(&mut self) {
        for (view, entries) in core::mem::take(&mut self.water_plane.kept) {
            self.draw_split_only(view, entries, SPLIT_NEAR);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{takes_word, WaterPlaneState, SPLIT_FAR, SPLIT_NEAR};

    /// The word that the plugin reads has the place and the value that it had before the classes
    /// of the extension were named: bit 10, alone, or 0.
    #[test]
    fn the_word_for_the_plugin_is_the_bit_of_the_water_plane() {
        assert_eq!(takes_word(true), 1 << 10);
        assert_eq!(takes_word(false), 0);
    }

    /// Before the call the blends draw on the far side, after it on the camera's side, with no
    /// split without a plane.
    #[test]
    fn the_blends_take_the_side_of_the_call() {
        let plane = [0.0, 0.0, 1.0, -5.0];
        let mut state = WaterPlaneState::default();
        assert_eq!(state.side(), None);
        state.ahead = Some(plane);
        assert_eq!(state.side(), Some((SPLIT_FAR, [0.0, 0.0, -1.0, 5.0])));
        state.ahead = None;
        state.drawn = Some(plane);
        assert_eq!(state.side(), Some((SPLIT_NEAR, plane)));
    }
}
