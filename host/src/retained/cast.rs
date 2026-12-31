//! The casts of the table into the cascades of the extension's sun shadow map (W437 step 8.1,
//! [`crate::Replay::cast_table`]).
//!
//! Each cascade takes its casters from the whole table, not from the main view's list: a caster
//! out of view can shade a place in view. A slot casts when its class is one of the cast's, its
//! draw writes depth and does not add, and its bound is inside the cascade's box or on the sun's side
//! of it, where its shadow falls into the box ([`crate::TableCast::toward_sun`]). A skinned slot
//! or one of class 0 (the characters with their rigid parts, the loose objects) casts only within
//! the actors' distance from the camera ([`crate::TableCast::actor_distance`]): the plugin sends the
//! pose of a skinned shape there also when the engine does not display it, while its shadow can be
//! in the view.
//!
//! The casts draw with `vs_cast` and `fs_cast` (or `fs_cast_alpha`) of the world shader, into the
//! extension's pass. Their arguments go to the GPU at once ([`Renderer::cast_args_room`]): the
//! extension can submit the pass before the frame's own arguments go up.

use super::*;

/// The draw can cast: it writes depth, and it does not add ([`slot_kind`] form 3).
fn draw_casts(key: &PipelineKey) -> bool {
    let depth_write = key.depth[0] != 0 && key.depth[1] != 0;
    depth_write && slot_kind(key.blend, depth_write) / 2 != 3
}

/// The cast of a slot tests its alpha (`fs_cast_alpha`): its material has an alpha test, or its
/// draw blends. A blend with no alpha test takes the rule of the extension's own casters there.
pub(super) fn cast_alpha(alpha_test: bool, key: &PipelineKey) -> bool {
    alpha_test || key.blend[0] != 0
}

/// A bound within `reach` of `eye`, as the plugin's animation policy tests a node (`reached`); none
/// for a reach of 0.
fn within_reach(bound: &[f32; 4], eye: [f64; 3], reach: f32) -> bool {
    if reach <= 0.0 {
        return false;
    }
    let d: [f64; 3] = core::array::from_fn(|i| bound[i] as f64 - eye[i]);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - bound[3] as f64 <= reach as f64
}

/// The triangles of a draw range of `indexes` indexes (D3DPT_*: 4 a list, 5 a strip).
fn triangles(topology: u32, indexes: u32) -> u64 {
    match topology {
        4 => (indexes / 3) as u64,
        5 => indexes.saturating_sub(2) as u64,
        _ => 0,
    }
}

impl RetainedSet {
    /// A matrix from the world of the game in the space of the set: the bounds and the
    /// instances of a relative set are relative to its origin.
    fn set_space(&self, world: &[f64; 16]) -> [f64; 16] {
        let Some(origin) = self.light_origin() else {
            return *world;
        };
        let mut from_set = [0.0f64; 16];
        for i in 0..4 {
            from_set[i * 5] = 1.0;
        }
        from_set[12..15].copy_from_slice(&origin);
        crate::matrix::multiply64(&from_set, world)
    }

    /// The slots that cast into the cascade of `cast`, as (unit, alpha, slot), in the order of
    /// their calls: the opaque casts first, then the alpha casts, each by unit and slot. A unit is
    /// the slot's cast group, which is one call ([`Slot::cast_group`], W866 4.1); with
    /// `alpha_by_bucket` (tier C), an alpha cast's unit is its bucket, whose own textures the
    /// call binds. Only the alpha casts need the texture group: one change of layout in the pass,
    /// and one set of the group ([`cast_table`]). `room` is the slots of the segment of the
    /// records ([`Slot::fits`]). A slot that would cast but whose cast is off ([`Slot::no_cast`]:
    /// the engine does not draw its shape) is counted in `count` and left out. The cast of a lamp
    /// takes only the slots that [`RetainedSet::lamp_casters`] found in its light.
    fn cast_order(
        &self,
        cast: &TableCast,
        room: usize,
        alpha_by_bucket: bool,
        count: &mut CastCount,
    ) -> Vec<(u32, bool, u32)> {
        // All in the world of the game: the bounds are the engine's world bounds (also in a
        // relative set, whose rebase moves no bound), so the box's planes and the eye are too.
        let planes = crate::matrix::toward_light(crate::matrix::planes64(&cast.view_projection), cast.toward_sun);
        let eye = cast.eye;
        let mut order = Vec::new();
        let mut take = |index: usize| {
            let Some(s) = &self.slots[index] else { return };
            // The shapes' own passes: a land variant is a view's, not a cast's.
            let taken = cast.classes & (1 << s.class.min(31)) != 0 && s.in_view(false) && s.fits(index as u32, room);
            if !taken || slot_verdict(&self.cull[index], true, &planes) != Verdict::Drawn {
                return;
            }
            let key = &self.bucket_table.keys[s.bucket as usize].key;
            if !draw_casts(key) {
                return;
            }
            // The rigid parts of an actor (a helmet, a weapon) go with its skinned ones.
            let actor = s.flags & INSTANCE_SKINNED != 0 || s.class == scene::CLASS_UNKNOWN;
            if actor && !within_reach(&s.bound, eye, cast.actor_distance) {
                return;
            }
            if cast.lamp.is_some_and(|lamp| lamp.owns(s.owner)) {
                return;
            }
            if s.no_cast {
                count.withheld += 1;
                count.withheld_triangles += s.ranges.iter().map(|&(_, n)| triangles(key.topology, n)).sum::<u64>();
                return;
            }
            let alpha = self.cast_group_table.keys[s.cast_group as usize].alpha;
            let unit = if alpha && alpha_by_bucket { s.bucket } else { s.cast_group };
            order.push((unit, alpha, index as u32));
        };
        let of_lamp = cast
            .lamp
            .and_then(|lamp| self.lamp_slots.iter().find(|(held, _)| *held == lamp));
        match of_lamp {
            Some((_, slots)) => slots.iter().for_each(|&slot| take(slot as usize)),
            None => (0..self.slots.len()).for_each(take),
        }
        order.sort_unstable_by_key(|&(unit, alpha, slot)| (alpha, unit, slot));
        order
    }

    /// See [`crate::Replay::lamp_casters`]. `frame` goes into the number of a lamp with a skinned
    /// shape in its light: its bones move without a sign in the slot.
    pub(crate) fn lamp_casters(&mut self, lamps: &[crate::Lamp], classes: u32, frame: u64) -> Vec<u64> {
        use std::hash::Hasher;
        let mut stamps: Vec<_> = lamps.iter().map(|_| rustc_hash::FxHasher::default()).collect();
        // The lists keep their memory from frame to frame.
        self.lamp_slots.resize_with(lamps.len(), || (lamps[0], Vec::new()));
        for ((held, slots), lamp) in self.lamp_slots.iter_mut().zip(lamps) {
            *held = *lamp;
            slots.clear();
        }
        if lamps.is_empty() {
            return Vec::new();
        }
        for (index, slot) in self.slots.iter().enumerate() {
            let Some(s) = slot else { continue };
            if classes & (1 << s.class.min(31)) == 0 || s.no_cast || !s.in_view(false) {
                continue;
            }
            let skinned = s.flags & INSTANCE_SKINNED != 0;
            for ((lamp, slots), stamp) in self.lamp_slots.iter_mut().zip(&mut stamps) {
                if !lamp.reaches(&s.bound) || lamp.owns(s.owner) {
                    continue;
                }
                slots.push(index as u32);
                stamp.write_u32(index as u32);
                stamp.write_u32(s.id);
                stamp.write_u32(s.geometry);
                if skinned {
                    stamp.write_u64(frame);
                } else {
                    s.world[..12].iter().for_each(|v| stamp.write_u32(v.to_bits()));
                    s.exact.iter().for_each(|v| stamp.write_u64(v.to_bits()));
                }
            }
        }
        stamps.iter().map(|stamp| stamp.finish()).collect()
    }
}

/// Casts the table into the extension's pass of one cascade ([`crate::Replay::cast_table`]).
/// With `MGE_XE_CAST_FRAMES=1` each cast writes a line: the frame (the counter of the census
/// line, so that a script aligns the live helper and a replay on a census), the cascade, the
/// casters and their triangles (W863, rule 2 of its check).
pub(crate) fn cast_table(
    pass: &mut wgpu::RenderPass<'static>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    cast: &TableCast,
) -> CastCount {
    let count = cast_views(pass, renderer, set, &[(*cast, None)]);
    if crate::switches().cast_frames {
        println!(
            "table cast: frame {}, cascade {}: {} casters, {} triangles{}",
            renderer.counts.frames,
            cast.cascade,
            count.casters,
            count.triangles,
            if count.no_slot { ", no scene slot" } else { "" }
        );
    }
    count
}

/// Casts the table into the views of one pass ([`crate::Replay::cast_table_views`]).
pub(crate) fn cast_table_views(
    pass: &mut wgpu::RenderPass<'static>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    views: &[(TableCast, [u32; 4])],
) -> CastCount {
    let views: Vec<_> = views.iter().map(|&(cast, area)| (cast, Some(area))).collect();
    cast_views(pass, renderer, set, &views)
}

/// A call of a cast: its cast group, the bucket whose textures it binds (tier C's alpha casts),
/// and its arguments.
struct CastCall {
    group: u32,
    stage_bucket: Option<u32>,
    args: std::ops::Range<usize>,
}

/// A view of a pass, ready to draw: its matrix (`cast_view` of the shader), its rectangle of the
/// target ([`None`]: all of it) and its calls, the opaque ones first.
struct CastView {
    matrix: [f32; 16],
    area: Option<[u32; 4]>,
    calls: Vec<CastCall>,
    opaque: usize,
}

/// The arguments and the calls of the casts in `order` ([`RetainedSet::cast_order`]). A call is one
/// unit of the order. The arguments go behind those in `args`.
fn cast_calls(
    set: &RetainedSet,
    order: &[(u32, bool, u32)],
    tier_c: bool,
    args: &mut Vec<IndirectArgs>,
    count: &mut CastCount,
) -> (Vec<CastCall>, usize) {
    let mut calls = Vec::new();
    let mut opaque = 0;
    let mut at = 0;
    while at < order.len() {
        let (unit, alpha, _) = order[at];
        let start = args.len();
        let mut group = None;
        while at < order.len() && order[at].0 == unit && order[at].1 == alpha {
            let slot = order[at].2;
            at += 1;
            let Some(s) = set.slots[slot as usize].as_ref() else {
                continue;
            };
            group = Some(s.cast_group);
            let skinned = s.flags & INSTANCE_SKINNED != 0;
            let topology = set.cast_group_table.keys[s.cast_group as usize].topology;
            let slot_triangles: u64 = s.ranges.iter().map(|&(_, n)| triangles(topology, n)).sum();
            count.casters += 1;
            count.triangles += slot_triangles;
            match s.class {
                scene::CLASS_UNKNOWN => count.characters += 1,
                scene::CLASS_OBJECT => count.objects += 1,
                _ => {}
            }
            if skinned {
                count.skinned += 1;
                count.skinned_triangles += slot_triangles;
            } else if s.class == scene::CLASS_UNKNOWN {
                count.loose += 1;
            }
            // The slot's own instance: the cast is not a run of places.
            for &(first, n) in &s.ranges {
                args.push(IndirectArgs {
                    index_count: n,
                    instance_count: 1,
                    first_index: first,
                    base_vertex: s.base_vertex,
                    first_instance: slot,
                });
            }
        }
        if let Some(group) = group.filter(|_| args.len() > start) {
            let stage_bucket = (alpha && tier_c).then_some(unit);
            opaque += usize::from(!alpha);
            calls.push(CastCall {
                group,
                stage_bucket,
                args: start..args.len(),
            });
        }
    }
    (calls, opaque)
}

/// The work of [`cast_table`] and [`cast_table_views`].
fn cast_views(
    pass: &mut wgpu::RenderPass<'static>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    casts: &[(TableCast, Option<[u32; 4]>)],
) -> CastCount {
    let mut count = CastCount::default();
    if set.instances.is_empty() {
        return count;
    }
    let tier_c = renderer.tier == crate::request::TextureTier::C;
    // The arguments of every view first: they go to the GPU in one write.
    let mut args = Vec::new();
    let mut views = Vec::with_capacity(casts.len());
    for (cast, area) in casts {
        let order = set.cast_order(cast, renderer.retained_records, tier_c, &mut count);
        if order.is_empty() {
            continue;
        }
        // The box of the cast is the view, in the space of the set as the slots' matrices are.
        let matrix = set.set_space(&cast.view_projection).map(|v| v as f32);
        let (calls, opaque) = cast_calls(set, &order, tier_c, &mut args, &mut count);
        count.calls += calls.len() as u32;
        views.push(CastView {
            matrix,
            area: *area,
            calls,
            opaque,
        });
    }
    let (Some((cast, _)), Some(first_view)) = (casts.first(), views.first()) else {
        return count;
    };
    // One scene for the pass, with no fact of the frame in it: a cast takes no light and no shade.
    let Some(scene_slot) = crate::engine::views::take_slot(&mut renderer.scene_slots_used, SCENE_SLOTS) else {
        return CastCount {
            no_slot: true,
            ..Default::default()
        };
    };
    renderer.scene_slots_most = renderer.scene_slots_most.max(renderer.scene_slots_used);
    let mut scene: SceneData = bytemuck::Zeroable::zeroed();
    scene.view = first_view.matrix;
    scene.projection = IDENTITY;
    renderer.write_scene(scene_slot, &scene);
    let (buffer, first) = renderer.cast_args_room(&args);

    // What every call shares goes on once in the pass: the scene, the defaults and the instances. A
    // pipeline and the pools go on only when they change. At each set of a group, wgpu marks each
    // texture of it and of the groups after it for its init, and the texture arrays of tier A hold
    // thousands: they go on once, at the first alpha cast, and the matrix of a view is an
    // immediate, not a part of group 0. The two cast layouts share the frame's group layout and
    // the size of the immediates, so the change from the opaque layout to the alpha layout
    // keeps group 0 (`PipelineMaker::cast_layout`).
    pass.set_bind_group(0, &*renderer.frame_group, &[scene_slot * SCENE_SIZE as u32]);
    pass.set_vertex_buffer(1, renderer.defaults.slice(..));
    pass.set_vertex_buffer(2, renderer.instance_buffer.slice(..));

    let mut bound_pipeline: Option<Rc<wgpu::RenderPipeline>> = None;
    let mut bound_pools: Option<(Rc<wgpu::Buffer>, Rc<wgpu::Buffer>)> = None;
    let mut arrays_bound = false;
    let mut alpha_layout = false;
    let mut bound_view = None;
    // The opaque casts of all views, then the alpha casts of all views: one change of the layout.
    for alpha_part in [false, true] {
        for (index, view) in views.iter().enumerate() {
            let (opaque, alpha) = view.calls.split_at(view.opaque);
            let calls = if alpha_part { alpha } else { opaque };
            if calls.is_empty() {
                continue;
            }
            if bound_view.replace(index) != Some(index) {
                pass.set_immediates(0, bytemuck::cast_slice(&view.matrix));
                if let Some([x, y, width, height]) = view.area {
                    pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
                    pass.set_scissor_rect(x, y, width, height);
                }
            }
            for call in calls {
                let group = &set.cast_groups[call.group as usize];
                let alpha = group.key.alpha;
                let key = CastPipelineKey {
                    fvf: group.key.fvf,
                    stride: group.key.stride,
                    topology: group.key.topology,
                    // D3DCULL_NONE for a lamp.
                    cull: if cast.lamp.is_some() { 1 } else { group.key.cull },
                    alpha,
                    depth: cast.depth_format,
                    bias: cast.depth_bias,
                    unclipped: cast.unclipped_depth,
                };
                let Some(pipeline) = renderer.cast_pipeline(key) else {
                    continue;
                };
                if !bound_pipeline.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, &pipeline)) {
                    pass.set_pipeline(&pipeline);
                    bound_pipeline = Some(pipeline);
                    // wgpu flushes the texture group again at each change into the alpha layout, also
                    // with no new set of it: the count follows the changes.
                    if alpha && !alpha_layout && !tier_c {
                        count.array_binds += 1;
                    }
                    alpha_layout = alpha;
                }
                if let Some(bucket) = call.stage_bucket {
                    // Tier C: each bucket's own textures of the stages.
                    let bucket = &set.buckets[bucket as usize];
                    let stages = renderer.stage_group(bucket.textures, bucket.samplers, None);
                    pass.set_bind_group(1, &*stages, &[]);
                } else if alpha && !arrays_bound {
                    pass.set_bind_group(1, &*renderer.array_group_for(None), &[]);
                    arrays_bound = true;
                }
                let same_pools = bound_pools.as_ref().is_some_and(|(vertices, indexes)| {
                    Rc::ptr_eq(vertices, &group.vertices) && Rc::ptr_eq(indexes, &group.indexes)
                });
                if !same_pools {
                    pass.set_vertex_buffer(0, group.vertices.slice(..));
                    pass.set_index_buffer(group.indexes.slice(..), wgpu::IndexFormat::Uint16);
                    bound_pools = Some((group.vertices.clone(), group.indexes.clone()));
                }
                if renderer.indirect {
                    let offset = ((first + call.args.start) * ARGS_SIZE) as u64;
                    pass.multi_draw_indexed_indirect(&buffer, offset, call.args.len() as u32);
                } else {
                    for a in &args[call.args.clone()] {
                        pass.draw_indexed(
                            a.first_index..a.first_index + a.index_count,
                            a.base_vertex,
                            a.first_instance..a.first_instance + 1,
                        );
                    }
                }
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::super::list_tests::{group_use, slot};
    use super::*;

    /// A box of the world: x and y from -100 to 100, z from 0 to 1000, with the layout of Direct3D.
    const CASCADE: [f64; 16] = [
        0.01, 0.0, 0.0, 0.0, //
        0.0, 0.01, 0.0, 0.0, //
        0.0, 0.0, 0.001, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];

    fn cast(classes: u32) -> TableCast {
        TableCast {
            view_projection: CASCADE,
            depth_format: wgpu::TextureFormat::Depth16Unorm,
            depth_bias: Default::default(),
            unclipped_depth: false,
            toward_sun: 0.0,
            classes,
            eye: [0.0; 3],
            actor_distance: 4000.0,
            cascade: 0,
            lamp: None,
        }
    }

    /// A pipeline key that writes depth with `blend`.
    fn key(blend: [u32; 3], depth: [u32; 3]) -> PipelineKey {
        PipelineKey {
            fvf: 0,
            stride: 0,
            topology: 4,
            blend,
            depth,
            cull: 0,
            fill: 0,
            stencil: [0; 7],
            color_write: 15,
            samples: 1,
            target: TARGET_SCENE,
            stages: 0,
            debug: 0,
            past_far: false,
            part: crate::data::DrawPart::Picture,
            glows: false,
        }
    }

    const OPAQUE: ([u32; 3], [u32; 3]) = ([0; 3], [1, 1, 4]);

    /// A slot of instance `id` and `class` at `centre`, with the draw of `(blend, depth)`.
    fn put(set: &mut RetainedSet, id: u32, class: u32, centre: [f32; 3], draw: ([u32; 3], [u32; 3])) -> usize {
        put_with(set, id, class, centre, draw, (0, 1, false))
    }

    /// [`put`] with the texture of stage 0, the vertex pool and the alpha test of the slot.
    fn put_with(
        set: &mut RetainedSet,
        id: u32,
        class: u32,
        centre: [f32; 3],
        (blend, depth): ([u32; 3], [u32; 3]),
        (texture, vertices, alpha_test): (u32, usize, bool),
    ) -> usize {
        let index = set.slots.len();
        let mut made = slot(id);
        made.class = class;
        made.bound = [centre[0], centre[1], centre[2], 1.0];
        made.alpha_test = alpha_test;
        let mut textures = [0; STAGES];
        textures[0] = texture;
        let draw = key(blend, depth);
        made.bucket = set
            .bucket_table
            .take(BucketKey {
                class,
                key: draw,
                stencil: 0,
                vertices,
                indexes: 2,
                textures,
                samplers: [[0; 5]; STAGES],
            })
            .0;
        made.cast_group = group_use(set, &draw, cast_alpha(alpha_test, &draw), vertices);
        set.slots.push(Some(made));
        set.cull.push(CullEntry::of(set.slots.last().and_then(Option::as_ref)));
        set.instances.entry(id).or_default().slots.push(index as u32);
        index
    }

    fn skin(set: &mut RetainedSet, index: usize) {
        let s = set.slots[index].as_mut().unwrap();
        s.flags |= INSTANCE_SKINNED;
        s.bones_first = 0;
        set.cull[index] = CullEntry::of(set.slots[index].as_ref());
    }

    fn cast_slots(set: &RetainedSet, cast: &TableCast) -> Vec<u32> {
        let order = set.cast_order(cast, usize::MAX, false, &mut CastCount::default());
        order.iter().map(|&(_, _, slot)| slot).collect()
    }

    const OBJECT: u32 = 1 << scene::CLASS_OBJECT;
    const ACTOR: u32 = 1 << scene::CLASS_UNKNOWN;

    #[test]
    fn a_slot_casts_by_its_class_its_draw_and_its_place() {
        let mut set = RetainedSet::new();
        let inside = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        put(&mut set, 2, scene::CLASS_OBJECT, [300.0, 0.0, 500.0], OPAQUE);
        put(&mut set, 3, scene::CLASS_LANDSCAPE, [0.0, 0.0, 500.0], OPAQUE);
        // An additive blend (D3DBLEND_ONE as the destination), and a draw with no depth write.
        put(&mut set, 4, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], ([1, 5, 2], [1, 1, 4]));
        put(&mut set, 5, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], ([0; 3], [1, 0, 4]));
        let blended = put(&mut set, 6, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], ([1, 5, 6], [1, 1, 4]));
        assert_eq!(cast_slots(&set, &cast(OBJECT)), [inside as u32, blended as u32]);
        // The class of the land is not in the cast; with it, the land casts.
        assert_eq!(cast_slots(&set, &cast(OBJECT | (1 << scene::CLASS_LANDSCAPE))).len(), 3);
        assert!(cast_slots(&set, &cast(0)).is_empty());
    }

    /// A caster past the box on the sun's side casts when its shadow reaches the box: an actor
    /// behind the camera, whose shadow falls in the view. One past a side or past the far end does
    /// not, however long the shadows are.
    #[test]
    fn a_slot_on_the_suns_side_of_the_box_casts_into_it() {
        let mut set = RetainedSet::new();
        // The light goes along +z: the sun's side is below z 0.
        let sunward = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, -300.0], OPAQUE);
        let actor = put(&mut set, 2, scene::CLASS_UNKNOWN, [0.0, 0.0, -300.0], OPAQUE);
        skin(&mut set, actor);
        put(&mut set, 3, scene::CLASS_OBJECT, [300.0, 0.0, -300.0], OPAQUE);
        put(&mut set, 4, scene::CLASS_OBJECT, [0.0, 0.0, 1300.0], OPAQUE);
        put(&mut set, 5, scene::CLASS_OBJECT, [0.0, 0.0, -9000.0], OPAQUE);
        let mut cast = cast(OBJECT | ACTOR);
        assert!(cast_slots(&set, &cast).is_empty());
        cast.toward_sun = 8192.0;
        let mut casters = cast_slots(&set, &cast);
        casters.sort_unstable();
        assert_eq!(casters, [sunward as u32, actor as u32]);
        // The distance of the actors holds there too.
        cast.actor_distance = 0.0;
        assert_eq!(cast_slots(&set, &cast), [sunward as u32]);
    }

    #[test]
    fn a_held_slot_and_a_land_variant_do_not_cast() {
        let mut set = RetainedSet::new();
        let held = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        set.slots[held].as_mut().unwrap().held = true;
        set.cull[held] = CullEntry::of(set.slots[held].as_ref());
        let variant = put(&mut set, 2, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        set.slots[variant].as_mut().unwrap().land = LandRole::Variant;
        let pass = put(&mut set, 3, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        set.slots[pass].as_mut().unwrap().land = LandRole::Pass;
        assert_eq!(cast_slots(&set, &cast(OBJECT)), [pass as u32]);
    }

    /// A slot whose cast is off (W437 8.1, D1438) does not cast and is counted with its
    /// triangles; its instance's record sets the cast on again.
    #[test]
    fn a_slot_whose_cast_is_off_does_not_cast() {
        let mut set = RetainedSet::new();
        let hidden = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        let shown = put(&mut set, 2, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        set.slots[hidden].as_mut().unwrap().ranges = vec![(0, 30)];
        set.set_cast(1, false);
        let mut count = CastCount::default();
        let order: Vec<u32> = set
            .cast_order(&cast(OBJECT), usize::MAX, false, &mut count)
            .iter()
            .map(|o| o.2)
            .collect();
        assert_eq!(order, [shown as u32]);
        assert_eq!((count.withheld, count.withheld_triangles), (1, 10));
        assert_eq!(set.cast_off_count(), 1);
        // An id with no slots changes nothing.
        set.set_cast(9, false);
        assert_eq!(set.cast_off_count(), 1);
        set.set_cast(1, true);
        assert_eq!(cast_slots(&set, &cast(OBJECT)), [hidden as u32, shown as u32]);
        assert_eq!(set.cast_off_count(), 0);
    }

    #[test]
    fn a_skinned_slot_casts_only_where_its_pose_is_current() {
        let mut set = RetainedSet::new();
        let near = put(&mut set, 1, scene::CLASS_UNKNOWN, [0.0, 0.0, 500.0], OPAQUE);
        skin(&mut set, near);
        let mut far_cast = cast(ACTOR);
        // The camera 4600 units away: the bound's edge at 4599 is past the reach of 4000.
        far_cast.eye = [0.0, 0.0, 5100.0];
        assert_eq!(cast_slots(&set, &cast(ACTOR)), [near as u32]);
        assert!(cast_slots(&set, &far_cast).is_empty());
        // With the distance 0 no actor casts, not even one around the camera.
        let mut none = cast(ACTOR);
        none.actor_distance = 0.0;
        none.eye = [0.0, 0.0, 500.0];
        assert!(cast_slots(&set, &none).is_empty());
        // A rigid part of an actor goes by the same distance, and an object of the game does not.
        let helmet = put(&mut set, 2, scene::CLASS_UNKNOWN, [0.0, 0.0, 500.0], OPAQUE);
        let object = put(&mut set, 3, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        assert_eq!(cast_slots(&set, &cast(ACTOR)), [near as u32, helmet as u32]);
        far_cast.classes = ACTOR | OBJECT;
        assert_eq!(cast_slots(&set, &far_cast), [object as u32]);
        set.slots[helmet] = None;
        set.cull[helmet] = CullEntry::of(None);
        // A skinned slot whose bones did not come casts nothing.
        set.slots[near].as_mut().unwrap().bones_first = NO_BONES;
        set.cull[near] = CullEntry::of(set.slots[near].as_ref());
        assert!(cast_slots(&set, &cast(ACTOR)).is_empty());
    }

    /// A lamp's own object casts no shadow of it: its lantern, or the person who carries it, of any
    /// size. Another lamp's object does, and so does a shape beside the lamp.
    #[test]
    fn the_object_of_a_lamp_casts_no_shadow_of_it() {
        let mut set = RetainedSet::new();
        let bowl = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        let table = put(&mut set, 2, scene::CLASS_OBJECT, [0.0, 0.0, 510.0], OPAQUE);
        set.set_owner(1, 7);
        let of_lamp = |set: &RetainedSet, owner: u32| {
            let mut cast = cast(OBJECT);
            cast.lamp = Some(crate::Lamp {
                place: [0.0, 0.0, 500.0],
                reach: 200.0,
                owner,
            });
            let mut casters = cast_slots(set, &cast);
            casters.sort_unstable();
            casters
        };
        let both = [bowl as u32, table as u32];
        assert_eq!(of_lamp(&set, 7), [table as u32]);
        assert_eq!(of_lamp(&set, 8), both);
        // A light that no object holds, and shapes with no object.
        assert_eq!(of_lamp(&set, 0), both);
        // The sun's shadow has them all.
        assert_eq!(cast_slots(&set, &cast(OBJECT)).len(), 2);
        // The stamp of a map changes when a shape joins the lamp's object.
        let lamp = crate::Lamp {
            place: [0.0, 0.0, 500.0],
            reach: 200.0,
            owner: 7,
        };
        let before = set.lamp_casters(&[lamp], OBJECT, 0);
        assert_eq!(before, set.lamp_casters(&[lamp], OBJECT, 1));
        set.set_owner(2, 7);
        assert_ne!(before, set.lamp_casters(&[lamp], OBJECT, 0));
        // A record of the instance takes its object away.
        set.set_owner(1, 0);
        set.lamp_casters(&[lamp], OBJECT, 0);
        assert_eq!(of_lamp(&set, 7), [bowl as u32]);
    }

    /// The casts of a lamp take the slots of the last walk, and find the same casters as a walk
    /// of their own.
    #[test]
    fn the_faces_of_a_lamp_share_one_walk() {
        let mut set = RetainedSet::new();
        let near = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 510.0], OPAQUE);
        put(&mut set, 2, scene::CLASS_OBJECT, [300.0, 0.0, 500.0], OPAQUE);
        put(&mut set, 3, scene::CLASS_OBJECT, [0.0, 0.0, 520.0], OPAQUE);
        set.slots[2].as_mut().unwrap().no_cast = true;
        let lamp = |x: f64| crate::Lamp {
            place: [x, 0.0, 500.0],
            reach: 100.0,
            owner: 0,
        };
        let mut of_lamp = cast(OBJECT);
        of_lamp.lamp = Some(lamp(0.0));
        let alone = cast_slots(&set, &of_lamp);
        assert_eq!(alone, [near as u32]);
        set.lamp_casters(&[lamp(300.0), lamp(0.0)], OBJECT, 0);
        assert_eq!(cast_slots(&set, &of_lamp), alone);
        // Out of the light of the walk's lamps: the list is what the cast reads.
        assert!(set.lamp_slots[1].1.iter().eq(&[near as u32]));
        // No lamp leaves no list behind.
        set.lamp_casters(&[], OBJECT, 0);
        assert!(set.lamp_slots.is_empty());
    }

    #[test]
    fn a_relative_set_casts_by_the_world_bounds() {
        let mut set = RetainedSet::new();
        set.relative = true;
        set.origin = [10000.0, -20000.0, 0.0];
        // A static at the world's (0, 0, 500). Its bound is the engine's world bound in a
        // relative set too: the plugin sends the shape's world bound, and a rebase moves no bound.
        let index = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        assert_eq!(cast_slots(&set, &cast(OBJECT)), [index as u32]);
        // The null: the cascade's box moved into the set's space misses the world bound.
        let in_set = crate::matrix::planes64(&set.set_space(&CASCADE));
        assert!(
            !super::super::in_view(&set.cull[index].bound, &in_set),
            "the box in the set's space must miss the world bound"
        );
    }

    /// The opaque casts come before the alpha casts, whatever their cast groups: one change of
    /// layout in the pass (W866 4.B). The null: the alpha cast has the lower group, so an order
    /// by group first puts it first.
    #[test]
    fn the_opaque_casts_come_before_the_alpha_casts() {
        let mut set = RetainedSet::new();
        let blended = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], BLENDED);
        let opaque = put(&mut set, 2, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        let groups = |index: usize| set.slots[index].as_ref().unwrap().cast_group;
        assert!(groups(blended) < groups(opaque));
        let order = set.cast_order(&cast(OBJECT), usize::MAX, false, &mut CastCount::default());
        assert_eq!(
            order,
            [
                (groups(opaque), false, opaque as u32),
                (groups(blended), true, blended as u32)
            ]
        );
    }

    const BLENDED: ([u32; 3], [u32; 3]) = ([1, 5, 6], [1, 1, 4]);

    /// The cast group of a slot (W866 4.1): the slots of one cast pipeline and one pair of pools
    /// share a group whatever their textures and their blends, so one call draws them; another
    /// pool, another alpha value (an alpha test in a bucket of opaque draws) or another face cull
    /// gives another group. There are no more groups than buckets with each alpha value.
    #[test]
    fn the_slots_of_one_pipeline_and_one_pool_share_a_cast_group() {
        let mut set = RetainedSet::new();
        let at = [0.0, 0.0, 500.0];
        let object = scene::CLASS_OBJECT;
        let a = put_with(&mut set, 1, object, at, OPAQUE, (10, 1, false));
        let b = put_with(&mut set, 2, object, at, OPAQUE, (11, 1, false));
        let other_pool = put_with(&mut set, 3, object, at, OPAQUE, (10, 5, false));
        let tested = put_with(&mut set, 4, object, at, OPAQUE, (10, 1, true));
        let blended = put_with(&mut set, 5, object, at, BLENDED, (10, 1, false));
        let culled = set.slots.len();
        {
            let mut draw = key(OPAQUE.0, OPAQUE.1);
            draw.cull = 2;
            let mut made = slot(6);
            made.bound = [0.0, 0.0, 500.0, 1.0];
            made.class = object;
            made.cast_group = group_use(&mut set, &draw, false, 1);
            set.slots.push(Some(made));
            set.cull.push(CullEntry::of(set.slots.last().and_then(Option::as_ref)));
        }
        let slot_of = |index: usize| set.slots[index].as_ref().unwrap();
        let group = |index: usize| slot_of(index).cast_group;
        assert_ne!(slot_of(a).bucket, slot_of(b).bucket);
        assert_eq!(group(a), group(b));
        // The alpha-tested slot has the bucket of `a` but its own group. The blended slot casts
        // with the same alpha pipeline as the alpha-tested one: the cast has no blend.
        assert_eq!(slot_of(tested).bucket, slot_of(a).bucket);
        assert_ne!(slot_of(blended).bucket, slot_of(tested).bucket);
        assert_eq!(group(blended), group(tested));
        assert!(set.cast_group_table.keys[group(tested) as usize].alpha);
        let others = [other_pool, tested, culled].map(group);
        for (i, g) in others.iter().enumerate() {
            assert_ne!(*g, group(a), "slot {i}");
            assert!(others[i + 1..].iter().all(|h| h != g), "slot {i}");
        }
        // 6 casts in tier A: one call for `a` and `b`, one for `tested` and `blended`, one for
        // each other group.
        let order = set.cast_order(&cast(OBJECT), usize::MAX, false, &mut CastCount::default());
        assert_eq!(order.len(), 6);
        let mut units: Vec<(u32, bool)> = order.iter().map(|&(unit, alpha, _)| (unit, alpha)).collect();
        units.dedup();
        assert_eq!(units.len(), 4);
        let buckets_with_alpha = order
            .iter()
            .map(|&(_, alpha, slot)| (slot_of(slot as usize).bucket, alpha))
            .collect::<std::collections::HashSet<_>>();
        assert!(units.len() <= buckets_with_alpha.len());
    }

    /// Tier C: an alpha cast's unit is its bucket, whose textures the call binds; an opaque cast
    /// keeps its group. The null: in tier A the two alpha slots of one group are one unit.
    #[test]
    fn an_alpha_cast_of_tier_c_takes_its_bucket() {
        let mut set = RetainedSet::new();
        let at = [0.0, 0.0, 500.0];
        let first = put_with(&mut set, 1, scene::CLASS_OBJECT, at, BLENDED, (10, 1, false));
        let second = put_with(&mut set, 2, scene::CLASS_OBJECT, at, BLENDED, (11, 1, false));
        let opaque = put_with(&mut set, 3, scene::CLASS_OBJECT, at, OPAQUE, (12, 1, false));
        let slot_of = |index: usize| set.slots[index].as_ref().unwrap();
        let units = |by_bucket| set.cast_order(&cast(OBJECT), usize::MAX, by_bucket, &mut CastCount::default());
        assert_eq!(
            units(true),
            [
                (slot_of(opaque).cast_group, false, opaque as u32),
                (slot_of(first).bucket, true, first as u32),
                (slot_of(second).bucket, true, second as u32),
            ]
        );
        let tier_a = units(false);
        assert_eq!(tier_a[1].0, tier_a[2].0);
    }

    #[test]
    fn the_cast_of_a_slot_tests_alpha_with_an_alpha_test_or_a_blend() {
        assert!(!cast_alpha(false, &key([0; 3], [1, 1, 4])));
        assert!(cast_alpha(false, &key([1, 5, 6], [1, 1, 4])));
        assert!(cast_alpha(true, &key([0; 3], [1, 1, 4])));
    }

    #[test]
    fn the_triangles_of_a_list_and_a_strip() {
        assert_eq!(triangles(4, 36), 12);
        assert_eq!(triangles(5, 6), 4);
        assert_eq!(triangles(5, 1), 0);
        assert_eq!(triangles(1, 6), 0);
    }

    /// The cast pipelines, opaque and alpha, build with no error of the device for the vertex
    /// formats of the table: a pipeline that fails only skips its calls, with a line (verdict 1275
    /// C1). Also with no colour target (a pass of the depth only) and with a depth bias on a
    /// Depth16Unorm map (the PCF map, W874). The null: a format of transformed vertices has no
    /// pipeline. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored cast_pipelines --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn cast_pipelines_build_for_the_vertex_formats_of_the_table() {
        use crate::influences::FVF_INFLUENCES;
        use crate::tangents::FVF_TANGENTS;
        let (mut renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        // (D3DFVF, stride): a position; a normal; coordinate sets; a colour; tangents; a skinned
        // vertex with its list of influences.
        let formats = [
            (0x002, 12),
            (0x012, 24),
            (0x112, 32),
            (0x142, 24),
            (0x152, 36),
            (0x212, 40),
            (0x112 | FVF_TANGENTS, 36),
            (FVF_INFLUENCES | 0x100C | 0x10 | 0x100, 48),
        ];
        let bias = wgpu::DepthBiasState {
            constant: 4,
            slope_scale: 1.1,
            clamp: 0.01,
        };
        let key = |fvf, stride, topology, alpha, unclipped| CastPipelineKey {
            fvf,
            stride,
            topology,
            cull: 1,
            alpha,
            depth: wgpu::TextureFormat::Depth16Unorm,
            bias,
            unclipped,
        };
        // The unclipped depth only where the device has it.
        let unclipped = renderer.device.features().contains(wgpu::Features::DEPTH_CLIP_CONTROL);
        println!("the device has DEPTH_CLIP_CONTROL: {unclipped}");
        for (fvf, stride) in formats {
            for topology in [4, 5] {
                for alpha in [false, true] {
                    for clip in [false, unclipped] {
                        let made = renderer.cast_pipeline(key(fvf, stride, topology, alpha, clip));
                        assert!(
                            made.is_some(),
                            "fvf {fvf:#x}, stride {stride}, topology {topology}, alpha {alpha}, unclipped {clip}"
                        );
                    }
                }
            }
        }
        let transformed = key(0x004 | 0x100, 24, 4, false, false);
        assert!(renderer.cast_pipeline(transformed).is_none());
    }
}
