//! The replay of the kept world draws of a frame for an extension ([`Replay`]), and a draw as
//! the player keeps it ([`Draw`]).

use super::*;

/// How the renderer draws the kept world draws of the frame again. See [`Replay`].
pub struct ReplayView {
    /// A change of the world before the view of the game, in the space of the world of the
    /// game and with the layout of Direct3D: a mirror for a reflection. [`None`]: no change.
    pub world: Option<[f64; 16]>,
    /// Another view matrix and not that of the game, for a camera at another place, if a
    /// caller sets one; no caller sets it today. [`None`]: the view of each draw.
    pub view: Option<[f32; 16]>,
    /// Another projection. [`None`]: that of each draw.
    pub projection: Option<[f32; 16]>,
    /// The size of the target of the pass.
    pub target_size: (u32, u32),
    /// The samples for each pixel of the targets of the pass: [`SceneView::samples`] for the
    /// pass of the game, 1 for a texture of the extension.
    pub samples: u32,
    /// True for a mirror: the front side of a triangle is its other side.
    pub flip_cull: bool,
    /// `[a, b, c, d]` in the space of the world of the game: only where
    /// `a * x + b * y + c * z + d >= 0` is drawn.
    pub clip_plane: Option<[f64; 4]>,
    /// Only the draws that write depth and do not blend.
    pub opaque_only: bool,
    /// Only the draws that blend and do not write depth: those that a surface drawn after
    /// them hides, whatever is nearer.
    pub translucent_only: bool,
    /// The depth test is on for each draw (less or equal), whatever the draw has: the sky
    /// of the game has it off, and in a reflection it must stay behind the land.
    pub force_depth_test: bool,
    /// The classes of the game to draw again, one bit for each (MGE_LINK_CLASS_*): the
    /// world draws of a frame have the sky too (classes 1 to 7). [`ReplayView::WORLD`] is
    /// all but the sky.
    pub classes: u32,
}

impl ReplayView {
    /// All classes but the sky (1 to 7) and the glare of the sun (8).
    pub const WORLD: u32 = !(Self::SKY | 1 << stream_records::CLASS_SUN_GLARE);
    /// The sky's classes but the glare of the sun: 1 to 7 (`CLASS_SKY_FIRST` to `CLASS_SKY_OTHER`).
    pub const SKY: u32 = (2 << stream_records::CLASS_SKY_OTHER) - (1 << stream_records::CLASS_SKY_FIRST);
}

/// Draws the world draws of the frame again: those of the game in its world scene, its
/// scene of sorted draws and its scene of the water, into the back buffer, with the sky and
/// without the water plane of the game. The pass must have a colour target and a depth
/// target with the formats of [`SceneView`].
pub trait Replay {
    fn replay(&mut self, pass: &mut wgpu::RenderPass<'static>, view: &ReplayView);
    /// The number of kept draws.
    fn count(&self) -> usize;
    /// Call it before each draw of the extension into the scene that blends, with the blend state
    /// of its pipeline (the whole state: the clamp judges its operation and the factors of the
    /// colour and of the alpha) and its box in the pixels of the scene (`[left, top, right,
    /// bottom]`; [`None`]: the viewport). The player clamps the scene there when the draw reads
    /// values above 1 (`crate::scene_clamp`, W766). It can draw into `pass`: the caller then
    /// sets its pipeline, its groups, its stencil reference and its scissor again. The viewport is
    /// the stream's.
    fn scene_blend(&mut self, _pass: &mut wgpu::RenderPass<'static>, _blend: wgpu::BlendState, _pixels: Option<[u32; 4]>) {}

    /// Casts the table's instances into a cascade of the extension's sun shadow map (W437): see
    /// [`TableCast`]. The pass is the extension's cast pass of the cascade. The default casts
    /// nothing.
    fn cast_table(&mut self, _pass: &mut wgpu::RenderPass<'static>, _cast: &TableCast) -> CastCount {
        CastCount::default()
    }

    /// Casts the table into several views of one pass, each into its own rectangle of the target
    /// (x, y, width, height): the faces of a lamp. One pass with six views costs much less than six
    /// passes: wgpu checks all bound resources for each pass. The views have one depth format and
    /// one kind of view (all of a lamp, or none). The default casts nothing.
    fn cast_table_views(&mut self, _pass: &mut wgpu::RenderPass<'static>, _views: &[(TableCast, [u32; 4])]) -> CastCount {
        CastCount::default()
    }

    /// A number for each lamp that changes when a shape of `classes` in its light moves, comes or
    /// goes: the lamp's map must then be drawn again. A person in the light changes it in each
    /// frame. The shapes that it finds are kept for the casts of these lamps in the same frame
    /// ([`TableCast::lamp`]), so that the six faces of a lamp do not walk the table again.
    fn lamp_casters(&mut self, lamps: &[Lamp], _classes: u32) -> Vec<u64> {
        vec![0; lamps.len()]
    }
}

/// One cast of the table into a cascade of the extension's sun shadow map ([`Replay::cast_table`]).
///
/// An instance casts when its class is in `classes`, its draw writes depth and does not add, and its
/// bound is inside the cascade's box, or up to `toward_sun` past it toward the sun. An actor (a
/// skinned instance, or one of class 0: the characters with their rigid parts, and the loose
/// objects) casts only within `actor_distance` of `eye`: there the plugin sends the pose of each
/// skinned instance whose shadow can be in the view.
#[derive(Clone, Copy, Debug)]
pub struct TableCast {
    /// The cascade's matrix from the world of the game to its clip space, with the layout of
    /// Direct3D: an orthographic box, depth 0 to 1 from the sun.
    pub view_projection: [f64; 16],
    /// The format of the pass's depth target. The pass has the depth only: a cast writes no
    /// colour.
    pub depth_format: wgpu::TextureFormat,
    /// The depth of the casts is not clipped (`wgpu::Features::DEPTH_CLIP_CONTROL`, which the
    /// device must have): a caster nearer to the sun than the near plane gets the depth 0 in
    /// each of its pixels. Without it such a caster is clipped.
    pub unclipped_depth: bool,
    /// How far past the box toward the sun a caster still casts, in units of the world: the
    /// length of the shadows that the cull keeps. For the unclipped depth; 0 is the box alone.
    pub toward_sun: f32,
    /// The depth bias of the casts (constant, slope scale and clamp), as the extension's own
    /// casters have it.
    pub depth_bias: wgpu::DepthBiasState,
    /// The classes that cast, one bit for each (MGE_LINK_CLASS_*).
    pub classes: u32,
    /// The camera in the world of the game, and how far from it the actors cast; 0: none casts.
    pub eye: [f64; 3],
    pub actor_distance: f32,
    /// The index of the cascade, for the line of each cast (`MGE_XE_CAST_FRAMES`).
    pub cascade: u32,
    /// The cast of a lamp: a view in perspective from it. The casts then have no face cull, so
    /// that a wall with one side stops the light from both, and the lamp's own object does not cast
    /// ([`Lamp::owner`]).
    pub lamp: Option<Lamp>,
}

/// A lamp whose light the table's shapes stop ([`TableCast::lamp`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    /// Its place in the world of the game, and how far its light goes.
    pub place: [f64; 3],
    pub reach: f32,
    /// The number of the object that holds the lamp, 0 for none: its lantern, or the person who
    /// carries it. The shapes of this object do not cast.
    pub owner: u32,
}

impl Lamp {
    /// The shape of the object `owner` is part of the lamp's own object.
    pub(crate) fn owns(&self, owner: u32) -> bool {
        owner != 0 && owner == self.owner
    }

    /// The light meets the bound.
    pub(crate) fn reaches(&self, bound: &[f32; 4]) -> bool {
        self.distance(bound) <= self.reach as f64 + bound[3] as f64
    }

    fn distance(&self, bound: &[f32; 4]) -> f64 {
        (0..3).map(|i| (bound[i] as f64 - self.place[i]).powi(2)).sum::<f64>().sqrt()
    }
}

/// What one cast drew ([`Replay::cast_table`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CastCount {
    /// The slots that cast, their calls, and their triangles. A call draws a cast group (W866
    /// 4.1), or for an alpha cast of tier C, a bucket.
    pub casters: u32,
    pub calls: u32,
    pub triangles: u64,
    /// The skinned slots among them, and their triangles.
    pub skinned: u32,
    pub skinned_triangles: u64,
    /// The slots of class 0 (the characters and the loose objects) and of class 12 (the objects),
    /// for the log line of the first cast after a change of the switches.
    pub characters: u32,
    pub objects: u32,
    /// The slots of class 0 that are not skinned: the loose objects that `cast_characters`
    /// switches with the characters (verdict 1256 N2).
    pub loose: u32,
    /// The cast did not draw: no scene slot was free (verdict 1256 N3).
    pub no_slot: bool,
    /// The slots that would cast but whose cast is off (`tag::INSTANCE_CAST`: the engine does
    /// not draw their shapes; W437 8.1, D1438), and their triangles.
    pub withheld: u32,
    pub withheld_triangles: u64,
    /// The flushes of the group of the texture arrays in the cast (tier A; W866 4.B, verdicts 1275
    /// C2 and f2 K1): our own count of the changes into an alpha pipeline from no pipeline or from
    /// an opaque one, the first included. wgpu flushes the group at each of them, also with no new
    /// set of it. With the opaque casts first: 1 for a cast with an alpha cast, else 0.
    pub array_binds: u32,
}

/// One draw of the game, ready for the pass.
#[derive(Clone)]
pub(crate) struct Draw {
    /// The class of the object of the draw: MGE_LINK_CLASS_*.
    pub(crate) class: u32,
    /// A draw of the world of the game into the back buffer: one of the draws of [`Replay`].
    pub(crate) world: bool,
    pub(crate) key: PipelineKey,
    pub(crate) stencil_reference: u32,
    pub(crate) data: DrawData,
    /// The origin that the world matrices of the draw are relative to, or [`None`].
    pub(crate) origin: Option<[f64; 3]>,
    pub(crate) vertices: Rc<wgpu::Buffer>,
    pub(crate) indexes: Rc<wgpu::Buffer>,
    /// The handles of the textures of the stages, as the stream has them: the order of the
    /// opaque draws first (`MGE_XE_ORDER=opaque`) uses these and not the addresses of the
    /// buffers, so a replay of a capture gives the same order in each build.
    pub(crate) texture_handles: [u32; STAGES],
    /// The sampler state of each stage with a texture (0 for the others): tier C makes the
    /// group of the draw from the handles and these (`Renderer::stage_group`).
    pub(crate) sampler_values: [[u32; 5]; STAGES],
    /// The draw's sphere in the space where the shader sums its vertices (the space of its
    /// `data.view`, which the box applies), for the box of the clamp of the scene
    /// ([`crate::scene_clamp`]): made for a blend that the clamp needs; else [`None`].
    pub(crate) blend_sphere: Option<crate::bound::Sphere>,
    /// The first index in the index buffer and the number of indexes, and the base vertex.
    pub(crate) range: (u32, u32),
    pub(crate) base_vertex: i32,
    /// The instances: the first in the instance buffer of the frame and the number. A draw of
    /// its own has one, with its world matrix in its record.
    pub(crate) instances: (u32, u32),
    /// The group of the view whose fog range the draw takes ([`fog_view`]), or [`None`] for a
    /// draw that keeps the range of its record.
    pub(crate) fog_view: Option<usize>,
}

/// The group of the open view whose fog range a draw takes. The view is of another camera and
/// goes into a rendered texture ([`engine::views::Group::other_in_texture`]). The table draws
/// some shapes of the view and the engine's path draws the others, and one range keeps the
/// fog of the two equal. [`None`] for a draw of the sky or of the game's water plane, and for a
/// draw with no fog or with a fog of its own.
pub(crate) fn fog_view(
    views: &engine::views::Views,
    in_target: bool,
    class: u32,
    derived: &material::Derived,
    shape_fog: Option<[u32; 4]>,
) -> Option<usize> {
    let group = views.open().filter(|_| in_target)?;
    let in_view = views.group(group)?.other_in_texture;
    let of_world = scene::world_class(class);
    let scene_fog = derived.fog && shape_fog.is_some() && derived.own_fog.is_none();
    (in_view && of_world && scene_fog).then_some(group)
}

/// The record of a draw with the fog range of its view. As in the table, the fog is then by the
/// distance from the camera. [`None`] with no range: the draw keeps its own record.
pub(crate) fn record_with_range(data: &DrawData, range: Option<(f32, f32)>) -> Option<DrawData> {
    let (start, end) = range?;
    let mut data = *data;
    data.fog[0] = start;
    data.fog[1] = end;
    data.fog[3] = 1.0;
    Some(data)
}

impl Draw {
    /// The draw blends and writes no depth: a surface drawn after it hides it.
    pub(crate) fn translucent(&self) -> bool {
        self.key.translucent()
    }
}

/// The kept draws with the renderer, for [`Replay`].
pub(crate) struct Replayer<'a> {
    pub(crate) renderer: &'a mut Renderer,
    /// The colour target of the pass ([`PipelineKey::target`]): that of the call's scene.
    pub(crate) target: u32,
    pub(crate) kept: &'a [Rc<Draw>],
    /// The instances of the frame: the world matrices of the kept draws' instances.
    pub(crate) instances: &'a [Instance],
    /// The clamp of the scene in a pass on the game's targets ([`Replay::scene_blend`]), else
    /// [`None`].
    pub(crate) clamp: Option<crate::scene_clamp::ClampSplit<'a>>,
    /// The table, for [`Replay::cast_table`]: only at the extension's call before the world,
    /// where the shadow map is drawn. [`None`] at the other calls.
    pub(crate) table: Option<&'a mut crate::retained::RetainedSet>,
}

/// A plane in the space of the world of the game, in the space of a draw whose world is
/// relative to `origin`.
pub(crate) fn plane_of_draw(plane: [f64; 4], origin: Option<[f64; 3]>) -> [f32; 4] {
    let origin = origin.unwrap_or([0.0; 3]);
    let d = plane[3] + plane[0] * origin[0] + plane[1] * origin[1] + plane[2] * origin[2];
    [plane[0] as f32, plane[1] as f32, plane[2] as f32, d as f32]
}

impl Replay for Replayer<'_> {
    fn count(&self) -> usize {
        self.kept.len()
    }

    fn scene_blend(&mut self, pass: &mut wgpu::RenderPass<'static>, blend: wgpu::BlendState, pixels: Option<[u32; 4]>) {
        if let Some(clamp) = self.clamp.as_mut() {
            clamp.before(self.renderer, pass, Some(blend), pixels);
        }
    }

    fn cast_table(&mut self, pass: &mut wgpu::RenderPass<'static>, cast: &TableCast) -> CastCount {
        match self.table.as_deref_mut() {
            Some(set) => crate::retained::cast_table(pass, self.renderer, set, cast),
            None => CastCount::default(),
        }
    }

    fn cast_table_views(&mut self, pass: &mut wgpu::RenderPass<'static>, views: &[(TableCast, [u32; 4])]) -> CastCount {
        match self.table.as_deref_mut() {
            Some(set) => crate::retained::cast_table_views(pass, self.renderer, set, views),
            None => CastCount::default(),
        }
    }

    fn lamp_casters(&mut self, lamps: &[Lamp], classes: u32) -> Vec<u64> {
        match self.table.as_deref_mut() {
            Some(set) => set.lamp_casters(lamps, classes, self.renderer.counts.frames as u64),
            None => vec![0; lamps.len()],
        }
    }

    fn replay(&mut self, pass: &mut wgpu::RenderPass<'static>, view: &ReplayView) {
        let mut bound = BoundGroups::default();
        let mut arrays_bound = false;
        let mut stages_bound: Option<Rc<wgpu::BindGroup>> = None;
        for kept in self.kept {
            if view.classes & (1 << kept.class.min(31)) == 0
                || (view.opaque_only && (kept.key.blend[0] != 0 || kept.key.depth[1] == 0))
                || (view.translucent_only && !kept.translucent())
            {
                continue;
            }
            let mut data = kept.data;
            let origin = kept.origin.unwrap_or([0.0; 3]);
            // The clusters are those of the view of the world: not for another view.
            data.light_range[3] &= !(crate::draw_bits::CLUSTER_LIGHTS_BIT | crate::WORLD_LIGHTS_BIT);
            if let Some(matrix) = view.view {
                data.view = matrix;
            }
            if let Some(world) = view.world {
                // The change is in the space of the world of the game. The world of the draw
                // can be relative to an origin: to that space, the change, and back.
                let mut to = [0.0f64; 16];
                let mut from = [0.0f64; 16];
                for i in 0..4 {
                    to[i * 5] = 1.0;
                    from[i * 5] = 1.0;
                }
                for axis in 0..3 {
                    to[12 + axis] = origin[axis];
                    from[12 + axis] = -origin[axis];
                }
                let change = crate::matrix::multiply64(&crate::matrix::multiply64(&to, &world), &from);
                let old: [f64; 16] = data.view.map(|v| v as f64);
                data.view = crate::matrix::multiply64(&change, &old).map(|v| v as f32);
            }
            if let Some(projection) = view.projection {
                data.projection = crate::depth::gpu_projection(&projection);
            }
            data.pixel = [
                1.0 / view.target_size.0.max(1) as f32,
                -1.0 / view.target_size.1.max(1) as f32,
                0.0,
                0.0,
            ];
            let mut key = kept.key;
            if let Some(plane) = view.clip_plane {
                data.clip_plane = plane_of_draw(plane, kept.origin);
                // The plane is a fact of the stage key: the draw takes the key of its record.
                key.stages = self.renderer.stage_shaders.id_with_plane(&data, true);
            }
            key.samples = view.samples;
            key.target = self.target;
            if view.force_depth_test {
                // D3DCMP_LESSEQUAL is 4.
                key.depth = [1, key.depth[1], 4];
            }
            if view.flip_cull {
                // D3DCULL_CW is 2 and D3DCULL_CCW is 3.
                key.cull = match key.cull {
                    2 => 3,
                    3 => 2,
                    other => other,
                };
            }
            let Some(pipeline) = self.renderer.pipeline(key) else {
                continue;
            };
            let (start, n) = (kept.instances.0 as usize, kept.instances.1 as usize);
            let Some(first_instance) = self.renderer.copy_of_draw(&data, &self.instances[start..start + n]) else {
                continue;
            };
            self.renderer.counts.draw_copies[1] += 1;
            self.renderer.counts.draw_copy_instances += n as u64;
            pass.set_pipeline(&pipeline);
            pass.set_stencil_reference(kept.stencil_reference);
            bound.set(pass, 0, &self.renderer.frame_group);
            // The pass of the extension draws into a texture of its own, not into a texture of
            // the game: no target to hide.
            if self.renderer.tier == crate::request::TextureTier::C {
                let group = self.renderer.stage_group(kept.texture_handles, kept.sampler_values, None);
                if !stages_bound.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, &group)) {
                    pass.set_bind_group(1, &*group, &[]);
                    stages_bound = Some(group);
                }
            } else if !arrays_bound {
                let group = self.renderer.array_group_for(None);
                pass.set_bind_group(1, &*group, &[]);
                arrays_bound = true;
            }
            pass.set_vertex_buffer(0, kept.vertices.slice(..));
            pass.set_vertex_buffer(1, self.renderer.defaults.slice(..));
            pass.set_vertex_buffer(2, self.renderer.instance_buffer.slice(..));
            let (first, count) = kept.range;
            let instances = first_instance..first_instance + kept.instances.1;
            pass.set_index_buffer(kept.indexes.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(first..first + count, kept.base_vertex, instances);
            self.renderer.counts.replayed += 1;
        }
    }
}

#[cfg(test)]
mod fog_tests {
    use super::*;
    use crate::engine::scene::{
        CLASS_WATER_PLANE, SCENE_FIRST_PERSON, SCENE_OTHER, SCENE_SHADOW_CASTERS, SCENE_SORTED_ALPHA, SCENE_UI, SCENE_WATER,
        SCENE_WORLD,
    };
    use crate::engine::views::Views;

    /// The views with one open scene, and whether its group says that it is of another camera into
    /// a texture. `None` when the scene has no group.
    fn scene_of(kind: u32, in_target: bool) -> (Views, Option<bool>) {
        let mut views = Views::default();
        views.scene_begin(kind, in_target, false);
        let flag = views.open().map(|group| views.group(group).unwrap().other_in_texture);
        (views, flag)
    }

    fn with_fog() -> material::Derived {
        material::Derived {
            fog: true,
            ..Default::default()
        }
    }

    #[test]
    fn only_a_draw_with_the_fog_of_a_scene_of_another_camera_into_a_texture_takes_the_range_of_its_view() {
        let fog = Some([0; 4]);
        let (mut views, flag) = scene_of(SCENE_OTHER, true);
        assert_eq!(flag, Some(true));
        assert_eq!(fog_view(&views, true, 0, &with_fog(), fog), Some(0));
        // Each condition that is not met: the target, the class, the fog.
        assert_eq!(fog_view(&views, false, 0, &with_fog(), fog), None);
        assert!(scene::sky_class(1));
        assert_eq!(fog_view(&views, true, 1, &with_fog(), fog), None);
        assert_eq!(fog_view(&views, true, CLASS_WATER_PLANE, &with_fog(), fog), None);
        assert_eq!(fog_view(&views, true, 0, &material::Derived::default(), fog), None);
        assert_eq!(fog_view(&views, true, 0, &with_fog(), None), None);
        let own = material::Derived {
            own_fog: Some((0, 1.0, 2.0)),
            ..with_fog()
        };
        assert_eq!(fog_view(&views, true, 0, &own, fog), None);
        // No scene is open.
        views.scene_end();
        assert_eq!(fog_view(&views, true, 0, &with_fog(), fog), None);
        // The same camera into the back buffer, and each other kind of scene into a texture.
        let (views, flag) = scene_of(SCENE_OTHER, false);
        assert_eq!(flag, Some(false));
        assert_eq!(fog_view(&views, true, 0, &with_fog(), fog), None);
        for kind in [
            SCENE_WORLD,
            SCENE_SORTED_ALPHA,
            SCENE_WATER,
            SCENE_SHADOW_CASTERS,
            SCENE_FIRST_PERSON,
            SCENE_UI,
        ] {
            let (views, flag) = scene_of(kind, true);
            assert_eq!(flag, Some(false), "kind {kind}");
            assert_eq!(fog_view(&views, true, 0, &with_fog(), fog), None, "kind {kind}");
        }
        // The world camera on another root has the kind SCENE_OTHER too.
        let mut views = Views::default();
        views.scene_begin(SCENE_OTHER, true, true);
        let group = views.open().unwrap();
        assert!(!views.group(group).unwrap().other_in_texture);
        assert_eq!(fog_view(&views, true, 0, &with_fog(), fog), None);
    }

    #[test]
    fn the_range_of_a_view_changes_only_the_range_of_the_record() {
        let mut data: DrawData = bytemuck::Zeroable::zeroed();
        for (at, byte) in bytemuck::bytes_of_mut(&mut data).iter_mut().enumerate() {
            *byte = (at % 63) as u8 + 1;
        }
        assert!(record_with_range(&data, None).is_none());
        let mut changed = record_with_range(&data, Some((300.0, 400.0))).unwrap();
        assert_eq!(changed.fog, [300.0, 400.0, data.fog[2], 1.0]);
        // With the fog put back, each byte is the same.
        changed.fog = data.fog;
        assert!(bytemuck::bytes_of(&changed) == bytemuck::bytes_of(&data));
    }

    #[test]
    fn a_view_keeps_the_first_range_until_the_next_frame() {
        let (mut views, _) = scene_of(SCENE_OTHER, true);
        let choose = |views: &mut Views, range| views.group_mut(0).unwrap().choose_fog_range(range);
        assert_eq!(choose(&mut views, Some((1.0, 2.0))), Some((1.0, 2.0)));
        assert_eq!(choose(&mut views, Some((3.0, 4.0))), Some((1.0, 2.0)));
        assert_eq!(choose(&mut views, None), Some((1.0, 2.0)));
        // A new frame has a new group, which chooses again. No range is a choice too.
        views.frame_start();
        assert!(views.scene_begin(SCENE_OTHER, true, false));
        assert_eq!(choose(&mut views, None), None);
        assert_eq!(choose(&mut views, Some((3.0, 4.0))), None);
    }
}
