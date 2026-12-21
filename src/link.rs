//! The render link: the packets of the ports of this plugin (the client), which `link_client`
//! gives `own_host` and the capture directly, and the scene packet that MGE XE's d3d8.dll reads
//! (`MGE_StreamSceneBegin`).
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

pub const DRAW_SHAPE: u32 = 1;
pub const DRAW_STRIPS: u32 = 2;
pub const DRAW_POINTS: u32 = 3;
pub const DRAW_LINES: u32 = 4;
pub const DRAW_SCREEN_POLYGON: u32 = 5;

pub const DRAW_FROM_SORTED_QUEUE: u32 = 0x1;
pub const DRAW_SKINNED: u32 = 0x2;

pub const LIGHT_AMBIENT: u32 = 0;
pub const LIGHT_DIRECTIONAL: u32 = 1;
pub const LIGHT_POINT: u32 = 2;
pub const LIGHT_SPOT: u32 = 3;
pub const LIGHT_SUN: u32 = 4;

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
/// gives it to MGE XE and writes it as the scene record (stream format 10).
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
    assert!(size_of::<TextureV1>() == 52);
};
