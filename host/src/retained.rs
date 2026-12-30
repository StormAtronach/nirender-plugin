//! The retained instances of the plugin drawn from a table of the helper. An `INSTANCE`
//! record with the flag 0x100 goes into the table: its world matrix and
//! its bound, and the record of its draw ([`DrawData`]) made once from its material and its
//! geometry, in a segment of the record buffer and of the instance buffer of the frame
//! that stays from frame to frame. The plugin then sends no draw for it: a change of its
//! lights (`INSTANCE_LIGHTS`), of its values (the `INSTANCE` record again) or its end
//! (`INSTANCE_DELETE`).
//!
//! At the start of the world of a frame, the helper draws the instances that the engine
//! displayed in the main view (its list, `INSTANCE_SHOWN`) with one indirect call for each
//! bucket (the instances with one pipeline, one stencil reference, one pair of pool buffers,
//! and, without the arrays of the frame, one set of textures). The engine culled them, so the
//! main view tests no planes. The replays of the game's draws (the water's mirror of MGE XE,
//! and the second half of the water-plane split, `Player::replay_blended`) do not draw the
//! table: the mirror asks for the sky, and a sky instance draws at its place and never enters
//! the table. The table's blends follow the water-plane split with scene slots of their own
//! ([`SplitSlot`], `Player::split_slots`): on the far side before the water's call and on the
//! camera's side after it, as the engine path's blends do (W746).
//! The values of the view (its matrices, the fog, the ambient light, the pixel step, the
//! clip plane) are in a `Scene` uniform with a dynamic offset: the record of a retained
//! instance has the flag 4 in `light_range.w`, and the shader takes those values from the
//! scene instead of the record. The lights of an instance are indexes into a table of the
//! lights the retained instances use (flag 8): a light that changes is written once.

use super::*;
use crate::data::DrawPart;
use crate::draw_bits::MOVING_BIT;
use crate::engine::views::SavedPlace;
use crate::objects::Create;
use crate::player::{HeldGeometry, HeldPlace, SplitSlot, SPLIT_FAR};

mod cast;
pub(crate) use cast::cast_table;

/// The size of a `Scene` uniform, the step of the dynamic offset (a multiple of the
/// alignment of a uniform offset, 256).
pub const SCENE_SIZE: usize = 512;
/// The scenes a frame can have: the world, and the views of their own.
pub const SCENE_SLOTS: usize = 32;
/// The slots of the table that the records and the instances have room for at first
/// ([`crate::data::records_at_first`]). The first outdoor frame has about 5000.
pub const RETAINED_AT_FIRST: usize = 8192;
pub const LIGHT_INDEXES_AT_FIRST: usize = 8192;
pub const RETAINED_LIGHTS_AT_FIRST: usize = 1024;
/// The flags of an instance record (`stream_records::instance` and `shape`): the helper draws
/// the instance from its table; the instance is skinned (its world is the identity, and its
/// bones come in `INSTANCE_BONES` records, [`RetainedSet::set_bones`]); the engine's sorter
/// takes the shape.
pub use crate::stream_records::instance::BLOCK as INSTANCE_BLOCK;
use crate::stream_records::instance::SORTED_BLEND as INSTANCE_SORTED_BLEND;
use crate::stream_records::shape::SKINNED as INSTANCE_SKINNED;
use crate::table_order::DepthRole;
/// The bytes of one bone of an `INSTANCE_BONES` record: the matrix of the rotation and the
/// scale (9 floats, by columns) and the exact translation in the world (3 doubles).
pub const BONE_BYTES: usize = 9 * 4 + 3 * 8;
/// A bone as its record gives it: the matrix of the rotation and the scale, and the exact
/// translation.
pub(crate) type Bone = ([f32; 9], [f64; 3]);
/// The room of the bones of the skinned instances at first, in matrices.
pub const RETAINED_BONES_AT_FIRST: usize = 1024;
/// The unchanged instance entries between two changed ones that one write of
/// `retained_upload` still takes: fewer writes for a few more bytes.
const RUN_GAP: usize = 4;
/// The first bone of a slot whose bones have not come yet: the slot is not drawn.
const NO_BONES: u32 = u32::MAX;

/// The first bone of a slot of an instance with `count` bones at `first`. The list of a shape
/// that the game skins in software names one matrix more than the bones of the skin, the place
/// of the shape. MWSE's flag lives on the data that the clones share, so a change of the flag
/// makes the slots of a clone again before the clone's next display sends that matrix. Until
/// then the slot is not drawn: the list would read a bone of another instance.
fn slot_bones(first: u32, count: u32, needed: u32) -> u32 {
    if count >= needed {
        first
    } else {
        NO_BONES
    }
}

/// The instance is skinned: its bones place it.
pub(crate) fn skinned(r: &Retained) -> bool {
    r.flags & INSTANCE_SKINNED != 0
}

/// The two poses have the same number of bones, and each bone is the same to the bit.
fn same_bones(a: &[Bone], b: &[Bone]) -> bool {
    let bits = |(rotation, exact): &Bone| (rotation.map(f32::to_bits), exact.map(f64::to_bits));
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| bits(a) == bits(b))
}

/// The instance is rigid in both records, and its rotation or its exact translation changed in
/// its bits.
fn rigid_moved(shown: &Retained, now: &Retained) -> bool {
    let place = |r: &Retained| (r.rotation.map(f32::to_bits), r.exact_translation().map(f64::to_bits));
    !skinned(shown) && !skinned(now) && place(shown) != place(now)
}

/// The bits of `light_range.w` of the record of a retained instance: the world matrix from
/// the instance, the values of the view from the scene, the lights through the indexes.
const RETAINED_RECORD_BITS: u32 =
    crate::draw_bits::INSTANCE_WORLD_BIT | crate::draw_bits::FROM_SCENE_BIT | crate::draw_bits::RETAINED_LIGHTS_BIT;

/// [`crate::draw_bits::INSTANCE_WORLD_BIT`] (2) of every retained record: the shader reads the world matrix of a retained draw from
/// its instance, never from `Draw.world[0]` (`shader.wgsl`, `vs` and `cast_world_position`).
/// [`RetainedSet::rebase`] leans on this, so it does not write the place of every slot through
/// the record; a retained record without the bit would draw at a stale place after a rebase.
/// A held draw is the one reader of the record's matrix outside the shader: it takes the
/// slot's matrix instead ([`Slot::held_record`]).
const _: () = assert!(RETAINED_RECORD_BITS & crate::draw_bits::INSTANCE_WORLD_BIT != 0);

/// The colour of the sphere of a light with an end in the line source `lights`: yellow.
pub(crate) const LIGHT_WITH_END: [u8; 4] = [255, 220, 0, 255];
/// The colour of the sphere of a light with no end in the line source `lights`: cyan.
pub(crate) const LIGHT_WITH_NO_END: [u8; 4] = [0, 230, 255, 255];
/// The most spheres of the line source `bounds` in a frame (98,304 segments).
pub(crate) const BOUNDS_MOST: usize = 2_048;
/// The colours of the spheres of the line source `bounds`, by the kind of draw: a plain draw
/// magenta, a blend that the engine sorts orange, a skinned draw blue.
pub(crate) const BOUND_PLAIN: [u8; 4] = [255, 0, 255, 255];
pub(crate) const BOUND_BLEND: [u8; 4] = [255, 128, 0, 255];
pub(crate) const BOUND_SKINNED: [u8; 4] = [64, 128, 255, 255];

/// The values of a view for the retained draws: `Scene` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SceneData {
    pub view: [f32; 16],
    pub projection: [f32; 16],
    pub fog_color: [f32; 4],
    pub fog: [f32; 4],
    pub scene_ambient: [f32; 4],
    pub pixel: [f32; 4],
    pub clip_plane: [f32; 4],
    /// The sun of the view for the shade of the extension, and the bits of `counts.w` the
    /// extension sets for a draw of the frame ([`Extension::shade`]).
    pub extension5: [f32; 4],
    pub extension7: [f32; 4],
    pub counts: [[u32; 4]; 2],
    /// The origin of the set in the world: the positions of its draws are relative to it.
    pub origin: [f32; 4],
    /// What the extension's shade makes of an ambient light ([`TableShade::ambient_scale`]),
    /// so each retained draw's own ambient ([`DrawData::scene_ambient`], from the instance's
    /// lights record) is scaled as the scene's is.
    pub ambient_scale: [f32; 4],
    /// x: 1 when the view takes the point lights of the world from the clusters (the main
    /// view, `MGE_XE_LIGHTS=world`); a view of its own keeps the lights of the draw.
    pub world_lights: [u32; 4],
    /// The distant land for the blends past the far plane ([`Renderer::far_land`]); zero in a
    /// view of its own, which has no such depth.
    pub far_land: [f32; 4],
    pub padding: [u32; 44],
}
const _: () = assert!(core::mem::size_of::<SceneData>() == SCENE_SIZE);

/// The buffers of the retained draws: the scenes, the light indexes, the lights.
pub fn scene_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.counted_buffer(&wgpu::BufferDescriptor {
        label: Some("scenes"),
        size: (SCENE_SLOTS * SCENE_SIZE) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub fn light_index_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    storage_buffer(device, "retained light indexes", count, 4)
}

/// The bytes of an entry of the table's texture effects: a texture matrix.
const EFFECT_ENTRY_BYTES: u64 = 64;
/// The room of the entries at first.
pub const EFFECT_ENTRIES_AT_FIRST: usize = 64;

pub fn effect_entry_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    storage_buffer(device, "texture effects", count, EFFECT_ENTRY_BYTES as usize)
}

pub fn retained_light_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    storage_buffer(device, "retained lights", count, core::mem::size_of::<LightData>())
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct BucketKey {
    class: u32,
    key: PipelineKey,
    stencil: u32,
    vertices: usize,
    indexes: usize,
    textures: [u32; STAGES],
    samplers: [[u32; 5]; STAGES],
}

struct Bucket {
    /// The class of the object of the instances (MGE_LINK_CLASS_*): a view draws the
    /// classes it has.
    class: u32,
    key: PipelineKey,
    stencil: u32,
    vertices: Rc<wgpu::Buffer>,
    indexes: Rc<wgpu::Buffer>,
    /// The texture handle and the sampler state of each stage, as in its key: tier C binds
    /// their group before each call of the bucket (`Renderer::stage_group`).
    textures: [u32; STAGES],
    samplers: [[u32; 5]; STAGES],
}

/// What the casts of the slots of a cast group share (W866 4.1): one cast pipeline and one pair
/// of pools, so that a cascade pass draws a group with one call ([`cast::cast_table`]). The
/// textures are not in the key: tier A's alpha casts read the texture arrays, the same for all.
/// The blend is not in it either: a cast writes depth and does not blend.
#[derive(Clone, PartialEq, Eq, Hash)]
struct CastGroupKey {
    fvf: u32,
    stride: u32,
    topology: u32,
    cull: u32,
    /// The cast tests alpha ([`cast::cast_alpha`]).
    alpha: bool,
    vertices: usize,
    indexes: usize,
}

impl CastGroupKey {
    fn of(key: &PipelineKey, alpha: bool, vertices: usize, indexes: usize) -> CastGroupKey {
        CastGroupKey {
            fvf: key.fvf,
            stride: key.stride,
            topology: key.topology,
            cull: key.cull,
            alpha,
            vertices,
            indexes,
        }
    }
}

struct CastGroup {
    key: CastGroupKey,
    vertices: Rc<wgpu::Buffer>,
    indexes: Rc<wgpu::Buffer>,
}

/// The index of each bucket by its key, and the number of slots that name it: a slot takes a
/// use when it is made (`retained_insert`) and gives it back when it goes
/// ([`RetainedSet::remove`]). An index whose last use went keeps its key until the next frame
/// starts ([`BucketTable::frame_start`]), and only then can a new key take it: an entry of a
/// view's order (`order`, a run's entries) holds a bucket index until the end of its frame. A key
/// that comes again in the frame keeps its index.
struct BucketTable<K> {
    index_of: HashMap<K, u32>,
    /// The key and the number of uses of each index.
    keys: Vec<K>,
    uses: Vec<u32>,
    /// The indexes with uses, for the report.
    in_use: u32,
    /// The indexes whose uses went to 0 in this frame, and those a new key can take.
    unused: Vec<u32>,
    free: Vec<u32>,
}

impl<K: Clone + Eq + std::hash::Hash> BucketTable<K> {
    fn new() -> BucketTable<K> {
        BucketTable {
            index_of: HashMap::new(),
            keys: Vec::new(),
            uses: Vec::new(),
            in_use: 0,
            unused: Vec::new(),
            free: Vec::new(),
        }
    }

    /// Takes a use of the index of `key`. True when the index is new to the key: the caller
    /// then puts the key's bucket at the index, at the end of the list or over a free one.
    fn take(&mut self, key: K) -> (u32, bool) {
        if let Some(&index) = self.index_of.get(&key) {
            let uses = &mut self.uses[index as usize];
            if *uses == 0 {
                self.in_use += 1;
            }
            *uses += 1;
            return (index, false);
        }
        let index = match self.free.pop() {
            Some(index) => {
                self.keys[index as usize] = key.clone();
                self.uses[index as usize] = 1;
                index
            }
            None => {
                self.keys.push(key.clone());
                self.uses.push(1);
                (self.keys.len() - 1) as u32
            }
        };
        self.index_of.insert(key, index);
        self.in_use += 1;
        (index, true)
    }

    /// Gives a use of the index back.
    fn give(&mut self, index: u32) {
        let uses = &mut self.uses[index as usize];
        debug_assert!(*uses > 0, "a bucket use given back twice");
        *uses -= 1;
        if *uses == 0 {
            self.in_use -= 1;
            self.unused.push(index);
        }
    }

    /// At the start of a frame: the indexes that still have no use lose their key and go to
    /// the free list. An index can be in `unused` twice (its uses went to 0, came back and
    /// went again): the map tells whether its key is still there.
    fn frame_start(&mut self) {
        for index in self.unused.drain(..) {
            let key = &self.keys[index as usize];
            if self.uses[index as usize] == 0 && self.index_of.get(key) == Some(&index) {
                self.index_of.remove(key);
                self.free.push(index);
            }
        }
    }

    /// The indexes of the list: those in use, those without use, and the free ones.
    fn places(&self) -> usize {
        self.keys.len()
    }
}

/// The textures that a slot can pin ([`Slot::pinned`]): one for each stage, and the two PBR maps.
const PINNED: usize = STAGES + 2;

/// The pinned slots of a slot for the next frame ([`Player::retained_settle_late`]): the texture
/// and the sampler slots of each stage, and the slots of the normal map and the spec map of a
/// draw with [`crate::PBR_BIT`] (0 for none).
type LateSlots = ([[u32; 2]; STAGES], [u32; 2]);

/// One pass of one instance: a record and an instance of the segments.
struct Slot {
    id: u32,
    /// The handles, the class, the flags and the colours the record was made from.
    geometry: u32,
    material: u32,
    class: u32,
    flags: u32,
    colours: [f32; 14],
    /// The exact translation of the instance: the record's for a relative record, the
    /// stored one as f64 for the others. `world` has it less the origin of the set.
    exact: [f64; 3],
    world: [f32; 16],
    bound: [f32; 4],
    bucket: u32,
    /// The slot's index in `cast_group_table` (W866 4.1): every slot has one, also a slot that
    /// does not cast.
    cast_group: u32,
    /// The kind of the pass ([`slot_kind`]), the copy of `data.light_range[2]` that the scans
    /// of the world runs read ([`Slot::takes_world_run`]): the record is made with it and no
    /// writer changes it, so the two always agree.
    kind: u32,
    /// The record of the slot, out of line: 2 KB of cold bytes that the scans of the slots
    /// (`rebase`, `refresh_world_runs`, the order of a view) would stride over for the fields
    /// beside it. The box keeps a place of a slot small enough for those scans to walk.
    data: Box<DrawData>,
    /// A slot with more stages than a record holds ([`DrawData::overflows`]): the slot whose
    /// record is its overflow record. That slot stays `None` in the set, so no draw and no
    /// instance names it; it goes to the free list with this one.
    overflow: Option<u32>,
    /// The first index and the number of indexes of each draw of the geometry (one for a
    /// triangle list, one for each strip).
    ranges: Vec<(u32, u32)>,
    base_vertex: i32,
    /// The draw blends and the engine would sort it. The main view draws it at its place in
    /// the engine's sorted queue ([`tag::INSTANCE_QUEUED`]), where the engine flushes the
    /// queue.
    sorted: bool,
    /// The alpha test of the instance's material record: every slot of an instance has the
    /// same value. The rule of a unit reads it ([`table_order::unit_fail`]).
    alpha_test: bool,
    /// The material record has a fog map, as [`Slot::alpha_test`]: one value for every slot of
    /// an instance, read by the rule of a unit.
    fog_map: bool,
    /// The texture handles the slot pinned ([`Renderer::pin_texture`]), one use each: their
    /// uses go when the slot goes. The stages' textures, then the normal map and the spec map of
    /// a draw with [`crate::PBR_BIT`] (W755).
    pinned: [u32; PINNED],
    /// A skinned slot: the first of the bones of its instance in the table's palette (its
    /// instance carries it to the shader), or [`NO_BONES`].
    bones_first: u32,
    /// The bones that the list of its geometry names ([`crate::influences::bones_needed`]).
    bones_needed: u32,
    /// The material is emissive only (`Derived::no_lights`): the slot takes no light of its
    /// instance and a black ambient.
    no_lights: bool,
    /// The facts of the instance's first pass, when the extension claims it
    /// ([`Extension::claims`]): each frame offers the instance to `hold`.
    claim: Option<DrawFacts>,
    /// The last result of `retained_hold`: the extension holds the instance. The table then
    /// draws the slot only in a view of its own whose kind draws held slots
    /// ([`ViewKind::draws_held`]).
    held: bool,
    /// The cast into the sun's shadow map leaves the slot out ([`tag::INSTANCE_CAST`]): the
    /// engine does not draw its shape.
    no_cast: bool,
    /// The stages of `data` before the step of its geometry's UV controller, while it has one
    /// (`RetainedSet::set_uv`).
    uv_base: Option<Box<crate::uv_animation::StageBase>>,
    /// The entries of the texture effects its stages name.
    effect_entries: Vec<u32>,
    /// The run of its instance's own lights in `light_indexes` (first, count), as
    /// [`RetainedSet::set_lights`] made it.
    engine_run: [u32; 2],
    /// Its run of the world's lights by its bound: the directional lights of the engine's run,
    /// then the world's point lights in reach ([`RetainedSet::refresh_world_runs`]). [`None`]
    /// until it is made, and after a change that makes it stale.
    world_run: Option<[u32; 2]>,
    /// The slot's part in the ground blend of W811 ([`LandRole`]).
    land: LandRole,
}

/// A place of a slot stays small. `slots` is a `Vec<Option<Slot>>`, so the scans of it
/// ([`RetainedSet::rebase`], [`RetainedSet::refresh_world_runs`]) stride by this size while they
/// read a few fields of each: the record is out of line ([`Slot::data`]) to keep the stride down,
/// and holding it inline again would make this 2432. A new field of a slot has room here; a new
/// record-sized one belongs beside `data`, behind the box.
const _: () = assert!(core::mem::size_of::<Slot>() <= 512);

/// The part of a slot in the ground blend of W811 (design w811-near-ground-v2, section 3.3). A land
/// shape whose passes are the base pass and the decal layers
/// ([`crate::material::Derived::land_layers`]) gets one more slot while the blend is on and the
/// device has tier A: the land variant, its first pass with [`crate::LAND_BIT`]. The main view
/// draws the variant in the place of the passes while the land grid is active; every other view
/// draws the passes as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LandRole {
    /// Not a land shape with a variant: every view draws the slot.
    #[default]
    None,
    /// A pass of a land shape with a variant.
    Pass,
    /// The land variant of a land shape.
    Variant,
}

impl LandRole {
    /// Whether the blend reaches a shape of `class`: a land shape, the blend on (`mode`, the
    /// extension's [`crate::ExtensionSettings::land_blend`]) and a device of tier A.
    fn blend_reaches(tier: crate::request::TextureTier, mode: crate::LandBlendMode, class: u32) -> bool {
        tier == crate::request::TextureTier::A && mode != crate::LandBlendMode::Off && class == scene::CLASS_LANDSCAPE
    }

    /// The slots that the make gives a shape of `passes` passes, each as its pass and its role:
    /// one for each pass, and with a `variant` one more for the land variant, of pass 0.
    fn made(passes: usize, variant: bool) -> Vec<(usize, LandRole)> {
        let pass_role = if variant { LandRole::Pass } else { LandRole::None };
        (0..passes)
            .map(|pass| (pass, pass_role))
            .chain(variant.then_some((0, LandRole::Variant)))
            .collect()
    }

    /// Marks the record of a slot of this role, before its stage key: a variant takes
    /// [`crate::LAND_BIT`] and the square of its shape's world `bound`; the other roles keep
    /// the record as it is.
    fn mark(self, data: &mut DrawData, bound: &[f32; 4]) {
        if self == LandRole::Variant {
            data.counts[3] |= crate::LAND_BIT;
            data.land = land_square(bound);
        }
    }
}

impl Slot {
    /// The record of the slot as a held draw takes it (`RetainedSet::retained_hold`): the
    /// slot's own matrix, not the record's copy. The extension reads the matrix of a held draw
    /// (render-link `water/volume.rs` adds the draw's origin to it), and `rebase` moves only the
    /// slot's matrix, so the record's copy is stale after a rebase (W874, 1d0b0498).
    fn held_record(&self) -> DrawData {
        let mut data = *self.data;
        data.world[0] = self.world;
        data
    }

    /// Whether a view draws the slot. `land_view`: the view draws the land variants
    /// ([`RetainedView::land`]).
    fn in_view(&self, land_view: bool) -> bool {
        match self.land {
            LandRole::None => true,
            LandRole::Pass => !land_view,
            LandRole::Variant => land_view,
        }
    }

    /// Whether the slot draws with its world run: its kind is one of `kinds` (a bit for each
    /// [`slot_kind`]: the kinds lit for each vertex in the mode `world`, and the kinds lit for
    /// each pixel while the world has point lights with no end, [`RetainedSet::world_kinds`]),
    /// and it takes light.
    fn takes_world_run(&self, kinds: u8) -> bool {
        debug_assert_eq!(self.kind, self.data.light_range[2], "the slot's kind and its record's");
        !self.no_lights && kinds & (1 << (self.kind & 7)) != 0
    }

    /// Whether the slot at `index` and its overflow slot ([`Slot::overflow`]) are below `room`,
    /// the slots of the segment of the records (`retained_room`). A slot that does not fit has
    /// no records and is not drawn, as a slot past the device's limit.
    fn fits(&self, index: u32, room: usize) -> bool {
        (index as usize) < room && self.overflow.is_none_or(|overflow| (overflow as usize) < room)
    }

    /// The records of the slot at `index` when it fits in `room` ([`Slot::fits`]):
    /// `put(index, record)`, and for a slot with [`Slot::overflow`] its record with the
    /// distance to its overflow record, then `put(overflow, overflow record)`.
    fn records(&self, index: u32, room: usize, mut put: impl FnMut(u32, &[u8])) {
        if !self.fits(index, room) {
            return;
        }
        match self.overflow {
            None => put(index, self.data.record_bytes()),
            Some(overflow) => {
                put(index, self.data.with_overflow_at(overflow.wrapping_sub(index)).record_bytes());
                put(overflow, self.data.overflow_record().record_bytes());
            }
        }
    }
}

#[derive(Default)]
pub struct RetainedCounts {
    pub instances: u32,
    /// The slots of the table that hold the overflow record of a slot ([`Slot::overflow`]).
    pub overflow_slots: u32,
    /// The slots made for draws, by the draw's number of stages (0 to [`STAGES`]).
    pub slots_by_stages: [u32; STAGES + 1],
    /// The sorted blends drawn, in all views.
    pub sorted: u64,
    pub slots: u32,
    /// The buckets that slots name, and the places of the list (those and the free ones).
    pub buckets: u32,
    pub bucket_places: u32,
    /// The entries of a view's order whose slot names another bucket ([`draw_retained`]): not
    /// drawn. 0 unless an entry outlived its frame.
    pub stale_bucket_entries: u64,
    pub drawn: u64,
    pub culled: u64,
    pub calls: u64,
    pub views: u64,
    pub no_geometry: u32,
    pub no_material: u32,
    /// The instance records that moved an instance in place.
    pub moves: u64,
    /// The times the origin of the set moved to the camera of a relative scene (a change of the
    /// place), and the times the set changed between the space of a relative scene and the
    /// space of the world (a change of the kind).
    pub rebases: u32,
    pub kind_changes: u32,
    /// The world runs of the slots (W554, W587): the runs made, the world's lights that moved,
    /// came or went, the tests of such a light against a slot, the frames that pointed every
    /// slot again, and the lights the cap left out of the runs of the slots lit for each vertex.
    pub vertex_world_rebuilds: u64,
    pub vertex_world_changed_lights: u64,
    pub vertex_world_tests: u64,
    pub vertex_world_repoints: u32,
    pub vertex_world_dropped: u64,
    /// Of the runs made, those of the slots lit for each pixel (W587), the lights the cap left
    /// out of them, and the most lights in one of them.
    pub pixel_world_runs: u64,
    pub pixel_world_dropped: u64,
    pub pixel_world_most: u32,
    /// The list of the light runs (W711, verdict 1043 C4): its growths and its size; over the
    /// uploads of the list, the most end of the ranges in use with the live units of that
    /// upload, the upload with the largest end for its live units (end, live), and the uploads
    /// whose end passed 4 x live + 1024.
    pub light_list_grows: u32,
    pub light_list_size: u32,
    pub light_list_end_most: [u32; 2],
    pub light_list_worst: [u32; 2],
    pub light_list_past_bound: u32,
    /// The slots made again for a geometry sent again under its handle (a live shape).
    pub refreshed: u64,
    /// The instances put into the table again for a texture that got made levels after their
    /// slots pinned it (`Player::texture_made_late`).
    pub refreshed_for_texture: u64,
    /// The `INSTANCE_BONES` records taken, and the skinned slots not drawn because their
    /// bones had not come.
    pub bone_records: u64,
    pub without_bones: u64,
    /// The order of the main view's unsorted draws: its groups and its bound instances
    /// ([`table_order`]).
    pub order: table_order::OrderCounts,
    /// The depth pass before the main view: its draws with and without an alpha test, and the views
    /// that a draw ended early ([`table_order::DepthRole::Ends`]).
    pub depth_solid: u64,
    pub depth_tested: u64,
    pub depth_ended: u64,
    /// The entries of the texture effects written ([`RetainedSet::turn_effects`]), the seconds
    /// of that, and the seconds of the upload of the table.
    pub entry_writes: u64,
    /// The chains that came.
    pub chain_records: u64,
    /// The `INSTANCE_SHOWN` records taken, and the ids they listed.
    pub shown_lists: u64,
    pub shown_ids: u64,
    pub turn_seconds: f64,
    pub upload_seconds: f64,
    /// The repeats between the draw calls of a view, and the time of [`draw_retained`].
    pub joins: JoinCounts,
    /// The land variants (W811, [`LandRole::Variant`]): the slots that hold one, the variants that
    /// the main view drew, the pass slots of their instances that it left out, and the land
    /// instances made with the blend on that got no variant: their passes are not the base pass
    /// and the decal layers ([`crate::material::Derived::land_layers`]).
    pub land_variants: u32,
    pub land_variants_drawn: u64,
    pub land_passes_left: u64,
    pub land_other_forms: u64,
}

impl RetainedCounts {
    /// Notes an upload of the list of the light runs: its end, its live units and its size
    /// (verdict 1043 C4). The worst upload has the largest end for its live units.
    fn note_light_list(&mut self, end: u32, live: u32, size: u32) {
        self.light_list_size = size;
        if end > self.light_list_end_most[0] {
            self.light_list_end_most = [end, live];
        }
        let [worst_end, worst_live] = self.light_list_worst;
        if u64::from(end) * u64::from(worst_live.max(1)) > u64::from(worst_end) * u64::from(live.max(1)) {
            self.light_list_worst = [end, live];
        }
        if u64::from(end) > 4 * u64::from(live) + 1024 {
            self.light_list_past_bound += 1;
        }
    }
}

/// Runs of two or more draw calls in a row that one call could draw.
#[derive(Default)]
pub struct JoinRuns {
    /// The calls that equal the call before them.
    pub pairs: u64,
    pub runs: u64,
    /// The calls in the runs.
    pub calls: u64,
    pub longest: u64,
}

/// How the draw calls of a view repeat the state of the call before them (D109 gain 4): the
/// sets that would repeat a bound value, and the runs of calls that repeat all of it. A bucket
/// with no pipeline ends a run.
#[derive(Default)]
pub struct JoinCounts {
    /// The calls that had a call before them in their view.
    pub pairs: u64,
    /// Of those calls: the same pipeline key, stencil reference, vertex buffer and index buffer as
    /// the call before.
    pub same_pipeline: u64,
    pub same_stencil: u64,
    pub same_vertices: u64,
    pub same_indexes: u64,
    /// Calls that repeat all four.
    pub joins: JoinRuns,
    /// Calls that repeat all four and the stage group of the call before (tier C only).
    pub stage_joins: JoinRuns,
    /// The ticks that [`draw_retained`] takes, from its first line to its last.
    pub ticks: u64,
    /// The sets that [`draw_retained`] left out because the pass had the value (D109 4A).
    pub left_out: LeftOut,
}

/// The sets of a view that repeated the value in the pass, by kind.
#[derive(Default)]
pub struct LeftOut {
    /// The pipeline lookups and sets.
    pub pipelines: u64,
    pub stencils: u64,
    pub vertices: u64,
    pub indexes: u64,
    /// The buckets that joined the call of the bucket before them (4B).
    pub calls: u64,
}

/// What the draws of one [`draw_retained`] have set in the pass: a set that would repeat the
/// bound value is left out. The pass starts with none of it set, and a bucket without a
/// pipeline sets nothing, so it leaves the values as they are.
#[derive(Default)]
struct BoundDraw {
    key: Option<PipelineKey>,
    stencil: Option<u32>,
    vertices: Option<usize>,
    indexes: Option<usize>,
    /// The scene slot of the frame group's offset: a view with a split binds two.
    scene: Option<u32>,
}

impl BoundDraw {
    /// Makes `value` the bound one. Returns whether it differs from the one bound before, that
    /// is, whether the pass needs the set.
    fn change<T: PartialEq>(bound: &mut Option<T>, value: T) -> bool {
        if bound.as_ref() == Some(&value) {
            return false;
        }
        *bound = Some(value);
        true
    }
}

/// The arguments of the indirect call that waits for the buckets that join it: `count` arguments from
/// `start` in the list of arguments. A count of 0 is no call.
#[derive(Default)]
struct CallRun {
    start: usize,
    count: usize,
}

impl CallRun {
    /// Whether a bucket whose arguments begin at `start` can join the call: there is a call, and the
    /// bucket's arguments follow its arguments.
    fn extends(&self, start: usize) -> bool {
        self.count > 0 && self.start + self.count == start
    }

    fn open(&mut self, start: usize, count: usize) {
        (self.start, self.count) = (start, count);
    }

    /// The call to make now (its first argument and its count), if there is one. The run is then empty.
    fn take(&mut self) -> Option<(usize, usize)> {
        let call = (self.count > 0).then_some((self.start, self.count));
        self.count = 0;
        call
    }
}

/// The state of a draw call that the next call may repeat.
struct CallState {
    key: PipelineKey,
    stencil: u32,
    vertices: usize,
    indexes: usize,
    stages: Option<Rc<wgpu::BindGroup>>,
}

/// Compares each draw call of a view with the call before it, into a [`JoinCounts`].
#[derive(Default)]
struct JoinProbe {
    last: Option<CallState>,
    run: u64,
    stage_run: u64,
}

impl JoinProbe {
    fn note(&mut self, counts: &mut JoinCounts, state: CallState) {
        if let Some(last) = &self.last {
            counts.pairs += 1;
            let same = (
                last.key == state.key,
                last.stencil == state.stencil,
                last.vertices == state.vertices,
                last.indexes == state.indexes,
            );
            counts.same_pipeline += same.0 as u64;
            counts.same_stencil += same.1 as u64;
            counts.same_vertices += same.2 as u64;
            counts.same_indexes += same.3 as u64;
            let all = same.0 && same.1 && same.2 && same.3;
            let stage = all
                && last
                    .stages
                    .as_ref()
                    .zip(state.stages.as_ref())
                    .is_some_and(|(a, b)| Rc::ptr_eq(a, b));
            Self::extend(&mut self.run, &mut counts.joins, all);
            Self::extend(&mut self.stage_run, &mut counts.stage_joins, stage);
        }
        self.last = Some(state);
    }

    /// A bucket with no pipeline, or the end of the view: no call follows the call before.
    fn end(&mut self, counts: &mut JoinCounts) {
        Self::close(&mut self.run, &mut counts.joins);
        Self::close(&mut self.stage_run, &mut counts.stage_joins);
        self.last = None;
    }

    fn extend(run: &mut u64, runs: &mut JoinRuns, joins: bool) {
        if joins {
            runs.pairs += 1;
            *run = if *run == 0 { 2 } else { *run + 1 };
        } else {
            Self::close(run, runs);
        }
    }

    fn close(run: &mut u64, runs: &mut JoinRuns) {
        if *run >= 2 {
            runs.runs += 1;
            runs.calls += *run;
            runs.longest = runs.longest.max(*run);
        }
        *run = 0;
    }
}

/// What an entry of the table's texture effects holds the stage of.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum EntryKey {
    /// An effect that moves in the play, by the id of its chain: made for each camera.
    Chain(u32),
    /// An effect with its projection in the material record: the words of its coordinate mode,
    /// its matrix and its translation.
    Plain([u32; 13]),
}

/// One texture effect of the table: one matrix in the GPU's buffer, whatever number of stages name
/// it, so that a move of the camera or of the effect costs one write.
struct EffectEntry {
    key: EntryKey,
    /// The stages that name it.
    users: u32,
    matrix: [f32; 16],
}

/// What the cull of a view reads of a slot (`collect_order`), beside the slot in a small
/// record: the slots of a view are mostly culled, and the slot itself is large.
#[derive(Clone, Copy, Default)]
struct CullEntry {
    bound: [f32; 4],
    state: u8,
}

/// The bits of [`CullEntry::state`].
const CULL_LIVE: u8 = 1;
const CULL_HELD: u8 = 4;
const CULL_WITHOUT_BONES: u8 = 8;

impl CullEntry {
    fn of(slot: Option<&Slot>) -> CullEntry {
        let Some(s) = slot else { return CullEntry::default() };
        let mut state = CULL_LIVE;
        if s.held {
            state |= CULL_HELD;
        }
        if s.flags & INSTANCE_SKINNED != 0 && s.bones_first == NO_BONES {
            state |= CULL_WITHOUT_BONES;
        }
        CullEntry { bound: s.bound, state }
    }
}

/// What an instance holds while the table has it: the slots of its passes, the engine's run of
/// its lights, and the keys of those lights. One table for the three, so that the paths of an
/// instance (`retained_insert`, [`RetainedSet::remove`], [`RetainedSet::set_lights`]) find them
/// in one probe. What outlives the instance stays apart: its ambient (`ambient_of`, kept for the
/// record that comes again) and its bones (`bones_of`, freed by `forget_bones`).
#[derive(Default)]
struct InstanceEntry {
    /// The slots of its passes, in the order they were made.
    slots: Vec<u32>,
    /// The engine's run of its lights, which all its slots share.
    engine_run: Option<std::ops::Range<u32>>,
    /// The keys of its lights, for its run when its record comes again.
    keys: Vec<u32>,
}

pub struct RetainedSet {
    slots: Vec<Option<Slot>>,
    /// The cull's record of each slot (`refresh_cull`), and the draw ranges of all slots.
    cull: Vec<CullEntry>,
    ranges_total: usize,
    free: Vec<u32>,
    instances: FxHashMap<u32, InstanceEntry>,
    /// The buckets by their index in `bucket_table`: a free index keeps its old bucket until a
    /// new key takes it.
    buckets: Vec<Bucket>,
    bucket_table: BucketTable<BucketKey>,
    /// The cast groups by their index in `cast_group_table`, as the buckets.
    cast_groups: Vec<CastGroup>,
    cast_group_table: BucketTable<CastGroupKey>,
    /// The lights the instances use: the slot of each key in the retained light buffer,
    /// their values, and the slots whose values changed.
    light_slot_of: FxHashMap<u32, u32>,
    light_values: Vec<LightData>,
    light_dirty: Vec<u32>,
    /// The runs of light indexes of the slots: `light_indexes[first..first + count]` are
    /// slots of `light_values`. Each run has a range of `light_runs` and stays there until it
    /// is given back (W711): the list has holes, and a run that is made again moves no other
    /// run. `light_indexes` has the size of `light_runs`.
    light_indexes: Vec<u32>,
    light_runs: crate::ranges::Ranges,
    light_indexes_dirty: bool,
    /// The lights of the world that are on (`WORLD_LIGHTS`): their keys. Each has a slot in
    /// `light_values`, which is the light buffer of the world mode.
    world_keys: Vec<u32>,
    /// The kinds of slot ([`slot_kind`]) lit for each vertex in the mode `world`, a bit each:
    /// their slots draw with their world run. 0 in the mode `engine` or with per-pixel light.
    vertex_kinds: u8,
    /// The kinds of slot lit for each pixel in the mode `world` while the world has point lights
    /// with no end (W587): their slots draw with their world run too, and the shader takes
    /// only the lights with no end from it. 0 otherwise.
    pixel_kinds: u8,
    /// The world's point lights as the game's records place them, by key: the place and the
    /// reach a world run was made with (addendum 11: a rebase changes `light_values`, not these).
    world_kept: FxHashMap<u32, crate::lights::PlacedLight>,
    /// The world's lights that moved, came or went since the last refresh: the old and the new.
    world_moves: Vec<(Option<crate::lights::PlacedLight>, Option<crate::lights::PlacedLight>)>,
    /// The slots whose world run is to be made at the next refresh.
    world_stale: Vec<u32>,
    world_in_reach: Vec<usize>,
    /// The indexes of a run while it is made, before it gets its range.
    run_scratch: Vec<u32>,
    /// The ambient light of each instance's own effect state (the lights record), the
    /// `D3DRS_AMBIENT` of its draws: the shader multiplies it by the scene's `ambient_scale`.
    /// An instance without one takes the scene's ambient at its insert.
    ambient_of: FxHashMap<u32, u32>,
    /// The slots whose record changed (and so their instance), the slots that only moved
    /// (their instance: the shader reads the world of a retained draw from it), or all.
    dirty: Vec<u32>,
    moved: Vec<u32>,
    all_dirty: bool,
    /// Every instance changed and no record did: the origin moved to the camera (`rebase`).
    instances_dirty: bool,
    /// The slots that draw a stage from a slot of the frame in the frame they were made,
    /// with the pinned texture and sampler slots of each stage for the next frame
    /// ([`Player::retained_settle_late`]).
    late: Vec<(u32, LateSlots)>,
    /// The generations of the record and instance buffers the segments were written into.
    record_generation: u32,
    instance_generation: u32,
    /// The draws of a view in their order (`draw_retained`): the key of the bucket, the
    /// bucket, the key of the draw in it, the slot. Kept between the views so that a view
    /// does not allocate.
    order: Vec<(u64, u32, u32, u32)>,
    /// The entries of `order` in the depth pass ([`table_order::DepthRole`]), then those in the pass of
    /// the normals ([`crate::normal_pass`]): those with no alpha test, and those with one; and the
    /// instances of more than one pass whose first pass is in the depth pass.
    depth_solid: Vec<(u64, u32, u32, u32)>,
    /// The instances whose place or bones changed since the last pass of the things that move, and
    /// those of the pass before it ([`draw_retained_moving`]). Empty while no frame asks for the pass.
    moving_now: FxHashSet<u32>,
    moving_before: FxHashSet<u32>,
    moving_wanted: bool,
    depth_tested: Vec<(u64, u32, u32, u32)>,
    depth_grounds: FxHashSet<u32>,
    /// The lists of the keys of `order` ([`table_order::keys`]), kept between the views.
    order_buffers: table_order::Buffers,
    /// The order of the table's unsorted draws, taken one time when the renderer is made
    /// ([`Player::take_table_order`]); the default until then.
    pub(crate) table_order: table_order::TableOrder,
    /// A replay asks for the digest of the order of the frame in progress
    /// ([`RetainedSet::digest_frame`]): the main view adds its unsorted draws.
    frame_digest: Option<table_order::Digest>,
    /// The slots of the main view's sorted blends, in the order of the list, kept for the count
    /// at the flush of the engine's queue (risk 34, `draw_retained_sorted`); and the main view,
    /// for the runs of the flush.
    sorted_slots: Vec<u32>,
    pub sorted_view: Option<RetainedView>,
    /// The origin of the space of the instances: the translation of a slot and the
    /// position of a light are relative to it. With a relative scene (the packet has the
    /// exact position of the camera) the origin is the camera (`rebase`), so a slot's 32-bit
    /// translation is the one of a record draw. Without one the origin is 0: the space of the
    /// world.
    origin: [f64; 3],
    relative: bool,
    /// The bones of the skinned instances, as their records give them (the matrix of the
    /// rotation and the scale, the exact translation): `bones_of` has the range of each
    /// instance, `bone_free` the free ranges. The GPU's palette is made from them for the
    /// origin of the set when they changed ([`Renderer::retained_upload`]).
    bones: Vec<Bone>,
    bones_of: FxHashMap<u32, (u32, u32)>,
    bone_free: Vec<(u32, u32)>,
    bones_dirty: bool,
    /// The extra instances of the run of places that draws now, by the slot: the first instance
    /// of its draws in place of the slot's own ([`Player::draw_view_run`]). Empty for every
    /// other draw of the table.
    place_copies: FxHashMap<u32, u32>,
    /// The instances that the extension claims ([`Slot::claim`]).
    claimed: FxHashSet<u32>,
    /// The instances whose cast is off ([`tag::INSTANCE_CAST`]). The plugin sends a change only, so
    /// the state outlives the slots: a slot made again (a late texture, a geometry sent again)
    /// takes it from here.
    cast_off: FxHashSet<u32>,
    /// The texture effects that move in the play, by the id of the chain, and the chain each had
    /// before its last record (for the null test of the live check).
    effect_chains: FxHashMap<u32, crate::effect_turn::Chain>,
    chains_before: FxHashMap<u32, crate::effect_turn::Chain>,
    /// The entries of the texture effects, their numbers by what they hold, the free ones, those
    /// to write, and the origin the plain ones were made for ([`RetainedSet::turn_effects`]).
    effect_entries: Vec<Option<EffectEntry>>,
    entry_of: HashMap<EntryKey, u32>,
    free_entries: Vec<u32>,
    dirty_entries: Vec<u32>,
    entries_origin: [f64; 3],
    /// The engine's words of this frame for the live check, and what it found.
    turn_check_words: Vec<crate::effect_turn::EngineWords>,
    pub turn_checks: crate::effect_turn::TurnChecks,
    /// The main view's list (`INSTANCE_SHOWN`, form D) in the engine's order of display, and
    /// the same ids as a set: the instances that the engine displayed in the main view. The
    /// views of the main view draw them. A record replaces the last list; the frame's start
    /// clears it.
    shown: Vec<u32>,
    shown_ids: FxHashSet<u32>,
    pub counts: RetainedCounts,
    /// The line source `bounds` is on in this frame: the main view keeps its drawn slots in
    /// `main_drawn` ([`RetainedSet::bound_lines`]). Off, the cull keeps nothing.
    keep_main_drawn: bool,
    main_drawn: Vec<u32>,
}

impl RetainedSet {
    pub fn new() -> RetainedSet {
        RetainedSet {
            keep_main_drawn: false,
            main_drawn: Vec::new(),
            claimed: FxHashSet::default(),
            cast_off: FxHashSet::default(),
            effect_chains: FxHashMap::default(),
            chains_before: FxHashMap::default(),
            effect_entries: Vec::new(),
            entry_of: HashMap::new(),
            free_entries: Vec::new(),
            dirty_entries: Vec::new(),
            entries_origin: [0.0; 3],
            turn_check_words: Vec::new(),
            turn_checks: Default::default(),
            shown: Vec::new(),
            shown_ids: FxHashSet::default(),
            slots: Vec::new(),
            cull: Vec::new(),
            ranges_total: 0,
            free: Vec::new(),
            instances: FxHashMap::default(),
            buckets: Vec::new(),
            bucket_table: BucketTable::new(),
            cast_groups: Vec::new(),
            cast_group_table: BucketTable::new(),
            order: Vec::new(),
            depth_solid: Vec::new(),
            depth_tested: Vec::new(),
            depth_grounds: FxHashSet::default(),
            order_buffers: Default::default(),
            table_order: Default::default(),
            frame_digest: None,
            sorted_slots: Vec::new(),
            sorted_view: None,
            origin: [0.0; 3],
            relative: false,
            bones: Vec::new(),
            bones_of: FxHashMap::default(),
            bone_free: Vec::new(),
            bones_dirty: false,
            place_copies: FxHashMap::default(),
            light_slot_of: FxHashMap::default(),
            light_values: Vec::new(),
            light_dirty: Vec::new(),
            light_indexes: Vec::new(),
            light_runs: crate::ranges::Ranges::new(0),
            light_indexes_dirty: false,
            world_keys: Vec::new(),
            vertex_kinds: 0,
            pixel_kinds: 0,
            world_kept: FxHashMap::default(),
            world_moves: Vec::new(),
            world_stale: Vec::new(),
            world_in_reach: Vec::new(),
            run_scratch: Vec::new(),
            ambient_of: FxHashMap::default(),
            dirty: Vec::new(),
            moved: Vec::new(),
            moving_now: FxHashSet::default(),
            moving_before: FxHashSet::default(),
            moving_wanted: false,
            all_dirty: false,
            instances_dirty: false,
            late: Vec::new(),
            record_generation: 0,
            instance_generation: 0,
            counts: RetainedCounts::default(),
        }
    }

    /// The most indirect arguments one view of the set can take.
    pub fn most_args(&self) -> usize {
        self.ranges_total
    }

    fn take_slot(&mut self) -> u32 {
        if let Some(slot) = self.free.pop() {
            return slot;
        }
        self.slots.push(None);
        self.cull.push(CullEntry::default());
        (self.slots.len() - 1) as u32
    }

    /// The slot of a new draw, and the slot of its overflow record ([`Slot::overflow`]) when
    /// the draw has more stages than a record holds ([`DrawData::overflows`]).
    fn take_slots(&mut self, data: &DrawData) -> (u32, Option<u32>) {
        let slot = self.take_slot();
        let overflow = data.overflows().then(|| self.take_slot());
        self.counts.overflow_slots += u32::from(overflow.is_some());
        self.counts.slots_by_stages[(data.counts[1] as usize).min(STAGES)] += 1;
        (slot, overflow)
    }

    /// The slots that hold a draw. Every other place of `slots` is free or the overflow record
    /// of a slot ([`Slot::overflow`], which stays [`None`] and is counted), so the number needs
    /// no walk of the list: a walk on each insert and each removal is a square of the table's
    /// size over a change of cell.
    fn live_slots(&self) -> u32 {
        (self.slots.len() - self.free.len() - self.counts.overflow_slots as usize) as u32
    }

    /// The cull's record of a slot after a change of the slot.
    fn refresh_cull(&mut self, slot: u32) {
        self.cull[slot as usize] = CullEntry::of(self.slots[slot as usize].as_ref());
    }

    /// Removes the instance: its slots go to the free list, and the GPU keeps their stale
    /// records (no draw names them). Returns the texture handles its slots pinned, for
    /// [`Renderer::unpin_texture`] ([`Player::retained_remove`]).
    #[must_use]
    pub fn remove(&mut self, id: u32) -> Vec<u32> {
        let mut pinned = Vec::new();
        self.claimed.remove(&id);
        let Some(held) = self.instances.remove(&id) else {
            return pinned;
        };
        if let Some(run) = held.engine_run {
            self.light_runs.give(run);
        }
        for slot in held.slots {
            if let Some(taken) = self.slots[slot as usize].take() {
                self.bucket_table.give(taken.bucket);
                self.cast_group_table.give(taken.cast_group);
                self.ranges_total -= taken.ranges.len();
                self.refresh_cull(slot);
                if let Some([first, count]) = taken.world_run {
                    self.light_runs.give(first..first + count);
                }
                pinned.extend(taken.pinned.iter().copied().filter(|&h| h != 0));
                self.counts.land_variants -= u32::from(taken.land == LandRole::Variant);
                for entry in taken.effect_entries {
                    self.release_entry(entry);
                }
                if let Some(overflow) = taken.overflow {
                    self.free.push(overflow);
                    self.counts.overflow_slots -= 1;
                }
            }
            self.free.push(slot);
        }
        self.counts.instances = self.instances.len() as u32;
        self.counts.slots = self.live_slots();
        pinned
    }

    /// Moves the instance: a new world matrix and bound for its slots, when its draw stays
    /// the same (the handles, the class, the flags). False when the instance is not in the
    /// table or its draw changed: then it is made again.
    pub fn update_place(&mut self, id: u32, r: &Retained) -> bool {
        let Some(slots) = self.slots_of(id) else { return false };
        let same = slots.iter().all(|&slot| {
            self.slots[slot as usize].as_ref().is_some_and(|s| {
                s.geometry == r.geometry
                    && s.material == r.material
                    && s.class == r.class
                    && s.flags == r.flags
                    && s.colours == r.colours
            })
        });
        if !same {
            return false;
        }
        let world = self.world_of(r);
        let exact = r.exact_translation();
        let slots = slots.clone();
        if self.moving_wanted {
            // The rotation and the exact place: the world matrix also changes with the origin of the set.
            let place = |world: &[f32; 16], exact: &[f64; 3]| {
                let turn: [f32; 12] = core::array::from_fn(|i| world[i]);
                (turn.map(f32::to_bits), exact.map(f64::to_bits))
            };
            let now = place(&world, &exact);
            let shown = slots.first().and_then(|&slot| self.slots[slot as usize].as_ref());
            if shown.is_some_and(|s| place(&s.world, &s.exact) != now) {
                self.note_move(id);
            }
        }
        for slot in slots {
            let mut new_bound = false;
            let mut new_square = false;
            if let Some(s) = self.slots[slot as usize].as_mut() {
                s.world = world;
                s.exact = exact;
                // A skinned slot's bound comes with its bones.
                if s.flags & INSTANCE_SKINNED == 0 {
                    new_bound = s.bound != r.bound;
                    s.bound = r.bound;
                }
                s.data.world[0] = world;
                // The engine reuses its land shapes at a cell change: a land variant can move to
                // another square, and its record names the square (W811, verdict 1198 L2).
                if s.land == LandRole::Variant {
                    let square = land_square(&s.bound);
                    new_square = s.data.land != square;
                    s.data.land = square;
                }
            }
            if new_bound {
                self.world_stale_slot(slot);
            }
            if new_square {
                self.dirty.push(slot);
            }
            self.cull[slot as usize] = CullEntry::of(self.slots[slot as usize].as_ref());
            self.moved.push(slot);
        }
        self.counts.moves += 1;
        true
    }

    /// The step of a UV controller in the slots of an instance: each slot keeps its stages
    /// before the step (`Slot::uv_base`) and takes the step over them; [`None`] or no step
    /// gives the slots their stages back.
    pub fn set_uv(&mut self, id: u32, uv: Option<&crate::uv_animation::UvAnimation>) {
        let Some(held) = self.instances.get(&id) else { return };
        let slots = &held.slots;
        let step = uv.and_then(|uv| uv.matrix().map(|m| (uv.set, m)));
        for &slot in slots {
            let Some(s) = self.slots[slot as usize].as_mut() else {
                continue;
            };
            match step {
                None => {
                    let Some(base) = s.uv_base.take() else { continue };
                    base.restore(&mut s.data);
                }
                Some((set, m)) => {
                    let base = s
                        .uv_base
                        .get_or_insert_with(|| Box::new(crate::uv_animation::StageBase::of(&s.data)));
                    base.restore(&mut s.data);
                    crate::uv_animation::compose_matrix(&mut s.data, set, &m);
                }
            }
            self.dirty.push(slot);
        }
    }

    /// A chain of a texture effect ([`crate::tag::EFFECT_CHAIN`]). The stages take it at the next
    /// [`RetainedSet::turn_effects`]. True for a chain of an id that is new.
    pub fn effect_chain_record(&mut self, data: &[u8]) -> bool {
        let words: Vec<u32> = data.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
        let Some((id, chain)) = crate::effect_turn::Chain::parse(&words) else {
            return false;
        };
        self.counts.chain_records += 1;
        match self.effect_chains.insert(id, chain) {
            Some(before) => {
                self.chains_before.insert(id, before);
                false
            }
            None => true,
        }
    }

    /// The engine's words of an effect in this frame ([`crate::tag::EFFECT_TURN_CHECK`]).
    pub fn effect_turn_check_record(&mut self, data: &[u8]) {
        let f = |i: usize| crate::float(data, i * 4);
        self.turn_check_words.push(crate::effect_turn::EngineWords {
            id: crate::word(data, 0),
            projection: (core::array::from_fn(|i| f(1 + i)), core::array::from_fn(|i| f(10 + i))),
            camera_place: core::array::from_fn(|i| f(13 + i)),
            stage: core::array::from_fn(|i| f(16 + i)),
        });
    }

    /// A chain of a texture effect went ([`crate::tag::EFFECT_CHAIN_GONE`]).
    pub fn effect_chain_gone(&mut self, id: u32) {
        self.effect_chains.remove(&id);
        self.chains_before.remove(&id);
    }

    /// The chains with a turning billboard, and those with only a controller.
    pub fn effect_chain_counts(&self) -> (usize, usize) {
        let turning = self
            .effect_chains
            .values()
            .filter(|chain| chain.turning_billboards() > 0)
            .count();
        (turning, self.effect_chains.len() - turning)
    }

    /// The entries of the texture effects, and the stages that name them.
    pub fn effect_entry_counts(&self) -> (usize, u64) {
        let live = self.effect_entries.iter().flatten();
        (self.entry_of.len(), live.map(|entry| u64::from(entry.users)).sum())
    }

    /// The entry of a texture effect for one more stage, new when no stage names the effect yet.
    fn acquire_entry(&mut self, effect: &material::Effect, coordinates: u32) -> u32 {
        let key = match effect.turning {
            Some(chain) => EntryKey::Chain(chain),
            None => {
                let mut words = [0u32; 13];
                words[0] = coordinates;
                for (word, value) in words[1..].iter_mut().zip(effect.matrix.iter().chain(&effect.translation)) {
                    *word = value.to_bits();
                }
                EntryKey::Plain(words)
            }
        };
        if let Some(&entry) = self.entry_of.get(&key) {
            if let Some(held) = self.effect_entries[entry as usize].as_mut() {
                held.users += 1;
            }
            return entry;
        }
        let matrix = match key {
            EntryKey::Chain(_) => [0.0; 16],
            EntryKey::Plain(_) => {
                crate::effect_turn::plain_stage(coordinates, &effect.matrix, &effect.translation, &self.entries_origin)
            }
        };
        let entry = self.free_entries.pop().unwrap_or_else(|| {
            self.effect_entries.push(None);
            (self.effect_entries.len() - 1) as u32
        });
        self.effect_entries[entry as usize] = Some(EffectEntry { key, users: 1, matrix });
        self.entry_of.insert(key, entry);
        self.dirty_entries.push(entry);
        entry
    }

    /// One stage less names the entry; the last one frees it.
    fn release_entry(&mut self, entry: u32) {
        let Some(held) = self.effect_entries[entry as usize].as_mut() else {
            return;
        };
        held.users -= 1;
        if held.users == 0 {
            let key = held.key;
            self.effect_entries[entry as usize] = None;
            self.entry_of.remove(&key);
            self.free_entries.push(entry);
        }
    }

    /// The stages of the texture effects for this frame: one value for each effect, in the buffer
    /// that every stage of it reads. An effect that moves is made for the camera of the frame and
    /// its chain; a plain one only when the origin of the set moved. Only a new value is written:
    /// a still camera writes nothing, and the material records never change.
    /// With the test switch, compares the projections with the engine's words of the frame.
    pub fn turn_effects(&mut self, camera: &crate::effect_turn::Camera) {
        if let Some(first) = self.turn_check_words.first() {
            self.turn_checks.next_frame(camera, first.camera_place, &self.origin);
            for engine in core::mem::take(&mut self.turn_check_words) {
                if let Some(chain) = self.effect_chains.get(&engine.id) {
                    let before = self.chains_before.get(&engine.id).unwrap_or(chain);
                    self.turn_checks.compare(chain, before, &engine);
                }
            }
        }
        let rebased = self.entries_origin != self.origin;
        self.entries_origin = self.origin;
        for (number, held) in self.effect_entries.iter_mut().enumerate() {
            let Some(entry) = held else { continue };
            let matrix = match entry.key {
                EntryKey::Chain(id) => {
                    let Some(matrix) = RetainedSet::chain_matrix(&self.effect_chains, &self.origin, id, camera) else {
                        continue;
                    };
                    matrix
                }
                EntryKey::Plain(words) if rebased => {
                    let f = |i: usize| f32::from_bits(words[1 + i]);
                    crate::effect_turn::plain_stage(
                        words[0],
                        &core::array::from_fn(f),
                        &core::array::from_fn(|i| f(9 + i)),
                        &self.origin,
                    )
                }
                EntryKey::Plain(_) => continue,
            };
            if entry.matrix != matrix {
                entry.matrix = matrix;
                self.dirty_entries.push(number as u32);
            }
        }
    }

    /// The texture matrix of the effect that moves with the chain `id`, for a camera and the
    /// origin of the set. [`None`] when the chain is gone.
    fn chain_matrix(
        chains: &FxHashMap<u32, crate::effect_turn::Chain>,
        origin: &[f64; 3],
        id: u32,
        camera: &crate::effect_turn::Camera,
    ) -> Option<[f32; 16]> {
        let (matrix, translation) = chains.get(&id)?.stage_projection(camera, origin);
        Some(crate::effect_turn::texture_matrix(&matrix, &translation))
    }

    /// The data of a slot with its moving texture effects made for `camera`: each stage whose
    /// matrix differs in its bits from its entry's has its own matrix and names no entry. The
    /// other stages keep their entries. [`None`] when no stage differs.
    fn effects_for(&self, slot: &Slot, camera: &crate::effect_turn::Camera) -> Option<DrawData> {
        let mut turned = None;
        for stage in 0..STAGES {
            let number = slot.data.stage(stage).slots[2].checked_sub(1);
            let Some(entry) = number.and_then(|number| self.effect_entries.get(number as usize)?.as_ref()) else {
                continue;
            };
            let EntryKey::Chain(id) = entry.key else { continue };
            let Some(matrix) = RetainedSet::chain_matrix(&self.effect_chains, &self.origin, id, camera) else {
                continue;
            };
            if matrix.map(f32::to_bits) == entry.matrix.map(f32::to_bits) {
                continue;
            }
            let data = turned.get_or_insert(*slot.data);
            *data.texture_transform_mut(stage) = matrix;
            data.stage_mut(stage).slots[2] = 0;
        }
        turned
    }

    /// The stages of a draw at its place in the walk (a sky, weather or particle instance), whose
    /// record has the engine's: an effect that moves in the play takes its chain's value too, for the
    /// camera of the draw.
    pub fn chain_stages(
        &self,
        material: &material::Material,
        view: &[f32; 16],
        location: [f64; 3],
        stages: &mut [[u32; EFFECT_STAGE_WORDS]; 2],
    ) {
        let camera = crate::effect_turn::Camera::of_view(view, location);
        for (effect, words) in [material.environment_effect, material.fog_map_effect]
            .iter()
            .zip(stages.iter_mut())
        {
            let Some(chain) = effect
                .and_then(|effect| effect.turning)
                .and_then(|id| self.effect_chains.get(&id))
            else {
                continue;
            };
            for (word, value) in words[2..].iter_mut().zip(chain.camera_stage(&camera)) {
                *word = value.to_bits();
            }
        }
    }

    /// The origin that the positions of the lights of the set are relative to.
    pub(crate) fn light_origin(&self) -> Option<[f64; 3]> {
        self.relative.then_some(self.origin)
    }

    /// The world matrix of a record in the space of the set. A skinned instance has the
    /// identity: its bones place it.
    pub fn world_of(&self, r: &Retained) -> [f32; 16] {
        if r.flags & INSTANCE_SKINNED != 0 {
            return IDENTITY;
        }
        r.world_at(&self.origin)
    }

    /// The bones of a skinned instance (`INSTANCE_BONES`): `count` bones of [`BONE_BYTES`] in
    /// `data`, and the world bound of the shape for the cull. The instance keeps its range of
    /// the palette while its number of bones stays the same; its slots take the range and the
    /// bound.
    pub fn set_bones(&mut self, id: u32, count: u32, bound: [f32; 4], data: &[u8]) {
        if count == 0 || data.len() < count as usize * BONE_BYTES {
            return;
        }
        let first = match self.bones_of.get(&id) {
            Some(&(first, kept)) if kept == count => first,
            _ => {
                self.forget_bones(id);
                let first = self.take_bones(count);
                self.bones_of.insert(id, (first, count));
                first
            }
        };
        let mut moves = false;
        for b in 0..count as usize {
            let at = b * BONE_BYTES;
            let rotation: [f32; 9] =
                core::array::from_fn(|i| f32::from_le_bytes(data[at + i * 4..at + i * 4 + 4].try_into().unwrap()));
            let exact: [f64; 3] =
                core::array::from_fn(|i| f64::from_le_bytes(data[at + 36 + i * 8..at + 44 + i * 8].try_into().unwrap()));
            moves |= self.moving_wanted && self.bones[first as usize + b] != (rotation, exact);
            self.bones[first as usize + b] = (rotation, exact);
        }
        if moves {
            self.note_move(id);
        }
        self.bones_dirty = true;
        self.counts.bone_records += 1;
        let slots = self.slots_of(id).cloned().unwrap_or_default();
        for slot in slots {
            let mut new_bound = false;
            if let Some(s) = self.slots[slot as usize].as_mut() {
                new_bound = s.bound != bound;
                s.bound = bound;
                let wanted = slot_bones(first, count, s.bones_needed);
                if s.bones_first != wanted {
                    s.bones_first = wanted;
                    self.moved.push(slot);
                }
            }
            if new_bound {
                self.world_stale_slot(slot);
            }
            self.cull[slot as usize] = CullEntry::of(self.slots[slot as usize].as_ref());
        }
    }

    /// A range of `count` bones: a free range of that size, else a new one at the end.
    fn take_bones(&mut self, count: u32) -> u32 {
        if let Some(at) = self.bone_free.iter().position(|&(_, n)| n == count) {
            return self.bone_free.swap_remove(at).0;
        }
        let first = self.bones.len() as u32;
        self.bones.resize(self.bones.len() + count as usize, ([0.0; 9], [0.0; 3]));
        first
    }

    /// The instance's range of bones goes to the free ranges: the instance is gone, or its
    /// number of bones changed.
    pub fn forget_bones(&mut self, id: u32) {
        if let Some(range) = self.bones_of.remove(&id) {
            self.bone_free.push(range);
        }
    }

    /// The bones of the instance now; empty when it has none.
    pub fn bones_now(&self, id: u32) -> &[Bone] {
        self.bones_of
            .get(&id)
            .map_or(&[], |&(first, count)| &self.bones[first as usize..(first + count) as usize])
    }

    /// Puts the saved pose of a place into a spare range of bones when the pose of its instance
    /// changed since then. `now` is the instance now. Returns the range, for
    /// [`RetainedSet::free_spares`] after the run of the items. The instance keeps its own range.
    /// Before the upload, which makes room for the range.
    pub fn save_pose(&mut self, place: &mut SavedPlace, now: Option<&Retained>) -> Option<(u32, u32)> {
        let (shown, now) = (place.shown.as_ref()?, now?);
        // A place with no bones has no pose to draw.
        if !skinned(shown)
            || !skinned(now)
            || shown.geometry != now.geometry
            || place.bones.is_empty()
            || same_bones(&place.bones, self.bones_now(place.id))
        {
            return None;
        }
        let count = place.bones.len() as u32;
        let first = self.take_bones(count);
        self.bones[first as usize..(first + count) as usize].copy_from_slice(&place.bones);
        self.bones_dirty = true;
        place.spare = Some((first, count));
        place.spare
    }

    /// The spare ranges of a run of the items ([`RetainedSet::save_pose`]) go to the free ranges.
    pub fn free_spares(&mut self, spares: Vec<(u32, u32)>) {
        self.bone_free.extend(spares);
    }

    /// Makes the extra instances of a place, at the end of `instances`: one for each slot that
    /// has a record (`room`, as in [`Slot::fits`]) and draws other values in the view than the
    /// table's.
    /// - The transform or the pose changed since the place was saved
    ///   ([`RetainedSet::save_pose`]): the instance has the saved transform for the origin of the
    ///   set, or the saved bones. A slot that needs more bones than the place saved gets no
    ///   instance. Otherwise it has those of its slot.
    /// - A moving texture effect has another matrix for `camera`, the view's: the instance names
    ///   a record of the frame with that matrix ([`RetainedSet::effects_for`]), which `record`
    ///   makes. Otherwise, or when the records are full, it names the record of its slot, as
    ///   [`slot_instance`] does.
    ///
    /// After [`Instance::follow_segment`], which would move the number of a new slot.
    pub fn copy_place(
        &self,
        place: &mut SavedPlace,
        now: Option<&Retained>,
        camera: Option<&crate::effect_turn::Camera>,
        room: usize,
        instances: &mut Vec<Instance>,
        mut record: impl FnMut(&DrawData) -> Option<u32>,
    ) {
        let spare = place.spare;
        let saved = place
            .shown
            .as_ref()
            .zip(now)
            .filter(|&(shown, now)| spare.is_some() || rigid_moved(shown, now))
            .map(|(shown, _)| self.world_of(shown));
        if saved.is_none() && camera.is_none() {
            return;
        }
        for &slot in self.slots_of(place.id).map_or(&[][..], Vec::as_slice) {
            let Some(s) = self.slots[slot as usize].as_ref().filter(|s| s.fits(slot, room)) else {
                continue;
            };
            let first_bone = match spare {
                Some((first, count)) => slot_bones(first, count, s.bones_needed),
                None if s.flags & INSTANCE_SKINNED != 0 => s.bones_first,
                None => 0,
            };
            if first_bone == NO_BONES {
                continue;
            }
            let turned = camera
                .and_then(|camera| self.effects_for(s, camera))
                .and_then(|data| record(&data));
            if saved.is_none() && turned.is_none() {
                continue;
            }
            place.copies.push((slot, instances.len() as u32));
            instances.push(Instance {
                world: saved.unwrap_or(s.world),
                record: [turned.unwrap_or(slot), first_bone, 0, 0],
            });
        }
    }

    /// The slots of the run of places that draws now take their extra instances. The instances
    /// of the frame start at `first` in the instance buffer.
    fn draw_from_copies(&mut self, places: &[SavedPlace], first: u32) {
        let copies = places.iter().flat_map(|place| &place.copies);
        self.place_copies.extend(copies.map(|&(slot, index)| (slot, first + index)));
    }

    /// The first instance of the draws of a slot: its own, or its extra one in the run of places
    /// that draws now.
    fn first_instance_of(&self, slot: u32) -> u32 {
        if self.place_copies.is_empty() {
            return slot;
        }
        self.place_copies.get(&slot).copied().unwrap_or(slot)
    }

    /// The first bone of a slot of the instance, for a slot made again.
    fn bones_first_of(&self, id: u32, needed: u32) -> u32 {
        self.bones_of
            .get(&id)
            .map_or(NO_BONES, |&(first, count)| slot_bones(first, count, needed))
    }

    /// The origin of the set follows the camera of the world: `camera` is the exact
    /// position of the camera of a relative scene, or [`None`] for a scene that is not
    /// relative. Returns true when the origin changed.
    ///
    /// In a relative scene the origin is the camera. When the camera's place is not the origin
    /// to the bit, every slot that is not skinned gets its translation again: its exact place
    /// less the camera in 64 bits, rounded one time, which is the arithmetic of a record draw
    /// (`stream::draw_data`, whose view has no translation). The lights are made again, the
    /// bones are marked, and the plain effect entries follow in `turn_effects`. The instances
    /// are written whole and the records are not: no draw of the table reads its record's copy
    /// of the matrix (`vs` of shader.wgsl takes the instance's, and a skinned draw the table's
    /// palette), and a held draw is a copy of the slot of each frame (`retained_hold`).
    ///
    /// `copy` is the renderer's kept copy of the instance buffer's segment of the table. At a
    /// change of the place the three numbers of a slot go into its entry there too, when the
    /// copy has that entry (the slot's number is under the copy's length), so the upload has
    /// no entry to make again for the new origin. An entry that the copy does not have yet is
    /// of a slot that is new in the frame: the upload makes it from the slot.
    ///
    /// When the scene changes kind (relative, or in the space of the world), everything is
    /// made again and both segments are written whole; the copy is not touched here.
    pub fn rebase(&mut self, camera: Option<[f64; 3]>, known: &FxHashMap<u32, [u8; 104]>, copy: &mut [Instance]) -> bool {
        let (relative, target) = match camera {
            Some(camera) => (true, camera),
            None => (false, [0.0; 3]),
        };
        // The test of the kind comes first: a scene with no origin keeps the space of the world.
        let kind_changes = relative != self.relative;
        if !kind_changes && (!relative || target.map(f64::to_bits) == self.origin.map(f64::to_bits)) {
            return false;
        }
        self.relative = relative;
        self.origin = target;
        // The bones are made again for the new origin at the upload; a skinned slot keeps the
        // identity.
        self.bones_dirty = true;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(slot) = slot else { continue };
            if slot.flags & INSTANCE_SKINNED != 0 {
                continue;
            }
            // The slot's matrix only: the record's copy goes untouched. No draw of the table
            // reads it (every retained record has bit 2 of `light_range.w`, the world from the
            // instance), a held draw takes the slot's matrix (`Slot::held_record`), and a walk
            // of every slot through the box of its record costs more than the walk itself. The insert and `update_place` still write both, so the record
            // shows the place its draw was made at.
            let place: [f32; 3] = core::array::from_fn(|i| (slot.exact[i] - target[i]) as f32);
            slot.world[12..15].copy_from_slice(&place);
            if !kind_changes {
                if let Some(entry) = copy.get_mut(index) {
                    entry.world[12..15].copy_from_slice(&place);
                }
            }
        }
        let origin = self.light_origin();
        for (key, &slot) in &self.light_slot_of {
            if let Some(values) = known.get(key) {
                self.light_values[slot as usize] = light_data(values, origin);
            }
        }
        if kind_changes {
            self.all_dirty = true;
            self.counts.kind_changes += 1;
        } else {
            self.instances_dirty = true;
            self.counts.rebases += 1;
        }
        true
    }

    /// The entries of the frame's changed and moved slots, made again in the kept copy of the
    /// instance buffer's segment (`copy`), which grows to `room` entries. After it `moved`
    /// holds both lists, sorted, each slot one time. The lists hold no slot at or past `room`
    /// ([`Renderer::retained_upload`] drops those before).
    fn changed_entries_into(&mut self, copy: &mut Vec<Instance>, room: usize) {
        self.moved.extend_from_slice(&self.dirty);
        self.moved.sort_unstable();
        self.moved.dedup();
        if copy.len() < room {
            copy.resize(room, Instance::zeroed());
        }
        for &i in &self.moved {
            if let Some(slot) = self.slots[i as usize].as_ref() {
                copy[i as usize] = slot_instance(i as usize, slot);
            }
        }
    }

    /// The live slots under `room` whose entry in the kept copy is not, to the byte, the entry
    /// that the slot makes now. None after an upload: that is what lets a change of the
    /// origin's place write the copy as it is. An empty slot has no entry to make (its old one
    /// stays in the copy; no draw names an empty slot).
    fn stale_entries(&self, copy: &[Instance], room: usize) -> Vec<u32> {
        self.slots
            .iter()
            .take(room)
            .enumerate()
            .filter_map(|(i, slot)| {
                let made = slot_instance(i, slot.as_ref()?);
                let kept = copy.get(i).map(bytemuck::bytes_of);
                (kept != Some(bytemuck::bytes_of(&made))).then_some(i as u32)
            })
            .collect()
    }

    /// The view of a scene for the instances: the view of the game, with its translation
    /// made for the origin of the set. `camera` is the exact position of the camera (the
    /// origin of the scene), or [`None`] for a scene that has no origin: its view is in the
    /// space of the world, and a relative set needs `view * T(origin)` (the stored position of
    /// an instance is its world position less the origin of the set).
    pub fn scene_view(&self, view: &[f32; 16], camera: Option<[f64; 3]>) -> [f32; 16] {
        if !self.relative {
            return *view;
        }
        let o = self.origin;
        let mut out = *view;
        for c in 0..3 {
            out[12 + c] = match camera {
                Some(camera) => {
                    let d = [o[0] - camera[0], o[1] - camera[1], o[2] - camera[2]];
                    d[0] * view[c] as f64 + d[1] * view[4 + c] as f64 + d[2] * view[8 + c] as f64
                }
                None => view[12 + c] as f64 + o[0] * view[c] as f64 + o[1] * view[4 + c] as f64 + o[2] * view[8 + c] as f64,
            } as f32;
        }
        out
    }

    /// The ids of the instances of the table.
    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.instances.keys().copied()
    }

    /// The slots of the passes of the instance, in the order they were made; none when the
    /// table does not hold it.
    fn slots_of(&self, id: u32) -> Option<&Vec<u32>> {
        self.instances.get(&id).map(|held| &held.slots)
    }

    /// The bound of the instance's first slot.
    pub fn first_slot_bound(&self, id: u32) -> Option<[f32; 4]> {
        let &slot = self.slots_of(id)?.first()?;
        self.slots[slot as usize].as_ref().map(|s| s.bound)
    }

    /// The texture handles that the slots pinned, a handle once for each use.
    pub fn pinned_textures(&self) -> impl Iterator<Item = u32> + '_ {
        self.slots
            .iter()
            .flatten()
            .flat_map(|s| s.pinned)
            .filter(|&handle| handle != 0)
    }

    /// The record `INSTANCE_SHOWN`: the instances that the engine displayed in the main view
    /// since the last record. It replaces the last list. An id that comes again is taken once.
    pub fn set_shown(&mut self, ids: impl IntoIterator<Item = u32>) {
        self.clear_shown();
        for id in ids {
            if self.shown_ids.insert(id) {
                self.shown.push(id);
            }
        }
        self.counts.shown_lists += 1;
        self.counts.shown_ids += self.shown.len() as u64;
    }

    /// At the start of a frame: the buckets and the cast groups that no slot names since the last
    /// frame free their indexes ([`BucketTable::frame_start`]).
    pub fn free_unused_buckets(&mut self) {
        self.bucket_table.frame_start();
        self.cast_group_table.frame_start();
    }

    /// The frame starts with no list: a frame without a record draws nothing from an old one.
    pub fn clear_shown(&mut self) {
        self.shown.clear();
        self.shown_ids.clear();
    }

    /// The engine displayed the instance in the main view: the last list has it.
    pub fn listed(&self, id: u32) -> bool {
        self.shown_ids.contains(&id)
    }

    /// The extension may hold the slot's instance in the main view: the engine displayed it
    /// there, and its bound is in the planes of the world's view.
    fn may_hold(&self, s: &Slot, planes: &[[f32; 4]; 6]) -> bool {
        self.listed(s.id) && in_view(&s.bound, planes)
    }

    /// The light of the game with this key changed: its retained value, when the instances
    /// use it.
    pub fn light_changed(&mut self, key: u32, values: &[u8]) {
        if let Some(&slot) = self.light_slot_of.get(&key) {
            // In the space of the set, as the slot was made.
            let origin = self.light_origin();
            self.light_values[slot as usize] = light_data(values, origin);
            self.light_dirty.push(slot);
            if self.world_keys.contains(&key) {
                self.keep_world_light(key, crate::lights::PlacedLight::of_record(key, slot, values));
            }
        }
    }

    /// The cast of the instance's slots into the sun's shadow map goes on or off
    /// ([`tag::INSTANCE_CAST`]), and so for the slots that it gets later.
    pub fn set_cast(&mut self, id: u32, on: bool) {
        if on {
            self.cast_off.remove(&id);
        } else {
            self.cast_off.insert(id);
        }
        let Some(slots) = self.instances.get(&id).map(|held| &held.slots) else {
            return;
        };
        for &slot in slots {
            if let Some(s) = self.slots[slot as usize].as_mut() {
                s.no_cast = !on;
            }
        }
    }

    /// The instances whose cast is off now.
    pub fn cast_off_count(&self) -> usize {
        self.instances
            .values()
            .filter(|held| {
                let slots = &held.slots;
                slots
                    .iter()
                    .any(|&slot| self.slots[slot as usize].as_ref().is_some_and(|s| s.no_cast))
            })
            .count()
    }

    /// The lights of the world that are on: a slot for each key that has values.
    pub fn set_world_lights(&mut self, keys: &[u32], known: &FxHashMap<u32, [u8; 104]>) {
        let before = std::mem::take(&mut self.world_keys);
        for &key in keys {
            if self.light_slot(key, known).is_some() {
                self.world_keys.push(key);
            }
        }
        // A key that left the set (its cell went) goes from the world runs near its kept place
        // (verdict 583 C1); a key that came, or moved since, goes into those near its place.
        for key in before {
            if !self.world_keys.contains(&key) {
                self.keep_world_light(key, None);
            }
        }
        for i in 0..self.world_keys.len() {
            let key = self.world_keys[i];
            let placed = self
                .light_slot_of
                .get(&key)
                .zip(known.get(&key))
                .and_then(|(&slot, values)| crate::lights::PlacedLight::of_record(key, slot, values));
            self.keep_world_light(key, placed);
        }
    }

    /// Whether the light of `key` is a point light among the world's lights.
    pub(crate) fn is_world_point_light(&self, key: u32) -> bool {
        self.world_kept.contains_key(&key)
    }

    /// The slots of the point lights of the world in `light_values` (a directional light
    /// stays with the draws that have it).
    pub fn world_light_slots(&self) -> Vec<u32> {
        self.world_keys
            .iter()
            .filter_map(|key| self.light_slot_of.get(key).copied())
            .filter(|&slot| self.is_point_light_slot(slot))
            .collect()
    }

    /// Whether the set of the world's lights has a point light: the test of
    /// `world_light_slots` without the list.
    pub(crate) fn has_world_lights(&self) -> bool {
        self.world_keys
            .iter()
            .filter_map(|key| self.light_slot_of.get(key).copied())
            .any(|slot| self.is_point_light_slot(slot))
    }

    fn is_point_light_slot(&self, slot: u32) -> bool {
        self.light_values.get(slot as usize).is_some_and(|l| l.position[3] != 3.0)
    }

    /// The point lights of the world that are on, with their absolute places and reaches from
    /// the game's records (`known`), into `out` (addendum 11: never from `light_values`, which
    /// each rebase writes again).
    pub fn world_placed(&self, known: &FxHashMap<u32, [u8; 104]>, out: &mut Vec<crate::lights::PlacedLight>) {
        out.clear();
        out.extend(self.world_keys.iter().filter_map(|key| {
            let slot = *self.light_slot_of.get(key)?;
            crate::lights::PlacedLight::of_record(*key, slot, known.get(key)?)
        }));
    }

    /// The point lights of the world that are on, for the extension's lights (W788): the values
    /// of `shaded` (the table's lights as the extension shaded them for the main view, by slot;
    /// a list of another length, made before the table's lights changed, gives the values of the
    /// records); the positions relative to `origin`, the origin of the extension's scene
    /// (absolute without one). Empty when the set has no point light.
    pub(crate) fn world_point_lights(&self, shaded: &[LightData], origin: Option<[f64; 3]>) -> Vec<LightData> {
        let values = if shaded.len() == self.light_values.len() {
            shaded
        } else {
            &self.light_values
        };
        let from = self.light_origin().unwrap_or([0.0; 3]);
        let to = origin.unwrap_or([0.0; 3]);
        self.world_light_slots()
            .into_iter()
            .map(|slot| {
                let mut light = values[slot as usize];
                for axis in 0..3 {
                    light.position[axis] = (light.position[axis] as f64 + from[axis] - to[axis]) as f32;
                }
                light
            })
            .collect()
    }

    /// The line source `lights` of the debug views: a sphere for each point light of the world
    /// that is on, at its absolute place from the game's record (`known`), with the reach that
    /// the draws use (W587). A light with an end (the extension's fade, in `shaded`: the
    /// table's lights as the extension shaded them for the main view, by slot, as the clusters
    /// read them): its reach in the clusters ([`crate::lights::world_bin_reach`]), in
    /// [`LIGHT_WITH_END`]. A light with no end: the radius by which it reaches a draw's bound
    /// ([`crate::lights::PlacedLight::of_record`], the test of `world_lights_in_reach`), in
    /// [`LIGHT_WITH_NO_END`]. Returns the numbers of the two kinds.
    pub(crate) fn world_light_lines(
        &self,
        known: &FxHashMap<u32, [u8; 104]>,
        shaded: Option<&[LightData]>,
        list: &mut crate::debug_lines::LineList,
    ) -> [u32; 2] {
        let mut counts = [0u32; 2];
        for key in &self.world_keys {
            let (Some(&slot), Some(record)) = (self.light_slot_of.get(key), known.get(key)) else {
                continue;
            };
            let Some(placed) = crate::lights::PlacedLight::of_record(*key, slot, record) else {
                continue;
            };
            let end = shaded
                .and_then(|lights| lights.get(slot as usize))
                .and_then(crate::lights::world_bin_reach);
            let (radius, color, kind) = match end {
                Some(reach) => (reach, LIGHT_WITH_END, 0),
                None => (placed.reach, LIGHT_WITH_NO_END, 1),
            };
            list.sphere(placed.place, f64::from(radius), color, crate::debug_lines::LineGroup::Tested);
            counts[kind] += 1;
        }
        counts
    }

    /// The line source `bounds` is on (or off) for the frame that starts: its main view keeps
    /// its drawn slots. The slots of an earlier frame go.
    pub(crate) fn keep_main_drawn(&mut self, on: bool) {
        self.keep_main_drawn = on;
        self.main_drawn.clear();
    }

    /// The line source `bounds` of the debug views: the cull sphere of each slot that the main
    /// view of this frame drew (the verdict "drawn"), the sphere that decides whether the shape
    /// is cut. The bounds are the engine's, in the space of the world. One sphere for each
    /// instance (its slots share the bound), the nearest to `eye` first, at most
    /// [`BOUNDS_MOST`]. The colour is that of the kind of draw: [`BOUND_PLAIN`],
    /// [`BOUND_BLEND`] (a blend that the engine sorts) or [`BOUND_SKINNED`]. Returns the
    /// spheres drawn and the instances drawn.
    pub(crate) fn bound_lines(&self, eye: [f64; 3], list: &mut crate::debug_lines::LineList) -> [u32; 2] {
        let mut seen = std::collections::HashSet::new();
        let mut spheres: Vec<(f64, &Slot)> = self
            .main_drawn
            .iter()
            .filter_map(|&slot| self.slots.get(slot as usize)?.as_ref())
            .filter(|s| seen.insert(s.id))
            .map(|s| {
                let distance: f64 = (0..3).map(|i| (f64::from(s.bound[i]) - eye[i]).powi(2)).sum();
                (distance, s)
            })
            .collect();
        let instances = spheres.len() as u32;
        spheres.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        spheres.truncate(BOUNDS_MOST);
        for (_, s) in &spheres {
            let color = if s.flags & INSTANCE_SKINNED != 0 {
                BOUND_SKINNED
            } else if s.sorted {
                BOUND_BLEND
            } else {
                BOUND_PLAIN
            };
            let centre = core::array::from_fn(|i| f64::from(s.bound[i]));
            list.sphere(centre, f64::from(s.bound[3]), color, crate::debug_lines::LineGroup::Tested);
        }
        [spheres.len() as u32, instances]
    }

    /// The translation from the space of the set (the positions of `light_values`) to the
    /// space relative to `camera`, or to the world without a camera.
    pub fn set_to_scene(&self, camera: Option<[f64; 3]>) -> [f64; 3] {
        let o = self.light_origin().unwrap_or([0.0; 3]);
        let c = camera.unwrap_or([0.0; 3]);
        [o[0] - c[0], o[1] - c[1], o[2] - c[2]]
    }

    /// The light of the game with this key is destroyed. Its slot gives no light until a new
    /// light with the key comes (`light_changed`): a run that still names the key adds nothing.
    pub fn light_gone(&mut self, key: u32) {
        if let Some(&slot) = self.light_slot_of.get(&key) {
            let light = &mut self.light_values[slot as usize];
            light.diffuse = [0.0; 4];
            light.ambient = [0.0; 4];
            self.light_dirty.push(slot);
        }
        self.keep_world_light(key, None);
    }

    fn light_slot(&mut self, key: u32, known: &FxHashMap<u32, [u8; 104]>) -> Option<u32> {
        if let Some(&slot) = self.light_slot_of.get(&key) {
            return Some(slot);
        }
        let values = known.get(&key)?;
        let slot = self.light_values.len() as u32;
        let origin = self.light_origin();
        self.light_values.push(light_data(values, origin));
        self.light_slot_of.insert(key, slot);
        self.light_dirty.push(slot);
        Some(slot)
    }

    /// The lights of the instance: a run of indexes for its slots.
    pub fn set_lights(&mut self, id: u32, keys: &[u32], ambient: Option<u32>, known: &FxHashMap<u32, [u8; 104]>) {
        if let Some(ambient) = ambient {
            self.ambient_of.insert(id, ambient);
        }
        if !self.instances.contains_key(&id) {
            return;
        }
        // The new run takes its own range; the old one is free after it. The slots' world runs
        // hold copies of the engine's run, and each slot is made stale below.
        let mut run = std::mem::take(&mut self.run_scratch);
        run.clear();
        for &key in keys {
            if let Some(slot) = self.light_slot(key, known) {
                run.push(slot);
            }
        }
        let range = self.put_light_run(&run);
        self.run_scratch = run;
        let (first, count) = (range.start, range.end - range.start);
        let held = self
            .instances
            .get_mut(&id)
            .expect("the instance is in the table, tested above");
        held.keys.clear();
        held.keys.extend_from_slice(keys);
        let old = held.engine_run.replace(range);
        let slots = held.slots.clone();
        if let Some(old) = old {
            self.light_runs.give(old);
        }
        for slot in slots {
            if let Some(s) = self.slots[slot as usize].as_mut() {
                // An emissive-only slot keeps no light and a black ambient.
                let count = if s.no_lights { 0 } else { count };
                s.engine_run = [first, count];
                if s.no_lights {
                    s.data.scene_ambient = [0.0, 0.0, 0.0, 1.0];
                } else if let Some(ambient) = ambient {
                    s.data.scene_ambient = crate::d3d::color(ambient);
                }
                self.dirty.push(slot);
            }
            // The world run takes the directional lights of this run: it is made again.
            self.world_stale_slot(slot);
            self.point_slot(slot);
        }
    }

    /// Puts a run into `light_indexes` at a range of its own, and returns the range. The list
    /// grows when no free range holds the run ([`crate::ranges::Ranges::grow_for`]): the
    /// ranges in use stay where they are.
    fn put_light_run(&mut self, run: &[u32]) -> std::ops::Range<u32> {
        let len = run.len() as u32;
        let range = match self.light_runs.take(len) {
            Some(range) => range,
            None => {
                let size = self.light_runs.grow_for(len);
                self.light_indexes.resize(size as usize, 0);
                self.counts.light_list_grows += 1;
                self.light_runs.take(len).expect("the grown list holds the run")
            }
        };
        self.light_indexes[range.start as usize..range.end as usize].copy_from_slice(run);
        self.light_indexes_dirty |= len != 0;
        range
    }

    /// The world run of the slot is stale: it is made at the next refresh when its kind takes a
    /// world run ([`RetainedSet::world_kinds`]). A slot that does not keeps no run, and gets one
    /// when its kind does.
    fn world_stale_slot(&mut self, slot: u32) {
        let Some(s) = self.slots[slot as usize].as_mut() else { return };
        if let Some([first, count]) = s.world_run.take() {
            self.light_runs.give(first..first + count);
        }
        if self.world_kinds() != 0 {
            self.world_stale.push(slot);
        }
    }

    /// The kinds of slot that draw with their world run: those lit for each vertex in the mode
    /// `world`, and those lit for each pixel while the world has point lights with no end.
    fn world_kinds(&self) -> u8 {
        self.vertex_kinds | self.pixel_kinds
    }

    /// Points the slot's record at its world run or at its engine's run, and marks it for the
    /// upload when that changes. A slot that takes the world run but has none yet keeps the
    /// engine's run until the refresh makes it.
    fn point_slot(&mut self, slot: u32) {
        let Some(s) = self.slots[slot as usize].as_ref() else { return };
        let run = match s.world_run {
            Some(run) if s.takes_world_run(self.world_kinds()) => run,
            _ => s.engine_run,
        };
        let s = self.slots[slot as usize].as_mut().expect("the slot is there");
        if s.data.light_range[0..2] != run[..] || s.data.counts[0] != run[1] {
            s.data.light_range[0] = run[0];
            s.data.light_range[1] = run[1];
            s.data.counts[0] = run[1];
            self.dirty.push(slot);
        }
    }

    /// Makes the world runs of the slots (W554, addenda 5, 6, 11 and verdict 583 C1; W587),
    /// before the upload of the frame. `vertex_kinds` are the kinds lit for each vertex in the
    /// mode `world`, `pixel_kinds` the kinds lit for each pixel while the world has point lights
    /// with no end ([`slot_kind`]; 0 otherwise). A change of them points every slot again. A
    /// world light that moved, came or went makes stale the runs whose slot bound meets its old
    /// or its new sphere. The same refresh serves both: a new bound, a new engine run, a new
    /// slot and a moved light make a run stale whatever its kind.
    pub fn refresh_world_runs(&mut self, vertex_kinds: u8, pixel_kinds: u8) {
        if (vertex_kinds, pixel_kinds) != (self.vertex_kinds, self.pixel_kinds) {
            // No move is noted while no kind takes the world runs: every run is made again.
            self.vertex_kinds = vertex_kinds;
            self.pixel_kinds = pixel_kinds;
            self.world_stale.clear();
            self.world_moves.clear();
            self.counts.vertex_world_repoints += 1;
            let kinds = self.world_kinds();
            for slot in 0..self.slots.len() as u32 {
                let Some(s) = self.slots[slot as usize].as_mut() else {
                    continue;
                };
                if let Some([first, count]) = s.world_run.take() {
                    self.light_runs.give(first..first + count);
                }
                if s.takes_world_run(kinds) {
                    self.world_stale.push(slot);
                }
                self.point_slot(slot);
            }
        }
        let moves = std::mem::take(&mut self.world_moves);
        if self.world_kinds() == 0 {
            return;
        }
        self.counts.vertex_world_changed_lights += moves.len() as u64;
        if !moves.is_empty() {
            for slot in 0..self.slots.len() as u32 {
                let Some(s) = self.slots[slot as usize].as_ref() else {
                    continue;
                };
                if s.world_run.is_none() {
                    continue;
                }
                let centre = [s.bound[0] as f64, s.bound[1] as f64, s.bound[2] as f64];
                let radius = s.bound[3];
                self.counts.vertex_world_tests += moves.len() as u64;
                if moves.iter().any(|(old, new)| {
                    [old, new]
                        .iter()
                        .any(|light| light.is_some_and(|light| light.meets(centre, radius)))
                }) {
                    self.world_stale_slot(slot);
                }
            }
        }
        if self.world_stale.is_empty() {
            return;
        }
        let placed: Vec<crate::lights::PlacedLight> = self.world_kept.values().copied().collect();
        let mut in_reach = std::mem::take(&mut self.world_in_reach);
        for slot in std::mem::take(&mut self.world_stale) {
            let Some(s) = self.slots[slot as usize].as_ref() else {
                continue;
            };
            if s.world_run.is_some() || !s.takes_world_run(self.world_kinds()) {
                continue;
            }
            let pixel = s.takes_world_run(self.pixel_kinds);
            let (engine, bound) = (s.engine_run, s.bound);
            // The engine's run stays in front (W554 addendum 17): its point lights are the
            // engine's choice for the instance, also those beyond this slot's bound.
            let own = engine[0] as usize..(engine[0] + engine[1]) as usize;
            let own_points = self.light_indexes[own.clone()]
                .iter()
                .filter(|&&light| self.light_values.get(light as usize).is_none_or(|l| l.position[3] != 3.0))
                .count();
            let centre = [bound[0] as f64, bound[1] as f64, bound[2] as f64];
            let dropped = crate::lights::world_lights_in_reach(
                &placed,
                |light| self.light_indexes[own.clone()].contains(&light.slot),
                crate::lights::world_room(own_points),
                centre,
                bound[3],
                &mut in_reach,
            );
            let mut run = std::mem::take(&mut self.run_scratch);
            run.clear();
            run.extend_from_slice(&self.light_indexes[own]);
            run.extend(in_reach.iter().map(|&i| placed[i].slot));
            let range = self.put_light_run(&run);
            self.run_scratch = run;
            let (first, count) = (range.start, range.end - range.start);
            if pixel {
                self.counts.pixel_world_runs += 1;
                self.counts.pixel_world_dropped += dropped as u64;
                self.counts.pixel_world_most = self.counts.pixel_world_most.max(count);
            } else {
                self.counts.vertex_world_dropped += dropped as u64;
            }
            if let Some(s) = self.slots[slot as usize].as_mut() {
                s.world_run = Some([first, count]);
            }
            self.point_slot(slot);
            self.counts.vertex_world_rebuilds += 1;
        }
        self.world_in_reach = in_reach;
    }

    /// Keeps the place and the reach of a world light from its record, and notes a move when
    /// they changed (`new` [`None`]: the light went).
    fn keep_world_light(&mut self, key: u32, new: Option<crate::lights::PlacedLight>) {
        let old = match new {
            Some(light) => self.world_kept.insert(key, light),
            None => self.world_kept.remove(&key),
        };
        let same = match (old, new) {
            (Some(old), Some(new)) => old.place == new.place && old.reach == new.reach,
            (None, None) => true,
            _ => false,
        };
        if !same && self.world_kinds() != 0 {
            self.world_moves.push((old, new));
        }
    }
}

fn in_view(bound: &[f32; 4], planes: &[[f32; 4]; 6]) -> bool {
    planes
        .iter()
        .all(|p| p[0] * bound[0] + p[1] * bound[1] + p[2] * bound[2] + p[3] >= -bound[3])
}

/// What a view does with a listed slot, in the order of the tests ([`RetainedSet::collect_order`]).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Verdict {
    /// The slot holds no instance.
    Gone,
    /// The extension holds the instance (`Extension::claims`).
    Held,
    /// A skinned slot whose bones did not come yet.
    WithoutBones,
    /// The bound is out of the view's planes.
    Culled,
    Drawn,
}

fn slot_verdict(cull: &CullEntry, tests_planes: bool, planes: &[[f32; 4]; 6]) -> Verdict {
    if cull.state & CULL_LIVE == 0 {
        return Verdict::Gone;
    }
    if cull.state & CULL_HELD != 0 {
        return Verdict::Held;
    }
    if cull.state & CULL_WITHOUT_BONES != 0 {
        return Verdict::WithoutBones;
    }
    if tests_planes && !in_view(&cull.bound, planes) {
        return Verdict::Culled;
    }
    Verdict::Drawn
}

/// The slots of the listed instances that a view draws ([`Slot::in_view`]; `land_view`:
/// [`RetainedView::land`]), in the list's order and then in the order of each instance's slots,
/// each with the number of its pass: its place among those slots of its instance. An id that the
/// table does not have gives none.
fn listed_passes<'a>(
    shown: &'a [u32],
    instances: &'a FxHashMap<u32, InstanceEntry>,
    slots: &'a [Option<Slot>],
    land_view: bool,
) -> impl Iterator<Item = (u32, u32)> + 'a {
    shown.iter().filter_map(|id| instances.get(id)).flat_map(move |held| {
        let all = &held.slots;
        all.iter()
            .copied()
            .filter(move |&slot| slots[slot as usize].as_ref().is_none_or(|s| s.in_view(land_view)))
            .enumerate()
            .map(|(pass, slot)| (pass as u32, slot))
    })
}

/// The square of 512 units of a land shape (W811): `floor(x / 512)` and `floor(y / 512)` of the
/// centre of its bound in the world, as the plugin keys the squares of the land grid. The record
/// of a land variant holds it ([`crate::data::DrawData::land`]).
fn land_square(bound: &[f32; 4]) -> [i32; 4] {
    let square = |at: f32| (at / 512.0).floor() as i32;
    [square(bound[0]), square(bound[1]), 0, 0]
}

/// A light as the shader has it, from the `D3DLIGHT8` of 26 words of its record (after
/// the key). `origin`: the position is made relative to it.
/// Engine-rules R12 (the skill wgpu-renderer-dev).
pub fn light_data(l: &[u8], origin: Option<[f64; 3]>) -> LightData {
    let mut position: [f32; 3] = floats(l, 13 * 4);
    if let Some(origin) = origin {
        for axis in 0..3 {
            position[axis] = (position[axis] as f64 - origin[axis]) as f32;
        }
    }
    let direction: [f32; 3] = floats(l, 16 * 4);
    let attenuation: [f32; 3] = floats(l, 21 * 4);
    LightData {
        diffuse: floats(l, 4),
        ambient: floats(l, 9 * 4),
        position: [position[0], position[1], position[2], word(l, 0) as f32],
        direction: [direction[0], direction[1], direction[2], float(l, 19 * 4)],
        attenuation: [attenuation[0], attenuation[1], attenuation[2], float(l, 20 * 4)],
        // The engine keeps the radius of a point light in its specular colour (written by
        // `game_dynamicLightTest` 0x4D3039, read back at 0x4D3150 and by
        // `game_getLightRadiusFromSpecular` 0x4D1B80): the first specular word.
        cone: [
            (float(l, 24 * 4) * 0.5).cos(),
            (float(l, 25 * 4) * 0.5).cos(),
            float(l, 5 * 4),
            0.0,
        ],
    }
}

/// A draw begins the world of a view of its own ([`Player::view_world_items`]), by the main
/// view's rule (`plan::world_draw`): a draw that is not the sky, after a draw of the sky or with
/// the sky hidden. A scene whose walk the stream marks (`walk_marked`) begins it at the event
/// only, with the sky hidden too.
pub(crate) fn view_world_begins(sky: bool, sky_hidden: bool, walk_marked: bool, sky_seen: bool) -> bool {
    !sky && !walk_marked && (sky_hidden || sky_seen)
}

/// A draw of the game is a draw of the scene's world that reaches the target before the world
/// of the scene begins ([`Player::note_early_world_draws`]): not the sky, after a draw of the sky
/// or with the sky hidden, not held for the world's start (`held`), the world not begun, and not
/// the draw that begins it ([`view_world_begins`]). `extension_world`: the scene is a view of
/// its own or the world scene of the back buffer, and the extension draws the parts that the
/// world's start orders.
pub(crate) fn world_draw_is_early(
    extension_world: bool,
    held: bool,
    sky: bool,
    sky_hidden: bool,
    walk_marked: bool,
    sky_seen: bool,
    world_begun: bool,
) -> bool {
    extension_world
        && !held
        && !world_begun
        && (sky_seen || sky_hidden)
        && !sky
        && !view_world_begins(sky, sky_hidden, walk_marked, sky_seen)
}

/// A place begins the world of a view of its own when its instance is not of the sky: the
/// engine walks the sky root first, and the sky's instances have places too. `class` is the
/// class of the instance's record; a place of an instance with no record begins nothing.
pub(crate) fn place_begins_world(class: Option<u32>) -> bool {
    class.is_some_and(|class| !crate::engine::scene::sky_class(class))
}

/// The place of a pipeline among those of the depth pass or of the normals: its stage key, then its
/// vertices and its faces.
fn pipeline_rank(key: &PipelineKey) -> u64 {
    u64::from(key.stages) << 40
        | u64::from(key.fvf & 0xFFFF) << 24
        | u64::from(key.stride & 0xFF) << 16
        | u64::from(key.topology & 0xFF) << 8
        | u64::from(key.cull & 0xFF)
}

/// The `D3DRS_FILLMODE` of a wireframe ([`PipelineKey::fill`]).
const WIREFRAME_FILL: u32 = 2;

/// How a view changes the keys and the matrices of the retained draws.
#[derive(Clone, Copy)]
pub struct RetainedView {
    pub scene_slot: u32,
    /// The classes the view draws, one bit for each.
    pub classes: u32,
    pub planes: [[f32; 4]; 6],
    pub flip_cull: bool,
    pub force_depth_test: bool,
    pub target: Option<u32>,
    /// The samples for each pixel of the targets of the pass ([`PipelineKey::samples`]).
    pub samples: u32,
    /// The water-plane split of the main view (`Player::split_slots`), or [`None`].
    pub split: Option<SplitSlot>,
    /// The view draws the land variants in the place of the passes of their shapes (W811,
    /// [`LandRole`]): only the main view's walk of the table, while the land grid is active
    /// ([`crate::land_grid::LandGrid::active`]).
    pub land: bool,
}

/// The slots of an instance that a run of the table's entries draws ([`RetainedSet::entries_of`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct EntryFilter {
    /// The slots that the extension holds draw too: a view of its own whose kind draws them
    /// ([`ViewKind::draws_held`]).
    pub(crate) held: bool,
    /// Only the slots that the table sorts: the places of the sorted blends in the engine's
    /// queue, the slots as they are. Else every slot that a view of its own draws: the passes of
    /// a land shape, not its variant ([`Slot::in_view`]).
    pub(crate) sorted: bool,
}

impl EntryFilter {
    /// The sorted blends of a place in the engine's queue.
    pub(crate) const PLACED: EntryFilter = EntryFilter {
        held: false,
        sorted: true,
    };

    /// The slots of a place of a view of its own; with `held`, those the extension holds too.
    pub(crate) const fn view(held: bool) -> EntryFilter {
        EntryFilter { held, sorted: false }
    }
}

/// A texture with a slot of the arrays that stays from frame to frame ([`Renderer::pin_texture`]):
/// its slot is its index plus 1. `uses` counts the stages of the retained slots that name it;
/// a free entry has the handle 0 and the white view. An entry with a handle and no use keeps its
/// texture for a later use ([`IDLE_SLOTS`]).
pub struct PinnedTexture {
    pub handle: u32,
    pub view: Rc<wgpu::TextureView>,
    pub uses: u32,
}

impl Player {
    /// Takes the order of the table's unsorted draws one time, when the renderer is made
    /// (W563): the switch `MGE_XE_TABLE_ORDER`, else the extension's setting
    /// `render.table_order` (`setting`), else the default ([`table_order::TableOrder::pick`]).
    /// Prints the route line, which the merge step's stage "table order" reads, and the line
    /// of its source.
    pub(crate) fn take_table_order(&mut self, setting: Option<table_order::TableOrder>) {
        let (order, source) = table_order::TableOrder::pick(crate::switches::switches().table_order, setting);
        self.retained.table_order = order;
        println!("{}", order.route_line());
        println!("table order from: {source}");
    }

    /// The extension's settings that the renderer keeps for the session, in the live mode and
    /// in a replay: the filters, the tone mode, the table's order, the time of the made mip
    /// levels (none in a replay) and the ground blend. The settings of the device and of the
    /// window are taken where they are made; each mode puts its own overrides into `settings`
    /// first.
    pub(crate) fn take_settings(&mut self, settings: ExtensionSettings) {
        self.renderer.anisotropy = settings.anisotropy;
        self.renderer.sky_map_filter = settings.sky_map_filter;
        self.renderer.tone_at_end = settings.tone_at_end;
        self.renderer.pbr = crate::switches::switches().pbr.unwrap_or(settings.pbr_materials);
        self.renderer.pbr_smoothness = settings.pbr_smoothness;
        self.land_blend = settings.land_blend;
        self.take_table_order(settings.table_order);
        if crate::switches::switches().made_levels_ms.is_none() {
            if let Some(ms) = settings.made_levels_ms {
                self.renderer.made_levels.take_setting(ms);
            }
        }
    }
}

/// The most slots that keep their texture after its last use, while the game holds the texture. A
/// flipbook gives back a picture and takes the next one at each step: with the slots kept, a turn
/// after the first changes no array, so no group of the arrays is made again (W720). The longest
/// flipbooks seen have 192 and 257 pictures.
pub(crate) const IDLE_SLOTS: usize = 512;

impl Renderer {
    /// A slot of the arrays of the frame that a texture keeps from frame to frame, for the
    /// records of the retained instances: one more use of it. 0 for no texture or no room.
    /// A texture not known yet takes a slot with the white view: its record can come after
    /// the instance that names it (a capture that starts with a purge of the textures, a
    /// texture made again under the same handle), and `set_texture` then puts the view into
    /// the slot. Without the slot the instance drew white until its next record. The lowest
    /// free slot is taken before the room grows, so that the free slots gather at the end,
    /// where `unpin_texture` drops them. The pinned slots and the frame's own textures share
    /// the room; [`FRAME_RESERVE`] slots stay the frame's.
    pub fn pin_texture(&mut self, handle: u32) -> u32 {
        if handle == 0 {
            return 0;
        }
        if let Some(&index) = self.pinned_index.get(&handle) {
            let pinned = &mut self.pinned_textures[index];
            pinned.uses += 1;
            if pinned.uses == 1 {
                self.pinned_idle.retain(|&idle| idle != index);
            }
            return index as u32 + 1;
        }
        // A full room takes the oldest slot that nothing uses.
        if self.pinned_free.is_empty()
            && self.pinned_textures.len() + 1 >= self.array_cap.saturating_sub(crate::FRAME_RESERVE)
        {
            if let Some(index) = self.pinned_idle.pop_front() {
                self.free_slot(index);
            }
        }
        let view = match self.textures.get(&handle) {
            Some(view) => view.clone(),
            None => {
                self.counts.pinned_before_record += 1;
                self.white.clone()
            }
        };
        // `pinned_free` goes from the highest slot to the lowest: `pop` takes the lowest.
        let index = if let Some(index) = self.pinned_free.pop() {
            self.pinned_textures[index] = PinnedTexture {
                handle,
                view: view.clone(),
                uses: 1,
            };
            index
        } else {
            if self.pinned_textures.len() + 1 >= self.array_cap.saturating_sub(crate::FRAME_RESERVE) {
                if self.counts.pinned_over == 0 {
                    println!(
                        "texture slots: the room of {} is full ({} kept, {} for the frame's own draws); textures past it draw white: raise [runtime] renderer_texture_slots of mgeXE.toml",
                        self.array_cap,
                        self.pinned_textures.len(),
                        crate::FRAME_RESERVE
                    );
                }
                self.counts.over_array_cap += 1;
                self.counts.pinned_over += 1;
                return 0;
            }
            self.pinned_textures.push(PinnedTexture {
                handle,
                view: view.clone(),
                uses: 1,
            });
            self.pinned_textures.len() - 1
        };
        // The arrays of the frame in progress hold the pinned slots of its start at their
        // start: a slot among them taken again gets its new view there too. A slot past them
        // is in the arrays from the next frame on: in this frame the frame's own textures
        // hold that place (`texture_slot_in_frame`, `Player::retained_settle_late`).
        let slot = index + 1;
        if index < self.pinned_in_frame && slot < self.frame_texture_views.len() {
            self.frame_texture_views[slot] = view;
            self.frame_texture_slots.entry(handle).or_insert(slot as u32);
        }
        self.pinned_index.insert(handle, index);
        self.counts.pinned_most = self.counts.pinned_most.max(self.pinned_textures.len() as u32);
        self.forget_array_groups(crate::renderer::array_change::PINNED_IN);
        slot as u32
    }

    /// One use less of a pinned texture (a retained slot that named it went). At no use the
    /// slot is free: the white view in its place, and no handle names it. The free slots at
    /// the end of the room go: the room shrinks.
    pub fn unpin_texture(&mut self, handle: u32) {
        if handle == 0 {
            return;
        }
        let Some(&index) = self.pinned_index.get(&handle) else {
            return;
        };
        let pinned = &mut self.pinned_textures[index];
        pinned.uses = pinned.uses.saturating_sub(1);
        if pinned.uses != 0 {
            return;
        }
        // A texture that the game let go, and a rendered one, keep no slot.
        if !self.textures.contains_key(&handle) || self.targets.contains_key(&handle) {
            self.free_slot(index);
            return;
        }
        self.pinned_idle.push_back(index);
        if self.pinned_idle.len() > IDLE_SLOTS {
            if let Some(oldest) = self.pinned_idle.pop_front() {
                self.free_slot(oldest);
            }
        }
    }

    /// The slot of a texture that the game let go becomes free, when nothing uses it.
    pub(crate) fn free_idle_slot(&mut self, handle: u32) {
        let Some(&index) = self.pinned_index.get(&handle) else {
            return;
        };
        if self.pinned_textures[index].uses == 0 {
            self.pinned_idle.retain(|&idle| idle != index);
            self.free_slot(index);
        }
    }

    /// Makes a slot with no use free: its texture goes from the arrays now. The caller took it
    /// out of `pinned_idle`.
    fn free_slot(&mut self, index: usize) {
        let pinned = &mut self.pinned_textures[index];
        let handle = std::mem::take(&mut pinned.handle);
        pinned.view = self.white.clone();
        self.pinned_index.remove(&handle);
        // The arrays stay from frame to frame: the slot lets the texture go now.
        if index < self.pinned_in_frame && index + 1 < self.frame_texture_views.len() {
            self.frame_texture_views[index + 1] = self.white.clone();
            self.forget_array_groups(crate::renderer::array_change::PINNED_OUT);
        }
        let at = self.pinned_free.partition_point(|&free| free > index);
        self.pinned_free.insert(at, index);
        if self.frame_texture_slots.get(&handle) == Some(&(index as u32 + 1)) {
            self.frame_texture_slots.remove(&handle);
        }
        self.counts.textures_unpinned += 1;
        while self.pinned_textures.last().is_some_and(|p| p.handle == 0) {
            let last = self.pinned_textures.len() - 1;
            self.pinned_textures.pop();
            // The highest free slot is the first of the list.
            if self.pinned_free.first() == Some(&last) {
                self.pinned_free.remove(0);
            }
            self.counts.pinned_dropped += 1;
        }
    }

    /// A slot of the table pinned the texture (`pin_texture`).
    pub fn is_pinned(&self, handle: u32) -> bool {
        self.pinned_index.contains_key(&handle)
    }

    /// A slot of the sampler array of the frame that a sampler state keeps.
    pub fn pin_sampler(&mut self, values: [u32; 5]) -> u32 {
        if let Some(slot) = self.pinned_samplers.iter().position(|(v, _)| *v == values) {
            return slot as u32 + 1;
        }
        if self.pinned_samplers.len() + 1 >= self.sampler_cap / 2 {
            return 0;
        }
        let sampler = self.sampler(values);
        self.pinned_samplers.push((values, sampler));
        self.forget_array_groups(crate::renderer::array_change::PINNED_SAMPLER_IN);
        self.pinned_samplers.len() as u32
    }

    /// A slot of `pin_texture` is in the arrays of the frame in progress. A slot that grew
    /// the room after `pin_into_frame` is not.
    pub fn texture_slot_in_frame(&self, slot: u32) -> bool {
        (slot as usize) <= self.pinned_in_frame
    }

    /// A slot of `pin_sampler` is in the sampler array of the frame in progress.
    pub fn sampler_slot_in_frame(&self, slot: u32) -> bool {
        (slot as usize) <= self.pinned_samplers_in_frame
    }

    /// The pinned textures and samplers at the start of the arrays of a frame, in their
    /// slots. After `begin_frame_arrays` cleared the arrays (it returned true).
    pub fn pin_into_frame(&mut self) {
        self.pinned_in_frame = self.pinned_textures.len();
        self.pinned_samplers_in_frame = self.pinned_samplers.len();
        for pinned in &self.pinned_textures {
            let slot = self.frame_texture_views.len() as u32;
            self.frame_texture_views.push(pinned.view.clone());
            if pinned.handle != 0 {
                self.frame_texture_slots.insert(pinned.handle, slot);
            }
        }
        for (values, sampler) in &self.pinned_samplers {
            let slot = self.frame_samplers.len() as u32;
            self.frame_samplers.push(sampler.clone());
            self.frame_sampler_slots.insert(*values, slot);
        }
    }

    /// Room in the segments of the records and the instances for `slots` slots: larger
    /// buffers when short, with the frame's part after the segment. Before the items of a part
    /// of a frame: the part before it has gone to the GPU, and the frame's instances follow
    /// (`Instance::follow_segment`).
    fn retained_room(&mut self, slots: usize) {
        if slots <= self.retained_records {
            return;
        }
        let frame_records = self.record_capacity - self.retained_records;
        // At most the device's limit of a storage binding with the frame's part: the slots
        // past it are not uploaded nor drawn (counted, and said once).
        let segment = slots.next_power_of_two().min(self.record_limit.saturating_sub(frame_records));
        if slots > segment {
            if self.counts.retained_over_limit == 0 {
                println!("draw records: {slots} retained slots, room for {segment}; the slots past it are not drawn");
            }
            self.counts.retained_over_limit = (slots - segment) as u32;
        }
        if segment <= self.retained_records {
            return;
        }
        self.retained_records = segment;
        self.record_capacity = segment + frame_records;
        self.record_buffer = Rc::new(record_buffer(&self.device, self.record_capacity));
        self.record_written = 0;
        self.record_extras = 0;
        self.record_generation = self.record_generation.wrapping_add(1);
        let frame_instances = self.instance_capacity - self.retained_instances;
        self.retained_instances = segment;
        self.instance_capacity = segment + frame_instances;
        self.instance_buffer = instance_buffer(&self.device, self.instance_capacity);
        self.defaults = defaults_buffer(&self.device, self.instance_capacity);
        self.instance_extras = 0;
        self.instance_generation = self.instance_generation.wrapping_add(1);
    }

    /// Writes the entries of the texture effects that changed. A new buffer gets all of them.
    fn upload_effect_entries(&mut self, set: &mut RetainedSet) {
        if set.effect_entries.len() > self.effect_entry_capacity {
            self.effect_entry_capacity = set.effect_entries.len().next_power_of_two();
            self.effect_entry_buffer = effect_entry_buffer(&self.device, self.effect_entry_capacity);
            set.dirty_entries = (0..set.effect_entries.len() as u32).collect();
        }
        set.dirty_entries.sort_unstable();
        set.dirty_entries.dedup();
        for &number in &set.dirty_entries {
            if let Some(entry) = set.effect_entries[number as usize].as_ref() {
                self.queue.write_buffer(
                    &self.effect_entry_buffer,
                    u64::from(number) * EFFECT_ENTRY_BYTES,
                    bytemuck::bytes_of(&entry.matrix),
                );
                set.counts.entry_writes += 1;
            }
        }
        set.dirty_entries.clear();
    }

    /// Writes the segments of the retained instances that changed, before the uploads of
    /// the frame. A new buffer gets the whole segment.
    pub fn retained_upload(&mut self, set: &mut RetainedSet) {
        self.upload_effect_entries(set);
        self.retained_room(set.slots.len());
        let all = set.all_dirty
            || self.record_generation != set.record_generation
            || self.instance_generation != set.instance_generation;
        set.record_generation = self.record_generation;
        set.instance_generation = self.instance_generation;
        set.all_dirty = false;
        // The origin moved to the camera: every instance again, and no record for it.
        let instances = std::mem::take(&mut set.instances_dirty) && !all;
        // The slots that have room (all of them but past the device's limit).
        let room = set.slots.len().min(self.retained_records);
        set.dirty.retain(|&i| (i as usize) < room);
        set.moved.retain(|&i| (i as usize) < room);
        let case_began = std::time::Instant::now();
        if all {
            let mut records = vec![0u8; room * RECORD_SIZE];
            let copy = &mut self.retained_instance_copy;
            copy.clear();
            copy.resize(room, Instance::zeroed());
            for (i, slot) in set.slots.iter().take(room).enumerate() {
                if let Some(slot) = slot {
                    slot.records(i as u32, room, |at, bytes| {
                        let at = at as usize;
                        records[at * RECORD_SIZE..(at + 1) * RECORD_SIZE].copy_from_slice(bytes);
                    });
                    copy[i] = slot_instance(i, slot);
                }
            }
            if !records.is_empty() {
                self.queue.write_buffer(&self.record_buffer, 0, &records);
                self.queue.write_buffer(
                    &self.instance_buffer,
                    0,
                    bytemuck::cast_slice(&self.retained_instance_copy[..]),
                );
            }
            set.dirty.clear();
            set.moved.clear();
        } else {
            set.dirty.sort_unstable();
            set.dirty.dedup();
            for &i in &set.dirty {
                if let Some(slot) = set.slots[i as usize].as_ref() {
                    slot.records(i, room, |at, bytes| {
                        self.queue
                            .write_buffer(&self.record_buffer, (at as usize * RECORD_SIZE) as u64, bytes);
                        self.counts.frame_writes += 1;
                    });
                }
            }
            // The entries of the changed and the moved slots go into the copy.
            let copy = &mut self.retained_instance_copy;
            set.changed_entries_into(copy, room);
            if instances {
                // The origin moved: `rebase` wrote the new place of every slot into the copy, so
                // the copy is the segment as it must be, and it goes up in one write. The changed
                // and the moved slots are in it; the records of the changed slots went up above.
                debug_assert!(
                    set.stale_entries(copy, room).is_empty(),
                    "the kept copy of the instances is not the slots' at a new origin: slots {:?}",
                    set.stale_entries(copy, room)
                );
                if room != 0 {
                    self.queue
                        .write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(&copy[..room]));
                }
                set.moved.clear();
            }
            // Without a new origin the entries go up as runs: slots at most `RUN_GAP` apart share
            // a write (the entries between are the copy's, the same as the buffer's).
            let mut k = 0;
            while k < set.moved.len() {
                let first = set.moved[k] as usize;
                let mut last = first;
                k += 1;
                while k < set.moved.len() && set.moved[k] as usize <= last + 1 + RUN_GAP {
                    last = set.moved[k] as usize;
                    k += 1;
                }
                let run = &copy[first..=last];
                self.queue.write_buffer(
                    &self.instance_buffer,
                    (first * INSTANCE_SIZE) as u64,
                    bytemuck::cast_slice(run),
                );
            }
            // After the case of a new origin the two lists are empty: no run went up here.
            if !instances {
                self.counts.frame_write_seconds += case_began.elapsed().as_secs_f64();
            }
            set.dirty.clear();
            set.moved.clear();
        }
        // Room for the lights (their values go up at the start of the world, shaded by the
        // extension as the lights of a draw) and their indexes.
        if set.light_values.len() > self.retained_light_capacity {
            self.retained_light_capacity = set.light_values.len().next_power_of_two();
            self.retained_light_buffer = retained_light_buffer(&self.device, self.retained_light_capacity);
        }
        set.light_dirty.clear();
        if set.light_indexes_dirty {
            if set.light_indexes.len() > self.light_index_capacity {
                self.light_index_capacity = set.light_indexes.len().next_power_of_two();
                self.light_index_buffer = light_index_buffer(&self.device, self.light_index_capacity);
            }
            // No run is past the end of the last range in use (W711): a new buffer gets all of
            // them too.
            let (end, live) = (set.light_runs.end(), set.light_runs.live());
            if end != 0 {
                self.queue.write_buffer(
                    &self.light_index_buffer,
                    0,
                    bytemuck::cast_slice(&set.light_indexes[..end as usize]),
                );
            }
            set.light_indexes_dirty = false;
            set.counts.note_light_list(end, live, set.light_runs.size());
        }
        // The bones of the skinned instances, in the space of the set: all of them in one
        // write when one changed (the actors in view send theirs each frame).
        if set.bones_dirty {
            set.bones_dirty = false;
            if set.bones.len() > self.retained_bone_capacity {
                self.retained_bone_capacity = set.bones.len().next_power_of_two();
                self.retained_bone_buffer = bone_buffer(&self.device, self.retained_bone_capacity);
            }
            let origin = set.light_origin().unwrap_or([0.0; 3]);
            let matrices: Vec<[f32; 16]> = set
                .bones
                .iter()
                .map(|(rotation, exact)| {
                    let mut m = [0f32; 16];
                    for c in 0..3 {
                        m[c * 4..c * 4 + 3].copy_from_slice(&rotation[c * 3..c * 3 + 3]);
                        m[12 + c] = (exact[c] - origin[c]) as f32;
                    }
                    m[15] = 1.0;
                    m
                })
                .collect();
            if !matrices.is_empty() {
                self.queue
                    .write_buffer(&self.retained_bone_buffer, 0, bytemuck::cast_slice(&matrices));
            }
        }
        set.counts.buckets = set.bucket_table.in_use;
        set.counts.bucket_places = set.bucket_table.places() as u32;
    }

    /// Makes the indirect call of a run of buckets: `call` is the first argument and the count.
    fn draw_run(&mut self, pass: &mut wgpu::RenderPass<'static>, (start, count): (usize, usize)) {
        pass.multi_draw_indexed_indirect(&self.indirect_buffer, (start * ARGS_SIZE) as u64, count as u32);
        self.counts.indirect_calls += 1;
        self.counts.indirect_draws += count as u32;
    }

    /// Writes the lights of the retained instances, as the shade of the extension made them
    /// for the frame.
    pub fn upload_retained_lights(&self, lights: &[LightData]) {
        if !lights.is_empty() && lights.len() <= self.retained_light_capacity {
            self.queue
                .write_buffer(&self.retained_light_buffer, 0, bytemuck::cast_slice(lights));
        }
    }

    /// Writes the values of a view into a scene slot.
    pub fn write_scene(&self, slot: u32, scene: &SceneData) {
        self.queue.write_buffer(
            &self.scene_buffer,
            (slot as usize * SCENE_SIZE) as u64,
            bytemuck::bytes_of(scene),
        );
    }
}

/// The instance of a slot: its world, its record, and the first of its bones for a skinned
/// slot.
fn slot_instance(i: usize, slot: &Slot) -> Instance {
    let bones = if slot.bones_first == NO_BONES { 0 } else { slot.bones_first };
    Instance {
        world: slot.world,
        record: [i as u32, bones, 0, 0],
    }
}

/// A bucket of the table in the scene, for the clamp of the scene ([`crate::scene_clamp`]): its
/// key, and the sphere of its slots in the view (in the world; only for a blend that reads the
/// destination or can store more than 1).
pub(crate) struct SceneBucket {
    pub(crate) key: PipelineKey,
    pub(crate) sphere: Option<crate::bound::Sphere>,
}

/// The hook of the scene before a bucket ([`SceneBucket`]): the clamp of the scene draws in the
/// pass. Before it draws, it calls the last argument, which draws the run of the buckets before.
/// It returns true when it drew: the bucket then sets all of its state.
pub(crate) type SceneHook<'a> = dyn FnMut(
        &mut wgpu::RenderPass<'static>,
        &mut Renderer,
        SceneBucket,
        &mut dyn FnMut(&mut wgpu::RenderPass<'static>, &mut Renderer),
    ) -> bool
    + 'a;

/// Draws the instances of the set in view, one indirect call for each run of draws of one
/// bucket, into the pass in `pass_slot`. The pass state is not known after it: the caller
/// forgets its bound groups. With `entries` the view draws those entries (a run of the sorted
/// blends, or the places of a view of its own) and nothing else; with [`None`] it is the main
/// view, which draws its listed slots but the sorted blends ([`RetainedSet::collect_order`]).
/// With `scene_hook` (a view of the scene), the hook runs before each bucket ([`SceneHook`]).
pub(crate) fn draw_retained(
    pass_slot: &mut Option<wgpu::RenderPass<'static>>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    args: &mut Vec<IndirectArgs>,
    view: &RetainedView,
    entries: Option<&[(u64, u32, u32, u32)]>,
    scene_hook: Option<&mut SceneHook>,
) {
    if set.instances.is_empty() || pass_slot.is_none() {
        return;
    }
    set.counts.views += 1;
    let clock = crate::ticks::Clock::now();
    if let Some(entries) = entries {
        draw_entries(pass_slot, renderer, set, args, view, entries, DrawPart::Picture, scene_hook);
    } else {
        set.collect_order(view);
        if renderer.depth_pass() {
            set.collect_depth_pass();
            let (solid, tested) = (core::mem::take(&mut set.depth_solid), core::mem::take(&mut set.depth_tested));
            draw_entries(pass_slot, renderer, set, args, view, &solid, DrawPart::DepthSolid, None);
            draw_entries(pass_slot, renderer, set, args, view, &tested, DrawPart::DepthTested, None);
            (set.depth_solid, set.depth_tested) = (solid, tested);
        }
        let order = core::mem::take(&mut set.order);
        draw_entries(pass_slot, renderer, set, args, view, &order, DrawPart::Picture, scene_hook);
        set.order = order;
    }
    set.counts.joins.ticks += clock.elapsed();
}

/// Draws the normals of the main view of the picture ([`crate::normal_pass`]): the solid draws that
/// [`draw_retained`] listed for it, into the pass in `pass_slot`.
pub(crate) fn draw_retained_normals(
    pass_slot: &mut Option<wgpu::RenderPass<'static>>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    args: &mut Vec<IndirectArgs>,
    view: &RetainedView,
) {
    set.collect_normal_pass();
    let (solid, tested) = (core::mem::take(&mut set.depth_solid), core::mem::take(&mut set.depth_tested));
    draw_entries(pass_slot, renderer, set, args, view, &solid, DrawPart::NormalSolid, None);
    draw_entries(pass_slot, renderer, set, args, view, &tested, DrawPart::NormalTested, None);
    (set.depth_solid, set.depth_tested) = (solid, tested);
}

/// Draws the solid draws of the main view whose place or bones changed in this frame or in the one
/// before, with the shaders of [`draw_retained_normals`]. Two frames, because the picture of a thing
/// that stopped in this frame differs from its picture of the frame before.
pub(crate) fn draw_retained_moving(
    pass_slot: &mut Option<wgpu::RenderPass<'static>>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    args: &mut Vec<IndirectArgs>,
    view: &RetainedView,
) {
    set.collect_normal_pass();
    let (mut solid, mut tested) = (core::mem::take(&mut set.depth_solid), core::mem::take(&mut set.depth_tested));
    for list in [&mut solid, &mut tested] {
        list.retain(|entry| set.slots[entry.3 as usize].as_ref().is_some_and(|s| set.moves(s.id)));
    }
    draw_entries(pass_slot, renderer, set, args, view, &solid, DrawPart::NormalSolid, None);
    draw_entries(pass_slot, renderer, set, args, view, &tested, DrawPart::NormalTested, None);
    (set.depth_solid, set.depth_tested) = (solid, tested);
}

/// Draws `order` for [`draw_retained`]: the draws themselves, or another part of them.
#[allow(clippy::too_many_arguments)]
fn draw_entries(
    pass_slot: &mut Option<wgpu::RenderPass<'static>>,
    renderer: &mut Renderer,
    set: &mut RetainedSet,
    args: &mut Vec<IndirectArgs>,
    view: &RetainedView,
    order: &[(u64, u32, u32, u32)],
    part: DrawPart,
    mut scene_hook: Option<&mut SceneHook>,
) {
    let mut probe = JoinProbe::default();
    let mut bound = BoundDraw::default();
    let mut run = CallRun::default();
    let mut arrays_bound = false;
    let mut stages_bound: Option<Rc<wgpu::BindGroup>> = None;
    let mut shared_bound = false;
    let mut at = 0;
    while at < order.len() {
        let b = order[at].1 as usize;
        let start = args.len();
        if view.split.is_some_and(|split| split.only) && !set.buckets.get(b).is_some_and(|bucket| bucket.key.translucent()) {
            while at < order.len() && order[at].1 as usize == b {
                at += 1;
            }
            continue;
        }
        // A slot of the bucket that draws: the record of the stage key with the split's plane.
        let mut bucket_slot = None;
        // The sphere of the bucket's slots that draw, for the hook of the scene.
        let mut blend_sphere: Option<crate::bound::Sphere> = None;
        let wants_box = scene_hook.is_some()
            && set.buckets.get(b).is_some_and(|bucket| {
                let blend = crate::d3d::blend_state(bucket.key.blend);
                crate::scene_clamp::reads_destination(blend) || crate::scene_clamp::produces_above_1(blend)
            });
        while at < order.len() && order[at].1 as usize == b {
            let slot = order[at].3;
            at += 1;
            // A slot past the device's limit, or with its overflow slot past it, has no record
            // (`retained_room`, `Slot::fits`).
            let Some(s) = set.slots[slot as usize].as_ref() else {
                continue;
            };
            // An entry kept from earlier (a run's entries) can name a slot or a bucket index that a
            // new draw took since: the slot would draw with another bucket's state.
            if s.bucket as usize != b {
                set.counts.stale_bucket_entries += 1;
                continue;
            }
            if !s.fits(slot, renderer.retained_records) {
                continue;
            }
            bucket_slot.get_or_insert(slot);
            if wants_box {
                let sphere = crate::bound::Sphere {
                    centre: [s.bound[0], s.bound[1], s.bound[2]],
                    radius: s.bound[3],
                };
                blend_sphere = Some(blend_sphere.map_or(sphere, |all| crate::bound::union(&all, &sphere)));
            }
            let first_instance = set.first_instance_of(slot);
            for &(first, count) in &s.ranges {
                args.push(IndirectArgs {
                    index_count: count,
                    instance_count: 1,
                    first_index: first,
                    base_vertex: s.base_vertex,
                    first_instance,
                });
            }
        }
        let count = args.len() - start;
        if count == 0 {
            continue;
        }
        let bucket = &set.buckets[b];
        let mut key = bucket.key;
        key.samples = view.samples;
        key.target = pass_target(view.target.is_some());
        if let Some(color_write) = part.color_write() {
            key.part = part;
            key.color_write = color_write;
            key.blend = [0; 3];
        }
        if part.without_stages() {
            key.stages = 0;
        }
        if view.force_depth_test {
            key.depth = [1, key.depth[1], 4];
        }
        if view.flip_cull {
            key.cull = match key.cull {
                2 => 3,
                3 => 2,
                other => other,
            };
        }
        // A draw that blends and writes no depth in a view with a split: the split's scene slot,
        // and the stage key with the plane, or a stage pipeline would draw it whole.
        let split = view.split.filter(|_| key.translucent());
        let scene_slot = split.map_or(view.scene_slot, |split| split.slot);
        if let Some(data) = split
            .and(bucket_slot)
            .and_then(|slot| set.slots[slot as usize].as_ref())
            .map(|s| *s.data)
        {
            key.stages = renderer.stage_shaders.id_with_scene_plane(&data);
        }
        let (vertices, indexes) = (Rc::as_ptr(&bucket.vertices) as usize, Rc::as_ptr(&bucket.indexes) as usize);
        // The hook of the scene, for each bucket of the scene. When it draws (a clamp), the run so
        // far draws first, and the bucket sets all of its state.
        if let (Some(hook), Some(pass)) = (scene_hook.as_mut().filter(|_| view.target.is_none()), pass_slot.as_mut()) {
            let mut flush = |pass: &mut wgpu::RenderPass<'static>, renderer: &mut Renderer| {
                if let Some(call) = run.take() {
                    renderer.draw_run(pass, call);
                }
            };
            let scene_bucket = SceneBucket {
                key,
                sphere: blend_sphere,
            };
            if hook(pass, renderer, scene_bucket, &mut flush) {
                bound = BoundDraw::default();
                arrays_bound = false;
                stages_bound = None;
                shared_bound = false;
            }
        }
        let stages = (renderer.tier == crate::request::TextureTier::C)
            .then(|| renderer.stage_group(bucket.textures, bucket.samplers, view.target));
        let stages_same = match &stages {
            Some(group) => stages_bound.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, group)),
            None => arrays_bound,
        };
        let direct = renderer.indirect && args.len() <= renderer.indirect_capacity;
        let pass = pass_slot.as_mut().expect("the pass");
        // A bucket that would set nothing that the bucket before did not set draws with the same state: its
        // arguments follow those of the bucket before in `args`, so one call draws both (D109 4B).
        let repeats = bound.key == Some(key)
            && bound.stencil == Some(bucket.stencil)
            && bound.vertices == Some(vertices)
            && bound.indexes == Some(indexes)
            && bound.scene == Some(scene_slot)
            && stages_same;
        if repeats && direct && run.extends(start) {
            run.count += count;
            let left_out = &mut set.counts.joins.left_out;
            left_out.pipelines += 1;
            left_out.stencils += 1;
            left_out.vertices += 1;
            left_out.indexes += 1;
            left_out.calls += 1;
            probe.note(
                &mut set.counts.joins,
                CallState {
                    key,
                    stencil: bucket.stencil,
                    vertices,
                    indexes,
                    stages: stages_bound.clone(),
                },
            );
            set.counts.calls += 1;
            continue;
        }
        // The call of the run is made before the sets of this bucket, with the state it was built for.
        if let Some(call) = run.take() {
            renderer.draw_run(pass, call);
        }
        if bound.key != Some(key) {
            let pipeline = match part {
                DrawPart::Picture => renderer.pipeline(key),
                _ => renderer.part_pipeline(key),
            };
            let Some(pipeline) = pipeline else {
                args.truncate(start);
                probe.end(&mut set.counts.joins);
                continue;
            };
            pass.set_pipeline(&pipeline);
            bound.key = Some(key);
        } else {
            set.counts.joins.left_out.pipelines += 1;
        }
        if BoundDraw::change(&mut bound.stencil, bucket.stencil) {
            pass.set_stencil_reference(bucket.stencil);
        } else {
            set.counts.joins.left_out.stencils += 1;
        }
        if BoundDraw::change(&mut bound.scene, scene_slot) {
            pass.set_bind_group(0, &*renderer.frame_group, &[scene_slot * SCENE_SIZE as u32]);
        }
        if let Some(group) = stages {
            if !stages_same {
                pass.set_bind_group(1, &*group, &[]);
                stages_bound = Some(group);
            }
        } else if !arrays_bound {
            let group = renderer.array_group_for(view.target);
            pass.set_bind_group(1, &*group, &[]);
            arrays_bound = true;
        }
        probe.note(
            &mut set.counts.joins,
            CallState {
                key,
                stencil: bucket.stencil,
                vertices,
                indexes,
                stages: stages_bound.clone(),
            },
        );
        if BoundDraw::change(&mut bound.vertices, vertices) {
            pass.set_vertex_buffer(0, bucket.vertices.slice(..));
        } else {
            set.counts.joins.left_out.vertices += 1;
        }
        if !shared_bound {
            pass.set_vertex_buffer(1, renderer.defaults.slice(..));
            pass.set_vertex_buffer(2, renderer.instance_buffer.slice(..));
            shared_bound = true;
        }
        if BoundDraw::change(&mut bound.indexes, indexes) {
            pass.set_index_buffer(bucket.indexes.slice(..), wgpu::IndexFormat::Uint16);
        } else {
            set.counts.joins.left_out.indexes += 1;
        }
        if direct {
            run.open(start, count);
        } else {
            for a in &args[start..] {
                pass.draw_indexed(
                    a.first_index..a.first_index + a.index_count,
                    a.base_vertex,
                    a.first_instance..a.first_instance + 1,
                );
            }
            args.truncate(start);
        }
        set.counts.calls += 1;
    }
    if let (Some(call), Some(pass)) = (run.take(), pass_slot.as_mut()) {
        renderer.draw_run(pass, call);
    }
    probe.end(&mut set.counts.joins);
}

impl RetainedSet {
    /// The centre of the bound of an instance (of its first slot).
    pub(crate) fn centre_of(&self, id: u32) -> Option<[f32; 3]> {
        let &slot = self.slots_of(id)?.first()?;
        let s = self.slots[slot as usize].as_ref()?;
        Some([s.bound[0], s.bound[1], s.bound[2]])
    }

    /// The bucket of an entry of an order blends and writes no depth
    /// ([`PipelineKey::translucent`]): the water-plane split draws it on each side in its turn.
    pub(crate) fn translucent(&self, entry: &(u64, u32, u32, u32)) -> bool {
        self.buckets
            .get(entry.1 as usize)
            .is_some_and(|bucket| bucket.key.translucent())
    }

    /// Puts the entries of the slots of an instance that `filter` takes into `entries`, in the
    /// order of its slots. A skinned slot without its bones is always left out. Returns the
    /// number of its slots that a run of the sorted blends leaves out because the table does not
    /// sort them: those drew with the other draws of the table.
    pub(crate) fn entries_of(&self, id: u32, filter: EntryFilter, entries: &mut Vec<(u64, u32, u32, u32)>) -> u32 {
        let mut not_sorted = 0;
        for &slot in self.slots_of(id).map(Vec::as_slice).unwrap_or(&[]) {
            let Some(s) = self.slots[slot as usize].as_ref() else {
                continue;
            };
            if s.held && !filter.held {
                continue;
            }
            if filter.sorted && !s.sorted {
                not_sorted += 1;
                continue;
            }
            let without_bones = s.flags & INSTANCE_SKINNED != 0 && s.bones_first == NO_BONES;
            if without_bones || (!filter.sorted && !s.in_view(false)) {
                continue;
            }
            entries.push((0, s.bucket, 0, slot));
        }
        not_sorted
    }

    /// The draws of the main view in the order they go to the GPU, into `order`. The view draws
    /// the slots of the instances that the engine displayed in it (`INSTANCE_SHOWN`, form D),
    /// culled by the engine:
    /// 1. The draws that the engine does not sort, in the engine's order: the order of the
    ///    list, which holds each instance at its first display. The draws whose order cannot
    ///    show are grouped, and a shape with more than one pass draws its passes in their
    ///    order ([`table_order`]: the setting `render.table_order` or the switch
    ///    `MGE_XE_TABLE_ORDER`, in `table_order` of this set). A blend that the engine
    ///    does not sort draws at its place in the list, among the other draws.
    /// 2. The blends the engine would sort are not in `order`: they draw at the flush of the
    ///    engine's queue, in the engine's order (it sorts screen-space boxes, `$2::Sort`
    ///    0x6FE830, engine-rules R21). There a blend with a place in the engine's queue
    ///    ([`tag::INSTANCE_QUEUED`]) draws at its place, with its slots in their order
    ///    (`entries_of`). The view keeps their slots (`sorted_slots`) only so that a blend
    ///    without a place, which is not drawn, is counted (`sorted_without_place`, risk 34;
    ///    `draw_retained_sorted`).
    /// Engine-rules R2, R3, R4, R20 (the skill wgpu-renderer-dev).
    fn collect_order(&mut self, view: &RetainedView) {
        self.order.clear();
        self.sorted_slots.clear();
        let keep_drawn = self.keep_main_drawn;
        if keep_drawn {
            self.main_drawn.clear();
        }
        // The listed slots with their buckets, but those of the classes the view does not draw.
        let (slots, buckets) = (&self.slots, &self.buckets);
        let listed = listed_passes(&self.shown, &self.instances, slots, view.land)
            .filter_map(|(pass, slot)| Some((slots[slot as usize].as_ref()?.bucket as usize, pass, slot)))
            .filter(|&(b, _, _)| view.classes & (1 << buckets[b].class.min(31)) != 0);
        for (b, pass, slot) in listed {
            // The engine culled the listed shapes in the main view: no test of the planes.
            match slot_verdict(&self.cull[slot as usize], false, &view.planes) {
                Verdict::Gone | Verdict::Held => continue,
                Verdict::WithoutBones => {
                    self.counts.without_bones += 1;
                    continue;
                }
                Verdict::Culled => {
                    self.counts.culled += 1;
                    continue;
                }
                Verdict::Drawn => {}
            }
            let Some(s) = self.slots[slot as usize].as_ref() else {
                continue;
            };
            self.counts.drawn += 1;
            if s.land == LandRole::Variant {
                // The variant draws in the place of its instance's other slots, its passes.
                self.counts.land_variants_drawn += 1;
                self.counts.land_passes_left += self.slots_of(s.id).map_or(0, |all| all.len() as u64 - 1);
            }
            if keep_drawn {
                self.main_drawn.push(slot);
            }
            if s.sorted {
                self.counts.sorted += 1;
                self.sorted_slots.push(slot);
                continue;
            }
            // The entry stands at its place in the list, with the number of its pass until
            // `order_keys` writes its key.
            self.order.push((0, b as u32, pass, slot));
        }
        self.order_keys(view.land);
        self.order.sort_unstable();
        self.add_to_digest(view.land);
        self.sorted_view = Some(*view);
    }

    /// Lists the draws of `order` that the depth pass takes ([`table_order::DepthRole`]), those of one
    /// pipeline together, so that few calls draw them: the pass may have any order.
    fn collect_depth_pass(&mut self) {
        self.depth_solid.clear();
        self.depth_tested.clear();
        self.depth_grounds.clear();
        for entry in &self.order {
            let Some(s) = self.slots[entry.3 as usize].as_ref() else {
                continue;
            };
            let key = &self.buckets[entry.1 as usize].key;
            let facts = table_order::PassFacts::of(key);
            match facts.depth_role(key.fill != WIREFRAME_FILL, self.depth_grounds.contains(&s.id)) {
                DepthRole::Takes if s.alpha_test => self.depth_tested.push((pipeline_rank(key), entry.1, entry.2, entry.3)),
                DepthRole::Takes => {
                    self.depth_solid.push((pipeline_rank(key), entry.1, entry.2, entry.3));
                    if self.instances.get(&s.id).is_some_and(|held| held.slots.len() > 1) {
                        self.depth_grounds.insert(s.id);
                    }
                }
                DepthRole::Waits => {}
                DepthRole::Ends => {
                    self.counts.depth_ended += 1;
                    break;
                }
            }
        }
        self.sort_part_lists();
        self.counts.depth_solid += self.depth_solid.len() as u64;
        self.counts.depth_tested += self.depth_tested.len() as u64;
    }

    /// The next frame of the pass of the things that move. `wanted`: the frame asks for the pass; without
    /// it the table notes no move.
    pub(crate) fn end_moving(&mut self, wanted: bool) {
        self.moving_wanted = wanted;
        let mut before = core::mem::take(&mut self.moving_before);
        // An instance that did not move in this frame stands still from the next one on.
        for id in before.drain() {
            if !self.moving_now.contains(&id) {
                self.set_moving_bit(id, false);
            }
        }
        self.moving_before = core::mem::replace(&mut self.moving_now, before);
    }

    /// The instance changed its place or its bones in this frame.
    fn note_move(&mut self, id: u32) {
        self.moving_now.insert(id);
        self.set_moving_bit(id, true);
    }

    /// Sets [`MOVING_BIT`] in the records of an instance. A record is written again only when its bit
    /// changes, so a thing that moves in each frame costs one write.
    fn set_moving_bit(&mut self, id: u32, moves: bool) {
        for slot in self.slots_of(id).cloned().unwrap_or_default() {
            let Some(s) = self.slots[slot as usize].as_mut() else {
                continue;
            };
            let word = &mut s.data.light_range[3];
            let wanted = if moves { *word | MOVING_BIT } else { *word & !MOVING_BIT };
            if *word != wanted {
                *word = wanted;
                self.dirty.push(slot);
            }
        }
    }

    /// The instance changed its place or its bones in this frame or in the one before.
    fn moves(&self, id: u32) -> bool {
        self.moving_now.contains(&id) || self.moving_before.contains(&id)
    }

    /// Lists the draws of `order` that the pass of the normals takes ([`crate::normal_pass`]), in the
    /// place of those of the depth pass: each filled draw that writes its depth and does not blend.
    /// The nearest one stays, so the order does not matter.
    fn collect_normal_pass(&mut self) {
        self.depth_solid.clear();
        self.depth_tested.clear();
        for entry in &self.order {
            let Some(s) = self.slots[entry.3 as usize].as_ref() else {
                continue;
            };
            let key = &self.buckets[entry.1 as usize].key;
            let writes_depth = key.depth[0] != 0 && key.depth[1] != 0;
            if !writes_depth || key.blend[0] != 0 || key.stencil[0] != 0 || key.fill == WIREFRAME_FILL {
                continue;
            }
            let list = if s.alpha_test {
                &mut self.depth_tested
            } else {
                &mut self.depth_solid
            };
            list.push((pipeline_rank(key), entry.1, entry.2, entry.3));
        }
        self.sort_part_lists();
    }

    /// Brings the draws of one pipeline together in the lists of the depth pass or of the normals.
    fn sort_part_lists(&mut self) {
        // The solid draws share one pixel stage for all stage keys.
        for entry in &mut self.depth_solid {
            entry.0 &= (1 << 40) - 1;
        }
        self.depth_solid.sort_unstable();
        self.depth_tested.sort_unstable();
    }

    /// Writes the key of each entry of `order` for the order of the switch
    /// ([`table_order::keys`]). The entries stand in the order of the shown list, the entries
    /// of one instance as neighbours, each with the number of its pass in the place of
    /// `within`. An instance is judged on ALL the slots that the view draws ([`Slot::in_view`],
    /// `land_view`: [`RetainedView::land`]), in the frustum or not. The counts of the order go to
    /// the report.
    fn order_keys(&mut self, land_view: bool) {
        let order = self.table_order;
        let (slots, buckets, instances, entries) = (&self.slots, &self.buckets, &self.instances, &self.order);
        let buffers = &mut self.order_buffers;
        buffers.entries.clear();
        buffers.entries.extend(
            entries
                .iter()
                .map(|entry| (slots[entry.3 as usize].as_ref().map_or(0, |s| s.id), entry.1)),
        );
        let frame = table_order::keys(
            order,
            &buffers.entries,
            &mut buffers.keys,
            &mut buffers.first_of_bucket,
            |id| {
                let all = instances.get(&id).map_or(&[][..], |held| &held.slots[..]);
                let passes = all
                    .iter()
                    .filter_map(|&slot| slots[slot as usize].as_ref())
                    .filter(|s| s.in_view(land_view));
                let first = passes.clone().next();
                table_order::Instance::of(
                    first.is_some_and(|s| s.alpha_test),
                    first.is_some_and(|s| s.fog_map),
                    passes.map(|s| table_order::PassFacts::of(&buckets[s.bucket as usize].key)),
                )
            },
            |index| entries[index].2,
        );
        let drawn = buffers.entries.len() as u64;
        for (entry, &(key, within)) in self.order.iter_mut().zip(&self.order_buffers.keys) {
            entry.0 = key;
            entry.2 = within;
        }
        self.counts.order.add(drawn, &frame);
    }

    /// A replay asks for the digest of the order of the frame that begins (`on`), or for none.
    pub(crate) fn digest_frame(&mut self, on: bool) {
        self.frame_digest = on.then(table_order::Digest::default);
    }

    /// The digest of the frame that ended, when the replay asked for it.
    pub(crate) fn take_digest(&mut self) -> Option<table_order::Digest> {
        self.frame_digest.take()
    }

    /// Adds the main view's unsorted draws, in the order in which they go to the GPU, to the
    /// digest that the replay asked for. The pass of a draw is its place among the slots of its
    /// instance that the view draws ([`Slot::in_view`], `land_view`: [`RetainedView::land`]).
    fn add_to_digest(&mut self, land_view: bool) {
        let Some(digest) = self.frame_digest.as_mut() else {
            return;
        };
        for entry in &self.order {
            let slot = entry.3;
            let id = self.slots[slot as usize].as_ref().map_or(0, |s| s.id);
            let slots = &self.slots;
            let pass = self
                .instances
                .get(&id)
                .map(|held| &held.slots)
                .and_then(|all| {
                    all.iter()
                        .filter(|&&other| slots[other as usize].as_ref().is_none_or(|s| s.in_view(land_view)))
                        .position(|&other| other == slot)
                })
                .unwrap_or(0);
            digest.add(id, pass as u32);
        }
    }
}

/// The kind of a pass for the shade bits of the scene: the blend form (0 none, 1 by the alpha,
/// 2 a source of ONE, 3 a destination of ONE: the extension's shade reads the two factors
/// and the depth write) times 2, plus 1 with a depth write: the index into [`TABLE_KINDS`].
/// `draw_retained_main` asks the extension for the bits of each kind once a frame
/// ([`Extension::shade_table`]), and the shader takes the bits by this index.
/// Engine-rules R20 (the skill wgpu-renderer-dev).
pub fn slot_kind(blend: [u32; 3], depth_write: bool) -> u32 {
    let form = if blend[0] == 0 {
        0
    } else if blend[2] == 2 {
        3
    } else if blend[1] == 2 {
        2
    } else {
        1
    };
    form * 2 + depth_write as u32
}

/// The stages of the texture effects of a material for the table, as [`Pass::new`] takes them
/// from a shape record: the generation from a vector of the world in the high word of the
/// coordinate index (5 the normal, 6 the position, 7 the reflection, as the shader reads
/// them), the transform flags, and the texture matrix from the effect's world projection.
/// The engine's callbacks make the same stage for a camera by turning the vector of camera
/// space into one of the world first: here the shader does the turn, so the stage holds for
/// every view. The texture matrix of the stage is in its entry ([`RetainedSet::turn_effects`]),
/// relative to the origin of the set as the position of a retained draw is. When a view of its
/// own needs another matrix for an effect that moves, the stage has it in an extra record
/// ([`RetainedSet::copy_place`]). [`None`] for a material without effects.
/// Engine-rules R7 (the skill wgpu-renderer-dev).
fn effect_stages(m: &material::Material) -> Option<[[u32; EFFECT_STAGE_WORDS]; 2]> {
    if m.environment_effect.is_none() && m.fog_map_effect.is_none() {
        return None;
    }
    let stage = |effect: Option<material::Effect>, mode: u32| -> [u32; EFFECT_STAGE_WORDS] {
        let mut words = [0u32; EFFECT_STAGE_WORDS];
        let Some(e) = effect else { return words };
        words[0] = match mode {
            0 | 1 => 0x60000,
            2 | 3 => 0x70000,
            _ => 0x50000,
        };
        words[1] = e.flags;
        words
    };
    Some([
        stage(m.environment_effect, m.environment_coordinates),
        stage(m.fog_map_effect, m.fog_map_coordinates),
    ])
}

impl Player {
    /// Removes an instance from the table, and the uses of the textures its slots pinned,
    /// its bones, and the state of its cast.
    pub(super) fn retained_remove(&mut self, id: u32) {
        self.retained_remove_slots(id);
        self.retained.forget_bones(id);
        self.retained.cast_off.remove(&id);
    }

    /// The slots that drew a stage from a slot of the frame (its pinned texture or sampler
    /// came after `pin_into_frame`) get their pinned slots, which this frame's arrays now
    /// hold. After `pin_into_frame`.
    pub(super) fn retained_settle_late(&mut self) {
        let set = &mut self.retained;
        for (slot, (pinned_slots, pbr_slots)) in set.late.drain(..) {
            let Some(s) = set.slots.get_mut(slot as usize).and_then(Option::as_mut) else {
                continue;
            };
            for (stage, [texture, sampler]) in pinned_slots.into_iter().enumerate() {
                let slots = &mut s.data.stage_mut(stage).slots;
                slots[0] = texture;
                slots[1] = sampler;
            }
            s.data.pbr[..2].copy_from_slice(&pbr_slots);
            set.dirty.push(slot);
        }
    }

    /// Removes the slots of an instance and the uses of their textures; its bones stay (the
    /// instance is made again).
    fn retained_remove_slots(&mut self, id: u32) {
        for handle in self.retained.remove(id) {
            self.renderer.unpin_texture(handle);
        }
    }

    /// Puts an instance record with the flag 0x100 into the table: a slot for each pass of
    /// its material, with the record of the draw made as for a shape record. An instance
    /// that is in the table already (its material or geometry handle changed) keeps its
    /// lights: the plugin sends them again only when the set of its lights changes.
    /// Engine-rules R13 (the skill wgpu-renderer-dev).
    pub(super) fn retained_insert(&mut self, id: u32, r: &Retained) {
        // Only an instance whose lights record came has keys to carry over: an entry without a
        // run has an empty list, which is not the same as no list ([`RetainedSet::set_lights`]
        // would make a run of nothing for it and make each of its slots dirty).
        let keys = self
            .retained
            .instances
            .get(&id)
            .filter(|held| held.engine_run.is_some())
            .map(|held| held.keys.clone());
        self.retained_remove_slots(id);
        let Some((fvf, stride, entries, strips, vertex, index, base_vertex, first_index)) =
            self.renderer.geometries.get(&r.geometry).map(|g| {
                (
                    g.fvf,
                    g.stride,
                    g.entries,
                    g.strips.clone(),
                    g.vertex.clone(),
                    g.index.clone(),
                    g.base_vertex,
                    g.first_index,
                )
            })
        else {
            self.retained.counts.no_geometry += 1;
            return;
        };
        let Some(m) = self.renderer.materials.get(&r.material).cloned() else {
            self.retained.counts.no_material += 1;
            return;
        };
        let bones_needed = self.renderer.geometries.get(&r.geometry).map_or(0, |g| g.bones_needed);
        let sets = (fvf >> 8) & 0xF;
        let derived = match self.renderer.derived.get(&(r.material, sets)) {
            Some(d) => d.clone(),
            None => {
                let d = Rc::new(material::derive(&m, sets, self.stream.envmap_lit));
                self.renderer.derived.insert((r.material, sets), d.clone());
                d
            }
        };
        // The shape in progress as the record needs it; the lights, the fog and the matrices
        // come from the scene of each view. The ambient light is the instance's own (its
        // lights record), the scene's until that record comes.
        {
            let shape = &mut self.stream.shape;
            shape.ambient = self
                .retained
                .ambient_of
                .get(&id)
                .copied()
                .unwrap_or_else(|| self.retained_values.map_or(0xFF00_0000, |v| v.0));
            shape.geometry = r.geometry;
            shape.fvf = fvf;
            shape.stride = stride;
            shape.world = self.retained.world_of(r);
            shape.relative = false;
            shape.material = material::d3d_material(&r.colours);
            shape.lights.clear();
        }
        self.stream.shape_fog = None;
        self.stream.shape_bones = None;
        self.stream.sky = None;
        self.stream.object_class = r.class;
        let ranges: Vec<(u32, u32)> = Geometry::parts(&strips, entries, first_index).collect();
        let topology = if strips.is_empty() { 4 } else { 5 };
        let stencil = derived.stencil;
        let effects = effect_stages(&m);
        // The extension's claim (`Extension::claims`), from the facts of the first pass as
        // `hold_shape` gives them to `hold`; as there, not for the sky, the water plane of the
        // game or a skinned shape.
        let colours = material::d3d_material(&r.colours);
        let claim = (!derived.passes.is_empty() && r.flags & INSTANCE_SKINNED == 0 && scene::world_class(r.class))
            .then(|| {
                let p = Pass::new(
                    &derived,
                    0,
                    &m,
                    &self.renderer.textures,
                    &self.renderer.made_level_kinds,
                    effects.as_ref(),
                    // The claim is never for the sky (above).
                    None,
                );
                DrawFacts::of(r.class, &p.blend, derived.depth[1] != 0, &colours)
            })
            .filter(|facts| self.extension.as_ref().is_some_and(|extension| extension.claims(facts)));
        let mut slots = Vec::new();
        let sky = self.renderer.sky_filter(r.class);
        // The land variant (W811): a land shape of the base pass and the decal layers gets its first
        // pass once more, with the blend of 4 land textures, while the blend is on (tier A only).
        let land_shape = LandRole::blend_reaches(self.renderer.tier, self.land_blend, r.class);
        let variant = land_shape && derived.land_layers();
        if land_shape && !variant {
            self.retained.counts.land_other_forms += 1;
        }
        for (pass, land) in LandRole::made(derived.passes.len(), variant) {
            let p = Pass::new(
                &derived,
                pass,
                &m,
                &self.renderer.textures,
                &self.renderer.made_level_kinds,
                effects.as_ref(),
                sky,
            );
            // The table draws the world: its slot is a use of the made levels that it reads.
            self.renderer.note_uses(&p);
            let key = PipelineKey {
                color_write: p.color_write & 7,
                // A draw of the table goes into the pass of the game; a view in another pass
                // sets the samples of that pass (`RetainedView::samples`).
                samples: self.renderer.samples,
                ..PipelineKey::of(&derived, &p, fvf, stride, topology)
            };
            let mut dummy = Vec::new();
            let mut data = self.stream.draw_data(&derived, &p, &mut self.renderer.counts, &mut dummy);
            data.world[0] = self.retained.world_of(r);
            // A skinned instance blends four bones of its instance for each vertex, or each
            // influence of a shape that the game skins in software.
            if r.flags & INSTANCE_SKINNED != 0 {
                data.flags[3] = if fvf & FVF_INFLUENCES != 0 { 5 } else { 4 };
            }
            // The kind of the pass for the shade bits of the scene.
            let kind = slot_kind(p.blend, derived.depth[1] != 0);
            let world_lights = if derived.no_lights { 0 } else { crate::WORLD_LIGHTS_BIT };
            data.light_range = [
                0,
                0,
                kind,
                RETAINED_RECORD_BITS
                    | crate::flat_shading_bit(&derived)
                    | crate::adds_bit(p.blend)
                    | crate::stencil_test_bit(derived.stencil)
                    | world_lights,
            ];
            data.counts[0] = 0;
            // The slot's fog: on or off (z), and by the distance (w) for a RANGE_SQ material.
            // A shape with a fog property of its own keeps its colour and range (z 2).
            data.fog = [0.0, 0.0, derived.fog as u32 as f32, derived.range_fog as u32 as f32];
            if let (true, Some((colour, start, end))) = (derived.fog, derived.own_fog) {
                data.fog_color = color(colour);
                data.fog = [start, end, 2.0, derived.range_fog as u32 as f32];
            }
            let mut handles = [0u32; STAGES];
            let mut sampler_values = [[0u32; 5]; STAGES];
            for stage in 0..STAGES {
                let handle = p.stages[stage].texture;
                // A texture not known yet keeps its handle: `pin_texture` gives it a slot
                // with the white view, and its record fills the slot when it comes.
                if stage < data.counts[1] as usize && handle != 0 {
                    handles[stage] = handle;
                    sampler_values[stage] = p.stages[stage].sampler;
                }
            }
            let mut pinned = [0u32; PINNED];
            // The pinned slots of the stages, and whether one of them is not in the arrays of
            // the frame yet: then this frame draws the stage from a slot of the frame, and
            // the next frame puts the pinned slots back (`retained_settle_late`).
            let mut pinned_slots = [[0u32; 2]; STAGES];
            let mut late = false;
            // Tier C has no arrays: the group of the bucket holds the textures.
            let pin_stages = if self.renderer.tier == crate::request::TextureTier::A {
                STAGES
            } else {
                0
            };
            for stage in 0..pin_stages {
                let mut texture = self.renderer.pin_texture(handles[stage]);
                if texture != 0 {
                    pinned[stage] = handles[stage];
                }
                let mut sampler = self.renderer.pin_sampler(sampler_values[stage]);
                pinned_slots[stage] = [texture, sampler];
                if !self.renderer.texture_slot_in_frame(texture) {
                    texture = self.renderer.frame_texture_slot(handles[stage]);
                    late = true;
                    self.renderer.counts.pinned_late += 1;
                }
                if !self.renderer.sampler_slot_in_frame(sampler) {
                    sampler = self.renderer.frame_sampler_slot(sampler_values[stage]);
                    late = true;
                    self.renderer.counts.pinned_late += 1;
                }
                data.stage_mut(stage).slots = [texture, sampler, 0, 0];
            }
            // The PBR maps of stage 0's texture (W755), pinned as the stages' textures are (tier
            // A): the pinned slots decide, and the record names those of the frame until the
            // pinned ones are in its arrays. The normal map's use goes with the slot, as the
            // other pinned textures' do.
            let pbr_slots = self
                .renderer
                .set_pbr(&mut data, r.geometry, handles[0], pin_stages != 0, |renderer, maps| {
                    let (mut slots, mut frame_slots) = ([0u32; 2], [0u32; 2]);
                    for (i, handle) in maps.into_iter().enumerate() {
                        let slot = renderer.pin_texture(handle);
                        if slot != 0 {
                            pinned[STAGES + i] = handle;
                        }
                        slots[i] = slot;
                        frame_slots[i] = slot;
                        if !renderer.texture_slot_in_frame(slot) {
                            frame_slots[i] = renderer.frame_texture_slot(handle);
                            late = true;
                            renderer.counts.pinned_late += 1;
                        }
                    }
                    (slots, frame_slots)
                });
            // The stages of the texture effects name their entries: one value for each effect.
            let mut effect_entries = Vec::new();
            for (stage, st) in derived.passes[pass].iter().enumerate().take(STAGES) {
                let (effect, coordinates) = match st.source {
                    8 => (m.environment_effect, m.environment_coordinates),
                    9 => (m.fog_map_effect, m.fog_map_coordinates),
                    _ => continue,
                };
                let Some(effect) = effect else { continue };
                let entry = self.retained.acquire_entry(&effect, coordinates);
                data.stage_mut(stage).slots[2] = entry + 1;
                effect_entries.push(entry);
            }
            land.mark(&mut data, &r.bound);
            // The stage key of the slot's record: the fragment shader made for its stages.
            let key = PipelineKey {
                stages: self.renderer.stage_shaders.id_of(&data),
                glows: crate::glow::glows(key.blend, &data),
                ..key
            };
            let bucket_key = BucketKey {
                class: r.class,
                key,
                stencil: stencil[2],
                vertices: Rc::as_ptr(&vertex) as usize,
                indexes: Rc::as_ptr(&index) as usize,
                textures: handles,
                samplers: sampler_values,
            };
            let world = self.retained.world_of(r);
            let exact = r.exact_translation();
            let set = &mut self.retained;
            let (bucket, is_new) = set.bucket_table.take(bucket_key);
            if is_new {
                let made = Bucket {
                    class: r.class,
                    key,
                    stencil: stencil[2],
                    vertices: vertex.clone(),
                    indexes: index.clone(),
                    textures: handles,
                    samplers: sampler_values,
                };
                match set.buckets.get_mut(bucket as usize) {
                    Some(free) => *free = made,
                    None => set.buckets.push(made),
                }
                debug_assert_eq!(set.buckets.len(), set.bucket_table.places());
            }
            let alpha_test = m.flags & crate::material::ALPHA_TEST != 0;
            let group_key = CastGroupKey::of(
                &key,
                cast::cast_alpha(alpha_test, &key),
                Rc::as_ptr(&vertex) as usize,
                Rc::as_ptr(&index) as usize,
            );
            let (cast_group, is_new) = set.cast_group_table.take(group_key.clone());
            if is_new {
                let made = CastGroup {
                    key: group_key,
                    vertices: vertex.clone(),
                    indexes: index.clone(),
                };
                match set.cast_groups.get_mut(cast_group as usize) {
                    Some(free) => *free = made,
                    None => set.cast_groups.push(made),
                }
                debug_assert_eq!(set.cast_groups.len(), set.cast_group_table.places());
            }
            let (slot, overflow) = set.take_slots(&data);
            // A late entry of an earlier instance in this slot has no meaning now.
            set.late.retain(|&(s, _)| s != slot);
            if late {
                set.late.push((slot, (pinned_slots, pbr_slots)));
            }
            // A skinned instance keeps its range of bones when it is made again; its bound
            // comes with the bones that the plugin sends after the instance record.
            let bones_first = if r.flags & INSTANCE_SKINNED != 0 {
                set.bones_first_of(id, bones_needed)
            } else {
                NO_BONES
            };
            // The engine's sorter takes the instance: the plugin's mark of its alpha property
            // (stream format 10), outside the sky.
            let sorted = r.flags & INSTANCE_SORTED_BLEND != 0 && !scene::sky_class(r.class);
            set.slots[slot as usize] = Some(Slot {
                id,
                geometry: r.geometry,
                material: r.material,
                class: r.class,
                flags: r.flags,
                colours: r.colours,
                exact,
                world,
                bound: r.bound,
                bucket,
                cast_group,
                kind,
                data: Box::new(data),
                overflow,
                ranges: ranges.clone(),
                base_vertex,
                sorted,
                alpha_test,
                fog_map: m.fog_map.present,
                pinned,
                bones_first,
                bones_needed,
                no_lights: derived.no_lights,
                claim,
                held: false,
                no_cast: set.cast_off.contains(&id),
                uv_base: None,
                effect_entries,
                engine_run: [0; 2],
                world_run: None,
                land,
            });
            set.counts.land_variants += u32::from(land == LandRole::Variant);
            set.world_stale_slot(slot);
            set.ranges_total += ranges.len();
            set.cull[slot as usize] = CullEntry::of(set.slots[slot as usize].as_ref());
            set.dirty.push(slot);
            slots.push(slot);
        }
        let set = &mut self.retained;
        set.instances.entry(id).or_default().slots = slots;
        if claim.is_some() {
            set.claimed.insert(id);
        }
        set.counts.instances = set.instances.len() as u32;
        set.counts.slots = set.live_slots();
        // The lights the instance had, when the record came again (`remove` dropped them).
        if let Some(keys) = keys {
            let known = &self.renderer.lights_known;
            let ambient = self.retained.ambient_of.get(&id).copied();
            self.retained.set_lights(id, &keys, ambient, known);
        }
        if let Some(uv) = self.renderer.geometries.get(&r.geometry).and_then(|g| g.uv) {
            self.retained.set_uv(id, Some(&uv));
        }
    }

    /// The fog range of the extension for the world at this moment.
    fn world_fog_range(&self) -> Option<(f32, f32)> {
        self.parameters.as_ref().and_then(|p| p.fog_range)
    }

    /// The fog range of a group's view, for its shapes of the table and for its draws with
    /// [`Draw::fog_view`]. The first of them chooses it ([`engine::views::Group::choose_fog_range`]).
    pub(crate) fn view_fog_range(&mut self, group: usize) -> Option<(f32, f32)> {
        let now = self.world_fog_range();
        self.views.group_mut(group)?.choose_fog_range(now)
    }

    /// The values of a view of the table, the main view's or a view's of its own: the ambient
    /// light and the fog from the `RETAINED_SCENE` record of the scene of `facts` (the plugin
    /// computes them for a retained shape as the engine would), else those of the stream, with
    /// the view, projection, origin and target size of `facts`; the fog range of the extension
    /// (`fog_range`), which replaces the record's; and the table's shade of the frame (`shade`).
    fn view_scene(
        &self,
        facts: &engine::views::ViewFacts,
        fog_range: Option<(f32, f32)>,
        shade: Option<&TableShade>,
    ) -> SceneData {
        let (ambient, fog) = match facts.values {
            Some((ambient, fog)) => (color(known(ambient, 0)), fog.unwrap_or([0; 4])),
            None => (
                [self.world_ambient[0], self.world_ambient[1], self.world_ambient[2], 1.0],
                self.stream.fog,
            ),
        };
        let mut data = SceneData {
            view: self.retained.scene_view(&facts.view, facts.origin),
            projection: crate::depth::gpu_projection(&facts.projection),
            fog_color: color(fog[0]),
            fog: [
                f32::from_bits(fog[1]),
                f32::from_bits(fog[2]),
                1.0,
                (fog[3] != 0) as u32 as f32,
            ],
            scene_ambient: ambient,
            pixel: [
                1.0 / facts.target_size.0.max(1) as f32,
                -1.0 / facts.target_size.1.max(1) as f32,
                0.0,
                0.0,
            ],
            clip_plane: [0.0; 4],
            extension5: [0.0; 4],
            extension7: [0.0; 4],
            counts: [[0; 4]; 2],
            origin: {
                let o = self.retained.light_origin().unwrap_or([0.0; 3]);
                [o[0] as f32, o[1] as f32, o[2] as f32, 0.0]
            },
            ambient_scale: [1.0; 4],
            world_lights: [0; 4],
            far_land: [0.0; 4],
            padding: [0; 44],
        };
        // The fog of the extension for the world, as a draw of the world gets it: the world
        // camera's main view, and a view of its own sees the same world.
        if let Some((start, end)) = fog_range {
            data.fog[0] = start;
            data.fog[1] = end;
            data.fog[3] = 1.0;
        }
        if let Some(shade) = shade {
            apply_shade(&mut data, shade);
        }
        data
    }

    /// Offers the instances that the extension claims ([`Extension::claims`]) to `hold`, one
    /// time in a frame for each one in the world's main view, as the stream's shapes are
    /// offered (`hold_shape`): the extension draws a held instance in the main view, and the
    /// table draws its slots only in the views of their own that draw held slots
    /// ([`Slot::held`]). Returns the held draws, made from the instance's first slot as
    /// `hold_shape` makes them from the first pass.
    fn retained_hold(&mut self, facts: &WorldFacts, planes: &[[f32; 4]; 6]) -> Vec<(HeldDraw, u32, bool)> {
        let mut out = Vec::new();
        if self.retained.claimed.is_empty() {
            return out;
        }
        let offer = self.parameters.as_ref().is_some_and(|p| p.hold);
        let Some(mut extension) = self.extension.take() else {
            return out;
        };
        let origin = self.retained.light_origin();
        let view = self.retained.scene_view(&facts.view, facts.origin);
        let ids: Vec<u32> = self.retained.claimed.iter().copied().collect();
        for id in ids {
            let slots = self.retained.slots_of(id).cloned().unwrap_or_default();
            let Some(&first) = slots.first() else { continue };
            let Some(s) = self.retained.slots[first as usize].as_ref() else {
                continue;
            };
            let Some(claim) = s.claim else { continue };
            let held = offer && self.retained.may_hold(s, planes) && extension.hold(&claim);
            if held {
                let bucket = &self.retained.buckets[s.bucket as usize];
                let key = bucket.key;
                let sets = (key.fvf >> 8) & 0xF;
                let derived = self.renderer.derived.get(&(s.material, sets)).cloned();
                let m = self.renderer.materials.get(&s.material);
                if let (Some(layout), Some(derived), Some(m)) = (VertexLayout::of(key.fvf, key.stride), derived, m) {
                    let mut data = s.held_record();
                    data.view = view;
                    data.projection = crate::depth::gpu_projection(&facts.projection);
                    let geometry = HeldGeometry {
                        vertices: bucket.vertices.clone(),
                        base_vertex: s.base_vertex,
                        indexes: bucket.indexes.clone(),
                        layout,
                        strips: key.topology == 5,
                        parts: s.ranges.clone(),
                    };
                    let draw = self.held_draw(claim, geometry, m, &derived, data, (origin, Vec::new()));
                    out.push((draw, id, s.sorted));
                }
            }
            for slot in slots {
                if let Some(s) = self.retained.slots[slot as usize].as_mut() {
                    s.held = held;
                }
                self.retained.cull[slot as usize] = CullEntry::of(self.retained.slots[slot as usize].as_ref());
            }
        }
        self.extension = Some(extension);
        out
    }

    /// The table's lights as the extension shades them for the world camera's `view` of the
    /// frame ([`Extension::shade_table`]), and the values the shade gives the scene; the lights
    /// unshaded when the extension does not shade.
    pub(super) fn shade_table_main(&mut self, view: &[f32; 16]) -> (Vec<LightData>, Option<TableShade>) {
        match self.extension.take() {
            Some(mut extension) => {
                let shaded = self.shade_table_by(extension.as_mut(), view);
                self.extension = Some(extension);
                shaded
            }
            None => (self.retained.light_values.clone(), None),
        }
    }

    /// [`Self::shade_table_main`] by an extension that the caller holds (taken out of
    /// `self.extension` for its call).
    pub(super) fn shade_table_by(
        &self,
        extension: &mut dyn Extension,
        view: &[f32; 16],
    ) -> (Vec<LightData>, Option<TableShade>) {
        let mut lights = self.retained.light_values.clone();
        let shade = self.parameters.as_ref().is_some_and(|p| p.shade).then(|| {
            // The kinds of a slot (`slot_kind`) are those of `TABLE_KINDS`.
            extension.shade_table(view, &mut lights, &TABLE_KINDS)
        });
        (lights, shade)
    }

    /// Makes the table's shade for the world camera's `view` ([`Self::shade_table_main`]): its
    /// lights go to the table's buffer, and the shade is the frame's (`shade_frame`, which the
    /// views of their own take, [`engine::views::shade_choice`]). The caller keeps the lights.
    pub(super) fn make_table_shade(&mut self, view: &[f32; 16]) -> (Vec<LightData>, Option<TableShade>) {
        let shaded = self.shade_table_main(view);
        self.renderer.upload_retained_lights(&shaded.0);
        self.shade_frame = Some(shaded.1);
        shaded
    }

    /// Draws the retained instances in the world of the frame: after the extension drew
    /// before the world, before the draws of the game. The extension shades the lights of
    /// the instances and the values of the scene as it shades a draw of the world that
    /// writes depth and does not blend ([`Extension::shade`]), one time for the frame.
    /// Engine-rules R10, R20 (the skill wgpu-renderer-dev).
    pub(super) fn draw_retained_main(&mut self, facts: &WorldFacts) {
        if self.retained.instances.is_empty() {
            return;
        }
        // The shade made earlier in the frame (the clusters of the world's lights, or a view
        // of the world camera into a save's picture) is the one of this view.
        let (lights, shade) = match self.table_shaded.take() {
            Some(shaded) => shaded,
            None => self.make_table_shade(&facts.view),
        };
        let view_facts = engine::views::ViewFacts::of(facts);
        let mut scene = self.view_scene(&view_facts, self.world_fog_range(), shade.as_ref());
        // The view takes the point lights of the world when the frame binned them.
        scene.world_lights[0] = (self.renderer.clusters.world && self.renderer.clusters.world_built) as u32;
        scene.far_land = self.renderer.far_land;
        self.lights_drawn = Some(lights);
        self.renderer.scene_main = scene;
        self.renderer.write_scene(0, &scene);
        // The cull is in the space of the world: the bounds of the slots are the engine's.
        let planes = view_planes(&facts.view, &facts.projection);
        let held = self.retained_hold(facts, &planes);
        // The blends that the engine does not sort (the no-sorter bit) draw here, in the
        // engine's order of display: with the split, as the engine path's blends of this place.
        let split = self.split_now(false);
        self.begin_pass();
        if self.pass.is_none() {
            return;
        }
        self.scene_clamp.view = Some((facts.view, facts.projection));
        let view = RetainedView {
            scene_slot: 0,
            classes: !0,
            planes,
            flip_cull: false,
            force_depth_test: false,
            target: self.pass_target,
            samples: self.pass_samples,
            split: split.map(|(_, split)| split),
            land: self.land_grid.active(),
        };
        self.draw_retained_view(&view, None, "retained instances");
        self.main_view = Some(view);
        self.forget_bound();
        if let Some((SPLIT_FAR, _)) = split {
            let drawn = core::mem::take(&mut self.retained.order);
            self.keep_for_camera_side(view, &drawn);
            self.retained.order = drawn;
        }
        // The held instances go where the stream's held shapes go: in place (after the
        // table's draws, its place in the frame [I: the engine's walk would place each one
        // among the game's draws]), at its place in the engine's sorted queue when it blends,
        // the engine queued it and the extension asks for that ([`Extension::held_in_order`]),
        // or with the others at the end of the world scene. The items run after the records
        // of the frame, so its places are known here; after a flush in the middle of the frame
        // (a read-back) they may not be, and the instance draws at the end of the world scene.
        for (h, id, sorted) in held {
            let queued = sorted
                && self
                    .frame_sorted
                    .iter()
                    .any(|entry| matches!(entry.0, crate::Waiting::Table(place) if place == id));
            match self.place_of_held(&h, queued, sorted) {
                HeldPlace::Queue => self.held_sorted_wait.push((id, h, *facts)),
                HeldPlace::Here => self.give_held_here(core::slice::from_ref(&h), facts),
                HeldPlace::End => self.taken.push(h),
            }
        }
    }

    /// Draws the sorted blends of the frame where the engine flushes its sorted queue: the
    /// blended draws of the engine's path and the places of the table's blends that waited
    /// (`frame_sorted`). The waiting entries keep their order of arrival: the engine sorted
    /// them, the table's blends with them (the plugin puts those into the engine's queue,
    /// [`tag::INSTANCE_QUEUED`]), and a node that orders its subtree (a sort adjust node) gives
    /// an order that the depth of each shape does not. A run of the table's entries is one
    /// `draw_retained` call; a draw of the engine's path is issued between them.
    /// Engine-rules R21, R22 (the skill wgpu-renderer-dev).
    pub(super) fn draw_retained_sorted(&mut self, generation: u32) {
        let (deferred, later): (Vec<_>, Vec<_>) = core::mem::take(&mut self.frame_sorted)
            .into_iter()
            .partition(|e| e.1 == generation);
        self.frame_sorted = later;
        let view = if generation == 0 {
            self.retained.sorted_view.take()
        } else {
            self.retained.sorted_view
        };
        let all_kept = if generation == 0 && view.is_some() {
            core::mem::take(&mut self.retained.sorted_slots)
        } else {
            Vec::new()
        };
        // Risk 34: the engine's queue takes every blend the engine displays and the plugin
        // writes its place, so a kept blend without one was not displayed by the engine in
        // this frame: the main view does not draw it. The count of them stays for the report.
        let placed: FxHashSet<u32> = deferred
            .iter()
            .filter_map(|e| if let crate::Waiting::Table(id) = e.0 { Some(id) } else { None })
            .collect();
        let without_place = all_kept
            .iter()
            .filter(|&&slot| {
                placed.is_empty()
                    || !self.retained.slots[slot as usize]
                        .as_ref()
                        .is_some_and(|s| placed.contains(&s.id))
            })
            .count() as u64;
        self.renderer.counts.sorted_without_place += without_place;
        // W636: the frame of each kept blend without a place, so that a capture can be taken
        // where the case happens (the report has the session's sum only).
        if without_place > 0 {
            let first: Vec<u32> = all_kept
                .iter()
                .filter_map(|&slot| self.retained.slots[slot as usize].as_ref().map(|s| s.id))
                .filter(|id| placed.is_empty() || !placed.contains(id))
                .take(4)
                .collect();
            println!(
                "sorted blend without a place: frame {} at {:.3} ms: {} of {} kept sorted blends, {} places in the frame; the first ids {:?}",
                self.renderer.counts.frames,
                crate::overlay::ticks() as f64 * 1000.0 / crate::overlay::ticks_per_second() as f64,
                without_place,
                all_kept.len(),
                placed.len(),
                first
            );
        }
        // Risk 34: a frame whose kept blends found no place at all points to a cause of the
        // frame (a scene or a Click that did not queue); a frame with some places, to a cause
        // of the shape.
        if placed.is_empty() {
            self.renderer.counts.sorted_without_place_no_places += without_place;
        }
        // An item after the world end (the engine flushed its queue in a later scene): the
        // post-processing reads the copy of the world depth, so what these blends write goes
        // into it ([`late_depth`]): the depth before the run here, after it at the end.
        let late = self.world_depth_kept && !deferred.is_empty();
        if late {
            crate::pass_report::on_request(&[super::player::LATE_BEFORE]);
            self.copy_depth(3, super::player::LATE_BEFORE);
            self.open_pass(None, None, None);
        } else if deferred
            .iter()
            .any(|e| matches!(&e.0, crate::Waiting::Draw(draw) if draw.data.counts[3] & crate::SOFT_BIT != 0))
        {
            self.copy_depth(3, super::player::SOFT_DEPTH);
            self.open_pass(None, None, None);
        }
        if deferred.is_empty() {
            return;
        }
        self.renderer.counts.merged_blends +=
            deferred.iter().filter(|e| matches!(e.0, crate::Waiting::Draw(_))).count() as u64;
        if !self.pass_wanted() {
            self.open_pass(None, None, None);
        }
        // The order of the flush is a plan made from the kinds of the queue (`SortedPlan`); the
        // steps run here in that order.
        let kinds: Vec<QueuedKind> = deferred
            .iter()
            .map(|(waiting, _)| match waiting {
                crate::Waiting::Draw(_) => QueuedKind::Draw,
                crate::Waiting::Held(..) => QueuedKind::Held,
                &crate::Waiting::Table(id) => QueuedKind::Table(id),
            })
            .collect();
        let waits: Vec<u32> = self.held_sorted_wait.iter().map(|waiting| waiting.0).collect();
        let plan = SortedPlan::build(&kinds, &waits, |id, placed| {
            self.retained.entries_of(id, EntryFilter::PLACED, placed)
        });
        self.renderer.counts.queued_places += plan.queued_places;
        self.renderer.counts.queued_not_sorted += plan.queued_not_sorted;
        for step in plan.steps {
            match step {
                SortedStep::Run(entries) => self.draw_sorted_split(view, entries),
                SortedStep::Draw(at) => {
                    if let crate::Waiting::Draw(draw) = &deferred[at].0 {
                        let draw = draw.clone();
                        self.issue(&draw);
                    }
                }
                SortedStep::Held(sources) => self.give_held_sources(&deferred, sources),
            }
        }
        self.retained.sorted_slots = all_kept;
        if late {
            self.merge_late_depth();
        }
    }
}

/// An entry of the engine's sorted queue, as [`SortedPlan`] reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum QueuedKind {
    /// A draw of the engine's path.
    Draw,
    /// A held shape.
    Held,
    /// A place of the table: the id of its instance.
    Table(u32),
}

/// Where a held shape of a [`SortedStep::Held`] comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HeldSource {
    /// The entry of the queue with this index.
    Queue(usize),
    /// The held draw of the table place with this id, which waited.
    Wait(u32),
}

/// A step of the flush of the sorted queue.
#[derive(Debug, PartialEq)]
pub(crate) enum SortedStep {
    /// The places of the table that follow each other, as one `draw_retained` call.
    Run(Vec<(u64, u32, u32, u32)>),
    /// The held shapes that follow each other, with no other draw between them, in one call. They
    /// draw from one copy of the picture, so that no surface shows another through its refraction
    /// (`flushWaterVolumes` of the Direct3D 9 path).
    Held(Vec<HeldSource>),
    /// The draw of the engine's path at this index of the queue.
    Draw(usize),
}

/// The order in which the sorted queue is flushed: the steps, and the counts of the places that
/// the plan read.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct SortedPlan {
    pub(crate) steps: Vec<SortedStep>,
    /// The places of the table in the queue.
    pub(crate) queued_places: u64,
    /// The places of the table with a slot that the table does not sort.
    pub(crate) queued_not_sorted: u64,
}

impl SortedPlan {
    /// Plans the flush of a queue of the kinds `queue`, in its order. `held_waits` are the ids of the
    /// table places whose held draw waits for its place; a place takes the first one with its id.
    /// `placed_entries` puts the sorted entries of an instance into the list and returns the number
    /// of its slots that the table does not sort ([`RetainedSet::entries_of`]). A run or a held
    /// group ends at a draw of the engine's path, and a run ends at a held shape. A place with
    /// entries ends a held group.
    pub(crate) fn build(
        queue: &[QueuedKind],
        held_waits: &[u32],
        mut placed_entries: impl FnMut(u32, &mut Vec<(u64, u32, u32, u32)>) -> u32,
    ) -> SortedPlan {
        let mut plan = SortedPlan::default();
        let mut waits = held_waits.to_vec();
        let mut run: Vec<(u64, u32, u32, u32)> = Vec::new();
        let mut held: Vec<HeldSource> = Vec::new();
        for (at, kind) in queue.iter().enumerate() {
            match *kind {
                QueuedKind::Draw => {
                    debug_assert!(
                        run.is_empty() || held.is_empty(),
                        "a run and a held group are never both open"
                    );
                    plan.close_run(&mut run);
                    plan.close_held(&mut held);
                    plan.steps.push(SortedStep::Draw(at));
                }
                QueuedKind::Held => {
                    plan.close_run(&mut run);
                    held.push(HeldSource::Queue(at));
                }
                QueuedKind::Table(id) => {
                    plan.queued_places += 1;
                    if let Some(wait) = waits.iter().position(|&waiting| waiting == id) {
                        waits.remove(wait);
                        plan.close_run(&mut run);
                        held.push(HeldSource::Wait(id));
                    } else {
                        let mut placed = Vec::new();
                        if placed_entries(id, &mut placed) != 0 {
                            plan.queued_not_sorted += 1;
                        }
                        if !placed.is_empty() {
                            plan.close_held(&mut held);
                            run.append(&mut placed);
                        }
                    }
                }
            }
        }
        plan.close_run(&mut run);
        plan.close_held(&mut held);
        plan
    }

    fn close_run(&mut self, run: &mut Vec<(u64, u32, u32, u32)>) {
        if !run.is_empty() {
            self.steps.push(SortedStep::Run(core::mem::take(run)));
        }
    }

    fn close_held(&mut self, held: &mut Vec<HeldSource>) {
        if !held.is_empty() {
            self.steps.push(SortedStep::Held(core::mem::take(held)));
        }
    }
}

impl Player {
    /// Gives the extension the held shapes of a [`SortedStep::Held`] in one call: the held shapes
    /// of the queue's entries, and the held draws of table places that waited, each taken out of
    /// the waiting list. The facts of the last one are those of the call.
    fn give_held_sources(&mut self, deferred: &[(crate::Waiting, u32)], sources: Vec<HeldSource>) {
        let (mut held, mut facts) = (Vec::new(), None);
        for source in sources {
            match source {
                HeldSource::Queue(at) => {
                    if let crate::Waiting::Held(shape, shape_facts) = &deferred[at].0 {
                        held.push((**shape).clone());
                        facts = Some(**shape_facts);
                    }
                }
                HeldSource::Wait(id) => {
                    if let Some(at) = self.held_sorted_wait.iter().position(|waiting| waiting.0 == id) {
                        let (_, shape, shape_facts) = self.held_sorted_wait.remove(at);
                        held.push(shape);
                        facts = Some(shape_facts);
                    }
                }
            }
        }
        self.give_held_run(&mut held, facts);
    }

    /// Gives the extension the held shapes that wait in `surfaces`, in one call, and empties
    /// the list. Nothing without shapes.
    fn give_held_run(&mut self, surfaces: &mut Vec<HeldDraw>, facts: Option<WorldFacts>) {
        if let (false, Some(facts)) = (surfaces.is_empty(), facts) {
            self.give_held_here(surfaces, &facts);
            surfaces.clear();
        }
    }

    /// Draws a run of the table's entries into the pass, with `view`: the view of the main pass
    /// for the sorted blends, or that of a view of its own. Nothing without entries or without
    /// a view.
    pub(crate) fn draw_sorted_run(&mut self, view: Option<RetainedView>, entries: Vec<(u64, u32, u32, u32)>) {
        if entries.is_empty() {
            return;
        }
        let Some(mut v) = view else { return };
        v.target = self.pass_target;
        self.end_run();
        self.draw_retained_view(&v, Some(&entries), "retained sorted blends");
        self.forget_bound();
    }

    /// Draws the places of a view of its own ([`Item::ViewPlaces`], [`Item::ViewSorted`]):
    /// every slot of each instance, in the places' order, with the view of the group's scene in
    /// its own scene slot. A slot with an extra instance draws from it ([`SavedPlace::copies`]).
    /// The kind of the view decides about the slots that the extension holds
    /// ([`ViewKind::draws_held`]). The engine displayed each place: no cull.
    pub(super) fn draw_view_run(&mut self, group: usize, places: &[SavedPlace]) {
        if places.is_empty() {
            return;
        }
        let draws_held = self.views.group(group).is_some_and(|g| g.kind.draws_held());
        let mut entries = Vec::new();
        for place in places {
            let before = entries.len();
            self.retained
                .entries_of(place.id, EntryFilter::view(draws_held), &mut entries);
            if entries.len() == before {
                self.renderer.counts.view_places_empty += 1;
            }
        }
        // A run with nothing to draw takes no scene slot: the slots of the frame are few
        // ([`SCENE_SLOTS`]).
        if entries.is_empty() {
            return;
        }
        let Some(slot) = self.view_slot(group) else {
            // Not drawn: the scene has no view, or the slots were full (counted as a view).
            if self.views.group(group).is_some_and(|g| g.facts.is_none()) {
                self.renderer.counts.view_places_no_view += places.len() as u64;
            }
            return;
        };
        self.renderer.counts.view_places += places.len() as u64;
        let view = RetainedView {
            scene_slot: slot,
            classes: !0,
            planes: [[0.0; 4]; 6],
            // The cull of each shape is its own (`material::derive`), in every view.
            flip_cull: false,
            force_depth_test: false,
            target: self.pass_target,
            samples: self.pass_samples,
            split: None,
            land: false,
        };
        self.retained
            .draw_from_copies(places, self.renderer.retained_instances as u32);
        self.draw_sorted_run(Some(view), entries);
        // Also when nothing was drawn: the next draws of the table take their own instances.
        self.retained.place_copies.clear();
    }

    /// The scene slot of a group's view, written at its first draw. [`None`] when the group has
    /// no view yet or all slots are taken (counted, and the first time in the log).
    fn view_slot(&mut self, group: usize) -> Option<u32> {
        let g = self.views.group(group)?;
        let facts = g.facts?;
        if let Some(slot) = g.slot {
            return Some(slot);
        }
        if g.dropped {
            return None;
        }
        let world_camera = g.world_camera;
        let Some(slot) = engine::views::take_slot(&mut self.renderer.scene_slots_used, SCENE_SLOTS) else {
            if self.renderer.counts.views_dropped == 0 {
                println!(
                    "views: all {SCENE_SLOTS} scene slots of the frame are taken: a view of its own is not drawn (frame {})",
                    self.renderer.counts.frames
                );
            }
            self.renderer.counts.views_dropped += 1;
            self.views.group_mut(group)?.dropped = true;
            return None;
        };
        // The shade is the world camera's, made once in the frame ([`engine::views::shade_choice`]).
        let shade = match engine::views::shade_choice(world_camera, self.shade_frame.is_some(), self.shade_last.is_some()) {
            engine::views::ShadeChoice::Make => {
                let shaded = self.make_table_shade(&facts.view);
                let shade = shaded.1;
                self.table_shaded = Some(shaded);
                shade
            }
            engine::views::ShadeChoice::ThisFrame => self.shade_frame.flatten(),
            engine::views::ShadeChoice::LastFrame => {
                self.renderer.counts.view_shade_late += 1;
                self.shade_last.flatten()
            }
            engine::views::ShadeChoice::None => None,
        };
        let fog_range = self.view_fog_range(group);
        let scene = self.view_scene(&facts, fog_range, shade.as_ref());
        self.renderer.write_scene(slot, &scene);
        let g = self.views.group_mut(group)?;
        g.slot = Some(slot);
        self.renderer.counts.views += 1;
        Some(slot)
    }
}

/// The table's lights as the extension shaded them in this frame: before `draw_retained_main`
/// takes them (`Player::table_shaded`), or after (`Player::lights_drawn`).
pub(crate) fn shaded_lights<'a>(
    table_shaded: &'a Option<(Vec<LightData>, Option<TableShade>)>,
    lights_drawn: &'a Option<Vec<LightData>>,
) -> Option<&'a [LightData]> {
    let kept = table_shaded.as_ref().map(|(lights, _)| lights);
    kept.or(lights_drawn.as_ref()).map(Vec::as_slice)
}

/// The values a shade of the table gives a view's scene ([`Extension::shade_table`]).
fn apply_shade(scene: &mut SceneData, shade: &TableShade) {
    let s = shade.ambient_scale;
    scene.scene_ambient = [
        scene.scene_ambient[0] * s[0],
        scene.scene_ambient[1] * s[1],
        scene.scene_ambient[2] * s[2],
        scene.scene_ambient[3],
    ];
    // Each retained draw's own ambient is multiplied by the factor in the shader.
    scene.ambient_scale = [s[0], s[1], s[2], 1.0];
    scene.extension5 = shade.extension5;
    scene.extension7 = shade.extension7;
    // The shade puts the fog of a draw on the distance from the camera: the scene's fog takes
    // it too, or a retained shape off the axis of the view gets less fog than the same shape on
    // the engine's path.
    if shade.radial_fog {
        scene.fog[3] = 1.0;
    }
    // The table's kinds are of the world, never of the sky: the stage key of a table's draw
    // has the sky's bits as constants ([`crate::stage_shaders::SKY_BITS`]).
    let sky = crate::stage_shaders::SKY_BITS;
    if shade.flags.iter().any(|flags| flags & sky != 0) && !TABLE_SKY_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        println!("retained: a table kind had a sky bit from the extension's shade: dropped");
    }
    for (k, flags) in shade.flags.iter().enumerate() {
        scene.counts[k / 4][k % 4] = *flags & !sky;
    }
}

/// The line of [`apply_shade`] for a sky bit of a table's kind is said once.
static TABLE_SKY_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod bone_tests {
    use super::{slot_bones, NO_BONES};

    #[test]
    fn a_slot_waits_for_the_bones_its_list_names() {
        // No list: any number of bones.
        assert_eq!(slot_bones(40, 26, 0), 40);
        // A list that names the matrix after the 26 bones of the skin.
        assert_eq!(slot_bones(40, 26, 27), NO_BONES);
        assert_eq!(slot_bones(40, 27, 27), 40);
    }
}

#[cfg(test)]
mod bucket_tests {
    use super::BucketTable;

    /// Takes 1000 keys of the cycle, gives them back, and starts a frame when `frame_start`.
    fn cycles(frame_start: bool) -> BucketTable<u64> {
        let mut table = BucketTable::new();
        for cycle in 0..5u64 {
            let indexes: Vec<u32> = (0..1000).map(|k| table.take(cycle * 10_000 + k).0).collect();
            for index in indexes {
                table.give(index);
            }
            if frame_start {
                table.frame_start();
            }
        }
        table
    }

    /// Keys that come and go in cycles, each cycle with new keys (a texture loaded again has a
    /// new handle), keep the list at the keys of one cycle (W718 B: 20934 buckets after 5
    /// cycles of a walk). The null test: without the frame starts no index is freed, and the
    /// list has the keys of all cycles, as with a push for each new key.
    #[test]
    fn keys_that_come_and_go_in_cycles_keep_the_list_bounded() {
        let table = cycles(true);
        assert_eq!(table.places(), 1000);
        assert_eq!(table.in_use, 0);
        assert!(table.index_of.is_empty());
        assert_eq!(cycles(false).places(), 5000);
    }

    /// In the frame in which its last use goes, an index keeps its key: the key taken again
    /// gets the same index, and a new key gets another index. A new key takes it only after
    /// the frame starts.
    #[test]
    fn an_index_is_free_for_a_new_key_only_after_the_frame_starts() {
        let mut table = BucketTable::new();
        let (a, new) = table.take(1u64);
        assert!(new);
        table.give(a);
        assert_eq!(table.take(1), (a, false), "the same key in the same frame");
        table.give(a);
        let (b, new) = table.take(2);
        assert!(new && b != a, "a new key in the frame of the free");
        table.frame_start();
        assert_eq!(table.take(3), (a, true), "a new key after the frame start");
        assert_eq!(table.take(2), (b, false));
        assert_eq!((table.places(), table.in_use), (2, 2));
    }

    /// An index whose uses went to 0 twice in one frame goes to the free list once.
    #[test]
    fn an_index_freed_twice_in_a_frame_is_free_once() {
        let mut table = BucketTable::new();
        let (a, _) = table.take(1u64);
        table.give(a);
        let _ = table.take(1);
        table.give(a);
        table.frame_start();
        let (b, _) = table.take(2);
        let (c, _) = table.take(3);
        assert_eq!(b, a);
        assert_ne!(c, a);
        assert_eq!(table.places(), 2);
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    pub(super) fn slot(id: u32) -> Slot {
        Slot {
            id,
            geometry: 0,
            material: 0,
            class: 0,
            flags: 0,
            colours: [0.0; 14],
            exact: [0.0; 3],
            world: [0.0; 16],
            bound: [0.0, 0.0, 0.0, 1.0],
            bucket: 0,
            cast_group: 0,
            kind: 0,
            data: Box::new(bytemuck::Zeroable::zeroed()),
            overflow: None,
            ranges: Vec::new(),
            base_vertex: 0,
            sorted: false,
            alpha_test: false,
            fog_map: false,
            pinned: [0; PINNED],
            bones_first: NO_BONES,
            bones_needed: 0,
            no_lights: false,
            claim: None,
            held: false,
            no_cast: false,
            uv_base: None,
            effect_entries: Vec::new(),
            engine_run: [0; 2],
            world_run: None,
            land: LandRole::None,
        }
    }

    /// A use of the bucket of `texture`, as `retained_insert` takes it for a slot. The list of
    /// buckets has no bucket at the index: these tests draw nothing.
    fn bucket_use(set: &mut RetainedSet, texture: u32) -> u32 {
        let key = PipelineKey {
            fvf: 0,
            stride: 0,
            topology: 0,
            blend: [0; 3],
            depth: [0; 3],
            cull: 0,
            fill: 0,
            stencil: [0; 7],
            color_write: 0,
            samples: 1,
            target: TARGET_SCENE,
            stages: 0,
            debug: 0,
            past_far: false,
            part: crate::data::DrawPart::Picture,
            glows: false,
        };
        let mut textures = [0; STAGES];
        textures[0] = texture;
        let bucket_key = BucketKey {
            class: 0,
            key,
            stencil: 0,
            vertices: 1,
            indexes: 2,
            textures,
            samplers: [[0; 5]; STAGES],
        };
        set.bucket_table.take(bucket_key).0
    }

    /// A use of the cast group of the pools `vertices`, as `retained_insert` takes it for a slot.
    /// The list of cast groups has no group at the index, as with [`bucket_use`].
    pub(super) fn group_use(set: &mut RetainedSet, key: &PipelineKey, alpha: bool, vertices: usize) -> u32 {
        set.cast_group_table.take(CastGroupKey::of(key, alpha, vertices, 2)).0
    }

    /// A use of the bucket of `texture` and of its cast group, for `slot`.
    fn uses(set: &mut RetainedSet, slot: &mut Slot, texture: u32) {
        slot.bucket = bucket_use(set, texture);
        let key = set.bucket_table.keys[slot.bucket as usize].key;
        slot.cast_group = group_use(set, &key, false, 1);
    }

    /// A slot of the instance `id` in the table, as `retained_insert` puts it.
    fn put(set: &mut RetainedSet, id: u32) {
        let index = set.slots.len() as u32;
        let mut made = slot(id);
        uses(set, &mut made, 0);
        set.slots.push(Some(made));
        set.cull.push(CullEntry::of(set.slots.last().and_then(Option::as_ref)));
        set.instances.entry(id).or_default().slots.push(index);
    }

    /// A slot of the instance `id` out of the box.
    fn put_far(set: &mut RetainedSet, id: u32) {
        put(set, id);
        let index = set.slots.len() - 1;
        set.slots[index].as_mut().unwrap().bound[0] = 100.0;
        set.cull[index] = CullEntry::of(set.slots[index].as_ref());
    }

    /// An instance that goes gives back the use of the bucket of each of its slots (W718 B).
    /// In 5 cycles of 100 instances that come with new texture handles and go, as on a walk that
    /// passes a place again, the list of buckets keeps the places of one cycle, and no bucket
    /// is in use at the end.
    #[test]
    fn the_buckets_of_removed_instances_are_used_again() {
        let mut set = RetainedSet::new();
        for cycle in 0..5u32 {
            for id in 0..100u32 {
                let index = set.take_slot();
                let mut made = slot(id);
                uses(&mut set, &mut made, 1 + cycle * 1000 + id);
                set.slots[index as usize] = Some(made);
                set.instances.entry(id).or_default().slots.push(index);
            }
            assert_eq!(set.bucket_table.in_use, 100, "cycle {cycle}");
            // One cast group: the textures are not in its key.
            assert_eq!(set.cast_group_table.in_use, 1, "cycle {cycle}");
            for id in 0..100u32 {
                let _ = set.remove(id);
            }
            set.free_unused_buckets();
            assert_eq!(set.bucket_table.places(), 100, "cycle {cycle}");
            assert_eq!(set.cast_group_table.places(), 1, "cycle {cycle}");
        }
        assert_eq!(set.bucket_table.in_use, 0);
        assert!(set.bucket_table.index_of.is_empty());
        assert_eq!(set.cast_group_table.in_use, 0);
        assert!(set.cast_group_table.index_of.is_empty());
    }

    /// A cast group whose last slot went keeps its index and its key until the next frame starts:
    /// a cast of this frame can still name it. A slot of the same key in the frame takes the same
    /// index again; after the frame's start, a new key takes the freed index (W866 4.1).
    #[test]
    fn a_cast_group_index_is_free_only_at_the_next_frame() {
        let mut set = RetainedSet::new();
        let key = set_key();
        let first = group_use(&mut set, &key, false, 1);
        set.cast_group_table.give(first);
        assert_eq!(set.cast_group_table.in_use, 0);
        // The same key in the frame: the same index.
        assert_eq!(group_use(&mut set, &key, false, 1), first);
        set.cast_group_table.give(first);
        // Another key in the frame: a new index, the old one still holds its key.
        let other = group_use(&mut set, &key, true, 1);
        assert_ne!(other, first);
        set.free_unused_buckets();
        // After the frame's start, a third key takes the freed index.
        assert_eq!(group_use(&mut set, &key, false, 7), first);
    }

    fn set_key() -> PipelineKey {
        PipelineKey {
            fvf: 0x112,
            stride: 32,
            topology: 4,
            blend: [0; 3],
            depth: [1, 1, 4],
            cull: 1,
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

    /// A draw of 8 stages takes a second slot for its overflow record, as `retained_insert` does
    /// (`take_slots`); `records` writes its record with the distance to that slot, and the
    /// overflow record there; `remove` frees both slots, and the next draw of 8 stages takes
    /// them again, so the table does not grow (W20). A draw of 6 stages takes one slot.
    #[test]
    fn an_overflow_slot_is_freed_with_its_draw_and_taken_again() {
        let place = |set: &mut RetainedSet, id: u32, stages: usize| {
            let mut data: DrawData = bytemuck::Zeroable::zeroed();
            data.counts[1] = stages as u32;
            data.stage_mut(stages - 1).color = [id, 0, 0, 0];
            let (index, overflow) = set.take_slots(&data);
            let mut taken = slot(id);
            *taken.data = data;
            taken.overflow = overflow;
            uses(set, &mut taken, 0);
            set.slots[index as usize] = Some(taken);
            set.instances.entry(id).or_default().slots.push(index);
            (index, overflow)
        };
        let read = |bytes: &[u8]| {
            let mut data: DrawData = bytemuck::Zeroable::zeroed();
            bytemuck::bytes_of_mut(&mut data)[..RECORD_SIZE].copy_from_slice(bytes);
            data
        };
        let mut set = RetainedSet::new();
        assert_eq!(place(&mut set, 1, crate::data::RECORD_STAGES), (0, None));
        assert_eq!(place(&mut set, 2, STAGES), (1, Some(2)));
        assert_eq!(set.counts.overflow_slots, 1);

        let mut written = Vec::new();
        set.slots[1]
            .as_ref()
            .unwrap()
            .records(1, 3, |at, bytes| written.push((at, read(bytes))));
        assert_eq!(written.len(), 2);
        let ((main_at, main), (more_at, more)) = (&written[0], &written[1]);
        assert_eq!((*main_at, *more_at), (1, 2));
        assert_eq!(main.stages[0].slots[3], 1, "the distance from slot 1 to slot 2");
        let last = STAGES - 1 - crate::data::RECORD_STAGES;
        assert_eq!(more.stages[last].color[0], 2, "the last stage of draw 2");

        let _ = set.remove(2);
        assert_eq!(set.counts.overflow_slots, 0);
        assert!(set.slots[1].is_none() && set.slots[2].is_none());
        assert_eq!(place(&mut set, 3, STAGES), (1, Some(2)), "the two free slots again");
        assert_eq!((set.slots.len(), set.counts.overflow_slots), (3, 1));

        // The segment has room for 2 slots: slot 1 is below it, its overflow slot 2 is not. The
        // slot does not fit, writes no record and is not drawn; slot 0 still fits.
        let mut written = Vec::new();
        let draw = set.slots[1].as_ref().unwrap();
        assert!(!draw.fits(1, 2));
        draw.records(1, 2, |at, _| written.push(at));
        assert!(written.is_empty(), "{written:?}");
        assert!(set.slots[0].as_ref().unwrap().fits(0, 2));
        assert!(draw.fits(1, 3));
    }

    /// A set in a relative scene whose camera is at `camera`, with two slots: one that is not
    /// skinned at the exact place `PLACE`, and a skinned one.
    const PLACE: [f64; 3] = [400000.04, -250000.125, 1234.5];
    fn set_at(camera: [f64; 3]) -> RetainedSet {
        let mut set = RetainedSet::new();
        put(&mut set, 1);
        put(&mut set, 2);
        set.slots[0].as_mut().unwrap().exact = PLACE;
        let skinned = set.slots[1].as_mut().unwrap();
        skinned.flags = INSTANCE_SKINNED;
        skinned.exact = PLACE;
        // The first start of a world: the scene's kind changes, and everything goes up whole.
        assert!(set.rebase(Some(camera), &FxHashMap::default(), &mut []));
        assert!(set.all_dirty && !set.instances_dirty);
        assert_eq!((set.counts.rebases, set.counts.kind_changes), (0, 1));
        set.all_dirty = false;
        set.bones_dirty = false;
        set
    }

    /// A relative record with the rotation `turn` in each number, at `exact`.
    fn record(flags: u32, turn: f32, exact: [f64; 3]) -> Retained {
        Retained {
            class: 0,
            flags: flags | 1,
            geometry: 1,
            material: 1,
            rotation: [turn; 12],
            exact,
            stored: [0.0; 3],
            colours: [0.0; 14],
            bound: [0.0; 4],
        }
    }

    /// The place of the instance `id` of `set` now, as the player saves it.
    fn saved(set: &RetainedSet, id: u32, shown: Retained) -> SavedPlace {
        let bones = if skinned(&shown) {
            set.bones_now(id).to_vec()
        } else {
            Vec::new()
        };
        SavedPlace {
            id,
            shown: Some(shown),
            bones,
            ..SavedPlace::default()
        }
    }

    /// A pose of `count` bones, each with its own numbers from `n`, and its record.
    fn pose(count: usize, n: f32) -> Vec<Bone> {
        (0..count)
            .map(|i| ([n + i as f32; 9], [f64::from(n) + i as f64; 3]))
            .collect()
    }
    fn send_pose(set: &mut RetainedSet, id: u32, pose: &[Bone]) {
        let mut data = Vec::new();
        for (rotation, exact) in pose {
            data.extend(rotation.iter().flat_map(|f| f.to_le_bytes()));
            data.extend(exact.iter().flat_map(|f| f.to_le_bytes()));
        }
        set.set_bones(id, pose.len() as u32, [0.0; 4], &data);
    }

    /// [`RetainedSet::copy_place`] in a view with no camera: it makes no record.
    fn copy(set: &RetainedSet, place: &mut SavedPlace, now: Option<&Retained>, room: usize, instances: &mut Vec<Instance>) {
        set.copy_place(place, now, None, room, instances, |_| panic!("a record with no camera"));
    }

    /// Two places of a rigid shape draw with their own turns, for the origin at the draw. A
    /// place whose turn and place are the same now has no copy (W592).
    #[test]
    fn a_place_draws_with_the_transform_that_its_view_shows() {
        let camera = [400010.0, -250000.0, 1200.0];
        let mut set = set_at(camera);
        let moved = [PLACE[0] + 8.0, PLACE[1], PLACE[2]];
        let (first, second, now) = (record(0, 1.0, PLACE), record(0, 2.0, moved), record(0, 3.0, moved));
        let mut places = [first, second, now].map(|shown| saved(&set, 1, shown));
        let mut instances = vec![Instance::zeroed()];
        for place in &mut places {
            assert_eq!(set.save_pose(place, Some(&now)), None);
            copy(&set, place, Some(&now), 2, &mut instances);
        }
        assert_eq!(places[0].copies, [(0, 1)]);
        assert_eq!(places[1].copies, [(0, 2)]);
        assert!(places[2].copies.is_empty());
        assert_eq!(instances.len(), 3);
        assert_eq!(instances[1].world, first.world_at(&camera));
        assert_eq!(instances[2].world, second.world_at(&camera));
        assert!(instances[1..].iter().all(|i| i.record == [0, 0, 0, 0]), "slot 0, no bones");

        // The origin moved between the place and its draw.
        let next = [400020.5, -250003.25, 1201.0];
        assert!(set.rebase(Some(next), &FxHashMap::default(), &mut []));
        let mut place = saved(&set, 1, first);
        copy(&set, &mut place, Some(&now), 2, &mut instances);
        assert_eq!(place.copies, [(0, 3)]);
        let expected: [f32; 3] = core::array::from_fn(|i| (PLACE[i] - next[i]) as f32);
        assert_eq!(instances[3].world[12..15], expected);

        // No copy: another colour or material only, no instance any more, another skinned flag,
        // and a slot with no record.
        let other = Retained {
            colours: [1.0; 14],
            material: 2,
            ..first
        };
        for (now, room) in [
            (Some(other), 2),
            (None, 2),
            (Some(record(INSTANCE_SKINNED, 3.0, moved)), 2),
            (Some(now), 0),
        ] {
            let mut place = saved(&set, 1, first);
            assert_eq!(set.save_pose(&mut place, now.as_ref()), None);
            copy(&set, &mut place, now.as_ref(), room, &mut instances);
            assert!(place.copies.is_empty());
        }
        assert_eq!(instances.len(), 4);
    }

    /// Two places of a skinned shape draw with their own poses from spare ranges of bones. The
    /// instance keeps its range and its bones, and a spare range is taken again (W592).
    #[test]
    fn a_place_draws_with_the_pose_that_its_view_shows() {
        let mut set = set_at([400010.0, -250000.0, 1200.0]);
        let shown = record(INSTANCE_SKINNED, 1.0, PLACE);
        set.slots[1].as_mut().unwrap().bones_needed = 2;
        let poses = [pose(2, 10.0), pose(2, 20.0), pose(2, 30.0)];
        let mut places = Vec::new();
        for pose in &poses {
            send_pose(&mut set, 2, pose);
            places.push(saved(&set, 2, shown));
        }
        set.bones_dirty = false;
        // The skinned shape also moved: its bones place it, so only they count.
        let now = record(INSTANCE_SKINNED, 2.0, [0.0; 3]);
        let mut instances = Vec::new();
        let mut spares = Vec::new();
        for place in &mut places {
            spares.extend(set.save_pose(place, Some(&now)));
            copy(&set, place, Some(&now), 2, &mut instances);
        }
        assert_eq!(spares, [(2, 2), (4, 2)]);
        assert!(set.bones_dirty);
        assert_eq!(set.bones[2..4], poses[0]);
        assert_eq!(set.bones[4..6], poses[1]);
        // The live pose, in its own range.
        assert_eq!((set.bones_of[&2], set.bones_now(2)), ((0, 2), &poses[2][..]));
        assert_eq!(set.slots[1].as_ref().unwrap().bones_first, 0);
        assert_eq!(places[0].copies, [(1, 0)]);
        assert_eq!(places[1].copies, [(1, 1)]);
        assert!(places[2].spare.is_none() && places[2].copies.is_empty());
        assert_eq!(instances[0].record, [1, 2, 0, 0]);
        assert_eq!(instances[1].record, [1, 4, 0, 0]);
        assert!(instances.iter().all(|i| i.world == IDENTITY));

        // The next run takes the two ranges again: the bones do not grow.
        set.free_spares(spares);
        let mut spares = Vec::new();
        for pose in &poses[..2] {
            let mut place = saved(&set, 2, shown);
            place.bones.clone_from(pose);
            spares.extend(set.save_pose(&mut place, Some(&now)));
        }
        spares.sort_unstable();
        assert_eq!(spares, [(2, 2), (4, 2)]);
        assert_eq!((set.bones.len(), set.bones_now(2)), (6, &poses[2][..]));

        // Another number of bones now: the live instance has a new range, and the place keeps
        // its two bones. A slot that needs a third one has no copy.
        let live = pose(3, 40.0);
        send_pose(&mut set, 2, &live);
        let mut place = saved(&set, 2, shown);
        place.bones.clone_from(&poses[0]);
        let (first, count) = set.save_pose(&mut place, Some(&now)).expect("the pose changed");
        assert_eq!(set.bones[first as usize..(first + count) as usize], poses[0]);
        assert_eq!(set.bones_now(2), live);
        instances.clear();
        set.slots[1].as_mut().unwrap().bones_needed = 3;
        copy(&set, &mut place, Some(&now), 2, &mut instances);
        assert!(place.copies.is_empty() && instances.is_empty());

        // Another geometry, another skinned flag, or no saved bones: as today.
        let geometry = Retained { geometry: 2, ..now };
        for (now, bones) in [
            (geometry, poses[0].clone()),
            (record(0, 2.0, PLACE), poses[0].clone()),
            (now, Vec::new()),
        ] {
            let mut place = saved(&set, 2, shown);
            place.bones = bones;
            assert_eq!(set.save_pose(&mut place, Some(&now)), None);
            copy(&set, &mut place, Some(&now), 2, &mut instances);
            assert!(place.copies.is_empty() && instances.is_empty());
        }
    }

    /// The numbers of the copies when the segment of the table and the frame's instances grow: a
    /// copy made after `follow_segment` keeps its slot past the old end, also in a later part of
    /// the frame, and its draws take the instance after the new segment. A slot without a copy,
    /// and each slot after the run, takes its own instance (W592).
    #[test]
    fn the_numbers_of_the_copies_are_right_after_a_growth() {
        let mut set = set_at([400010.0, -250000.0, 1200.0]);
        put(&mut set, 3);
        // A segment of 2 slots grows to 4: the frame's draw names record 2, its first one.
        let mut draw = Instance::zeroed();
        draw.record = [2, 0, 0, 0];
        let mut instances = vec![draw];
        Instance::follow_segment(&mut instances, 2, 4);
        let mut place = saved(&set, 3, record(0, 1.0, PLACE));
        copy(&set, &mut place, Some(&record(0, 2.0, PLACE)), 4, &mut instances);
        assert_eq!(place.copies, [(2, 1)]);
        assert_eq!((instances[0].record[0], instances[1].record[0]), (4, 2));

        // A later part of the frame: the segment grows to 8, and there are more instances.
        instances.push(draw);
        Instance::follow_segment(&mut instances, 4, 8);
        assert_eq!((instances[0].record[0], instances[1].record[0]), (8, 2));

        assert_eq!(set.first_instance_of(2), 2);
        set.draw_from_copies(core::slice::from_ref(&place), 8);
        assert_eq!((set.first_instance_of(2), set.first_instance_of(0)), (9, 0));
        set.place_copies.clear();
        assert_eq!(set.first_instance_of(2), 2);
    }

    use crate::effect_turn::{Camera, Chain, Link, Transform};

    /// The chain of [`with_effects`], and its entries: the moving effect and a plain one.
    const CHAIN: u32 = 5;
    const MOVING: u32 = 0;
    const PLAIN: u32 = 1;

    /// A camera at `location` that looks along x, forwards or back.
    fn camera_along_x(forwards: bool, location: [f64; 3]) -> Camera {
        let sign = if forwards { 1.0 } else { -1.0 };
        Camera {
            direction: [sign, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            right: [0.0, 0.0, sign],
            location,
        }
    }

    /// `set` with the entries of two texture effects, made for the camera `main`: one under a
    /// billboard that faces the camera, for a map that takes the position, and a plain one. The
    /// slot 0 names the moving one in the stages 1 and 7 (7 is in its overflow record) and the
    /// plain one in the stage 2. The skinned slot 1 names the moving one in the stage 1.
    fn with_effects(set: &mut RetainedSet, main: &Camera) {
        let still = Transform {
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            translation: [0.0; 3],
            scale: 1.0,
        };
        let chain = Chain {
            coordinates: 0,
            root: still,
            root_exact: PLACE,
            links: vec![Link { kind: 0, local: still }],
            model_matrix: still.rotation,
            model_translation: [0.5, 0.25, 0.0],
        };
        set.effect_chains.insert(CHAIN, chain);
        for key in [EntryKey::Chain(CHAIN), EntryKey::Plain([0; 13])] {
            set.effect_entries.push(Some(EffectEntry {
                key,
                users: 1,
                matrix: [0.0; 16],
            }));
        }
        set.turn_effects(main);
        let mut name = |slot: usize, stage: usize, entry: u32| {
            let data = &mut *set.slots[slot].as_mut().unwrap().data;
            data.counts[1] = data.counts[1].max(stage as u32 + 1);
            data.stage_mut(stage).slots[2] = entry + 1;
        };
        name(0, 1, MOVING);
        name(0, 2, PLAIN);
        name(0, 7, MOVING);
        name(1, 1, MOVING);
    }

    /// The records of a frame after the segment of the table, as [`Renderer::record`] numbers
    /// them: the next number, and the data of each.
    struct Records(u32, Vec<DrawData>);
    impl Records {
        fn put(&mut self, data: &DrawData) -> Option<u32> {
            let number = self.0;
            self.0 += data.frame_record_count() as u32;
            self.1.push(*data);
            Some(number)
        }
    }

    /// Each view draws a moving texture effect for its own camera, also when the shape did not
    /// change. The main view's camera needs no copy, and the plain entry stays. A stage of the
    /// overflow record has its matrix there (W592).
    #[test]
    fn a_view_draws_a_moving_effect_for_its_camera() {
        let origin = [400010.0, -250000.0, 1200.0];
        let mut set = set_at(origin);
        // The main camera's turn of the billboard is the identity.
        let main = Camera {
            direction: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            location: origin,
        };
        with_effects(&mut set, &main);
        let entries: Vec<[f32; 16]> = set.effect_entries.iter().flatten().map(|e| e.matrix).collect();
        let cameras = [camera_along_x(true, origin), camera_along_x(false, origin)];
        let matrices = cameras.map(|camera| {
            let (matrix, translation) = set.effect_chains[&CHAIN].stage_projection(&camera, &origin);
            crate::effect_turn::texture_matrix(&matrix, &translation)
        });
        assert_ne!(matrices[0], matrices[1]);
        assert!(matrices.iter().all(|m| *m != entries[MOVING as usize]));

        let now = record(0, 1.0, PLACE);
        let mut records = Records(4, Vec::new());
        let mut instances = Vec::new();
        let mut place = saved(&set, 1, now);
        set.copy_place(&mut place, Some(&now), Some(&main), 2, &mut instances, |d| records.put(d));
        copy(&set, &mut place, Some(&now), 2, &mut instances);
        assert!(place.copies.is_empty() && instances.is_empty() && records.1.is_empty());

        for (index, (camera, matrix)) in cameras.iter().zip(&matrices).enumerate() {
            let mut place = saved(&set, 1, now);
            set.copy_place(&mut place, Some(&now), Some(camera), 2, &mut instances, |d| records.put(d));
            assert_eq!(place.copies, [(0, index as u32)]);
            // Each has 8 stages: a record and its overflow record.
            assert_eq!(instances[index].record, [4 + 2 * index as u32, 0, 0, 0]);
            assert_eq!(instances[index].world, set.slots[0].as_ref().unwrap().world);
            let data = &records.1[index];
            for stage in [1, 7] {
                assert_eq!(data.texture_transform(stage), matrix);
                assert_eq!(data.stage(stage).slots[2], 0);
            }
            assert_eq!(data.stage(2).slots[2], PLAIN + 1);
            assert_eq!(data.texture_transform(2), &[0.0; 16]);
            let mut bytes = Vec::new();
            data.frame_records(&mut bytes);
            assert_eq!(bytes.len(), 2 * RECORD_SIZE);
            let mut overflow: DrawData = bytemuck::Zeroable::zeroed();
            bytemuck::bytes_of_mut(&mut overflow)[..RECORD_SIZE].copy_from_slice(&bytes[RECORD_SIZE..]);
            let later = 7 - crate::data::RECORD_STAGES;
            assert_eq!(&overflow.texture_transforms[later], matrix);
            assert_eq!(overflow.stages[later].slots[2], 0);
        }
        // The slot and the entries of the main view stay.
        assert_eq!(set.slots[0].as_ref().unwrap().data.stage(1).slots[2], MOVING + 1);
        let after: Vec<[f32; 16]> = set.effect_entries.iter().flatten().map(|e| e.matrix).collect();
        assert_eq!(after, entries);

        // The shape also moved: the saved transform, with the view's record. With no room for a
        // record, the saved transform with the slot's record; and no copy when it did not move.
        let moved = record(0, 2.0, PLACE);
        let mut place = saved(&set, 1, now);
        set.copy_place(&mut place, Some(&moved), Some(&cameras[0]), 2, &mut instances, |d| {
            records.put(d)
        });
        assert_eq!(
            (instances[2].record, instances[2].world),
            ([8, 0, 0, 0], now.world_at(&origin))
        );
        let mut place = saved(&set, 1, now);
        set.copy_place(&mut place, Some(&moved), Some(&cameras[0]), 2, &mut instances, |_| None);
        assert_eq!(
            (instances[3].record, instances[3].world),
            ([0, 0, 0, 0], now.world_at(&origin))
        );
        let mut place = saved(&set, 1, now);
        set.copy_place(&mut place, Some(&now), Some(&cameras[0]), 2, &mut instances, |_| None);
        assert!(place.copies.is_empty());

        // A later growth of the segment moves the records of the frame, and no slot.
        Instance::follow_segment(&mut instances, 4, 8);
        let numbers: Vec<u32> = instances.iter().map(|i| i.record[0]).collect();
        assert_eq!(numbers, [8, 10, 12, 0]);
    }

    /// A skinned shape with a moving effect keeps the first of its own bones, or takes the first
    /// of its saved ones when its pose changed, also after the table's segment grew. Without its
    /// bones it has no copy (W592).
    #[test]
    fn a_skinned_shape_with_a_moving_effect_keeps_its_bones() {
        let origin = [400010.0, -250000.0, 1200.0];
        let mut set = set_at(origin);
        let main = camera_along_x(true, origin);
        with_effects(&mut set, &main);
        let view = camera_along_x(false, origin);
        let now = record(INSTANCE_SKINNED, 1.0, PLACE);
        let mut records = Records(4, Vec::new());
        let mut instances = Vec::new();

        // Its bones did not come yet.
        let mut place = saved(&set, 2, now);
        set.copy_place(&mut place, Some(&now), Some(&view), 2, &mut instances, |d| records.put(d));
        assert!(place.copies.is_empty() && records.1.is_empty());

        // Another instance has the first three bones.
        send_pose(&mut set, 9, &pose(3, 50.0));
        send_pose(&mut set, 2, &pose(2, 10.0));
        let mut first = saved(&set, 2, now);
        set.copy_place(&mut first, Some(&now), Some(&view), 2, &mut instances, |d| records.put(d));
        send_pose(&mut set, 2, &pose(2, 20.0));
        let mut second = saved(&set, 2, now);
        second.bones = pose(2, 10.0);
        assert_eq!(set.save_pose(&mut second, Some(&now)), Some((5, 2)));
        set.copy_place(&mut second, Some(&now), Some(&view), 2, &mut instances, |d| records.put(d));
        assert_eq!((&first.copies[..], &second.copies[..]), (&[(1, 0)][..], &[(1, 1)][..]));
        assert_eq!(instances[0].record, [4, 3, 0, 0]);
        assert_eq!(instances[1].record, [5, 5, 0, 0]);
        Instance::follow_segment(&mut instances, 4, 8);
        assert_eq!(instances[0].record, [8, 3, 0, 0]);
        assert_eq!(instances[1].record, [9, 5, 0, 0]);
    }

    #[test]
    fn the_origin_is_the_camera_at_each_change_of_its_place() {
        let first = [400010.0, -250000.0, 1200.0];
        let mut set = set_at(first);
        // The camera stands: no rebase, to the bit.
        assert!(!set.rebase(Some(first), &FxHashMap::default(), &mut []));
        assert!(!set.instances_dirty && !set.all_dirty && !set.bones_dirty);
        assert_eq!((set.counts.rebases, set.counts.kind_changes), (0, 1));

        // The smallest change of the place is a change: the next double on one axis.
        let next = [f64::from_bits(first[0].to_bits() + 1), first[1], first[2]];
        assert!(set.rebase(Some(next), &FxHashMap::default(), &mut []));
        assert_eq!(set.origin, next);
        assert_eq!((set.counts.rebases, set.counts.kind_changes), (1, 1));
        // The instances go up whole, the records do not, and the bones are made again.
        assert!(set.instances_dirty && !set.all_dirty && set.bones_dirty);
        assert!(set.dirty.is_empty() && set.moved.is_empty());

        // A slot that is not skinned: its exact place less the camera in 64 bits, rounded one
        // time, in the slot and in the copy that a held draw takes.
        let moved = [399000.5, -251000.25, 1000.0];
        assert!(set.rebase(Some(moved), &FxHashMap::default(), &mut []));
        let slot = set.slots[0].as_ref().unwrap();
        for i in 0..3 {
            assert_eq!(
                slot.world[12 + i].to_bits(),
                ((PLACE[i] - moved[i]) as f32).to_bits(),
                "axis {i}"
            );
        }
        // The record's copy stays where the slot was made: no draw of the table reads it,
        // because every retained record takes the world of its instance (bit 2 of
        // `light_range.w`, pinned by the assertion beside `RETAINED_RECORD_BITS`; these slots
        // are made bare, without it).
        assert_ne!(slot.data.world[0][12..15], slot.world[12..15]);
        assert_eq!(slot.data.world[0][12..15], [0.0; 3]);
        // A held draw reads the matrix (render-link adds the origin to it): it takes the
        // slot's, so the draw plus the origin is the exact place after the rebase too.
        let held = slot.held_record();
        assert_eq!(held.world[0], slot.world);
        for i in 0..3 {
            let back = held.world[0][12 + i] as f64 + moved[i];
            assert!((back - PLACE[i]).abs() < 0.05, "axis {i}: {back} against {}", PLACE[i]);
        }
        // A skinned slot is not touched: its bones carry the place.
        assert_eq!(set.slots[1].as_ref().unwrap().world, [0.0; 16]);
        // The view of the scene has no translation then.
        let mut view = [0.0f32; 16];
        (view[0], view[5], view[10], view[15]) = (1.0, 1.0, 1.0, 1.0);
        (view[12], view[13], view[14]) = (7.0, 8.0, 9.0);
        assert_eq!(&set.scene_view(&view, Some(moved))[12..15], &[0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_change_of_the_scenes_kind_makes_everything_again() {
        let camera = [100.0, 200.0, 300.0];
        let mut set = set_at(camera);
        // A scene with no origin: the space of the world, whole.
        assert!(set.rebase(None, &FxHashMap::default(), &mut []));
        assert!(set.all_dirty && !set.instances_dirty && !set.relative);
        assert_eq!(set.origin, [0.0; 3]);
        assert_eq!((set.counts.rebases, set.counts.kind_changes), (0, 2));
        let slot = set.slots[0].as_ref().unwrap();
        for i in 0..3 {
            assert_eq!(slot.world[12 + i], PLACE[i] as f32);
        }
        // The same kind again: nothing to do, whatever the place was before.
        set.all_dirty = false;
        assert!(!set.rebase(None, &FxHashMap::default(), &mut []));
        assert!(!set.all_dirty && !set.instances_dirty);
        // Back to a relative scene at the old camera: a change of the kind, not of the place.
        assert!(set.rebase(Some(camera), &FxHashMap::default(), &mut []));
        assert!(set.all_dirty && !set.instances_dirty);
        assert_eq!((set.counts.rebases, set.counts.kind_changes), (0, 3));
    }

    /// The segment of the instances as the whole upload of `Renderer::retained_upload` makes it.
    fn whole_copy(set: &RetainedSet) -> Vec<Instance> {
        let mut copy = vec![Instance::zeroed(); set.slots.len()];
        for (i, slot) in set.slots.iter().enumerate() {
            if let Some(slot) = slot {
                copy[i] = slot_instance(i, slot);
            }
        }
        copy
    }

    /// A thing that changed its place is a moving one in that frame and in the next, and its record has
    /// the bit for the same time. A new origin of the set and the same place again are no moves. A frame
    /// that does not ask for the moving things notes none.
    #[test]
    fn a_thing_moves_for_the_frame_of_its_move_and_the_next() {
        let mut set = set_at([400000.0, -250000.0, 1000.0]);
        put(&mut set, 5);
        let slot = set.slots_of(5).unwrap()[0] as usize;
        let bit = |set: &RetainedSet| set.slots[slot].as_ref().unwrap().data.light_range[3] & MOVING_BIT != 0;
        let place = |x: f64| Retained {
            class: 0,
            flags: 0,
            geometry: 0,
            material: 0,
            rotation: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            exact: [0.0; 3],
            stored: [400000.0 + x as f32, -250000.0, 1234.5],
            colours: [0.0; 14],
            bound: [0.0, 0.0, 0.0, 1.0],
        };
        assert!(set.update_place(5, &place(1.0)));
        assert!(!set.moves(5) && !bit(&set), "no frame asked for it");
        set.end_moving(true);
        set.dirty.clear();

        assert!(set.update_place(5, &place(2.0)));
        assert!(set.moves(5) && bit(&set), "the frame of the move");
        assert_eq!(set.dirty, [slot as u32]);
        set.end_moving(true);
        assert!(set.moves(5) && bit(&set), "the frame after the move");
        assert!(set.rebase(Some([399000.5, -251000.25, 1000.0]), &FxHashMap::default(), &mut []));
        assert!(set.update_place(5, &place(2.0)));
        set.end_moving(true);
        assert!(!set.moves(5) && !bit(&set), "it stands still at a new origin");

        // Two moves in two frames write the record one time.
        set.dirty.clear();
        for x in [3.0, 4.0] {
            assert!(set.update_place(5, &place(x)));
            set.end_moving(true);
        }
        assert_eq!(set.dirty, [slot as u32]);
        assert!(set.moves(5) && bit(&set));
        set.end_moving(false);
        assert!(!set.moves(5) && !bit(&set), "the last move is two frames ago");
    }

    /// A change of the origin's place writes the kept copy of the instances as it is. So after
    /// the change and the making of the frame's changed entries, the copy's entry of each live
    /// slot is, to the byte, the entry that the slot makes.
    #[test]
    fn a_change_of_the_place_keeps_the_copy_of_the_instances_equal_to_the_slots() {
        let first = [400010.0, -250000.0, 1200.0];
        let moved = [399000.5, -251000.25, 1000.0];
        let known = FxHashMap::default();
        fn live(set: &RetainedSet, index: usize) -> &Slot {
            set.slots[index].as_ref().unwrap()
        }
        // The slots 0 (plain) and 1 (skinned) of `set_at`, and the instances 3, 4 and 5 in the
        // slots 2, 3 and 4, each at a place of its own. All are at the origin `first`.
        let mut set = set_at([400000.0, -250000.0, 1000.0]);
        for (step, id) in [3, 4, 5].into_iter().enumerate() {
            put(&mut set, id);
            let slot = set.slots.last_mut().unwrap().as_mut().unwrap();
            slot.exact = [PLACE[0] + 10.0 * (step + 1) as f64, PLACE[1], PLACE[2]];
        }
        assert!(set.rebase(Some(first), &known, &mut []));
        // An upload: the copy has every slot's entry, and the frame's lists are empty.
        set.instances_dirty = false;
        let mut copy = whole_copy(&set);
        assert!(set.stale_entries(&copy, 5).is_empty());
        assert!(set.dirty.is_empty() && set.moved.is_empty());

        // The frame: the instance 3 goes (its slot 2 is empty), the slot 3 changes, the slot 4
        // moves in place, and a new instance takes the slot 5, past the copy's end.
        let _pinned = set.remove(3);
        set.slots[3].as_mut().unwrap().world[0] = 2.0;
        set.dirty.push(3);
        let place = Retained {
            class: 0,
            flags: 0,
            geometry: 0,
            material: 0,
            rotation: [1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0],
            exact: [PLACE[0] - 7.5, PLACE[1] + 3.25, PLACE[2]],
            stored: [0.0; 3],
            colours: [0.0; 14],
            bound: [0.0, 0.0, 0.0, 1.0],
        };
        assert!(set.update_place(5, &place));
        put(&mut set, 6);
        set.slots[5].as_mut().unwrap().exact = PLACE;
        set.dirty.push(5);
        let before = copy.clone();
        let records_before = [0, 4].map(|slot| live(&set, slot).data.world[0]);

        // The change of the place. The copy has the new place of the slot 0 already; the frame's
        // changed, moved and new slots wait for the making.
        assert!(set.rebase(Some(moved), &known, &mut copy));
        assert!(set.instances_dirty && !set.all_dirty);
        assert_eq!(set.stale_entries(&copy, 6), [3, 4, 5]);
        set.changed_entries_into(&mut copy, 6);
        assert_eq!(copy.len(), 6);
        assert_eq!(set.moved, [3, 4, 5]);
        assert!(set.stale_entries(&copy, 6).is_empty());

        // The plain slot: its exact place less the camera, rounded one time, in the slot, in the
        // record's copy and in the kept copy.
        for i in 0..3 {
            let wanted = ((PLACE[i] - moved[i]) as f32).to_bits();
            assert_eq!(live(&set, 0).world[12 + i].to_bits(), wanted, "axis {i}");
            assert_eq!(copy[0].world[12 + i].to_bits(), wanted, "axis {i}");
        }
        assert_ne!(copy[0].world, before[0].world);
        // As above: the rebase moves the slot and the copy of the instances, and leaves every
        // record's copy of the matrix where its own writer put it.
        for (at, slot) in [0, 4].into_iter().enumerate() {
            assert_eq!(live(&set, slot).data.world[0], records_before[at], "slot {slot}");
        }
        // The skinned slot's entry is not touched.
        assert_eq!(bytemuck::bytes_of(&copy[1]), bytemuck::bytes_of(&before[1]));
        // The empty slot: no entry is made for it (its old one stays), it is not live for the
        // cull, and no list of a view has it, whatever the engine showed.
        assert!(set.slots[2].is_none());
        assert_eq!(bytemuck::bytes_of(&copy[2]), bytemuck::bytes_of(&before[2]));
        assert_eq!(set.cull[2].state & CULL_LIVE, 0);
        set.set_shown([1, 2, 3, 4, 5, 6]);
        assert!(!drawn(&set, &main_view()).contains(&2));

        // The null of this test: with the three numbers of one slot left out of the copy, that
        // slot's entry is not the slot's, and no other.
        let mut left_out = copy.clone();
        left_out[0].world[12..15].copy_from_slice(&before[0].world[12..15]);
        assert_eq!(set.stale_entries(&left_out, 6), [0]);
        // A copy that is too short lacks its last slot's entry.
        assert_eq!(set.stale_entries(&copy[..5], 6), [5]);
    }

    /// The planes of a box of 10 units around the origin.
    const BOX: [[f32; 4]; 6] = [
        [1.0, 0.0, 0.0, 10.0],
        [-1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 10.0],
        [0.0, -1.0, 0.0, 10.0],
        [0.0, 0.0, 1.0, 10.0],
        [0.0, 0.0, -1.0, 10.0],
    ];

    /// The main view of the world in the box, as `draw_retained_main` makes it.
    fn main_view() -> RetainedView {
        RetainedView {
            scene_slot: 0,
            classes: !0,
            planes: BOX,
            flip_cull: false,
            force_depth_test: false,
            target: None,
            samples: 1,
            split: None,
            land: false,
        }
    }

    /// The slots that the view draws, by the list and the verdicts of `collect_order` (a bucket
    /// needs a device, so the classes are not tested here).
    fn drawn(set: &RetainedSet, view: &RetainedView) -> Vec<u32> {
        listed_passes(&set.shown, &set.instances, &set.slots, view.land)
            .map(|(_, slot)| slot)
            .filter(|&slot| slot_verdict(&set.cull[slot as usize], false, &view.planes) == Verdict::Drawn)
            .collect()
    }

    /// The make gives a land shape a variant slot only on a device of tier A with the blend on,
    /// and the variant repeats pass 0 after the passes (W811). Without a variant every slot is
    /// [`LandRole::None`], as before W811.
    #[test]
    fn a_land_shape_gets_a_variant_only_when_the_blend_reaches_it() {
        use crate::request::TextureTier;
        use crate::LandBlendMode;

        let land = scene::CLASS_LANDSCAPE;
        assert!(LandRole::blend_reaches(TextureTier::A, LandBlendMode::Gamma, land));
        assert!(LandRole::blend_reaches(TextureTier::A, LandBlendMode::Linear, land));
        assert!(
            !LandRole::blend_reaches(TextureTier::A, LandBlendMode::Off, land),
            "the blend off"
        );
        assert!(!LandRole::blend_reaches(TextureTier::C, LandBlendMode::Gamma, land), "tier C");
        assert!(
            !LandRole::blend_reaches(TextureTier::A, LandBlendMode::Gamma, 4),
            "another class"
        );

        assert_eq!(LandRole::made(2, false), [(0, LandRole::None), (1, LandRole::None)]);
        assert_eq!(
            LandRole::made(2, true),
            [(0, LandRole::Pass), (1, LandRole::Pass), (0, LandRole::Variant)]
        );

        // The variant's record takes LAND_BIT and the square of the bound; a pass keeps its record.
        let bound = [-700.0, 1300.0, 0.0, 400.0];
        let mut variant: DrawData = bytemuck::Zeroable::zeroed();
        variant.counts[3] = crate::PBR_BIT;
        LandRole::Variant.mark(&mut variant, &bound);
        assert_eq!(variant.counts[3], crate::PBR_BIT | crate::LAND_BIT);
        assert_eq!(variant.land, [-2, 2, 0, 0]);
        let zero: DrawData = bytemuck::Zeroable::zeroed();
        for role in [LandRole::None, LandRole::Pass] {
            let mut pass = zero;
            role.mark(&mut pass, &bound);
            assert_eq!(bytemuck::bytes_of(&pass), bytemuck::bytes_of(&zero), "{role:?}");
        }
    }

    /// The main view with the land grid active draws a land shape's variant in the place of its
    /// passes, and every other view draws the passes. Each view numbers its passes among the slots
    /// that it draws, so the variant is pass 0 (W811). An instance with no variant is drawn whole
    /// in both views.
    #[test]
    fn a_view_draws_either_the_land_passes_or_the_variant() {
        let mut set = RetainedSet::new();
        for land in [LandRole::Pass, LandRole::Pass, LandRole::Variant] {
            put(&mut set, 1);
            set.slots.last_mut().unwrap().as_mut().unwrap().land = land;
        }
        put(&mut set, 2);
        set.set_shown([1, 2]);

        let passes = |land_view: bool| listed_passes(&set.shown, &set.instances, &set.slots, land_view).collect::<Vec<_>>();
        assert_eq!(passes(false), [(0, 0), (1, 1), (0, 3)]);
        assert_eq!(passes(true), [(0, 2), (0, 3)]);

        let land_view = RetainedView {
            land: true,
            ..main_view()
        };
        assert_eq!(drawn(&set, &main_view()), [0, 1, 3]);
        assert_eq!(drawn(&set, &land_view), [2, 3]);
    }

    /// The engine reuses its land shapes at a cell change. A land variant that moves to another
    /// square names the new square in its record, and its slot goes to `dirty`, because `moved`
    /// writes only the instances (W811, verdict 1198 L2). A move inside the square leaves `dirty`
    /// empty, and a pass slot keeps no square.
    #[test]
    fn a_land_variant_moved_to_another_square_is_written_again() {
        let mut set = RetainedSet::new();
        for land in [LandRole::Pass, LandRole::Variant] {
            put(&mut set, 7);
            let slot = set.slots.last_mut().unwrap().as_mut().unwrap();
            slot.land = land;
            slot.bound = [100.0, 100.0, 0.0, 300.0];
            if land == LandRole::Variant {
                slot.data.land = land_square(&slot.bound);
            }
        }
        let place = |x: f32| Retained {
            class: 0,
            flags: 0,
            geometry: 0,
            material: 0,
            rotation: [0.0; 12],
            exact: [0.0; 3],
            stored: [0.0; 3],
            colours: [0.0; 14],
            bound: [x, 100.0, 0.0, 300.0],
        };

        assert!(set.update_place(7, &place(200.0)));
        assert!(set.dirty.is_empty(), "a move inside the square");
        assert_eq!(set.moved, [0, 1]);

        assert!(set.update_place(7, &place(-300.0)));
        assert_eq!(set.dirty, [1]);
        assert_eq!(set.slots[1].as_ref().unwrap().data.land, [-1, 0, 0, 0]);
        assert_eq!(set.slots[0].as_ref().unwrap().data.land, [0; 4], "a pass slot");
    }

    /// The square of a land shape is the floor of its bound's centre over 512 units, below 0 too.
    #[test]
    fn the_land_square_is_the_floor_of_the_centre() {
        assert_eq!(land_square(&[0.0, 511.9, 7.0, 400.0]), [0, 0, 0, 0]);
        assert_eq!(land_square(&[512.0, -0.5, 0.0, 400.0]), [1, -1, 0, 0]);
        assert_eq!(land_square(&[-4096.0, -4097.0, 0.0, 400.0]), [-8, -9, 0, 0]);
    }

    #[test]
    fn a_listed_slot_draws_in_the_main_view() {
        let mut set = RetainedSet::new();
        put(&mut set, 7);
        put_far(&mut set, 8);
        set.set_shown([8, 7]);
        // The engine displayed both: no plane test in the main view, and the list's order.
        assert_eq!(drawn(&set, &main_view()), [1, 0]);
    }

    #[test]
    fn an_unlisted_slot_does_not_draw_in_the_main_view() {
        let mut set = RetainedSet::new();
        put(&mut set, 7);
        put(&mut set, 8);
        set.set_shown([8]);
        assert_eq!(drawn(&set, &main_view()), [1]);
        // An id that the table does not have gives no slot.
        set.set_shown([9]);
        assert!(drawn(&set, &main_view()).is_empty());
        // A held slot and a skinned slot without its bones are listed, and do not draw.
        set.set_shown([7, 8]);
        set.slots[0].as_mut().unwrap().held = true;
        set.slots[1].as_mut().unwrap().flags = INSTANCE_SKINNED;
        for slot in 0..2 {
            set.cull[slot] = CullEntry::of(set.slots[slot].as_ref());
        }
        assert!(drawn(&set, &main_view()).is_empty());
    }

    #[test]
    fn a_new_list_replaces_the_last_and_the_frame_start_clears_it() {
        let mut set = RetainedSet::new();
        put(&mut set, 7);
        put(&mut set, 8);
        set.set_shown([7, 7, 8]);
        assert_eq!(set.shown, [7, 8], "an id that comes again is taken once");
        assert_eq!(drawn(&set, &main_view()), [0, 1]);
        set.set_shown([8]);
        assert_eq!(drawn(&set, &main_view()), [1]);
        assert!(!set.listed(7));
        set.clear_shown();
        assert!(drawn(&set, &main_view()).is_empty());
        assert_eq!((set.counts.shown_lists, set.counts.shown_ids), (2, 3));
    }

    #[test]
    fn a_held_instance_needs_the_list_and_its_planes() {
        let mut set = RetainedSet::new();
        put(&mut set, 7);
        put_far(&mut set, 8);
        let may_hold = |set: &RetainedSet, index: usize| set.slots[index].as_ref().map(|s| set.may_hold(s, &BOX)).unwrap();
        assert!(!may_hold(&set, 0), "not listed");
        set.set_shown([7, 8]);
        assert!(may_hold(&set, 0));
        assert!(!may_hold(&set, 1), "listed, but out of the planes");
    }

    #[test]
    fn a_view_of_its_own_draws_every_slot_of_its_places_with_the_list() {
        let mut set = RetainedSet::new();
        put(&mut set, 7);
        put(&mut set, 7);
        put(&mut set, 8);
        // The list does not decide for a view of its own: its places do.
        set.set_shown([8]);
        let mut entries = Vec::new();
        set.entries_of(7, EntryFilter::view(false), &mut entries);
        assert_eq!(entries.iter().map(|entry| entry.3).collect::<Vec<_>>(), [0, 1]);
    }

    /// A picture and another camera's view on the screen draw a slot that the extension holds; a
    /// main view with a root of its own does not. No view draws a skinned slot without its bones,
    /// held or not. A slot that is not held draws in each view (W594).
    #[test]
    fn a_held_slot_draws_in_a_view_of_its_own_that_is_not_a_main_view() {
        let mut set = RetainedSet::new();
        for _ in 0..4 {
            put(&mut set, 7);
        }
        set.slots[1].as_mut().unwrap().held = true;
        set.slots[2].as_mut().unwrap().flags = INSTANCE_SKINNED;
        let held_without_bones = set.slots[3].as_mut().unwrap();
        held_without_bones.held = true;
        held_without_bones.flags = INSTANCE_SKINNED;
        let slots = |kind: ViewKind| {
            let mut entries = Vec::new();
            set.entries_of(7, EntryFilter::view(kind.draws_held()), &mut entries);
            entries.iter().map(|entry| entry.3).collect::<Vec<_>>()
        };
        assert_eq!(slots(ViewKind::Main), [0]);
        assert_eq!(slots(ViewKind::Picture), [0, 1]);
        assert_eq!(slots(ViewKind::OtherScreen), [0, 1]);
    }

    #[test]
    fn the_world_of_a_view_begins_after_the_sky() {
        // The arguments: sky, sky hidden, walk marked, sky seen.
        // The sky's own draws and a draw before them (the lines of the cell borders) begin nothing.
        assert!(!view_world_begins(true, false, false, false));
        assert!(!view_world_begins(false, false, false, false));
        assert!(!view_world_begins(true, false, false, true));
        // The first draw after the sky, in a stream without the walk event.
        assert!(view_world_begins(false, false, false, true));
        // With the event, the draws begin nothing: the event does.
        assert!(!view_world_begins(false, false, true, true));
        // With the sky hidden there is no sky draw: the first draw, in a stream without the
        // event. With the event, the event begins it (W298 fix B).
        assert!(!view_world_begins(false, true, true, false));
        assert!(view_world_begins(false, true, false, false));
    }

    #[test]
    fn a_draw_of_the_world_before_the_walk_event_is_early() {
        // The arguments: the extension draws a world scene, held, sky, sky hidden, walk marked,
        // sky seen, world begun.
        // After the sky in a stream with the walk event, before the event, in the target: early.
        assert!(world_draw_is_early(true, false, false, false, true, true, false));
        // Held for the world's start (the main view): in no target yet.
        assert!(!world_draw_is_early(true, true, false, false, true, true, false));
        // The sky itself, a draw before the sky (the cell borders), and a draw after the world began.
        assert!(!world_draw_is_early(true, false, true, false, true, true, false));
        assert!(!world_draw_is_early(true, false, false, false, true, false, false));
        assert!(!world_draw_is_early(true, false, false, false, true, true, true));
        // A stream without the event: the first draw after the sky begins the world, it is not early.
        assert!(!world_draw_is_early(true, false, false, false, false, true, false));
        // The sky hidden: without the event the first draw begins the world; with it, a draw
        // before the event is early.
        assert!(!world_draw_is_early(true, false, false, true, false, false, false));
        assert!(world_draw_is_early(true, false, false, true, true, false, false));
        // No extension, or a scene that is no world scene of a view or the main view.
        assert!(!world_draw_is_early(false, false, false, false, true, true, false));
    }

    #[test]
    fn a_place_of_the_sky_does_not_begin_the_world_of_a_view() {
        use crate::engine::scene::{CLASS_SKY_DOME, CLASS_SKY_FIRST, CLASS_SKY_LAST};
        // The sky's instances have places, walked before the world.
        assert!(!place_begins_world(Some(CLASS_SKY_DOME)));
        assert!(!place_begins_world(Some(CLASS_SKY_FIRST)));
        assert!(!place_begins_world(Some(CLASS_SKY_LAST)));
        // A place of the world, and one of an instance with no record.
        assert!(place_begins_world(Some(CLASS_SKY_LAST + 1)));
        assert!(place_begins_world(Some(0)));
        assert!(!place_begins_world(None));
    }

    /// A point light record of the game (the 104 bytes after the key): the place and the
    /// radius in the first specular word.
    fn world_light(place: [f32; 3], radius: f32) -> [u8; 104] {
        let mut words = [0u32; 26];
        words[0] = 1;
        words[1] = 1.0f32.to_bits();
        words[5] = radius.to_bits();
        for axis in 0..3 {
            words[13 + axis] = place[axis].to_bits();
        }
        words[19] = 10000.0f32.to_bits();
        let mut bytes = [0u8; 104];
        for (i, w) in words.iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        bytes
    }

    const NEAR_S: [f32; 3] = [150300.0, -90000.0, 2000.0];
    const LIGHT: u32 = 7;

    /// A relative set with slot S (instance 1) at (150000, -90000, 2000) and slot T
    /// (instance 2) 10000 units east, both of radius 50, the world light 7 of radius 400 near
    /// S, and the world runs made with every kind lit for each vertex.
    fn world_set() -> (RetainedSet, FxHashMap<u32, [u8; 104]>) {
        world_set_of(0xFF, 0)
    }

    /// [`world_set`] with the runs made for these kinds lit for each vertex and for each pixel.
    fn world_set_of(vertex_kinds: u8, pixel_kinds: u8) -> (RetainedSet, FxHashMap<u32, [u8; 104]>) {
        let mut set = RetainedSet::new();
        put(&mut set, 1);
        put(&mut set, 2);
        set.slots[0].as_mut().unwrap().bound = [150000.0, -90000.0, 2000.0, 50.0];
        set.slots[1].as_mut().unwrap().bound = [160000.0, -90000.0, 2000.0, 50.0];
        let known = FxHashMap::from_iter([(LIGHT, world_light(NEAR_S, 400.0))]);
        set.rebase(Some([150000.0, -90000.0, 2000.0]), &known, &mut []);
        set.set_world_lights(&[LIGHT], &known);
        set.refresh_world_runs(vertex_kinds, pixel_kinds);
        assert_eq!(set.counts.vertex_world_rebuilds, 2);
        assert_eq!(world_run_lights(&set, 0), [set.light_slot_of[&LIGHT]]);
        assert!(world_run_lights(&set, 1).is_empty());
        (set, known)
    }

    /// The light slots of a slot's world run, and the run its record names then.
    fn world_run_lights(set: &RetainedSet, slot: usize) -> Vec<u32> {
        let s = set.slots[slot].as_ref().unwrap();
        let [first, count] = s.world_run.unwrap();
        assert_eq!(s.data.light_range[0..2], [first, count]);
        set.light_indexes[first as usize..(first + count) as usize].to_vec()
    }

    /// The runs that a refresh with the set's own kinds makes.
    fn rebuilds_after(set: &mut RetainedSet) -> u64 {
        let before = set.counts.vertex_world_rebuilds;
        set.refresh_world_runs(set.vertex_kinds, set.pixel_kinds);
        set.counts.vertex_world_rebuilds - before
    }

    #[test]
    fn a_light_that_moves_near_one_slot_rebuilds_that_slot_only() {
        let (mut set, mut known) = world_set();
        let t_run = set.slots[1].as_ref().unwrap().world_run;
        // The null: no change rebuilds nothing.
        assert_eq!(rebuilds_after(&mut set), 0);
        // The same bytes again: no change.
        set.light_changed(LIGHT, &known[&LIGHT]);
        assert_eq!(rebuilds_after(&mut set), 0);
        // Moved by 200 toward S: S only.
        known.insert(LIGHT, world_light([150100.0, -90000.0, 2000.0], 400.0));
        set.light_changed(LIGHT, &known[&LIGHT]);
        assert_eq!(rebuilds_after(&mut set), 1);
        assert_eq!(set.slots[1].as_ref().unwrap().world_run, t_run);
        // Only the radius changes: S again.
        known.insert(LIGHT, world_light([150100.0, -90000.0, 2000.0], 300.0));
        set.light_changed(LIGHT, &known[&LIGHT]);
        assert_eq!(rebuilds_after(&mut set), 1);
    }

    #[test]
    fn a_new_bound_rebuilds_its_slot_only() {
        let (mut set, _) = world_set();
        set.set_bones(1, 1, [150010.0, -90000.0, 2000.0, 60.0], &[0u8; BONE_BYTES]);
        assert_eq!(rebuilds_after(&mut set), 1);
        // The same bound again rebuilds nothing.
        set.set_bones(1, 1, [150010.0, -90000.0, 2000.0, 60.0], &[0u8; BONE_BYTES]);
        assert_eq!(rebuilds_after(&mut set), 0);
    }

    /// Addendum 11: a rebase writes `light_values` again, and rebuilds no run.
    #[test]
    fn a_rebase_alone_rebuilds_no_run() {
        let (mut set, known) = world_set();
        let slot = set.light_slot_of[&LIGHT] as usize;
        let before = set.light_values[slot].position;
        assert!(set.rebase(Some([150001.0, -90000.0, 2000.0]), &known, &mut []));
        assert_eq!(rebuilds_after(&mut set), 0);
        // The null: the light's values changed, so a rule on `light_values` would rebuild.
        assert_ne!(set.light_values[slot].position, before);
    }

    /// W554 addendum 13: a light of the set reaches a draw in the world's own space by the set's
    /// origin (`clusters.origin`), and a draw relative to the camera by the offset; the two
    /// differ by the camera.
    #[test]
    fn the_sets_origin_is_the_offset_plus_the_camera() {
        let (mut set, known) = world_set();
        let camera = [150001.0, -90000.0, 2000.0];
        assert!(set.rebase(Some(camera), &known, &mut []));
        let slot = set.light_slot_of[&LIGHT] as usize;
        let in_set = set.light_values[slot].position;
        let origin = set.set_to_scene(None);
        let offset = set.set_to_scene(Some([camera[0] - 30.0, camera[1], camera[2]]));
        for axis in 0..3 {
            assert_eq!(origin[axis], offset[axis] + [camera[0] - 30.0, camera[1], camera[2]][axis]);
        }
        // The light's place in the world: its place in the set plus the origin.
        assert_eq!(in_set[0] as f64 + origin[0], NEAR_S[0] as f64);
        // The null: the offset alone does not give the world's place.
        assert_ne!(in_set[0] as f64 + offset[0], NEAR_S[0] as f64);
    }

    /// Verdict 583 C1: a key that leaves the set goes from the runs near its kept place.
    #[test]
    fn a_light_that_leaves_the_set_leaves_the_runs() {
        let (mut set, known) = world_set();
        set.set_world_lights(&[], &known);
        assert_eq!(rebuilds_after(&mut set), 1);
        assert!(world_run_lights(&set, 0).is_empty());
        // The null: a rule that compares only the given keys leaves the light in S's run.
        let (mut set, _) = world_set();
        set.world_keys.clear();
        assert_eq!(rebuilds_after(&mut set), 0);
        assert_eq!(world_run_lights(&set, 0), [set.light_slot_of[&LIGHT]]);
    }

    /// W554 addendum 17, the Architect's condition 2: the engine's own lights of an instance stay
    /// in front of the world's in its slots' runs, also a light beyond the slot's bound. The
    /// instance's lights record (`set_lights`) makes the runs stale; a move of such a light
    /// does not, as it stays by its key.
    #[test]
    fn the_own_lights_of_an_instance_lead_its_world_runs() {
        let (mut set, mut known) = world_set();
        // Lights 8 and 9 are 1000 east of S with a radius of 400: beyond its bound of 50.
        known.insert(8, world_light([151000.0, -90000.0, 2000.0], 400.0));
        known.insert(9, world_light([151000.0, -89000.0, 2000.0], 400.0));
        // They are world lights too, as in the game; they reach no slot.
        set.set_world_lights(&[LIGHT, 8, 9], &known);
        assert_eq!(rebuilds_after(&mut set), 0);
        set.set_lights(1, &[8], None, &known);
        assert_eq!(rebuilds_after(&mut set), 1);
        let (seven, eight) = (set.light_slot_of[&LIGHT], set.light_slot_of[&8]);
        assert_eq!(world_run_lights(&set, 0), [eight, seven]);
        // A new lights record of the instance: 9 in place of 8.
        set.set_lights(1, &[9], None, &known);
        assert_eq!(rebuilds_after(&mut set), 1);
        assert_eq!(world_run_lights(&set, 0), [set.light_slot_of[&9], seven]);
        // An own light that is also in reach is in the run once.
        set.set_lights(1, &[LIGHT], None, &known);
        assert_eq!(rebuilds_after(&mut set), 1);
        assert_eq!(world_run_lights(&set, 0), [seven]);
        // The null: a move of the own light 9 beyond the bound is noted but makes nothing stale
        // (the test of a move is by place), so the lights record is the path that carries it.
        set.set_lights(1, &[9], None, &known);
        rebuilds_after(&mut set);
        let changed = set.counts.vertex_world_changed_lights;
        known.insert(9, world_light([151100.0, -89000.0, 2000.0], 400.0));
        set.light_changed(9, &known[&9]);
        assert_eq!(rebuilds_after(&mut set), 0);
        assert_eq!(set.counts.vertex_world_changed_lights, changed + 1);
        assert_eq!(world_run_lights(&set, 0), [set.light_slot_of[&9], seven]);
    }

    #[test]
    fn a_slot_points_at_its_engine_run_without_the_vertex_kinds() {
        let (mut set, _) = world_set();
        set.slots[0].as_mut().unwrap().engine_run = [0, 0];
        set.refresh_world_runs(0, 0);
        assert_eq!(set.slots[0].as_ref().unwrap().data.light_range[0..2], [0, 0]);
        // Back on: the runs are made again.
        let before = set.counts.vertex_world_rebuilds;
        set.refresh_world_runs(0xFF, 0);
        assert_eq!(set.counts.vertex_world_rebuilds - before, 2);
    }

    /// W587, the Architect's condition 2: the slots of the kinds lit for each pixel take their
    /// world runs by the same refresh as the kinds lit for each vertex: a moved light, a new
    /// bound, a new engine run and a new slot each make the run again, the engine's lights lead
    /// it, and a light that is both its own and in reach is in it once. Without the pixel kinds
    /// (the world has no light with no end) a slot points at its engine's run.
    #[test]
    fn the_slots_lit_for_each_pixel_take_the_same_world_runs() {
        let (mut set, mut known) = world_set_of(0, 0xFF);
        assert_eq!(set.counts.pixel_world_runs, 2);
        assert_eq!(set.counts.pixel_world_most, 1);
        // A moved light: S only.
        known.insert(LIGHT, world_light([150100.0, -90000.0, 2000.0], 400.0));
        set.light_changed(LIGHT, &known[&LIGHT]);
        assert_eq!(rebuilds_after(&mut set), 1);
        // A new bound: its slot only.
        set.set_bones(1, 1, [150010.0, -90000.0, 2000.0, 60.0], &[0u8; BONE_BYTES]);
        assert_eq!(rebuilds_after(&mut set), 1);
        // A new engine run, in front of the world's lights; an own light in reach once.
        known.insert(8, world_light([151000.0, -90000.0, 2000.0], 400.0));
        set.set_world_lights(&[LIGHT, 8], &known);
        rebuilds_after(&mut set);
        set.set_lights(1, &[8], None, &known);
        assert_eq!(rebuilds_after(&mut set), 1);
        let (seven, eight) = (set.light_slot_of[&LIGHT], set.light_slot_of[&8]);
        assert_eq!(world_run_lights(&set, 0), [eight, seven]);
        set.set_lights(1, &[LIGHT], None, &known);
        assert_eq!(rebuilds_after(&mut set), 1);
        assert_eq!(world_run_lights(&set, 0), [seven]);
        // A new slot, as `retained_insert` makes it: the slot, then its stale run.
        put(&mut set, 3);
        set.world_stale_slot(2);
        assert_eq!(rebuilds_after(&mut set), 1);
        // The null: without the pixel kinds no run is made, and S points at its engine's run.
        let engine = set.slots[0].as_ref().unwrap().engine_run;
        set.refresh_world_runs(0, 0);
        assert!(set.slots[0].as_ref().unwrap().world_run.is_none());
        assert_eq!(set.slots[0].as_ref().unwrap().data.light_range[0..2], engine[..]);
        assert_eq!(rebuilds_after(&mut set), 0);
    }

    /// The keys of the lights of a slot's world run.
    fn world_run_keys(set: &RetainedSet, slot: usize) -> Vec<u32> {
        let key_of: HashMap<u32, u32> = set.light_slot_of.iter().map(|(&key, &at)| (at, key)).collect();
        world_run_lights(set, slot).iter().map(|at| key_of[at]).collect()
    }

    /// W711, verdict 1043 C3: each path that drops a run or makes it again gives its range back.
    /// After 50 rounds of new lights records and a moved light, and a change of the kinds, the
    /// runs equal those of a set made at once with the last state, and the list stays at the
    /// size of the live runs. After the removal of every instance no range is in use.
    #[test]
    fn the_light_runs_give_their_ranges_back() {
        let lights = |known: &mut FxHashMap<u32, [u8; 104]>, nine: f32| {
            known.insert(8, world_light([151000.0, -90000.0, 2000.0], 400.0));
            known.insert(9, world_light([nine, -90000.0, 2000.0], 400.0));
        };
        let (mut set, mut known) = world_set();
        lights(&mut known, 150200.0);
        set.set_world_lights(&[LIGHT, 8, 9], &known);
        let mut last: &[u32] = &[];
        for round in 0..50u32 {
            last = match round % 3 {
                0 => &[8],
                1 => &[9, LIGHT],
                _ => &[],
            };
            set.set_lights(1, last, None, &known);
            set.set_lights(2, &[9], None, &known);
            lights(&mut known, 150200.0 + (round % 5) as f32 * 50.0);
            set.light_changed(9, &known[&9]);
            rebuilds_after(&mut set);
        }
        set.refresh_world_runs(0, 0xFF);
        set.refresh_world_runs(0xFF, 0);
        let (mut fresh, mut fresh_known) = world_set();
        lights(&mut fresh_known, 150200.0 + 4.0 * 50.0);
        fresh.set_world_lights(&[LIGHT, 8, 9], &fresh_known);
        fresh.set_lights(1, last, None, &fresh_known);
        fresh.set_lights(2, &[9], None, &fresh_known);
        rebuilds_after(&mut fresh);
        for slot in 0..2 {
            assert_eq!(world_run_keys(&set, slot), world_run_keys(&fresh, slot), "slot {slot}");
        }
        assert_eq!(world_run_keys(&set, 0), [9, LIGHT]);
        // The null of the size: the 50 rounds made more than 16 runs, each of one index or more,
        // so a list that only appends is larger than 16.
        assert!(set.counts.vertex_world_rebuilds > 16);
        assert!(set.light_runs.size() <= 16, "size {}", set.light_runs.size());
        assert!(set.light_runs.live() > 0);
        let _ = set.remove(1);
        let _ = set.remove(2);
        assert!(set.light_runs.is_empty());
        assert_eq!(set.light_runs.live(), 0);
        assert!(
            set.instances.is_empty(),
            "both instances are gone, so the runs went with them"
        );
    }

    /// The three parts of an instance share one entry, so each keeps the life it had apart.
    /// The lights record of an instance the table does not hold leaves its ambient and nothing
    /// else: no entry, so the count of the instances and the free runs stay as they were. The
    /// removal of an instance drops its keys and its run, and leaves its ambient for the record
    /// that comes again.
    #[test]
    fn the_entry_of_an_instance_holds_only_what_dies_with_it() {
        let (mut set, known) = world_set();
        let instances = set.instances.len();
        // A lights record before the instance: the ambient only.
        set.set_lights(7, &[LIGHT], Some(0x204060), &known);
        assert_eq!(set.instances.len(), instances, "no entry for an instance the table has not");
        assert!(!set.instances.contains_key(&7));
        assert_eq!(set.ambient_of.get(&7).copied(), Some(0x204060));
        // The lights record of an instance it does hold: the keys and the run are its own.
        set.set_lights(1, &[LIGHT], Some(0x010203), &known);
        let held = &set.instances[&1];
        assert_eq!(held.keys, [LIGHT]);
        assert!(held.engine_run.is_some());
        assert!(!set.light_runs.is_empty());
        // The removal gives the run back and drops the keys; the ambient stays for the record
        // that comes again (`retained_insert` reads it).
        let _ = set.remove(1);
        assert!(!set.instances.contains_key(&1));
        assert_eq!(set.ambient_of.get(&1).copied(), Some(0x010203));
        let _ = set.remove(2);
        assert!(set.light_runs.is_empty());
    }

    /// [`Slot::takes_world_run`] reads the slot's own kind, not the record's copy behind the
    /// box. The two are written from one value when the record is made; the assertion in it
    /// catches a writer that ever changes one alone, and this names what it watches.
    #[test]
    fn the_world_run_of_a_slot_goes_by_the_kind_beside_it() {
        let mut made = slot(1);
        made.kind = 3;
        made.data.light_range[2] = 3;
        assert!(made.takes_world_run(1 << 3), "its kind is lit for each vertex");
        assert!(!made.takes_world_run(1 << 2), "another kind is");
        made.no_lights = true;
        assert!(!made.takes_world_run(1 << 3), "a slot that takes no light takes no run");
    }

    /// The assertion of the kind: a record whose kind drifted from its slot's is caught where
    /// the scans read it, in a build with the debug assertions on.
    #[test]
    #[should_panic(expected = "the slot's kind and its record's")]
    #[cfg(debug_assertions)]
    fn a_record_whose_kind_drifted_from_its_slots_is_caught() {
        let mut made = slot(1);
        made.kind = 3;
        made.data.light_range[2] = 2;
        let _ = made.takes_world_run(1 << 3);
    }

    /// The keys that `retained_insert` carries over are those of an instance whose lights
    /// record came: an entry has an empty list of keys until then, and an empty list is not the
    /// same as no list. The run of the entry tells the two apart, so the carry-over reads it.
    #[test]
    fn an_instance_without_a_lights_record_carries_no_keys_over() {
        let carried = |set: &RetainedSet, id: u32| {
            set.instances
                .get(&id)
                .filter(|held| held.engine_run.is_some())
                .map(|held| held.keys.clone())
        };
        let (mut set, known) = world_set();
        // Instance 1 is in the table and no lights record came for it.
        assert!(set.instances.contains_key(&1));
        assert_eq!(carried(&set, 1), None, "an entry with no run carries no keys");
        // Its lights record comes: now it has keys to carry over, even an empty list of them.
        set.set_lights(1, &[LIGHT], None, &known);
        assert_eq!(carried(&set, 1), Some(vec![LIGHT]));
        set.set_lights(1, &[], None, &known);
        assert_eq!(carried(&set, 1), Some(Vec::new()), "a record of no lights is still a record");
        // An instance the table does not hold has no entry at all.
        assert_eq!(carried(&set, 404), None);
    }

    /// The count of the live slots is the one a walk of the list gives, through the inserts and
    /// the removals of a change of cell: a free place and the overflow record of a slot are the
    /// only places of `slots` without a draw.
    #[test]
    fn the_live_slots_are_counted_without_a_walk() {
        let mut set = RetainedSet::new();
        let walked = |set: &RetainedSet| set.slots.iter().flatten().count() as u32;
        for id in 1..=6 {
            put(&mut set, id);
            assert_eq!(set.live_slots(), walked(&set), "after the insert of {id}");
        }
        // An overflow slot: it stays None in the list and is not free while it is in use.
        let mut data: DrawData = bytemuck::Zeroable::zeroed();
        data.counts[1] = STAGES as u32;
        let (index, overflow) = set.take_slots(&data);
        assert!(overflow.is_some());
        let mut taken = slot(7);
        *taken.data = data;
        taken.overflow = overflow;
        set.slots[index as usize] = Some(taken);
        set.instances.entry(7).or_default().slots.push(index);
        assert_eq!(set.live_slots(), walked(&set), "with an overflow slot in use");
        for id in [2, 5, 7, 1] {
            let _ = set.remove(id);
            assert_eq!(set.live_slots(), walked(&set), "after the removal of {id}");
        }
        for id in 8..=10 {
            put(&mut set, id);
            assert_eq!(set.live_slots(), walked(&set), "after the insert of {id}");
        }
    }

    /// W323 2b, the line source `bounds`: the main view keeps its drawn slots only while the
    /// source is on; a sphere is the slot's cull sphere, one for each instance, the nearest to
    /// the eye first, in the colour of its kind of draw.
    #[test]
    fn the_bound_lines_are_the_cull_spheres_of_the_drawn_slots() {
        use crate::debug_lines::{LineList, SPHERE_SEGMENTS};
        let (mut set, _) = world_set();
        // Off: the cull keeps nothing.
        set.keep_main_drawn(false);
        set.main_drawn.push(0);
        set.keep_main_drawn(false);
        assert!(set.main_drawn.is_empty());
        set.keep_main_drawn(true);
        set.main_drawn.extend([0, 1]);
        set.slots[1].as_mut().unwrap().sorted = true;
        // The eye near T (slot 1): its sphere comes first.
        let mut list = LineList::default();
        assert_eq!(set.bound_lines([159_000.0, -90_000.0, 2_000.0], &mut list), [2, 2]);
        assert_eq!(list.len(), 2 * SPHERE_SEGMENTS);
        let first = &list.segments()[0];
        assert_eq!(first.color, BOUND_BLEND);
        // The first point of a sphere is the centre plus the radius on the first axis.
        assert_eq!(first.a, [160_050.0, -90_000.0, 2_000.0]);
        assert_eq!(list.segments()[SPHERE_SEGMENTS].color, BOUND_PLAIN);
        assert_eq!(list.segments()[SPHERE_SEGMENTS].a, [150_050.0, -90_000.0, 2_000.0]);
        // Two slots of one instance give one sphere.
        set.main_drawn.push(1);
        let mut list = LineList::default();
        assert_eq!(set.bound_lines([0.0; 3], &mut list), [2, 2]);
    }

    /// W323, the line source `lights`: the sphere of a world light is at its absolute place
    /// and has the reach that the draws use. The end comes from the shaded lights, not from the
    /// record (the record has no fade): with no shaded lights, or a shaded light with no fade,
    /// the light has no end and its sphere has the attach radius; with a fade it has an end and
    /// its sphere has the cluster reach.
    #[test]
    fn the_light_lines_take_the_end_from_the_shaded_lights() {
        use crate::debug_lines::LineList;
        let (set, known) = world_set();
        let slot = set.light_slot_of[&LIGHT] as usize;
        let placed = crate::lights::PlacedLight::of_record(LIGHT, slot as u32, &known[&LIGHT]).unwrap();
        let mut shaded = vec![light_data(&known[&LIGHT], None); slot + 1];
        let radius_of = |list: &LineList| {
            let a = list.segments()[0].a;
            let d: f64 = (0..3).map(|i| (a[i] - f64::from(NEAR_S[i])).powi(2)).sum();
            d.sqrt()
        };
        for lights in [None, Some(&shaded[..])] {
            let mut list = LineList::default();
            assert_eq!(set.world_light_lines(&known, lights, &mut list), [0, 1]);
            assert_eq!(list.len(), crate::debug_lines::SPHERE_SEGMENTS);
            assert!(list.segments().iter().all(|s| s.color == LIGHT_WITH_NO_END));
            assert!((radius_of(&list) - f64::from(placed.reach)).abs() < 0.01);
        }
        shaded[slot].cone[3] = 1.0 / 512.0;
        let reach = crate::lights::world_bin_reach(&shaded[slot]).unwrap();
        assert_ne!(reach, placed.reach);
        let mut list = LineList::default();
        assert_eq!(set.world_light_lines(&known, Some(&shaded), &mut list), [1, 0]);
        assert!(list.segments().iter().all(|s| s.color == LIGHT_WITH_END));
        assert!((radius_of(&list) - f64::from(reach)).abs() < 0.01);
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

    #[test]
    fn the_identity_view_is_the_unit_box_in_front_of_the_near_plane() {
        // The planes of the identity: x and y from -1 to 1, z from 0 to 1.
        let planes = view_planes(&IDENTITY, &IDENTITY);
        assert!(in_view(&[0.0, 0.0, 0.5, 0.1], &planes));
        assert!(!in_view(&[3.0, 0.0, 0.5, 0.1], &planes));
        assert!(!in_view(&[0.0, 0.0, -0.5, 0.1], &planes));
        assert!(!in_view(&[0.0, 0.0, 1.5, 0.1], &planes));
    }

    #[test]
    fn a_bound_that_crosses_a_plane_is_in_view() {
        let planes = view_planes(&IDENTITY, &IDENTITY);
        assert!(in_view(&[1.05, 0.0, 0.5, 0.1], &planes));
        assert!(in_view(&[0.0, 0.0, -0.05, 0.1], &planes));
        assert!(!in_view(&[1.2, 0.0, 0.5, 0.1], &planes));
    }

    #[test]
    fn the_planes_have_unit_normals() {
        let projection = [
            1.5, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.001, 1.0, 0.0, 0.0, -1.001, 0.0,
        ];
        for plane in view_planes(&IDENTITY, &projection) {
            let length = (plane[0] * plane[0] + plane[1] * plane[1] + plane[2] * plane[2]).sqrt();
            assert!((length - 1.0).abs() < 1e-5, "{plane:?}");
        }
    }

    /// The planes as the helper made them before `view_planes`: the product and the planes in
    /// 32 bits. For the test that must tell the two apart.
    fn planes_of_32_bit_product(view: &[f32; 16], projection: &[f32; 16]) -> [[f32; 4]; 6] {
        let m: [f32; 16] = core::array::from_fn(|i| (0..4).map(|k| view[i / 4 * 4 + k] * projection[k * 4 + i % 4]).sum());
        let col = |c: usize| [m[c], m[4 + c], m[8 + c], m[12 + c]];
        let (c0, c1, c2, c3) = (col(0), col(1), col(2), col(3));
        let add = |a: [f32; 4], b: [f32; 4], sign: f32| {
            [a[0] + sign * b[0], a[1] + sign * b[1], a[2] + sign * b[2], a[3] + sign * b[3]]
        };
        let raw = [
            add(c3, c0, 1.0),
            add(c3, c0, -1.0),
            add(c3, c1, 1.0),
            add(c3, c1, -1.0),
            c2,
            add(c3, c2, -1.0),
        ];
        raw.map(|p| {
            let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-20);
            [p[0] / length, p[1] / length, p[2] / length, p[3] / length]
        })
    }

    /// The distance of the eye to the far plane of a camera at `eye` turned `yaw` round the up
    /// axis (z up in the world), with the engine's near 1 and far 7168 in a 32-bit projection,
    /// by the planes that `planes_of` makes.
    fn far_distance(eye: [f64; 3], yaw: f64, planes_of: fn(&[f32; 16], &[f32; 16]) -> [[f32; 4]; 6]) -> f64 {
        let (near, far) = (1.0f64, 7168.0f64);
        let q = far / (far - near);
        let projection = [
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            q as f32,
            1.0,
            0.0,
            0.0,
            (-q * near) as f32,
            0.0,
        ];
        // Right, up and forward as the columns of the rotation.
        let (forward, up) = ([yaw.sin(), yaw.cos(), 0.0], [0.0, 0.0, 1.0]);
        let right = [
            up[1] * forward[2] - up[2] * forward[1],
            up[2] * forward[0] - up[0] * forward[2],
            up[0] * forward[1] - up[1] * forward[0],
        ];
        let mut view = [0.0f32; 16];
        for row in 0..3 {
            view[row * 4] = right[row] as f32;
            view[row * 4 + 1] = up[row] as f32;
            view[row * 4 + 2] = forward[row] as f32;
        }
        for column in 0..3 {
            view[12 + column] = -(0..3).map(|k| eye[k] * view[k * 4 + column] as f64).sum::<f64>() as f32;
        }
        view[15] = 1.0;
        let plane = planes_of(&view, &projection)[5];
        (0..3).map(|k| plane[k] as f64 * eye[k]).sum::<f64>() + plane[3] as f64
    }

    /// The greatest difference over 24 turns between the far plane at Narsis and at the origin
    /// of the world, by the planes that `planes_of` makes.
    fn far_drift_at_narsis(planes_of: fn(&[f32; 16], &[f32; 16]) -> [[f32; 4]; 6]) -> f64 {
        (0..24)
            .map(|step| {
                let yaw = step as f64 * 15f64.to_radians();
                let at_origin = far_distance([0.0, 0.0, 600.0], yaw, planes_of);
                assert!(
                    (at_origin - 7168.0).abs() < 5.0,
                    "turn {step}: the far plane is {at_origin} from the eye at the origin"
                );
                (far_distance([57717.0, -416069.0, 1322.0], yaw, planes_of) - at_origin).abs()
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn the_far_plane_stays_at_its_distance_far_from_the_origin() {
        // At Narsis the far plane is where it is at the origin of the world, at every turn.
        // Both are a few units from 7168: the 32-bit projection's near / far term has that
        // rounding. The 32-bit product moved it by tens of units there (7038 to 7299).
        let drift = far_drift_at_narsis(view_planes);
        assert!(
            drift < 0.5,
            "view_planes: the far plane at Narsis is {drift} from the one at the origin"
        );
        let old = far_drift_at_narsis(planes_of_32_bit_product);
        assert!(
            old > 10.0,
            "the 32-bit product was expected to lose the far plane at Narsis: {old}"
        );
    }

    #[test]
    fn the_kind_of_a_slot_names_its_blend_form_and_its_depth_write() {
        assert_eq!(slot_kind([0, 0, 0], false), 0);
        assert_eq!(slot_kind([0, 5, 6], true), 1);
        assert_eq!(slot_kind([1, 5, 6], false), 2);
        assert_eq!(slot_kind([1, 5, 6], true), 3);
        assert_eq!(slot_kind([1, 2, 6], false), 4);
        assert_eq!(slot_kind([1, 2, 2], true), 7);
        assert_eq!(slot_kind([1, 5, 2], false), 6);
    }

    fn light_words() -> Vec<u8> {
        // A `D3DLIGHT8`: the type, the diffuse, the specular, the ambient, the position, the
        // direction, the range, the falloff, the attenuation, theta, phi.
        let mut words = [0u32; 26];
        words[0] = 1;
        for (i, value) in [0.5f32, 0.25, 0.125, 1.0].iter().enumerate() {
            words[1 + i] = value.to_bits();
        }
        words[5] = 256.0f32.to_bits();
        for (i, value) in [0.1f32, 0.2, 0.3, 1.0].iter().enumerate() {
            words[9 + i] = value.to_bits();
        }
        for (i, value) in [10.0f32, 20.0, 30.0].iter().enumerate() {
            words[13 + i] = value.to_bits();
        }
        for (i, value) in [0.0f32, 0.0, -1.0].iter().enumerate() {
            words[16 + i] = value.to_bits();
        }
        words[19] = 512.0f32.to_bits();
        words[20] = 2.0f32.to_bits();
        for (i, value) in [1.0f32, 0.01, 0.0].iter().enumerate() {
            words[21 + i] = value.to_bits();
        }
        words[24] = 1.0f32.to_bits();
        words[25] = 2.0f32.to_bits();
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn a_light_record_becomes_the_light_of_the_shader() {
        let light = light_data(&light_words(), None);
        assert_eq!(light.diffuse, [0.5, 0.25, 0.125, 1.0]);
        assert_eq!(light.ambient, [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(light.position, [10.0, 20.0, 30.0, 1.0]);
        assert_eq!(light.direction, [0.0, 0.0, -1.0, 512.0]);
        assert_eq!(light.attenuation, [1.0, 0.01, 0.0, 2.0]);
        assert!((light.cone[0] - 0.5f32.cos()).abs() < 1e-6 && (light.cone[1] - 1.0f32.cos()).abs() < 1e-6);
        assert_eq!(light.cone[2], 256.0);
    }

    #[test]
    fn the_position_of_a_light_is_relative_to_the_origin() {
        let light = light_data(&light_words(), Some([1.0, 2.0, 3.0]));
        assert_eq!(light.position, [9.0, 18.0, 27.0, 1.0]);
    }

    fn retained(flags: u32) -> Retained {
        Retained {
            class: 0,
            flags,
            geometry: 0,
            material: 0,
            rotation: [1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0],
            exact: [100.5, 200.25, 300.125],
            stored: [100.0, 200.0, 300.0],
            colours: [0.0; 14],
            bound: [0.0; 4],
        }
    }

    #[test]
    fn a_relative_instance_takes_its_exact_translation_less_the_origin() {
        let world = retained(1).world_at(&[100.0, 200.0, 300.0]);
        assert_eq!(&world[..12], &[1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0]);
        assert_eq!(&world[12..], &[0.5, 0.25, 0.125, 1.0]);
    }

    #[test]
    fn an_instance_that_is_not_relative_takes_the_stored_translation() {
        assert_eq!(retained(0).exact_translation(), [100.0, 200.0, 300.0]);
        assert_eq!(&retained(0).world_at(&[0.0, 0.0, 0.0])[12..15], &[100.0, 200.0, 300.0]);
    }

    /// A view of Direct3D with the identity rotation: the camera at `eye` looks along +z.
    fn view_at(eye: [f32; 3]) -> [f32; 16] {
        let mut view = IDENTITY;
        for i in 0..3 {
            view[12 + i] = -eye[i];
        }
        view
    }

    /// A perspective projection of Direct3D, near 1, far 7168, a right angle both ways.
    fn projection_of_a_square_view() -> [f32; 16] {
        let (near, far) = (1.0f32, 7168.0f32);
        let mut projection = [0.0f32; 16];
        projection[0] = 1.0;
        projection[5] = 1.0;
        projection[10] = far / (far - near);
        projection[11] = 1.0;
        projection[14] = -near * far / (far - near);
        projection
    }

    /// A relative set at the origin of a room at height 15 126 (MirrorTest), the camera of a
    /// view with no origin 500 units from a static in front of it.
    fn set_with_a_static_in_front_of(eye: [f32; 3]) -> (RetainedSet, [f32; 4]) {
        let mut set = RetainedSet::new();
        set.relative = true;
        set.origin = [5097.25, 4257.5, 15126.5];
        let world = [eye[0], eye[1], eye[2] + 500.0];
        let stored = [
            (world[0] as f64 - set.origin[0]) as f32,
            (world[1] as f64 - set.origin[1]) as f32,
            (world[2] as f64 - set.origin[2]) as f32,
            10.0,
        ];
        (set, stored)
    }

    /// W746: the plane of a split scene slot is in the space of the table's instances. A ring of
    /// the capture p1d.nircap under the water (z -74, the camera at z -75.14, the water at z -1):
    /// the far side of the under-water plane leaves it out, the camera's side keeps it, and a
    /// point above the water is the other way round. The null: the plane with no origin puts
    /// the ring on the far side, as a plane of the world read in the set's space would.
    #[test]
    fn the_plane_of_a_split_slot_is_in_the_space_of_the_set() {
        let mut set = RetainedSet::new();
        set.relative = true;
        set.origin = [18560.048180784248, -41598.781531293804, -75.13986387985507];
        let class_plane = [0.0, 0.0, -1.0, -1.0];
        let far = plane_of_draw(class_plane.map(|v: f64| -v), set.light_origin());
        let near = plane_of_draw(class_plane, set.light_origin());
        let stored = |world: [f64; 3]| -> [f32; 3] { core::array::from_fn(|i| (world[i] - set.origin[i]) as f32) };
        let side = |plane: [f32; 4], p: [f32; 3]| p[0] * plane[0] + p[1] * plane[1] + p[2] * plane[2] + plane[3];
        let ring = stored([18500.0, -38800.0, -74.05]);
        let above = stored([18500.0, -38800.0, 10.0]);
        assert!(side(far, ring) < 0.0 && side(near, ring) >= 0.0);
        assert!(side(far, above) >= 0.0 && side(near, above) < 0.0);

        let without_origin = plane_of_draw(class_plane.map(|v: f64| -v), None);
        assert!(side(without_origin, ring) >= 0.0, "the null must show the fault");

        set.relative = false;
        assert_eq!(set.light_origin(), None);
    }

    #[test]
    fn a_view_with_no_origin_sees_a_static_of_a_relative_set() {
        let eye = [3878.0, 3797.0, 15266.0];
        let (set, stored) = set_with_a_static_in_front_of(eye);
        let view = view_at(eye);
        let projection = projection_of_a_square_view();

        // The null test: the view of the game as it is, which was drawn before, has the static
        // far outside the frustum.
        assert!(
            !in_view(&stored, &view_planes(&view, &projection)),
            "the unchanged view must show the fault"
        );

        let scene = set.scene_view(&view, None);
        assert!(in_view(&stored, &view_planes(&scene, &projection)));
        // View space of the static: 500 in front of the camera.
        let z = stored[0] as f64 * scene[2] as f64
            + stored[1] as f64 * scene[6] as f64
            + stored[2] as f64 * scene[10] as f64
            + scene[14] as f64;
        assert!((z - 500.0).abs() < 0.01, "view-space z {z}");
    }

    #[test]
    fn a_view_with_no_origin_takes_the_rotation_of_a_view_that_is_turned() {
        // Turned a quarter about the up axis: x' = z, z' = -x of the world.
        let mut view = IDENTITY;
        view[0] = 0.0;
        view[2] = -1.0;
        view[8] = 1.0;
        view[10] = 0.0;
        let eye = [100.0f64, 200.0, 300.0];
        for c in 0..3 {
            view[12 + c] = -(eye[0] * view[c] as f64 + eye[1] * view[4 + c] as f64 + eye[2] * view[8 + c] as f64) as f32;
        }
        let mut set = RetainedSet::new();
        set.relative = true;
        set.origin = [1000.0, 2000.0, 3000.0];
        let scene = set.scene_view(&view, None);
        // The set point (0, 0, 0) is the world point `origin`: view space = V * origin.
        let expected = [0, 1, 2].map(|c| {
            let o = set.origin;
            o[0] * view[c] as f64 + o[1] * view[4 + c] as f64 + o[2] * view[8 + c] as f64 + view[12 + c] as f64
        });
        for c in 0..3 {
            assert!(
                (scene[12 + c] as f64 - expected[c]).abs() < 1e-3,
                "axis {c}: {} against {}",
                scene[12 + c],
                expected[c]
            );
        }
        assert_eq!(&scene[..12], &view[..12]);
    }

    #[test]
    fn a_scene_with_the_camera_origin_and_a_set_that_is_not_relative_keep_their_views() {
        let eye = [3878.0, 3797.0, 15266.0];
        let (mut set, _) = set_with_a_static_in_front_of(eye);
        let view = view_at(eye);

        // The camera form: the translation is the origin of the set less the camera.
        let scene = set.scene_view(&view, Some([3878.0, 3797.0, 15266.0]));
        assert_eq!(
            &scene[12..15],
            &[
                (5097.25 - 3878.0) as f32,
                (4257.5 - 3797.0) as f32,
                (15126.5 - 15266.0) as f32
            ]
        );

        // A set that is not relative takes the view of the game as it is, with a camera or not.
        set.relative = false;
        assert_eq!(set.scene_view(&view, None), view);
        assert_eq!(set.scene_view(&view, Some([1.0, 2.0, 3.0])), view);
    }

    #[test]
    fn the_extension_text_reads_its_lights_and_its_values_through_functions() {
        let text = "let a = lights[idx[i]].diffuse + draws[record].extension[k].x; let v = draws[record].view;";
        assert_eq!(
            rewrite_extension_text(text),
            "let a = light_at(idx[i]).diffuse + draw_extension(k).x; let v = draw_view();"
        );
    }

    /// The four fact words of a stage key go through their functions, each a whole read only
    /// (W530): a longer name that starts with one stays as it is, a read of the record.
    #[test]
    fn the_extension_text_reads_the_facts_of_a_stage_key_through_functions() {
        let text = "a = draws[record].counts.w; b = draws[record].flags.x; c = draws[record].flags.y;\n\
                    d = draws[record].light_range.w & 16u; e = draws[record].flags.xy; f = draws[record].flags.x_2;\n\
                    g = draws[record].light_range.wz;";
        assert_eq!(
            rewrite_extension_text(text),
            "a = draw_counts_w(); b = draw_lit(); c = draw_normal();\n\
             d = draw_light_range_w() & 16u; e = draws[record].flags.xy; f = draws[record].flags.x_2;\n\
             g = draws[record].light_range.wz;"
        );
    }
}

impl Retained {
    /// The exact translation of the record: its own for a relative record (flag `RELATIVE`),
    /// the stored one of the engine as f64 for the others.
    pub fn exact_translation(&self) -> [f64; 3] {
        if self.flags & crate::stream_records::shape::RELATIVE != 0 {
            self.exact
        } else {
            self.stored.map(f64::from)
        }
    }

    /// The world matrix of the instance in a space with this origin: its rotation rows and
    /// its exact translation less the origin.
    pub fn world_at(&self, origin: &[f64; 3]) -> [f32; 16] {
        let mut world = [0f32; 16];
        world[..12].copy_from_slice(&self.rotation);
        let exact = self.exact_translation();
        for i in 0..3 {
            world[12 + i] = (exact[i] - origin[i]) as f32;
        }
        world[15] = 1.0;
        world
    }
}

/// The text of the shader of the extension with the reads of the record of the draw that a
/// retained draw takes from its scene or its light indexes (`draw.view` is already
/// `draws[record].view` here) sent through the functions of `shader.wgsl`.
///
/// The reads of the facts of a stage key go through their functions too: `counts.w`, and each
/// whole read of `flags.x`, `flags.y` and `light_range.w` (W530). In a stage pipeline those
/// functions give the key's constants. A read that is not sent there (a longer name such as
/// `flags.xy`, or a text that writes `draws[record]` itself) stays a read of the record, which
/// holds the same fact: the picture is the same, and only that read keeps its cost.
pub fn rewrite_extension_text(text: &str) -> String {
    let s = text
        .replace("draws[record].view", "draw_view()")
        .replace("draws[record].projection", "draw_projection()")
        .replace("draws[record].pixel", "draw_pixel()")
        .replace("draws[record].scene_ambient", "draw_scene_ambient()")
        .replace("draws[record].fog_color", "draw_fog_color()")
        .replace("draws[record].fog.", "draw_fog().")
        .replace("draws[record].clip_plane", "draw_clip_plane()")
        .replace("draws[record].counts.w", "draw_counts_w()");
    let s = replace_whole_field(&s, "draws[record].flags.x", "draw_lit()");
    let s = replace_whole_field(&s, "draws[record].flags.y", "draw_normal()");
    let s = replace_whole_field(&s, "draws[record].light_range.w", "draw_light_range_w()");
    let s = rewrite_index(&s, "draws[record].extension[", "draw_extension(");
    rewrite_index(&s, "lights[", "light_at(")
}

/// The text with each read of `field` replaced by `call`: a read, not a longer name that starts
/// with it (the next character is no letter, digit or underscore).
fn replace_whole_field(text: &str, field: &str, call: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(field) {
        let after = &rest[at + field.len()..];
        let whole = !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(&rest[..at]);
        out.push_str(if whole { call } else { field });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Replaces each `open ... ]` (the bracket that matches) with `call ... )`.
fn rewrite_index(text: &str, open: &str, call: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(open) {
        out.push_str(&rest[..at]);
        out.push_str(call);
        let start = at + open.len();
        let bytes = rest.as_bytes();
        let mut depth = 1;
        let mut i = start;
        while i < bytes.len() {
            match bytes[i] {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(&rest[start..i.min(rest.len())]);
        out.push(')');
        rest = &rest[(i + 1).min(rest.len())..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod join_tests {
    use super::*;

    fn key(pipeline: u32) -> PipelineKey {
        PipelineKey {
            fvf: pipeline,
            stride: 0,
            topology: 0,
            blend: [0; 3],
            depth: [0; 3],
            cull: 0,
            fill: 0,
            stencil: [0; 7],
            color_write: 0,
            samples: 1,
            target: TARGET_SCENE,
            stages: 0,
            debug: 0,
            past_far: false,
            part: crate::data::DrawPart::Picture,
            glows: false,
        }
    }

    fn state(pipeline: u32, stencil: u32) -> CallState {
        CallState {
            key: key(pipeline),
            stencil,
            vertices: 1,
            indexes: 2,
            stages: None,
        }
    }

    /// The calls A A A B B C: three pairs repeat all four (two runs, of 3 and 2 calls), and each of
    /// the four is counted by itself.
    #[test]
    fn the_repeats_and_the_runs_of_a_view_are_counted() {
        let (mut counts, mut probe) = (JoinCounts::default(), JoinProbe::default());
        for (pipeline, stencil) in [(1, 0), (1, 0), (1, 0), (2, 0), (2, 0), (2, 1)] {
            probe.note(&mut counts, state(pipeline, stencil));
        }
        probe.end(&mut counts);
        assert_eq!(
            (
                counts.pairs,
                counts.same_pipeline,
                counts.same_stencil,
                counts.same_vertices,
                counts.same_indexes
            ),
            (5, 4, 4, 5, 5)
        );
        assert_eq!(
            (
                counts.joins.pairs,
                counts.joins.runs,
                counts.joins.calls,
                counts.joins.longest
            ),
            (3, 2, 5, 3)
        );
        assert_eq!(counts.stage_joins.pairs, 0, "no stage group in tiers A and B");
    }

    /// A bucket with no pipeline ends a run, and the first call of a view has no call before it.
    #[test]
    fn a_missing_pipeline_ends_a_run() {
        let (mut counts, mut probe) = (JoinCounts::default(), JoinProbe::default());
        for call in [Some(1), Some(1), None, Some(1), Some(1)] {
            match call {
                Some(pipeline) => probe.note(&mut counts, state(pipeline, 0)),
                None => probe.end(&mut counts),
            }
        }
        probe.end(&mut counts);
        assert_eq!(
            (
                counts.pairs,
                counts.joins.pairs,
                counts.joins.runs,
                counts.joins.calls,
                counts.joins.longest
            ),
            (2, 2, 2, 4, 2)
        );
    }

    /// The first set of a pass is always made, a repeat is left out, and a value that comes
    /// back after another one is set again.
    #[test]
    fn a_set_is_left_out_only_when_the_pass_has_the_value() {
        let mut bound = None;
        let sets: Vec<bool> = [4, 4, 4, 7, 7, 4]
            .into_iter()
            .map(|stencil| BoundDraw::change(&mut bound, stencil))
            .collect();
        assert_eq!(sets, vec![true, false, false, true, false, true]);
    }

    /// The calls that the loop of `draw_retained` makes for buckets, as it decides them: a bucket joins
    /// the run when it repeats the state and its arguments follow those of the run; `None` is a bucket
    /// without a pipeline, which ends the run. Returns the calls (first argument, count).
    fn calls_of(buckets: &[Option<(usize, usize, bool)>]) -> Vec<(usize, usize)> {
        let (mut run, mut calls) = (CallRun::default(), Vec::new());
        for bucket in buckets {
            match *bucket {
                Some((start, count, repeats)) if repeats && run.extends(start) => run.count += count,
                Some((start, count, _)) => {
                    calls.extend(run.take());
                    run.open(start, count);
                }
                None => calls.extend(run.take()),
            }
        }
        calls.extend(run.take());
        calls
    }

    /// Buckets that repeat the state join the call before them, with their arguments in the same
    /// order: the calls together draw the arguments 0..9 once each, one after the other.
    #[test]
    fn buckets_that_repeat_the_state_join_one_call_and_keep_the_arguments_in_order() {
        let buckets = [
            Some((0, 2, false)),
            Some((2, 3, true)),
            Some((5, 1, true)),
            Some((6, 2, false)),
            Some((8, 1, true)),
        ];
        let calls = calls_of(&buckets);
        assert_eq!(calls, vec![(0, 6), (6, 3)]);
        let drawn: Vec<usize> = calls.iter().flat_map(|&(start, count)| start..start + count).collect();
        assert_eq!(drawn, (0..9).collect::<Vec<_>>());
    }

    /// A bucket without a pipeline ends the run: the bucket after it opens a call, even when it repeats
    /// the state. So does a bucket whose arguments do not follow the run's (the arguments of a bucket
    /// before it were cut out).
    #[test]
    fn a_bucket_without_a_pipeline_or_a_gap_in_the_arguments_ends_the_run() {
        assert_eq!(
            calls_of(&[
                Some((0, 2, false)),
                Some((2, 1, true)),
                None,
                Some((3, 2, true)),
                Some((5, 1, true))
            ]),
            vec![(0, 3), (3, 3)]
        );
        assert_eq!(calls_of(&[Some((0, 2, false)), Some((4, 1, true))]), vec![(0, 2), (4, 1)]);
        assert_eq!(calls_of(&[None, Some((0, 2, true))]), vec![(0, 2)]);
    }

    /// A zero is a value like any other: a pass starts with nothing set, not with a zero.
    #[test]
    fn the_first_value_is_set_even_when_it_is_zero() {
        let mut bound = None;
        assert!(BoundDraw::change(&mut bound, 0u32));
        assert!(!BoundDraw::change(&mut bound, 0u32));
    }
}

#[cfg(test)]
mod sorted_plan_tests {
    use super::*;

    /// One entry per place: the id, so that a run shows which places it holds and in which order.
    fn placed_of(id: u32, placed: &mut Vec<(u64, u32, u32, u32)>) -> u32 {
        placed.push((id as u64, 0, 0, id));
        0
    }

    fn run_of(ids: &[u32]) -> SortedStep {
        SortedStep::Run(ids.iter().map(|&id| (id as u64, 0, 0, id)).collect())
    }

    /// The three kinds of the queue in a known order: places of the table, a draw of the engine's
    /// path, a held shape, a place whose held draw waited. The steps keep the order of the queue,
    /// a run ends at a draw and at a held shape, and a place with entries ends a held group.
    #[test]
    fn the_flush_keeps_the_order_of_the_queue() {
        use QueuedKind::*;
        let queue = [
            Table(1),
            Table(2),
            Draw,
            Table(3),
            Held,
            Held,
            Table(4),
            Table(5),
            Draw,
            Held,
            Table(6),
        ];
        let plan = SortedPlan::build(&queue, &[6], placed_of);
        assert_eq!(
            plan.steps,
            vec![
                run_of(&[1, 2]),
                SortedStep::Draw(2),
                run_of(&[3]),
                SortedStep::Held(vec![HeldSource::Queue(4), HeldSource::Queue(5)]),
                run_of(&[4, 5]),
                SortedStep::Draw(8),
                SortedStep::Held(vec![HeldSource::Queue(9), HeldSource::Wait(6)]),
            ]
        );
        assert_eq!((plan.queued_places, plan.queued_not_sorted), (6, 0));
    }

    /// A held draw that waited takes the place of its id once, and the run before it is closed.
    #[test]
    fn a_waiting_held_draw_joins_the_held_group_at_its_place() {
        use QueuedKind::*;
        let plan = SortedPlan::build(&[Table(1), Table(2), Table(3)], &[2, 2], placed_of);
        assert_eq!(
            plan.steps,
            vec![run_of(&[1]), SortedStep::Held(vec![HeldSource::Wait(2)]), run_of(&[3])]
        );
        // The second wait of the id stays for a second place with that id.
        let twice = SortedPlan::build(&[Table(2), Table(2)], &[2, 2], placed_of);
        assert_eq!(
            twice.steps,
            vec![SortedStep::Held(vec![HeldSource::Wait(2), HeldSource::Wait(2)])]
        );
    }

    /// A place with no entries leaves the run and the held group as they are, and a place with slots
    /// that the table does not sort is counted.
    #[test]
    fn a_place_without_entries_changes_no_step() {
        use QueuedKind::*;
        let without = |id: u32, placed: &mut Vec<(u64, u32, u32, u32)>| {
            if id != 9 {
                placed.push((id as u64, 0, 0, id));
            }
            (id == 9) as u32
        };
        let plan = SortedPlan::build(&[Held, Table(9), Table(1), Draw], &[], without);
        assert_eq!(
            plan.steps,
            vec![
                SortedStep::Held(vec![HeldSource::Queue(0)]),
                run_of(&[1]),
                SortedStep::Draw(3)
            ]
        );
        assert_eq!(plan.queued_not_sorted, 1);
        assert!(SortedPlan::build(&[], &[], placed_of).steps.is_empty());
    }

    /// A place with no entries between two held shapes leaves the held group open: the two shapes
    /// draw from one copy of the picture, in one call.
    #[test]
    fn a_place_without_entries_keeps_the_held_group_open() {
        use QueuedKind::*;
        let without = |_id: u32, _placed: &mut Vec<(u64, u32, u32, u32)>| 1;
        let plan = SortedPlan::build(&[Held, Table(9), Held], &[], without);
        assert_eq!(
            plan.steps,
            vec![SortedStep::Held(vec![HeldSource::Queue(0), HeldSource::Queue(2)])]
        );
    }

    /// A held draw that waited belongs to one place. A second place of the same id draws its
    /// entries.
    #[test]
    fn a_wait_is_taken_by_one_place_only() {
        use QueuedKind::*;
        let plan = SortedPlan::build(&[Table(2), Table(2)], &[2], placed_of);
        assert_eq!(plan.steps, vec![SortedStep::Held(vec![HeldSource::Wait(2)]), run_of(&[2])]);
    }
}

#[cfg(test)]
mod shade_tests {
    use super::*;
    use bytemuck::Zeroable;

    #[test]
    fn the_table_kinds_take_no_sky_bit() {
        // The stage key of a table's draw has the sky's bits as constants: the scene's part of
        // the bits must never have them, whatever the extension gives.
        let shade = TableShade {
            flags: [u32::MAX; 8],
            ..TableShade::default()
        };
        let mut scene = SceneData::zeroed();
        apply_shade(&mut scene, &shade);
        for part in scene.counts.iter().flatten() {
            assert_eq!(*part, u32::MAX & !crate::stage_shaders::SKY_BITS);
        }
    }
}
