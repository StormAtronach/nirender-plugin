//! The render link: the contract between the ports of this plugin (the client) and `own_host`
//! (the host).
//!
//! `contract/mge_render_link.h` is the source of the contract. This module has the same
//! structs and constants. `tools/check_contract.py` compares the sizes and the constants.
//!
//! The numbers of the contract that the stream's records carry (the calls, the commands, the
//! scene kinds and flags, the texture flags, the classes and the frame events) have their one
//! home in `stream_records`, which the helper's crate shares: this module re-exports them, and
//! `check_contract.py` reads them there.

use core::mem::size_of;

pub use crate::stream_records::*;

pub const VERSION: u32 = 1;

pub const CAP_COMPARE: u32 = 0x1;
pub const CAP_USE_FACTS: u32 = 0x2;
pub const CAP_DRAW_STATE: u32 = 0x4;
pub const CAP_TEXTURES: u32 = 0x8;
pub const CAP_WORLD_SPACE: u32 = 0x10;
pub const CAP_CAMERA_SPACE: u32 = 0x20;
pub const CAP_COMMANDS: u32 = 0x40;
pub const CAP_CALLS: u32 = 0x80;

pub const KIND_FRAME: u32 = 0x1;
pub const KIND_BUFFERS: u32 = 0x2;
pub const KIND_OBJECTS: u32 = 0x4;
pub const KIND_TARGETS: u32 = 0x8;

pub const DRAW_SHAPE: u32 = 1;
pub const DRAW_STRIPS: u32 = 2;
pub const DRAW_POINTS: u32 = 3;
pub const DRAW_LINES: u32 = 4;
pub const DRAW_SCREEN_POLYGON: u32 = 5;

pub const STATE_SKINNED: u32 = 0x1;
pub const STATE_LATER_PASS: u32 = 0x2;

pub const DRAW_FROM_SORTED_QUEUE: u32 = 0x1;
pub const DRAW_SKINNED: u32 = 0x2;

pub const LIGHT_AMBIENT: u32 = 0;
pub const LIGHT_DIRECTIONAL: u32 = 1;
pub const LIGHT_POINT: u32 = 2;
pub const LIGHT_SPOT: u32 = 3;
pub const LIGHT_SUN: u32 = 4;

pub const FACT_LIGHT_RADIUS: u32 = 0;
pub const FACT_SUN_LIGHT: u32 = 1;
pub const FACT_MOON_SHADOW: u32 = 2;
pub const FACT_WATER_PLANE: u32 = 3;
pub const FACT_UI_SCENE: u32 = 4;
pub const FACT_SCENE_KIND: u32 = 5;
pub const FACT_SKY_DRAW: u32 = 6;
pub const FACT_LAND_SPLAT: u32 = 7;
pub const FACT_LATER_VIEW: u32 = 8;
pub const FACT_STATE_DRAW: u32 = 9;
pub const FACT_STATE_BUFFERS: u32 = 10;
pub const FACT_STATE_TRANSFORM: u32 = 11;
pub const FACT_STATE_BLEND: u32 = 12;
pub const FACT_STATE_DEPTH: u32 = 13;
pub const FACT_STATE_LIGHTING: u32 = 14;
pub const FACT_STATE_MATERIAL: u32 = 15;
pub const FACT_STATE_STAGES: u32 = 16;
pub const FACT_STATE_LIGHTS: u32 = 17;
pub const FACT_STATE_TEXTURES: u32 = 18;
pub const FACT_STATE_TEXTURE_TRANSFORMS: u32 = 19;
pub const FACT_STATE_BONES: u32 = 20;
pub const FACT_STATE_AMBIENT: u32 = 21;
pub const FACT_TEXTURE_CREATE: u32 = 22;
pub const FACT_STATE_DEPTH_STENCIL: u32 = 23;
pub const FACT_STATE_SAMPLERS: u32 = 24;
pub const FACT_DEVICE_RENDER_STATES: u32 = 25;
pub const FACT_DEVICE_STAGE_STATES: u32 = 26;
pub const FACT_DEVICE_TEXTURES: u32 = 27;
pub const FACT_DEVICE_BUFFERS: u32 = 28;
pub const FACT_DEVICE_TRANSFORMS: u32 = 29;
pub const FACT_DEVICE_LIGHTS: u32 = 30;
pub const FACT_CLIENT_CAMERA_SPACE: u32 = 31;
pub const STATE_SAMPLER_STATES: u32 = 5;
pub const STATE_UNKNOWN: u32 = 0x7FFF_FFFF;
pub const STATE_STAGES: u32 = 8;
pub const STATE_STAGE_STATES: u32 = 17;
pub const FACT_COUNT: u32 = 32;

/// The names of the facts, for reports. The index is `FACT_*`.
pub const FACT_NAMES: [&str; 32] = [
    "light radius",
    "sun light",
    "moon shadow",
    "water plane",
    "ui scene",
    "scene kind",
    "sky draw",
    "land splat",
    "later view",
    "state draw",
    "state buffers",
    "state transform",
    "state blend",
    "state depth",
    "state lighting",
    "state material",
    "state stages",
    "state lights",
    "state textures",
    "state texture transforms",
    "state bones",
    "state ambient",
    "texture create",
    "state depth stencil",
    "state samplers",
    "device render states",
    "device stage states",
    "device textures",
    "device buffers",
    "device transforms",
    "device lights",
    "client camera space",
];

/// The scene packet of the first contract (`MgeLinkSceneV1`), kept in the contract as it was.
/// The plugin sends [`SceneV2`].
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SceneV1 {
    pub struct_size: u32,
    pub kind: u32,
    pub camera: u32,
    pub scene_root: u32,
    pub render_target: u32,
    pub flags: u32,
    pub camera_origin: [f64; 3],
    /// The view slot of the scene plus 1 (`view_slots`), 0 for a scene that is not a view.
    /// Only the low byte is used. A packet with a `struct_size` of 48 has no view.
    pub view: u32,
    /// What a view scene adds (D82, design 3.4f): the bits in [`SCENE_REPEAT_MASK`] hold the
    /// slot of the scene's first scene plus 1 when the scene is a repeat of its key in the same
    /// flush (it then has a second slot), else 0; [`SCENE_WALK_DUE`] says that the plugin walks
    /// the scene's root with the world walk. The rest is 0. Stream format 7; the stream
    /// format 6 wrote 0 in the whole word.
    pub repeat_walk: u32,
}

/// The scene packet (`MgeLinkSceneV2`, W298, the owner's choice of a new struct): the fields of
/// [`SceneV1`], the camera's position for every camera, and the camera's frustum. The plugin
/// sends it to the host table and to MGE XE, and writes it as the scene record (stream format
/// 10).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SceneV2 {
    pub struct_size: u32,
    pub kind: u32,
    pub camera: u32,
    pub scene_root: u32,
    pub render_target: u32,
    pub flags: u32,
    /// The position of the camera in the world, for every camera: exact for a camera that the
    /// plugin makes relative (then also the origin of its relative matrices, with
    /// [`SCENE_HAS_CAMERA_ORIGIN`]), else the camera's own world translation.
    pub camera_origin: [f64; 3],
    /// As [`SceneV1::view`].
    pub view: u32,
    /// As [`SceneV1::repeat_walk`].
    pub repeat_walk: u32,
    /// The camera's view frustum (`NiCamera::kViewFrustum`): left, right, top, bottom, near and
    /// far, as the renderer takes them for the projection (after MGE XE's change of the field of
    /// view). The engine's projection of a camera is always a perspective.
    pub frustum: [f32; 6],
    /// The fog colour that MGE XE gives the scene's draws, with [`SCENE_MGE_FOG_COLOR`] in
    /// `mge_flags`: MGE XE fills both in `MGE_StreamSceneBegin` (the scattering of the sky),
    /// in the format of the fog property's colour.
    pub mge_fog_color: u32,
    pub mge_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawV1 {
    pub struct_size: u32,
    pub kind: u32,
    pub object_class: u32,
    pub flags: u32,
    pub geometry: u32,
    pub geometry_data: u32,
    pub skin_instance: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawStateV1 {
    pub struct_size: u32,
    pub flags: u32,
    pub primitive_type: u32,
    pub base_vertex_index: u32,
    pub min_index: u32,
    pub vertex_count: u32,
    pub start_index: u32,
    pub primitive_count: u32,
    pub vertex_buffer: u32,
    pub vertex_stride: u32,
    pub vertex_format: u32,
    pub index_buffer: u32,
    pub world: [f32; 16],
    pub depth_write: u32,
    pub cull_mode: u32,
    pub vertex_blend: u32,
    pub blend_enable: u32,
    pub source_blend: u32,
    pub destination_blend: u32,
    pub alpha_test_enable: u32,
    pub alpha_function: u32,
    pub alpha_reference: u32,
    pub lighting: u32,
    pub fog_enable: u32,
    pub diffuse_material_source: u32,
    pub emissive_material_source: u32,
    pub ambient: u32,
    pub material: [f32; 17],
    pub light_count: u32,
    pub lights: *const StateLightV1,
    pub stages: [[u32; STATE_STAGE_STATES as usize]; STATE_STAGES as usize],
    pub blend_worlds: [[f32; 16]; 3],
    pub textures: [u32; STATE_STAGES as usize],
    pub texture_transforms: [[f32; 16]; STATE_STAGES as usize],
    pub depth_enable: u32,
    pub depth_function: u32,
    pub stencil: [u32; 8],
    pub samplers: [[u32; STATE_SAMPLER_STATES as usize]; STATE_STAGES as usize],
    pub world_relative_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StateLightV1 {
    pub device_index: u32,
    pub d3d_light: [u32; 26],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextureV1 {
    pub struct_size: u32,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub d3d_format: u32,
    pub pixel_format: u32,
    pub pixel_format_tag: u32,
    pub bytes_per_pixel: u32,
    pub pixels: *const u8,
    pub level_offsets: *const u32,
    pub level_widths: *const u32,
    pub level_heights: *const u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FactCountV1 {
    pub both_yes: u32,
    pub both_no: u32,
    pub host_only: u32,
    pub packet_only: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CountersV1 {
    pub struct_size: u32,
    pub scenes: u32,
    pub draws: u32,
    pub draws_without_packet: u32,
    pub facts: [FactCountV1; FACT_COUNT as usize],
}

#[repr(C)]
pub struct HostV1 {
    pub struct_size: u32,
    pub version: u32,
    pub capabilities: u32,
    pub reserved: u32,
    pub scene_begin: unsafe extern "C" fn(scene: *const SceneV2),
    pub scene_end: unsafe extern "C" fn(),
    pub frame_event: unsafe extern "C" fn(kind: u32, a: u32, b: u32),
    pub draw: unsafe extern "C" fn(draw: *const DrawV1),
    pub read_counters: unsafe extern "C" fn(out: *mut CountersV1, reset: u32),
    /// Only a host with [`CAP_USE_FACTS`] has this member.
    pub use_facts: unsafe extern "C" fn(fact_mask: u32) -> u32,
    /// Only a host with [`CAP_DRAW_STATE`] has this member.
    pub draw_state: unsafe extern "C" fn(state: *const DrawStateV1),
    /// Only a host with [`CAP_TEXTURES`] has this member.
    pub texture_create: unsafe extern "C" fn(texture: *const TextureV1) -> u32,
    /// Only a host with [`CAP_WORLD_SPACE`] has this member.
    pub world_space: unsafe extern "C" fn() -> u32,
    /// Only a host with [`CAP_CAMERA_SPACE`] has this member.
    pub camera_space: unsafe extern "C" fn(origin: *mut f64) -> u32,
    /// Only a host with [`CAP_COMMANDS`] has this member.
    pub command: unsafe extern "C" fn(command: u32, a: u32, b: u32, c: u32),
    /// Only a host with [`CAP_CALLS`] has this member and the next one.
    pub call: unsafe extern "C" fn(call: u32, args: *const u32) -> u32,
    pub use_kinds: unsafe extern "C" fn(kind_mask: u32) -> u32,
}

// The sizes of the header. They are for the 32-bit target only.
#[cfg(target_pointer_width = "32")]
const _: () = {
    assert!(size_of::<SceneV1>() == 56);
    // A reader of an older packet (48 bytes) has no view: the field starts at its end.
    assert!(core::mem::offset_of!(SceneV1, view) == 48);
    assert!(core::mem::offset_of!(SceneV1, repeat_walk) == 52);
    assert!(size_of::<SceneV2>() == 88);
    // The fields of V1 at their places in V2.
    assert!(core::mem::offset_of!(SceneV2, camera_origin) == core::mem::offset_of!(SceneV1, camera_origin));
    assert!(core::mem::offset_of!(SceneV2, view) == 48);
    assert!(core::mem::offset_of!(SceneV2, repeat_walk) == 52);
    assert!(core::mem::offset_of!(SceneV2, frustum) == 56);
    assert!(core::mem::offset_of!(SceneV2, mge_fog_color) == 80);
    assert!(core::mem::offset_of!(SceneV2, mge_flags) == 84);
    assert!(size_of::<DrawV1>() == 28);
    assert!(size_of::<StateLightV1>() == 108);
    assert!(size_of::<DrawStateV1>() == 1728);
    assert!(size_of::<FactCountV1>() == 16);
    assert!(size_of::<CountersV1>() == 528);
    assert!(size_of::<TextureV1>() == 52);
    assert!(size_of::<HostV1>() == 68);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fact_names_are_in_the_table() {
        assert!(FACT_NAMES.len() <= FACT_COUNT as usize);
        assert_eq!(FACT_NAMES[FACT_LAND_SPLAT as usize], "land splat");
    }
}
