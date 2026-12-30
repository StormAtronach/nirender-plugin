//! The items of a frame: their run, the steps of the plan, the world's start and end,
//! the parts the extension draws (the held draws, the post).

use crate::engine::views::PlaceList;
use crate::lights::LightHandles;
use crate::objects::CreateView;
use crate::pass_report::Skip;
use crate::stamps::{Stamp, StampKind, Stamps};
use crate::*;

/// The view groups of the main view that draw the table. Each name is that of the group's GPU span
/// and of its CPU time (`view_times`): both cover the same items. The sorted blends' items also
/// draw the engine's blends that the sorted list took in (`merged_blends`).
const MAIN_VIEW_OPAQUE: &str = "the table's opaque slots";
const MAIN_VIEW_SORTED: &str = "sorted blends (the engine's and the table's)";

/// The copy of the depth before the world, for the post chain and the held shapes.
const BEFORE_DEPTH: &str = "depth: before the world";
/// The copies of the depth around a late sorted run ([`late_depth`]).
pub(crate) const LATE_BEFORE: &str = "depth: before late sorted blends";
/// The same copy for the soft particles, when no late sorted run makes it ([`crate::soft_particles`]).
pub(crate) const SOFT_DEPTH: &str = "depth: for the soft particles";
const LATE_AFTER: &str = "depth: after late sorted blends";
/// The post chain's span, and its part in the pass report: the extension notes the same name.
const POST_CHAIN: &str = "the post chain (extension)";
/// The calls of the extension between the solid world and what blends over it.
const BEFORE_BLENDS: &str = "before the blends (extension)";

/// The lists of places that the items draw, each one time: a run has one item, and the first
/// [`Item::ViewSorted`] of a group takes all its sorted places.
fn place_lists(items: &[Item]) -> Vec<PlaceList> {
    let mut sorted = FxHashSet::default();
    items
        .iter()
        .filter_map(|item| match *item {
            Item::ViewPlaces(group, run) => Some(PlaceList::Run(group, run)),
            Item::ViewSorted(group) => sorted.insert(group).then_some(PlaceList::Sorted(group)),
            _ => None,
        })
        .collect()
}

/// A call of the extension in the pass of the frame ([`Player::in_extension_pass`]).
pub(crate) struct ExtensionPass {
    /// The name of the call's GPU span, when it has one of its own.
    pub(crate) span: Option<&'static str>,
    /// The debug group of the call in the pass.
    pub(crate) group: &'static str,
    /// The slot of the call's CPU time in [`Counts::times`].
    pub(crate) time: usize,
    /// The replayer has the clamp of the scene, in a pass on the game's targets.
    pub(crate) clamp: bool,
    /// The replayer has the table ([`Replayer::table`]).
    pub(crate) table: bool,
}

/// What a call of the extension that reads the frame has ([`Player::reading_scene`]): the device
/// for its scene, and the copies and lights that its scene points to.
pub(crate) struct SceneReads {
    device: Rc<wgpu::Device>,
    queue: crate::queue::Queue,
    commands: Rc<FrameCommands>,
    picture: Option<wgpu::TextureView>,
    depth: Option<wgpu::TextureView>,
    before_depth: Option<wgpu::TextureView>,
    lights: Option<LightHandles>,
}

impl SceneReads {
    /// The scene of the call: that of `facts`, with what it reads.
    pub(crate) fn scene<'a>(&'a self, facts: &WorldFacts) -> SceneView<'a> {
        let mut scene = facts.view(&self.device, &self.queue, &self.commands);
        scene.picture = self.picture.as_ref();
        scene.depth = self.depth.as_ref();
        scene.before_depth = self.before_depth.as_ref();
        scene.lights = self.lights.as_ref().map(LightHandles::frame_lights);
        scene
    }
}

impl Player {
    /// Does the items of the frame that are not done yet. See [`Item`].
    pub(crate) fn run_items(&mut self) {
        if !self.drawing() {
            self.lose_waiting_tiles();
            self.items.clear();
            return;
        }
        let items = std::mem::take(&mut self.items);
        let clock = ticks::Clock::now();
        let inside_before = sum_except(&self.renderer.counts.times, TIME_ITEMS);
        self.renderer.flush_particles();
        self.renderer.flush_tangents();
        self.renderer.flush_morphs();
        self.run_items_inner(items);
        let inside_after = sum_except(&self.renderer.counts.times, TIME_ITEMS);
        self.renderer.counts.times[TIME_ITEMS] += clock.elapsed().saturating_sub(inside_after - inside_before);
    }

    /// The kinds of slot ([`crate::retained::slot_kind`]) that the table lights for each vertex
    /// in the mode `world`, a bit each, by the last frame's shade: a kind without
    /// [`crate::PER_PIXEL_BIT`]; every kind when the frame had no shade. 0 in the mode `engine`
    /// and before any frame with a world.
    fn vertex_kinds(&self) -> u8 {
        if !self.renderer.clusters.world {
            return 0;
        }
        match &self.shade_last {
            Some(Some(shade)) => (0..8)
                .filter(|&kind| shade.flags[kind] & crate::PER_PIXEL_BIT == 0)
                .fold(0, |kinds, kind| kinds | 1 << kind),
            Some(None) => 0xFF,
            None => 0,
        }
    }

    /// The kinds of slot that the table lights for each pixel in the mode `world` (with
    /// [`crate::PER_PIXEL_BIT`] in the last frame's shade) while the last frame's world had point
    /// lights with no end (`Clusters::world_no_end`, W587): their slots take a world run, and the
    /// shader takes only the lights with no end from it. 0 otherwise.
    fn pixel_kinds(&self) -> u8 {
        if !self.renderer.clusters.world || self.renderer.clusters.world_no_end == 0 {
            return 0;
        }
        match &self.shade_last {
            Some(Some(shade)) => (0..8)
                .filter(|&kind| shade.flags[kind] & crate::PER_PIXEL_BIT != 0)
                .fold(0, |kinds, kind| kinds | 1 << kind),
            _ => 0,
        }
    }

    /// The world's start: the origin of the instances follows its camera, and the texture
    /// effects under a turning billboard turn for that camera.
    pub(crate) fn prepare_world(&mut self, facts: &WorldFacts) {
        self.retained.rebase(
            facts.origin,
            &self.renderer.lights_known,
            &mut self.renderer.retained_instance_copy,
        );
        let began = std::time::Instant::now();
        self.retained
            .turn_effects(&crate::effect_turn::Camera::of_view(&facts.view, facts.eye()));
        self.retained.counts.turn_seconds += began.elapsed().as_secs_f64();
    }

    pub(crate) fn run_items_inner(&mut self, items: Vec<Item>) {
        self.water_plane.ahead = self
            .parameters
            .as_ref()
            .and_then(|p| p.water_plane?.split)
            .filter(|_| items.iter().any(|item| matches!(item, Item::WaterPlane(..))));
        // A split flush did these already when a texture run went ahead of the world's start.
        if let Some(facts) = items.iter().find_map(|item| {
            if let Item::WorldStart(facts) = item {
                Some(facts)
            } else {
                None
            }
        }) {
            if !std::mem::take(&mut self.world_prepared) {
                self.prepare_world(facts);
            }
        }
        // The saved poses before the upload, which makes room for them in the palette.
        let lists = place_lists(&items);
        let spares = self.save_poses(&lists);
        let began = std::time::Instant::now();
        let segment = self.renderer.retained_records;
        // The world runs of the slots go up with the records. The shade of this frame and its
        // clusters come after the upload, so the kinds come from the last frame's.
        let (vertex_kinds, pixel_kinds) = (self.vertex_kinds(), self.pixel_kinds());
        self.retained.refresh_world_runs(vertex_kinds, pixel_kinds);
        self.renderer.retained_upload(&mut self.retained);
        // A new shape can make the segment grow in any frame. The uploads below write the frame's
        // records and instances again, at the new place.
        Instance::follow_segment(&mut self.frame_instances, segment, self.renderer.retained_records);
        self.retained.counts.upload_seconds += began.elapsed().as_secs_f64();
        self.renderer.upload_lights(&self.frame_lights);
        self.renderer.upload_bones(&self.frame_bones);
        // The small group and the copies of its draws, in the records and instances of the
        // frame before their upload.
        let small = self.mark_small_draws(&items);
        // The extra instances and records of the places, also before their upload. Their slots
        // are numbers of the segment as it is now, so they come after `follow_segment`.
        self.copy_places(&lists);
        // Room for the copies that the parts of the frame make (clipped draws, replays).
        let copies = 3 * self.renderer.record_count + 256;
        let generations = (self.renderer.record_generation, self.renderer.instance_generation);
        let frame = self.renderer.counts.frames;
        self.renderer.upload_instances(&self.frame_instances, copies);
        self.renderer.upload_records(copies);
        let instances = self.retained.counts.instances;
        if (self.renderer.record_generation, self.renderer.instance_generation) != generations && instances != 0 {
            // A buffer that grew in these uploads is new and zeroed: the table's segment goes
            // into it now, or every draw of the table reads zeros in this frame (audit U4-03).
            // The upload before them sized the segment; this one writes the whole of it.
            self.renderer.retained_upload(&mut self.retained);
            println!("buffers: a buffer grew at frame {frame} with {instances} instances in the table");
        }
        let draws = items.iter().filter(|item| matches!(item, Item::Draw(_))).count();
        // The retained instances: a view of them in the world and in each replay.
        self.renderer
            .reserve_indirect(self.frame_args.len() + draws + 64 + 8 * self.retained.most_args());
        // The resources of the extension for the frame.
        let (values, texture, shadow_map) = self.parameters.as_ref().map_or(([[0.0f32; 4]; 32], None, None), |p| {
            (p.values, p.texture.clone(), p.shadow_map.clone())
        });
        self.renderer
            .queue
            .write_buffer(&self.renderer.frame_uniform, 0, bytemuck::cast_slice(&values));
        let texture = texture.unwrap_or_else(|| self.renderer.white.clone());
        let shadow_map = shadow_map.unwrap_or_else(|| self.renderer.no_shadow_map.clone());
        let clock = ticks::Clock::now();
        // The lights of the world (`MGE_XE_LIGHTS=world`): the table's lights shaded for the
        // main view before the clusters, which bin them; `draw_retained_main` takes the shade.
        let world_start = items.iter().find_map(|item| {
            if let Item::WorldStart(facts) = item {
                Some(facts)
            } else {
                None
            }
        });
        self.table_shaded = None;
        self.lights_drawn = None;
        // A frame with no set of the world's lights (no light events of MWSE) keeps the draws'
        // own lights: the clusters are not built for the world, so no draw takes them.
        let world = match world_start.filter(|_| self.renderer.clusters.world) {
            Some(facts) => {
                let slots = self.retained.world_light_slots();
                if slots.is_empty() {
                    None
                } else {
                    self.table_shaded = Some(self.make_table_shade(&facts.view));
                    Some((
                        slots,
                        self.retained.set_to_scene(facts.origin),
                        self.retained.set_to_scene(None),
                        facts.origin,
                    ))
                }
            }
            None => None,
        };
        let renderer = &mut self.renderer;
        // The view and the projection of the scene: those of the start of the world, as the
        // lights of the extension have them.
        let scene = world_start.map(|facts| (facts.view, facts.projection, facts.depth_range()));
        match (world, self.table_shaded.as_ref()) {
            (Some((slots, to_scene, to_world, camera)), Some((lights, _))) => {
                renderer.clusters.build_world(
                    &renderer.device,
                    &renderer.queue,
                    lights,
                    &slots,
                    scene,
                    camera,
                    to_scene,
                    to_world,
                    self.frame_size,
                    &mut renderer.counts,
                );
            }
            _ => {
                renderer.clusters.build(
                    &renderer.device,
                    &renderer.queue,
                    &self.frame_lights,
                    scene,
                    self.frame_size,
                    &mut renderer.counts,
                );
            }
        }
        renderer.counts.times[TIME_CLUSTERS] += clock.elapsed();
        // The copy of the frame before: this frame's copy goes into the same texture, unless the
        // size of the target changes (`start_world` then leaves the land out for the frame).
        renderer.far_land_bound = self.before_depth.as_ref().map(|copy| copy.texture.clone());
        let far_land_depth = self.before_depth.as_ref().map_or(&renderer.no_far_land, |copy| &copy.depth);
        // The depth that the soft particles read: this frame's copy goes into the same texture. In
        // the first frame with such a draw there is no texture yet, and nothing fades.
        let soft_depth = self.late_before.as_ref().map_or(&renderer.no_far_land, |copy| &copy.depth);
        let group = frame_group(
            &mut renderer.frame_kept,
            &renderer.device,
            &renderer.frame_layout,
            &renderer.frame_uniform,
            &renderer.frame_sampler,
            &texture,
            &shadow_map,
            &renderer.shadow_sampler,
            far_land_depth,
            soft_depth,
            &renderer.clusters,
            &renderer.light_buffer,
            &renderer.bone_buffer,
            &renderer.record_buffer,
            &renderer.light_index_buffer,
            &renderer.scene_buffer,
            &renderer.retained_light_buffer,
            &renderer.retained_bone_buffer,
            &renderer.influences.buffer,
            &renderer.effect_entry_buffer,
            &renderer.land_grid_buffer,
        );
        if *renderer.frame_group != group {
            renderer.frame_group = Rc::new(group);
        }
        // The GPU time of the frame by part (`MGE_XE_GPU_TIME=1`): one span for each group of
        // items of one kind in one phase of the frame. The world's start and end, the post
        // chain and the first person's depth have spans of their own inside.
        let (mut world_started, mut world_ended, mut posted) = (false, false, false);
        let mut group: Option<(&'static str, Stamp)> = None;
        for (index, item) in items.into_iter().enumerate() {
            let label = match &item {
                Item::Draw(_) | Item::Screen(_) if posted => Some("game: the interface"),
                Item::Draw(_) | Item::Screen(_) if world_ended => Some("game: after the world (first person)"),
                Item::Draw(_) | Item::Screen(_) if world_started => Some("game: draws in the world"),
                Item::Draw(_) | Item::Screen(_) => Some("game: before the world (sky)"),
                Item::ViewPlaces(group, _) | Item::ViewSorted(group) => Some(self.view_group_name(*group)),
                Item::SortedBlends(_) => Some(MAIN_VIEW_SORTED),
                Item::MainView(_) => Some(MAIN_VIEW_OPAQUE),
                Item::WaterPlane(..) => Some("the water plane (extension)"),
                Item::HeldHere(..) => Some("a held draw in place (extension)"),
                Item::Target(_) | Item::Clear(..) | Item::Viewport(_) | Item::TileCopy(_) => {
                    group.as_ref().map(|(name, _)| *name)
                }
                Item::WorldStart(_)
                | Item::TierStart(..)
                | Item::TierEnd(..)
                | Item::TierPost(..)
                | Item::WorldEnd(..)
                | Item::BeforeBlends(_)
                | Item::Post(_)
                | Item::FirstPersonDepth(_)
                | Item::ShadowCastersDepth => None,
            };
            if group.as_ref().map(|(name, _)| *name) != label {
                if let Some((_, at)) = group.take() {
                    self.part_end(at);
                }
                if let Some(name) = label {
                    let at = self.part_begin(name);
                    group = Some((name, at));
                }
            }
            match &item {
                Item::WorldStart(_) => {
                    world_started = true;
                    self.phase_world = true;
                }
                Item::WorldEnd(..) => world_ended = true,
                Item::Post(_) => {
                    posted = true;
                    self.phase_posted = true;
                }
                _ => {}
            }
            if !matches!(item, Item::Draw(_)) {
                self.end_run();
                self.forget_bound();
            }
            match item {
                Item::Target(target) => {
                    self.pass_target = target;
                    self.open_pass(None, None, None);
                }
                Item::Clear(color, depth, stencil) => self.open_pass(color, depth, stencil),
                Item::Viewport(viewport) => {
                    self.viewport = Some(viewport);
                    self.apply_viewport();
                }
                Item::Draw(draw) => {
                    self.small_copy = small.get(index).copied().flatten();
                    self.issue(&draw);
                    self.small_copy = None;
                }
                Item::Screen(screen) => {
                    self.begin_pass();
                    let Some(pass) = self.pass.as_mut() else { continue };
                    pass.set_pipeline(&screen.pipeline);
                    pass.set_bind_group(0, &screen.group, &[]);
                    pass.set_vertex_buffer(0, screen.buffer.slice(..));
                    pass.draw(0..screen.vertices, 0..1);
                }
                Item::TileCopy(copy) => self.run_tile_copy(&copy),
                Item::WorldStart(facts) => self.start_world(&facts),
                Item::TierStart(facts, parts) => self.start_tier_view(&facts, parts),
                Item::TierEnd(facts, parts) => self.end_tier_view(&facts, parts),
                Item::TierPost(facts, parts) => self.post_tier_view(&facts, parts),
                Item::MainView(facts) => self.timed(MAIN_VIEW_OPAQUE, 0, |player| player.draw_retained_main(&facts)),
                Item::WorldEnd(facts, before_blends) => self.end_world(&facts, before_blends),
                Item::BeforeBlends(facts) => self.before_blends(&facts),
                Item::SortedBlends(generation) => {
                    self.timed(MAIN_VIEW_SORTED, 0, |player| player.draw_retained_sorted(generation));
                }
                Item::ViewPlaces(group, run) => {
                    let places = self.views.take_run(group, run);
                    self.timed(self.view_group_name(group), places.len() as u64, |player| {
                        player.draw_view_run(group, &places)
                    });
                }
                Item::ViewSorted(group) => {
                    let places = self.views.take_sorted(group);
                    self.timed(self.view_group_name(group), places.len() as u64, |player| {
                        player.draw_view_run(group, &places)
                    });
                }
                Item::HeldHere(held, facts) => self.give_held_here(core::slice::from_ref(&*held), &facts),
                Item::WaterPlane(facts, drawn) => self.draw_water_plane(&facts, drawn),
                Item::Post(facts) => self.post_process(&facts),
                Item::FirstPersonDepth(projection) => self.merge_first_person_depth(&projection),
                Item::ShadowCastersDepth => self.copy_shadow_casters_depth(),
            }
        }
        if let Some((_, at)) = group.take() {
            self.part_end(at);
        }
        self.small_arrays = None;
        // The run goes to the GPU before the next upload of the bones.
        self.retained.free_spares(spares);
    }

    /// The saved poses of the places in `lists` that changed, in spare ranges of bones
    /// ([`crate::retained::RetainedSet::save_pose`]). Returns the ranges.
    fn save_poses(&mut self, lists: &[PlaceList]) -> Vec<(u32, u32)> {
        let mut spares = Vec::new();
        for &list in lists {
            for place in self.views.places_mut(list) {
                let now = self.instances.get(&place.id);
                spares.extend(self.retained.save_pose(place, now));
            }
        }
        spares
    }

    /// The extra instances of the places in `lists` that changed, or whose moving texture effects
    /// are others for the view's camera, in the instances and records of the frame
    /// ([`crate::retained::RetainedSet::copy_place`]). A view with no facts has no camera, so its
    /// effects stay the table's.
    fn copy_places(&mut self, lists: &[PlaceList]) {
        let room = self.renderer.retained_records;
        let renderer = &mut self.renderer;
        for &list in lists {
            let facts = self.views.group(list.group()).and_then(|group| group.facts);
            let camera =
                facts.map(|facts| crate::effect_turn::Camera::of_view(&facts.view, camera_place(facts.origin, &facts.view)));
            for place in self.views.places_mut(list) {
                let now = self.instances.get(&place.id);
                self.retained
                    .copy_place(place, now, camera.as_ref(), room, &mut self.frame_instances, |data| {
                        renderer.record(data)
                    });
            }
        }
    }

    /// Marks the game's draws among `items` that come before the world or after the post
    /// chain into the back buffer, and makes the small group of their textures
    /// (`small_arrays`): no draw of the table comes in those parts of the frame, and their
    /// textures are few, so their passes need not bind the whole arrays. Each marked draw
    /// gets a copy of its record with its slots in the small group, and copies of its
    /// instances that name it, in the records and instances of the frame before their one
    /// upload: the first instance of the copy, for each item. Nothing in tier C (no arrays:
    /// each draw has its own group).
    pub(crate) fn mark_small_draws(&mut self, items: &[Item]) -> Vec<Option<u32>> {
        self.small_arrays = None;
        if self.renderer.tier == crate::request::TextureTier::C {
            return Vec::new();
        }
        let (mut world, mut posted, mut target) = (self.phase_world, self.phase_posted, self.pass_target);
        let mut slots = Vec::new();
        let marks: Vec<bool> = items
            .iter()
            .map(|item| match item {
                Item::WorldStart(_) => {
                    world = true;
                    false
                }
                Item::Post(_) => {
                    posted = true;
                    false
                }
                Item::Target(next) => {
                    target = *next;
                    false
                }
                Item::Draw(draw) if (!world || posted) && target.is_none() => {
                    let count = (draw.data.counts[1] as usize).min(STAGES);
                    slots.extend((0..count).map(|stage| draw.data.stage(stage).slots[0]));
                    true
                }
                _ => false,
            })
            .collect();
        if !marks.iter().any(|&mark| mark) {
            return Vec::new();
        }
        let (group, remap) = self.renderer.small_array_group(&slots);
        let copies = items
            .iter()
            .zip(&marks)
            .map(|(item, &mark)| match item {
                Item::Draw(draw) if mark => self.small_copy_of(draw, &remap),
                _ => None,
            })
            .collect();
        self.small_arrays = Some((group, remap));
        copies
    }

    /// The copy of a draw for the small group (`mark_small_draws`): its first instance, or
    /// [`None`] when the records are full (the draw then binds the whole arrays).
    fn small_copy_of(&mut self, draw: &Draw, remap: &FxHashMap<u32, u32>) -> Option<u32> {
        let mut data = draw.data;
        for stage in data.stages_mut() {
            stage.slots[0] = remap.get(&stage.slots[0]).copied().unwrap_or(0);
        }
        let record = self.renderer.record(&data)?;
        let (start, n) = (draw.instances.0 as usize, draw.instances.1 as usize);
        let first = self.frame_instances.len() as u32;
        for index in start..start + n {
            let world = self.frame_instances[index].world;
            self.frame_instances.push(Instance {
                world,
                record: [record, 0, 0, 0],
            });
        }
        Some(first)
    }

    /// Does a step of the plan of the items ([`plan::Plan`]).
    pub(crate) fn plan_step(&mut self, step: plan::Step) {
        match step {
            plan::Step::StartWorld => {
                if self.parameters.is_none() {
                    self.ask_frame();
                }
                let mut facts = self.world_facts(true);
                facts.own_root = self.plan_now().main_other_root();
                self.note_early_world_draws("the main view's world start");
                self.world_start_view = Some((facts.view, facts.projection));
                self.items.push(Item::WorldStart(Box::new(facts)));
            }
            plan::Step::MainView => {
                let facts = self.world_facts(true);
                self.renderer.counts.world_after_main_view += 1;
                self.items.push(Item::MainView(Box::new(facts)));
            }
            plan::Step::ReleaseHeld => self.items.append(&mut self.held_draws),
            plan::Step::SortedBlends(generation) => {
                self.send_before_blends();
                self.items.push(Item::SortedBlends(generation));
            }
            plan::Step::EndWorld => {
                let facts = self.world_facts(false);
                self.world_end_facts = Some(facts);
                let before_blends = !self.shadow_casters_before && self.take_before_blends();
                self.items.push(Item::WorldEnd(Box::new(facts), before_blends));
            }
            plan::Step::MissingWaterPlane => self.missing_water_plane(),
            plan::Step::Post => self.post_item(),
            plan::Step::FirstPersonEnd => {
                if self.first_person_drawn && self.parameters.as_ref().is_some_and(|p| p.post) {
                    self.items.push(Item::FirstPersonDepth(self.stream.projection));
                }
            }
            plan::Step::ShadowCastersEnd => {
                if self.shadow_casters_drawn && self.parameters.as_ref().is_some_and(|p| p.post) {
                    self.items.push(Item::ShadowCastersDepth);
                }
            }
            plan::Step::NewPicture => self.picture_start(),
        }
    }

    /// The calls of [`Item::BeforeBlends`] go into the items now: the world began, the extension
    /// wants them, and the picture does not have them yet.
    fn take_before_blends(&mut self) -> bool {
        let wanted = self.parameters.as_ref().is_some_and(|p| p.before_blends);
        if self.before_blends_sent || !wanted || !self.plan.world_begun || !self.drawing() {
            return false;
        }
        self.before_blends_sent = true;
        true
    }

    /// Puts [`Item::BeforeBlends`] into the items before a draw that blends over the world, when
    /// the end of the world did not have its calls.
    pub(crate) fn send_before_blends(&mut self) {
        if !self.take_before_blends() {
            return;
        }
        let facts = self.world_end_facts.unwrap_or_else(|| self.world_facts(false));
        self.items.push(Item::BeforeBlends(Box::new(facts)));
    }

    /// Gives the extension its calls between the solid world and what blends over it. See
    /// [`Extension::make_before_blends`].
    pub(crate) fn before_blends(&mut self, facts: &WorldFacts) {
        let Some(mut extension) = self.extension.take() else { return };
        let names = ("picture: before the blends", "depth: before the blends");
        pass_report::on_request(&[BEFORE_BLENDS, names.0, names.1]);
        // The copy for the post chain has the solid world, with the shadow casters after it.
        let world_depth_kept = self.world_depth_kept;
        let read = self.reading_scene(facts, extension.as_mut(), Reads::DEPTH, world_depth_kept, names, true);
        let scene = read.scene(facts);
        self.close_pass();
        let mut made = false;
        if let Some(encoder) = self.encoder.as_mut() {
            let clock = ticks::Clock::now();
            let at = stamp(&self.renderer.stamps, encoder, StampKind::Part, BEFORE_BLENDS);
            encoder.push_debug_group("extension: before the blends");
            made = extension.make_before_blends(&scene, encoder);
            encoder.pop_debug_group();
            stamp_end(&self.renderer.stamps, encoder, at);
            self.renderer.counts.times[TIME_EXT_POST] += clock.elapsed();
        }
        let result = if made { Ok(()) } else { Err("the extension made nothing") };
        pass_report::note_result(BEFORE_BLENDS, result);
        self.open_pass(None, None, None);
        if made {
            let call = ExtensionPass {
                span: Some("before the blends: the draw (extension)"),
                group: "extension: before the blends",
                time: TIME_EXT_POST,
                clamp: true,
                table: false,
            };
            self.in_extension_pass(facts.target, call, |pass, replayer| {
                extension.draw_before_blends(&scene, pass, replayer)
            });
            self.forget_bound();
        }
        self.extension = Some(extension);
    }

    /// The post-processing item, one time in a picture, after the world began.
    pub(crate) fn post_item(&mut self) {
        let wanted = self.parameters.as_ref().is_some_and(|p| p.post);
        if !self.plan.take_post(self.drawing(), wanted) {
            return;
        }
        let mut facts = self.world_facts(false);
        if let Some((view, projection)) = self.world_matrices {
            facts.view = view;
            facts.projection = projection;
        }
        self.items.push(Item::Post(Box::new(facts)));
    }

    /// The facts of the world scene as the stream has them now. With `first`, the sun and
    /// the ambient light come from the frame's `RETAINED_SCENE` record; before the first such
    /// record (the menus before the first world, and the mode off without MWSE's override),
    /// from the shape record in progress (the first draw of the world), or from the
    /// last one for a world scene without a draw. Without `first`, they are those of the world's
    /// start.
    pub(crate) fn world_facts(&mut self, first: bool) -> WorldFacts {
        let shape = &self.stream.shape;
        if first {
            // The first light of the draw that is a sun or another directional light: type 3,
            // or type 4 for the light that the plugin names as the sun.
            let sun = shape
                .lights
                .chunks_exact(STATE_LIGHT_SIZE)
                .map(|light| &light[4..])
                .find(|l| matches!(word(l, 0), 3 | 4))
                .map(|l| {
                    let diffuse: [f32; 3] = floats(l, 4);
                    let light_ambient: [f32; 3] = floats(l, 9 * 4);
                    // The game does not give a direction of length 1.
                    let direction: [f32; 3] = floats(l, 16 * 4);
                    let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
                    (direction.map(|v| v / length), diffuse, light_ambient)
                });
            let mut ambient = color(known(shape.ambient, 0));
            let mut sun = sun;
            // With the table on, the engine draws no shape of the world, so the shape record
            // above can be the last one it sent, with the sun and the ambient of that moment.
            // The frame's `RETAINED_SCENE` record gives the ambient of this frame.
            if let Some((scene_ambient, _)) = self.retained_values {
                ambient = color(known(scene_ambient, 0));
            }
            // The sun: the weather's sky light as the engine gives it to the device, sent by
            // the plugin in the scene record (flag 64). Do not guess it from the light records.
            // With the record, a frame without the flag has no sun (the sky light off or too
            // dim): a draw's directional light can be a mod's. Without the record (an older
            // plugin) the sun stays that of the engine's last world draw.
            if self.retained_values.is_some() {
                if self.world_sun_logged < 4 {
                    self.world_sun_logged += 1;
                    println!(
                        "world sun: the scene record {} the sun",
                        if self.retained_sun.is_some() { "carries" } else { "lacks" }
                    );
                }
                sun = self.retained_sun.as_ref().map(|l| {
                    let l = &l[..];
                    let diffuse: [f32; 3] = floats(l, 4);
                    let light_ambient: [f32; 3] = floats(l, 9 * 4);
                    let direction: [f32; 3] = floats(l, 16 * 4);
                    let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
                    (direction.map(|v| v / length), diffuse, light_ambient)
                });
            }
            self.world_sun = sun;
            self.world_ambient = [ambient[0], ambient[1], ambient[2]];
        }
        let (fog_on, fog) = world_fog(self.retained_values, self.fog_off_color, self.stream.fog);
        WorldFacts {
            target_size: self.size_of_target(),
            frame: self.renderer.counts.frames as u64,
            samples: self.renderer.samples,
            tone_at_end: self.renderer.tone_at_end,
            target: TARGET_SCENE,
            target_format: self.renderer.scene_format,
            depth_format: self.renderer.depth_format,
            origin: self.stream.origin,
            frustum: self.stream.frustum,
            values: self.retained_values,
            view: self.stream.view,
            projection: self.stream.projection,
            interior: self.stream.interior,
            like_exterior: self.stream.like_exterior,
            // The fill mode: the scene record's flag, from the game's own wireframe property.
            wireframe: self.stream.wireframe,
            fog_on,
            fog_color: color(fog[0]),
            fog_start: f32::from_bits(fog[1]),
            fog_end: f32::from_bits(fog[2]),
            sun: self.world_sun,
            ambient: self.world_ambient,
            // The extension's calls are the main view's: the steps of the plan run in it only.
            view_key: ViewKey::MAIN,
            own_root: false,
        }
    }

    /// Asks the extension for its answers for the frame. See [`Extension::frame`].
    pub(crate) fn ask_frame(&mut self) {
        let Some(mut extension) = self.extension.take() else { return };
        let facts = self.world_facts(true);
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let scene = facts.view(&device, &queue, &commands);
        pass_report::main_view();
        let clock = ticks::Clock::now();
        let parameters = extension.frame(&scene);
        self.scene_clamp.global = self.renderer.tone_at_end;
        self.scene_clamp.on = !self.renderer.tone_at_end || !switches().no_global_clamp;
        let clusters = &mut self.renderer.clusters;
        clusters.on = clusters.forced.unwrap_or(parameters.clustered_lights);
        clusters.world = switches().world_lights || parameters.world_lights;
        self.renderer
            .set_debug_variant(crate::debug_lines::world_variant(parameters.debug_view));
        self.particle_answers_last = super::draws::ParticleAnswers::of(&parameters);
        // The line source `bounds`: the main view keeps its drawn slots for the post step.
        self.retained
            .keep_main_drawn(parameters.debug_lines.contains(debug_lines::LineSources::BOUNDS));
        self.parameters = Some(parameters);
        self.takes = self.water_plane_takes();
        let shadows = |p: &FrameParameters| (p.shadow_reach, p.shadow_sweep, p.actor_shadow_distance);
        (self.shadow_reach, self.shadow_sweep, self.actor_shadow_distance) =
            self.parameters.as_ref().map_or((0.0, [0.0; 3], 0.0), shadows);
        if let Some(max) = self.parameters.as_ref().and_then(|p| p.full_tier_max) {
            self.views.tier.set_max(max);
        }
        self.renderer.counts.times[TIME_EXT_FRAME] += clock.elapsed();
        self.extension = Some(extension);
    }

    /// Gives the extension its call at the start of the world. See [`Extension::before_world`].
    pub(crate) fn start_world(&mut self, facts: &WorldFacts) {
        let Some(mut extension) = self.extension.take() else { return };
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let scene = facts.view(&device, &queue, &commands);
        let call = ExtensionPass {
            span: Some("before the world (extension: terrain, distant statics, glows)"),
            group: "extension: before the world",
            time: TIME_EXT_BEFORE,
            clamp: true,
            table: true,
        };
        let ran = self.in_extension_pass(facts.target, call, |pass, replayer| {
            extension.before_world(&scene, pass, replayer)
        });
        let land_terms = extension.before_depth_terms(&scene);
        self.renderer.far_land = [0.0; 4];
        self.table_cast_ran |= ran.is_some();
        let clear_depth = ran.is_some_and(|(clear_depth, _)| clear_depth);
        let blend = self.parameters.as_ref().is_some_and(|p| p.blend);
        self.extension = Some(extension);
        if clear_depth && blend {
            self.keep_before();
        }
        if clear_depth {
            // The depth of the draws of the extension, for its post-processing and for the
            // draws that it makes with the held shapes.
            if self
                .parameters
                .as_ref()
                .is_some_and(|p| p.post || p.hold || p.water_plane.is_some() || depth::far_blends())
            {
                self.before_depth_kept = self.copy_depth(2, BEFORE_DEPTH).is_some();
                let kept = self.before_depth.as_ref().filter(|_| self.before_depth_kept);
                let bound = kept.is_some_and(|copy| self.renderer.far_land_bound.as_ref() == Some(&copy.texture));
                if let Some(terms) = land_terms.filter(|_| bound) {
                    self.renderer.far_land = depth::far_land(terms, &facts.projection);
                }
            } else {
                pass_report::note_skipped(BEFORE_DEPTH, "no post chain, no held shapes and no water plane read it");
            }
            // The draws of the game start with a depth target of their own.
            let clear = Some(depth::clear(1.0));
            self.open_pass(None, clear, None);
        } else {
            pass_report::note_skipped(BEFORE_DEPTH, "the extension drew nothing before the world");
        }
        if !facts.own_root {
            let part = self.part_begin(MAIN_VIEW_OPAQUE);
            self.timed(MAIN_VIEW_OPAQUE, 0, |player| player.draw_retained_main(facts));
            self.part_end(part);
        }
    }

    /// Gives the extension its call at the start of the world of a view of its own, with the
    /// parts of the full tier that the view has. See [`Extension::view_before_world`]. The pass
    /// is the one of the view's target; the depth is cleared after the call when the extension
    /// drew, as at the start of the main view's world.
    pub(crate) fn start_tier_view(&mut self, facts: &WorldFacts, parts: Additions) {
        let _view = pass_report::in_view(facts.view_key.kind);
        let Some(mut extension) = self.extension.take() else { return };
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let scene = facts.view(&device, &queue, &commands);
        // One name for each view: its kind and its slot, so that its GPU span and its CPU time
        // (`view_times`) say whose cost they are.
        let name = stamps::name(&format!(
            "extension: the full tier at the start of place {} (distant land, distant statics, glows)",
            facts.view_key.place.map_or(-1, i32::from)
        ));
        let call = ExtensionPass {
            span: Some(name),
            group: "extension: before the world of a view of its own",
            time: TIME_EXT_TIER,
            clamp: false,
            table: false,
        };
        let ran = self.in_extension_pass(facts.target, call, |pass, replayer| {
            extension.view_before_world(&scene, parts, pass, replayer)
        });
        let clear_depth = match ran {
            Some((clear_depth, elapsed)) => {
                self.renderer.counts.view_times.add(name, elapsed, 0);
                self.renderer.counts.tier_views += 1;
                clear_depth
            }
            None => {
                self.renderer.counts.tier_unserved += 1;
                false
            }
        };
        self.extension = Some(extension);
        if clear_depth {
            self.renderer.counts.tier_drew += 1;
            let clear = Some(depth::clear(1.0));
            self.open_pass(None, clear, None);
        }
    }

    /// Gives the extension its call at the end of the world of a view of its own that has the
    /// grass. See [`Extension::view_after_world`]. It draws into the pass of the view's target as
    /// it is then; the cost has a name of its own for each view, as at the start.
    pub(crate) fn end_tier_view(&mut self, facts: &WorldFacts, parts: Additions) {
        let _view = pass_report::in_view(facts.view_key.kind);
        let Some(mut extension) = self.extension.take() else { return };
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let scene = facts.view(&device, &queue, &commands);
        let name = stamps::name(&format!(
            "extension: the full tier at the end of place {} (grass)",
            facts.view_key.place.map_or(-1, i32::from)
        ));
        let call = ExtensionPass {
            span: Some(name),
            group: "extension: after the world of a view of its own",
            time: TIME_EXT_TIER,
            clamp: false,
            table: false,
        };
        let ran = self.in_extension_pass(facts.target, call, |pass, replayer| {
            extension.view_after_world(&scene, parts, pass, replayer)
        });
        if let Some(((), elapsed)) = ran {
            self.renderer.counts.view_times.add(name, elapsed, 0);
            self.renderer.counts.tier_ends += 1;
        } else {
            self.renderer.counts.tier_unserved += 1;
        }
        self.extension = Some(extension);
    }

    /// Gives the extension its call at the end of the scene of a picture that has the post chain.
    /// See [`Extension::view_post`]. The copies that the chain reads are made of the picture's own
    /// texture and depth, outside of the pass; the chain writes its result into the picture. The
    /// pass of the picture is open again after the call, for a later scene into the same texture.
    pub(crate) fn post_tier_view(&mut self, facts: &WorldFacts, parts: Additions) {
        let _view = pass_report::in_view(facts.view_key.kind);
        let Some(mut extension) = self.extension.take() else { return };
        let reads = extension.reads(ReadingCall::Post);
        let Some((picture, depth, target)) = self.copy_target_for_post(reads) else {
            self.renderer.counts.tier_posts_uncopied += 1;
            pass_report::note_skipped(POST_CHAIN, "no copy of the view's target");
            self.extension = Some(extension);
            return;
        };
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let mut scene = facts.view(&device, &queue, &commands);
        scene.picture = picture.as_ref();
        scene.depth = depth.as_ref();
        let name = stamps::name(&format!(
            "extension: the post chain of place {}",
            facts.view_key.place.map_or(-1, i32::from)
        ));
        if let Some(encoder) = self.encoder.as_mut() {
            let clock = ticks::Clock::now();
            let at = stamp(&self.renderer.stamps, encoder, StampKind::Part, name);
            encoder.push_debug_group("extension: post-processing of a picture");
            extension.view_post(&scene, parts, encoder, &target);
            encoder.pop_debug_group();
            stamp_end(&self.renderer.stamps, encoder, at);
            let elapsed = clock.elapsed();
            self.renderer.counts.times[TIME_EXT_TIER] += elapsed;
            self.renderer.counts.view_times.add(name, elapsed, 0);
            self.renderer.counts.tier_posts += 1;
        } else {
            self.renderer.counts.tier_unserved += 1;
        }
        self.extension = Some(extension);
        self.open_pass(None, None, None);
    }

    /// Copies the colour and the depth of the rendered texture that the open scene draws into,
    /// outside of the pass, for what the post chain of a picture reads (`reads`). A rendered
    /// texture has the 8-bit format of the game's textures: it holds no value above 1 (W766).
    /// Returns the views of the copies and the picture's own view with one sample, or `None`
    /// when the scene has no texture or no encoder. The pass stays closed.
    fn copy_target_for_post(
        &mut self,
        reads: Reads,
    ) -> Option<(Option<wgpu::TextureView>, Option<wgpu::TextureView>, Rc<wgpu::TextureView>)> {
        let target = self.renderer.targets.get(&self.pass_target?)?;
        let (texture, depth_texture, view, size) = (
            target.texture.clone(),
            target.depth_texture.clone(),
            target.view.clone(),
            target.size,
        );
        self.close_pass();
        let at = match self.post_copies.iter().position(|copy| copy.size == size) {
            Some(at) => at,
            None => {
                let device = &self.renderer.device;
                let picture = target_texture(
                    device,
                    size.0,
                    size.1,
                    texture.format(),
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                );
                let depth_usage = wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST;
                let depth = target_texture(device, size.0, size.1, depth_texture.format(), depth_usage);
                if self.post_copies.len() >= POST_COPIES_KEPT.max(self.views.tier.max()) {
                    self.post_copies.remove(0);
                }
                self.post_copies.push(PostCopy { size, picture, depth });
                self.post_copies.len() - 1
            }
        };
        let copy = &self.post_copies[at];
        let encoder = self.encoder.as_mut()?;
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let picture = reads.picture.then(|| {
            let at = stamp(
                &self.renderer.stamps,
                encoder,
                StampKind::Outside,
                "picture: the post chain of a picture",
            );
            encoder.copy_texture_to_texture(texture.as_image_copy(), copy.picture.as_image_copy(), extent);
            stamp_end(&self.renderer.stamps, encoder, at);
            self.renderer.counts.picture_copies += 1;
            copy.picture.counted_view(&Default::default())
        });
        let depth = reads.depth.then(|| {
            let at = stamp(
                &self.renderer.stamps,
                encoder,
                StampKind::Outside,
                "depth: the post chain of a picture",
            );
            encoder.copy_texture_to_texture(depth_texture.as_image_copy(), copy.depth.as_image_copy(), extent);
            stamp_end(&self.renderer.stamps, encoder, at);
            self.renderer.counts.depth_copies += 1;
            copy.depth.counted_view(&wgpu::TextureViewDescriptor {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            })
        });
        Some((picture, depth, view))
    }

    /// Does `draw`, the item of one view group, and adds its CPU time to the group's
    /// (`view_times`). `places`: the places that the item draws.
    fn timed(&mut self, name: &'static str, places: u64, draw: impl FnOnce(&mut Self)) {
        let clock = ticks::Clock::now();
        draw(self);
        self.renderer.counts.view_times.add(name, clock.elapsed(), places);
    }

    /// The name of a view of its own of the frame, for its GPU span and its CPU time: its order
    /// among the frame's views of their own, the size of its target, its kind and its camera.
    /// Two views with the same order, size, kind and camera in different frames share a name. The name is made
    /// once for each view, when its facts are known.
    pub(crate) fn view_group_name(&self, group: usize) -> &'static str {
        let Some(g) = self.views.group(group) else {
            return stamps::name(&format!("table: view of its own {}", group + 1));
        };
        if let Some(name) = g.name.get() {
            return name;
        }
        let camera = if g.world_camera {
            "the world camera"
        } else {
            "another camera"
        };
        let kind = g.kind.name();
        let Some(facts) = g.facts else {
            return stamps::name(&format!("table: view of its own {} ({kind}, {camera})", group + 1));
        };
        let name = stamps::name(&format!(
            "table: view of its own {} ({}x{}, {kind}, {camera})",
            group + 1,
            facts.target_size.0,
            facts.target_size.1
        ));
        g.name.set(Some(name));
        name
    }

    /// Puts what a late sorted run wrote into the copy of the world depth: the depth after
    /// the run where it differs from the depth before it, the nearer of the two
    /// ([`late_depth`]). The held draws at the end of the world scene drew before the run, so
    /// their depth is in both copies and does not enter. A held draw at its place in the
    /// sorted queue is in the run: the depth that it writes enters (a water surface that asks
    /// for the write, or any surface with a dry space in the frame).
    pub(crate) fn merge_late_depth(&mut self) {
        pass_report::on_request(&[LATE_AFTER, late_depth::NAME]);
        if self.copy_depth(4, LATE_AFTER).is_none() {
            pass_report::note_skipped(late_depth::NAME, "no copy of the depth after the run");
            self.open_pass(None, None, None);
            return;
        }
        let device = self.renderer.device.clone();
        let format = self.renderer.depth_format;
        let late = self
            .late_depth
            .get_or_insert_with(|| late_depth::LateDepth::new(&device, format));
        if let (Some(before), Some(after), Some(world), Some(encoder)) = (
            self.late_before.as_ref(),
            self.late_after.as_ref(),
            self.world_depth.as_ref(),
            self.encoder.as_mut(),
        ) {
            let at = stamp(&self.renderer.stamps, encoder, StampKind::Outside, late_depth::NAME);
            late.merge(&device, encoder, &before.depth, &after.depth, &world.whole);
            stamp_end(&self.renderer.stamps, encoder, at);
        }
        self.open_pass(None, None, None);
    }

    /// Gives the extension its call at the end of the world scene. See [`Extension::after_world`].
    /// `before_blends`: the calls of [`Player::before_blends`] come here, before the held draws.
    pub(crate) fn end_world(&mut self, facts: &WorldFacts, before_blends: bool) {
        let Some(mut extension) = self.extension.take() else { return };
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let mut scene = facts.view(&device, &queue, &commands);
        let call = ExtensionPass {
            span: Some("after the world (extension: grass)"),
            group: "extension: after the world",
            time: TIME_EXT_AFTER,
            clamp: true,
            table: false,
        };
        self.in_extension_pass(facts.target, call, |pass, replayer| {
            extension.after_world(&scene, pass, replayer)
        });
        // The depth of the world, for the post-processing: the game clears its depth before
        // its later scenes.
        let mut world_depth_now = false;
        if self.parameters.as_ref().is_some_and(|p| p.post) {
            world_depth_now = self.copy_depth(1, "depth: the world, for the post chain").is_some();
            self.world_depth_kept = world_depth_now;
            self.world_depth_projection = Some(facts.projection);
            self.open_pass(None, None, None);
        } else {
            pass_report::note_skipped("depth: the world, for the post chain", "no post chain");
        }
        const NOT_KEPT: Skip = "no picture kept before the world";
        // The blend: a pass on the picture only, so that a shader can read the depth. A copy
        // of the picture when the extension reads it. A multisampled depth goes to the shader
        // resolved: the copy of the world depth when it was made now, else a resolve now.
        let picture = if self.before_kept && extension.reads(ReadingCall::Blend).picture {
            self.copy_picture("picture: the blend")
        } else {
            let reason = if self.before_kept {
                "the blend does not read the picture"
            } else {
                NOT_KEPT
            };
            pass_report::note_skipped("picture: the blend", reason);
            None
        };
        let resolved = if self.before_kept && self.renderer.samples > 1 {
            if world_depth_now {
                pass_report::note_skipped("depth: the blend", "the copy of the world depth is the depth now");
                self.world_depth_view()
            } else {
                self.copy_depth(0, "depth: the blend")
            }
        } else {
            let reason = if self.before_kept { "one sample" } else { NOT_KEPT };
            pass_report::note_skipped("depth: the blend", reason);
            None
        };
        if self.before_kept
            && self.before.is_some()
            && self.color.is_some()
            && self.depth.is_some()
            && self.encoder.is_some()
        {
            // The blend pass blends with wgpu's alpha blend (blend.rs of render-link): the clamp
            // of the scene before it, in the pass that is open.
            self.clamp_before_blend_pass(Some(wgpu::BlendState::ALPHA_BLENDING));
            self.close_pass();
        }
        if let (true, Some(before), Some(color), Some(depth), Some(encoder)) = (
            self.before_kept,
            self.before.as_ref(),
            self.color.clone(),
            self.depth.clone(),
            self.encoder.as_mut(),
        ) {
            let at = stamp(&self.renderer.stamps, encoder, StampKind::Part, "the blend pass (extension)");
            scene.picture = picture.as_ref();
            let before = before.1.clone();
            let depth = resolved.unwrap_or_else(|| {
                self.blend_depth
                    .get_aspect(depth.texture(), wgpu::TextureAspect::DepthOnly)
                    .clone()
            });
            crate::gpu::note_other_pass("the blend pass (extension)");
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("blend"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color,
                        depth_slice: None,
                        resolve_target: self.back_view.as_deref(),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            let clock = ticks::Clock::now();
            extension.blend(&scene, &mut pass, &before, &depth);
            drop(pass);
            stamp_end(&self.renderer.stamps, encoder, at);
            self.renderer.counts.times[TIME_EXT_AFTER] += clock.elapsed();
            self.open_pass(None, None, None);
        } else {
            let reason = if self.before_kept {
                "no target or no frame in progress"
            } else {
                NOT_KEPT
            };
            pass_report::note_skipped("the blend pass (extension)", reason);
        }
        self.extension = Some(extension);
        if before_blends {
            self.before_blends(facts);
        }
        // The blend pass has no depth target: the copy of the world depth is the depth now.
        self.give_held(facts, world_depth_now);
    }

    /// Runs the extension's stages at the end of the world scene, with the shapes that it took
    /// in the frame: one pass, and one copy of what the stages read. See [`Extension::world_end`].
    /// `world_depth_now`: the copy of the world depth is the depth as it is now.
    pub(crate) fn give_held(&mut self, facts: &WorldFacts, world_depth_now: bool) {
        let names = ("picture: held draws", "depth: held draws");
        let Some(mut extension) = self.extension.take() else { return };
        let stages = extension.world_end(&self.taken);
        if stages.is_empty() {
            self.extension = Some(extension);
            pass_report::note_skipped(names.0, "no shape held and no call wanted");
            pass_report::note_skipped(names.1, "no shape held and no call wanted");
            return;
        }
        let reads = stages.iter().fold(Reads::NONE, |reads, stage| reads.and(stage.reads));
        let read = self.reading_scene(facts, extension.as_mut(), reads, world_depth_now, names, true);
        let scene = read.scene(facts);
        let call = ExtensionPass {
            span: Some("held draws (extension: caustics, water volumes, far water)"),
            group: "extension: held draws",
            time: TIME_EXT_CLASS,
            clamp: true,
            table: false,
        };
        // The shapes go to the call out of the player, which the pass and the replayer borrow.
        let taken = std::mem::take(&mut self.taken);
        self.in_extension_pass(facts.target, call, |pass, replayer| {
            for stage in &stages {
                pass.push_debug_group(stage.name);
                extension.draw_world_end(stage, &scene, pass, &taken, replayer);
                pass.pop_debug_group();
            }
        });
        self.taken = taken;
        self.extension = Some(extension);
    }

    /// Gives the extension held shapes in their place, from one copy of the picture. See
    /// [`Extension::draw_held_in_order`].
    pub(crate) fn give_held_here(&mut self, held: &[HeldDraw], facts: &WorldFacts) {
        let Some(mut extension) = self.extension.take() else { return };
        // Inside the sorted blends this is no item of its own: the run of draws before it ends here.
        self.end_run();
        let names = ("picture: a held draw in place", "depth: a held draw in place");
        pass_report::on_request(&[names.0, names.1]);
        let reads = extension.reads(ReadingCall::HeldInOrder(held));
        let read = self.reading_scene(facts, extension.as_mut(), reads, false, names, true);
        let scene = read.scene(facts);
        let call = ExtensionPass {
            span: None,
            group: "extension: a held draw in its place",
            time: TIME_EXT_CLASS,
            clamp: true,
            table: false,
        };
        self.in_extension_pass(facts.target, call, |pass, replayer| {
            extension.draw_held_in_order(&scene, pass, held, replayer)
        });
        self.forget_bound();
        self.extension = Some(extension);
    }

    /// Runs `call`, a call of the extension, in the pass of the frame (one begins when none is
    /// open), with a replayer of the frame's world draws into `target`. The call has the debug
    /// group and the CPU time slot of `pass`, and its GPU span when `pass.span` names one. [`None`]
    /// when no pass could begin; else the call's answer and its CPU time.
    pub(crate) fn in_extension_pass<R>(
        &mut self,
        target: u32,
        pass: ExtensionPass,
        call: impl FnOnce(&mut wgpu::RenderPass<'static>, &mut Replayer) -> R,
    ) -> Option<(R, u64)> {
        let part = pass.span.map(|name| self.part_begin(name));
        self.begin_pass();
        let clamp_parts = if pass.clamp { self.clamp_parts() } else { None };
        let ran = self.pass.as_mut().map(|render_pass| {
            let world = std::mem::take(&mut self.world_draws);
            let mut replayer = Replayer {
                renderer: &mut self.renderer,
                target,
                kept: &world,
                instances: &self.frame_instances,
                clamp: clamp_parts.map(|parts| crate::scene_clamp::ClampSplit::new(&mut self.scene_clamp, parts)),
                table: pass.table.then_some(&mut self.retained),
            };
            let clock = ticks::Clock::now();
            render_pass.push_debug_group(pass.group);
            let answer = call(render_pass, &mut replayer);
            render_pass.pop_debug_group();
            let elapsed = clock.elapsed();
            self.renderer.counts.times[pass.time] += elapsed;
            self.world_draws = world;
            (answer, elapsed)
        });
        if let Some(part) = part {
            self.part_end(part);
        }
        ran
    }

    /// The scene of a call of the extension that reads the frame ([`Extension::reads`]): the
    /// copies of the picture and of the depth ([`Player::copy_for`]), the depth before the world
    /// when it was kept, and with `lights` the extension's lights of the frame.
    pub(crate) fn reading_scene(
        &mut self,
        facts: &WorldFacts,
        extension: &mut dyn Extension,
        reads: Reads,
        world_depth_now: bool,
        names: (&'static str, &'static str),
        lights: bool,
    ) -> SceneReads {
        let (picture, depth) = self.copy_for(reads, world_depth_now, names);
        let before_depth = self
            .before_depth
            .as_ref()
            .filter(|_| self.before_depth_kept)
            .map(|copy| copy.depth.clone());
        let lights = lights
            .then(|| {
                self.build_extension_lights(facts, extension);
                self.renderer.extension_lights.handles()
            })
            .flatten();
        SceneReads {
            device: self.renderer.device.clone(),
            queue: self.renderer.queue.clone(),
            commands: self.renderer.commands.clone(),
            picture,
            depth,
            before_depth,
            lights,
        }
    }

    /// The lights for the extension, binned for the view that it draws with, once in a frame:
    /// a held draw in place can come before the held draws, or be the only one.
    ///
    /// The point lights are those of the set of the world's lights whose sphere meets the view
    /// (W788), with the values of the table's shade of this frame. A frame with no shade of the
    /// table yet (a table that drew nothing) gets one shade by `extension` here.
    fn build_extension_lights(&mut self, facts: &WorldFacts, extension: &mut dyn Extension) {
        if self.renderer.extension_lights.built {
            return;
        }
        let world = self.retained.has_world_lights().then(|| {
            let made;
            let shaded = match crate::retained::shaded_lights(&self.table_shaded, &self.lights_drawn) {
                Some(lights) => lights,
                None => {
                    made = self.shade_table_by(extension, &facts.view).0;
                    &made
                }
            };
            crate::lights::WorldPointLights {
                lights: self.retained.world_point_lights(shaded, facts.origin),
                origin: facts.origin,
            }
        });
        let renderer = &mut self.renderer;
        renderer.extension_lights.build(
            &renderer.device,
            &renderer.queue,
            &self.frame_lights,
            world,
            facts.view,
            facts.projection,
            facts.depth_range(),
            self.frame_size,
            &mut renderer.counts,
        );
    }

    /// Keeps the picture of the frame as it is now, for [`Extension::blend`]. The copy of the
    /// float scene can hold values above 1: the blend's output goes through the store of the tone
    /// mode (blend.rs of render-link), which clamps in "mge" and keeps the values in a global mode,
    /// so no clamp of the scene comes before the copy (W766).
    pub(crate) fn keep_before(&mut self) {
        let Some(source) = self.back_buffer.clone().filter(|_| self.encoder.is_some()) else {
            return;
        };
        if !source.usage().contains(wgpu::TextureUsages::COPY_SRC)
            || !self
                .depth
                .as_ref()
                .is_some_and(|depth| depth.texture().usage().contains(wgpu::TextureUsages::TEXTURE_BINDING))
        {
            return;
        }
        let size = source.size();
        if self.before.as_ref().is_none_or(|(before, _)| before.size() != size) {
            let before = target_texture(
                &self.renderer.device,
                size.width,
                size.height,
                source.format(),
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            );
            let view = before.counted_view(&Default::default());
            self.before = Some((before, view));
        }
        // A copy is not a part of a pass.
        self.close_pass();
        let Some(encoder) = self.encoder.as_mut() else { return };
        let at = stamp(
            &self.renderer.stamps,
            encoder,
            StampKind::Outside,
            "picture kept for the blend",
        );
        encoder.copy_texture_to_texture(source.as_image_copy(), self.before.as_ref().unwrap().0.as_image_copy(), size);
        stamp_end(&self.renderer.stamps, encoder, at);
        self.renderer.counts.picture_copies += 1;
        self.before_kept = true;
    }

    /// Copies what a call of the extension reads ([`Extension::reads`]): the picture of the
    /// frame and the depth of the game, outside of the pass. With `world_depth_now`, the copy
    /// of the world depth is given for the depth: it is the depth as it is now, or the post
    /// chain takes the copy kept at the end of the world. The pass is open again after a copy.
    /// `names`: the names of the picture copy and of the depth copy for the GPU time and for the
    /// pass report.
    pub(crate) fn copy_for(
        &mut self,
        reads: Reads,
        world_depth_now: bool,
        names: (&'static str, &'static str),
    ) -> (Option<wgpu::TextureView>, Option<wgpu::TextureView>) {
        let picture = if reads.picture {
            self.copy_picture(names.0)
        } else {
            pass_report::note_skipped(names.0, "the call does not read the picture");
            None
        };
        let depth = match (reads.depth, world_depth_now) {
            (false, _) => {
                pass_report::note_skipped(names.1, "the call does not read the depth");
                None
            }
            (true, true) => {
                pass_report::note_skipped(names.1, "the copy of the world depth is given");
                self.world_depth_view()
            }
            (true, false) => self.copy_depth(0, names.1),
        };
        if !self.pass_wanted() {
            self.open_pass(None, None, None);
        }
        (picture, depth)
    }

    /// The copy of the depth at the end of the world scene, when it was kept in this frame.
    pub(crate) fn world_depth_view(&self) -> Option<wgpu::TextureView> {
        self.world_depth
            .as_ref()
            .filter(|_| self.world_depth_kept)
            .map(|copy| copy.depth.clone())
    }

    /// Copies the picture of the frame, outside of the pass, by the tone mode
    /// ([`picture::StoredCopy::copy`]): in "mge" through its store, so that a value above 1 of the
    /// float scene reads as 1; in a global mode with the values kept. The pass stays closed. `name`: the copy's name for the GPU time and for the pass report, which notes the
    /// copy or why it was not made.
    pub(crate) fn copy_picture(&mut self, name: &'static str) -> Option<wgpu::TextureView> {
        let copy = self.copy_picture_or_skip(name);
        pass_report::note_result(name, copy)
    }

    fn copy_picture_or_skip(&mut self, name: &'static str) -> Result<wgpu::TextureView, Skip> {
        let source = self.back_buffer.clone().ok_or("no back buffer")?;
        if self.encoder.is_none() {
            return Err("no encoder (no frame in progress)");
        }
        if !source.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING) {
            return Err("the back buffer cannot be read as a texture");
        }
        let size = source.size();
        if self
            .picture_copy
            .as_ref()
            .is_none_or(|(copy, _)| copy.size() != size || copy.format() != source.format())
        {
            let copy = target_texture(
                &self.renderer.device,
                size.width,
                size.height,
                source.format(),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST,
            );
            let view = copy.counted_view(&Default::default());
            self.picture_copy = Some((copy, view));
        }
        self.close_pass();
        let encoder = self.encoder.as_mut().ok_or("no encoder (no frame in progress)")?;
        let at = stamp(&self.renderer.stamps, encoder, StampKind::Outside, name);
        let (copy, view) = self.picture_copy.as_ref().unwrap();
        self.stored_copy
            .copy(&self.renderer.device, encoder, &source, copy, view, self.renderer.tone_at_end);
        stamp_end(&self.renderer.stamps, encoder, at);
        self.renderer.counts.picture_copies += 1;
        Ok(view.clone())
    }

    /// Copies the depth as it is now, outside of the pass: into the copy of the moment (0),
    /// the copy of the world (1, for [`Extension::post`]), the copy of the draws of
    /// [`Extension::before_world`] (2), or the depth before (3) and after (4) a late sorted
    /// run ([`late_depth`]). The caller opens the pass again. `name`: the copy's name for the
    /// GPU time and for the pass report, which notes the copy or why it was not made.
    pub(crate) fn copy_depth(&mut self, which: u32, name: &'static str) -> Option<wgpu::TextureView> {
        let copy = self.copy_depth_or_skip(which, name);
        pass_report::note_result(name, copy)
    }

    fn copy_depth_or_skip(&mut self, which: u32, name: &'static str) -> Result<wgpu::TextureView, Skip> {
        let source = self
            .depth
            .as_ref()
            .map(|depth| depth.texture().clone())
            .ok_or("no depth target")?;
        // A multisampled depth cannot be copied: the resolve pass writes the nearest sample
        // of each pixel (`multisample.rs`).
        let resolve = source.sample_count() > 1;
        if !resolve && !source.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return Err("the depth target cannot be copied");
        }
        self.close_pass();
        let encoder = self.encoder.as_mut().ok_or("no encoder (no frame in progress)")?;
        let size = source.size();
        let copy = match which {
            1 => &mut self.world_depth,
            2 => &mut self.before_depth,
            3 => &mut self.late_before,
            4 => &mut self.late_after,
            _ => &mut self.depth_copy,
        };
        if copy.as_ref().is_none_or(|copy| copy.texture.size() != size) {
            // A target too: the resolve writes it, and the depth of the first person goes into
            // the copy of the world (`merge_first_person_depth`).
            // `keep_still_depth` copies the copy of the world.
            let usage = wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST;
            *copy = Some(DepthTarget::new(target_texture(
                &self.renderer.device,
                size.width,
                size.height,
                source.format(),
                usage,
            )));
        }
        const NO_RESOLVE: Skip = "a multisampled depth and no resolve pass";
        if resolve && self.renderer.multisample.is_none() {
            return Err(NO_RESOLVE);
        }
        let at = stamp(&self.renderer.stamps, encoder, StampKind::Outside, name);
        let copy = copy.as_ref().unwrap();
        if resolve {
            let multisample = self.renderer.multisample.as_mut().ok_or(NO_RESOLVE)?;
            // The depth of the frame is the multisampled depth target, with its views.
            let samples = match self.ms_depth.as_ref().filter(|ms| ms.texture == source) {
                Some(ms) => ms.depth.clone(),
                None => source.counted_view(&wgpu::TextureViewDescriptor {
                    aspect: wgpu::TextureAspect::DepthOnly,
                    ..Default::default()
                }),
            };
            multisample.resolve_depth(&self.renderer.device, encoder, &samples, &copy.whole);
        } else {
            encoder.copy_texture_to_texture(source.as_image_copy(), copy.texture.as_image_copy(), size);
        }
        stamp_end(&self.renderer.stamps, encoder, at);
        self.renderer.counts.depth_copies += 1;
        Ok(copy.depth.clone())
    }

    /// Copies the copy of the world depth before the first change of it after the world's end, when the
    /// extension asked for it ([`SceneView::still_depth`]).
    fn keep_still_depth(&mut self) {
        const COPY: &str = "depth: the world before the actors and the first person";
        let wanted = self.parameters.as_ref().is_some_and(|p| p.moving);
        if !wanted || self.still_depth_kept || !self.world_depth_kept {
            return;
        }
        self.close_pass();
        let (Some(world), Some(encoder)) = (self.world_depth.as_ref(), self.encoder.as_mut()) else {
            return;
        };
        let size = world.texture.size();
        if self.still_depth.as_ref().is_none_or(|still| still.texture.size() != size) {
            self.still_depth = Some(DepthTarget::new(target_texture(
                &self.renderer.device,
                size.width,
                size.height,
                world.texture.format(),
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            )));
        }
        let still = self.still_depth.as_ref().expect("the lines above make it");
        let at = stamp(&self.renderer.stamps, encoder, StampKind::Outside, COPY);
        encoder.copy_texture_to_texture(world.texture.as_image_copy(), still.texture.as_image_copy(), size);
        stamp_end(&self.renderer.stamps, encoder, at);
        self.renderer.counts.depth_copies += 1;
        self.still_depth_kept = true;
    }

    /// Puts the depth of the first-person scene into the copy of the world depth that the
    /// post-processing reads, as the nearer of the two in each pixel: the game draws the
    /// arms after a clear of the depth, so the copy of the world has the depth behind them.
    /// The Direct3D 9 path of MGE XE merges the depth of its later scenes the same way
    /// (`renderStage2`, the nearest of the two). `projection` is that of the first person.
    pub(crate) fn merge_first_person_depth(&mut self, projection: &[f32; 16]) {
        const COPY: &str = "depth: first person";
        pass_report::on_request(&[COPY, depth_merge::NAME]);
        let Some(world_projection) = self.world_depth_projection.filter(|_| self.world_depth_kept) else {
            pass_report::note_skipped(COPY, "no copy of the world depth kept");
            pass_report::note_skipped(depth_merge::NAME, "no copy of the world depth kept");
            return;
        };
        self.keep_still_depth();
        let Some(arms) = self.copy_depth(0, COPY) else {
            pass_report::note_skipped(depth_merge::NAME, "no copy of the depth of the first person");
            self.open_pass(None, None, None);
            return;
        };
        if let (Some(target), Some(encoder)) = (self.world_depth.as_ref(), self.encoder.as_mut()) {
            let merge = self
                .renderer
                .depth_merge
                .get_or_insert_with(|| depth_merge::DepthMerge::new(&self.renderer.device, self.renderer.depth_format));
            let at = stamp(&self.renderer.stamps, encoder, StampKind::Outside, depth_merge::NAME);
            merge.merge(
                &self.renderer.device,
                encoder,
                &arms,
                &target.whole,
                projection,
                &world_projection,
            );
            stamp_end(&self.renderer.stamps, encoder, at);
            self.renderer.counts.depth_copies += 1;
        }
        self.open_pass(None, None, None);
    }

    /// The depth after the shadow casters' scene into the copy of the world depth that the
    /// post-processing reads. The engine draws the actors it shadows in that scene, after the
    /// world's end, into the depth of the world, and no clear of the depth came between
    /// ([`plan::Step::ShadowCastersEnd`]). The scene has the world's camera and projection, so
    /// the copy replaces the world's, and the projection of the copy stays.
    pub(crate) fn copy_shadow_casters_depth(&mut self) {
        const COPY: &str = "depth: the shadow casters, for the post chain";
        pass_report::on_request(&[COPY]);
        if !self.world_depth_kept {
            pass_report::note_skipped(COPY, "no copy of the world depth kept");
            return;
        }
        self.keep_still_depth();
        self.copy_depth(1, COPY);
        self.open_pass(None, None, None);
    }

    /// Gives the extension its post-processing call. See [`Extension::post`].
    pub(crate) fn post_process(&mut self, facts: &WorldFacts) {
        let Some(mut extension) = self.extension.take() else { return };
        // The depth of the end of the world scene, when it was kept; else a copy of that of now.
        // The line pass of the debug views tests its lines against that depth too.
        let line_sources = self
            .parameters
            .as_ref()
            .map_or(debug_lines::LineSources::NONE, |p| p.debug_lines);
        let mut reads = extension.reads(ReadingCall::Post);
        reads.depth |= !line_sources.is_empty();
        let world_depth_kept = self.world_depth_view().is_some();
        let names = ("picture: the post chain", "depth: the post chain");
        let read = self.reading_scene(facts, extension.as_mut(), reads, world_depth_kept, names, true);
        let mut scene = read.scene(facts);
        let (device, queue) = (read.device.clone(), read.queue.clone());
        // The extension writes the picture with one sample: the back buffer, which the pass
        // resolved into, with more than one sample; `color` is it with one.
        let picture_target = self.back_view.clone().or_else(|| self.color.clone());
        let (mut normals, mut moving) = (None, None);
        if picture_target.is_some() && self.encoder.is_some() {
            self.close_pass();
            normals = self.draw_normals(facts.target_size);
            moving = self.draw_moving(facts.target_size);
        }
        scene.normals = normals.as_ref();
        scene.moving = moving.as_ref();
        let still_depth = self
            .still_depth
            .as_ref()
            .filter(|_| self.still_depth_kept)
            .map(|copy| copy.depth.clone());
        scene.still_depth = still_depth.as_ref();
        if let (Some(color), Some(encoder)) = (picture_target, self.encoder.as_mut()) {
            let clock = ticks::Clock::now();
            let at = stamp(&self.renderer.stamps, encoder, StampKind::Part, POST_CHAIN);
            encoder.push_debug_group("extension: post-processing");
            extension.post(&scene, encoder, &color);
            encoder.pop_debug_group();
            stamp_end(&self.renderer.stamps, encoder, at);
            self.renderer.counts.times[TIME_EXT_POST] += clock.elapsed();
            // The line pass of the debug views: after the post chain, so that a picture file
            // shows the lines and the chain does not change them.
            if !line_sources.is_empty() {
                pass_report::on_request(&[line_pass::NAME]);
                let list = &mut self.renderer.line_list;
                list.clear();
                self.renderer.light_lines = if line_sources.contains(debug_lines::LineSources::LIGHTS) {
                    // Before `draw_retained_main` takes them (a frame with no instance), or after.
                    let shaded = crate::retained::shaded_lights(&self.table_shaded, &self.lights_drawn);
                    self.retained.world_light_lines(&self.renderer.lights_known, shaded, list)
                } else {
                    [0; 2]
                };
                self.renderer.bound_lines = if line_sources.contains(debug_lines::LineSources::BOUNDS) {
                    self.retained.bound_lines(scene.eye, list)
                } else {
                    [0; 2]
                };
                extension.debug_lines(&scene, line_sources, list);
                let depths = line_pass::LineDepths {
                    frame: scene.depth.map(|view| (view, depth::terms(&scene.projection))),
                    before: scene.before_depth.zip(extension.before_depth_terms(&scene)),
                };
                let at = stamp(&self.renderer.stamps, encoder, StampKind::Part, line_pass::NAME);
                encoder.push_debug_group(line_pass::NAME);
                let drawn = self
                    .renderer
                    .line_pass
                    .get_or_insert_with(|| line_pass::LinePass::new(&device))
                    .draw(
                        &device,
                        &queue,
                        encoder,
                        &color,
                        list,
                        scene.eye,
                        &scene.view,
                        &scene.projection,
                        &depths,
                    );
                encoder.pop_debug_group();
                stamp_end(&self.renderer.stamps, encoder, at);
                pass_report::note_result(line_pass::NAME, if drawn > 0 { Ok(()) } else { Err("no segment") });
            } else {
                self.renderer.line_list.clear();
            }
            // The pictures that the extension wants: one without the interface of the game
            // is the picture as it is now.
            for request in extension.pictures() {
                match self
                    .back_buffer
                    .as_ref()
                    .filter(|source| !request.with_ui && source.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING))
                {
                    Some(source) => {
                        // Through the 8-bit point, as every read of the back buffer.
                        let point = self.point.through(&device, encoder, source);
                        let (buffer, row) = copy_picture(&device, encoder, &point, source.width(), source.height());
                        self.early_pictures
                            .push((buffer, row, source.width(), source.height(), request.path));
                    }
                    None => self.shots.push(request.path),
                }
            }
        }
        self.extension = Some(extension);
        // The draws after the post-processing (the interface of the game) go into the
        // multisampled target: it gets the picture of the back buffer first.
        self.load_color();
        self.open_pass(None, None, None);
    }
}

/// Whether the fog of the world is on, and its words: the colour, the start, the end, the range
/// flag. The scene record has the game's own fog property, which the plugin reads each frame: a
/// record without fog means that the property is off, with its colour kept and no distances.
/// Only before the first record (the menus before the first world, and the mode off without
/// MWSE's override), the fog of the last draw with fog.
fn world_fog(record: Option<(u32, Option<[u32; 4]>)>, off_color: u32, last_draw: [u32; 4]) -> (bool, [u32; 4]) {
    match record {
        Some((_, Some(fog))) => (true, fog),
        Some((_, None)) => (false, [off_color, 0, 0, 0]),
        None => (true, last_draw),
    }
}

/// The start of a named span of the frame's GPU work in the encoder, with no pass open
/// (`stamps::Stamps`).
fn stamp(stamps: &Stamps, encoder: &mut wgpu::CommandEncoder, kind: StampKind, name: &'static str) -> Stamp {
    stamps.begin(encoder, name, kind)
}

/// The end of a span that [`stamp`] started.
fn stamp_end(stamps: &Stamps, encoder: &mut wgpu::CommandEncoder, at: Stamp) {
    stamps.end(encoder, at);
}

impl Player {
    /// Starts a part of the frame for the GPU time: in the open pass, else in the encoder.
    /// The run of draws that is open goes into the pass first, so the part's stamps hold its
    /// draws.
    pub(crate) fn part_begin(&mut self, name: &'static str) -> Stamp {
        if !self.renderer.stamps.on() {
            return Stamp::NONE;
        }
        self.end_run();
        let stamps = self.renderer.stamps.clone();
        match (self.pass.as_mut(), self.encoder.as_mut()) {
            (Some(pass), _) => stamps.begin_in_pass(pass, name, StampKind::Part),
            (None, Some(encoder)) => stamps.begin(encoder, name, StampKind::Part),
            _ => Stamp::NONE,
        }
    }

    /// Ends a part that [`Player::part_begin`] started, after the draws of its run.
    pub(crate) fn part_end(&mut self, at: Stamp) {
        if !self.renderer.stamps.on() {
            return;
        }
        self.end_run();
        let stamps = self.renderer.stamps.clone();
        match (self.pass.as_mut(), self.encoder.as_mut()) {
            (Some(pass), _) => stamps.end_in_pass(pass, at),
            (None, Some(encoder)) => stamps.end(encoder, at),
            _ => {}
        }
    }
}

#[cfg(test)]
mod world_fog_tests {
    use super::world_fog;

    const LAST_DRAW: [u32; 4] = [1, 2, 3, 0];
    const SCENE: [u32; 4] = [4, 5, 6, 1];
    const OFF_COLOR: u32 = 7;

    #[test]
    fn a_record_with_fog_gives_its_fog() {
        assert_eq!(world_fog(Some((0, Some(SCENE))), OFF_COLOR, LAST_DRAW), (true, SCENE));
    }

    #[test]
    fn a_record_with_the_fog_off_keeps_it_off_with_the_colour_of_the_property() {
        assert_eq!(
            world_fog(Some((0, None)), OFF_COLOR, LAST_DRAW),
            (false, [OFF_COLOR, 0, 0, 0])
        );
    }

    #[test]
    fn only_no_record_falls_back_to_the_last_draw() {
        assert_eq!(world_fog(None, OFF_COLOR, LAST_DRAW), (true, LAST_DRAW));
    }
}
