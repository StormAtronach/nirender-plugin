//! The data of a frame as the shader sees it ([`DrawData`], [`LightData`], [`StageData`]), the
//! geometry of a shape, the keys of the pipelines, the counts of a run, the times, and the
//! constants of the buffers.

use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

/// The geometry of a shape from a `GEOMETRY` record: resident buffers, keyed by the
/// geometry data of the game. See `geometry_stream` of the plugin.
pub(crate) struct Geometry {
    /// The format and the stride of the vertices in the pool: those of the record, or with
    /// [`crate::tangents::FVF_TANGENTS`] and [`crate::tangents::TANGENT_BYTES`] more for a
    /// geometry with tangents (W767). The draws, the morphs and the held draws read these.
    pub(crate) fvf: u32,
    pub(crate) stride: u32,
    /// The stride of the record's vertices, as the game sends them: the bound and the moves of
    /// the influences read the record with it. It is `stride` for a geometry with no tangents.
    pub(crate) game_stride: u32,
    /// The number of entries of the index list.
    pub(crate) entries: u32,
    /// The lengths of the strips, or empty for a triangle list.
    pub(crate) strips: Vec<u16>,
    /// The buffers that hold the vertices and the indexes: a chunk of a pool, or a buffer of
    /// its own (the particles of a frame). The ranges of a pool, to give back.
    pub(crate) vertex: Rc<wgpu::Buffer>,
    pub(crate) index: Rc<wgpu::Buffer>,
    pub(crate) vertex_range: Option<pool::Range>,
    pub(crate) index_range: Option<pool::Range>,
    /// The range of the bone influences of a shape that the game skins in software.
    pub(crate) influence_range: Option<crate::influences::ListRange>,
    /// The bones of an instance that the list of the geometry names, 0 with no list.
    pub(crate) bones_needed: u32,
    /// The first vertex of the geometry in its buffer (the base vertex of a draw) and its
    /// first index entry (added to the first index of a draw).
    pub(crate) base_vertex: i32,
    pub(crate) first_index: u32,
    /// The unique id of the geometry data of a `GEOMETRY` record; [`None`] for the quads of
    /// particles. A `GEOMETRY_GONE` record removes the geometry only when its id is this one:
    /// a later data at the same address has another id.
    pub(crate) unique: Option<u32>,
    /// The UV controller of the data, when the plugin sends its steps
    /// ([`crate::tag::GEOMETRY_UV`]): the draws take the step from the held vertices.
    pub(crate) uv: Option<crate::uv_animation::UvAnimation>,
    /// The frame of the last draw of a record that names the ranges
    /// ([`Renderer::geometry_frame`]), 0 for none. A new version of the geometry in the same
    /// frame takes new ranges: a write into the ranges lands before all draws of the frame's
    /// one submit, also those recorded before it.
    pub(crate) drawn_in: u32,
    /// The quads of a particle system (`Renderer::particles`, the one entry of the stream's
    /// particle shapes and of the table's `INSTANCE_PARTICLES`): the extension gets it as
    /// [`crate::DrawFacts::particles`].
    pub(crate) particles: bool,
    /// The model bound of the vertices of the record, or of the particles of the frame
    /// ([`crate::bound`]); [`None`] when its weights break the rule there.
    pub(crate) bound: Option<crate::bound::ModelBound>,
    /// The sphere of the last morph of the geometry since its record ([`crate::bound::morphed`]):
    /// a draw takes the sphere around both.
    pub(crate) morph_sphere: Option<crate::bound::Sphere>,
}

impl Geometry {
    /// The model bound that holds the vertices as the frame's draws see them: the record's,
    /// widened to hold its morph too.
    pub(crate) fn model_bound(&self) -> Option<crate::bound::ModelBound> {
        let bound = self.bound?;
        Some(match self.morph_sphere {
            Some(morph) => crate::bound::ModelBound {
                sphere: crate::bound::union(&bound.sphere, &morph),
                ..bound
            },
            None => bound,
        })
    }

    /// The number of vertices, not bytes. A geometry record's vertices are the bytes of its
    /// range divided by the stride: the pool rounds a range up to a multiple of 4, and each FVF
    /// stride is a multiple of 4 already. The quads of particles have no range of a pool: 4
    /// vertices for each 6 index entries.
    pub(crate) fn vertices(&self) -> u32 {
        match &self.vertex_range {
            Some(range) => (range.size / u64::from(self.stride.max(1))) as u32,
            None => self.entries / 6 * 4,
        }
    }
}

pub(crate) const COMMAND_TRANSFORM: u32 = 3;

pub(crate) const CALL_CLEAR: u32 = 4;

pub(crate) const CALL_VIEWPORT: u32 = 5;

pub(crate) const CALL_RENDER_TARGET: u32 = 7;

pub(crate) const CALL_TEXTURE_LEVEL: u32 = 15;

pub(crate) const CALL_CREATE_TEXTURE: u32 = 20;

pub(crate) const CALL_COPY_PIXELS: u32 = 23;

pub(crate) const EVENT_SET_TARGET: u32 = 2;
/// The walk of the world camera's root left the sky root: the world starts here (the
/// plugin's `world_walk`; the header bit [`HEADER_WORLD_WALK`](crate::stream_format::HEADER_WORLD_WALK)).
pub(crate) const EVENT_WORLD_WALK: u32 = 4;
/// The engine drew the main sorted queue of the Click: the end of its flush (the plugin's
/// `queue_flush`; the header bit [`HEADER_QUEUE_FLUSH`](crate::stream_format::HEADER_QUEUE_FLUSH)).
pub(crate) const EVENT_QUEUE_FLUSHED: u32 = 5;
/// A view slot is free again (the second word: the slot; the plugin's `view_slots`; the header
/// bit [`HEADER_SCENE_VIEWS`](crate::stream_format::HEADER_SCENE_VIEWS)). It comes after the
/// record at which the slot's last items run (a flush's record or `FRAME_END`) and before the
/// slot's reuse.
pub(crate) const EVENT_VIEW_RETIRE: u32 = 6;
/// Every view slot of the plugin is open or used since the last flush: the frame's work so far
/// runs, as for a read of pixels (the plugin's `view_slots`).
pub(crate) const EVENT_FLUSH: u32 = 7;
/// The mod's options of a view changed (the plugin's `view_options`; the second word: the slot;
/// the third: the parts, a bit set of `MGEApi.h` `ViewPart`; with the header bit
/// [`HEADER_SCENE_VIEWS`](crate::stream_format::HEADER_SCENE_VIEWS)).
pub(crate) const EVENT_VIEW_OPTIONS: u32 = 8;
/// A flag of the scene record: the renderer's target at `BeginPaint` is the back buffer.
pub(crate) const SCENE_BACK_BUFFER: u32 = 0x8;
/// A flag of the scene record: the game draws the world in wireframe (its shared wireframe
/// property, the console command ToggleWireframe).
pub(crate) const SCENE_WIREFRAME: u32 = 0x10;
/// A flag of the scene record: the scene's cell is like an exterior (an exterior, an interior
/// cell with the game's flag "behaves like an exterior", or no cell).
pub(crate) const SCENE_LIKE_EXTERIOR: u32 = 0x20;
/// A flag of the scene record: the scene's camera is the world camera (stream format 10).
pub(crate) const SCENE_WORLD_CAMERA: u32 = 0x40;
/// The offset of the camera's frustum in the scene record: left, right, top, bottom, near and
/// far, as f32 (stream format 10).
pub(crate) const SCENE_FRUSTUM_AT: usize = 56;

/// The value of a state that the game did not set.
pub(crate) const UNKNOWN: u32 = 0x7FFF_FFFF;

/// The reads of a word or a double past the end of a buffer (a record, or a part of one that
/// a reader cut), counted for the report: a record that passed the gate of `Player::feed`
/// (`tag::needed`) has every byte its reader takes, so a count here is a fault of the gate's
/// rule, not of the plugin.
static READS_PAST_END: AtomicU32 = AtomicU32::new(0);

pub(crate) fn reads_past_end() -> u32 {
    READS_PAST_END.load(Ordering::Relaxed)
}

/// The word at `offset` of a record; 0 for a read past its end (counted), never a panic.
pub(crate) fn word(bytes: &[u8], offset: usize) -> u32 {
    match offset.checked_add(4).and_then(|end| bytes.get(offset..end)) {
        Some(word) => u32::from_le_bytes(word.try_into().unwrap()),
        None => {
            READS_PAST_END.fetch_add(1, Ordering::Relaxed);
            0
        }
    }
}

pub(crate) fn float(bytes: &[u8], offset: usize) -> f32 {
    f32::from_bits(word(bytes, offset))
}

pub(crate) fn floats<const N: usize>(bytes: &[u8], offset: usize) -> [f32; N] {
    core::array::from_fn(|i| float(bytes, offset + i * 4))
}

/// The double at `offset` of a record; 0 for a read past its end (counted), never a panic.
pub(crate) fn double(bytes: &[u8], offset: usize) -> f64 {
    match offset.checked_add(8).and_then(|end| bytes.get(offset..end)) {
        Some(double) => f64::from_le_bytes(double.try_into().unwrap()),
        None => {
            READS_PAST_END.fetch_add(1, Ordering::Relaxed);
            0.0
        }
    }
}

// ---- the data of a draw for the shader

/// A light of a draw, as the shader sees it. From the state packet of the draw: all of its
/// lights, in their order (the plugin takes up to 64).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct LightData {
    pub diffuse: [f32; 4],
    pub ambient: [f32; 4],
    /// The position, relative to the origin of the scene when the draw is; `w` is the type
    /// of the light: 1 a point light, 2 a spot light, 3 a directional light.
    pub position: [f32; 4],
    /// The direction (not of length 1); `w` is the range.
    pub direction: [f32; 4],
    /// The three numbers of the falloff; `w` is the falloff of a spot light.
    pub attenuation: [f32; 4],
    /// `x` and `y`: the cosines of the half angles of a spot light (the inner, then the outer).
    /// `z`: the radius of the light of the game (from its first specular word, the light
    /// record's radius; 0 when the light has none). `w`: 1 over the cut-off that the
    /// extension's shade gives the light, 0 for none (`light_reach`).
    pub cone: [f32; 4],
}

/// A texture stage of a draw, as the shader sees it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct StageData {
    pub color: [u32; 4],
    pub alpha: [u32; 4],
    pub coordinate: [u32; 4],
    pub bump: [f32; 4],
    pub luminance: [f32; 4],
    /// The texture and the sampler of the stage among the arrays of the frame, and the entry of
    /// its texture effect. `slots[3]` of stage 0 in a record is the distance to the draw's
    /// overflow record (0: none): see [`DrawData::with_overflow_at`].
    pub slots: [u32; 4],
}

/// The stages of a draw after the `RECORD_STAGES` of its record, and their texture
/// transforms. The shader reads them from an overflow record of the draw: a record of its own
/// in the same array, whose first stages and transforms are these.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct LaterStages {
    pub stages: [StageData; STAGES - RECORD_STAGES],
    pub texture_transforms: [[f32; 16]; STAGES - RECORD_STAGES],
}

/// The data of a draw. Its first `RECORD_SIZE` bytes are the record of the draw, `Draw` in
/// `shader.wgsl`, where each field has its meaning; [`DrawData::later`] is not in the record.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct DrawData {
    pub world: [[f32; 16]; 4],
    pub view: [f32; 16],
    pub projection: [f32; 16],
    pub material_diffuse: [f32; 4],
    pub material_ambient: [f32; 4],
    pub material_emissive: [f32; 4],
    pub scene_ambient: [f32; 4],
    pub fog_color: [f32; 4],
    /// The start, the end, 1 when the fog is on, 1 when the fog is on the distance from the
    /// camera and not on the depth.
    pub fog: [f32; 4],
    pub texture_factor: [f32; 4],
    /// Lighting on, the vertex has a normal, the vertex has a colour, the number of weights
    /// (4: a skinned draw, the four bones of a vertex are indexes into the palette; 5: a shape
    /// that the game skins in software, the vertex names its entries in `influences`).
    pub flags: [u32; 4],
    /// The diffuse source, the emissive source, the alpha test function (0 is off), the
    /// alpha reference.
    pub more: [u32; 4],
    /// The number of lights, the number of stages, the ambient source, and bits: 1 the
    /// extension shades the draw, 4 the sky dome, 8 the shadow of a moon, 128 the colour is
    /// not kept between 0 and 1 between the texture stages, 1024 a draw of the clouds with the
    /// extension's colour ([`crate::CLOUDS_HOOK_BIT`]), 2048 a particle with the extension's
    /// colour ([`crate::PARTICLE_HOOK_BIT`]), 8192 stage 0 reads a sky map with W632's read
    /// ([`crate::AREA_READ_BIT`]), 32768 the draw has no lights ([`crate::NO_LIGHTS_BIT`]);
    /// 2 and from 16 (but 128, 1024, 2048, 8192 and 32768) are the extension's own.
    pub counts: [u32; 4],
    /// The lights of the draw in the light buffer of the frame: the first and the number.
    /// z: the first bone of a skinned draw in the palette buffer of the frame. w: bit 1
    /// when the light of a pixel of the draw can come from the clusters of the frame
    /// (`cluster_lights` in the shader) in place of the lights of the draw; bit 2 when the
    /// world matrix of the draw comes from its instance; bit 64 when the draw adds to the
    /// picture ([`crate::adds_to_picture`]).
    pub light_range: [u32; 4],
    /// The lights of the draw among the clustered lights of the frame, one bit for each
    /// slot (`Clusters::note`): a pixel of the draw takes a light of its cluster only when
    /// the draw has it, as the engine lights a draw with the lights of its effect state.
    pub light_mask: [[u32; 4]; 2],
    /// The first `RECORD_STAGES` stages: [`DrawData::stage`] reads every stage.
    pub stages: [StageData; RECORD_STAGES],
    /// The texture transform of each of the first `RECORD_STAGES` stages. A stage of the
    /// table's texture effect has a `slots[2]` and takes its matrix from `effect_entries`, one
    /// for each effect. In an extra record of a view of its own, a moving effect's stage with
    /// another matrix has it here, and its `slots[2]` is 0.
    pub texture_transforms: [[f32; 16]; RECORD_STAGES],
    /// 1 / width and -1 / height of the viewport.
    pub pixel: [f32; 4],
    /// The values of [`FrameParameters::sky`].
    pub extension: [[f32; 4]; 8],
    /// A plane in the space of the world of the draw: a pixel on its negative side is not
    /// drawn. All 0: no plane.
    pub clip_plane: [f32; 4],
    /// The PBR maps of a draw with [`crate::PBR_BIT`] (W755): the slot of the normal map, the
    /// slot of the spec map, the flags ([`crate::PBR_NORMAL`] and the plugin's), and the stage of
    /// the base map (0). All 0 for another draw.
    pub pbr: [u32; 4],
    /// The stages after the first `RECORD_STAGES`: not in the record.
    pub later: LaterStages,
}

impl DrawData {
    /// Stage `index` of the draw (below `STAGES`).
    pub fn stage(&self, index: usize) -> &StageData {
        match index.checked_sub(RECORD_STAGES) {
            None => &self.stages[index],
            Some(later) => &self.later.stages[later],
        }
    }

    pub fn stage_mut(&mut self, index: usize) -> &mut StageData {
        match index.checked_sub(RECORD_STAGES) {
            None => &mut self.stages[index],
            Some(later) => &mut self.later.stages[later],
        }
    }

    /// The texture transform of stage `index` (below `STAGES`).
    pub fn texture_transform(&self, index: usize) -> &[f32; 16] {
        match index.checked_sub(RECORD_STAGES) {
            None => &self.texture_transforms[index],
            Some(later) => &self.later.texture_transforms[later],
        }
    }

    pub fn texture_transform_mut(&mut self, index: usize) -> &mut [f32; 16] {
        match index.checked_sub(RECORD_STAGES) {
            None => &mut self.texture_transforms[index],
            Some(later) => &mut self.later.texture_transforms[later],
        }
    }

    /// Every stage of the draw, in order.
    pub fn stages_mut(&mut self) -> impl Iterator<Item = &mut StageData> {
        self.stages.iter_mut().chain(self.later.stages.iter_mut())
    }

    /// Whether the draw uses a stage after the record's: it then needs an overflow record.
    pub fn overflows(&self) -> bool {
        self.counts[1] as usize > RECORD_STAGES
    }

    /// The record of the draw: the first `RECORD_SIZE` bytes.
    pub fn record_bytes(&self) -> &[u8] {
        &bytemuck::bytes_of(self)[..RECORD_SIZE]
    }

    /// The draw with `distance` in stage 0's `slots[3]`: the index of its overflow record less
    /// the index of its own, as the shader adds them (a u32 that wraps). For a draw that
    /// [`DrawData::overflows`]; a record keeps its distance when the records move.
    pub fn with_overflow_at(&self, distance: u32) -> DrawData {
        let mut main = *self;
        main.stages[0].slots[3] = distance;
        main
    }

    /// The overflow record of the draw: [`DrawData::later`] as its first stages and transforms,
    /// the rest 0.
    pub fn overflow_record(&self) -> DrawData {
        let mut overflow = DrawData::zeroed();
        overflow.stages[..STAGES - RECORD_STAGES].copy_from_slice(&self.later.stages);
        overflow.texture_transforms[..STAGES - RECORD_STAGES].copy_from_slice(&self.later.texture_transforms);
        overflow
    }

    /// The records that a draw of the frame writes in a row: its record, and its overflow
    /// record next to it when it [`DrawData::overflows`] (the distance 1).
    pub fn frame_records(&self, out: &mut Vec<u8>) {
        if self.overflows() {
            out.extend_from_slice(self.with_overflow_at(1).record_bytes());
            out.extend_from_slice(self.overflow_record().record_bytes());
        } else {
            out.extend_from_slice(self.record_bytes());
        }
    }

    /// The number of records that [`DrawData::frame_records`] writes.
    pub fn frame_record_count(&self) -> usize {
        1 + self.overflows() as usize
    }
}

/// The shader for a draw in screen coordinates: the colour of the vertex times the texture,
/// through the store of "mge" (`request::store_wgsl`, which its users add).
pub(crate) const SCREEN_SHADER: &str = "
struct Out { @builtin(position) position: vec4f, @location(0) color: vec4f, @location(1) uv: vec2f }
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@vertex fn vs(@location(0) position: vec4f, @location(1) color: vec4f, @location(2) uv: vec2f) -> Out {
    return Out(position, color, uv);
}
@fragment fn fs(in: Out) -> @location(0) vec4f {
    return mge_xe_store(in.color * textureSample(picture, picture_sampler, in.uv));
}
";

/// The parts of the work that the program measures. The parts do not overlap: their sum is
/// the time that the program is busy.
pub(crate) const TIME_NAMES: [&str; TIME_COUNT] = [
    "read of the stream",
    "records that are not draws",
    "draw: the data of the draw",
    "draw: the upload of its data",
    "draw: textures, samplers, pipeline",
    "draw: the commands of the pass",
    "items that are not draws (passes, clears)",
    "extension: frame",
    "extension: before the world",
    "extension: after the world and blend",
    "extension: a class of draws",
    "extension: post-processing",
    "end of the frame and submit",
    "wait for a picture of the window",
    "copy into the window and present",
    "clusters of the lights",
    "buffers made for a frame (geometry records, particles, films)",
    "extension: the parts of a view of its own",
];

pub(crate) const TIME_COUNT: usize = 18;

pub(crate) const TIME_BUFFERS: usize = 16;

/// The extension's parts in the views of its own (`Extension::view_before_world`).
pub(crate) const TIME_EXT_TIER: usize = 17;

pub(crate) const TIME_CLUSTERS: usize = 15;

pub(crate) const TIME_READ: usize = 0;

pub(crate) const TIME_RECORDS: usize = 1;

pub(crate) const TIME_DRAW_DATA: usize = 2;

pub(crate) const TIME_DRAW_UPLOAD: usize = 3;

pub(crate) const TIME_DRAW_GROUPS: usize = 4;

pub(crate) const TIME_DRAW_PASS: usize = 5;

pub(crate) const TIME_ITEMS: usize = 6;

pub(crate) const TIME_EXT_FRAME: usize = 7;

pub(crate) const TIME_EXT_BEFORE: usize = 8;

pub(crate) const TIME_EXT_AFTER: usize = 9;

pub(crate) const TIME_EXT_CLASS: usize = 10;

pub(crate) const TIME_EXT_POST: usize = 11;

pub(crate) const TIME_END: usize = 12;

pub(crate) const TIME_ACQUIRE: usize = 13;

pub(crate) const TIME_PRESENT: usize = 14;

/// The sum of the measured times without one of them: for a part that has other measured
/// parts inside it, its own time is the time of the whole less the change of this sum.
pub(crate) fn sum_except(times: &[u64; TIME_COUNT], skip: usize) -> u64 {
    times.iter().enumerate().filter(|(i, _)| *i != skip).map(|(_, t)| *t).sum()
}

/// [`PipelineKey::target`] of a draw into the scene: the back buffer and the other targets of
/// the frame, in the scene format.
pub(crate) const TARGET_SCENE: u32 = 0;
/// [`PipelineKey::target`] of a draw into a texture that the game or an extension draws into,
/// in the 8-bit format that the game reads as bytes.
pub(crate) const TARGET_TEXTURE: u32 = 1;

/// The [`PipelineKey::target`] of a pass: [`TARGET_TEXTURE`] for a texture, else
/// [`TARGET_SCENE`].
pub(crate) fn pass_target(in_texture: bool) -> u32 {
    if in_texture {
        TARGET_TEXTURE
    } else {
        TARGET_SCENE
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct PipelineKey {
    pub(crate) fvf: u32,
    pub(crate) stride: u32,
    pub(crate) topology: u32,
    pub(crate) blend: [u32; 3],
    pub(crate) depth: [u32; 3],
    pub(crate) cull: u32,
    /// D3DRS_FILLMODE: 2 is wireframe.
    pub(crate) fill: u32,
    /// The stencil: enable, fail, depth fail, pass, function, mask, write mask.
    pub(crate) stencil: [u32; 7],
    /// D3DRS_COLORWRITEENABLE: red 1, green 2, blue 4, alpha 8.
    pub(crate) color_write: u32,
    /// The samples for each pixel of the targets of the pass: [`Renderer::samples`] for the
    /// targets of the frame, 1 for a texture that the game or an extension draws into.
    pub(crate) samples: u32,
    /// The colour target of the pass: [`TARGET_SCENE`] or [`TARGET_TEXTURE`]. The two have
    /// their own formats ([`crate::Renderer::pass_format`]).
    pub(crate) target: u32,
    /// The id of the draw's stage key (`crate::stage_shaders`): the fragment shader made for
    /// its stage state, or 0 for the world shader's own `fs` (the uber-shader).
    pub(crate) stages: u32,
    /// The world variant whose fragment shader draws it ([`crate::debug_lines::world_variant`]):
    /// 0 in normal play. [`Renderer::pipeline`] sets it from the frame, where the draw is drawn,
    /// so a key that the table keeps has 0.
    pub(crate) debug: u32,
}

impl PipelineKey {
    /// The draw blends and writes no depth: the water-plane split draws it on each side of the
    /// plane in its turn. A draw that writes depth needs no split: the depth test of the class's
    /// call keeps it in front where it is.
    pub(crate) fn translucent(&self) -> bool {
        self.blend[0] != 0 && self.depth[1] == 0
    }
}

/// A texture that the game draws into.
pub(crate) struct RenderTexture {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: Rc<wgpu::TextureView>,
    pub(crate) depth: Rc<wgpu::TextureView>,
    /// The depth texture itself, for the copy that the post chain of a picture reads
    /// ([`Extension::view_post`]).
    pub(crate) depth_texture: wgpu::Texture,
    /// The size of the texture: `asked`, each side cut to the device's largest
    /// ([`crate::picture::target_size`]).
    pub(crate) size: (u32, u32),
    /// The size that the game asked for. The game's viewports, screen coordinates, pixel
    /// copies and reads are in it.
    pub(crate) asked: (u32, u32),
}

impl RenderTexture {
    /// The size of a pixel of the game's size in pixels of the texture: 1 on each side when
    /// the texture has the size that the game asked for.
    pub(crate) fn scale(&self) -> (f32, f32) {
        (
            self.size.0 as f32 / self.asked.0 as f32,
            self.size.1 as f32 / self.asked.1 as f32,
        )
    }
}

impl Counts {
    /// The end of a frame for the per-draw writes (W125): its writes and its time go into the
    /// most of a frame with the frame's number, and the next frame starts at 0. The frame that
    /// ended is number `frames - 1`: the end of a frame counts it before the next frame starts.
    pub(crate) fn close_write_frame(&mut self) {
        let ended = self.frames.saturating_sub(1);
        if self.frame_writes > self.frame_writes_most.0 {
            self.frame_writes_most = (self.frame_writes, ended);
        }
        if self.frame_write_seconds > self.frame_write_seconds_most.0 {
            self.frame_write_seconds_most = (self.frame_write_seconds, ended);
        }
        self.frame_writes = 0;
        self.frame_write_seconds = 0.0;
    }

    /// The most writes and the most time of a frame, each with its frame's number, the frame in
    /// progress (number `frames`) too.
    pub(crate) fn write_frame_most(&self) -> ((u64, u32), (f64, u32)) {
        let writes = if self.frame_writes > self.frame_writes_most.0 {
            (self.frame_writes, self.frames)
        } else {
            self.frame_writes_most
        };
        let seconds = if self.frame_write_seconds > self.frame_write_seconds_most.0 {
            (self.frame_write_seconds, self.frames)
        } else {
            self.frame_write_seconds_most
        };
        (writes, seconds)
    }
}

/// The GPU totals of [`Counts`] at a mark, for the times between two marks.
#[derive(Clone, Copy, Default)]
pub(crate) struct GpuMark {
    pub(crate) passes: f64,
    pub(crate) frame: f64,
    pub(crate) frames: u32,
    pub(crate) span: f64,
    pub(crate) parts: u64,
    pub(crate) overflows: u32,
}

#[derive(Default)]
pub(crate) struct Counts {
    pub(crate) draws: u32,
    /// The runs of draws in a row with one pipeline and one stencil reference: what one
    /// indirect call could draw.
    pub(crate) pipeline_runs: u32,
    /// Copies of a draw (clipped, replayed, with the fog range of its view) that found no room
    /// in the records or the instances of the frame, and were drawn as they are or not at all.
    pub(crate) no_record: u32,
    /// The draws of the frame not drawn because the records reached the device's limit of a
    /// storage binding (`record_limit`), and the retained slots past it.
    pub(crate) records_over_limit: u32,
    pub(crate) retained_over_limit: u32,
    /// The overflow records that the frames wrote for their draws of more than
    /// [`RECORD_STAGES`] stages, in all frames.
    pub(crate) overflow_records: u64,
    /// The draws of the frames by their number of stages (0 to [`STAGES`]), in all frames.
    pub(crate) draws_by_stages: [u64; STAGES + 1],
    /// The uploads of the retained segment of the instances: whole, and as runs of changed
    /// slots with their bytes (`retained_upload`).
    pub(crate) instance_uploads_whole: u64,
    pub(crate) instance_upload_runs: u64,
    pub(crate) instance_upload_bytes: u64,
    /// The counters of D109 gain 3, for the table's upload (`retained_upload`): the frames of
    /// the case "changed" and their time, the time of the case "all" (its count is
    /// `instance_uploads_whole`), the records that went up one write each and their bytes, the
    /// entries of the changed and the moved slots, and the bytes of a run that are not such an
    /// entry (the gap that a run writes again).
    pub(crate) upload_changed_cases: u64,
    pub(crate) upload_changed_seconds: f64,
    pub(crate) upload_all_seconds: f64,
    /// The frames of the case "a new origin" (the instances whole, no record: the origin of the
    /// set moved to the camera, `RetainedSet::rebase`) and their time.
    pub(crate) instance_uploads_origin: u64,
    pub(crate) upload_origin_seconds: f64,
    pub(crate) record_writes: u64,
    pub(crate) record_write_bytes: u64,
    /// The copies of a draw with a record of their own (`Renderer::copy_of_draw`, two writes
    /// each: the record and the instances), by the origin: 0 a draw split by a plane
    /// (`Player::draw`), 1 a kept draw that an extension's pass draws again (`Replayer`), 2 a
    /// draw with the fog range of its view (`Draw::fog_view`); and the instances that the
    /// copies wrote (W125).
    pub(crate) draw_copies: [u64; 3],
    pub(crate) draw_copy_instances: u64,
    /// The time in `Renderer::copy_of_draw` (W125, verdict 753 5.2).
    pub(crate) draw_copy_seconds: f64,
    /// The writes of the copies and of the changed slots' records in the frame in progress, and
    /// the most of a frame; the time of the copies and of the case "changed" of the table upload
    /// in the frame in progress, and the most of a frame with that frame's number (W125, verdict
    /// 753 5.1 and 5.2, and A1.1). [`Counts::close_write_frame`] at each frame's start.
    pub(crate) frame_writes: u64,
    pub(crate) frame_writes_most: (u64, u32),
    pub(crate) frame_write_seconds: f64,
    pub(crate) frame_write_seconds_most: (f64, u32),
    pub(crate) instance_entries_moved: u64,
    pub(crate) instance_gap_bytes: u64,
    /// The textures that came again for a handle with a slot of the arrays.
    pub(crate) textures_replaced: u32,
    /// The pinned textures whose last use went (their slot is free for another).
    pub(crate) textures_unpinned: u32,
    /// The `TEXTURE_GONE` records: of a handle held here, and of one not held (a vertex
    /// buffer's handle is not sent; a texture made before the stream).
    pub(crate) textures_gone: u64,
    pub(crate) textures_gone_not_held: u64,
    /// Freed textures whose handle had a new texture by the start of the next frame: the new
    /// one stays.
    pub(crate) textures_gone_replaced: u64,
    /// The `TEXTURE_COMPANIONS` records (W755): taken with the switch `MGE_XE_PBR`, ignored
    /// without it, and taken for a base that a slot of the table had pinned already (such a slot
    /// has no PBR maps until its instance is made again).
    pub(crate) pbr_records: u64,
    pub(crate) pbr_records_ignored: u64,
    pub(crate) pbr_after_pin: u64,
    /// The draws with [`crate::PBR_BIT`] (the slots of the table counted when they are made),
    /// and the draws whose stage 0 had a spec map but did not take the bit: not lit, a stage 0
    /// that does not multiply the texture by the light, or a map not held (with tier C, every one).
    pub(crate) pbr_draws: u64,
    pub(crate) pbr_refused: u64,
    /// The `GEOMETRY_GONE` records: of a geometry held here, and of none or of another unique
    /// id (a data never drawn, or a later data at the same address).
    pub(crate) geometries_gone: u64,
    pub(crate) geometries_gone_not_held: u64,
    /// The retained instances that still named a geometry that went: taken out of the table
    /// until a geometry comes under that handle again (a shape whose data changed while it
    /// lived, between two notes of its handles).
    pub(crate) geometry_orphans: u64,
    /// The materials removed after a `MATERIAL_GONE` record.
    pub(crate) materials_gone: u64,
    /// The frames whose arrays stayed from the frame before and the frames that laid them
    /// out again (`begin_frame_arrays`), and the groups of the arrays made.
    pub(crate) arrays_kept: u64,
    pub(crate) arrays_laid_out: u64,
    pub(crate) array_groups_made: u64,
    /// The asks for the small group of the arrays that took the group of a frame before
    /// (`small_array_group`).
    pub(crate) small_groups_kept: u64,
    /// The most textures of a frame in the arrays, and the stages that found no slot.
    pub(crate) most_frame_textures: u32,
    pub(crate) over_array_cap: u32,
    /// The textures of the retained instances that found no pinned slot (white).
    pub(crate) pinned_over: u32,
    /// The most pinned slots at a time, and the free slots dropped from the end of the room.
    pub(crate) pinned_most: u32,
    pub(crate) pinned_dropped: u32,
    /// The stages of the retained slots whose pinned texture or sampler was not in the
    /// arrays of the frame yet: they drew from a slot of the frame for one frame.
    pub(crate) pinned_late: u32,
    /// The textures of retained slots pinned before their record came (the white view until
    /// then; `set_texture` fills the slot).
    pub(crate) pinned_before_record: u32,
    /// The pinned slots in use that held a texture and took another one under the same
    /// handle (`set_texture`): with other facts (size, levels, format), with the same.
    pub(crate) pinned_replaced: [u32; 2],
    /// The indirect calls, the draws in them, and the draws drawn one by one because the
    /// buffer of the arguments was full.
    pub(crate) indirect_calls: u32,
    pub(crate) indirect_draws: u32,
    pub(crate) indirect_over: u32,
    pub(crate) other_target: u32,
    pub(crate) no_layout: u32,
    pub(crate) textures: u32,
    pub(crate) texture_updates: u32,
    pub(crate) render_textures: u32,
    /// The rendered textures made smaller than the game asked: the device has no texture of
    /// that size ([`crate::picture::target_size`]).
    pub(crate) render_textures_cut: u32,
    /// The sizes asked for of those textures, each once: the log names a size the first time.
    pub(crate) render_texture_cut_sizes: Vec<(u32, u32)>,
    pub(crate) pixel_reads: u32,
    /// The flushes split (`player/split.rs`): the texture runs that went ahead of the
    /// back buffer's items, those held for their kinds, those held for their textures, and the
    /// flushes that ran every item because a held item had to come before their operation.
    pub(crate) flush_splits: u32,
    pub(crate) flush_runs_ahead: u32,
    pub(crate) flush_runs_held_kind: u32,
    pub(crate) flush_runs_held_textures: u32,
    pub(crate) flush_operation_waits: u32,
    /// The map tiles copied, the tile reads given to the game, and the tiles not copied.
    pub(crate) tile_copies: u32,
    pub(crate) tile_reads: u32,
    pub(crate) tiles_lost: u32,
    /// The copies of the picture and of the depth for the calls of the extension.
    pub(crate) picture_copies: u32,
    pub(crate) depth_copies: u32,
    /// Where the time of the program goes, in the order of [`TIME_NAMES`], in ticks (`ticks`).
    pub(crate) times: [u64; TIME_COUNT],
    /// The frames that are complete.
    pub(crate) frames: u32,
    /// The records that the player was given, the refused ones too.
    pub(crate) records: u64,
    /// The geometry records, their bytes, the draws from them, the records that did not
    /// parse, and the draws of more index entries than their geometry has.
    pub(crate) geometry_records: u32,
    /// The records of a known geometry with the same layout, written into its ranges.
    pub(crate) geometry_in_place: u32,
    /// The records of a known geometry with the same layout that a draw of the same frame
    /// named already: written into new ranges.
    pub(crate) geometry_drawn_in_frame: u32,
    /// The tangents of the vertices (W767): the geometries that got them, their vertices,
    /// the vertices of no triangle with an area (no tangent; the pixel takes the frame of the
    /// derivatives), the corners whose tangent the Mikkelsen method split from the vertex's
    /// first, and the time of the work, in ticks.
    pub(crate) tangent_geometries: u32,
    pub(crate) tangent_vertices: u64,
    pub(crate) tangent_none: u64,
    pub(crate) tangent_split: u64,
    pub(crate) tangent_ticks: u64,
    /// The `GEOMETRY_UV` records: with the state of the vertices just sent, with a new state,
    /// and those of a geometry not held (or of another unique id).
    pub(crate) uv_bases: u32,
    pub(crate) uv_steps: u32,
    pub(crate) uv_missing: u32,
    /// The `MORPH_TARGETS` records, and the `MORPH_WEIGHTS` records for a geometry not held
    /// or before any targets.
    pub(crate) morph_targets: u32,
    pub(crate) morph_missing: u32,
    pub(crate) geometry_bytes: u64,
    pub(crate) geometry_draws: u32,
    pub(crate) geometry_bad: u32,
    pub(crate) geometry_short: u32,
    pub(crate) material_records: u32,
    /// The records shorter than their tag needs ([`tag::needed`]: the fixed part, and the
    /// variable parts that its counts name), refused and counted; a bit for each tag under 64
    /// whose first refusal is in the log.
    pub(crate) short_records: u32,
    pub(crate) refused_tags: u64,
    /// The records of a tag this build does not know ([`tag::is_known`]), skipped, and the
    /// first such tag.
    pub(crate) unknown_records: u32,
    pub(crate) unknown_tag: u32,
    /// The shape records, the draws made from them, and the records without a geometry or
    /// a material.
    pub(crate) shape_records: u32,
    pub(crate) shape_draws: u32,
    pub(crate) shape_missing: u32,
    /// The shape draws that cannot change the picture, not drawn (`material::keeps_picture`).
    pub(crate) shape_keeping: u32,
    /// The draws that dropped the lights their colour cannot take, and the draws with no
    /// lights ([`crate::NO_LIGHTS_BIT`]): the keys of [`crate::light_keys`].
    pub(crate) blind_light_draws: u32,
    pub(crate) zero_light_draws: u32,
    /// The draws of the shadow casters' scene that the extension shaded, and those of them
    /// that took the world's lights ([`crate::WORLD_LIGHTS_BIT`]) in a frame with a set of the
    /// world's lights.
    pub(crate) caster_shaded: u32,
    pub(crate) caster_world_lights: u32,
    /// The draws of the world lit for each vertex in the mode `world` that took a list of their
    /// own lights and the world's point lights, the world's lights added to those lists, and
    /// those the cap of 64 left out ([`crate::lights::world_lights_in_reach`]). Such draws with
    /// no bound, and those in no space of the world's lights ([`crate::lights::DrawSpace`]),
    /// keep the engine's lights only.
    pub(crate) vertex_world_lists: u32,
    pub(crate) vertex_world_lights: u64,
    pub(crate) vertex_world_dropped: u32,
    pub(crate) vertex_world_no_bound: u32,
    pub(crate) vertex_world_no_space: u32,
    /// The engine's own point lights of the draws with a world list, against their bounds.
    pub(crate) vertex_world_own: crate::lights::OwnLights,
    /// The same for the draws of the world lit for each pixel in the mode `world` (W587): their
    /// lists, the world's lights added, those the cap left out, the most lights in one list,
    /// and those with no bound or no space. A list is made only when the last frame's world had
    /// point lights with no end (`Clusters::world_no_end`); the draws without one in such a
    /// frame are `pixel_world_skipped`.
    pub(crate) pixel_world_lists: u32,
    pub(crate) pixel_world_lights: u64,
    pub(crate) pixel_world_dropped: u32,
    pub(crate) pixel_world_most: u32,
    pub(crate) pixel_world_no_bound: u32,
    pub(crate) pixel_world_no_space: u32,
    pub(crate) pixel_world_skipped: u32,
    /// The world's point lights with no end that the frames' clusters left out, summed over
    /// the frames (`Clusters::world_no_end`).
    pub(crate) world_no_end_lights: u64,
    /// The draws in the world's own space that took the world's lights for each pixel
    /// ([`crate::WORLD_SPACE_LIGHTS_BIT`]) in a frame with a set of the world's lights, and the
    /// scenes whose draws in that space kept their own, by
    /// [`crate::engine::scene::WorldSpaceRefusal`]: not lit, no world view, the view, the
    /// projection, a scene with a camera origin.
    pub(crate) world_space_lights: u32,
    pub(crate) world_space_refused: [u32; 5],
    /// The own point lights of the shadow casters' draws that took the world's lights and
    /// that are not among the world's lights: each a light the draw lost (W554, the
    /// Architect's counter).
    pub(crate) caster_own_not_world: u32,
    /// The frames of the mode `world` with no set of the world's lights (no light events of
    /// MWSE): their draws kept their own lights.
    pub(crate) world_without_set: u32,
    /// The particle draws that the extension gave only their own lights
    /// ([`crate::DrawLights::OwnOnly`]).
    pub(crate) engine_light_particles: u32,
    /// The particle draws with the extension's colour function ([`crate::PARTICLE_HOOK_BIT`]).
    pub(crate) particle_hook_draws: u32,
    /// The shapes with a rule of the engine that this program does not follow: a material
    /// without the smooth flag (the game sets `D3DSHADE_FLAT` for it), and a material with
    /// the specular flag (the game sets `D3DRS_SPECULARENABLE`).
    pub(crate) shape_flat: u32,
    pub(crate) shape_specular: u32,
    /// The clamps of the float scene in all frames ([`crate::scene_clamp`]), and of those the
    /// clamps before a resolve.
    pub(crate) scene_clamps: crate::scene_clamp::ClampCounts,
    /// The shape records with a palette of bones, and the records of particle systems.
    pub(crate) shape_skinned: u32,
    pub(crate) shape_particles: u32,
    /// The instance records, the draws from them, and the draws of an instance the helper
    /// does not have.
    pub(crate) instance_records: u32,
    /// The `INSTANCE_MOVE` records, and those an `INSTANCE` record of the same instance
    /// followed (the plugin's check mode), with other values than the move gave.
    pub(crate) instance_moves: u32,
    pub(crate) moves_checked: u32,
    pub(crate) moves_different: u32,
    pub(crate) instance_draws: u32,
    /// The `INSTANCE_PARTICLES` records: the particles of a particle instance's draw.
    pub(crate) instance_particles: u32,
    pub(crate) instance_missing: u32,
    /// The `INSTANCE_CENSUS` records, and the instances they showed the plugin does not list.
    pub(crate) instance_censuses: u32,
    pub(crate) instance_orphans: u32,
    /// The blended draws of the engine's path merged into the sorted list of the table.
    pub(crate) merged_blends: u64,
    /// The places of the table's blends in the engine's queue ([`tag::INSTANCE_QUEUED`]):
    /// drawn there, of an instance the table does not have, outside the world scene, and of
    /// an instance whose slots the table does not sort (drawn with the other draws); and the
    /// sorted blends of the table without a place, put between by depth.
    pub(crate) queued_places: u64,
    pub(crate) queued_unknown: u64,
    pub(crate) queued_outside: u64,
    pub(crate) queued_not_sorted: u64,
    pub(crate) sorted_without_place: u64,
    /// Of those, the ones in frames with no place at all (risk 34: a cause of the frame).
    pub(crate) sorted_without_place_no_places: u64,
    /// The instances whose sort mark of the plugin differs from the helper's rule of the derived
    /// material (`engine::alpha::sorted_by_engine`): the check of the mark.
    pub(crate) sort_mark_differs: u64,
    /// The places that came after the frame's first sorted blends (a later generation).
    pub(crate) queued_late_places: u64,
    /// The items of the table's sorted blends that went before a depth clear after the world
    /// (the engine's queue still open there, `Plan::depth_clear`).
    pub(crate) blends_before_clear: u64,
    /// The places of the main view's blends in the engine's walk ([`tag::INSTANCE_WALK`] with
    /// no view of its own open) that came and were not used: the main view draws such a blend
    /// at its place in the shown list.
    pub(crate) walk_places_unused: u64,
    /// The views of their own (`engine::views`): the views drawn, the places drawn in them,
    /// the places of an instance with no slot to draw, the places not drawn because their
    /// scene has no view (the scene did not set its camera), the places of an instance not known,
    /// the views not drawn because the scene slots were full, and the views of another camera
    /// that took the last frame's shade. `view_places` counts the places of a run only when the
    /// run draws; `view_places_empty` counts each empty place, so it is not a part of
    /// `view_places`.
    pub(crate) views: u64,
    pub(crate) view_places: u64,
    pub(crate) view_places_empty: u64,
    pub(crate) view_places_no_view: u64,
    pub(crate) view_unknown: u64,
    pub(crate) views_dropped: u64,
    /// The pictures whose table blends drew without the water plane's split: the scene slots
    /// of the frame were full (`Player::split_slots`).
    pub(crate) split_slots_dropped: u64,
    pub(crate) view_shade_late: u64,
    /// The views drawn by kind ([`ViewKind`]: main, picture, other screen), and the ones whose
    /// additions have the shade ([`Additions::SHADE`]).
    pub(crate) view_kinds: [u64; 3],
    pub(crate) view_with_shade: u64,
    /// The scenes of a view of its own that got the call of [`Extension::view_before_world`],
    /// the ones where the extension answered that it drew (it asked for the depth to clear), and
    /// the ones with parts of the full tier that the call could not serve (no extension, no
    /// device pass).
    pub(crate) tier_views: u64,
    pub(crate) tier_drew: u64,
    pub(crate) tier_unserved: u64,
    /// The scenes of a view of its own that got the call at the end of their world
    /// ([`Extension::view_after_world`], the grass).
    pub(crate) tier_ends: u64,
    /// The scenes of a picture that got the call at their end ([`Extension::view_post`], the post
    /// chain), and the ones where the picture could not be copied for it (no copy of the colour or
    /// of the depth that the extension reads).
    pub(crate) tier_posts: u64,
    pub(crate) tier_posts_uncopied: u64,
    /// The starts of a world for the extension that were checked for draws of the world already
    /// in the target (a tier start of a view of its own, the main view's world start), the
    /// scenes where there were some, and their draws ([`Player::note_early_world_draws`]).
    /// A scene that has some is a fault of the order: the gate wants 0.
    pub(crate) early_checks: u64,
    pub(crate) early_scenes: u64,
    pub(crate) early_draws: u64,
    /// The world scenes that came after a main view with a root of its own had started the
    /// world of the frame.
    pub(crate) world_after_main_view: u64,
    /// The scenes whose record named the target, and of them the ones where the target that
    /// the `SetRenderTarget` calls gave was another one.
    pub(crate) scene_targets: u64,
    pub(crate) scene_target_changed: u64,
    /// The calls of [`Extension::draw_class`]: at the first draw of the class, and at the
    /// world's end of a frame that brought no draw of the class.
    pub(crate) class_calls: u64,
    pub(crate) class_calls_without_draw: u64,
    /// The draws of a world view (the world camera's scenes, the first-person scene) with an
    /// orthographic projection: the old test of the projection would have left them out.
    pub(crate) orthographic_world_draws: u64,
    /// The light records, the lights destroyed, and the lights of a shape that no record came
    /// for.
    pub(crate) light_records: u32,
    pub(crate) lights_gone: u32,
    pub(crate) light_missing: u32,
    /// The lights and the entries of the clusters of the frames.
    pub(crate) cluster_lights: u64,
    pub(crate) cluster_entries: u64,
    /// The full clusters (`lights::CLUSTER_LIGHTS`) of each binning: the draws, the extension's
    /// lights and the lights of the world (`lights::DRAWS_BINNING` and the others).
    pub(crate) cluster_drops: [crate::lights::ClusterDrops; 3],
    /// The lights of the frames for the extension ([`FrameLights`]).
    pub(crate) extension_lights: u64,
    /// The point lights of the world for the extension: kept, outside the view, past the cap
    /// (W788).
    pub(crate) extension_world: crate::lights::ViewCullSums,
    /// The builds of the extension's lights with no set of the world's lights: they kept the
    /// noted lights.
    pub(crate) extension_without_set: u32,
    /// The frames with more clustered lights than a mask of a draw has bits.
    pub(crate) cluster_frames_many: u32,
    /// The GPU time of the render passes and of the frame's encoders' commands, in
    /// nanoseconds, and the frames that were timed. `gpu_frame` is the sum of the spans of the
    /// frame's parts (a frame goes to the GPU in parts at a flush, `flush_split`), so the
    /// GPU's waits between the parts are not in it (W635); `gpu_frame_span` is the time from
    /// the frame's first stamp to its last, with them.
    pub(crate) gpu_passes: f64,
    pub(crate) gpu_frame: f64,
    pub(crate) gpu_frames: u32,
    pub(crate) gpu_frame_span: f64,
    /// The parts of the timed frames, and the frames with more parts than pairs
    /// (`renderer::TIMING_PARTS`): their last pair holds the rest of the frame, waits too.
    pub(crate) gpu_frame_parts: u64,
    pub(crate) gpu_part_overflows: u32,
    /// The first timed frame (a replay's start): its sum, its span and its parts.
    pub(crate) gpu_first: Option<(f64, f64, u32)>,
    /// The GPU time of each named span of the frame (`stamps::Stamps`), in nanoseconds, and
    /// how many there were.
    pub(crate) gpu_named: Vec<(&'static str, crate::stamps::StampKind, f64, u64)>,
    /// The CPU time of each view group (`view_times`).
    pub(crate) view_times: crate::view_times::ViewTimes,
    pub(crate) screen_draws: u32,
    pub(crate) screen_draws_lost: u32,
    pub(crate) target_copies: u32,
    pub(crate) target_draws: u32,
    /// The kept draws that were drawn again for an extension.
    pub(crate) replayed: u32,
    /// The shapes that the extension took ([`Extension::hold`]).
    pub(crate) held: u32,
    /// The held shapes that waited for a place in the sorted queue, instances and shapes of the
    /// stream, and no flush of the frame came to it ([`Extension::held_sorted`]).
    pub(crate) held_sorted_lost: u64,
    /// The blended draws of the engine's path that waited for the flush of the sorted queue and
    /// found none in their picture: the next picture's start dropped them, and nothing drew
    /// them.
    pub(crate) draws_sorted_lost: u64,
    /// The places of the table's sorted blends that waited for the flush and found none in their
    /// picture: the next picture's start dropped them, and the table's blends of those instances
    /// were not drawn in that picture.
    pub(crate) places_sorted_lost: u64,
    /// The held shapes that blend in the engine's sorted queue and did not wait for a place in
    /// it: the extension did not ask for it, a shape record has no queue mark, or an instance
    /// comes after a flush in the middle of the frame. They draw at the end of the world
    /// scene.
    pub(crate) held_sorted_fallback: u64,
    pub(crate) texture_updates_lost: u32,
    pub(crate) lost_reasons: HashMap<String, u32>,
    pub(crate) textures_decoded: u32,
    pub(crate) texture_formats: HashMap<u32, u32>,
    pub(crate) missing_textures: u32,
    pub(crate) more_stages: u32,
    /// The most lights that a draw had.
    pub(crate) most_lights: u32,
    pub(crate) coordinate_work: u32,
}

pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// The texture stages of a draw: the most that the engine puts in one pass (Direct3D 8's limit;
/// the engine packs up to the adapter's `MaxSimultaneousTextures`).
pub(crate) const STAGES: usize = 8;

/// The stages that a draw's record holds. A draw with more stages has an overflow record
/// ([`LaterStages`]): so a draw of 6 stages or fewer writes and copies the record of 6.
pub(crate) const RECORD_STAGES: usize = 6;

const _: () = assert!(RECORD_STAGES <= STAGES && STAGES - RECORD_STAGES <= RECORD_STAGES);

/// The lights that the light buffer of a frame holds at first.
pub(crate) const LIGHTS_AT_FIRST: usize = 4096;

pub(crate) const BONES_AT_FIRST: usize = 4096;

pub(crate) const INSTANCES_AT_FIRST: usize = 4096;

/// An instance of a draw: its world matrix (read when the draw has the instanced bit of
/// `light_range[3]`) and the record of the draw in the records of the frame.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Instance {
    pub(crate) world: [f32; 16],
    pub(crate) record: [u32; 4],
}

impl Instance {
    /// The table's segment grew from `before` to `after` records, and the frame's records moved
    /// with its end: the instances that name them follow. A number under `before` names a slot of
    /// the table, which stays. Without this, a draw made earlier in the frame of a growth takes a
    /// record of the table.
    pub(crate) fn follow_segment(instances: &mut [Instance], before: usize, after: usize) {
        if before == after {
            return;
        }
        let moved = (after - before) as u32;
        for instance in instances.iter_mut().filter(|instance| instance.record[0] as usize >= before) {
            instance.record[0] += moved;
        }
    }
}

pub(crate) const INSTANCE_SIZE: usize = core::mem::size_of::<Instance>();

/// The size of a record of a draw: the part of [`DrawData`] before [`DrawData::later`], as the
/// shader's `array<Draw>` has it.
pub(crate) const RECORD_SIZE: usize = core::mem::offset_of!(DrawData, later);

const _: () = assert!(RECORD_SIZE + core::mem::size_of::<LaterStages>() == core::mem::size_of::<DrawData>());

const _: () = assert!(INSTANCE_SIZE == 80 && RECORD_SIZE % 16 == 0);

/// The most draw records in one binding. The index of a record goes from the vertex stage to
/// the fragment stage as a float (`StageOut` of shader.wgsl), and a float holds each whole
/// number below 2^24 exactly.
pub(crate) const MOST_RECORDS: usize = 1 << 24;

const _: () = assert!(MOST_RECORDS <= 1 << f32::MANTISSA_DIGITS);

pub(crate) const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

pub(crate) const RECORDS_AT_FIRST: usize = 4096;

/// The automatic room of the texture arrays (the extension's `texture_slots` 0): at most the
/// adapter's room. A larger room costs time in the bind groups of each frame.
pub(crate) const AUTO_TEXTURE_SLOTS: u32 = 16384;

/// The least room of the texture arrays (the renderer needs it to start).
pub(crate) const MIN_TEXTURE_SLOTS: u32 = 256;

/// The slots that the textures of the retained instances leave to the frame's own draws (the
/// UI, the sky, the particles, the actors): the pinned slots and the frame's share one room.
pub(crate) const FRAME_RESERVE: usize = 256;

pub(crate) const SAMPLER_CAP: u32 = 64;

/// The arguments of one indexed indirect draw, as `multi_draw_indexed_indirect` reads them: the
/// fields of [`wgpu::util::DrawIndexedIndirectArgs`], in its order. This type is `Pod`, so the
/// frame's list goes to the GPU in one cast; wgpu's type gives the bytes of one value only.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct IndirectArgs {
    pub(crate) index_count: u32,
    pub(crate) instance_count: u32,
    pub(crate) first_index: u32,
    pub(crate) base_vertex: i32,
    pub(crate) first_instance: u32,
}

pub(crate) const ARGS_SIZE: usize = core::mem::size_of::<wgpu::util::DrawIndexedIndirectArgs>();

const _: () = assert!(core::mem::size_of::<IndirectArgs>() == ARGS_SIZE);

/// The size of a buffer of the pools of the game's geometry.
pub(crate) const VERTEX_CHUNK: u64 = 64 << 20;

pub(crate) const INDEX_CHUNK: u64 = 16 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_shader_is_valid_wgsl() {
        let source = format!("{SCREEN_SHADER}{}", crate::request::store_wgsl());
        crate::assert_wgsl("screen draw", &source);
        crate::assert_entry_returns_through_the_store("screen draw", &source, "fs");
    }

    /// [`IndirectArgs`] has the fields of wgpu's indexed indirect arguments in their order: five
    /// different values give the same bytes (W771, verdict 1039 C1).
    #[test]
    fn the_indirect_args_have_the_bytes_of_wgpus_args() {
        let ours = IndirectArgs {
            index_count: 1,
            instance_count: 2,
            first_index: 3,
            base_vertex: -4,
            first_instance: 5,
        };
        let wgpus = wgpu::util::DrawIndexedIndirectArgs {
            index_count: 1,
            instance_count: 2,
            first_index: 3,
            base_vertex: -4,
            first_instance: 5,
        };
        assert_eq!(bytemuck::bytes_of(&ours), wgpus.as_bytes());
    }

    /// The world shader's `Draw` is the record that [`DrawData`] writes: the same size, and
    /// [`RECORD_STAGES`] stages and texture transforms. A change of the stage count of the record
    /// changes both.
    #[test]
    fn the_shaders_record_has_the_size_and_the_stages_of_draw_data() {
        use wgpu::naga::{ArraySize, TypeInner};
        let source = crate::request::world_shader_source(&crate::extension::extension_shaders(None));
        let module = crate::parse_wgsl("the world shader", &source);
        let draw = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Draw"))
            .map(|(_, ty)| ty)
            .expect("the world shader has the struct Draw");
        let TypeInner::Struct { members, span } = &draw.inner else {
            panic!("Draw is a struct");
        };
        assert_eq!(*span as usize, RECORD_SIZE);
        for name in ["stages", "texture_transforms"] {
            let member = members
                .iter()
                .find(|member| member.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("Draw has {name}"));
            let TypeInner::Array { size, .. } = module.types[member.ty].inner else {
                panic!("{name} is an array");
            };
            assert_eq!(
                size,
                ArraySize::Constant((RECORD_STAGES as u32).try_into().unwrap()),
                "{name}"
            );
        }
        assert_eq!(RECORD_SIZE, 1728, "the record of a draw of 6 stages");
    }

    /// A draw of more than [`RECORD_STAGES`] stages writes its record with the index of its
    /// overflow record, and the overflow record has its later stages first.
    #[test]
    fn the_overflow_record_holds_the_stages_after_the_records() {
        let mut data = DrawData::zeroed();
        data.counts[1] = STAGES as u32;
        for stage in 0..STAGES {
            data.stage_mut(stage).color = [stage as u32 + 1, 0, 0, 0];
            data.texture_transform_mut(stage)[0] = stage as f32 + 1.0;
        }
        assert!(data.overflows());
        assert_eq!(data.frame_record_count(), 2);
        let mut bytes = Vec::new();
        data.frame_records(&mut bytes);
        assert_eq!(bytes.len(), 2 * RECORD_SIZE);
        let read = |part: &[u8]| {
            let mut d = DrawData::zeroed();
            bytemuck::bytes_of_mut(&mut d)[..RECORD_SIZE].copy_from_slice(part);
            d
        };
        let (main, more) = (read(&bytes[..RECORD_SIZE]), read(&bytes[RECORD_SIZE..]));
        assert_eq!(main.stages[0].slots[3], 1, "the overflow record is the next");
        assert_eq!(data.with_overflow_at(3u32.wrapping_neg()).stages[0].slots[3], u32::MAX - 2);
        assert_eq!(main.stages[RECORD_STAGES - 1].color[0], RECORD_STAGES as u32);
        for later in 0..STAGES - RECORD_STAGES {
            assert_eq!(more.stages[later].color[0], (RECORD_STAGES + later) as u32 + 1);
            assert_eq!(more.texture_transforms[later][0], (RECORD_STAGES + later) as f32 + 1.0);
        }
        // The draw's own data keeps no index: a copy of it writes its own.
        assert_eq!(data.stages[0].slots[3], 0);
        data.counts[1] = RECORD_STAGES as u32;
        assert!(!data.overflows());
        let mut bytes = Vec::new();
        data.frame_records(&mut bytes);
        assert_eq!(bytes.len(), RECORD_SIZE, "a draw of 6 stages writes one record of 1728 bytes");
    }

    /// W125: the most of a frame keeps the frame with the most writes and the frame with the most
    /// time, also when they are not the same frame, and counts the frame in progress.
    #[test]
    fn the_most_writes_of_a_frame_are_kept() {
        // As the player does it: the end of frame N counts it (`frames` N + 1), then the start of
        // the next frame closes frame N.
        let mut counts = Counts::default();
        counts.frame_writes = 12;
        counts.frame_write_seconds = 0.001;
        counts.frames = 1;
        counts.close_write_frame();
        counts.frame_writes = 30;
        counts.frame_write_seconds = 0.0002;
        counts.frames = 2;
        counts.close_write_frame();
        assert_eq!((counts.frame_writes, counts.frame_write_seconds), (0, 0.0));
        assert_eq!(counts.write_frame_most(), ((30, 1), (0.001, 0)));
        // A tie keeps the first frame.
        counts.frame_writes = 30;
        counts.frames = 3;
        counts.close_write_frame();
        assert_eq!(counts.write_frame_most(), ((30, 1), (0.001, 0)));
        // The frame in progress is number `frames`.
        counts.frame_writes = 41;
        assert_eq!(counts.write_frame_most(), ((41, 3), (0.001, 0)));
    }

    fn instance(record: u32) -> Instance {
        Instance {
            world: [0.0; 16],
            record: [record, 7, 0, 0],
        }
    }

    /// The numbers of run 20261102-135610-hob-race-2: records 2048 and 2049 at the growth to 4096.
    #[test]
    fn the_records_of_the_frame_follow_the_segment() {
        let mut instances = [instance(0), instance(2047), instance(2048), instance(2049)];
        Instance::follow_segment(&mut instances, 2048, 4096);
        assert_eq!(instances.map(|i| i.record[0]), [0, 2047, 4096, 4097]);
        assert_eq!(instances[2].record[1], 7);
    }

    #[test]
    fn no_growth_moves_no_record() {
        let mut instances = [instance(2048), instance(9000)];
        Instance::follow_segment(&mut instances, 2048, 2048);
        assert_eq!(instances.map(|i| i.record[0]), [2048, 9000]);
    }
}
