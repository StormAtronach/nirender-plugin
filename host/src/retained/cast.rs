//! The casts of the table into the cascades of the extension's sun shadow map (W437 step 8.1,
//! [`crate::Replay::cast_table`]).
//!
//! Each cascade takes its casters from the whole table, not from the main view's list: a caster
//! out of view can shade a place in view. A slot casts when its class is one of the cast's, its
//! draw writes depth and does not add, and its bound is inside the cascade's box. A skinned slot
//! casts only within the reach of the shadow map from the camera: the plugin sends the pose of a
//! skinned shape there in each frame, also when the engine does not display it.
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

/// The cast of the slot tests its alpha (`fs_cast_alpha`): its material has an alpha test, or its
/// draw blends. A blend with no alpha test takes the rule of the extension's own casters there.
fn cast_alpha(slot: &Slot, key: &PipelineKey) -> bool {
    slot.alpha_test || key.blend[0] != 0
}

/// A bound within `reach` of `eye`, as the plugin's animation policy tests a node (`reached`).
fn within_reach(bound: &[f32; 4], eye: [f64; 3], reach: f32) -> bool {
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
        crate::replay::multiply64(&from_set, world)
    }

    /// The slots that cast into the cascade of `cast`, as (bucket, alpha, slot), in the order of
    /// their calls: the opaque casts first, then the alpha casts, each by bucket and slot. Only
    /// the alpha casts need the texture group: one change of layout in the pass, and one set of
    /// the group ([`cast_table`]). `room` is the slots of the segment of the records
    /// ([`Slot::fits`]). A slot that would cast but whose cast is off ([`Slot::no_cast`]: the
    /// engine does not draw its shape) is counted in `count` and left out.
    fn cast_order(&self, cast: &TableCast, room: usize, count: &mut CastCount) -> Vec<(u32, bool, u32)> {
        // All in the world of the game: the bounds are the engine's world bounds (also in a
        // relative set, whose rebase moves no bound), so the box's planes and the eye are too.
        let planes = planes_of_product(&cast.view_projection);
        let eye = cast.eye;
        let mut order = Vec::new();
        for (index, (slot, cull)) in self.slots.iter().zip(&self.cull).enumerate() {
            let Some(s) = slot else { continue };
            // The shapes' own passes: a land variant is a view's, not a cast's.
            let taken = cast.classes & (1 << s.class.min(31)) != 0 && s.in_view(false) && s.fits(index as u32, room);
            if !taken || slot_verdict(cull, true, &planes) != Verdict::Drawn {
                continue;
            }
            let key = &self.bucket_table.keys[s.bucket as usize].key;
            if !draw_casts(key) {
                continue;
            }
            let skinned = s.flags & INSTANCE_SKINNED != 0;
            if skinned && !(cast.skinned && within_reach(&s.bound, eye, cast.reach)) {
                continue;
            }
            if s.no_cast {
                count.withheld += 1;
                count.withheld_triangles += s.ranges.iter().map(|&(_, n)| triangles(key.topology, n)).sum::<u64>();
                continue;
            }
            order.push((s.bucket, cast_alpha(s, key), index as u32));
        }
        order.sort_unstable_by_key(|&(bucket, alpha, slot)| (alpha, bucket, slot));
        order
    }
}

/// Casts the table into the extension's pass of one cascade ([`crate::Replay::cast_table`]).
pub(crate) fn cast_table(
    pass: &mut wgpu::RenderPass<'static>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    cast: &TableCast,
) -> CastCount {
    let mut count = CastCount::default();
    if set.by_id.is_empty() {
        return count;
    }
    let order = set.cast_order(cast, renderer.retained_records, &mut count);
    if order.is_empty() {
        return count;
    }
    let Some(scene_slot) = crate::engine::views::take_slot(&mut renderer.scene_slots_used, SCENE_SLOTS) else {
        count.no_slot = true;
        return count;
    };
    renderer.scene_slots_most = renderer.scene_slots_most.max(renderer.scene_slots_used);
    // The cascade's box is the view, in the space of the set as the slots' matrices are;
    // `vs_cast` reads the scale of the value in `pixel.z`.
    let box_in_set = set.set_space(&cast.view_projection);
    let mut scene: SceneData = bytemuck::Zeroable::zeroed();
    scene.view = box_in_set.map(|v| v as f32);
    scene.projection = IDENTITY;
    scene.pixel = [0.0, 0.0, cast.scale, 0.0];
    renderer.write_scene(scene_slot, &scene);

    // The arguments of every call first: they go to the GPU in one write.
    let mut args = Vec::new();
    let mut calls: Vec<(u32, bool, std::ops::Range<usize>)> = Vec::new();
    let mut at = 0;
    while at < order.len() {
        let (bucket, alpha, _) = order[at];
        let topology = set.bucket_table.keys[bucket as usize].key.topology;
        let start = args.len();
        while at < order.len() && order[at].0 == bucket && order[at].1 == alpha {
            let slot = order[at].2;
            at += 1;
            let Some(s) = set.slots[slot as usize].as_ref() else {
                continue;
            };
            let skinned = s.flags & INSTANCE_SKINNED != 0;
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
        if args.len() > start {
            calls.push((bucket, alpha, start..args.len()));
        }
    }
    let (buffer, first) = renderer.cast_args_room(&args);
    count.buckets = calls.len() as u32;

    // What every call shares goes on once in the pass: the cascade's scene, the defaults and the
    // instances. A pipeline and the pools go on only when they change. At each set of a group,
    // wgpu marks each of its textures for its init, and the texture arrays of tier A hold
    // thousands: they go on once, at the first alpha cast. The two cast layouts share the
    // frame's group layout, so the change from the opaque layout to the alpha layout keeps
    // group 0 (`PipelineMaker::cast_layout`).
    pass.set_bind_group(0, &*renderer.frame_group, &[scene_slot * SCENE_SIZE as u32]);
    pass.set_vertex_buffer(1, renderer.defaults.slice(..));
    pass.set_vertex_buffer(2, renderer.instance_buffer.slice(..));
    let tier_c = renderer.tier == crate::request::TextureTier::C;

    let mut bound_pipeline: Option<Rc<wgpu::RenderPipeline>> = None;
    let mut bound_pools: Option<(Rc<wgpu::Buffer>, Rc<wgpu::Buffer>)> = None;
    let mut arrays_bound = false;
    let mut alpha_layout = false;
    for (b, alpha, range) in calls {
        let bucket = &set.buckets[b as usize];
        let key = CastPipelineKey {
            fvf: bucket.key.fvf,
            stride: bucket.key.stride,
            topology: bucket.key.topology,
            cull: bucket.key.cull,
            alpha,
            color: cast.color_format,
            depth: cast.depth_format,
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
        if alpha && tier_c {
            // Tier C: each bucket's own textures of the stages.
            let stages = renderer.stage_group(bucket.textures, bucket.samplers, None);
            pass.set_bind_group(1, &*stages, &[]);
        } else if alpha && !arrays_bound {
            pass.set_bind_group(1, &*renderer.array_group_for(None), &[]);
            arrays_bound = true;
        }
        let same_pools = bound_pools.as_ref().is_some_and(|(vertices, indexes)| {
            Rc::ptr_eq(vertices, &bucket.vertices) && Rc::ptr_eq(indexes, &bucket.indexes)
        });
        if !same_pools {
            pass.set_vertex_buffer(0, bucket.vertices.slice(..));
            pass.set_index_buffer(bucket.indexes.slice(..), wgpu::IndexFormat::Uint16);
            bound_pools = Some((bucket.vertices.clone(), bucket.indexes.clone()));
        }
        if renderer.indirect {
            let offset = ((first + range.start) * ARGS_SIZE) as u64;
            pass.multi_draw_indexed_indirect(&buffer, offset, range.len() as u32);
        } else {
            for a in &args[range] {
                pass.draw_indexed(
                    a.first_index..a.first_index + a.index_count,
                    a.base_vertex,
                    a.first_instance..a.first_instance + 1,
                );
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::super::list_tests::slot;
    use super::*;

    /// A box of the world: x and y from -100 to 100, z from 0 to 1000, with the layout of Direct3D.
    const CASCADE: [f64; 16] = [
        0.01, 0.0, 0.0, 0.0, //
        0.0, 0.01, 0.0, 0.0, //
        0.0, 0.0, 0.001, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];

    fn cast(classes: u32, skinned: bool) -> TableCast {
        TableCast {
            view_projection: CASCADE,
            scale: 32768.0,
            color_format: wgpu::TextureFormat::R16Float,
            depth_format: wgpu::TextureFormat::Depth32Float,
            classes,
            skinned,
            eye: [0.0; 3],
            reach: 4000.0,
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
        }
    }

    const OPAQUE: ([u32; 3], [u32; 3]) = ([0; 3], [1, 1, 4]);

    /// A slot of instance `id` and `class` at `centre`, with the draw of `(blend, depth)`.
    fn put(set: &mut RetainedSet, id: u32, class: u32, centre: [f32; 3], (blend, depth): ([u32; 3], [u32; 3])) -> usize {
        let index = set.slots.len();
        let mut made = slot(id);
        made.class = class;
        made.bound = [centre[0], centre[1], centre[2], 1.0];
        made.bucket = set
            .bucket_table
            .take(BucketKey {
                class,
                key: key(blend, depth),
                stencil: 0,
                vertices: 1,
                indexes: 2,
                textures: [0; STAGES],
                samplers: [[0; 5]; STAGES],
            })
            .0;
        set.slots.push(Some(made));
        set.cull.push(CullEntry::of(set.slots.last().and_then(Option::as_ref)));
        set.by_id.entry(id).or_default().push(index as u32);
        index
    }

    fn skin(set: &mut RetainedSet, index: usize) {
        let s = set.slots[index].as_mut().unwrap();
        s.flags |= INSTANCE_SKINNED;
        s.bones_first = 0;
        set.cull[index] = CullEntry::of(set.slots[index].as_ref());
    }

    fn cast_slots(set: &RetainedSet, cast: &TableCast) -> Vec<u32> {
        let order = set.cast_order(cast, usize::MAX, &mut CastCount::default());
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
        assert_eq!(cast_slots(&set, &cast(OBJECT, true)), [inside as u32, blended as u32]);
        // The class of the land is not in the cast; with it, the land casts.
        assert_eq!(cast_slots(&set, &cast(OBJECT | (1 << scene::CLASS_LANDSCAPE), true)).len(), 3);
        assert!(cast_slots(&set, &cast(0, true)).is_empty());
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
        assert_eq!(cast_slots(&set, &cast(OBJECT, true)), [pass as u32]);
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
            .cast_order(&cast(OBJECT, true), usize::MAX, &mut count)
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
        assert_eq!(cast_slots(&set, &cast(OBJECT, true)), [hidden as u32, shown as u32]);
        assert_eq!(set.cast_off_count(), 0);
    }

    #[test]
    fn a_skinned_slot_casts_only_where_its_pose_is_current() {
        let mut set = RetainedSet::new();
        let near = put(&mut set, 1, scene::CLASS_UNKNOWN, [0.0, 0.0, 500.0], OPAQUE);
        skin(&mut set, near);
        let mut far_cast = cast(ACTOR, true);
        // The camera 4600 units away: the bound's edge at 4599 is past the reach of 4000.
        far_cast.eye = [0.0, 0.0, 5100.0];
        assert_eq!(cast_slots(&set, &cast(ACTOR, true)), [near as u32]);
        assert!(cast_slots(&set, &far_cast).is_empty());
        // A cascade past the reach casts no skinned slot.
        assert!(cast_slots(&set, &cast(ACTOR, false)).is_empty());
        // A skinned slot whose bones did not come casts nothing.
        set.slots[near].as_mut().unwrap().bones_first = NO_BONES;
        set.cull[near] = CullEntry::of(set.slots[near].as_ref());
        assert!(cast_slots(&set, &cast(ACTOR, true)).is_empty());
    }

    #[test]
    fn a_relative_set_casts_by_the_world_bounds() {
        let mut set = RetainedSet::new();
        set.relative = true;
        set.origin = [10000.0, -20000.0, 0.0];
        // A static at the world's (0, 0, 500). Its bound is the engine's world bound in a
        // relative set too: the plugin sends the shape's world bound, and a rebase moves no bound.
        let index = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        assert_eq!(cast_slots(&set, &cast(OBJECT, true)), [index as u32]);
        // The null: the cascade's box moved into the set's space misses the world bound.
        let in_set = planes_of_product(&set.set_space(&CASCADE));
        assert!(
            !super::super::in_view(&set.cull[index].bound, &in_set),
            "the box in the set's space must miss the world bound"
        );
    }

    /// The opaque casts come before the alpha casts, whatever their buckets: one change of
    /// layout in the pass (W866 4.B). The null: the alpha cast has the lower bucket, so an order
    /// by bucket first puts it first.
    #[test]
    fn the_opaque_casts_come_before_the_alpha_casts() {
        let mut set = RetainedSet::new();
        let blended = put(&mut set, 1, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], ([1, 5, 6], [1, 1, 4]));
        let opaque = put(&mut set, 2, scene::CLASS_OBJECT, [0.0, 0.0, 500.0], OPAQUE);
        let buckets = |index: usize| set.slots[index].as_ref().unwrap().bucket;
        assert!(buckets(blended) < buckets(opaque));
        let order = set.cast_order(&cast(OBJECT, true), usize::MAX, &mut CastCount::default());
        assert_eq!(
            order,
            [
                (buckets(opaque), false, opaque as u32),
                (buckets(blended), true, blended as u32)
            ]
        );
    }

    #[test]
    fn the_cast_of_a_slot_tests_alpha_with_an_alpha_test_or_a_blend() {
        let mut plain = slot(1);
        assert!(!cast_alpha(&plain, &key([0; 3], [1, 1, 4])));
        assert!(cast_alpha(&plain, &key([1, 5, 6], [1, 1, 4])));
        plain.alpha_test = true;
        assert!(cast_alpha(&plain, &key([0; 3], [1, 1, 4])));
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
    /// C1). The null: a format of transformed vertices has no pipeline. Needs a GPU:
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
        let key = |fvf, stride, topology, alpha, depth| CastPipelineKey {
            fvf,
            stride,
            topology,
            cull: 1,
            alpha,
            color: wgpu::TextureFormat::R16Float,
            depth,
        };
        for (fvf, stride) in formats {
            for topology in [4, 5] {
                for alpha in [false, true] {
                    for depth in [wgpu::TextureFormat::Depth32Float, wgpu::TextureFormat::Depth24Plus] {
                        let made = renderer.cast_pipeline(key(fvf, stride, topology, alpha, depth));
                        assert!(
                            made.is_some(),
                            "fvf {fvf:#x}, stride {stride}, topology {topology}, alpha {alpha}, {depth:?}"
                        );
                    }
                }
            }
        }
        let transformed = key(0x004 | 0x100, 24, 4, false, wgpu::TextureFormat::Depth32Float);
        assert!(renderer.cast_pipeline(transformed).is_none());
    }
}
