//! The crate `nirender_wgpu`: the renderer of the records of the nirender plugin, on wgpu.
//!
//! The helper of MGE XE G7 (numidium.exe) has this crate as a part: it reads the ring that
//! the plugin writes in the game process and draws each frame into the window of the game,
//! and adds its own draws (the distant land, the shadows, the water, the post shaders)
//! through the [`Extension`] trait. The same crate is the program `nirender-host`, which
//! draws a capture file without the game, or the ring in a window of its own:
//!
//! ```text
//! nirender-host <capture file> <picture.png> [--backend vulkan|dx12] [--frame N] [--anisotropy N]
//! nirender-host --live <name of the shared memory> [--backend vulkan|dx12] [--frames N] [--shot picture.png]
//!               [--embed] [--window-shots]
//! ```
//!
//! The files, by concern:
//! - `extension.rs`: the [`Extension`] trait and the types a program that draws more sees.
//! - `data.rs`: the data of a draw as the shader sees it, the counts, the constants.
//! - `renderer.rs`: the methods of `Renderer` (the device, the pipelines, the textures, the
//!   buffers); `stream.rs`: the state of the stream between the records; `player/`: the
//!   methods of `Player` (`feed`, `items`, `draws`, `frame`, `report`); `replay.rs`: the kept
//!   world draws drawn again for an extension; `retained.rs`: the table of the plugin's
//!   instances; `engine/`: what the engine does, as pure functions; `lights.rs`, `material.rs`,
//!   `pool.rs`, `d3d.rs`, `gpu.rs`, `ticks.rs`, `switches.rs`, `overlay.rs`.
//! - `cli.rs`: the arguments and the replay of a capture file; `live.rs`: the live mode (the
//!   ring, the window); `picture.rs`: the pictures and their files; `tag.rs`: the record tags.
//!
//! This file keeps the structs of the renderer and of the player, the pass state, the kept
//! instances, and the scheduling on the cores.
//!
//! The capture comes from `nirender.capture` of the plugin (`src/capture.rs` there has the
//! format). The counts that the program prints at the end show what it does not do.

use std::collections::HashMap;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

pub mod debug_lines;
pub mod depth;
mod depth_merge;
mod gamma;
mod late_depth;
mod line_pass;
mod live;
mod load_watch;
mod multisample;
mod picture;
pub mod spot;
mod window_pass;
use picture::*;
mod checks;
mod cli;
use cli::*;
mod crash;
pub use crash::{hold_next_dump, rotate_log};
#[cfg(test)]
mod exit_drain_tests;
mod log_pipe;
mod watchdog;
mod wgpu_log;
pub use watchdog::LongStep;
mod tag;
// The one home of the stream format number, shared with the plugin crate (see the file).
// Public: the program that has this crate as a part reads the exit codes.
mod extension;
#[path = "../../src/stream_format.rs"]
pub mod stream_format;
// The one home of the record of the Lua shapes of the debug views, shared with the plugin
// crate (see the file). Public: the extension of mgeHost64 reads the record.
#[path = "../../src/debug_shapes_format.rs"]
pub mod debug_shapes_format;
pub use extension::*;
mod view_kind;
pub use view_kind::{Additions, ViewKey, ViewKind};

/// The build id of this crate: its name, its version and its commit (`build.rs` puts the
/// commit into BUILD_COMMIT), for the first line of the log and the message of a refused
/// stream.
pub const BUILD_ID: &str = concat!("nirender-host v", env!("CARGO_PKG_VERSION"), " ", env!("BUILD_COMMIT"));
mod replay;
pub use replay::*;
mod data;
pub use data::*;
mod made_levels;
mod renderer;
use renderer::*;
mod stream;
pub use cli::{run, run_with};
use stream::*;

mod d3d;
use d3d::{
    address, attributes, color, compare, decode_dxt, expands, filter, gpu_pixels, known, stencil_operation, texture_format,
    INPUT_FORMATS,
};
pub use d3d::{d3d_compare, d3d_stencil_operation};
mod bound;
mod light_keys;
mod lights;
mod sky_read;
use influences::FVF_INFLUENCES;
use lights::{light_buffer, storage_buffer, Clusters, ExtensionLights};
pub use sky_read::SkyMapFilter;
pub mod switches;
use switches::switches;
mod engine;
mod particle_quads;
mod player;
use engine::{plan, scene};
mod retained;
mod scene_clamp;
mod t4_count;
mod table_order;
/// The cull planes of a view, relative to its camera (for the views of an extension too).
pub use retained::view_planes;
pub use table_order::TableOrder;
mod request;
mod stage_groups;
mod stage_shaders;
/// The request of the GPU and what a check of a shader without a GPU takes from it (the
/// helper of MGE XE, `shader_check` of mgeHost64), and the exit code of a refusal.
pub use request::{
    fixed_limits, keeps_above_1_constant, required_features, required_features_of, store_keeping_wgsl, store_wgsl,
    tier_c_shader_source, world_shader_source, world_variant_source, Refusal, TextureTier, ARRAY_SAMPLERS, ARRAY_TEXTURES,
    KEEPS_ABOVE_1, SAMPLED_TEXTURES,
};
use stage_groups::{StageGroups, StageKey};
pub use stage_shaders::stage_rewrite_refusals;
mod effect_turn;
mod morph;
pub mod stamps;
mod uv_animation;
mod view_times;
use retained::{
    effect_entry_buffer, light_data, light_index_buffer, retained_light_buffer, scene_buffer, PinnedTexture, RetainedSet,
    SceneData, EFFECT_ENTRIES_AT_FIRST, INSTANCE_BLOCK, LIGHT_INDEXES_AT_FIRST, RETAINED_AT_FIRST, RETAINED_BONES_AT_FIRST,
    RETAINED_LIGHTS_AT_FIRST, SCENE_SIZE,
};

/// The wgpu of this crate, for a program that draws with it through [`Extension`].
pub use wgpu;

/// The facts of the world scene of the game at a moment, for a call of the extension.
#[derive(Clone, Copy)]
struct WorldFacts {
    target_size: (u32, u32),
    view: [f32; 16],
    projection: [f32; 16],
    interior: bool,
    like_exterior: bool,
    wireframe: bool,
    fog_on: bool,
    fog_color: [f32; 4],
    fog_start: f32,
    fog_end: f32,
    sun: Option<([f32; 3], [f32; 3], [f32; 3])>,
    ambient: [f32; 3],
    /// The exact position of the camera, when the scene of the world is relative to it.
    origin: Option<[f64; 3]>,
    /// The frustum of the scene's camera: left, right, top, bottom, near, far (the scene
    /// record).
    frustum: [f32; 6],
    /// The ambient light and the fog of the scene's `RETAINED_SCENE` record, taken in the
    /// scene: the items run at the frame's end, after the records of later scenes.
    values: Option<(u32, Option<[u32; 4]>)>,
    /// The samples for each pixel of the targets of the frame ([`Renderer::samples`]).
    samples: u32,
    /// The colour target of the scene's pass ([`PipelineKey::target`]) and its format
    /// ([`Renderer::pass_format`]).
    target: u32,
    target_format: wgpu::TextureFormat,
    /// The format of the depth of the frame ([`Renderer::depth_format`]).
    depth_format: wgpu::TextureFormat,
    /// The number of the frame ([`SceneView::frame`]).
    frame: u64,
    /// The session's tone mode ([`SceneView::tone_at_end`]; [`Renderer`]'s `tone_at_end`).
    tone_at_end: bool,
    /// The view of the call ([`SceneView::view_key`]).
    view_key: ViewKey,
    /// The main view has a root of its own (a mod's subject on the world camera): the shapes of
    /// its scene draw in its view group, and the table's main view draws none at the start of
    /// the world. See [`plan::Plan::main_other_root`].
    own_root: bool,
}

/// The position of the camera: the exact origin of the scene, else the one of `view`.
fn camera_place(origin: Option<[f64; 3]>, view: &[f32; 16]) -> [f64; 3] {
    origin.unwrap_or_else(|| eye_of_view(view))
}

/// The position of the camera of a view matrix of Direct3D: minus its translation times its
/// transposed rotation. Only for a stream without the camera's origin.
fn eye_of_view(view: &[f32; 16]) -> [f64; 3] {
    let v = view.map(f64::from);
    core::array::from_fn(|i| -(v[12] * v[i * 4] + v[13] * v[i * 4 + 1] + v[14] * v[i * 4 + 2]))
}

impl WorldFacts {
    /// The position of the camera ([`camera_place`]).
    fn eye(&self) -> [f64; 3] {
        camera_place(self.origin, &self.view)
    }

    /// The near and far planes of the camera, from its frustum.
    fn depth_range(&self) -> [f32; 2] {
        [self.frustum[4], self.frustum[5]]
    }

    fn view<'a>(&self, device: &'a wgpu::Device, queue: &'a wgpu::Queue, commands: &'a FrameCommands) -> SceneView<'a> {
        SceneView {
            device,
            queue,
            commands,
            target_format: self.target_format,
            depth_format: self.depth_format,
            target_size: self.target_size,
            frame: self.frame,
            view_key: self.view_key,
            samples: self.samples,
            tone_at_end: self.tone_at_end,
            view: self.view,
            projection: self.projection,
            eye: self.eye(),
            interior: self.interior,
            like_exterior: self.like_exterior,
            wireframe: self.wireframe,
            fog_on: self.fog_on,
            fog_color: self.fog_color,
            fog_start: self.fog_start,
            fog_end: self.fog_end,
            sun_direction: self.sun.map(|sun| sun.0),
            sun_color: self.sun.map_or([0.0; 3], |sun| sun.1),
            sun_ambient: self.sun.map_or([0.0; 3], |sun| sun.2),
            ambient: self.ambient,
            picture: None,
            depth: None,
            before_depth: None,
            lights: None,
        }
    }
}

/// The groups 0 to 2 (frame, samplers, textures) that a pass has now: a draw sets a group only
/// when it changes. Anything else that can set groups in the pass (a new pass, an extension, a
/// screen draw) forgets them. Group 3, the slot of the draw, has a dynamic offset and is set
/// for each draw.
#[derive(Default)]
struct BoundGroups([Option<Rc<wgpu::BindGroup>>; 3]);

impl BoundGroups {
    fn set(&mut self, pass: &mut wgpu::RenderPass<'static>, index: u32, group: &Rc<wgpu::BindGroup>) {
        let slot = &mut self.0[index as usize];
        if slot.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, group)) {
            return;
        }
        let offsets: &[u32] = if index == 0 { &[0] } else { &[] };
        pass.set_bind_group(index, &**group, offsets);
        *slot = Some(group.clone());
    }

    fn forget(&mut self) {
        *self = Self::default();
    }

    /// Whether this group is the one bound at the index ([`None`]: no group is wanted).
    fn is(&self, index: u32, group: Option<&Rc<wgpu::BindGroup>>) -> bool {
        match (self.0[index as usize].as_ref(), group) {
            (Some(bound), Some(group)) => Rc::ptr_eq(bound, group),
            (None, None) => true,
            _ => false,
        }
    }
}

/// A pass on the game's targets that was asked for and has not begun: it begins at the first
/// draw into it (`Player::begin_pass`). Its clears carry into the next pass on the same
/// targets, or it begins and ends with no draw to do them (`Player::close_pass`).
struct PendingPass {
    color: Rc<wgpu::TextureView>,
    depth: Rc<wgpu::TextureView>,
    resolve: Option<Rc<wgpu::TextureView>>,
    clear_color: Option<wgpu::Color>,
    clear_depth: Option<f32>,
    clear_stencil: Option<u32>,
    /// The reason of the last ask for the pass, for the census.
    reason: gpu::PassReason,
}

impl PendingPass {
    fn clears(&self) -> bool {
        self.clear_color.is_some() || self.clear_depth.is_some() || self.clear_stencil.is_some()
    }
}

/// A draw with its vertices in the record, ready for the pass.
struct ScreenDraw {
    /// The handle of the texture it samples.
    texture: u32,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    buffer: wgpu::Buffer,
    vertices: u32,
}

/// The copies of the colour and the depth of a picture of one size, for the post chain of a
/// picture ([`Extension::view_post`]). A copy is written and read inside one frame's commands,
/// in their order, so pictures of one size share the pair.
struct PostCopy {
    size: (u32, u32),
    picture: wgpu::Texture,
    depth: wgpu::Texture,
}

/// The pairs of copies that the player keeps, at least: the cache has a pair for each place of
/// the full tier when the player allows more places than this.
const POST_COPIES_KEPT: usize = 4;

/// What a frame has, in its order. `feed` collects the items and `run_items` does them.
enum Item {
    /// The game draws into this rendered texture, or into the back buffer.
    Target(Option<u32>),
    Clear(Option<wgpu::Color>, Option<f32>, Option<u32>),
    Viewport(([f32; 4], [f32; 2])),
    Draw(Rc<Draw>),
    Screen(ScreenDraw),
    WorldStart(Box<WorldFacts>),
    /// The parts of the full tier in a view of its own, at the start of its world: the facts of
    /// the view and the parts to draw ([`Extension::view_before_world`]).
    TierStart(Box<WorldFacts>, Additions),
    /// The grass of the full tier in a view of its own, at the end of its world
    /// ([`Extension::view_after_world`]).
    TierEnd(Box<WorldFacts>, Additions),
    /// The post chain of a picture with the option `shaders`, at the end of its scene, after
    /// [`Item::TierEnd`] ([`Extension::view_post`]).
    TierPost(Box<WorldFacts>, Additions),
    /// The table's main view draws, with no start of the world (see [`plan::Step::MainView`]).
    MainView(Box<WorldFacts>),
    WorldEnd(Box<WorldFacts>),
    /// The sorted blends of the retained table and the blends of the engine's path that
    /// waited for this item: the generation names the item within the frame.
    SortedBlends(u32),
    /// A run of places in a view of its own ([`engine::views`]): the group and the run.
    ViewPlaces(usize, usize),
    /// The places of a view of its own in the flush of the engine's queue: the group.
    ViewSorted(usize),
    /// The extension draws in place of the draws of this class. The number of world draws
    /// before this item: those after it are not in the picture yet.
    Replace(u32, Box<WorldFacts>, usize),
    /// The post-processing of the extension, after the world views.
    Post(Box<WorldFacts>),
    /// The depth of the first-person scene goes into the depth of the world for the
    /// post-processing, with the projection of the first person.
    FirstPersonDepth([f32; 16]),
    /// The depth after the shadow casters' scene, with the actors the engine shadows in it,
    /// becomes the copy of the world depth that the post-processing reads.
    ShadowCastersDepth,
    /// A held shape that the extension draws in its place in the order of the game
    /// ([`Extension::draw_held_in_place`]), with the facts of the world there.
    HeldHere(Box<HeldDraw>, Box<WorldFacts>),
}

use bytemuck::{Pod, Zeroable};

/// The records of an instance, in frames of the player: its first and its last, and the name
/// of its shape.
struct InstanceMade {
    first_frame: u32,
    last_frame: u32,
    name: Box<str>,
}

/// A retained instance of the plugin ([`tag::INSTANCE`]): the helper draws it from this at
/// each `INSTANCE_DRAW` record, as it draws a shape record.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Retained {
    class: u32,
    flags: u32,
    geometry: u32,
    material: u32,
    /// The rows 0 to 2 of the world matrix.
    rotation: [f32; 12],
    /// The exact translation, for a relative draw: the helper subtracts the origin of the
    /// scene. The stored one of the engine is the translation of a draw that is not.
    exact: [f64; 3],
    stored: [f32; 3],
    colours: [f32; 14],
    /// The world bound of the shape: the centre and the radius.
    bound: [f32; 4],
}

/// Bit 32 of `light_range[3]`: the draw may take the point lights of the world in the
/// cluster of its pixel (`MGE_XE_LIGHTS=world`, `world_lights_here` in the shader). A lit
/// draw of the world of the stream and a retained slot with lights have it.
pub(crate) const WORLD_LIGHTS_BIT: u32 = 32;

/// Bit 128 of `light_range[3]`, with [`WORLD_LIGHTS_BIT`]: the draw is in the world's own space
/// ([`lights::DrawSpace::World`]), so the world's lights take the origin of the retained set
/// (`clusters.origin`, `world_light` in the shader) in place of the translation to the camera.
pub(crate) const WORLD_SPACE_LIGHTS_BIT: u32 = 128;

/// Bit 128 of `counts.w`, set by the extension in its shade: it lights the draw for each pixel.
/// Without it the vertex stage lights the draw with the draw's own list (shader.wgsl, the
/// vertex stage), and a draw of the world keeps its own lights in that list and adds the
/// world's point lights that reach it ([`lights::world_lights_in_reach`]), but not a draw with
/// [`DrawLights::OwnOnly`].
pub(crate) const PER_PIXEL_BIT: u32 = 128;

/// Bit 32768 of `counts.w`, set by this crate: a lit draw with no lights, none of its own, none
/// from the clusters and none of the world (the module `light_keys`). A fact of the stage key
/// (the module `stage_shaders`): the shader of the extension leaves out its light loop, the lookup of
/// the clusters and the lights of the world for such a draw. The colour does not change.
pub const NO_LIGHTS_BIT: u32 = 1 << 15;

/// Bit 1024 of `counts.w`, set by this crate: a draw of the clouds of the sky
/// (MGE_LINK_CLASS_SKY_CLOUDS) whose colour comes from `extension_clouds_color`, when the
/// frame has sky values and the extension says that it has the function
/// ([`FrameParameters::clouds`]). The fragment stage gives the function's colour and alpha
/// after the draw's alpha test, with no shade, no texture stages and no finish; the vertex
/// stage gives it the direction from the camera, as for the sky dome. A fact of the stage key:
/// no other draw's shader has the function's code.
pub const CLOUDS_HOOK_BIT: u32 = 1 << 10;

/// Bit 2048 of `counts.w`, set by this crate: a draw of the quads of a particle system whose
/// colour goes through `extension_particle_color`, when the extension says for the frame that it
/// has the function ([`FrameParameters::particles`]; before the frame's answers, the last
/// frame's). The fragment stage calls the function after
/// the texture stages and before the draw's alpha test; the fog, the finish and the draw's state
/// stay as they are. A fact of the stage key: no other draw's shader has the function's code.
pub const PARTICLE_HOOK_BIT: u32 = 1 << 11;

/// Bit 8192 of `counts.w`, set by this crate: stage 0 reads a BILERP map of the sky with its own
/// read of W632's `graphics.sky_map_filter` ([`SkyMapFilter`]): the area read, or a bias of the
/// level for a replay arm (`sky_map_read` in `shader.wgsl`; the code of the read is in stage 0's
/// `alpha.w`, the bias in its `luminance.z`). A fact of the stage key: no other draw's shader has
/// the read's code. A line of the stage pipeline list from before W632 has the bit clear, which
/// is the same pipeline as before.
pub const AREA_READ_BIT: u32 = 1 << 13;

/// Bit 4096 of `counts.w`, set by this crate only with the switch `MGE_XE_PBR` (W755): stage 0
/// of a lit draw multiplies (MODULATE) the texture by the light, and that texture has a spec map
/// (`tag::TEXTURE_COMPANIONS`). The record's `pbr` names the slots of the maps
/// ([`crate::data::DrawData::pbr`]). The fragment stage reads the maps before its branches
/// (`pbr_read` in `shader.wgsl`), and the extension's shade lights the draw with them when it
/// also lights it for each pixel (`draw_pbr`). A fact of the stage key: no other draw's shader
/// reads the maps.
pub const PBR_BIT: u32 = 1 << 12;

/// Bit 4 of `pbr.z` of a draw with [`PBR_BIT`]: the draw has a normal map in `pbr.x`. Bits 1 and 2
/// are the plugin's flags: 1 the normal map has a height in its alpha, 2 the spec map is a PBR map.
pub const PBR_NORMAL: u32 = 4;

/// Bit 8 of `pbr.z` of a draw with [`PBR_BIT`]: the green of the normal map points the other way
/// (the switch `MGE_XE_PBR_GREEN_FLIP=1`, for the test of the sign, W755 T5).
pub const PBR_GREEN_FLIP: u32 = 8;

/// A line of WGSL that an extension puts into its text only for W317's test of a core mod that
/// fails in the driver: each world pipeline of a text with it names a fragment entry point that
/// the module lacks, so the pipeline fails with an error of the device, after naga.
pub const CORE_MOD_FAULT_PLANT: &str = "// core mod fault plant: each world pipeline of this text fails (W317)";

/// `MGE_XE_CORE_MOD_FAULT=world key` (W317's test): the pipeline of the first world key fails
/// whatever the world shader's text, as a fault of the driver that is no core mod's would. The
/// probe with the built-in text then fails too, and no core mod is dropped.
pub(crate) fn world_key_fault() -> bool {
    std::env::var("MGE_XE_CORE_MOD_FAULT").is_ok_and(|plant| plant.trim() == "world key")
}

/// The lines `early world draws: ...` of a run: one for each scene whose world draws reached the
/// target before its world began, for the first ones only.
pub(crate) const EARLY_DRAW_LINES: u64 = 16;

/// Bit 64 of `light_range[3]` for a pass that adds to the picture ([`adds_to_picture`]): the
/// fog makes the draw darker and adds no fog colour (`fogged` in the shader).
pub(crate) const ADDS_BIT: u32 = 64;

/// The blend of a pass (on, the source factor, the destination factor, as Direct3D 8 numbers
/// them) adds to the picture: the blend is on and one of the two factors is D3DBLEND_ONE (2).
/// This is the test of MGE XE's Direct3D 9 FFE (`ffeshader.cpp`) for its fog toward black.
pub fn adds_to_picture(blend: [u32; 3]) -> bool {
    blend[0] != 0 && (blend[1] == 2 || blend[2] == 2)
}

/// [`ADDS_BIT`] for a pass with this blend, or 0.
pub(crate) fn adds_bit(blend: [u32; 3]) -> u32 {
    if adds_to_picture(blend) {
        ADDS_BIT
    } else {
        0
    }
}

/// Bit 256 of `light_range[3]`: a draw of the sky, of any of its classes
/// ([`engine::scene::sky_class`]), with or without the sky values of the extension. The fog
/// view (`VIEW_FOG` in the shader) gives it the sky's colour: the sky takes no fog of the draws.
pub(crate) const SKY_DRAW_BIT: u32 = 256;

/// [`SKY_DRAW_BIT`] for a draw of an object of this class (MGE_LINK_CLASS_*), or 0.
pub(crate) fn sky_draw_bit(class: u32) -> u32 {
    if engine::scene::sky_class(class) {
        SKY_DRAW_BIT
    } else {
        0
    }
}

/// Bit 512 of `light_range[3]`: a draw with a stencil test that can fail (the test on, its
/// function not D3DCMP_ALWAYS). In the game this is the dark overlay of the stencil shadows:
/// `ShadowManager::render` 0x4352A0 draws the volumes with the function ALWAYS, then the
/// overlay with "not equal 0", and is the only writer of the stencil. The fog view leaves the
/// pixels of such a draw as they are.
pub(crate) const STENCIL_TEST_BIT: u32 = 512;

/// [`STENCIL_TEST_BIT`] for a draw with this stencil state (on, function, reference, mask,
/// fail, depth fail, pass; `material::Derived::stencil`), or 0.
pub(crate) fn stencil_test_bit(stencil: [u32; 7]) -> u32 {
    const ALWAYS: u32 = 8;
    if stencil[0] != 0 && stencil[1] != ALWAYS {
        STENCIL_TEST_BIT
    } else {
        0
    }
}

/// Bit 16 of `light_range[3]` for a material with flat shading (NiShadeProperty off): the
/// shader takes the lit colour and the normal of the first vertex of each triangle, as
/// Direct3D 8 does. The plugin sends the shade of a shape only with
/// `nirender.nifShading(true)` (off by default).
pub(crate) fn flat_shading_bit(derived: &material::Derived) -> u32 {
    if derived.shade == 1 {
        16
    } else {
        0
    }
}

/// The size of a light of a shape draw: its key, then the `D3DLIGHT8` of 26 words.
const STATE_LIGHT_SIZE: usize = 108;

/// The words of the stage of a texture effect in a shape record: the coordinate index with
/// its generation, the transform flags, the texture matrix.
const EFFECT_STAGE_WORDS: usize = 18;

/// One stage of a pass of a shape draw, as the texture pass of the game sets it.
#[derive(Clone, Copy)]
struct PassStage {
    /// Operation, argument 1, argument 2 (Direct3D values). The operation 1 (disable) ends
    /// the stages of the pass.
    color: [u32; 3],
    alpha: [u32; 3],
    /// The coordinate index with its generation in the high word, and the transform flags.
    coordinate: u32,
    transform: u32,
    /// The four values of the bump matrix, then the luminance scale and offset.
    bump: [f32; 6],
    texture: u32,
    /// Address U, address V, the magnify, minify and mip filters.
    sampler: [u32; 5],
    texture_transform: [f32; 16],
}

/// The state of one pass of a shape draw, from the derived state of its material: what the
/// pipeline of the game sets for the pass, and the shape is the same for each pass.
#[derive(Clone)]
struct Pass {
    /// Blend on, source, destination.
    blend: [u32; 3],
    stages: [PassStage; 8],
    /// The alpha test in place of that of the material (on, function, reference), and the
    /// colour channels that the draw writes (D3DCOLORWRITEENABLE: red 1, green 2, blue 4,
    /// alpha 8): for the draws of the Code Patch into the picture of the character.
    alpha_test: Option<[u32; 3]>,
    color_write: u32,
    /// The read of stage 0 when it has a sky BILERP map with a read of its own (the bias or the
    /// area read of [`SkyMapFilter`]): the record gets [`AREA_READ_BIT`] (`Stream::draw_data`).
    first_read: Option<SkyMapFilter>,
}

impl Pass {
    /// `effects` is the stages of the environment map and of the fog map from the shape
    /// record (the texture pass of the game makes them from the effect and the camera of
    /// the frame); without them a stage of an effect gets the generation of its kind and no
    /// transform. `sky` is the filter of a draw of the sky ([`Renderer::sky_filter`]), None for
    /// another draw: its BILERP maps read as the filter says ([`sky_read::of_stage`]).
    fn new(
        d: &material::Derived,
        pass: usize,
        m: &material::Material,
        textures: &FxHashMap<u32, Rc<wgpu::TextureView>>,
        made_textures: &FxHashMap<u32, (made_levels::Block, made_levels::Role)>,
        effects: Option<&[[u32; EFFECT_STAGE_WORDS]; 2]>,
        sky: Option<SkyMapFilter>,
    ) -> Pass {
        const NONE: PassStage = PassStage {
            color: [1, 0, 0],
            alpha: [1, 0, 0],
            coordinate: 0,
            transform: 0,
            bump: [0.0; 6],
            texture: 0,
            sampler: [0; 5],
            texture_transform: [0.0; 16],
        };
        // D3DBLEND_ONE is 2 and D3DBLEND_ZERO is 1: the blend of a pass that does not blend.
        let blend = d.blends.get(pass).copied().unwrap_or([0; 3]);
        let blend = if blend[0] != 0 { [1, blend[1], blend[2]] } else { [0, 2, 1] };
        let mut stages = [NONE; 8];
        let mut first_read = None;
        for (index, (stage, st)) in stages.iter_mut().zip(&d.passes[pass]).enumerate() {
            let effect = effects
                .and_then(|e| match st.source {
                    8 => Some(&e[0]),
                    9 => Some(&e[1]),
                    _ => None,
                })
                .filter(|words| words[0] != 0);
            let (coordinate, transform, texture_transform) = match effect {
                Some(words) => (words[0], words[1], core::array::from_fn(|k| f32::from_bits(words[2 + k]))),
                None => {
                    // D3DTSS_TCI_CAMERASPACEREFLECTIONVECTOR for the environment map and
                    // D3DTSS_TCI_CAMERASPACEPOSITION for the fog map.
                    let generated = match st.source {
                        8 => 0x30000,
                        9 => 0x20000,
                        _ => 0,
                    };
                    (st.set | generated, 0, [0.0; 16])
                }
            };
            let (clamp, filter) = match st.source {
                8 => (m.environment.clamp, m.environment.filter),
                9 => (m.fog_map.clamp, m.fog_map.filter),
                10 => (3, 1),
                source => (m.map_of_source(source).clamp, m.map_of_source(source).filter),
            };
            let mut sampler = material::sampler_states(clamp, filter);
            let read = sky_read::of_stage(sky, filter, index);
            if let Some(view) = textures.get(&st.texture) {
                let made = made_textures.contains_key(&st.texture);
                sky_read::level_filter(&mut sampler, view.texture().mip_level_count(), made, read);
            }
            if index == 0 && st.texture != 0 {
                first_read = read.filter(|read| read.code() != 0);
            }
            *stage = PassStage {
                color: st.color,
                alpha: st.alpha,
                coordinate,
                transform,
                // The stage of the bump map has the values of the material.
                bump: if st.source == 5 {
                    m.stage_bump()
                } else {
                    [0.5, 0.0, 0.0, 0.5, 1.0, 0.0]
                },
                texture: st.texture,
                sampler,
                texture_transform,
            };
        }
        // A pass after the first has the alpha test of its template, not that of the material.
        let alpha_test = if pass > 0 { d.alpha_tests.get(pass).copied() } else { None };
        Pass {
            blend,
            stages,
            alpha_test,
            color_write: 15,
            first_read,
        }
    }

    /// The draws of the Morrowind Code Patch for this pass into the picture of the character
    /// of the inventory (`patchDrawIndexedPrimitive`; see `shape_stream::code_patch_picture`
    /// of the plugin). A pass that does not blend is drawn as it is. A pass that blends is
    /// drawn with the alpha of the texture: the alpha test "greater than 0" (D3DCMP_GREATER
    /// is 5), the blend SRCALPHA and INVSRCALPHA (5 and 6), and the alpha of stage 0 from
    /// its first argument (D3DTOP_SELECTARG1 is 2). Then, for a material with an alpha that
    /// is not 1, it is drawn into the alpha channel only, with the blend ONE and ZERO (2
    /// and 1) and the alpha of stage 0 modulated (D3DTOP_MODULATE is 4): the alpha of the
    /// picture gets the number of the equipment slot, which the game put into the material.
    fn code_patch_picture(&self, material_alpha: f32) -> (Pass, Option<Pass>) {
        if self.blend[0] == 0 {
            return (self.clone(), None);
        }
        let draw = |blend: [u32; 3], alpha_operation: u32, color_write: u32| {
            let mut pass = self.clone();
            pass.blend = blend;
            pass.stages[0].alpha[0] = alpha_operation;
            pass.alpha_test = Some([1, 5, 0]);
            pass.color_write = color_write;
            pass
        };
        (draw([1, 5, 6], 2, 15), (material_alpha != 1.0).then(|| draw([1, 2, 1], 4, 8)))
    }
}

pub mod gpu;
mod influences;
pub mod material;
pub mod objects;
mod overlay;
pub mod pass_report;
mod pool;
pub mod ranges;
mod tangents;
mod ticks;

/// The scheduling of this program on Windows. The thread of the frames goes to the cores of
/// the highest efficiency class, and the process out of the power throttling of a background
/// process. A
/// processor with one class of cores gets no change of its cores. The priority of the
/// process stays as it is. `MGE_XE_CORES=0` leaves the scheduler alone.
#[cfg(windows)]
mod cores {
    #[repr(C)]
    struct CpuSetInformation {
        size: u32,
        kind: u32,
        id: u32,
        group: u16,
        logical_processor_index: u8,
        core_index: u8,
        last_level_cache_index: u8,
        numa_node_index: u8,
        efficiency_class: u8,
        all_flags: u8,
        reserved: u32,
        allocation_tag: u64,
    }
    #[repr(C)]
    struct PowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetCurrentThread() -> isize;
        fn SetProcessInformation(process: isize, class: u32, information: *const core::ffi::c_void, size: u32) -> i32;
        fn GetSystemCpuSetInformation(
            information: *mut CpuSetInformation,
            length: u32,
            returned: *mut u32,
            process: isize,
            flags: u32,
        ) -> i32;
        fn SetThreadSelectedCpuSets(thread: isize, ids: *const u32, count: u32) -> i32;
    }
    const PROCESS_POWER_THROTTLING: u32 = 4;
    const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 1;

    /// Returns one line for the log with what was done.
    pub fn prefer_performance_cores() -> String {
        if crate::switches().cores_to_scheduler {
            return "cores: left to the scheduler (MGE_XE_CORES=0)".into();
        }
        // SAFETY: calls of the Windows API with valid arguments; the buffer is sized by the
        // first call.
        unsafe {
            let process = GetCurrentProcess();
            let state = PowerThrottlingState {
                version: 1,
                control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                state_mask: 0,
            };
            let throttling = SetProcessInformation(
                process,
                PROCESS_POWER_THROTTLING,
                &state as *const _ as *const core::ffi::c_void,
                core::mem::size_of::<PowerThrottlingState>() as u32,
            ) != 0;
            let mut needed = 0u32;
            GetSystemCpuSetInformation(core::ptr::null_mut(), 0, &mut needed, process, 0);
            let count = needed as usize / core::mem::size_of::<CpuSetInformation>();
            let mut sets: Vec<CpuSetInformation> = Vec::with_capacity(count.max(1));
            let got = GetSystemCpuSetInformation(sets.as_mut_ptr(), needed, &mut needed, process, 0) != 0;
            if got {
                sets.set_len(needed as usize / core::mem::size_of::<CpuSetInformation>());
            }
            let best = sets.iter().map(|s| s.efficiency_class).max().unwrap_or(0);
            let classes = sets.iter().map(|s| s.efficiency_class).min().unwrap_or(0) != best;
            let ids: Vec<u32> = sets.iter().filter(|s| s.efficiency_class == best).map(|s| s.id).collect();
            let pinned = classes
                && !ids.is_empty()
                && SetThreadSelectedCpuSets(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) != 0;
            format!(
                "cores: {} of {} logical processors in the highest efficiency class{}; power throttling off {}",
                ids.len(),
                sets.len(),
                if pinned {
                    ", the thread of the frames on them"
                } else if classes {
                    ", not pinned"
                } else {
                    ", one class, not pinned"
                },
                if throttling { "set" } else { "not set" }
            )
        }
    }
}
#[cfg(not(windows))]
mod cores {
    pub fn prefer_performance_cores() -> String {
        "cores: left to the scheduler".into()
    }
}

/// The small group of the texture arrays and the slot of each texture of the frame in it
/// (`Renderer::small_array_group`).
type SmallArrays = (Rc<wgpu::BindGroup>, Rc<FxHashMap<u32, u32>>);

struct Renderer {
    device: Rc<wgpu::Device>,
    /// The format of the scene: the back buffer, the targets of the frame and the picture
    /// copies. The game and extension pipelines draw into it.
    scene_format: wgpu::TextureFormat,
    /// The format of the output: the window's picture and the replay's pictures.
    output_format: wgpu::TextureFormat,
    /// The 8-bit format of what the game reads as bytes: the game's render textures and its
    /// pixel copies and reads.
    texture_format: wgpu::TextureFormat,
    /// The present modes of the window.
    present_modes: Vec<wgpu::PresentMode>,
    /// The anisotropic filter that MGE XE forces, for a comparison with its picture. 1 for the
    /// filters that the game asks for.
    anisotropy: u16,
    /// How the draws of the sky read their BILERP maps ([`Renderer::sky_filter`]; W632), from the
    /// extension's settings (`graphics.sky_map_filter`) or the replay's `--sky-map-filter`.
    sky_map_filter: SkyMapFilter,
    /// The extension tones the scene at the end of the frame ([`Extension::tone_at_end`], W766
    /// commit 6): a constant of the session, set once where the extension joins the player. Every
    /// [`SceneView`] carries it, and the clamp of the scene is off with it.
    tone_at_end: bool,
    /// The samples for each pixel of the targets of the frame ([`Extension::samples`], cut to
    /// what the adapter has), and the pipelines of the resolves with more than one.
    samples: u32,
    /// The format of the depth of the frame: `Depth32FloatStencil8` when the adapter has it (the
    /// one depth of the world view, notes/depth/design.md), else `Depth24PlusStencil8`. The
    /// stencil is the engine's (its stencil shadows).
    depth_format: wgpu::TextureFormat,
    multisample: Option<multisample::Multisample>,
    /// The pipeline that merges the depth of the first person into the depth of the world,
    /// made at its first use.
    depth_merge: Option<depth_merge::DepthMerge>,
    /// The line pass of the debug views, made at the first frame with a segment.
    line_pass: Option<line_pass::LinePass>,
    /// The segments of the frame's line pass, kept between frames for its room.
    line_list: debug_lines::LineList,
    /// The lights that the line source `lights` drew in the last frame: with an end, with no
    /// end (`RetainedSet::world_light_lines`).
    light_lines: [u32; 2],
    /// The spheres that the line source `bounds` drew in the last frame, and the instances that
    /// the main view drew (`RetainedSet::bound_lines`).
    bound_lines: [u32; 2],
    queue: wgpu::Queue,
    shader: wgpu::ShaderModule,
    /// Where the world shader's text stands: the text of a core mod that fails in the driver
    /// gives way to another (W317).
    world: renderer::WorldShader,
    /// The records of the draws of the frame ([`DrawData`] each; `draws` in the shader): the
    /// buffer and its room, the data of the records made so far, how many of them are on
    /// the GPU, and the copies made while the frame draws (`record_now`), which take the
    /// room from its end, so that the records of the frame can grow between the parts of a
    /// frame.
    record_buffer: Rc<wgpu::Buffer>,
    record_capacity: usize,
    /// The most records the buffer may hold: the device's limit of a storage binding.
    record_limit: usize,
    record_staging: Vec<u8>,
    record_count: usize,
    record_written: usize,
    record_extras: usize,
    /// The most bytes of records that a frame needed since the last memory report, before the
    /// cut to `record_limit` (`upload_records`).
    record_peak: gpu::Peak,
    /// The instances of the frame on the GPU (`upload_instances`), and the copies made while
    /// the frame draws (`append_instances`), from the end of the room.
    instance_len: usize,
    instance_extras: usize,
    /// `MGE_XE_RUNS_DUMP=1`: a line for each draw of a pass, for a study of the runs.
    runs_dump: bool,
    /// The draws of a run (one pipeline, one stencil reference, the buffers of one chunk) as
    /// one indirect call. `MGE_XE_INDIRECT=0` draws them one by
    /// one. The buffer of the arguments of the frame's draws, its room (arguments), and how
    /// many arguments are on the GPU.
    indirect: bool,
    indirect_buffer: Rc<wgpu::Buffer>,
    indirect_capacity: usize,
    indirect_written: usize,
    /// The lights of all draws of the frame, and the number of them that the buffer holds.
    light_buffer: wgpu::Buffer,
    light_capacity: usize,
    /// The buffers of the retained instances (`retained.rs`): the light indexes, their
    /// lights, the scenes of the views; the values of the world's scene; the scene slots
    /// used in the frame. The segments of the retained records and instances at the start
    /// of the record and instance buffers, and the generation of each buffer (a new buffer
    /// gets the segment again).
    light_index_buffer: wgpu::Buffer,
    light_index_capacity: usize,
    retained_light_buffer: wgpu::Buffer,
    retained_light_capacity: usize,
    scene_buffer: wgpu::Buffer,
    scene_main: SceneData,
    scene_slots_used: u32,
    retained_records: usize,
    retained_instances: usize,
    /// The retained segment of the instance buffer as it was last written: a changed slot
    /// writes its entry here, and the runs of changed entries go up from here. A change of the
    /// origin's place writes the new place of each slot here ([`RetainedSet::rebase`]) and the
    /// segment goes up from here whole.
    retained_instance_copy: Vec<Instance>,
    record_generation: u32,
    instance_generation: u32,
    /// A test (`NIRENDER_FORCE_GROWTH`): the next `upload_records` makes its buffer again, as a
    /// growth does.
    force_record_growth: bool,
    /// A test (`NIRENDER_FORCE_SEGMENT_GROWTH`): the next `retained_upload` doubles the segment
    /// of the table.
    force_segment_growth: bool,
    /// The textures and the samplers with a slot of the arrays that stays from frame to
    /// frame, for the records of the retained instances. A texture slot counts the stages of
    /// the instances that use it; at 0 it is free (handle 0, the white view) and a later
    /// texture takes it, so the room does not fill with the textures of instances that went.
    pinned_textures: Vec<PinnedTexture>,
    /// The free slots, from the highest to the lowest (`pin_texture` takes the lowest).
    pinned_free: Vec<usize>,
    /// The slot of each pinned texture's handle.
    pinned_index: FxHashMap<u32, usize>,
    /// The pinned entries at the start of the arrays of the frame in progress.
    pinned_in_frame: usize,
    pinned_samplers: Vec<([u32; 5], Rc<wgpu::Sampler>)>,
    /// The pinned samplers at the start of the sampler array of the frame in progress.
    pinned_samplers_in_frame: usize,
    bone_buffer: wgpu::Buffer,
    bone_capacity: usize,
    /// The bones of the skinned retained instances ([`Renderer::retained_upload`]), in matrices.
    retained_bone_buffer: wgpu::Buffer,
    /// The texture matrices of the table's texture effects, and its room.
    effect_entry_buffer: wgpu::Buffer,
    effect_entry_capacity: usize,
    retained_bone_capacity: usize,
    /// The lights that came as records, by key: a `D3DLIGHT8`.
    lights_known: HashMap<u32, [u8; 104]>,
    /// The GPU time stamps, when the adapter has them.
    timing: Option<Timing>,
    /// The named GPU stamps of the frame (`MGE_XE_GPU_TIME=1`), for the helper and the
    /// extension (`SceneView::stamps`).
    stamps: Rc<stamps::Stamps>,
    /// What a pipeline of the world needs besides its key; its clone makes the stage pipelines.
    maker: renderer::PipelineMaker,
    /// The fragment shaders for each stage state of the draws (W293).
    pub(crate) stage_shaders: stage_shaders::StageShaders,
    pipelines: FxHashMap<PipelineKey, Rc<wgpu::RenderPipeline>>,
    /// The world variant of the frame ([`Renderer::set_debug_variant`]), 0 in normal play.
    debug_variant: u32,
    /// The world shader's module of the variant, made at its first draw; None inside when the
    /// module failed.
    variant_shader: Option<Option<wgpu::ShaderModule>>,
    textures: FxHashMap<u32, Rc<wgpu::TextureView>>,
    /// The textures that the game draws into, by the handle of the texture, and the texture of
    /// each surface that the game got from a texture.
    targets: FxHashMap<u32, RenderTexture>,
    surfaces: HashMap<u32, u32>,
    /// The textures with a block format that this program made the pixels of: their size is
    /// not a multiple of 4.
    decoded: std::collections::HashSet<u32>,
    /// The textures themselves, for a write of a level later.
    texture_objects: FxHashMap<u32, (wgpu::Texture, u32)>,
    /// The jobs that make the levels of one-level block textures, and their counts.
    made_levels: made_levels::MadeLevels,
    /// The block format and the role of each texture with made levels, for a new job after a
    /// write of level 0.
    made_level_kinds: FxHashMap<u32, (made_levels::Block, made_levels::Role)>,
    /// The `Rgba8Unorm` texture of made levels of a bump map (`made_levels::Storage::Rgba8`), whose
    /// view the handle has. `texture_objects` keeps the texture of the game's blocks.
    rgba8_levels: FxHashMap<u32, wgpu::Texture>,
    /// The textures in the bump slot of a material (`Renderer::mark_bump`).
    bump_textures: FxHashSet<u32>,
    white: Rc<wgpu::TextureView>,
    /// The resources of the extension for the frame: bind group 0 of each draw.
    frame_layout: wgpu::BindGroupLayout,
    frame_uniform: wgpu::Buffer,
    frame_sampler: wgpu::Sampler,
    frame_group: Rc<wgpu::BindGroup>,
    /// The frame group, kept while what it binds stays the same.
    frame_kept: crate::gpu::KeptGroup,
    clusters: Clusters,
    extension_lights: ExtensionLights,
    samplers: FxHashMap<[u32; 5], Rc<wgpu::Sampler>>,
    /// The textures and the samplers of the frame in binding arrays (group 1): the slot of
    /// each texture handle and sampler state of the frame, the
    /// views and the samplers by slot (slot 0: white, a plain sampler), the group of the
    /// frame, and its variants for a pass into a rendered texture of the frame (that
    /// texture's slot shows white: a texture cannot be a target and a texture of one pass).
    array_layout: wgpu::BindGroupLayout,
    array_cap: usize,
    sampler_cap: usize,
    frame_texture_slots: FxHashMap<u32, u32>,
    frame_texture_views: Vec<Rc<wgpu::TextureView>>,
    frame_sampler_slots: FxHashMap<[u32; 5], u32>,
    frame_samplers: Vec<Rc<wgpu::Sampler>>,
    array_group: Option<Rc<wgpu::BindGroup>>,
    array_variants: FxHashMap<u32, Rc<wgpu::BindGroup>>,
    /// The small group of the arrays (`Renderer::small_array_group`): the slots of the frame
    /// it was made for, the group, and the slot of each texture in it. It stays from frame to
    /// frame as the group of the frame does, and goes with it (`forget_array_groups`).
    small_array_group: Option<(Vec<u32>, SmallArrays)>,
    /// A change of the arrays dropped their groups in the frame in progress, and the slots of
    /// the small group it dropped (`Renderer::make_dropped_array_groups`).
    array_groups_dropped: bool,
    small_slots_dropped: Option<Vec<u32>>,
    /// How the world shader takes the textures (tier A: the arrays above; tier C: the groups
    /// below; `request::TextureTier`).
    pub(crate) tier: request::TextureTier,
    /// Tier C: the group of each set of the 6 textures and the 6 samplers of the stages
    /// (`Renderer::stage_group`).
    stage_groups: StageGroups<Rc<wgpu::BindGroup>>,
    /// The geometry records, by the geometry data of the game; their vertices and indexes
    /// in pools (`pool`), and the ranges of records replaced in this frame, given back at
    /// the start of the next.
    geometries: FxHashMap<u32, Geometry>,
    /// The textures freed in this frame, with their view at the free: they go at the start of
    /// the next frame (`Renderer::drop_gone_textures`).
    gone_textures: Vec<(u32, Rc<wgpu::TextureView>)>,
    /// The PBR maps of the base textures (`tag::TEXTURE_COMPANIONS`, W755), only with the switch
    /// `MGE_XE_PBR`: by the base's handle, the handle of its normal map (0 for none), the handle
    /// of its spec map, and the plugin's flags. An entry goes with the base's `TEXTURE_GONE`.
    pub(crate) companions: FxHashMap<u32, [u32; 3]>,
    vertex_pool: pool::Pool,
    index_pool: pool::Pool,
    retired: Vec<pool::Range>,
    retired_indexes: Vec<pool::Range>,
    /// The bone influences of the shapes that the game skins in software.
    influences: influences::Influences,
    retired_influences: Vec<influences::ListRange>,
    /// Whether the geometries get tangents: the switch `MGE_XE_PBR`.
    make_tangents: bool,
    /// The number of the frame, 1 for the first: a geometry keeps the frame of its last draw
    /// (`Geometry::drawn_in`).
    geometry_frame: u32,
    /// The index buffer of the quads of the particle systems, as the game keeps one: the
    /// number of quads it has, and the buffer. It grows to the largest system seen.
    quad_indexes: Option<(u32, Rc<wgpu::Buffer>)>,
    /// The quads of the particle systems made on the GPU (`particle_quads`), made at the
    /// first system.
    particle_quads: Option<particle_quads::ParticleQuads>,
    /// The morphs of the geometries whose targets the plugin sent (`morph.rs`), made at the
    /// first `MORPH_TARGETS` record.
    morphs: Option<morph::Morphs>,
    /// The material records by handle, and the states derived from them by (handle, texture
    /// sets of the geometry).
    materials: FxHashMap<u32, material::Material>,
    derived: FxHashMap<(u32, u32), Rc<material::Derived>>,
    defaults: wgpu::Buffer,
    /// The world matrices of the instances: the segment of the retained instances, then
    /// those of the frame (one for each draw, which names its record).
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    /// For a draw in screen coordinates: the pipeline for each sample count, the layout of
    /// its group, and its sampler.
    screen_pipelines: HashMap<(u32, u32), wgpu::RenderPipeline>,
    screen_layout: Option<wgpu::BindGroupLayout>,
    screen_sampler: Option<wgpu::Sampler>,
    counts: Counts,
    /// The command buffers of the extension for the next submit.
    commands: Rc<FrameCommands>,
}

/// A blend that waits for the flush of the engine's sorted queue ([`Player::frame_sorted`]).
enum Waiting {
    /// A blended draw of the engine's path.
    Draw(Rc<Draw>),
    /// The place of a sorted blend of the table in the engine's queue
    /// ([`tag::INSTANCE_QUEUED`]): the id of the instance.
    Table(u32),
    /// A held shape of the engine's path that the flush draws: the extension draws it here.
    Held(Box<HeldDraw>, Box<WorldFacts>),
}

/// What a [`Waiting`] entry is, without its data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WaitingKind {
    Draw,
    Table,
    Held,
}

impl Waiting {
    fn kind(&self) -> WaitingKind {
        match self {
            Waiting::Draw(_) => WaitingKind::Draw,
            Waiting::Table(_) => WaitingKind::Table,
            Waiting::Held(..) => WaitingKind::Held,
        }
    }
}

/// Reads the records of a stream in their order and draws the frames.
struct Player {
    renderer: Renderer,
    stream: Stream,
    /// The retained instances of the plugin, by their id.
    instances: HashMap<u32, Retained>,
    /// The records of each instance in `instances`, for the log of an orphan
    /// (`instance_census`).
    instance_made: FxHashMap<u32, InstanceMade>,
    /// The ids of the instances of each geometry handle, kept with `instances`
    /// (`instance_put`, `instance_take`): a changed or a gone geometry finds its instances
    /// without a scan of all of them.
    by_geometry: FxHashMap<u32, Vec<u32>>,
    /// The values an `INSTANCE_MOVE` record gave its instance, until the next record: with the
    /// plugin's `NIRENDER_COMPACT_MOVES=check` an `INSTANCE` record of the same instance
    /// follows, and its values must be the same (`Counts::moves_checked`).
    move_check: Option<(u32, Retained)>,
    /// The geometries that went in this frame (`GEOMETRY_GONE`): at the start of the next
    /// frame, before their ranges go back to the pools, the instances that still name one
    /// leave the table (`orphans_of_gone_geometry`).
    gone_geometries: FxHashSet<u32>,
    /// The materials of `MATERIAL_GONE` records that wait for their removal: a material that
    /// an instance still names stays until the plugin notes that instance's handles again
    /// (`drop_gone_materials`). True when a record came since the last scan.
    gone_materials: Vec<u32>,
    gone_materials_new: bool,
    /// The instances the helper draws from its table (`retained.rs`), and the ambient
    /// light and the fog of the frame for their draws (`RETAINED_SCENE`).
    retained: RetainedSet,
    retained_values: Option<(u32, Option<[u32; 4]>)>,
    /// The colour of the game's fog property in a scene record with the fog off; 0 when the
    /// record has no colour (no flag `SCENE_FOG_COLOR`).
    fog_off_color: u32,
    /// The table's lights as the extension shaded them for the main view of this frame, and
    /// what the shade gives the scene: made before the clusters of the lights of the world
    /// (`MGE_XE_LIGHTS=world`), then taken by `draw_retained_main`.
    table_shaded: Option<(Vec<LightData>, Option<TableShade>)>,
    /// The shaded lights of `table_shaded` after `draw_retained_main` took them, for the rest
    /// of the frame: the line source `lights` of the debug views reads the end of each light
    /// from them in the post step (W323).
    lights_drawn: Option<Vec<LightData>>,
    /// The shade of the table as it was made in this frame (once, from the world camera's
    /// view), and the one of the last frame that had one: what the views of their own take
    /// ([`engine::views::shade_choice`]).
    shade_frame: Option<Option<TableShade>>,
    shade_last: Option<Option<TableShade>>,
    /// The views of the table of their own in this frame ([`engine::views`]).
    views: engine::views::Views,
    /// The plan state of the scenes into a rendered texture: they leave the main plan of the
    /// frame alone (a clear of a mirror's depth after the world). It starts again at each
    /// return to the back buffer.
    target_plan: plan::Plan,
    /// The frame in progress: its commands, its pass, and its two targets.
    encoder: Option<wgpu::CommandEncoder>,
    pass: Option<wgpu::RenderPass<'static>>,
    /// The pass on the game's targets that was asked for and has not begun: never with
    /// `pass` (`Player::begin_pass`).
    pending: Option<PendingPass>,
    color: Option<Rc<wgpu::TextureView>>,
    depth: Option<Rc<wgpu::TextureView>>,
    /// The texture of `color`, for a read of its pixels. It stays after the frame.
    back_buffer: Option<wgpu::Texture>,
    /// The 8-bit point: each read of the back buffer's pixels reads it through this pass
    /// ([`gamma::EightBitPoint`]). Shared with the readers of the live mode and of a replay.
    point: Rc<gamma::EightBitPoint>,
    /// The copy of the picture for the reading calls, through the store of "mge"
    /// ([`picture::StoredCopy`], `Player::copy_picture`).
    stored_copy: picture::StoredCopy,
    /// The count of T4 in a replay (`MGE_XE_T4_COUNTS`, W766; commit 10 removes it).
    pub(crate) t4: Option<t4_count::T4Counter>,
    /// The lazy clamp of the float scene under the draws that read it (W766, the T4 ruling).
    pub(crate) scene_clamp: scene_clamp::SceneClamp,
    /// With more than one sample: the view of the back buffer, which the pass resolves its
    /// colour into, and the multisampled colour and depth targets that `color` and `depth`
    /// view. [`None`] with one sample. See `multisample.rs`.
    back_view: Option<Rc<wgpu::TextureView>>,
    ms_color: Option<(wgpu::Texture, Rc<wgpu::TextureView>)>,
    ms_depth: Option<DepthTarget>,
    /// The back buffer of the last frame and its view, made once: the next frame with the same
    /// back buffer takes the view again.
    back_kept: Option<(wgpu::Texture, Rc<wgpu::TextureView>)>,
    /// The samples for each pixel of the targets of the pass that is open, for the pipelines.
    pass_samples: u32,
    /// A part of the frame in progress went to the GPU before its end, so the back buffer
    /// has a picture that is not complete. `last_picture` then has the last complete one.
    sent_in_part: bool,
    last_picture: Option<wgpu::Texture>,
    /// Takes the answer to a pixel read: the number of the request, the generation of the
    /// reply memory, the width, the height and the pixels with 4 bytes each, blue first.
    /// [`None`] without a game to answer.
    reply: Option<Box<dyn FnMut(u32, u32, u32, u32, &[u8])>>,
    /// Takes the pixels of a map tile read: the ticket, the width, the height and the
    /// pixels, blue first (`player/tiles.rs`). [`None`] without a game to answer: then a tile
    /// is copied and not read.
    tile_out: Option<Box<dyn FnMut(u32, u32, u32, &[u8])>>,
    /// The map tile reads that wait for the GPU, in their order.
    tile_reads: Vec<player::TileRead>,
    /// The pipelines that copy a map tile, by the format of the tile.
    tile_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    /// The kinds of tile losses that the log named already, one line each.
    tile_losses_told: Vec<player::TileLoss>,
    /// The starts of the world frames and the time of the first frame after each (W369).
    first_world_frames: player::FirstWorldFrames,
    /// The picture files that the game asked for: the frame in progress goes into them.
    shots: Vec<String>,
    /// A test of the growth of the buffers (`NIRENDER_FORCE_GROWTH=<frames>`,
    /// `NIRENDER_GROWTH_SHOTS=<prefix>`): every so many world frames the record buffer is made
    /// again; the frame of each growth while the table holds instances, and the frame after it,
    /// go into pictures. The picture of the next frame waits here.
    growth_test: (u32, Option<String>),
    growth_shot_next: Option<String>,
    /// A test (`NIRENDER_FORCE_SEGMENT_GROWTH`): the draws into a small rendered texture until
    /// the segment of the table grows; 0 is never.
    segment_growth_at: u32,
    /// The pictures of the frame from before the interface of the game, for an extension:
    /// the buffer, the length of a row, the size, the file. Saved at the end of the frame.
    early_pictures: Vec<(wgpu::Buffer, usize, u32, u32, String)>,
    /// The last `OVERLAY` record of the stream, for the live mode to take: the debug overlay
    /// on or off, with the numbers of the game process.
    overlay_record: Option<Vec<u8>>,
    /// The gamma ramp of the device when it is not the identity, for the window of the live
    /// mode (`gamma.rs`), and true until the window takes a new ramp.
    gamma_ramp: Option<Vec<u16>>,
    gamma_new: bool,
    /// A picture file for a frame with a draw of the film player (`--shot-film`, the
    /// `--shot-film-frame`th such draw: a film starts from black): a film holds the main loop
    /// of the game, so the game cannot ask for it in time.
    film_shot: Option<String>,
    film_shot_at: u32,
    film_draws: u32,
    /// A program that draws more than the game does.
    extension: Option<Box<dyn Extension>>,
    /// The items of the frame that are not done yet, and the world draws of the frame for
    /// [`Replay`].
    items: Vec<Item>,
    world_draws: Vec<Rc<Draw>>,
    /// The draws of the world scene that are not the sky and came before the sky (see
    /// `draw`): they go into the items after the start of the world.
    held_draws: Vec<Item>,
    /// The shapes of the frame that the extension took, for [`Extension::draw_held`].
    taken: Vec<HeldDraw>,
    /// The held instances of blended slots that wait for their place in the engine's sorted
    /// queue ([`Extension::held_sorted`]): the id of the instance, its draw and the facts of
    /// the world where it was held.
    held_sorted_wait: Vec<(u32, HeldDraw, WorldFacts)>,
    /// The lights of all draws of the frame, in the order of the draws.
    frame_lights: Vec<LightData>,
    /// The bones of the skinned draws of the frame, for the bone buffer.
    frame_bones: Vec<[f32; 16]>,
    /// The world's point lights by place for the draws lit for each vertex, made again after a
    /// light record (`player::draws`, W554).
    vertex_world: lights::VertexWorld,
    /// Whether the draws in the world's own space of the scene in progress take the world's
    /// lights ([`engine::scene::world_space_lights`]): found at the first such draw of the scene.
    world_space_scene: Option<Result<(), engine::scene::WorldSpaceRefusal>>,
    /// The world matrices of the instances of the frame; the first is an identity, for
    /// the draws of their own.
    frame_instances: Vec<Instance>,
    /// The collect: the answers of the extension for the frame ([`None`] before the world
    /// scene), the plan of the items ([`plan::Plan`]: the world begun and ended, the scene in
    /// progress), the sun and the ambient light of the first draw of the world, the texture
    /// that the game draws into ([`None`] for the back buffer), and whether the game named a
    /// rendered texture as its target.
    parameters: Option<FrameParameters>,
    /// The particle answers of the last frame that had answers: what a particle takes before the
    /// answers of this frame come (a save's picture at the head of a frame).
    particle_answers_last: player::ParticleAnswers,
    plan: plan::Plan,
    /// The blended world draws of the frame that the engine sorts, and the places of the
    /// table's blends in the engine's queue: they wait for the item `SortedBlends` and keep
    /// their order of arrival (the draw or the place, the generation).
    frame_sorted: Vec<(Waiting, u32)>,
    /// The classes that the extension took in this frame, one bit for each.
    replaced: u32,
    /// The facts of the world at its end in this frame: the camera of the world for the call
    /// of a class that no draw brought (`replace_missing_classes`).
    world_end_facts: Option<WorldFacts>,
    /// The classes of the game that the helper draws itself, one bit for each, for the
    /// plugin: the water plane while the extension draws the water.
    /// The live loop writes it into the head of the ring after each record.
    pub(crate) takes: u32,
    /// The reach of the extension's shadow map ([`FrameParameters::shadow_reach`]), for the
    /// plugin's animation policy, written into the head of the ring with `takes`.
    pub(crate) shadow_reach: f32,
    /// The plane of [`FrameParameters::class_plane`] when its call is in the items of the
    /// frame: before the call the world draws that blend and write no depth are drawn only
    /// on its far side, and after it (`split`) only on the side of the camera.
    plane_ahead: Option<[f64; 4]>,
    /// The scene slots of the water-plane split for the table: the far side and the camera's
    /// side, taken together at their first use in the picture ([`Player::split_slots`]).
    split_slots: Option<[u32; 2]>,
    /// The table's entries that blend and write no depth, drawn on the far side before the
    /// class's call, with their view: [`Player::replace_class`] draws them again on the
    /// camera's side after the call.
    split_kept: Vec<retained::SplitRun>,
    /// A split flush did the world's start's [`Player::prepare_world`] before a texture run
    /// that went ahead of it: the run of the held world start does not do it again.
    world_prepared: bool,
    /// The scene in progress: its world began (the walk of the world camera's root left the sky
    /// root, its first draw after the sky, or its first place), and a draw of the sky came in
    /// it. The items of the world's start of a view of its own go at that start, as the main
    /// view's do, or the sky draws over them ([`Player::view_world_items`]).
    view_world_begun: bool,
    view_sky_seen: bool,
    /// The draws of the scene in progress so far: all of them and those of the sky, for the
    /// line `early world draws: ...`.
    view_scene_draws: [u32; 2],
    /// The draws of the world of the scene in progress that reached the target before its world
    /// began ([`Player::is_early_world_draw`]).
    view_early_draws: u32,
    split: Option<[f64; 4]>,
    /// The view and the projection of the last world draw of the frame: the matrices of
    /// the world for a call after the world views, when the stream has those of the user
    /// interface.
    world_matrices: Option<([f32; 16], [f32; 16])>,
    /// The view and the projection of the frame's world start: those the clusters of the
    /// world's lights are binned with ([`engine::scene::world_space_lights`] compares a scene
    /// with them).
    world_start_view: Option<([f32; 16], [f32; 16])>,
    world_sun: Option<([f32; 3], [f32; 3], [f32; 3])>,
    /// The sun of the frame from the `RETAINED_SCENE` record (flag 64): the 26 words of the
    /// weather's sky light as the engine gives them to the device (`world_facts`).
    retained_sun: Option<[u8; 104]>,
    /// The first uses of the frame's sun go to the log (`world_facts`).
    world_sun_logged: u32,
    world_ambient: [f32; 3],
    target: Option<u32>,
    wants_texture: bool,
    /// The pass: its target, its size, its viewport, and the picture after
    /// [`Extension::before_world`] for [`Extension::blend`] with true when it is of this frame.
    pass_target: Option<u32>,
    target_size: (u32, u32),
    /// The pixels of the pass's target for each pixel of the game's size (`RenderTexture::scale`):
    /// the game's viewports are in its size.
    target_scale: (f32, f32),
    viewport: Option<([f32; 4], [f32; 2])>,
    before: Option<(wgpu::Texture, wgpu::TextureView)>,
    before_kept: bool,
    /// The picture and the depth of the frame before a call of [`Extension::draw_class`].
    picture_copy: Option<(wgpu::Texture, wgpu::TextureView)>,
    depth_copy: Option<DepthTarget>,
    /// The copies of the colour and the depth of a rendered texture that the post chain of a
    /// picture reads ([`Extension::view_post`]): one pair for each size of picture.
    post_copies: Vec<PostCopy>,
    /// The depth of the game at the end of its world scene, for [`Extension::post`]: the game
    /// clears its depth before its later scenes. The projection of the world at that time,
    /// and true when a draw of the first-person scene went into the back buffer in this
    /// frame (its depth goes into the copy at the end of that scene).
    world_depth: Option<DepthTarget>,
    world_depth_kept: bool,
    world_depth_projection: Option<[f32; 16]>,
    /// The depth of the frame before and after a late sorted run, and the pass that puts what
    /// the run wrote into the copy of the world depth ([`late_depth`]).
    late_before: Option<DepthTarget>,
    late_after: Option<DepthTarget>,
    late_depth: Option<late_depth::LateDepth>,
    first_person_drawn: bool,
    /// A draw of the shadow casters' scene went into the back buffer in this frame.
    shadow_casters_drawn: bool,
    /// The depth of the draws of [`Extension::before_world`], for [`Extension::post`]: the
    /// renderer clears the depth after them.
    before_depth: Option<DepthTarget>,
    before_depth_kept: bool,
    /// The counts at the last mark. See [`tag::MARK`].
    mark_times: [u64; TIME_COUNT],
    mark_frames: u32,
    mark_draws: u32,
    mark_runs: u32,
    mark_gpu: data::GpuMark,
    /// [`gpu::work()`] and [`gpu::errors()`] at the last mark.
    mark_work: [u64; 4],
    /// The census of the passes at the last mark (`gpu::passes`).
    mark_passes: [u64; gpu::PASS_COUNTS],
    /// The other passes by name at the last mark (`pass_report::passes`).
    mark_named: std::collections::BTreeMap<&'static str, u64>,
    mark_errors: u64,
    /// The groups that the pass of the game has now.
    bound: BoundGroups,
    /// The state of the pass that `issue` set, so that a draw sets only what changes: the
    /// pipeline, the stencil reference, the vertices and the indexes of the last draw, and
    /// whether the shared vertex buffers (the defaults, the instances) are bound.
    pass_pipeline: Option<Rc<wgpu::RenderPipeline>>,
    pass_stencil: Option<u32>,
    pass_vertices: Option<Rc<wgpu::Buffer>>,
    pass_indexes: Option<Rc<wgpu::Buffer>>,
    pass_shared: bool,
    /// The group of the texture arrays that `issue` bound in this pass (group 1).
    pass_arrays: Option<Rc<wgpu::BindGroup>>,
    /// The group of the textures of the game's draws before the world and after the post
    /// chain, with the slot of each texture in it, for the items in progress
    /// (`run_items_inner`, `issue`).
    small_arrays: Option<SmallArrays>,
    /// The copy of the draw in progress for the small group: its first instance among the
    /// frame's instances (`mark_small_draws`).
    small_copy: Option<u32>,
    /// The first record of new content in the frame in progress ([`tag::CONTENT`], or a new
    /// material, geometry or instance), by its name: a frame with one is not steady for the
    /// count of the GPU objects ([`objects`]).
    frame_change: Option<&'static str>,
    /// The world began and the post chain ran, among the items run so far in the frame.
    phase_world: bool,
    phase_posted: bool,
    /// The draws so far and the table's draws so far when the last pass on the game's targets
    /// began, and its reason, until its end is counted (`note_pass_end`).
    pass_draws_at_open: Option<(u64, u64, gpu::PassReason)>,
    /// The arguments of the draws of the run that is open, and of all the runs of the frame
    /// (`flush_run`).
    run_args: Vec<IndirectArgs>,
    frame_args: Vec<IndirectArgs>,
    /// The size of the back buffer of the game, from the first record. 0 when not known.
    size: (u32, u32),
    /// The size of the picture of the frame.
    frame_size: (u32, u32),
}

/// Parses and validates a WGSL source of this program as the device does when it makes the
/// module (naga, with every capability): a test of a shader fails with naga's message.
#[cfg(test)]
pub(crate) fn assert_wgsl(label: &str, source: &str) {
    use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
    let module = wgpu::naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|error| panic!("{label}: {}", error.emit_to_string(source)));
    if let Err(error) = Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&module) {
        panic!("{label}: {}", error.emit_to_string(source));
    }
}

/// The module of a WGSL source of this program, for a test that reads its types: a source that
/// does not parse fails with naga's message.
#[cfg(test)]
pub(crate) fn parse_wgsl(label: &str, source: &str) -> wgpu::naga::Module {
    wgpu::naga::front::wgsl::parse_str(source).unwrap_or_else(|error| panic!("{label}: {}", error.emit_to_string(source)))
}

/// Fails unless each return of the fragment entry `entry` of `source` returns the result of a
/// call to `mge_xe_store`, the store of "mge" ([`request::store_wgsl`], W766). The test reads
/// naga's module, not the text, so a comment or a second copy of the call in the text does not
/// pass it.
#[cfg(test)]
pub(crate) fn assert_entry_returns_through_the_store(label: &str, source: &str, entry: &str) {
    use wgpu::naga::{Block, Expression, Function, Module, ShaderStage, Statement};

    /// Counts the returns in `block` and its inner blocks, and the returns of a stored colour.
    fn count_returns(module: &Module, function: &Function, block: &Block, counts: &mut (usize, usize)) {
        for statement in block.iter() {
            match statement {
                Statement::Return { value } => {
                    counts.0 += 1;
                    let stored = value.is_some_and(|value| match function.expressions[value] {
                        Expression::CallResult(called) => module.functions[called].name.as_deref() == Some("mge_xe_store"),
                        _ => false,
                    });
                    if stored {
                        counts.1 += 1;
                    }
                }
                Statement::Block(inner) => count_returns(module, function, inner, counts),
                Statement::If { accept, reject, .. } => {
                    count_returns(module, function, accept, counts);
                    count_returns(module, function, reject, counts);
                }
                Statement::Switch { cases, .. } => {
                    for case in cases {
                        count_returns(module, function, &case.body, counts);
                    }
                }
                Statement::Loop { body, continuing, .. } => {
                    count_returns(module, function, body, counts);
                    count_returns(module, function, continuing, counts);
                }
                _ => {}
            }
        }
    }

    let module = parse_wgsl(label, source);
    let point = module
        .entry_points
        .iter()
        .find(|point| point.name == entry && point.stage == ShaderStage::Fragment)
        .unwrap_or_else(|| panic!("{label}: the module has no fragment entry {entry}"));
    let mut counts = (0, 0);
    count_returns(&module, &point.function, &point.function.body, &mut counts);
    assert!(counts.0 > 0, "{label}: the entry {entry} has no return");
    assert_eq!(
        counts.1, counts.0,
        "{label}: {} of the {} returns of {entry} go through mge_xe_store",
        counts.1, counts.0
    );
}

#[cfg(test)]
mod tests {
    use super::{adds_bit, adds_to_picture, assert_entry_returns_through_the_store, VertexLayout, ADDS_BIT};

    /// A fragment entry `fs` with `body`, and the store of "mge".
    fn colour_entry(body: &str) -> String {
        format!(
            "fn plain() -> vec4f {{ return vec4f(2.0); }}\n@fragment fn fs() -> @location(0) vec4f {{ {body} }}\n{}",
            crate::request::store_wgsl()
        )
    }

    /// An entry whose returns all go through the store passes the check, also a return in a
    /// branch.
    #[test]
    fn an_entry_through_the_store_passes_the_check_of_the_store() {
        let body = "if plain().x > 1.0 { return mge_xe_store(vec4f(1.0)); } return mge_xe_store(plain());";
        assert_entry_returns_through_the_store("stored", &colour_entry(body), "fs");
    }

    /// The null test of the check: one plain return in a branch fails it.
    #[test]
    #[should_panic(expected = "1 of the 2 returns of fs go through mge_xe_store")]
    fn a_plain_return_fails_the_check_of_the_store() {
        let body = "if plain().x > 1.0 { return plain(); } return mge_xe_store(plain());";
        assert_entry_returns_through_the_store("plain", &colour_entry(body), "fs");
    }

    #[test]
    fn a_blend_with_a_factor_of_one_adds_to_the_picture() {
        // D3DBLEND_ZERO 1, ONE 2, SRCALPHA 5, INVSRCALPHA 6, SRCCOLOR 3.
        assert!(!adds_to_picture([0, 2, 2]), "a pass without the blend adds nothing");
        assert!(!adds_to_picture([1, 5, 6]), "the blend by the alpha");
        assert!(!adds_to_picture([1, 1, 3]), "no factor of ONE");
        assert!(adds_to_picture([1, 2, 6]), "a source of ONE");
        assert!(adds_to_picture([1, 3, 2]), "a destination of ONE (NIF 069's SRC_COLOR, ONE)");
        assert!(adds_to_picture([1, 5, 2]), "a destination of ONE (NIF 092's SRC_ALPHA, ONE)");
        assert!(adds_to_picture([1, 2, 2]), "both factors ONE");
        assert!(adds_to_picture([1, 2, 1]), "a source of ONE, a destination of ZERO");
        assert_eq!(adds_bit([1, 5, 2]), ADDS_BIT);
        assert_eq!(adds_bit([1, 5, 6]), 0);
    }

    /// Every class of the sky takes the sky's bit, with or without the sky values of the
    /// extension; no other class does.
    #[test]
    fn each_class_of_the_sky_and_no_other_takes_the_sky_bit() {
        use super::{sky_draw_bit, SKY_DRAW_BIT};
        for class in 1..=8 {
            assert_eq!(sky_draw_bit(class), SKY_DRAW_BIT, "class {class}");
        }
        for class in [0, 9, 10, 11, 20] {
            assert_eq!(sky_draw_bit(class), 0, "class {class}");
        }
    }

    /// Only a stencil test that can fail takes the bit: the overlay of the stencil shadows
    /// ("not equal 0", D3DCMP_NOTEQUAL 6), not the volumes (ALWAYS 8) and not a draw with the
    /// test off.
    #[test]
    fn only_a_stencil_test_that_can_fail_takes_the_stencil_bit() {
        use super::{stencil_test_bit, STENCIL_TEST_BIT};
        assert_eq!(stencil_test_bit([0; 7]), 0, "the test off");
        assert_eq!(stencil_test_bit([0, 6, 0, 255, 1, 1, 1]), 0, "a function with the test off");
        assert_eq!(stencil_test_bit([1, 8, 0, 255, 1, 7, 1]), 0, "a volume: ALWAYS");
        assert_eq!(
            stencil_test_bit([1, 6, 0, 255, 1, 1, 1]),
            STENCIL_TEST_BIT,
            "the overlay: NOT EQUAL"
        );
        for function in 1..=7 {
            assert_eq!(
                stencil_test_bit([1, function, 0, 255, 1, 1, 1]),
                STENCIL_TEST_BIT,
                "function {function}"
            );
        }
    }

    /// The two bits of the fog view are free bits of `light_range[3]`, apart from the stage key's
    /// facts, and the world shader reads them with these values.
    #[test]
    fn the_fog_views_bits_are_free_and_the_shader_reads_them() {
        use super::{ADDS_BIT, SKY_DRAW_BIT, STENCIL_TEST_BIT, WORLD_LIGHTS_BIT, WORLD_SPACE_LIGHTS_BIT};
        // 1 the clusters, 2 4 8 the retained record's bits, 16 flat, 32 64 128 below.
        let taken = 1 | 2 | 4 | 8 | 16 | WORLD_LIGHTS_BIT | ADDS_BIT | WORLD_SPACE_LIGHTS_BIT;
        assert_eq!(SKY_DRAW_BIT & taken, 0);
        assert_eq!(STENCIL_TEST_BIT & taken, 0);
        assert_eq!(SKY_DRAW_BIT & STENCIL_TEST_BIT, 0);
        let shader = include_str!("shader.wgsl");
        assert!(shader.contains(&format!("(draw_light_range_w() & {SKY_DRAW_BIT}u) != 0u")));
        assert!(shader.contains(&format!("(draw_light_range_w() & {STENCIL_TEST_BIT}u) != 0u")));
        assert!(
            shader.contains("const LIGHT_FACT_BITS: u32 = 84u;"),
            "the key keeps 4, 16 and 64 only"
        );
    }

    #[test]
    fn layout_of_a_format() {
        // D3DFVF_XYZ | D3DFVF_NORMAL | D3DFVF_DIFFUSE | D3DFVF_TEX2: 12 + 12 + 4 + 2 * 8 bytes.
        let layout = VertexLayout::of(0x2 | 0x10 | 0x40 | 0x200, 44).unwrap();
        assert_eq!(
            layout,
            VertexLayout {
                stride: 44,
                position: 0,
                normal: Some(12),
                color: Some(24),
                coordinates: vec![28, 36]
            }
        );
        // D3DFVF_XYZ | D3DFVF_TEX1, with no normal and no colour.
        let layout = VertexLayout::of(0x2 | 0x100, 20).unwrap();
        assert_eq!(
            layout,
            VertexLayout {
                stride: 20,
                position: 0,
                normal: None,
                color: None,
                coordinates: vec![12]
            }
        );
        // Transformed vertices (D3DFVF_XYZRHW) and blend weights (D3DFVF_XYZB4 with the
        // indexes) have no layout for a held draw.
        assert!(VertexLayout::of(0x4 | 0x40, 20).is_none());
        assert!(VertexLayout::of(0xC | 0x1000 | 0x10, 40).is_none());
        // A geometry with tangents (W767): the pool's stride, the game's parts at their places,
        // and no part for the tangent at its end.
        let layout = VertexLayout::of(0x2 | 0x10 | 0x40 | 0x200 | crate::tangents::FVF_TANGENTS, 48).unwrap();
        assert_eq!(
            layout,
            VertexLayout {
                stride: 48,
                position: 0,
                normal: Some(12),
                color: Some(24),
                coordinates: vec![28, 36]
            }
        );
    }

    #[test]
    fn the_reach_of_a_light() {
        use super::{light_reach, LightData, LIGHT_REACH_MAX};
        let light = |cut: f32, radius: f32, range: f32| LightData {
            direction: [0.0, 0.0, 0.0, range],
            cone: [0.0, 0.0, radius, cut],
            ..bytemuck::Zeroable::zeroed()
        };
        // The cut-off of the light for each pixel, else the radius of the game, else the range.
        assert_eq!(light_reach(&light(1.0 / 512.0, 300.0, 1000.0)), 512.0);
        assert_eq!(light_reach(&light(0.0, 300.0, 1000.0)), 300.0);
        assert_eq!(light_reach(&light(0.0, 0.0, 1000.0)), 1000.0);
        // A range without an end ends at one cell.
        assert_eq!(light_reach(&light(0.0, 0.0, f32::MAX)), LIGHT_REACH_MAX);
        assert_eq!(light_reach(&light(0.0, 0.0, f32::NAN)), LIGHT_REACH_MAX);
        // The cosines of a spot light are not a cut-off: the reach is its radius, not 1 over
        // the cosine of its inner angle.
        let spot = LightData {
            cone: [0.88, 0.5, 300.0, 0.0],
            ..light(0.0, 300.0, 1000.0)
        };
        assert_eq!(light_reach(&spot), 300.0);
        assert_eq!(
            light_reach(&LightData {
                cone: [0.88, 0.5, 300.0, 1.0 / 512.0],
                ..spot
            }),
            512.0
        );
    }

    /// A material with an alpha test and a decal: the base pass tests as the material says,
    /// the pass of the decal blends by its alpha with no test (its template, slot 1).
    #[test]
    fn a_later_pass_has_the_alpha_test_of_its_template() {
        use super::material::{derive, Material, ALPHA_TEST, BASE, DECAL0, DEPTH_TEST, WORDS};
        let mut words = [0u32; WORDS];
        words[1] = ALPHA_TEST | DEPTH_TEST;
        // "Greater than" (4) at 128, one decal.
        (words[4], words[5], words[7]) = (4, 128, 1);
        for (map, texture) in [(BASE, 1), (DECAL0, 2)] {
            words[8 + map * 5] = texture;
            words[12 + map * 5] = 1;
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let d = derive(&Material::parse(&bytes).unwrap(), 1, false);
        assert_eq!(d.passes.len(), 2);
        assert_eq!(d.alpha_tests, vec![[1, 5, 128], [0, 0, 0]]);
        assert_eq!(d.blends[1], [1, 5, 6]);
    }
}
