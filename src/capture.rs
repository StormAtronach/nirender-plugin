//! The capture of the render link stream into a file.
//!
//! The file has each command that the plugin sends to the host of the render link, and the
//! bytes of each resource: the pixels of a texture and the contents of a vertex or index
//! buffer. A renderer without the game can draw the frames of the file again.
//!
//! A capture has two parts. In the first part, the warm-up, the module notes the geometry
//! that the game draws. At the end of the warm-up it makes the renderer drop its textures
//! and the buffers of that geometry. The game makes them again in the next frame, and so the
//! second part, the record, has the bytes of each resource that its frames use.
//!
//! The capture needs the Rust code, the textures of the link, and all facts and kinds of the
//! link in use: only then is each resource call and each draw a call of the link.
//!
//! The capture can also go into a ring in shared memory, without an end: a stream. A host
//! program in another process reads the ring and draws each frame while the game runs. The
//! ring has the same records as the file. In a stream, a draw can use a buffer that the game
//! made before the stream and that was not in view at its start. The module makes the
//! renderer drop the buffers of such an object after the frame, so the next frame has them.
//!
//! A file from a stream that is running (`tee`) gets each source texture at the first record
//! of the file that names it, read from the pixel data or the file of its source texture
//! (`name_texture`). The plugin keeps no copy of the texture levels that the game locks: an
//! unlock frees the level once its bytes are in the stream (risk 42, `own_host::unlock_level`).
//! Only while a file is open does an unlock keep the level, because a file that holds writes its
//! changed textures later from those copies. So the snapshot at a file's start writes a texture
//! of the own host only when it still has all its locked levels; one with a freed level comes in
//! at its naming, and the snapshot's log line counts those. The line of the file's textures at
//! its end counts a named texture that the file lacks.
//!
//! The file: the 8 bytes `NIRCAP01`, then records. A record is a tag (u32), the length of its
//! data in bytes (u32), and the data. All numbers are little endian. The tags are in `tag`.

use core::sync::atomic::{AtomicBool, Ordering};
use std::fs::File;
use std::io::{BufWriter, Write};

use crate::ptr_hash::{HashMap, HashSet};

use crate::checked::Open;
use crate::link::{
    DrawV1, SceneV2, TextureV1, CALL_COPY_PIXELS, CALL_CREATE_DEPTH_BUFFER, CALL_CREATE_IMAGE_SURFACE,
    CALL_CREATE_INDEX_BUFFER, CALL_CREATE_TEXTURE, CALL_CREATE_VERTEX_BUFFER, CALL_CUBE_FACE, CALL_GET_DEPTH_BUFFER,
    CALL_GET_RENDER_TARGET, CALL_PRESENT, CALL_RENDER_TARGET, CALL_SURFACE_DESCRIPTION, CALL_SURFACE_LOCK,
    CALL_SURFACE_UNLOCK, CALL_TEXTURE_LEVEL, CALL_VIEWPORT, COMMAND_TRANSFORM,
};
use crate::main_thread::MainThread;
use crate::mem::rd;
use crate::sync::{DeviceLock, LockCell};
// The layout of the HEADER record and of the shared memories: their one home.
use crate::stream_format::{
    HEADER_ENVMAP_KNOWN, HEADER_ENVMAP_LIT, HEADER_QUEUE_FLUSH, HEADER_QUEUE_MARKED, HEADER_SCENE_TARGET,
    HEADER_SCENE_VIEWS, HEADER_SCENE_WIREFRAME, HEADER_VIEW_PLACES, HEADER_WALK_PLACES, HEADER_WORLD_WALK,
    MESSAGES_CAPACITY, MESSAGES_HEAD, MESSAGES_MAGIC, MESSAGES_MEMORY, MESSAGES_READ, MESSAGES_WRITTEN, READ_EVENT,
    RECORDS_EVENT, REPLY_CAPACITY, REPLY_HEAD, REPLY_HEIGHT, REPLY_REQUEST, REPLY_WIDTH, RING_CAPACITY, RING_CLOSED,
    RING_GAME_WAITING, RING_HEAD, RING_MAGIC, RING_READ, RING_SHADOW_REACH, RING_TAKES, RING_WAITING, RING_WRITTEN,
    TILES_MEMORY, TILE_BYTES, TILE_HEAD, TILE_HEIGHT, TILE_SLOTS, TILE_TICKET, TILE_WIDTH,
};

pub const MAGIC: &[u8; 8] = b"NIRCAP01";

/// The HEADER record: the size of the picture, the window of the game, the abilities, the
/// stream format and this build's id (`stream_format` has the layout). The first record of
/// the ring and of each capture file: the helper compares the format before it reads on.
fn header_record(width: u32, height: u32, window: u32) -> Vec<u8> {
    let mut header = words(&[width, height, window, header_abilities(), crate::stream_format::STREAM_FORMAT]).to_vec();
    header.extend_from_slice(&crate::stream_format::build_id_bytes(crate::BUILD_ID));
    header
}

/// The abilities of the stream for the fourth word of the header.
fn header_abilities() -> u32 {
    HEADER_QUEUE_MARKED
        | HEADER_SCENE_TARGET
        | HEADER_WALK_PLACES
        | HEADER_VIEW_PLACES
        | HEADER_SCENE_VIEWS
        | HEADER_SCENE_WIREFRAME
        | HEADER_ENVMAP_KNOWN
        | if crate::world_walk::installed() {
            HEADER_WORLD_WALK
        } else {
            0
        }
        | if crate::queue_flush::installed() {
            HEADER_QUEUE_FLUSH
        } else {
            0
        }
        | if unsafe { crate::ports::texture_pipeline::envmap_lit() } {
            HEADER_ENVMAP_LIT
        } else {
            0
        }
}

/// The tags of the records.
pub mod tag {
    /// handle, flags, width, height, levels, D3D format, pixel format, pixel format tag, bytes
    /// for each pixel; then levels + 1 offsets, the widths and the heights of the levels; then
    /// the pixels. A texture whose record would not fit the ring comes without the pixels
    /// (the helper makes it with zeros), and each level follows as a [`TEXTURE_UPDATE`].
    pub const TEXTURE: u32 = 1;
    // Tag 2 (the bytes that the game wrote into a buffer of the device) is retired (step
    // R7b): no other tag takes its number.
    /// A `MgeLinkSceneV2` (stream format 10).
    pub const SCENE_BEGIN: u32 = 3;
    /// flags (`SCENE_END_*` of `link.rs`).
    pub const SCENE_END: u32 = 4;
    /// kind, a, b
    pub const FRAME_EVENT: u32 = 5;
    /// The object of the draws that follow: kind, class, flags, geometry, then its name.
    pub const OBJECT: u32 = 6;
    // Tag 7 (a `MgeLinkDrawStateV1` with its lights) is retired (step R7b): no other tag
    // takes its number.
    /// command, a, b, c; then the data at an address: 16 floats for a transform. Only a
    /// transform is written (see `command`).
    pub const COMMAND: u32 = 8;
    /// call, result, the handle that the call gave (or 0), the number of arguments, the
    /// arguments; then the data at an address: the viewport.
    pub const CALL: u32 = 9;
    /// The frame is complete.
    pub const FRAME_END: u32 = 10;
    /// The first record: the width and the height of the back buffer, the window of the
    /// game, and the abilities of the stream (`HEADER_QUEUE_MARKED`), then the stream format
    /// and the build id (`stream_format::HEADER_BYTES`).
    pub const HEADER: u32 = 11;
    /// The game wrote a level of a texture: handle, level, width and height of the level,
    /// D3D format, size; then the bytes.
    pub const TEXTURE_UPDATE: u32 = 12;
    /// The game asks for the pixels of a target: the number of the request, the texture (0
    /// for the back buffer), and the generation of the reply memory. Only in a stream. The
    /// host puts the answer into the reply memory of that generation.
    pub const READ_PIXELS: u32 = 13;
    /// The host saves the picture of the frame in progress into the file with this name.
    pub const SHOT: u32 = 14;
    /// A draw with its vertices in the call, `DrawPrimitiveUP`: the texture of stage 0, the
    /// vertex format, the bytes of a vertex, the primitive type, the number of primitives;
    /// then the vertices. The films of the game are such draws, in screen coordinates.
    pub const DRAW_UP: u32 = 15;
    /// Data of another program for the part of it that draws: a number that the two parts
    /// agree on, then the bytes. MGE XE sends the state of the game that its features need
    /// (fog distances, weather) to its helper in this way. The record is in the stream at
    /// the place of the call, so the data is for the frame in progress.
    pub const EXTENSION: u32 = 16;
    /// A text from the scenario. The host program prints its counts since the last mark
    /// with the text, so its numbers are those of one step of the scenario.
    pub const MARK: u32 = 17;
    /// The geometry of a shape, packed by the plugin and keyed by the geometry data: handle,
    /// unique id, revision, vertex format, stride, vertices, index entries, strip count;
    /// then the strip lengths (u16, padded to 4 bytes), the vertices, the indexes. A shape that
    /// the game skins in software has a bit in its format, and after the indexes the count and
    /// the entries of its bone influences. See `geometry_stream`.
    pub const GEOMETRY: u32 = 18;
    /// The words of the head of a [`GEOMETRY`], before the strip lengths.
    pub const GEOMETRY_HEAD_WORDS: usize = 8;
    /// The material of a shape as facts: the handle (a hash of the words), then the words.
    /// See `material_stream`.
    pub const MATERIAL: u32 = 19;
    /// The draw of a shape: geometry handle, material handle, flags, light count, the scene
    /// ambient, the world matrix (16 floats), the 14 colour values of the material, the
    /// bone count; then the keys of the lights (4 bytes each), then the matrix of each
    /// bone. With the flag `EFFECTS`, before the bones come the stages of the texture
    /// effects of the draw: for the environment map and then for the fog map, the
    /// coordinate index with its generation, the transform flags and the texture matrix
    /// (18 words each; zeros for an effect the draw does not have). With the flag `FOG`,
    /// after the effects come the fog of the draw: the colour, the start, the end and the
    /// range fog flag (4 words). A record with the flag `PARTICLES` is the draw of a
    /// particle system: the geometry handle is the key
    /// of the particle data, and after the bones come the count, the radius, the camera
    /// right and up axes in the model space (3 floats each), then for each particle its
    /// position (3 floats), its size and its colour (20 bytes). The helper makes the
    /// quads. A record with the flag `LINES` is the draw of lines: the helper draws its
    /// geometry as a line list. See `shape_stream`.
    pub const SHAPE: u32 = 20;
    /// The words of the head of a [`SHAPE`], before the keys of the lights.
    pub const SHAPE_HEAD_WORDS: usize = 36;
    /// A light of the light manager: its key (the index of the light), then its
    /// `D3DLIGHT8` (26 words). Sent when the light is new or changed. See `light_stream`.
    pub const LIGHT: u32 = 21;
    /// The debug overlay of the host program: 1 or 0 for on or off, a word of zero, then
    /// the numbers of the game process as 64-bit values (the working set, the private
    /// bytes, the address space in use, the address space in all, its largest free block),
    /// then the time of the game thread for each frame in ms as floats (in the stream, in
    /// the ports of the renderer, in waits for the host program). Sent when the state
    /// changes, and one time in a second while the overlay is on. See `overlay`.
    pub const OVERLAY: u32 = 22;
    /// A retained instance (`instance_stream`): id, class, flags, geometry handle, material
    /// handle, the rows 0 to 2 of its world matrix (12 floats), the exact translation (3
    /// doubles), the stored translation (3 floats), the 14 colours of its material; then its
    /// name. The same id again replaces the instance.
    pub const INSTANCE: u32 = 23;
    /// The words of an [`INSTANCE`] before its name.
    pub const INSTANCE_HEAD_WORDS: usize = 44;
    /// A draw of a retained instance, in the place of a shape record: id, ambient, flags,
    /// the stages of the texture effects (36 words, as in [`SHAPE`]) when the flags have
    /// `EFFECTS`, the fog (4 words) when the flags have `FOG`, the number of lights, then
    /// their keys; with the flag `SKINNED` then the number of bones and the palette (16
    /// floats each).
    pub const INSTANCE_DRAW: u32 = 24;
    /// The instance is deleted: id.
    pub const INSTANCE_DELETE: u32 = 25;
    /// The lights of an instance the helper draws from its table (mode gpu): id, the number
    /// of lights, their keys, then the ambient light of the instance's own effect state
    /// (`D3DRS_AMBIENT` as the engine's light manager sets it for the shape: the sum of the
    /// ambient lights of the state; a spell's effect carries a white one of its own). Sent
    /// when the lights or the ambient of the instance change.
    pub const INSTANCE_LIGHTS: u32 = 26;
    // Tag 27 (the visibility of an instance in a view) is retired: `INSTANCE_SHOWN` carries
    // the main view's displays (form D). No other tag takes its number.
    /// The values of the frame for the draws of the instances the helper draws from its
    /// table: the ambient light (`D3DRS_AMBIENT`), flags (32: the fog follows), the fog of
    /// a draw (4 words, see `FOG` of the shape record), or with the fog off the colour of the
    /// property ([`super::SCENE_FOG_COLOR`]). One in a frame, at the first such shape the engine
    /// reaches.
    pub const RETAINED_SCENE: u32 = 28;
    /// The bones of a skinned instance the helper draws from its table (mode gpu), in each
    /// frame that the engine displays it: id, the number of bones, the world
    /// bound of the shape (the centre and the radius), then for each bone the matrix of its
    /// rotation and scale (9 floats, by columns) and its exact translation in the world (3
    /// doubles), as `camera_space::skin_bones` makes them.
    pub const INSTANCE_BONES: u32 = 29;
    /// A map tile (`map_tiles`): the ticket, the rendered texture, the texture of the tile.
    /// The host gives the texture of the tile a copy of the rendered texture with alpha 1.
    /// With a ticket other than 0 it also reads the pixels of the copy, without a wait, and
    /// puts them into the tile memory when the GPU has them.
    pub const COPY_TILE: u32 = 30;
    /// A sorted blend of the table at its place in the flush of the engine's main sorted
    /// queue: id. The engine sorted the instance with its own blends
    /// (`instance_stream::queue_blend`); the host draws it at this place in the order of the
    /// queue's draws.
    pub const INSTANCE_QUEUED: u32 = 31;
    /// A shape of the table at its place in the engine's walk, in a scene with a view of its
    /// own (`instance_stream::Route::Places`): id. The host draws the view's shapes at their
    /// places, in the order of the walk's draws (`instance_stream::walk_place`). The main view
    /// writes none: the table draws its blends at their places in the shown list.
    pub const INSTANCE_WALK: u32 = 32;
    /// A light of the light manager was destroyed (`NiDX8LightManager::RemoveLight`): its
    /// key. The engine gives the key to the next light it makes. Sent for each destroyed light,
    /// also one that never went as a [`LIGHT`] record. See `light_stream::forget`.
    pub const LIGHT_GONE: u32 = 33;
    /// The lights of the world that are on (`world_lights`): the number, then their keys. Sent
    /// at the start of a world scene when the set changed. The values of each light go as
    /// [`LIGHT`] records before it.
    pub const WORLD_LIGHTS: u32 = 34;
    /// The particles of a particle system's draw, before its [`INSTANCE_DRAW`]: the key of its
    /// geometry (the address of the particle data), the count, the radius, the camera's right
    /// and up in model space, then 20 bytes a particle (the position, the size, the colour), as
    /// the particle tail of a [`SHAPE`] record has them (`instance_stream`, particles plan step 2).
    pub const INSTANCE_PARTICLES: u32 = 35;
    /// The gamma ramp of the device (`SetGammaRamp`, a `D3DGAMMARAMP`): 256 u16 values each
    /// for red, green and blue. A state: written again after the header of a stream and of a
    /// file (see [`super::gamma_ramp`]).
    pub const GAMMA_RAMP: u32 = 36;
    /// A texture or a level surface of the own device was freed: its handle. Its last
    /// `Release` sends it (`own_host`), on any thread. The address can come back for a later
    /// texture.
    pub const TEXTURE_GONE: u32 = 37;
    /// A geometry data was destroyed: its handle (the address of the data) and its unique id.
    /// `NiRenderer_static::RemoveGeometryData`, from the data's destructor, sends it
    /// (`geometry_stream::gone`; from the cell worker at the next drain of `worker_events`).
    /// The helper removes the geometry only when its unique id is this one.
    pub const GEOMETRY_GONE: u32 = 38;
    /// A material record went: its handle. The main thread sends it when the record names a
    /// device texture that was freed (`material_stream::drain_freed_textures`), and when no
    /// instance names the record and no draw noted it for 1024 to 2048 frames
    /// (`material_stream::sweep`, W720). A later draw with the same content sends the record
    /// again. The helper removes the material when no instance of its table names it any more.
    pub const MATERIAL_GONE: u32 = 39;
    /// A move of a sent instance (`instance_stream::send_move`): the id, the rows 0 to 2 of
    /// the world matrix (12 floats), the exact translation (3 doubles), the stored translation
    /// (3 floats) and the world bound (4 floats). The other values stay those of its last
    /// [`INSTANCE`].
    pub const INSTANCE_MOVE: u32 = 40;
    /// The words of an [`INSTANCE_MOVE`].
    pub const INSTANCE_MOVE_WORDS: usize = 26;
    /// The state of the UV controller of a geometry (`geometry_stream::send_uv`): the handle,
    /// the unique id, the texture set in the low half and the flags in the high half (1: the
    /// state of the vertices of the `GEOMETRY` record just before), then the U offset, the V
    /// offset, the U tiling and the V tiling of the controller.
    pub const GEOMETRY_UV: u32 = 41;
    /// The words of a [`GEOMETRY_UV`].
    pub const GEOMETRY_UV_WORDS: usize = 7;
    /// The targets of the morph controller of a geometry (`geometry_stream::send_morph_targets`):
    /// the handle, the unique id, the number of targets, the vertices of a target; then the
    /// positions of each target (3 floats a vertex), one target after the other.
    pub const MORPH_TARGETS: u32 = 42;
    /// The words of the head of a [`MORPH_TARGETS`], before the positions.
    pub const MORPH_TARGETS_HEAD_WORDS: usize = 4;
    /// The weights of the targets for the new revision of a geometry (`send_morph_weights`):
    /// the handle, the unique id, the number of weights, then the weights.
    pub const MORPH_WEIGHTS: u32 = 43;
    /// The words of the head of a [`MORPH_WEIGHTS`], before the weights.
    pub const MORPH_WEIGHTS_HEAD_WORDS: usize = 3;
    /// The game made its renderer again at a new size (`TES3Game::restartRenderer`: its
    /// Options menu, or a resize of its window): the width and the height of the picture and
    /// the game's window, as the HEADER has them. The helper makes its back buffer again.
    pub const SIZE: u32 = 44;
    /// The ids of the plugin's instances (`instance_stream::send_census`): the number, then the
    /// ids. The helper holds no other instance: one that it holds and this list lacks lost its
    /// [`INSTANCE_DELETE`]. A helper of an older build skips the record.
    pub const INSTANCE_CENSUS: u32 = 45;
    /// What does not change with the camera of a texture effect under a turning billboard
    /// (`effect_chain`): the id, the coordinate mode, the number of links, the world of the node
    /// above the first turning billboard (13 words), its exact place (3 doubles), each link (its
    /// kind: the billboard's mode 0 to 2, or 3 for no turn; its local transform, 13 words), the
    /// model projection (12 words).
    pub const EFFECT_CHAIN: u32 = 46;
    /// The test switch `NIRENDER_EFFECT_TURN_CHECK`: the id of a chain, the engine's world
    /// projection of the effect after its billboard's display in this frame (12 floats), the
    /// place of the camera as the engine stores it (3 floats), and the texture matrix of the stage
    /// that the engine's callbacks make from them (16 floats).
    pub const EFFECT_TURN_CHECK: u32 = 47;
    /// The words of an [`EFFECT_TURN_CHECK`].
    pub const EFFECT_TURN_CHECK_WORDS: usize = 32;
    /// The plugin forgot the chain of an effect that lit nothing for a while (`effect_chain`): its
    /// id. A later display sends the chain again.
    pub const EFFECT_CHAIN_GONE: u32 = 48;
    /// The retained instances that the engine displayed in the main view since the last such
    /// record (form D, stream format 8): the count, then the ids, each once.
    /// It goes before `FRAME_END`, and before the `READ_PIXELS` record of a read of the back
    /// buffer (`instance_stream::send_shown_list`).
    pub const INSTANCE_SHOWN: u32 = 49;
    /// The PBR maps of a texture (W755, `pbr_maps`, only with the switch `MGE_XE_PBR` on): the
    /// handle of the texture, the handle of its normal map, the handle of its spec map (0 for
    /// none), and the flags (`pbr_maps::FLAG_*`). It follows the TEXTURE records of the three. The
    /// maps go with their texture: each map has its own [`TEXTURE_GONE`].
    pub const TEXTURE_COMPANIONS: u32 = 50;
    /// The land grid (`land_grid`, W811). The first word is 1 for a grid: then the origin in
    /// squares of 512 units (2 i32), then 48 x 48 texture handles of the base maps, row by row
    /// from the origin, 0 for no land. The first word is 0 for "none", alone: the land draws as
    /// before the grid. Sent at the start of a world scene when the grid changed, and again at
    /// the start of a capture file.
    pub const LAND_GRID: u32 = 51;
    /// The marked cells of the map tiles (`map_casts`, W437 (e')): 3 words, the origin cell of the
    /// grid (2 i32) and a mask of its 3 x 3 cells, bit 3 * y + x from the origin. Each marked cell
    /// had a map tile in this load of it, and the tile recorded every shape that casts in it. A
    /// mask of 0 is "none". Sent at the start of a map scene and of a world scene when the marks
    /// changed, and again at the start of a capture file.
    pub const MAP_MARKS: u32 = 53;
    /// The cast of a retained instance into the sun's shadow map (W437 8.1, D1438): its id, then
    /// 1 when the cast leaves it out (the engine's walk of the main world scene does not reach
    /// its shape: `animation::CastTest`) or 0 when it casts again. Sent at a change only. An
    /// `INSTANCE` record of the id sets the cast on, so after a reset the state goes again at the
    /// first test after the instance's record.
    pub const INSTANCE_CAST: u32 = 55;
    /// The words of a [`TEXTURE_COMPANIONS`].
    pub const TEXTURE_COMPANIONS_WORDS: usize = 4;
}

// ---- the ring in shared memory

extern "system" {
    fn CreateFileMappingA(
        file: isize,
        security: *const u8,
        protect: u32,
        size_high: u32,
        size_low: u32,
        name: *const u8,
    ) -> isize;
    fn MapViewOfFile(mapping: isize, access: u32, offset_high: u32, offset_low: u32, bytes: usize) -> *mut u8;
    fn UnmapViewOfFile(address: *const u8) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn CreateEventA(security: *const u8, manual: i32, initial: i32, name: *const u8) -> isize;
    fn SetEvent(event: isize) -> i32;
    fn QueryPerformanceCounter(count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    fn Sleep(milliseconds: u32);
}

#[link(name = "user32")]
extern "system" {
    fn PeekMessageA(message: *mut [u32; 7], window: usize, first: u32, last: u32, flags: u32) -> i32;
    fn MsgWaitForMultipleObjects(count: u32, handles: *const isize, all: i32, milliseconds: u32, wake: u32) -> u32;
}

/// One step of a wait for the host program. The thread answers the window messages that
/// other threads sent to its windows, and then gives its time away.
///
/// The host's window is a child of the game's window, so Windows sends messages to the game
/// thread and waits for the answers. A wait that only sleeps makes a deadlock. `PeekMessage`
/// answers the sent messages and takes no message out of the queue. It looks at all messages,
/// not only the sent ones: with a look and a wake mask for the sent messages only, Windows
/// marked the game's window hung ("Not Responding") 5 seconds after it lost the focus, while the
/// game ran (a test of 2026-10-27).
pub(crate) unsafe fn wait_step() {
    look_at_messages();
    Sleep(0);
}

/// A look at the queue of the game's windows: the sent messages are answered, no message is
/// taken out (PM_NOREMOVE).
///
/// # Safety
///
/// Called on the game's thread, the owner of the windows.
pub(crate) unsafe fn look_at_messages() {
    let mut message = [0u32; 7];
    PeekMessageA(&mut message, 0, 0, 0, 0);
}

/// One step of a wait for an answer of the helper that has no event (the pixel and the tile
/// reads): asleep until a message or input comes for the game's windows, or 1 ms passes;
/// then the sent messages are answered. The core is free while the game waits.
///
/// # Safety
///
/// Called on the game's thread, the owner of the windows.
pub(crate) unsafe fn wait_a_moment() {
    MsgWaitForMultipleObjects(0, core::ptr::null(), 0, 1, WAIT_WAKE_MASK);
    look_at_messages();
}

/// The wake mask of a wait for the host program: QS_ALLINPUT. A sent message wakes the wait, so
/// that the thread can answer it ([`wait_step`]); input wakes it too, so that Windows sees a
/// thread that waits for its input and does not count it as hung.
pub(crate) const WAIT_WAKE_MASK: u32 = 0x04FF;

/// The game loads its data: from its start to the "initialized" event of MWSE.
static LOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// The time of the last frame while the game loads, and the longest time between two.
static LOAD_LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static LOAD_LONGEST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// A frame while the game loads. The game does not read the messages of its window while
/// it loads, and after 5 seconds Windows puts a copy of the window in its place ("Not
/// Responding"), which hides the picture of the host program. A look at the queue tells
/// Windows that the thread is alive. It takes no message out of the queue.
unsafe fn loading_tick() {
    if !LOADING.load(Ordering::Relaxed) {
        return;
    }
    // PM_NOREMOVE.
    let mut message = [0u32; 7];
    PeekMessageA(&mut message, 0, 0, 0, 0);
    let now = ticks();
    let last = LOAD_LAST.swap(now, Ordering::Relaxed);
    if last != 0 {
        LOAD_LONGEST.fetch_max(now - last, Ordering::Relaxed);
    }
}

/// The game has its data. From now on Windows finds a game that hangs, as without this
/// plugin. Windows shows its copy of the window when the time between two looks is more
/// than 5 seconds: the log has the longest time.
pub fn loading_done() {
    if LOADING.swap(false, Ordering::Relaxed) {
        let longest = LOAD_LONGEST.load(Ordering::Relaxed) as f64 / ticks_per_second() as f64;
        crate::log!(
            "load: the longest time between two frames was {longest:.1} s (Windows shows \"Not Responding\" after 5 s)"
        );
    }
}

pub(crate) fn ticks() -> i64 {
    let mut count = 0;
    unsafe { QueryPerformanceCounter(&mut count) };
    count
}

pub(crate) fn ticks_per_second() -> i64 {
    let mut frequency = 0;
    unsafe { QueryPerformanceFrequency(&mut frequency) };
    frequency.max(1)
}

/// The start of the frame of the game in progress, in ticks of the performance counter, for
/// the age of the picture in the debug overlay: the end of the wait of the frame before
/// ([`crate::pacing`] at the start of the frame, else after the wait at Present).
pub(crate) static FRAME_START: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

struct Ring {
    mapping: isize,
    base: *mut u8,
    capacity: u64,
    /// The event the helper waits on for a record: `<name>-records`, set while the helper says
    /// it waits ([`RING_WAITING`]); the times it was set, by [`Wake`].
    event: isize,
    wakes: [u64; WAKE_KINDS],
    /// The bytes of a batch ([`WAKE_BATCH_SWITCH`]), or [`None`] for a wake after every record;
    /// the bytes counted since the last wake.
    wake_batch: Option<u64>,
    unwoken: u64,
    /// The event the game waits on for a read of the helper: `<name>-read`, set by the helper
    /// after a read while the game says it waits ([`RING_GAME_WAITING`]); the waits of the
    /// game on it, and those that the event ended (the others ended by the time limit of a
    /// wait or by a message for the game's windows).
    read_event: isize,
    read_waits: u64,
    read_wakes: u64,
    /// The time that the game waited for room, in ticks.
    waited: i64,
    /// The bytes that the game wrote up to the end of the frame before the last one, and the
    /// time that the game waited for the host program to draw that frame, in ticks.
    frame_before: u64,
    paced: i64,
    /// The bytes that the host program had read at the end of the last frame.
    read_before: u64,
    /// The host program did not read at all for the time limit of a wait. The game does not
    /// wait again before the host program reads.
    host_late: bool,
    /// The times of the limit rule on a host program that reads nothing ([`Silence`]).
    silence: Silence,
    /// The plugin ended the host program (`end_host`): one time.
    ended: bool,
    /// The records that did not fit the ring and were dropped, and the largest of them in
    /// bytes; the textures sent level by level because their one record would not fit.
    dropped: u32,
    largest_dropped: usize,
    split_textures: u32,
}

/// Why the game woke the helper: the slots of [`Ring::wakes`].
#[derive(Clone, Copy)]
enum Wake {
    /// After a record, without the wake for a batch.
    Record,
    /// The batch is full ([`crate::stream_format::batch_step`]).
    Batch,
    /// After the records of a frame's end, the retirements included.
    FrameEnd,
    /// After a record for which the game then waits: pixels or a tile.
    Waited,
    /// At a full ring, before the wait for room.
    FullRing,
}

/// The slots of [`Ring::wakes`].
const WAKE_KINDS: usize = 5;

/// The switch of the wake for a batch, on by default: its values are
/// [`WAKE_BATCH_BYTES`](crate::stream_format::WAKE_BATCH_BYTES), and
/// [`WAKE_BATCH_OFF`](crate::stream_format::WAKE_BATCH_OFF) turns it off.
const WAKE_BATCH_SWITCH: &str = "NIRENDER_WAKE_BATCH";

/// The times of the one limit of the plugin on a host program that reads no record while
/// records wait (the failure-path design, section 6.0), at the end of a frame and in the wait
/// for room in a full ring alike. The rule is `stream_format::limit`, from the two words that
/// the host program writes; this keeps the times that it needs.
#[derive(Default)]
struct Silence {
    /// The read counter at the last look.
    last_read: u64,
    /// The ticks since which the counter has not moved while records waited, or 0.
    still_since: i64,
    /// The ticks of the first look that saw an announced exit, or 0.
    ending_since: i64,
}

/// What a look of [`Silence`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// Nothing to do: the host program reads, nothing waits for it, or its limit is ahead.
    Wait,
    /// No exit announced, and no read for this many seconds: the plugin ends the host program
    /// with `EXIT_NOT_ANSWERING`.
    NotAnswering(u64),
    /// An exit announced, and the host program did not end in `stream_format::ENDING_SECONDS`
    /// (its dump hangs): the plugin ends it with this announced code.
    EndingLate(u32),
}

impl Silence {
    /// One look: `read` is the read counter, `pending` whether records wait for the host
    /// program, `ending` and `allowance` its two words of the ring head, `now` and `second`
    /// ticks.
    fn look(&mut self, read: u64, pending: bool, ending: u32, allowance: u32, now: i64, second: i64) -> Verdict {
        let moved = read != self.last_read;
        self.last_read = read;
        if !pending || moved {
            self.still_since = 0;
        } else if self.still_since == 0 {
            self.still_since = now;
        }
        if ending != 0 && self.ending_since == 0 {
            self.ending_since = now;
        }
        match crate::stream_format::limit(ending, allowance) {
            crate::stream_format::Limit::None => Verdict::Wait,
            crate::stream_format::Limit::Ending(seconds) if now - self.ending_since > seconds as i64 * second => {
                Verdict::EndingLate(ending)
            }
            crate::stream_format::Limit::Silence(seconds)
                if self.still_since != 0 && now - self.still_since > seconds as i64 * second =>
            {
                Verdict::NotAnswering(seconds)
            }
            _ => Verdict::Wait,
        }
    }
}

impl Ring {
    unsafe fn create(name: &str, megabytes: u32) -> Result<Ring, String> {
        let capacity = megabytes.clamp(1, 512) as u64 * (1 << 20);
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        // INVALID_HANDLE_VALUE: memory of the page file. PAGE_READWRITE is 4.
        let mapping = CreateFileMappingA(
            -1,
            core::ptr::null(),
            4,
            0,
            (capacity as usize + RING_HEAD) as u32,
            text.as_ptr(),
        );
        if mapping == 0 {
            return Err(format!("no shared memory with the name {name}"));
        }
        // FILE_MAP_ALL_ACCESS
        let base = MapViewOfFile(mapping, 0xF001F, 0, 0, 0);
        if base.is_null() {
            CloseHandle(mapping);
            return Err("the shared memory does not fit into the address space".into());
        }
        core::ptr::write_bytes(base, 0, RING_HEAD);
        (base as *mut u32).write(RING_MAGIC);
        (base.add(RING_CAPACITY) as *mut u32).write(capacity as u32);
        // An event that resets itself: one wait takes one set.
        let mut event_name = format!("{name}{RECORDS_EVENT}").into_bytes();
        event_name.push(0);
        let event = CreateEventA(core::ptr::null(), 0, 0, event_name.as_ptr());
        let mut read_name = format!("{name}{READ_EVENT}").into_bytes();
        read_name.push(0);
        let read_event = CreateEventA(core::ptr::null(), 0, 0, read_name.as_ptr());
        crate::pacing::start(mapping, name);
        Ok(Ring {
            mapping,
            base,
            capacity,
            event,
            wakes: [0; WAKE_KINDS],
            wake_batch: crate::stream_format::wake_batch_of(crate::switches::parsed_or(
                WAKE_BATCH_SWITCH,
                &crate::stream_format::wake_batch_expected(),
                &crate::stream_format::wake_batch_taken(),
                crate::stream_format::wake_batch,
            )),
            unwoken: 0,
            read_event,
            read_waits: 0,
            read_wakes: 0,
            waited: 0,
            frame_before: 0,
            read_before: 0,
            paced: 0,
            host_late: false,
            dropped: 0,
            largest_dropped: 0,
            split_textures: 0,
            silence: Silence::default(),
            ended: false,
        })
    }

    unsafe fn counter(&self, offset: usize) -> &core::sync::atomic::AtomicU64 {
        &*(self.base.add(offset) as *const core::sync::atomic::AtomicU64)
    }

    unsafe fn copy_in(&self, at: u64, bytes: &[u8]) {
        let start = (at % self.capacity) as usize;
        let first = bytes.len().min(self.capacity as usize - start);
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(RING_HEAD + start), first);
        core::ptr::copy_nonoverlapping(bytes.as_ptr().add(first), self.base.add(RING_HEAD), bytes.len() - first);
    }

    /// One step of a wait for a read of the helper: asleep until the helper sets the read
    /// event after a read, or a message or input comes for the game's windows, or 1 ms
    /// passes; then the sent messages are answered ([`wait_step`]'s look). The loops around
    /// it test their own condition and time limit, so a set that comes before the wait, or
    /// a missed one, costs 1 ms at most and never a hang.
    ///
    /// # Safety
    ///
    /// The ring is open (`base` maps the shared memory) and this is the game's thread, whose
    /// windows' messages the wait answers.
    unsafe fn wait_for_read(&mut self) {
        let waiting = &*(self.base.add(RING_GAME_WAITING) as *const core::sync::atomic::AtomicU32);
        waiting.store(1, Ordering::SeqCst);
        self.read_waits += 1;
        // Without the event (CreateEventA failed) a wait on it would fail at once and the loop
        // would spin: the wait is then on the messages alone, 1 ms at most. WAIT_OBJECT_0: the
        // event ended the wait.
        if self.read_event == 0 {
            MsgWaitForMultipleObjects(0, core::ptr::null(), 0, 1, WAIT_WAKE_MASK);
        } else if MsgWaitForMultipleObjects(1, &self.read_event, 0, 1, WAIT_WAKE_MASK) == 0 {
            self.read_wakes += 1;
        }
        waiting.store(0, Ordering::SeqCst);
        look_at_messages();
    }

    /// Puts one record into the ring. Returns false when the host did not make room in time.
    ///
    /// # Safety
    ///
    /// The ring is open and this is the game's thread (the wait answers its windows' messages).
    unsafe fn push(&mut self, tag: u32, parts: &[&[u8]]) -> bool {
        let length: usize = parts.iter().map(|p| p.len()).sum();
        let total = 8 + length as u64;
        if total > self.capacity {
            self.dropped += 1;
            self.largest_dropped = self.largest_dropped.max(length);
            crate::log!("stream: a record of {length} bytes does not fit into the ring of {} bytes and is dropped (NIRENDER_RING_MB raises the ring)", self.capacity);
            return true;
        }
        let written = self.counter(RING_WRITTEN).load(Ordering::Relaxed);
        if self.capacity - (written - self.counter(RING_READ).load(Ordering::Acquire)) < total {
            // A sleeping helper must read to make room.
            self.wake_for_batch(Wake::FullRing);
            let start = ticks();
            loop {
                let read = self.counter(RING_READ).load(Ordering::Acquire);
                if self.capacity - (written - read) >= total {
                    break;
                }
                // The limit rule ends a silent host program; a host program that ended, or that
                // announced a refusal (its box is up), ends the wait at once, and the frame end
                // reads its exit code (`check_host`).
                if self.look_at_host(true, ticks()) || crate::own_device::host_ended() || self.announced_refusal().is_some()
                {
                    return false;
                }
                self.wait_for_read();
            }
            self.waited += ticks() - start;
        }
        let mut at = written;
        self.copy_in(at, &tag.to_le_bytes());
        self.copy_in(at + 4, &(length as u32).to_le_bytes());
        at += 8;
        for part in parts {
            self.copy_in(at, part);
            at += part.len() as u64;
        }
        self.counter(RING_WRITTEN).store(at, Ordering::SeqCst);
        let why = match self.wake_batch {
            None => Some(Wake::Record),
            Some(_) if tag == tag::READ_PIXELS || tag == tag::COPY_TILE => Some(Wake::Waited),
            Some(batch) => {
                let (unwoken, full) = crate::stream_format::batch_step(self.unwoken, total, batch);
                self.unwoken = unwoken;
                full.then_some(Wake::Batch)
            }
        };
        if let Some(why) = why {
            self.wake(why);
        }
        true
    }

    /// Wakes the helper if it waits for a record, for the reason `why`, and starts the count of
    /// the batch again. The store of the write count before it and the load of the word here
    /// are SeqCst, as the helper's store of the word and its load of the count are, so that
    /// one of the two sides sees the other's store.
    ///
    /// # Safety
    ///
    /// The ring is open (`base` maps the shared memory).
    unsafe fn wake(&mut self, why: Wake) {
        self.unwoken = 0;
        if self.event != 0
            && (*(self.base.add(RING_WAITING) as *const core::sync::atomic::AtomicU32)).load(Ordering::SeqCst) != 0
        {
            SetEvent(self.event);
            self.wakes[why as usize] += 1;
        }
    }

    /// A wake that only the wake for a batch makes: without it, the wake after every record
    /// has woken the helper already.
    ///
    /// # Safety
    ///
    /// As [`Ring::wake`].
    unsafe fn wake_for_batch(&mut self, why: Wake) {
        if self.wake_batch.is_some() {
            self.wake(why);
        }
    }

    /// The end of a frame. The game waits here until the host program has read the frame
    /// before this one, so that the ring does not fill with frames and the picture is not late.
    ///
    /// The wait ends early only when the host program does not read at all for 50 ms. The
    /// game then runs without a wait until the host program reads again. A host program that
    /// reads, also a slow one, keeps the game at its rate.
    ///
    /// # Safety
    ///
    /// The ring is open and this is the game's thread (the wait answers its windows' messages).
    unsafe fn pace(&mut self) {
        let start = ticks();
        let limit = ticks_per_second() / 20;
        let mut read = self.counter(RING_READ).load(Ordering::Acquire);
        if !(self.host_late && read == self.read_before) {
            self.host_late = false;
            let mut moved = start;
            while read < self.frame_before {
                self.wait_for_read();
                let now = self.counter(RING_READ).load(Ordering::Acquire);
                if now != read {
                    read = now;
                    moved = ticks();
                } else if ticks() - moved > limit {
                    self.host_late = true;
                    break;
                }
            }
            self.paced += ticks() - start;
        }
        self.look_at_host(read < self.frame_before, start);
        self.read_before = read;
        self.frame_before = self.counter(RING_WRITTEN).load(Ordering::Relaxed);
        crate::pacing::frame_end(self.frame_before, start);
    }

    /// A word of the ring head that the host program writes.
    unsafe fn head_word(&self, offset: usize) -> u32 {
        (*(self.base.add(offset) as *const core::sync::atomic::AtomicU32)).load(Ordering::Acquire)
    }

    /// The exit code of a refusal that the host program announced, while its box is up
    /// ([`crate::stream_format::refusal_frees_the_game`]).
    unsafe fn announced_refusal(&self) -> Option<u32> {
        let ending = self.head_word(crate::stream_format::RING_ENDING);
        crate::stream_format::refusal_frees_the_game(ending).then_some(ending)
    }

    /// The limit rule at one look ([`Silence`]), with the host program's two words: the
    /// allowance (5 s for a step of its frame thread, 30 s while it loads, 0 before its
    /// frames) and its announced exit. Ends the host program when its limit is passed, with
    /// the code that names the reason: `check_host` finds the code at the frame end and runs
    /// the failure path. True when the plugin has ended it, now or before.
    unsafe fn look_at_host(&mut self, pending: bool, now: i64) -> bool {
        let ending = self.head_word(crate::stream_format::RING_ENDING);
        let allowance = self.head_word(crate::stream_format::RING_ALLOWANCE);
        // The read position after the word: the helper moves it before it lowers the word, so a
        // short limit never meets a read from before the long step.
        let read = self.counter(RING_READ).load(Ordering::Acquire);
        let verdict = self.silence.look(read, pending, ending, allowance, now, ticks_per_second());
        if self.ended {
            return true;
        }
        // The word again: the one above is older than the read, and a current helper can have
        // written it, and read a whole frame, between the two loads.
        if crate::stream_format::helper_too_old(ending, allowance, read, self.frame_before)
            && self.head_word(crate::stream_format::RING_ALLOWANCE) == 0
        {
            crate::log!("stream: {} read a whole frame and wrote no allowance word: it is older than akulakhan.dll, and files of different builds are mixed; it is ended", crate::own_device::host_program());
            crate::own_device::end_host(crate::stream_format::EXIT_HELPER_TOO_OLD);
            self.ended = true;
            return true;
        }
        match verdict {
            Verdict::Wait => return false,
            Verdict::NotAnswering(limit) => {
                crate::log!("stream: {} read no record for {limit} s while records waited (its allowance {allowance} s); it is ended", crate::own_device::host_program());
                crate::failure::not_answering_after(limit);
                crate::own_device::end_host(crate::stream_format::EXIT_NOT_ANSWERING);
            }
            Verdict::EndingLate(code) => {
                crate::log!("stream: the dump of {} did not finish in {} s (it announced the exit code {code:#x}); it is ended with that code", crate::own_device::host_program(), crate::stream_format::ENDING_SECONDS);
                crate::own_device::end_host(code);
            }
        }
        self.ended = true;
        true
    }

    unsafe fn close(&mut self) {
        (self.base.add(RING_CLOSED) as *mut u32).write_volatile(1);
        UnmapViewOfFile(self.base);
        CloseHandle(self.mapping);
        CloseHandle(self.read_event);
        crate::pacing::stop();
    }
}

// The reply memory of a stream (its layout: `stream_format`, `REPLY_*`): the host writes the
// answer to a `READ_PIXELS` record into it. Pixels that do not fit get their width and height
// and no pixels: this side makes a larger memory with the next generation and asks again. The
// record names the generation of the memory.

/// The game waits this long for an answer.
const REPLY_WAIT_SECONDS: i64 = 5;
/// The host program did not answer a pixel read or a tile read in time: a hung or ended
/// helper. The later reads look once and do not wait, so that the game does not wait
/// [`REPLY_WAIT_SECONDS`] for each of them. Any answer clears it.
static HELPER_SILENT: AtomicBool = AtomicBool::new(false);

struct Reply {
    mapping: isize,
    base: *mut u8,
    capacity: usize,
    requests: u32,
    /// The time that the game waited for answers, in ticks.
    waited: i64,
    /// The name of the ring.
    name: String,
    generation: u32,
}

impl Reply {
    unsafe fn create(name: &str, capacity: usize) -> Option<Reply> {
        Reply::create_generation(name, capacity, 0)
    }

    unsafe fn create_generation(name: &str, capacity: usize, generation: u32) -> Option<Reply> {
        let mut text = crate::stream_format::reply_memory_name(name, generation).into_bytes();
        text.push(0);
        let mapping = CreateFileMappingA(-1, core::ptr::null(), 4, 0, (capacity + REPLY_HEAD) as u32, text.as_ptr());
        if mapping == 0 {
            return None;
        }
        let base = MapViewOfFile(mapping, 0xF001F, 0, 0, 0);
        if base.is_null() {
            CloseHandle(mapping);
            return None;
        }
        core::ptr::write_bytes(base, 0, REPLY_HEAD);
        (base.add(REPLY_CAPACITY) as *mut u32).write_volatile(capacity as u32);
        Some(Reply {
            mapping,
            base,
            capacity,
            requests: 0,
            waited: 0,
            name: name.to_string(),
            generation,
        })
    }

    unsafe fn close(&mut self) {
        UnmapViewOfFile(self.base);
        CloseHandle(self.mapping);
    }

    /// Puts a memory of the next generation for `size` pixel bytes in place of this one. The
    /// counts stay. False when the new memory cannot be made: this one stays.
    unsafe fn grow(&mut self, size: usize) -> bool {
        let Some(mut larger) = Reply::create_generation(&self.name, size, self.generation + 1) else {
            return false;
        };
        // The number of the last answer, so that a silent helper is found as before.
        (larger.base.add(REPLY_REQUEST) as *mut u32)
            .write_volatile((self.base.add(REPLY_REQUEST) as *const u32).read_volatile());
        (larger.requests, larger.waited) = (self.requests, self.waited);
        self.close();
        crate::log!(
            "stream: the reply memory grew from {} to {} pixel bytes (generation {})",
            self.capacity,
            size,
            larger.generation
        );
        *self = larger;
        true
    }
}

/// Asks the host of the stream for the pixels of a rendered texture, or of the back buffer
/// with `texture` 0. Gives the width, the height and the pixels: 4 bytes each, blue first.
/// [`None`] without a stream, or when the host has no answer in time.
pub unsafe fn read_pixels(texture: u32) -> Option<(u32, u32, &'static [u8])> {
    let lock = crate::sync::device_lock();
    if !recording() {
        return None;
    }
    let asked = ask_pixels(&lock, texture);
    // The slots that the flush freed retire after the read's record.
    if let Some(t) = MainThread::here() {
        crate::instance_stream::write_flush_retirements(&t);
    }
    let (mut width, mut height) = asked?;
    let size = width as usize * height as usize * 4;
    if size > state(&lock)?.reply.as_ref()?.capacity {
        // The host has the target, and its pixels need a larger memory.
        if !state(&lock)?.reply.as_mut()?.grow(size) {
            crate::log!("stream: no reply memory of {size} bytes for the pixel read of the texture {texture:#x}");
            return None;
        }
        (width, height) = ask_pixels(&lock, texture)?;
    }
    let s = state(&lock)?;
    let reply = s.reply.as_ref()?;
    let size = width as usize * height as usize * 4;
    if size == 0 || size > reply.capacity {
        return None;
    }
    Some((width, height, core::slice::from_raw_parts(reply.base.add(REPLY_HEAD), size)))
}

/// Sends one `READ_PIXELS` record and waits for its answer: the width and the height.
unsafe fn ask_pixels(lock: &DeviceLock, texture: u32) -> Option<(u32, u32)> {
    let (request, generation) = {
        let mut s = state(lock)?;
        let reply = s.reply.as_mut()?;
        reply.requests += 1;
        (reply.requests, reply.generation)
    };
    // The helper is silent when it did not answer the last read in time. It is back when that
    // read has its answer now.
    if HELPER_SILENT.load(Ordering::Relaxed)
        && (state(lock)?.reply.as_ref()?.base as *const u32).read_volatile() == request - 1
    {
        HELPER_SILENT.store(false, Ordering::Relaxed);
        crate::log!("stream: {} answers the pixel reads again", crate::own_device::host_program());
    }
    // The helper runs the frame's work so far before it answers: a flush of the views. No
    // return comes between the flush and the record, so the table flushes only when the
    // helper does.
    if let Some(t) = MainThread::here() {
        crate::instance_stream::view_flush(&t);
    }
    write(tag::READ_PIXELS, &[words(&[request, stream_handle(texture), generation])]);
    // The write can end the stream.
    let mut s = state(lock)?;
    let reply = s.reply.as_mut()?;
    let start = ticks();
    while (reply.base.add(REPLY_REQUEST) as *const u32).read_volatile() != request {
        // A silent helper gets one look, not a wait: the game must not hang on it.
        if HELPER_SILENT.load(Ordering::Relaxed) {
            return None;
        }
        if ticks() - start > REPLY_WAIT_SECONDS * ticks_per_second() {
            crate::log!("stream: no answer to the pixel read {request} of the texture {texture:#x}; the next reads do not wait until {} answers again", crate::own_device::host_program());
            HELPER_SILENT.store(true, Ordering::Relaxed);
            return None;
        }
        wait_a_moment();
    }
    reply.waited += ticks() - start;
    Some((
        (reply.base.add(REPLY_WIDTH) as *const u32).read_volatile(),
        (reply.base.add(REPLY_HEIGHT) as *const u32).read_volatile(),
    ))
}

// The tile memory of a stream (its layout: `stream_format`, `TILE_*`): the host writes the
// pixels of a `COPY_TILE` read into the slot of its ticket.

struct Tiles {
    mapping: isize,
    base: *mut u8,
    /// The last ticket.
    tickets: u32,
}

impl Tiles {
    unsafe fn create(name: &str) -> Option<Tiles> {
        let mut text = format!("{name}{TILES_MEMORY}").into_bytes();
        text.push(0);
        let size = TILE_SLOTS * (TILE_HEAD + TILE_BYTES);
        let mapping = CreateFileMappingA(-1, core::ptr::null(), 4, 0, size as u32, text.as_ptr());
        if mapping == 0 {
            return None;
        }
        let base = MapViewOfFile(mapping, 0xF001F, 0, 0, 0);
        if base.is_null() {
            CloseHandle(mapping);
            return None;
        }
        for slot in 0..TILE_SLOTS {
            core::ptr::write_bytes(base.add(slot * (TILE_HEAD + TILE_BYTES)), 0, TILE_HEAD);
        }
        Some(Tiles {
            mapping,
            base,
            tickets: 0,
        })
    }

    unsafe fn slot(&self, ticket: u32) -> *mut u8 {
        self.base.add((ticket as usize % TILE_SLOTS) * (TILE_HEAD + TILE_BYTES))
    }

    unsafe fn close(&mut self) {
        UnmapViewOfFile(self.base);
        CloseHandle(self.mapping);
    }
}

/// Asks the host to copy the rendered texture `target` into the texture `texture` of a map
/// tile, and to read the pixels of the copy without a wait. Returns the ticket of the read.
/// [`None`] without a stream or without tile memory: then nothing was asked.
pub unsafe fn copy_tile(target: u32, texture: u32) -> Option<u32> {
    let lock = crate::sync::device_lock();
    if !recording() {
        return None;
    }
    let ticket = {
        let mut s = state(&lock)?;
        let tiles = s.tiles.as_mut()?;
        tiles.tickets = tiles.tickets.wrapping_add(1).max(1);
        tiles.tickets
    };
    // The helper runs the frame's work so far before the copy (`flush` in the helper's tiles):
    // a flush of the views, as for a read of pixels. No return comes between the flush and
    // the record, so the table flushes only when the helper does.
    if let Some(t) = MainThread::here() {
        crate::instance_stream::view_flush(&t);
    }
    write(
        tag::COPY_TILE,
        &[words(&[ticket, stream_handle(target), stream_handle(texture)])],
    );
    // The slots that the flush freed retire after the copy's record.
    if let Some(t) = MainThread::here() {
        crate::instance_stream::write_flush_retirements(&t);
    }
    Some(ticket)
}

/// The pixels of a tile read when the host has put them into the tile memory: the width,
/// the height and the pixels, 4 bytes each, blue first. [`Some`] with a width of 0 when the
/// host has no pixels for the ticket. [`None`] while the read is in progress.
pub unsafe fn tile_pixels(ticket: u32) -> Option<(u32, u32, &'static [u8])> {
    let lock = crate::sync::device_lock();
    let s = state(&lock)?;
    let tiles = s.tiles.as_ref()?;
    let slot = tiles.slot(ticket);
    if (*(slot.add(TILE_TICKET) as *const core::sync::atomic::AtomicU32)).load(Ordering::Acquire) != ticket {
        return None;
    }
    let (width, height) = (
        (slot.add(TILE_WIDTH) as *const u32).read_volatile(),
        (slot.add(TILE_HEIGHT) as *const u32).read_volatile(),
    );
    if HELPER_SILENT.swap(false, Ordering::Relaxed) {
        crate::log!("stream: {} answers the tile reads again", crate::own_device::host_program());
    }
    let size = width as usize * height as usize * 4;
    if size > TILE_BYTES {
        return Some((0, 0, &[]));
    }
    Some((width, height, core::slice::from_raw_parts(slot.add(TILE_HEAD), size)))
}

/// Waits for the pixels of a tile read, at most `REPLY_WAIT_SECONDS`. [`None`] when they do not
/// come in time, or when the stream ended.
pub unsafe fn wait_tile(ticket: u32) -> Option<(u32, u32, &'static [u8])> {
    let start = ticks();
    loop {
        if !recording() {
            return None;
        }
        if let Some(pixels) = tile_pixels(ticket) {
            return Some(pixels);
        }
        // A silent helper gets one look, not a wait (see `HELPER_SILENT`).
        if HELPER_SILENT.load(Ordering::Relaxed) {
            return None;
        }
        if ticks() - start > REPLY_WAIT_SECONDS * ticks_per_second() {
            crate::log!(
                "stream: no pixels for the map tile read {ticket}; the next reads do not wait until {} answers again",
                crate::own_device::host_program()
            );
            HELPER_SILENT.store(true, Ordering::Relaxed);
            return None;
        }
        wait_a_moment();
    }
}

// The message memory of a stream (its layout: `stream_format`, `MESSAGES_*`): the host writes
// messages of its extension into it (`Extension::messages` of the crate). The plugin reads
// them at the end of each frame and gives each one to MGE XE (`link_client::stream_message`).

/// The data bytes of the message memory that the plugin makes.
const MESSAGES_BYTES: usize = 64 * 1024;

struct Messages {
    mapping: isize,
    base: *mut u8,
}

impl Messages {
    unsafe fn create(name: &str) -> Option<Messages> {
        let mut text = format!("{name}{MESSAGES_MEMORY}").into_bytes();
        text.push(0);
        let mapping = CreateFileMappingA(
            -1,
            core::ptr::null(),
            4,
            0,
            (MESSAGES_BYTES + MESSAGES_HEAD) as u32,
            text.as_ptr(),
        );
        if mapping == 0 {
            return None;
        }
        let base = MapViewOfFile(mapping, 0xF001F, 0, 0, 0);
        if base.is_null() {
            CloseHandle(mapping);
            return None;
        }
        core::ptr::write_bytes(base, 0, MESSAGES_HEAD);
        (base.add(MESSAGES_CAPACITY) as *mut u32).write(MESSAGES_BYTES as u32);
        (base as *mut u32).write_volatile(MESSAGES_MAGIC);
        Some(Messages { mapping, base })
    }

    unsafe fn counter(&self, offset: usize) -> &core::sync::atomic::AtomicU64 {
        &*(self.base.add(offset) as *const core::sync::atomic::AtomicU64)
    }

    /// The messages that the host wrote since the last call.
    unsafe fn take(&mut self) -> Vec<(u32, Vec<u8>)> {
        let written = self.counter(MESSAGES_WRITTEN).load(Ordering::Acquire);
        let mut read = self.counter(MESSAGES_READ).load(Ordering::Relaxed);
        let mut out = Vec::new();
        let byte = |at: u64| self.base.add(MESSAGES_HEAD + (at % MESSAGES_BYTES as u64) as usize).read();
        let word = |at: u64| u32::from_le_bytes([byte(at), byte(at + 1), byte(at + 2), byte(at + 3)]);
        while written - read >= 8 {
            let (id, length) = (word(read), word(read + 4) as u64);
            if written - read < 8 + length {
                break;
            }
            out.push((id, (0..length).map(|n| byte(read + 8 + n)).collect()));
            read += 8 + length;
        }
        self.counter(MESSAGES_READ).store(read, Ordering::Release);
        out
    }

    unsafe fn close(&mut self) {
        UnmapViewOfFile(self.base);
        CloseHandle(self.mapping);
    }
}

enum Sink {
    File(BufWriter<File>),
    Ring(Ring),
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Off,
    /// The number of frames that are left of the warm-up.
    Warmup(u32),
    /// The number of frames that are left of the record.
    Record(u32),
}

/// A file that gets a copy of the records of a direct stream, and what belongs to that file: it
/// all goes when the file ends, by any way.
struct Tee {
    out: BufWriter<File>,
    /// The frames that are left for the file.
    left: u32,
    /// The longest frame of the file, in ticks of the performance counter.
    worst_frame: i64,
    textures: FileTextures,
}

/// The revision of a texture that the file got from the stream: its first naming notes the
/// revision.
const REVISION_UNKNOWN: u32 = u32::MAX;

/// What a capture file has of the textures and surfaces, by the handle of the stream. A capture
/// leaves the game's textures as they are, so a texture from before the file comes into the
/// file when a material first names it ([`name_texture`]).
#[derive(Default)]
struct FileTextures {
    /// The handles in the file, with the revision of the pixels.
    have: HashMap<u32, u32>,
    /// The textures that could not come into the file: a naming tries each once.
    lacking: HashSet<u32>,
    /// The handles named by a record of the file that the file lacks, each logged once.
    named_lacking: HashSet<u32>,
    /// The handle that the game's thread reads for the file, outside the lock, and whether its
    /// TEXTURE_GONE came meanwhile: a later texture can have the handle.
    reading: Option<u32>,
    reading_gone: bool,
    read: u32,
    read_again: u32,
    lacks: [u32; 4],
    /// The namings at which the thread held the device lock: no read there.
    lock_held: u32,
    records_naming_lacking: u32,
}

impl FileTextures {
    /// Keeps the set current with a record that goes into the file.
    fn note_record(&mut self, tag: u32, parts: &[&[u8]]) {
        let word = |i: usize| {
            parts
                .first()
                .and_then(|p| p.get(i * 4..i * 4 + 4))
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        match tag {
            tag::TEXTURE => {
                if let Some(handle) = word(0) {
                    self.have.insert(handle, REVISION_UNKNOWN);
                }
            }
            tag::TEXTURE_GONE => {
                if let Some(handle) = word(0) {
                    self.have.remove(&handle);
                    self.lacking.remove(&handle);
                    self.named_lacking.remove(&handle);
                    self.reading_gone |= self.reading == Some(handle);
                }
            }
            tag::CALL => {
                if matches!(
                    word(0),
                    Some(
                        CALL_CREATE_TEXTURE
                            | CALL_TEXTURE_LEVEL
                            | CALL_CUBE_FACE
                            | CALL_CREATE_IMAGE_SURFACE
                            | CALL_CREATE_DEPTH_BUFFER
                            | CALL_GET_RENDER_TARGET
                            | CALL_GET_DEPTH_BUFFER
                    )
                ) {
                    if let Some(handle) = word(2) {
                        self.have.insert(handle, REVISION_UNKNOWN);
                    }
                }
            }
            _ => {}
        }
    }

    /// The handles that a record names under the device lock (0 for none), and the record's
    /// name. A material goes through [`name_texture`]; these cannot read, so they count.
    fn named_by(tag: u32, parts: &[&[u8]]) -> ([u32; 2], &'static str) {
        let word = |i: usize| {
            parts
                .first()
                .and_then(|p| p.get(i * 4..i * 4 + 4))
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        // A CALL: the index, the result, the handle, the count, the arguments.
        const CALL_ARGUMENTS: usize = 4;
        match tag {
            tag::DRAW_UP => ([word(0), 0], "DRAW_UP"),
            tag::COPY_TILE => ([word(1), word(2)], "COPY_TILE"),
            tag::READ_PIXELS => ([word(1), 0], "READ_PIXELS"),
            tag::CALL if word(0) == CALL_COPY_PIXELS => ([word(CALL_ARGUMENTS), word(CALL_ARGUMENTS + 3)], "COPY_PIXELS"),
            tag::CALL if word(0) == CALL_RENDER_TARGET => {
                ([word(CALL_ARGUMENTS), word(CALL_ARGUMENTS + 1)], "RENDER_TARGET")
            }
            _ => ([0, 0], ""),
        }
    }

    /// Counts a record that names a handle the file lacks, and gives each such handle once for
    /// the log. `exempt`: the back buffer and the depth buffer, which a file does not hold.
    fn note_named(&mut self, tag: u32, parts: &[&[u8]], exempt: [u32; 2]) -> Vec<(u32, &'static str)> {
        let (handles, name) = Self::named_by(tag, parts);
        let mut first_times = Vec::new();
        for handle in handles {
            if handle != 0 && !exempt.contains(&handle) && !self.have.contains_key(&handle) {
                self.records_naming_lacking += 1;
                if self.named_lacking.insert(handle) {
                    first_times.push((handle, name));
                }
            }
        }
        first_times
    }

    /// [`Self::wants`] with no change: a texture of the file with an unknown revision is not
    /// wanted, and its revision stays unknown.
    fn would_want(&self, handle: u32, revision: u32) -> bool {
        if self.lacking.contains(&handle) {
            return false;
        }
        match self.have.get(&handle) {
            None => true,
            Some(&seen) => seen != REVISION_UNKNOWN && seen != revision,
        }
    }

    /// True when a naming with this revision must read the texture for the file.
    fn wants(&mut self, handle: u32, revision: u32) -> bool {
        if self.lacking.contains(&handle) {
            return false;
        }
        match self.have.get_mut(&handle) {
            None => true,
            Some(seen) if *seen == REVISION_UNKNOWN => {
                *seen = revision;
                false
            }
            Some(seen) => *seen != revision,
        }
    }

    fn report(&self) -> String {
        let [unreadable, no_source, no_file, not_read] = self.lacks;
        format!(
            "capture: the textures of the file: {} read at a naming, {} read again for a new revision; lacking: {unreadable} unreadable, {no_source} with no source, {no_file} whose file did not open, {not_read} not read; {} namings with the lock held; {} records name a handle the file lacks",
            self.read, self.read_again, self.lock_held, self.records_naming_lacking
        )
    }
}

struct State {
    phase: Phase,
    /// The frames of the record. 0 for a stream: it has no end.
    frames: u32,
    /// At the end of the warm-up the plugin becomes the host of the render link.
    own_host: bool,
    /// The stream started with the device of the plugin: each buffer got the recorder when
    /// the game made it, and each buffer of a draw is in the stream.
    direct: bool,
    out: Option<Sink>,
    reply: Option<Reply>,
    tiles: Option<Tiles>,
    messages: Option<Messages>,
    /// A file that gets a copy of the records of a direct stream. While `tee_only`, the records
    /// go into the file only: the snapshot of the resources at its start.
    tee: Option<Tee>,
    /// The file from the stream stays open when its frames are done: it takes the resource
    /// records only, until `tee_frames` asks for frames again. See `tee`.
    tee_hold: bool,
    /// The textures whose content changed while the file holds, by serial: their content
    /// goes into the file once, when frames are asked for.
    tee_dirty: HashSet<u32>,
    /// The geometry and material records that came while the file held: the plugin sends
    /// them again at the next frames.
    tee_dirty_geometry: HashSet<u32>,
    tee_dirty_material: HashSet<u32>,
    tee_only: bool,
    /// The header record of a direct stream ([`header_record`]), for the file.
    header: Vec<u8>,
    /// The geometry data and the skin instances of the draws of the warm-up.
    geometry: HashSet<(u32, u32)>,
    /// The image surfaces: surfaces in system memory, where the game changes pixels.
    image_surfaces: HashSet<u32>,
    /// The object of the draws that follow.
    object: (u32, u32),
    records: u64,
    bytes: u64,
    frames_done: u32,
    /// The time of the game thread in this module during the record, in ticks.
    spent: i64,
    failed: bool,
}

static STATE: LockCell<Option<State>> = LockCell::new(None);
/// The warm-up or the record is in progress.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The record is in progress.
static RECORDING: AtomicBool = AtomicBool::new(false);

#[track_caller]
fn state<'a>(lock: &'a DeviceLock) -> Option<Open<'a, State>> {
    STATE.get(lock).filter_map(Option::as_mut)
}

#[inline]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

#[cfg(not(test))]
#[inline]
pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

/// In a test: recording on this thread only, while it collects the ids of its deletes.
#[cfg(test)]
pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed) || TEST_DELETES.with(|deletes| deletes.borrow().is_some())
}

#[cfg(test)]
thread_local! {
    static TEST_DELETES: core::cell::RefCell<Option<Vec<u32>>> = const { core::cell::RefCell::new(None) };
}

/// For a test: starts collecting the ids of this thread's `instance_delete` (true), or ends
/// that (false). Gives the ids collected.
#[cfg(test)]
pub fn test_record_deletes(on: bool) -> Vec<u32> {
    TEST_DELETES
        .with(|deletes| deletes.replace(on.then(Vec::new)))
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    static TEST_RECORDS: core::cell::RefCell<Option<Vec<(u32, u32)>>> = const { core::cell::RefCell::new(None) };
}

/// For a test: starts collecting this thread's records (true), or ends that (false). Gives the
/// tag and the first word (0 without one) of each record collected, in their order.
#[cfg(test)]
pub fn test_record_tags(on: bool) -> Vec<(u32, u32)> {
    TEST_RECORDS
        .with(|records| records.replace(on.then(Vec::new)))
        .unwrap_or_default()
}

/// Makes the capture file at `path`, and its folder first when the folder is missing (the
/// captures of the key go into `nirender-captures\` of the game folder, which no install
/// makes).
fn create_capture_file(path: &str) -> Result<File, String> {
    if let Some(folder) = std::path::Path::new(path)
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    File::create(path).map_err(|error| format!("{path}: {error}"))
}

/// Starts a capture into `path`: `warmup` frames, then `frames` frames of record.
pub unsafe fn start(t: &MainThread, path: &str, warmup: u32, frames: u32) -> Result<(), String> {
    let lock = crate::sync::device_lock();
    if active() && state(&lock).is_some_and(|s| s.direct && s.tee.is_none()) {
        return tee(t, &lock, path, frames);
    }
    if active() {
        return Err("a capture is in progress".into());
    }
    let file = create_capture_file(path)?;
    let mut out = BufWriter::with_capacity(1 << 20, file);
    out.write_all(MAGIC).map_err(|error| error.to_string())?;
    begin(&lock, Sink::File(out), warmup, frames.max(1));
    crate::log!("capture: start, {warmup} frames of warm-up, {frames} frames of record, into {path}");
    Ok(())
}

/// Starts a capture file from a direct stream: the file gets the header, the render states
/// and all resources of the own host as they are now, and then a copy of each record of
/// the stream for `frames` frames. The file plays alone, as a capture of the other kind. The
/// end of its first main view's world scene sends the instances of the table that the scene
/// did not draw (`instance_stream::prologue`, W863): the file holds the live helper's table.
///
/// With 0 frames the file holds: it takes only the records that make or change resources,
/// until `tee_frames` asks for frames, and it ends with `tee_end`. A tour of a test level
/// records two frames at each stop into one file, and the textures and the geometry that
/// the game makes between the stops are in the file once.
unsafe fn tee(t: &MainThread, lock: &DeviceLock, path: &str, frames: u32) -> Result<(), String> {
    let file = create_capture_file(path)?;
    let mut out = BufWriter::with_capacity(1 << 20, file);
    out.write_all(MAGIC).map_err(|error| error.to_string())?;
    // Before the file opens: these reads are records for the helper, not for the file.
    #[cfg(not(test))]
    let pictures = crate::own_host::rendered_pictures();
    let header = {
        let Some(mut s) = state(&lock) else {
            return Err("no stream".into());
        };
        s.tee = Some(Tee {
            out,
            left: frames.max(1),
            worst_frame: 0,
            textures: FileTextures::default(),
        });
        FILE_OPEN.store(true, Ordering::Relaxed);
        s.tee_hold = frames == 0;
        s.tee_only = true;
        s.header.clone()
    };
    write(tag::HEADER, &[&header]);
    write_kept(&lock);
    #[cfg(not(test))]
    {
        crate::own_host::snapshot();
        for picture in &pictures {
            crate::own_host::write_picture(picture);
        }
    }
    resend_all(t, "a capture file starts");
    if let Some(mut s) = state(&lock) {
        s.tee_only = false;
        if s.tee_hold {
            if let Some(tee) = s.tee.as_mut() {
                tee.left = 0;
            }
        }
        // The geometry of the game goes into the file as the game makes it again: the purge
        // runs at the next Present, outside the device lock and with the cell worker stalled
        // (`run_pending_purge`). The textures stay as they are: a source texture comes into
        // the file at its naming (`name_texture`), a rendered texture with the snapshot.
        let _ = s;
        PURGE_PENDING.store(true, Ordering::Release);
    }
    crate::log!("capture: a file from the stream, {frames} frames, into {path}");
    Ok(())
}

/// Asks a file from the stream that holds for `frames` frames more. The render states go
/// into the file first, as they are now: a frame that was not recorded can have changed
/// them. Returns false without such a file.
pub unsafe fn tee_frames(t: &MainThread, frames: u32) -> bool {
    let lock = crate::sync::device_lock();
    {
        let Some(mut s) = state(&lock) else { return false };
        if !s.tee_hold || s.tee.is_none() {
            return false;
        }
        if let Some(tee) = s.tee.as_mut() {
            tee.left = frames.max(1);
        }
    }
    // The content of the buffers and textures that changed while the file held, as it is
    // now, once each.
    let dirty: Vec<u32> = state(&lock).map(|mut s| s.tee_dirty.drain().collect()).unwrap_or_default();
    #[cfg(not(test))]
    for serial in dirty {
        crate::own_host::write_texture(serial);
    }
    #[cfg(test)]
    drop(dirty);
    // The geometry and material records of the hold: forgotten, so that the next draw of
    // each sends it again, into the frames.
    let geometry: Vec<u32> = state(&lock)
        .map(|mut s| s.tee_dirty_geometry.drain().collect())
        .unwrap_or_default();
    crate::geometry_stream::forget(t, &geometry);
    let material: Vec<u32> = state(&lock)
        .map(|mut s| s.tee_dirty_material.drain().collect())
        .unwrap_or_default();
    crate::material_stream::forget(t, &material);
    // The chains of the texture effects do not go into the file during a hold: all of them again,
    // into the frames (the replay of run 20261102-062618-hob-turn-tour had none, and drew those
    // stages with zero matrices).
    crate::effect_chain::reset(t);
    // The lights change in most frames: all of them again, into the frames.
    crate::light_stream::reset(t);
    // The land grid goes again, so that the file has it before the next cell change.
    crate::land_grid::reset(t);
    crate::map_casts::reset(t);
    crate::instance_stream::reset(t, "a capture file that holds takes its frames");
    true
}

/// Forgets what every stream module sent, so that each sends its state again: a capture file
/// starts, or a new helper took over. The one list of the modules for both (the third reset, of a
/// file that holds, forgets only part of it: `tee_frames`). Until 2026-12-21 the two
/// lists were written apart, and the one of a new helper had no `map_casts`: its marks were not
/// sent again until they changed.
///
/// # Safety
///
/// On the main thread (`t`), as its callers.
unsafe fn resend_all(t: &MainThread, why: &str) {
    crate::geometry_stream::reset(t);
    crate::material_stream::reset(t);
    crate::effect_chain::reset(t);
    crate::light_stream::reset(t);
    crate::land_grid::reset(t);
    crate::map_casts::reset(t);
    crate::view_options::reset();
    crate::instance_stream::reset(t, why);
}

/// Ends a file from the stream that holds.
pub unsafe fn tee_end() {
    let lock = crate::sync::device_lock();
    if let Some(mut s) = state(&lock) {
        s.tee_hold = false;
        s.tee_dirty.clear();
        s.tee_dirty_geometry.clear();
        s.tee_dirty_material.clear();
        end_tee(&mut s);
    };
}

/// A record that makes a resource, or changes one in a way that has no content: a file that
/// holds takes these between its frames, so that the resources of a recorded frame are in
/// the file. The content of buffers and textures comes once, at the frames. The deletion of
/// a retained instance counts too: the file has the instance from an earlier frame, and a
/// release sends again only the instances the engine displays.
/// Engine-rules R14 (the skill wgpu-renderer-dev).
fn resource_record(tag: u32) -> bool {
    matches!(
        tag,
        tag::TEXTURE
            | tag::TEXTURE_COMPANIONS
            | tag::CALL
            | tag::INSTANCE_DELETE
            | tag::TEXTURE_GONE
            | tag::GEOMETRY_GONE
            | tag::MATERIAL_GONE
            | tag::EFFECT_CHAIN_GONE
    )
}

/// Ends the capture file of a direct stream.
unsafe fn end_tee(s: &mut State) {
    FILE_OPEN.store(false, Ordering::Relaxed);
    if let Some(mut tee) = s.tee.take() {
        crate::log!("{}", tee.textures.report());
        let ok = tee.out.flush().is_ok();
        let worst = tee.worst_frame as f64 * 1000.0 / ticks_per_second() as f64;
        crate::log!("capture: the file from the stream is complete, ok {ok}; the worst frame of the file {worst:.1} ms");
    }
}

/// Starts a stream into a ring of `megabytes` in shared memory with the name `name`. It
/// goes on until `stop`, or until the host does not read for some seconds.
///
/// With `own_host`, the plugin becomes the host of the render link at the end of the warm-up:
/// from then on no call of the game gets to a D3D device, and the stream is the only picture.
pub unsafe fn start_stream(name: &str, megabytes: u32, warmup: u32, own_host: bool) -> Result<(), String> {
    let lock = crate::sync::device_lock();
    if active() {
        return Err("a capture is in progress".into());
    }
    begin(&lock, Sink::Ring(Ring::create(name, megabytes)?), warmup, 0);
    if let Some(mut s) = state(&lock) {
        s.own_host = own_host;
        // Room for the back buffer, and for a rendered texture of 1024 x 1024.
        let renderer = crate::engine::renderer();
        let size: [u32; 2] = if renderer != 0 {
            rd(renderer, BACK_BUFFER_SIZE)
        } else {
            [0, 0]
        };
        s.reply = Reply::create(name, (size[0] as usize * size[1] as usize * 4).max(1024 * 1024 * 4));
        s.tiles = Tiles::create(name);
    }
    crate::log!(
        "stream: start, {warmup} frames of warm-up, a ring of {megabytes} MB with the name {name}, own host {own_host}"
    );
    Ok(())
}

/// Starts a stream that has all of the life of the device: the device is the one of the
/// plugin, and the stream starts when the game makes it. No warm-up: each resource that the
/// game makes after this is in the stream.
pub unsafe fn start_direct(name: &str, megabytes: u32, width: u32, height: u32, window: u32) -> Result<(), String> {
    let lock = crate::sync::device_lock();
    if active() {
        return Err("a capture is in progress".into());
    }
    begin(&lock, Sink::Ring(Ring::create(name, megabytes)?), 1, 0);
    if let Some(mut s) = state(&lock) {
        s.direct = true;
        s.phase = Phase::Record(0);
        s.reply = Reply::create(name, (width as usize * height as usize * 4).max(1024 * 1024 * 4));
        s.tiles = Tiles::create(name);
        s.messages = Messages::create(name);
    }
    RECORDING.store(true, Ordering::Relaxed);
    let header = header_record(width, height, window);
    if let Some(mut s) = state(&lock) {
        s.header = header.clone();
    }
    write(tag::HEADER, &[&header]);
    write_kept(&lock);
    crate::log!("stream: start with the device, a ring of {megabytes} MB with the name {name}");
    Ok(())
}

/// A new helper took over after a failure (`own_device::restart`, W849), on the stream that
/// `start_direct` started: it has nothing of the stream before. After the HEADER and the kept
/// records, it gets what a capture file that starts in the middle of a stream gets (`tee`): the
/// resources of the own host, the tables of the modules from the start, and the purge at the
/// next Present, which makes the game send its geometry and its textures again. The pictures
/// of the rendered textures were in the helper that failed: the purge makes those textures
/// again. MGE XE gets a message and sends its own state again at its next Present.
///
/// # Safety
///
/// On the main thread (`t`), outside the device lock, after `start_direct`. The resets change
/// tables of the main thread and the set of `world_lights` under its own lock;
/// `own_host::snapshot` takes the device lock itself.
pub unsafe fn restarted(t: &MainThread) {
    #[cfg(not(test))]
    {
        crate::link_client::stream_message(crate::stream_format::MESSAGE_STREAM_RESTARTED, &[]);
        crate::own_host::snapshot();
    }
    resend_all(t, "a new helper took over");
    // At the next Present, outside the device lock and with the cell worker stalled
    // (`run_pending_purge`).
    PURGE_TEXTURES.store(true, Ordering::Relaxed);
    PURGE_PENDING.store(true, Ordering::Release);
    crate::log!("stream: a new helper took over: the resources of the own host went to it, the tables start again, and the purge at the next Present sends the geometry and the textures again");
}

/// The game made its renderer again at `width` x `height` with the device of the stream (a
/// second `CreateDevice`): a SIZE record, and the kept HEADER, which a capture file that starts
/// later begins with, takes the size. The reply memory grows when a read needs it
/// (`Reply::grow`).
///
/// # Safety
///
/// On the render thread of the game, as the other writes of the stream.
pub unsafe fn resize(width: u32, height: u32, window: u32) {
    let lock = crate::sync::device_lock();
    if !recording() {
        return;
    }
    if let Some(mut s) = state(&lock) {
        if s.header.len() >= crate::stream_format::HEADER_WINDOW_AT + 4 {
            s.header[crate::stream_format::HEADER_WIDTH_AT..crate::stream_format::HEADER_WIDTH_AT + 4]
                .copy_from_slice(&width.to_le_bytes());
            s.header[crate::stream_format::HEADER_HEIGHT_AT..crate::stream_format::HEADER_HEIGHT_AT + 4]
                .copy_from_slice(&height.to_le_bytes());
            s.header[crate::stream_format::HEADER_WINDOW_AT..crate::stream_format::HEADER_WINDOW_AT + 4]
                .copy_from_slice(&window.to_le_bytes());
        }
    }
    let mut size = [0u8; 12];
    size[0..4].copy_from_slice(&width.to_le_bytes());
    size[4..8].copy_from_slice(&height.to_le_bytes());
    size[8..12].copy_from_slice(&window.to_le_bytes());
    write(tag::SIZE, &[&size]);
    crate::log!("stream: the picture is now {width} x {height} (the game made its renderer again)");
}

unsafe fn begin(lock: &DeviceLock, out: Sink, warmup: u32, frames: u32) {
    // The options of the views go again to a stream or a file that starts now.
    crate::view_options::reset();
    *STATE.get(lock) = Some(State {
        phase: Phase::Warmup(warmup.max(1)),
        frames,
        own_host: false,
        direct: false,
        out: Some(out),
        reply: None,
        tiles: None,
        messages: None,
        tee: None,
        tee_hold: false,
        tee_dirty: HashSet::default(),
        tee_dirty_geometry: HashSet::default(),
        tee_dirty_material: HashSet::default(),
        tee_only: false,
        header: Vec::new(),
        geometry: HashSet::default(),
        image_surfaces: HashSet::default(),
        object: (0, 0),
        records: 0,
        bytes: 8,
        frames_done: 0,
        spent: 0,
        failed: false,
    });
    // With the rig, the recorder on the buffers notes each lock of a buffer.
    #[cfg(feature = "rig")]
    crate::resource::enable(true);
    ACTIVE.store(true, Ordering::Relaxed);
}

/// A writer found that the host program ended while the ring was full, or the plugin ended it
/// there, possibly on another thread: the main thread ends the stream at the end of its frame
/// (`frame_end`).
static STOP_ASKED: AtomicBool = AtomicBool::new(false);

/// What a stop of a capture ends (`nirender.captureStop`, W452). It never ends the stream: the
/// stream of the plugin's own device is the renderer, and `nirender.streamEnd` ends it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum StopTarget {
    /// No capture into a file is in progress; a stream goes on.
    Nothing,
    /// The capture file of a direct stream; the stream goes on.
    Tee,
    /// A capture into a file without a stream: all of it ends.
    File,
}

/// The kind of the sink of a capture, for [`stop_target`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum SinkKind {
    File,
    Ring,
}

/// What a stop of a capture ends, from the phase, the sink and the capture file of a stream.
fn stop_target(phase_off: bool, sink: Option<SinkKind>, tee_open: bool) -> StopTarget {
    if phase_off {
        return StopTarget::Nothing;
    }
    match sink {
        Some(SinkKind::File) => StopTarget::File,
        Some(SinkKind::Ring) if tee_open => StopTarget::Tee,
        Some(SinkKind::Ring) | None => StopTarget::Nothing,
    }
}

/// Ends a capture into a file: the capture file of a stream (the stream goes on), or a capture
/// without a stream. With no capture into a file in progress it writes one line and ends
/// nothing.
pub unsafe fn stop_capture() {
    let target = {
        let lock = crate::sync::device_lock();
        let found = match state(&lock) {
            None => StopTarget::Nothing,
            Some(s) => {
                let sink = s.out.as_ref().map(|out| match out {
                    Sink::File(_) => SinkKind::File,
                    Sink::Ring(_) => SinkKind::Ring,
                });
                stop_target(s.phase == Phase::Off, sink, s.tee.is_some())
            }
        };
        found
    };
    match target {
        StopTarget::Nothing => crate::log!("captureStop: no capture into a file is in progress; the stream goes on"),
        StopTarget::Tee => tee_end(),
        StopTarget::File => stop(),
    }
}

#[cfg(test)]
mod stop_tests {
    use super::{stop_target, SinkKind, StopTarget};

    /// A stop with nothing to stop ends nothing: no capture started, or one that ended.
    #[test]
    fn a_stop_without_a_capture_ends_nothing() {
        assert_eq!(stop_target(true, None, false), StopTarget::Nothing);
        assert_eq!(stop_target(true, Some(SinkKind::File), false), StopTarget::Nothing);
        assert_eq!(stop_target(true, Some(SinkKind::Ring), true), StopTarget::Nothing);
    }

    /// W452 (trap T111): a stream whose capture file has ended goes on after a stop.
    #[test]
    fn a_stop_never_ends_the_stream() {
        assert_eq!(stop_target(false, Some(SinkKind::Ring), false), StopTarget::Nothing);
        assert_eq!(stop_target(false, Some(SinkKind::Ring), true), StopTarget::Tee);
    }

    /// A capture into a file without a stream ends whole.
    #[test]
    fn a_stop_ends_a_capture_into_a_file() {
        assert_eq!(stop_target(false, Some(SinkKind::File), false), StopTarget::File);
    }

    /// The second stop finds what the first left: the capture file of the stream gone, or the
    /// phase off. It ends nothing.
    #[test]
    fn a_second_stop_ends_nothing() {
        assert_eq!(stop_target(false, Some(SinkKind::Ring), true), StopTarget::Tee);
        assert_eq!(stop_target(false, Some(SinkKind::Ring), false), StopTarget::Nothing);
        assert_eq!(stop_target(false, Some(SinkKind::File), false), StopTarget::File);
        assert_eq!(stop_target(true, None, false), StopTarget::Nothing);
    }
}

/// Ends the capture or the stream.
pub unsafe fn stop() {
    let lock = crate::sync::device_lock();
    // The main thread ends the stream (`call` asks it from another thread); the proof is for
    // the report of the table, which only the main thread opens.
    let proof = MainThread::here();
    let Some(mut s) = state(&lock) else { return };
    if s.phase == Phase::Off {
        return;
    }
    RECORDING.store(false, Ordering::Relaxed);
    ACTIVE.store(false, Ordering::Relaxed);
    s.phase = Phase::Off;
    end_tee(&mut s);
    match s.out.take() {
        Some(Sink::File(mut out)) => s.failed |= out.flush().is_err(),
        Some(Sink::Ring(mut ring)) => {
            crate::log!(
                "stream: the game waited {:.1} ms in all for room in the ring, and {:.1} ms in all for {program} at the ends of the frames; it woke {program} {} times; its {} waits for a read of {program} ended by the event of {program} {} times",
                ring.waited as f64 * 1000.0 / ticks_per_second() as f64,
                ring.paced as f64 * 1000.0 / ticks_per_second() as f64,
                ring.wakes.iter().sum::<u64>(),
                ring.read_waits,
                ring.read_wakes,
                program = crate::own_device::host_program()
            );
            if let Some(batch) = ring.wake_batch {
                let wakes = ring.wakes;
                crate::log!(
                    "stream: the wake for a batch of {batch} bytes ({}): {:.2} wakes a frame in {} frames; {} at a full batch, {} after a frame's end, {} at a record that the game waits for, {} at a full ring",
                    WAKE_BATCH_SWITCH,
                    wakes.iter().sum::<u64>() as f64 / s.frames_done.max(1) as f64,
                    s.frames_done,
                    wakes[Wake::Batch as usize],
                    wakes[Wake::FrameEnd as usize],
                    wakes[Wake::Waited as usize],
                    wakes[Wake::FullRing as usize]
                );
            }
            crate::log!("stream: {}", crate::sync::lock_wait_report());
            if ring.split_textures > 0 || ring.dropped > 0 {
                crate::log!(
                    "stream: {} textures sent level by level (their one record did not fit the ring); {} records dropped for the ring's size, the largest {} bytes",
                    ring.split_textures,
                    ring.dropped,
                    ring.largest_dropped
                );
            }
            ring.close();
            if let Some(mut reply) = s.reply.take() {
                crate::log!(
                    "stream: {} pixel reads, the game waited {:.1} ms in all for them",
                    reply.requests,
                    reply.waited as f64 * 1000.0 / ticks_per_second() as f64
                );
                reply.close();
            }
            if let Some(mut tiles) = s.tiles.take() {
                crate::log!("stream: {}", crate::map_tiles::report());
                crate::log!("stream: {}", crate::map_fog::report());
                crate::log!("stream: {}", crate::world_walk::report());
                crate::log!(
                    "stream: render targets: {} calls of SetRenderTarget refused by the port, with no event",
                    crate::link_client::target_refusals()
                );
                crate::log!("stream: {}", crate::shape_stream::scene_fog_line());
                crate::log!("stream: {}", crate::queue_flush::report());
                tiles.close();
            }
            if let Some(mut messages) = s.messages.take() {
                messages.close();
            }
        }
        None => {}
    }
    #[cfg(not(test))]
    {
        if crate::own_host::active() {
            crate::log!("{}", crate::own_host::report());
        }
    }
    crate::log!("threads: {}", crate::sync::census_text().replace('\n', "; "));
    if let Some(t) = proof.as_ref() {
        crate::log!("{}", crate::geometry_stream::report(t));
        crate::log!("{}", crate::ports::geometry::crossings_report());
        for line in crate::geometry_stream::census_report(t) {
            crate::log!("{line}");
        }
        crate::log!("{}", crate::material_stream::report(t));
        crate::log!("{}", crate::light_stream::report(t));
        crate::log!("{}", crate::world_lights::report());
        crate::log!("{}", crate::shape_stream::report(t));
        if let Some(line) = crate::effect_cache_count::report(t) {
            crate::log!("{line}");
        }
        crate::log!("{}", crate::scene_kinds::line(t));
        crate::log!("{}", crate::instance_stream::report(t));
    }
    crate::log!(
        "capture: end, {} frames, {} records, {} bytes, {:.3} ms of the game thread for each frame{}",
        s.frames_done,
        s.records,
        s.bytes,
        s.spent as f64 * 1000.0 / ticks_per_second() as f64 / s.frames_done.max(1) as f64,
        if s.failed { ", with a write error" } else { "" }
    );
}

/// A draw with its vertices in the call.
pub unsafe fn draw_up(texture: u32, vertex_format: u32, stride: u32, primitive_type: u32, primitives: u32, vertices: &[u8]) {
    write(
        tag::DRAW_UP,
        &[
            words(&[stream_handle(texture), vertex_format, stride, primitive_type, primitives]),
            vertices,
        ],
    );
}

/// The bit of the number of an extension record that marks a state, not an event: the
/// stream keeps the last record of each such number and writes it again at the start of a
/// stream and of a capture file, so they have the state that was set before them. The record
/// has the number without the bit.
pub const EXTENSION_KEPT: u32 = 0x8000_0000;

/// The last record of each number with [`EXTENSION_KEPT`], without the bit.
static KEPT: LockCell<Vec<(u32, Vec<u8>)>> = LockCell::new(Vec::new());

/// Data of another program for its part in the renderer. See [`tag::EXTENSION`].
pub unsafe fn extension(id: u32, bytes: &[u8]) {
    let lock = crate::sync::device_lock();
    let id = if id & EXTENSION_KEPT != 0 {
        let id = id & !EXTENSION_KEPT;
        let kept = &mut *KEPT.get(&lock);
        kept.retain(|(known, _)| *known != id);
        kept.push((id, bytes.to_vec()));
        id
    } else {
        id
    };
    write(tag::EXTENSION, &[words(&[id]), bytes]);
}

/// Writes the kept extension records and the gamma ramp again, after the header of a stream
/// or of a file.
unsafe fn write_kept(lock: &DeviceLock) {
    let kept = (*KEPT.get(&lock)).clone();
    for (id, bytes) in kept {
        write(tag::EXTENSION, &[words(&[id]), &bytes]);
    }
    if let Some(ramp) = (*GAMMA.get(&lock)).clone() {
        write(tag::GAMMA_RAMP, &[&ramp]);
    }
}

/// The bytes of a `D3DGAMMARAMP`: 256 u16 for each of red, green and blue.
pub const GAMMA_RAMP_BYTES: usize = 3 * 256 * core::mem::size_of::<u16>();

/// The last gamma ramp of the device, or [`None`] before the first.
static GAMMA: LockCell<Option<Vec<u8>>> = LockCell::new(None);

/// The device has a new gamma ramp (`SetGammaRamp`): kept for `gamma_ramp_now`, and sent.
pub unsafe fn gamma_ramp(ramp: &[u8; GAMMA_RAMP_BYTES]) {
    let lock = crate::sync::device_lock();
    *GAMMA.get(&lock) = Some(ramp.to_vec());
    write(tag::GAMMA_RAMP, &[ramp]);
}

/// The gamma ramp of the device: the last one set, else the identity (`i * 257`).
pub unsafe fn gamma_ramp_now() -> Vec<u8> {
    let lock = crate::sync::device_lock();
    let ramp = (*GAMMA.get(&lock)).clone().unwrap_or_else(|| {
        (0..GAMMA_RAMP_BYTES / 2)
            .flat_map(|at| ((at % 256) as u16 * 257).to_le_bytes())
            .collect()
    });
    ramp
}

/// Asks the host of the stream for a picture file of the frame in progress.
pub unsafe fn shot(path: &str) {
    write(tag::SHOT, &[path.as_bytes()]);
}

/// The totals at the last `OVERLAY` record: the time of the record in ticks, the frames
/// since it, and the ticks in the stream, the ms in the ports and the ticks in waits.
static OVERLAY_LAST: LockCell<(i64, u32, i64, f64, i64)> = LockCell::new((0, 0, 0, 0.0, 0));

/// Turns the debug overlay of the host program on or off (to the other state without a
/// value) and tells the host program. Returns the state.
pub unsafe fn overlay(value: Option<bool>) -> bool {
    let lock = crate::sync::device_lock();
    let now = crate::overlay::set(value);
    overlay_record(&lock);
    now
}

/// The classes of the game that the helper draws itself (one bit for each `CLASS_*`), as
/// the helper wrote them into the head of the ring at its last frame. 0 without a ring
/// (a file capture, no stream): the engine then draws every class.
pub unsafe fn helper_takes() -> u32 {
    let lock = crate::sync::device_lock();
    let Some(s) = state(&lock) else { return 0 };
    match s.out.as_ref() {
        Some(Sink::Ring(ring)) => {
            (*(ring.base.add(RING_TAKES) as *const core::sync::atomic::AtomicU32)).load(Ordering::Relaxed)
        }
        _ => 0,
    }
}

/// The reach of the helper's shadow map, as the helper wrote it into the head of the ring
/// at its last frame; 0 without a ring or without shadows.
pub unsafe fn helper_shadow_reach() -> f32 {
    let lock = crate::sync::device_lock();
    let Some(s) = state(&lock) else { return 0.0 };
    match s.out.as_ref() {
        Some(Sink::Ring(ring)) => f32::from_bits(
            (*(ring.base.add(RING_SHADOW_REACH) as *const core::sync::atomic::AtomicU32)).load(Ordering::Relaxed),
        ),
        _ => 0.0,
    }
}

/// Writes an `OVERLAY` record with the numbers since the last one.
unsafe fn overlay_record(lock: &DeviceLock) {
    // The guards of the state and of the last numbers end before `write`, which opens the
    // state again.
    let (spent, waits) = {
        let Some(s) = state(&lock) else { return };
        let waits = match s.out.as_ref() {
            Some(Sink::Ring(ring)) => ring.waited + ring.paced + crate::pacing::waited(),
            _ => 0,
        };
        (s.spent, waits)
    };
    let ports = crate::shadow::port_ms();
    let body = {
        let last = &mut *OVERLAY_LAST.get(&lock);
        let frames = last.1.max(1) as f64;
        let ms = |ticks: i64| (ticks as f64 * 1000.0 / ticks_per_second() as f64 / frames) as f32;
        let body = crate::overlay::body(ms(spent - last.2), ((ports - last.3) / frames) as f32, ms(waits - last.4));
        *last = (ticks(), 0, spent, ports, waits);
        body
    };
    write(tag::OVERLAY, &[&body]);
}

/// At the end of a frame: the record of the overlay, one time in a second while it is on.
unsafe fn overlay_tick(lock: &DeviceLock) {
    // The guard of the last numbers ends before `overlay_record` opens them again.
    let due = {
        let last = &mut *OVERLAY_LAST.get(&lock);
        last.1 += 1;
        crate::overlay::on() && ticks() - last.0 >= ticks_per_second()
    };
    if due {
        overlay_record(&lock);
    }
}

/// Puts a mark with a text into the stream. See [`tag::MARK`].
pub unsafe fn mark(text: &str) {
    write(tag::MARK, &[text.as_bytes()]);
    if let Some(t) = MainThread::here() {
        let lines = crate::geometry_stream::census_take(&t);
        if !lines.is_empty() {
            crate::log!("geometry census to the mark '{text}':");
            for line in lines {
                crate::log!("{line}");
            }
        }
    }
    // Risk 42: what the plugin keeps of the locked texture levels in the game's address space,
    // and what the unlocks freed. Risk 41: the largest free block of that address space.
    let copies = crate::own_host::level_copies();
    let (dynamic_textures, dynamic_bytes) = crate::own_host::dynamic_copies();
    let frees = &crate::own_host::LEVEL_FREES;
    let largest_free = crate::overlay::largest_free_now();
    crate::log!(
        "level copies at the mark '{text}': {} levels of {} textures, {:.1} MB, of them {} dynamic textures, {:.1} MB; freed at unlock since the start: {} levels, {:.1} MB; locks of a freed level {} ({} textures made dynamic, {} read-only, {} with a rectangle); copies out of a level surface {} ({} of a freed one); largest free block {:.1} MB",
        copies.levels,
        copies.textures,
        copies.bytes as f64 / 1e6,
        dynamic_textures,
        dynamic_bytes as f64 / 1e6,
        frees.levels.load(Ordering::Relaxed),
        frees.bytes.load(Ordering::Relaxed) as f64 / 1e6,
        frees.locks_after_free.load(Ordering::Relaxed),
        frees.made_dynamic.load(Ordering::Relaxed),
        frees.read_only_locks_of_freed.load(Ordering::Relaxed),
        frees.part_locks_of_freed.load(Ordering::Relaxed),
        frees.copies_from_level.load(Ordering::Relaxed),
        frees.copies_from_freed.load(Ordering::Relaxed),
        largest_free as f64 / 1e6
    );
}

/// One line about the capture, for the scenario: the phase, the records and the bytes,
/// then the time of the game thread since the start, in ms: in this module (`stream`), in
/// the ports of the renderer (`ports`, outermost calls, with the stream time in them),
/// in waits for room in the ring (`room`) and in waits for the host program at the ends
/// of the frames (`pace`). The difference of two lines gives the numbers of one step.
pub unsafe fn status() -> String {
    let lock = crate::sync::device_lock();
    let status = match state(&lock) {
        None => "off 0 0".into(),
        Some(s) => {
            let phase = match s.phase {
                Phase::Off => "done",
                Phase::Warmup(_) => "warmup",
                Phase::Record(_) => "record",
            };
            let ms = |ticks: i64| ticks as f64 * 1000.0 / ticks_per_second() as f64;
            let (room, pace) = match s.out.as_ref() {
                Some(Sink::Ring(ring)) => (ring.waited, ring.paced),
                _ => (0, 0),
            };
            format!(
                "{phase} {} {} frames {} ms_per_frame {:.3} ms stream {:.1} ports {:.1} room {:.1} pace {:.1}{}",
                s.records,
                s.bytes,
                s.frames_done,
                ms(s.spent) / s.frames_done.max(1) as f64,
                ms(s.spent),
                crate::shadow::port_ms(),
                ms(room),
                ms(pace),
                if s.failed { " FAILED" } else { "" }
            )
        }
    };
    status
}

unsafe fn write(tag: u32, parts: &[&[u8]]) {
    write_record(tag, parts, false);
}

/// Writes a record into the stream and the file; with `file_only`, into the file alone, so
/// that the helper sees no record of it. Another thread's records go on as they are.
unsafe fn write_record(tag: u32, parts: &[&[u8]], file_only: bool) {
    #[cfg(test)]
    TEST_RECORDS.with(|records| {
        if let Some(records) = records.borrow_mut().as_mut() {
            let first = parts.first().and_then(|part| part.first_chunk::<4>());
            records.push((tag, first.map_or(0, |word| u32::from_le_bytes(*word))));
        }
    });
    let lock = crate::sync::device_lock();
    if !recording() {
        return;
    }
    let Some(mut s) = state(&lock) else { return };
    // A ring that failed ends at the end of the frame (`STOP_ASKED`): no record waits for it
    // again before then.
    if s.failed && matches!(s.out, Some(Sink::Ring(_))) {
        return;
    }
    let start = ticks();
    let length: usize = parts.iter().map(|p| p.len()).sum();
    let hold = s.tee_hold;
    // A record of a resource while the file holds: its handle is the first word. The record
    // of the end of a frame has no parts.
    if hold && s.tee.as_ref().is_some_and(|tee| tee.left == 0) && parts.first().is_some_and(|p| p.len() >= 4) {
        let handle = u32::from_le_bytes([parts[0][0], parts[0][1], parts[0][2], parts[0][3]]);
        match tag {
            tag::TEXTURE_UPDATE => {
                s.tee_dirty.insert(handle);
            }
            tag::GEOMETRY => {
                s.tee_dirty_geometry.insert(handle);
            }
            tag::MATERIAL => {
                s.tee_dirty_material.insert(handle);
            }
            _ => {}
        }
    }
    if let Some(tee) = s.tee.as_mut().filter(|tee| !hold || tee.left > 0 || resource_record(tag)) {
        tee.textures.note_record(tag, parts);
        for (handle, name) in tee.textures.note_named(tag, parts, exempt_surfaces()) {
            crate::log!("capture: {name} names the handle {handle:#x}, which the file lacks");
        }
        let mut ok =
            tee.out.write_all(&tag.to_le_bytes()).is_ok() && tee.out.write_all(&(length as u32).to_le_bytes()).is_ok();
        for part in parts {
            ok = ok && tee.out.write_all(part).is_ok();
        }
        if !ok {
            crate::log!("capture: the file from the stream failed");
            s.tee = None;
            FILE_OPEN.store(false, Ordering::Relaxed);
        }
    }
    if s.tee_only || file_only {
        return;
    }
    match s.out.as_mut() {
        Some(Sink::File(out)) => {
            let mut ok = out.write_all(&tag.to_le_bytes()).is_ok() && out.write_all(&(length as u32).to_le_bytes()).is_ok();
            for part in parts {
                ok = ok && out.write_all(part).is_ok();
            }
            s.failed |= !ok;
        }
        Some(Sink::Ring(ring)) => {
            if !ring.push(tag, parts) {
                if let Some(code) = ring.announced_refusal() {
                    crate::log!("stream: {program} announced its refusal (exit code {code}) and reads no more; the stream ends when it has ended, and the game goes on with no picture until the box of {program} closes it", program = crate::own_device::host_program());
                } else {
                    crate::log!(
                        "stream: {} ended, or akulakhan.dll ended it, while the ring was full; the stream ends",
                        crate::own_device::host_program()
                    );
                }
                s.failed = true;
                // The main thread finds the exit code at its frame end and runs the failure
                // path (`check_host`).
                // The main thread ends the stream at the end of its frame: `stop` walks the
                // tables the main thread owns and unmaps the ring it reads, and a writer can
                // be on another thread (the engine's cell worker makes textures) or hold
                // those tables open (audit finding U1-02).
                STOP_ASKED.store(true, Ordering::Release);
                return;
            }
        }
        None => return,
    }
    s.records += 1;
    s.bytes += 8 + length as u64;
    s.spent += ticks() - start;
}

// The stream is little endian, as the only target of the plugin (i686) is: the memory of a
// value is its stream bytes.
const _: () = assert!(
    cfg!(target_endian = "little"),
    "the stream writes the memory of its values as little-endian bytes"
);

/// The bytes of `values` in the stream: the memory of the values, without a copy.
fn words(values: &[u32]) -> &[u8] {
    // SAFETY: a u32 slice is valid as bytes of 4 times its length, for its lifetime.
    unsafe { core::slice::from_raw_parts(values.as_ptr() as *const u8, core::mem::size_of_val(values)) }
}

unsafe fn bytes_of<T>(value: &T) -> &[u8] {
    core::slice::from_raw_parts(value as *const T as *const u8, core::mem::size_of::<T>())
}

unsafe fn bytes_at(address: u32, length: usize) -> &'static [u8] {
    if address == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(address as usize as *const u8, length)
    }
}

pub unsafe fn scene_begin(scene: &SceneV2) {
    write(tag::SCENE_BEGIN, &[bytes_of(scene)]);
}

pub unsafe fn scene_end(flags: u32) {
    write(tag::SCENE_END, &[words(&[flags])]);
}

pub unsafe fn frame_event(kind: u32, a: u32, b: u32) {
    write(tag::FRAME_EVENT, &[words(&[kind, a, b])]);
}

/// The object packet of the draws that follow.
pub unsafe fn object(draw: &DrawV1, geometry_handle: u32, material_handle: u32) {
    let lock = crate::sync::device_lock();
    if !active() {
        return;
    }
    if let Some(mut s) = state(&lock) {
        s.object = (draw.geometry_data, draw.skin_instance);
        if !recording() {
            let object = s.object;
            s.geometry.insert(object);
            return;
        }
    }
    // The name of a NiObjectNET is a C string pointer at offset 8.
    let mut name: &[u8] = &[];
    if draw.geometry != 0 {
        let text: usize = rd(draw.geometry as usize, 8);
        if text != 0 {
            name = core::ffi::CStr::from_ptr(text as *const core::ffi::c_char).to_bytes();
        }
    }
    if geometry_handle != 0 || material_handle != 0 {
        let flags = draw.flags
            | if geometry_handle != 0 { OBJECT_HAS_GEOMETRY } else { 0 }
            | if material_handle != 0 { OBJECT_HAS_MATERIAL } else { 0 };
        write(
            tag::OBJECT,
            &[
                words(&[
                    draw.kind,
                    draw.object_class,
                    flags,
                    draw.geometry,
                    geometry_handle,
                    material_handle,
                ]),
                &name[..name.len().min(96)],
            ],
        );
    } else {
        write(
            tag::OBJECT,
            &[
                words(&[draw.kind, draw.object_class, draw.flags, draw.geometry]),
                &name[..name.len().min(96)],
            ],
        );
    }
}

/// The flags in the object record that say two more words follow: the geometry handle and
/// the material handle (each 0 when its flag is off).
pub const OBJECT_HAS_GEOMETRY: u32 = 0x100;
pub const OBJECT_HAS_MATERIAL: u32 = 0x200;

/// A shape record. See [`tag::SHAPE`]. `tail` and `bytes` follow the lights: the bones of a
/// skinned shape, or the particle words and the particles.
pub unsafe fn shape(head: &[u32; tag::SHAPE_HEAD_WORDS], lights: &[u32], tail: &[u32], bytes: &[u8]) {
    let _lock = crate::sync::device_lock();
    write(tag::SHAPE, &[words(head), words(lights), words(tail), bytes]);
}

/// An instance record. See [`tag::INSTANCE`].
pub unsafe fn instance(head: &[u32; tag::INSTANCE_HEAD_WORDS], name: &[u8]) {
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE, &[words(head), name]);
}

/// The targets of a morph controller: `parts` go into the ring one after the other. See
/// [`tag::MORPH_TARGETS`].
pub unsafe fn morph_targets(head: &[u32; tag::MORPH_TARGETS_HEAD_WORDS], targets: &[&[u8]]) {
    let _lock = crate::sync::device_lock();
    let mut parts = vec![words(head)];
    parts.extend_from_slice(targets);
    write(tag::MORPH_TARGETS, &parts);
}

/// The weights of a morph. See [`tag::MORPH_WEIGHTS`].
pub unsafe fn morph_weights(head: &[u32; tag::MORPH_WEIGHTS_HEAD_WORDS], weights: &[f32]) {
    let _lock = crate::sync::device_lock();
    write(tag::MORPH_WEIGHTS, &[words(head), float_bytes(weights)]);
}

fn float_bytes(values: &[f32]) -> &[u8] {
    unsafe { core::slice::from_raw_parts(values.as_ptr() as *const u8, values.len() * 4) }
}

/// The chain of a texture effect. See [`tag::EFFECT_CHAIN`].
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory.
pub unsafe fn effect_chain(record: &[u32]) {
    let _lock = crate::sync::device_lock();
    write(tag::EFFECT_CHAIN, &[words(record)]);
}

/// The chain of an effect went. See [`tag::EFFECT_CHAIN_GONE`].
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory.
pub unsafe fn effect_chain_gone(id: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::EFFECT_CHAIN_GONE, &[words(&[id])]);
}

/// The engine's projection of an effect. See [`tag::EFFECT_TURN_CHECK`].
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory.
pub unsafe fn effect_turn_check(record: &[u32; tag::EFFECT_TURN_CHECK_WORDS]) {
    let _lock = crate::sync::device_lock();
    write(tag::EFFECT_TURN_CHECK, &[words(record)]);
}

/// A state of a UV controller. See [`tag::GEOMETRY_UV`].
pub unsafe fn geometry_uv(head: &[u32; tag::GEOMETRY_UV_WORDS]) {
    let _lock = crate::sync::device_lock();
    write(tag::GEOMETRY_UV, &[words(head)]);
}

/// A move of an instance. See [`tag::INSTANCE_MOVE`].
pub unsafe fn instance_move(head: &[u32; tag::INSTANCE_MOVE_WORDS]) {
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE_MOVE, &[words(head)]);
}

/// A draw of an instance. See [`tag::INSTANCE_DRAW`].
pub unsafe fn instance_draw(
    id: u32,
    ambient: u32,
    effects: Option<&[u32]>,
    fog: Option<[u32; 4]>,
    lights: &[u32],
    bones: &[u8],
    bone_count: u32,
    queued: bool,
) {
    let _lock = crate::sync::device_lock();
    let skinned = bone_count != 0;
    let flags = if effects.is_some() { crate::shape_stream::EFFECTS } else { 0 }
        | if fog.is_some() { crate::shape_stream::FOG } else { 0 }
        | if skinned { crate::shape_stream::SKINNED } else { 0 }
        | if queued { crate::shape_stream::QUEUED } else { 0 };
    let count = [lights.len() as u32];
    let bone_word = [bone_count];
    let palette: &[u8] = if skinned { bones } else { &[] };
    write(
        tag::INSTANCE_DRAW,
        &[
            words(&[id, ambient, flags]),
            words(effects.unwrap_or(&[])),
            words(fog.as_ref().map_or(&[], |f| &f[..])),
            words(&count),
            words(lights),
            words(if skinned { &bone_word } else { &[] }),
            palette,
        ],
    );
}

/// The particles of a particle system's draw. See [`tag::INSTANCE_PARTICLES`].
pub unsafe fn instance_particles(key: u32, radius: f32, right: [f32; 3], up: [f32; 3], particles: &[u8]) {
    let _lock = crate::sync::device_lock();
    let count = (particles.len() / crate::shape_stream::PARTICLE_BYTES) as u32;
    let head = [
        key,
        count,
        radius.to_bits(),
        right[0].to_bits(),
        right[1].to_bits(),
        right[2].to_bits(),
        up[0].to_bits(),
        up[1].to_bits(),
        up[2].to_bits(),
    ];
    write(tag::INSTANCE_PARTICLES, &[words(&head), particles]);
}

/// A sorted blend of the table in the flush of the engine's queue. See [`tag::INSTANCE_QUEUED`].
pub unsafe fn instance_queued(id: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE_QUEUED, &[words(&[id])]);
}

/// A blend of the table at its place in the engine's walk. See [`tag::INSTANCE_WALK`].
pub unsafe fn instance_walk(id: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE_WALK, &[words(&[id])]);
}

/// The end of an instance. See [`tag::INSTANCE_DELETE`].
pub unsafe fn instance_delete(id: u32) {
    #[cfg(test)]
    TEST_DELETES.with(|deletes| {
        if let Some(deletes) = deletes.borrow_mut().as_mut() {
            deletes.push(id);
        }
    });
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE_DELETE, &[words(&[id])]);
}

/// The cast of an instance goes off or on again. See [`tag::INSTANCE_CAST`].
///
/// # Safety
///
/// Called on the game's thread: a write into the ring can wait and answer its windows' messages.
pub unsafe fn instance_cast(id: u32, off: bool) {
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE_CAST, &[words(&[id, u32::from(off)])]);
}

/// The ids of the plugin's instances. See [`tag::INSTANCE_CENSUS`].
///
/// # Safety
///
/// On the main thread: the place of the record among the deletes of the instances is what the
/// helper's check relies on, and those deletes go on the main thread.
pub unsafe fn instance_census(ids: &[u32]) {
    let _lock = crate::sync::device_lock();
    write(tag::INSTANCE_CENSUS, &[words(&[ids.len() as u32]), words(ids)]);
}

/// The lights of an instance. See [`tag::INSTANCE_LIGHTS`].
pub unsafe fn instance_lights(id: u32, lights: &[u32], ambient: u32) {
    let _lock = crate::sync::device_lock();
    write(
        tag::INSTANCE_LIGHTS,
        &[words(&[id, lights.len() as u32]), words(lights), words(&[ambient])],
    );
}

/// The bones of an instance: `bones` holds `count` bones of `camera_space::BONE_BYTES`. See
/// [`tag::INSTANCE_BONES`].
pub unsafe fn instance_bones(id: u32, count: u32, bound: &[f32; 4], bones: &[u8]) {
    let _lock = crate::sync::device_lock();
    write(
        tag::INSTANCE_BONES,
        &[words(&[id, count]), words(&bound.map(f32::to_bits)), bones],
    );
}

/// The bytes of an `INSTANCE_SHOWN` record. See [`tag::INSTANCE_SHOWN`].
fn shown_record(ids: &[u32]) -> Vec<u8> {
    [words(&[ids.len() as u32]), words(ids)].concat()
}

/// The main view's list of displays. See [`tag::INSTANCE_SHOWN`].
///
/// # Safety
///
/// As for every record of a frame: the caller is on the game's main thread, at the place of
/// the record in the frame (before `FRAME_END`, or before the `READ_PIXELS` record of a read of
/// the back buffer).
pub unsafe fn instance_shown(ids: &[u32]) {
    write(tag::INSTANCE_SHOWN, &[&shown_record(ids)]);
}

/// The flag of a `RETAINED_SCENE` record that carries the sun: the 26 words of the weather's
/// sky light as the engine gives them to the device (`D3DLIGHT8`), after the fog.
pub const SCENE_SUN: u32 = 64;

/// The flag of a `RETAINED_SCENE` record with the fog off that carries the colour of the fog
/// property: one word in the place of the fog. The property keeps its colour while it is off.
pub const SCENE_FOG_COLOR: u32 = 128;

/// The values of the frame for the retained draws. See [`tag::RETAINED_SCENE`]. `fog_color` is
/// the colour of the fog property, which the record carries only with the fog off.
pub unsafe fn retained_scene(ambient: u32, fog: Option<[u32; 4]>, fog_color: Option<u32>, sun: Option<&[u32; 26]>) {
    let _lock = crate::sync::device_lock();
    let fog_color = if fog.is_none() { fog_color } else { None };
    let flags = if fog.is_some() { crate::shape_stream::FOG } else { 0 }
        | if fog_color.is_some() { SCENE_FOG_COLOR } else { 0 }
        | if sun.is_some() { SCENE_SUN } else { 0 };
    write(
        tag::RETAINED_SCENE,
        &[
            words(&[ambient, flags]),
            words(fog.as_ref().map_or(&[], |f| &f[..])),
            words(fog_color.as_slice()),
            words(sun.map_or(&[], |s| &s[..])),
        ],
    );
}

/// A light record. See [`tag::LIGHT`]. The word after the device values is the radius of the
/// light (`link_client::point_light_radius`: the radius of its placement, else its specular
/// colour), not scaled by the dimmer as the device values are; 0 for a light with no radius.
pub unsafe fn light(key: u32, values: &[u32; 26], radius: f32) {
    let _lock = crate::sync::device_lock();
    write(tag::LIGHT, &[words(&[key]), words(values), words(&[radius.to_bits()])]);
}

/// The PBR maps of a texture (W755). See [`tag::TEXTURE_COMPANIONS`].
///
/// # Safety
///
/// The three are 0 or live textures of the own host.
pub unsafe fn texture_companions(base: u32, normal: u32, spec: u32, flags: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::TEXTURE_COMPANIONS, &[words(&companion_words(base, normal, spec, flags))]);
}

/// The words of a [`tag::TEXTURE_COMPANIONS`], with the handles of the stream.
unsafe fn companion_words(base: u32, normal: u32, spec: u32, flags: u32) -> [u32; tag::TEXTURE_COMPANIONS_WORDS] {
    let handle = |texture: u32| if texture == 0 { 0 } else { stream_handle(texture) };
    [handle(base), handle(normal), handle(spec), flags]
}

/// A texture or a level surface freed. See [`tag::TEXTURE_GONE`].
pub unsafe fn texture_gone(handle: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::TEXTURE_GONE, &[words(&[stream_handle(handle)])]);
}

/// A geometry data destroyed. See [`tag::GEOMETRY_GONE`].
pub unsafe fn geometry_gone(handle: u32, unique: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::GEOMETRY_GONE, &[words(&[handle, unique])]);
}

/// A material record that went. See [`tag::MATERIAL_GONE`].
pub unsafe fn material_gone(handle: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::MATERIAL_GONE, &[words(&[handle])]);
}

/// A light gone. See [`tag::LIGHT_GONE`].
pub unsafe fn light_gone(key: u32) {
    let _lock = crate::sync::device_lock();
    write(tag::LIGHT_GONE, &[words(&[key])]);
}

/// The keys of the lights of the world. See [`tag::WORLD_LIGHTS`].
pub unsafe fn world_lights(keys: &[u32]) {
    let _lock = crate::sync::device_lock();
    write(tag::WORLD_LIGHTS, &[words(&[keys.len() as u32]), words(keys)]);
}

/// The land grid, or "none" for `None`. See [`tag::LAND_GRID`].
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory.
pub unsafe fn land_grid(grid: Option<([i32; 2], &[u32])>) {
    let (first, rest) = match grid {
        Some((origin, handles)) => {
            let mut rest = Vec::with_capacity(2 + handles.len());
            rest.extend_from_slice(&[origin[0] as u32, origin[1] as u32]);
            rest.extend_from_slice(handles);
            (1, rest)
        }
        None => (0, Vec::new()),
    };
    let _lock = crate::sync::device_lock();
    write(tag::LAND_GRID, &[words(&[first]), words(&rest)]);
}

/// The marked cells, or "none" for `None`. See [`tag::MAP_MARKS`].
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory.
pub unsafe fn map_marks(marks: Option<([i32; 2], u32)>) {
    let ([x, y], mask) = marks.unwrap_or(([0, 0], 0));
    let _lock = crate::sync::device_lock();
    write(tag::MAP_MARKS, &[words(&[x as u32, y as u32, mask])]);
}

/// A material record. See [`tag::MATERIAL`].
pub unsafe fn material(handle: u32, record: &[u32]) {
    let _lock = crate::sync::device_lock();
    write(tag::MATERIAL, &[words(&[handle]), words(record)]);
}

/// A geometry record. See [`tag::GEOMETRY`]. `list` is empty, or the count and the entries of the
/// bone influences of a shape that the game skins in software.
pub unsafe fn geometry(
    head: &[u32; tag::GEOMETRY_HEAD_WORDS],
    lengths: &[u8],
    vertices: &[u8],
    indexes: &[u8],
    list: &[u8],
) {
    let _lock = crate::sync::device_lock();
    write(tag::GEOMETRY, &[words(head), lengths, vertices, indexes, list]);
}

/// A state command of the device. Only a transform goes into the stream, with its matrix:
/// the helper takes the view and the projection from it. A render state, a stage state and
/// a draw of the device do not: the helper draws from the shape records, and each record
/// has the state that its format carries. A device draw without a record is lost.
pub unsafe fn command(command: u32, a: u32, b: u32, c: u32) {
    if !recording() || command != COMMAND_TRANSFORM {
        return;
    }
    write(tag::COMMAND, &[words(&[command, a, b, c]), bytes_at(b, 64)]);
}

/// A call of the link, after the host did it.
pub unsafe fn call(index: u32, args: &[u32], result: u32) {
    let lock = crate::sync::device_lock();
    if !active() {
        return;
    }
    // The argument that is the address for the handle that the call gives.
    let out_argument = match index {
        CALL_CREATE_VERTEX_BUFFER | CALL_CREATE_INDEX_BUFFER | CALL_CREATE_DEPTH_BUFFER => Some(4),
        CALL_CREATE_TEXTURE => Some(6),
        CALL_CREATE_IMAGE_SURFACE | CALL_CUBE_FACE => Some(3),
        CALL_TEXTURE_LEVEL => Some(2),
        CALL_GET_RENDER_TARGET | CALL_GET_DEPTH_BUFFER => Some(0),
        _ => None,
    };
    let mut handle = 0u32;
    if let Some(i) = out_argument {
        if (result as i32) >= 0 && args.len() > i && args[i] != 0 {
            handle = rd(args[i] as usize, 0);
        }
    }
    #[cfg(feature = "rig")]
    if index == CALL_CREATE_VERTEX_BUFFER || index == CALL_CREATE_INDEX_BUFFER {
        crate::resource::wrap(handle as usize);
    }
    // The handles of the stream: the serial of a texture or a surface (`stream_handle`). The
    // address stays in `args` for the calls below that read the object.
    let handle = stream_handle(handle);
    let surface_arguments: &[usize] = match index {
        CALL_TEXTURE_LEVEL | CALL_CUBE_FACE | CALL_SURFACE_DESCRIPTION | CALL_SURFACE_LOCK | CALL_SURFACE_UNLOCK => &[0],
        CALL_RENDER_TARGET => &[0, 1],
        CALL_COPY_PIXELS => &[0, 3],
        _ => &[],
    };
    let mut named = args.to_vec();
    for &i in surface_arguments {
        if let Some(word) = named.get_mut(i) {
            *word = stream_handle(*word);
        }
    }
    if index == CALL_CREATE_IMAGE_SURFACE && handle != 0 {
        if let Some(mut s) = state(&lock) {
            s.image_surfaces.insert(handle);
        }
    }
    if recording() {
        // The helper runs the frame's work so far before a copy of pixels: a flush of the views.
        if index == CALL_COPY_PIXELS {
            if let Some(t) = MainThread::here() {
                crate::instance_stream::view_flush(&t);
            }
        }
        let mut head = vec![index, result, handle, args.len() as u32];
        head.extend_from_slice(&named);
        // A copy from an image surface: the pixels are those that the game wrote, for
        // example the character image after the game changed its alpha. The record has
        // width, height, format, size, the texture of the destination when the own host
        // knows it (or 0), and the pixels.
        let from_image = index == CALL_COPY_PIXELS
            && (result as i32) >= 0
            && !named.is_empty()
            && state(&lock).is_some_and(|s| s.image_surfaces.contains(&named[0]));
        let pixels = if from_image {
            crate::link_client::surface_pixels(args[0])
        } else {
            None
        };
        if let Some((width, height, format, pixels)) = pixels {
            let texture = if args.len() > 3 { destination_texture(args[3]) } else { 0 };
            write(
                tag::CALL,
                &[
                    words(&head),
                    words(&[width, height, format, pixels.len() as u32, texture]),
                    &pixels,
                ],
            );
        } else {
            let data: &[u8] = if index == CALL_VIEWPORT && !args.is_empty() {
                bytes_at(args[0], 24)
            } else {
                &[]
            };
            write(tag::CALL, &[words(&head), data]);
        }
        // The slots that the flush freed retire after the copy's record.
        if index == CALL_COPY_PIXELS {
            if let Some(t) = MainThread::here() {
                crate::instance_stream::write_flush_retirements(&t);
            }
        }
    }
    if index == CALL_PRESENT {
        frame_end(&lock);
        // MGE XE's logic of the frame stalls the cell worker: it runs after the lock is free
        // (`link_client::after_present`).
        crate::link_client::present_due();
    }
}

#[cfg(not(test))]
unsafe fn destination_texture(surface: u32) -> u32 {
    if crate::own_host::active() {
        stream_handle(crate::own_host::texture_of(surface))
    } else {
        0
    }
}

#[cfg(test)]
unsafe fn destination_texture(_surface: u32) -> u32 {
    0
}

/// The handle of a device object in the stream: the serial of a texture or a surface of the
/// own host (`own_host::serial_of`), never the address, which comes back for a later object.
#[cfg(not(test))]
pub unsafe fn stream_handle(address: u32) -> u32 {
    crate::own_host::serial_of(address)
}

/// The tests name their objects with made-up values: they stay as they are.
#[cfg(test)]
pub unsafe fn stream_handle(address: u32) -> u32 {
    address
}

/// A texture that the host made from these pixels.
///
/// # Safety
///
/// `texture` points at the tables and the pixels its counts and offsets describe, and the
/// caller does not hold the device lock.
pub unsafe fn texture(texture: &TextureV1, handle: usize) {
    if !recording() {
        return;
    }
    let TextureParts {
        head,
        offsets,
        widths,
        heights,
        pixels,
    } = texture_parts(texture, handle);
    let levels = texture.levels as usize;
    let tables = [words(&head), words(offsets), words(widths), words(heights)];
    let sizes: Vec<usize> = (0..levels)
        .map(|level| (offsets[level + 1] - offsets[level]) as usize)
        .collect();
    let Some(plan) = ring_capacity().and_then(|capacity| level_plan(capacity, tables.iter().map(|t| t.len()).sum(), &sizes))
    else {
        write(tag::TEXTURE, &[tables[0], tables[1], tables[2], tables[3], pixels]);
        return;
    };
    // Too large for one record: the texture without its pixels, then each level that fits
    // as an update, as a texture the game writes level by level comes. The device lock is
    // held over the records (it is reentrant: each write takes it again), so that no update
    // of the game for this texture comes between them and is overwritten by a level here.
    let _held = crate::sync::device_lock();
    write(tag::TEXTURE, &[tables[0], tables[1], tables[2], tables[3]]);
    let mut dropped = 0;
    for level in 0..levels {
        let bytes = &pixels[offsets[level] as usize..offsets[level + 1] as usize];
        if plan[level] {
            texture_update(handle, level as u32, widths[level], heights[level], texture.d3d_format, bytes);
        } else {
            dropped += 1;
            crate::log!("stream: level {level} of the texture {handle:#x} ({} x {}, {} bytes) does not fit into the ring and is not sent (NIRENDER_RING_MB raises the ring)", widths[level], heights[level], bytes.len());
        }
    }
    note_split(dropped, sizes.iter().copied().max().unwrap_or(0));
}

/// The head, the tables and the pixels of a texture's record.
struct TextureParts<'a> {
    head: [u32; 9],
    offsets: &'a [u32],
    widths: &'a [u32],
    heights: &'a [u32],
    pixels: &'a [u8],
}

unsafe fn texture_parts(texture: &TextureV1, handle: usize) -> TextureParts<'_> {
    let levels = texture.levels as usize;
    let offsets = core::slice::from_raw_parts(texture.level_offsets, levels + 1);
    let head = [
        stream_handle(handle as u32),
        texture.flags,
        texture.width,
        texture.height,
        texture.levels,
        texture.d3d_format,
        texture.pixel_format,
        texture.pixel_format_tag,
        texture.bytes_per_pixel,
    ];
    TextureParts {
        head,
        offsets,
        widths: core::slice::from_raw_parts(texture.level_widths, levels),
        heights: core::slice::from_raw_parts(texture.level_heights, levels),
        pixels: core::slice::from_raw_parts(texture.pixels, offsets[levels] as usize),
    }
}

/// True while a capture file is open: the one test on the hot path of a naming.
static FILE_OPEN: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn file_open() -> bool {
    FILE_OPEN.load(Ordering::Relaxed)
}

/// True when a file from the stream takes the records of the frames now: it does not hold, or
/// `tee_frames` asked for frames that are not done yet.
pub fn file_takes_frames() -> bool {
    let lock = crate::sync::device_lock();
    state(&lock).is_some_and(|s| s.tee.as_ref().is_some_and(|tee| !s.tee_hold || tee.left > 0))
}

/// The back buffer and the depth buffer, as the stream names them: a file does not hold them.
#[cfg(not(test))]
unsafe fn exempt_surfaces() -> [u32; 2] {
    crate::own_host::target_serials()
}
#[cfg(test)]
unsafe fn exempt_surfaces() -> [u32; 2] {
    [0, 0]
}

/// A material names a texture of the scene graph (`material_stream::device_texture`), with a
/// file open: a source texture that the file lacks comes into the file now, before the record
/// that names it. The file's alone: the game's texture, the renderer data and the helper see
/// nothing of it (`texture_link::read_for_file`). The read runs without the device lock
/// (`sync::device_lock`); only the write takes it.
///
/// # Safety
///
/// On the game's thread, in a draw: `texture` is a live texture of the scene graph, and `address`
/// its device texture.
#[cfg(not(test))]
pub unsafe fn name_texture(texture: usize, address: u32) {
    let Some((data, revision)) = crate::ports::textures::source_data_of(texture) else {
        return;
    };
    let handle = stream_handle(address);
    let lock_held = crate::sync::device_lock_held_here();
    let again = {
        let lock = crate::sync::device_lock();
        let Some(mut s) = state(&lock) else { return };
        let Some(tee) = s.tee.as_mut() else { return };
        if handle == 0 || !tee.textures.wants(handle, revision) {
            return;
        }
        if lock_held {
            tee.textures.lock_held += 1;
            return;
        }
        tee.textures.reading = Some(handle);
        tee.textures.reading_gone = false;
        tee.textures.have.contains_key(&handle)
    };
    let result = crate::ports::texture_link::read_for_file(texture, data, |description| {
        let lock = crate::sync::device_lock();
        let gone = state(&lock).is_none_or(|s| s.tee.as_ref().is_none_or(|tee| tee.textures.reading_gone));
        if !gone {
            let TextureParts {
                head,
                offsets,
                widths,
                heights,
                pixels,
            } = texture_parts(description, address as usize);
            write_record(
                tag::TEXTURE,
                &[words(&head), words(offsets), words(widths), words(heights), pixels],
                true,
            );
        }
    });
    let lock = crate::sync::device_lock();
    let Some(mut s) = state(&lock) else { return };
    let Some(tee) = s.tee.as_mut() else { return };
    let files = &mut tee.textures;
    files.reading = None;
    match result {
        Ok(()) if files.reading_gone => {}
        Ok(()) => {
            files.have.insert(handle, revision);
            if again {
                files.read_again += 1;
            } else {
                files.read += 1;
            }
            drop(s);
            drop(lock);
            name_companions(texture, address);
        }
        Err(lacks) => {
            files.lacking.insert(handle);
            files.lacks[lacks as usize] += 1;
            crate::log!(
                "capture: the file lacks the texture {handle:#x} {}: {lacks:?}",
                crate::ports::texture_link::file_name_of(texture)
            );
        }
    }
}

/// The PBR maps of a texture that [`name_texture`] just put into the capture file (W755): each map
/// that the file lacks comes into it from its file, then the [`tag::TEXTURE_COMPANIONS`] record.
/// The file's alone, as [`name_texture`]. On the game's thread: the reads without the device lock,
/// the last check and the record with it.
#[cfg(not(test))]
unsafe fn name_companions(texture: usize, address: u32) {
    let companions = crate::own_host::companions_of(address);
    if companions == [0; 2] {
        return;
    }
    let mut flags = 0;
    for (map, companion) in companions.into_iter().enumerate() {
        if companion == 0 {
            continue;
        }
        let have = {
            let lock = crate::sync::device_lock();
            let Some(mut s) = state(&lock) else { return };
            let Some(tee) = s.tee.as_mut() else { return };
            tee.textures.have.contains_key(&stream_handle(companion))
        };
        let lacks = || {
            crate::log!(
                "capture: the file lacks the PBR map {map} of the texture {:#x} {}",
                stream_handle(address),
                crate::ports::texture_link::file_name_of(texture)
            )
        };
        let Some((name, map_flags)) = crate::pbr_maps::file_of(texture, map) else {
            lacks();
            return;
        };
        flags |= map_flags;
        if have {
            continue;
        }
        let read = crate::pbr_maps::read_named(&name, map, |description| {
            let TextureParts {
                head,
                offsets,
                widths,
                heights,
                pixels,
            } = texture_parts(description, companion as usize);
            write_record(
                tag::TEXTURE,
                &[words(&head), words(offsets), words(widths), words(heights), pixels],
                true,
            );
        });
        if !read {
            lacks();
            return;
        }
        let lock = crate::sync::device_lock();
        let Some(mut s) = state(&lock) else { return };
        let Some(tee) = s.tee.as_mut() else { return };
        tee.textures.have.insert(stream_handle(companion), REVISION_UNKNOWN);
    }
    // The base can go on another thread during the reads above: then its maps are not its own
    // any more, and the file gets no record of them.
    let _lock = crate::sync::device_lock();
    if crate::own_host::companions_of(address) != companions {
        return;
    }
    write_record(
        tag::TEXTURE_COMPANIONS,
        &[words(&companion_words(address, companions[0], companions[1], flags))],
        true,
    );
}

/// Whether [`name_texture`] would read `texture` (device texture `address`) into the capture
/// file. It reads no file, changes nothing and calls no engine code: the prologue of a file
/// (W863) asks it under the worker's hold.
///
/// # Safety
///
/// As [`name_texture`].
#[cfg(not(test))]
pub unsafe fn texture_wanted(texture: usize, address: u32) -> bool {
    let Some((_, revision)) = crate::ports::textures::source_data_of(texture) else {
        return false;
    };
    let handle = stream_handle(address);
    let lock = crate::sync::device_lock();
    let Some(s) = state(&lock) else { return false };
    s.tee
        .as_ref()
        .is_some_and(|tee| handle != 0 && tee.textures.would_want(handle, revision))
}

/// The unit tests run without the game: no file is read.
#[cfg(test)]
pub unsafe fn name_texture(_texture: usize, _address: u32) {}

/// The texture that the file of a unit test wants ([`texture_wanted`]), 0 for none.
#[cfg(test)]
pub static WANTED_IN_TEST: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The unit tests run without the game: the file wants only the texture of [`WANTED_IN_TEST`].
#[cfg(test)]
pub unsafe fn texture_wanted(texture: usize, _address: u32) -> bool {
    texture != 0 && texture == WANTED_IN_TEST.load(core::sync::atomic::Ordering::Relaxed)
}

/// Whether a texture goes level by level: [`None`] when its one record (the tables and all
/// the pixels, with the record's head) fits the ring; else, for each level, whether that
/// level fits as an update record (its head is 24 bytes). A level that does not fit is
/// dropped by the caller.
fn level_plan(capacity: u64, table_bytes: usize, level_sizes: &[usize]) -> Option<Vec<bool>> {
    const RECORD_HEAD: usize = 8;
    const UPDATE_HEAD: usize = 24;
    let whole = RECORD_HEAD + table_bytes + level_sizes.iter().sum::<usize>();
    if whole as u64 <= capacity {
        return None;
    }
    Some(
        level_sizes
            .iter()
            .map(|size| (RECORD_HEAD + UPDATE_HEAD + size) as u64 <= capacity)
            .collect(),
    )
}

/// The capacity of the ring in bytes; [`None`] without a ring (a file capture: a record of
/// any size goes into the file).
///
/// # Safety
///
/// The caller does not hold the device lock: this takes it.
unsafe fn ring_capacity() -> Option<u64> {
    let lock = crate::sync::device_lock();
    let s = state(&lock)?;
    match s.out.as_ref() {
        Some(Sink::Ring(ring)) => Some(ring.capacity),
        _ => None,
    }
}

/// Counts a texture sent level by level, and its levels that did not fit, for the report.
///
/// # Safety
///
/// The caller does not hold the device lock: this takes it.
unsafe fn note_split(levels_dropped: u32, largest_level: usize) {
    let lock = crate::sync::device_lock();
    let Some(mut s) = state(&lock) else { return };
    if let Some(Sink::Ring(ring)) = s.out.as_mut() {
        ring.split_textures += 1;
        ring.dropped += levels_dropped;
        if levels_dropped > 0 {
            ring.largest_dropped = ring.largest_dropped.max(largest_level);
        }
    }
}

/// The bytes that the game wrote into a level of a texture.
pub unsafe fn texture_update(handle: usize, level: u32, width: u32, height: u32, format: u32, bytes: &[u8]) {
    write(
        tag::TEXTURE_UPDATE,
        &[
            words(&[stream_handle(handle as u32), level, width, height, format, bytes.len() as u32]),
            bytes,
        ],
    );
}

/// The head of a copy of pixels that names its texture (`call`, a copy from an image surface):
/// the index, the result, the handle, the count, 4 arguments with no surface; then width,
/// height, format, size and the texture.
fn picture_head(texture: u32, width: u32, height: u32, format: u32, size: u32) -> [u32; 13] {
    [CALL_COPY_PIXELS, 0, 0, 4, 0, 0, 0, 0, width, height, format, size, texture]
}

/// The picture of a rendered texture, into the file only: the helper has it. `pixels` has 4
/// bytes for each pixel, blue first.
///
/// # Safety
///
/// `texture` is a live object of the own host. The caller does not hold the state open.
pub unsafe fn rendered_picture(texture: u32, width: u32, height: u32, format: u32, pixels: &[u8]) {
    let head = picture_head(stream_handle(texture), width, height, format, pixels.len() as u32);
    write_record(tag::CALL, &[words(&head), pixels], true);
}

/// A purge is due (`purge`): the capture asked for it under the device lock.
static PURGE_PENDING: AtomicBool = AtomicBool::new(false);
/// The purge also drops the source textures and makes the rendered textures again: at the
/// start of a stream, where the helper has nothing yet. A file from a running stream leaves
/// them as they are.
static PURGE_TEXTURES: AtomicBool = AtomicBool::new(false);

/// The engine's stall of the cell worker (`DataHandler::waitForBackgroundThread`, the save
/// game's own handshake): the worker acknowledges between two references of the cell it
/// loads and spins until the release; an idle worker returns at once, and only the main
/// thread resumes it. The release clears the request.
const DATA_HANDLER: usize = 0x7C67E0;
const WAIT_FOR_BACKGROUND_THREAD: usize = 0x48EB10;
const RELEASE_BACKGROUND_THREAD: usize = 0x48EB60;

/// The main thread runs a pending purge at a Present, outside the device lock and with the
/// cell worker stalled. The purge frees through the engine's texture list and the
/// renderer's maps of geometry and skin partitions, and the worker changes them with no
/// lock. The worker can need the device lock before its stall point, so a stall taken under
/// the device lock makes a deadlock. Called by `link_client::after_present`.
///
/// The events of the worker are applied first, with the worker stalled, so the queue is
/// complete: a texture that the worker freed since the last drain loses its unreadable mark,
/// and new data at the same address keeps no stale mark that would keep it from the purge.
/// The drain can send records that take the device lock, so it comes before that lock.
pub unsafe fn run_pending_purge() {
    if !PURGE_PENDING.load(Ordering::Acquire) || !crate::shadow::on_main_thread() || crate::sync::device_lock_held_here() {
        return;
    }
    PURGE_PENDING.store(false, Ordering::Release);
    with_worker_stalled(|| {
        crate::worker_events::drain();
        let lock = crate::sync::device_lock();
        // The purge makes the engine write records: the state is closed during it.
        let in_view = state(&lock).map(|s| s.geometry.len());
        if let Some(in_view) = in_view {
            purge(in_view);
        }
    });
}

/// Runs `work` with the cell worker stalled. Without the device lock (the rule above), and not
/// under a Lua call: a worker that waits for the Lua lock never reaches its stall point.
///
/// # Safety
///
/// On the main thread, with the game's data handler alive or 0.
pub unsafe fn with_worker_stalled<T>(work: impl FnOnce() -> T) -> T {
    let data_handler: usize = rd(DATA_HANDLER, 0);
    if data_handler != 0 {
        crate::engine::thiscall0(WAIT_FOR_BACKGROUND_THREAD, data_handler);
    }
    let result = work();
    if data_handler != 0 {
        crate::engine::thiscall0(RELEASE_BACKGROUND_THREAD, data_handler);
    }
    result
}

/// Makes the renderer drop the buffers of its geometry, and at the start of a stream its
/// textures too ([`PURGE_TEXTURES`]). Only through `run_pending_purge`: the cell worker stalled.
unsafe fn purge(in_view: usize) {
    let renderer = crate::engine::renderer();
    if renderer == 0 {
        return;
    }
    let (mut textures, mut kept, mut unreadable, mut rendered) = (0, 0, 0, 0);
    if PURGE_TEXTURES.swap(false, Ordering::Relaxed) {
        (textures, kept, unreadable) = crate::ports::textures::purge_source_textures();
        rendered = crate::ports::rendered::remake_rendered_textures(renderer);
    }
    // Every buffer the renderer has, by the renderer's own maps: the game can draw an object
    // into a rendered texture one time and not again. Do not read the objects kept from the
    // warm-up (`s.geometry`): the cell worker can have freed them.
    let (shapes, partitions) = crate::ports::geometry::purge_all_geometry(renderer);
    crate::log!("capture: the renderer dropped {textures} source textures, the buffers of {shapes} shapes and {partitions} skin partitions ({} objects were in view), and made {rendered} rendered textures again", in_view);
    if kept != 0 {
        crate::log!("capture: {kept} source textures kept their data: the game cannot make them again (no file name, no pixel data); a capture file does not have them");
    }
    if unreadable != 0 {
        crate::log!("capture: {unreadable} source textures kept the default texture: their file could not be read; a capture file does not have them");
    }
}

/// The host program ended, or draws no more: the ring is failed, so that no write waits for
/// room in it, and the main thread ends the stream at its next frame end (`STOP_ASKED`).
unsafe fn host_gone(lock: &DeviceLock) {
    if let Some(mut s) = state(lock) {
        s.failed = true;
    }
    STOP_ASKED.store(true, Ordering::Release);
}

/// The game showed a frame.
/// The records of a frame's end, in stream order: the main view's list (`INSTANCE_SHOWN`) when
/// the frame has one, `FRAME_END`, then the retirements of the view slots that this Present
/// freed. The helper runs the frame's items at `FRAME_END`, so the list comes before the main
/// view's item runs, and a slot's retirement comes after the record at which its last items run
/// (D82 design, 3.1 rule 1), and before the next frame's first scene.
pub(crate) fn frame_end_records(start: i64, end: i64, shown: Option<&[u32]>, retired: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let mut records = Vec::new();
    if let Some(ids) = shown {
        records.push((tag::INSTANCE_SHOWN, shown_record(ids)));
    }
    records.push((tag::FRAME_END, [start.to_le_bytes(), end.to_le_bytes()].concat()));
    for &slot in retired {
        records.push((
            tag::FRAME_EVENT,
            words(&[crate::link::EVENT_VIEW_RETIRE, slot as u32, 0]).to_vec(),
        ));
    }
    records
}

/// The look at the host program at the end of a frame: an ended host program fails the ring
/// and asks for the stop (`check_host`, [`host_gone`]). True while a host program that
/// announced a refusal still runs: the stop waits for its end.
#[cfg(not(test))]
unsafe fn check_the_host(lock: &DeviceLock) -> bool {
    // The allowance word names the watchdog's limit in the box of a stall.
    let words = state(lock).and_then(|s| match s.out.as_ref() {
        Some(Sink::Ring(ring)) => Some((ring.head_word(crate::stream_format::RING_ALLOWANCE), ring.announced_refusal())),
        _ => None,
    });
    let (allowance, refusal) = words.unwrap_or((0, None));
    if crate::own_device::check_host(allowance) {
        host_gone(lock);
        return false;
    }
    // `check_host` has just looked: the host program runs. A second look could find an end
    // that this check did not log, and the stop would then come before the exit code.
    refusal.is_some()
}

/// A test has no host program.
#[cfg(test)]
unsafe fn check_the_host(_lock: &DeviceLock) -> bool {
    false
}

unsafe fn frame_end(lock: &DeviceLock) {
    loading_tick();
    // Before the stop: a helper that refused the stream at its HEADER stops reading, the ring
    // fills and its push fails (the stop below); after the stop no frame end comes, so the
    // helper's exit code would never be looked at (the D10 proof run, records entry 192). A
    // host program that ended reads no record again: no write waits for it in a full ring
    // (`write` returns at a failed ring), and the stream ends at this frame end. A host program
    // that announced a refusal still shows its box: the stop waits until it has ended, so that
    // this check finds its exit code.
    let refusal_runs = check_the_host(lock);
    if !refusal_runs && STOP_ASKED.swap(false, Ordering::AcqRel) {
        stop();
    }
    // A new helper took over after a failure: its first read ends the failure. A stream that
    // stopped at this frame end has no ring to look at.
    if crate::failure::restart_watched() {
        let words = state(lock).and_then(|s| match s.out.as_ref() {
            Some(Sink::Ring(ring)) => Some((
                ring.counter(crate::stream_format::RING_READ).load(Ordering::Acquire),
                ring.counter(crate::stream_format::RING_DONE_TIME).load(Ordering::Acquire),
            )),
            _ => None,
        });
        if let Some((read, done_time)) = words {
            crate::failure::at_frame_end(read, done_time);
        }
    }
    // The messages of the host for MGE XE.
    let messages = state(&lock).and_then(|mut s| s.messages.as_mut().map(|messages| messages.take()));
    if let Some(messages) = messages {
        for (id, bytes) in messages {
            #[cfg(not(test))]
            crate::link_client::stream_message(id, &bytes);
            #[cfg(test)]
            let _ = (id, bytes);
        }
    }
    // The state opens for each step here: a write, the host's take-over and the frame tick
    // open it (or another table) themselves.
    let Some(phase) = state(&lock).map(|s| s.phase) else { return };
    match phase {
        Phase::Off => {}
        Phase::Warmup(left) => {
            if left > 1 {
                if let Some(mut s) = state(&lock) {
                    s.phase = Phase::Warmup(left - 1);
                }
            } else {
                #[cfg(not(test))]
                {
                    if state(&lock).is_some_and(|s| s.own_host) {
                        crate::own_host::take_over();
                    }
                }
                // The record starts before the drop: the calls that make the rendered textures
                // again are a part of the stream.
                if let Some(mut s) = state(&lock) {
                    s.phase = Phase::Record(s.frames);
                }
                RECORDING.store(true, Ordering::Relaxed);
                let renderer = crate::engine::renderer();
                let size: [u32; 2] = if renderer != 0 {
                    rd(renderer, BACK_BUFFER_SIZE)
                } else {
                    [0, 0]
                };
                let window: u32 = if renderer != 0 { rd(renderer, DEVICE_WINDOW) } else { 0 };
                write(tag::HEADER, &[&header_record(size[0], size[1], window)]);
                write_kept(&lock);
                // The purge at the next Present, outside the device lock, with the cell
                // worker stalled (`run_pending_purge`).
                PURGE_TEXTURES.store(true, Ordering::Relaxed);
                PURGE_PENDING.store(true, Ordering::Release);
            }
        }
        Phase::Record(left) => {
            overlay_tick(&lock);
            crate::overlay::memory_tick(ticks(), ticks_per_second());
            // The frame ends on the main thread, where the ports present; the proof says so.
            let (shown, retired) = match MainThread::here() {
                Some(t) => {
                    let shown = crate::instance_stream::take_shown_list(&t);
                    crate::instance_stream::frame_tick(&t);
                    (shown, crate::instance_stream::take_retired_views(&t))
                }
                None => (None, Vec::new()),
            };
            // The options of a retired view end with it (`view_options`).
            for &slot in &retired {
                crate::view_options::retire(slot);
            }
            // The times of the frame, for the age of the picture in the debug overlay: the
            // start of the frame of the game ([`FRAME_START`]) and its end, in ticks of the
            // performance counter. The host program has the same counter.
            let end = ticks();
            let start = match FRAME_START.load(Ordering::Relaxed) {
                0 => end,
                start => start,
            };
            for (tag, record) in frame_end_records(start, end, shown.as_deref(), &retired) {
                write(tag, &[&record]);
            }
            FRAME_START.store(ticks(), Ordering::Relaxed);
            let last = {
                let Some(mut s) = state(&lock) else { return };
                if s.phase == Phase::Off {
                    // The write ended the stream.
                    return;
                }
                let hold = s.tee_hold;
                if let Some(tee) = s.tee.as_mut().filter(|tee| tee.left > 0) {
                    tee.left -= 1;
                    tee.worst_frame = tee.worst_frame.max(end - start);
                    if tee.left == 0 && !hold {
                        end_tee(&mut s);
                    }
                }
                if let Some(Sink::Ring(ring)) = s.out.as_mut() {
                    // The records of the frame's end, the retirements included, are written.
                    ring.wake_for_batch(Wake::FrameEnd);
                    ring.pace();
                    // The next frame reads its input after the wait: it starts now, or after
                    // the wait of the pacing at its start.
                    FRAME_START.store(ticks(), Ordering::Relaxed);
                }
                s.frames_done += 1;
                if s.frames == 0 {
                    return;
                }
                if left > 1 {
                    s.phase = Phase::Record(left - 1);
                }
                left <= 1
            };
            if last {
                stop();
            }
        }
    }
}

/// `NiDX8Renderer::d3dPresentParameters`: the width and the height of the back buffer.
const BACK_BUFFER_SIZE: usize = crate::gen::layouts::NiDX8Renderer::d3dPresentParameters;
const DEVICE_WINDOW: usize = crate::gen::layouts::NiDX8Renderer::d3dPresentParameters_hDeviceWindow;

#[cfg(test)]
mod stall_tests {
    use super::*;

    const SECOND: i64 = 1000;

    #[test]
    fn a_count_that_does_not_move_while_records_wait_is_a_stall_after_the_limit() {
        let mut silence = Silence::default();
        // The count moves: no stall.
        assert_eq!(silence.look(200, true, 0, 5, 10 * SECOND, SECOND), Verdict::Wait);
        // The count stands while records wait: the stall starts now; the limit is 5 s + 5 s.
        assert_eq!(silence.look(200, true, 0, 5, 11 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 0, 5, 20 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 0, 5, 22 * SECOND, SECOND), Verdict::NotAnswering(10));
        // The limit of a load (30 s + 5 s): the same stand is no stall yet.
        assert_eq!(silence.look(200, true, 0, 30, 22 * SECOND, SECOND), Verdict::Wait);
        // Nothing waits for the host program: no stall, whatever the count.
        assert_eq!(silence.look(200, false, 0, 5, 60 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 0, 5, 61 * SECOND, SECOND), Verdict::Wait);
    }

    #[test]
    fn an_announced_refusal_has_no_limit() {
        let mut silence = Silence::default();
        assert_eq!(silence.look(200, true, 11, 30, SECOND, SECOND), Verdict::Wait);
        // The box is up for 10 minutes: no limit ends the host program.
        assert_eq!(silence.look(200, true, 11, 30, 600 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 10, 0, 600 * SECOND, SECOND), Verdict::Wait);
    }

    #[test]
    fn another_announced_exit_has_10_s_from_its_first_sight() {
        let mut silence = Silence::default();
        // The count stood for 30 s before the watchdog announced its exit: the 10 s start at
        // the announcement, not at the stand.
        assert_eq!(silence.look(200, true, 0, 30, SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 0, 30, 2 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 30, 30, 32 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 30, 30, 42 * SECOND, SECOND), Verdict::Wait);
        assert_eq!(silence.look(200, true, 30, 30, 43 * SECOND, SECOND), Verdict::EndingLate(30));
    }
}

#[cfg(test)]
mod capture_file_tests {
    use super::*;

    /// A capture into a folder that does not exist yet (the key's `nirender-captures\` at the
    /// first press): the folder is made, then the file. A plain `File::create` fails there,
    /// which is what the key met before.
    #[test]
    fn a_capture_file_gets_its_missing_folder() {
        let root = std::env::temp_dir().join(format!("nirender-captures-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("nirender-captures").join("nirender-20261027-120000.nircap");
        assert!(File::create(&path).is_err(), "the folder existed before the test");
        let file = create_capture_file(path.to_str().unwrap());
        assert!(file.is_ok(), "{file:?}");
        drop(file);
        assert!(path.is_file());
        // A file in a folder that exists: as before.
        assert!(create_capture_file(path.to_str().unwrap()).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        frame_end_records, picture_head, tag, FileTextures, CALL_COPY_PIXELS, CALL_CREATE_TEXTURE, CALL_RENDER_TARGET,
        CALL_TEXTURE_LEVEL, REVISION_UNKNOWN,
    };

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The retirements of a Present follow `FRAME_END`: the helper runs the frame's items at
    /// `FRAME_END`, so a second slot of the frame keeps its bits until its items ran (D82
    /// design, 3.1 rule 1).
    #[test]
    fn the_retirements_of_a_present_follow_the_frame_end() {
        use crate::link::EVENT_VIEW_RETIRE;
        let records = frame_end_records(5, 9, None, &[3, 7]);
        assert_eq!(records.len(), 3);
        assert_eq!(
            records[0],
            (tag::FRAME_END, [5i64.to_le_bytes(), 9i64.to_le_bytes()].concat())
        );
        assert_eq!(records[1], (tag::FRAME_EVENT, bytes(&[EVENT_VIEW_RETIRE, 3, 0])));
        assert_eq!(records[2], (tag::FRAME_EVENT, bytes(&[EVENT_VIEW_RETIRE, 7, 0])));
        assert_eq!(frame_end_records(5, 9, None, &[]).len(), 1);
    }

    /// The helper reads a copy's pixels after its arguments (`CALL_COPY_PIXELS`, feed.rs): the
    /// count says where they start, and the fifth word names the texture.
    #[test]
    fn a_picture_names_its_texture_where_the_helper_reads_it() {
        let head = picture_head(9, 64, 32, 21, 8192);
        let count = head[3] as usize;
        let after_arguments = &head[4 + count..];
        assert_eq!(
            (head[0], after_arguments[0], after_arguments[1], after_arguments[4]),
            (CALL_COPY_PIXELS, 64, 32, 9)
        );
        // It names no surface, so the file's count of lacking handles does not move.
        let mut files = FileTextures::default();
        assert!(files.note_named(tag::CALL, &[&bytes(&head)], [0, 0]).is_empty());
    }

    #[test]
    fn the_file_s_set_follows_its_records() {
        let mut files = FileTextures::default();
        assert!(files.wants(7, 1));
        files.note_record(tag::TEXTURE, &[&bytes(&[7, 0])]);
        // From the stream: its first naming notes the revision, and reads nothing.
        assert!(!files.wants(7, 1));
        assert!(!files.wants(7, 1));
        // A new revision reads again.
        assert!(files.wants(7, 2));
        files.note_record(tag::TEXTURE_GONE, &[&bytes(&[7])]);
        assert!(files.wants(7, 1));
        files.note_record(tag::CALL, &[&bytes(&[CALL_CREATE_TEXTURE, 0, 8, 0])]);
        files.note_record(tag::CALL, &[&bytes(&[CALL_TEXTURE_LEVEL, 0, 9, 0])]);
        assert!(!files.wants(8, 1));
        assert!(!files.wants(9, 1));
    }

    /// Risk 42: a texture's levels are freed at their unlock, so a file that opens later gets
    /// the texture by its naming. Each file starts with a set of its own (`tee` makes a new
    /// `FileTextures`): a texture in an earlier file, or named before this file opened, is
    /// read for this file at its first naming in it.
    #[test]
    fn each_file_reads_a_texture_at_its_first_naming_in_that_file() {
        let mut first = FileTextures::default();
        assert!(first.wants(7, 3));
        first.have.insert(7, 3);
        assert!(!first.wants(7, 3));
        let mut second = FileTextures::default();
        assert!(second.wants(7, 3));
    }

    #[test]
    fn a_handle_that_goes_during_its_read_is_noted() {
        let mut files = FileTextures {
            reading: Some(5),
            ..Default::default()
        };
        files.note_record(tag::TEXTURE_GONE, &[&bytes(&[6])]);
        assert!(!files.reading_gone);
        files.note_record(tag::TEXTURE_GONE, &[&bytes(&[5])]);
        assert!(files.reading_gone);
    }

    #[test]
    fn a_texture_that_failed_is_tried_once() {
        let mut files = FileTextures::default();
        files.lacking.insert(3);
        assert!(!files.wants(3, 1));
    }

    /// The prologue's question (W863) answers as a naming would and changes nothing: a new
    /// texture and a new revision are wanted, a failed one and one of unknown revision are not.
    #[test]
    fn the_question_of_a_wanted_texture_changes_nothing() {
        let mut files = FileTextures::default();
        files.lacking.insert(3);
        files.have.insert(4, 7);
        files.have.insert(5, REVISION_UNKNOWN);
        let asked: Vec<bool> = [(2, 1), (3, 1), (4, 7), (4, 8), (5, 9)]
            .iter()
            .map(|&(handle, revision)| files.would_want(handle, revision))
            .collect();
        assert_eq!(asked, [true, false, false, true, false]);
        assert_eq!(files.have.get(&5), Some(&REVISION_UNKNOWN));
        assert!(!files.have.contains_key(&2));
    }

    #[test]
    fn the_records_that_name_a_handle_count_what_the_file_lacks() {
        let mut files = FileTextures::default();
        files.note_record(tag::TEXTURE, &[&bytes(&[10])]);
        let cases: [(u32, Vec<u32>); 5] = [
            (tag::DRAW_UP, vec![20]),
            (tag::COPY_TILE, vec![1, 21, 10]),
            (tag::READ_PIXELS, vec![1, 22]),
            (tag::CALL, vec![CALL_COPY_PIXELS, 0, 0, 4, 23, 0, 0, 10]),
            (tag::CALL, vec![CALL_RENDER_TARGET, 0, 0, 2, 24, 99]),
        ];
        let mut named = Vec::new();
        for (record, words) in &cases {
            named.extend(
                files
                    .note_named(*record, &[&bytes(words)], [99, 0])
                    .into_iter()
                    .map(|(handle, _)| handle),
            );
        }
        assert_eq!(named, vec![20, 21, 22, 23, 24]);
        assert_eq!(files.records_naming_lacking, 5);
        // Logged once, counted each time; handle 0 and a known handle do not count.
        assert!(files.note_named(tag::DRAW_UP, &[&bytes(&[20])], [99, 0]).is_empty());
        assert_eq!(files.records_naming_lacking, 6);
        assert!(files.note_named(tag::DRAW_UP, &[&bytes(&[0])], [99, 0]).is_empty());
        assert!(files.note_named(tag::DRAW_UP, &[&bytes(&[10])], [99, 0]).is_empty());
        assert_eq!(files.records_naming_lacking, 6);
    }

    /// A reply memory that grows has the next generation, the new capacity in its head, the
    /// number of the last answer and the counts.
    #[test]
    fn the_reply_memory_grows_to_the_next_generation() {
        unsafe {
            let ring = format!("nirender-test-grow-{}", std::process::id());
            let mut reply = super::Reply::create(&ring, 64).unwrap();
            (reply.base.add(super::REPLY_REQUEST) as *mut u32).write_volatile(5);
            reply.requests = 5;
            assert!(reply.grow(256));
            assert_eq!((reply.generation, reply.capacity, reply.requests), (1, 256, 5));
            assert_eq!((reply.base.add(super::REPLY_CAPACITY) as *const u32).read_volatile(), 256);
            assert_eq!((reply.base.add(super::REPLY_REQUEST) as *const u32).read_volatile(), 5);
            reply.close();
        }
    }

    /// The words of a record are the same bytes as before the view without a copy: each value
    /// as its little-endian bytes.
    #[test]
    fn the_words_are_their_little_endian_bytes() {
        let values = [0u32, 1, 0x0102_0304, u32::MAX, 0xDEAD_BEEF];
        let expected: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(super::words(&values), &expected[..]);
        assert!(super::words(&[]).is_empty());
    }

    /// The HEADER record carries the stream format and this build's id after the four words
    /// of before, and the helper's reader of the record takes them back.
    #[test]
    fn the_header_record_names_the_stream_format_and_the_build() {
        use crate::stream_format::*;
        let header = super::header_record(1920, 1080, 0x1234);
        assert_eq!(header.len(), HEADER_BYTES);
        assert_eq!(&header[..12], super::words(&[1920, 1080, 0x1234]));
        assert_eq!(header_format(&header), STREAM_FORMAT);
        assert_eq!(header_build_id(&header), crate::BUILD_ID);
        assert!(accept_header(&header, "a reader").is_ok());
    }

    /// A 4096 x 4096 ARGB texture with mips is 89 478 484 bytes of pixels: its one record does
    /// not fit a 64 MiB ring, and its level 0 (64 MiB) misses the ring by the heads alone. In
    /// a 128 MiB ring the one record fits. A level over the ring is the only thing dropped.
    #[test]
    fn a_texture_goes_level_by_level_when_its_record_does_not_fit() {
        let mib = 1u64 << 20;
        let levels: Vec<usize> = (0..13).map(|level| ((4096 >> level).max(1) as usize).pow(2) * 4).collect();
        assert_eq!(levels.iter().sum::<usize>(), 89_478_484);
        let tables = 36 + 14 * 4 + 13 * 4 * 2;
        assert_eq!(super::level_plan(128 * mib, tables, &levels), None);
        let plan = super::level_plan(64 * mib, tables, &levels).unwrap();
        assert_eq!(plan[0], false);
        assert!(plan[1..].iter().all(|fits| *fits));
        let plan = super::level_plan(65 * mib, tables, &levels).unwrap();
        assert!(plan.iter().all(|fits| *fits));
        // A small texture always goes whole.
        assert_eq!(super::level_plan(64 * mib, tables, &[256 * 256 * 4, 128 * 128 * 4]), None);
    }
}
