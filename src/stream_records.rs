//! The records of the stream between the plugin and the helper: their tags, the words of their
//! fixed heads, the bits of their flag words, and the numbers of the render link that the
//! records carry (the scene kinds, the classes, the frame events, the calls and the flags of a
//! scene).
//!
//! This file is the one home of these numbers. The plugin crate has it as `stream_records`, and
//! the host crate (`host/src/lib.rs`) reads the same file with a `#[path]` module, as it reads
//! `stream_format.rs`: the two crates share no dependency, and a copy would drift. The file uses
//! nothing of either crate. The host crate makes it public (`nirender_wgpu::stream_records`):
//! the extension of mgeHost64 names the classes and the kinds from here.
//!
//! The plugin's `capture::tag` is [`tag`]; its `link` re-exports the numbers of the render link
//! below, and `tools/check_contract.py` compares them with `contract/mge_render_link.h`, the
//! source of the contract for d3d8.dll. `tools/check_handshake.py` refuses a second definition
//! of a top-level constant of this file in the two crates and in mgeHost64. `tools/
//! check_stream_tags.py` compares the fixed part of each record that `capture.rs` writes with
//! the helper's `tag::least_length`, and guards the tag numbers against another branch.
//!
//! A change of a number here, or of the meaning of a record, is a change of the stream:
//! bump `stream_format::STREAM_FORMAT` with it.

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
    /// flags (`SCENE_END_*`, [`super::SCENE_END_QUEUE_OPEN`]).
    pub const SCENE_END: u32 = 4;
    /// kind, a, b
    pub const FRAME_EVENT: u32 = 5;
    /// The object of the draws that follow: kind, class, flags, geometry, then its name.
    pub const OBJECT: u32 = 6;
    // Tag 7 (a `MgeLinkDrawStateV1` with its lights) is retired (step R7b): no other tag
    // takes its number.
    /// command, a, b, c; then the data at an address: 16 floats for a transform. Only a
    /// transform is written (see `capture::command`).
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
    /// The material of a shape as facts: the handle (a hash of the words), then the words
    /// ([`super::material`]). See `material_stream`.
    pub const MATERIAL: u32 = 19;
    /// The draw of a shape: geometry handle, material handle, flags ([`super::shape`]), light
    /// count, the scene ambient, the world matrix (16 floats), the 14 colour values of the
    /// material, the bone count; then the keys of the lights (4 bytes each), then the matrix of
    /// each bone. With the flag `EFFECTS`, before the bones come the stages of the texture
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
    /// A retained instance (`instance_stream`): id, class, flags ([`super::instance`]),
    /// geometry handle, material handle, the rows 0 to 2 of its world matrix (12 floats), the
    /// exact translation (3 doubles), the stored translation (3 floats), the 14 colours of its
    /// material; then its name. The same id again replaces the instance.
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
    /// table: the ambient light (`D3DRS_AMBIENT`), the flags ([`super::retained_scene`]), the
    /// fog of a draw (4 words, see `FOG` of the shape record) with the flag `FOG`, or with the
    /// fog off the colour of the property with the flag `FOG_COLOR`; then the sun with the flag
    /// `SUN`. One in a frame, at the first such shape the engine reaches.
    pub const RETAINED_SCENE: u32 = 28;
    /// The bones of a skinned instance the helper draws from its table (mode gpu), in each
    /// frame that the engine displays it: id, the number of bones, the world
    /// bound of the shape (the centre and the radius), then for each bone the matrix of its
    /// rotation and scale (9 floats, by columns) and its exact translation in the world (3
    /// doubles), as `camera_space::skin_bones` makes them (the helper's `retained::BONE_BYTES`).
    pub const INSTANCE_BONES: u32 = 29;
    /// A map tile (`map_tiles`): the ticket, the rendered texture, the texture of the tile.
    /// The host gives the texture of the tile a copy of the rendered texture with alpha 1.
    /// With a ticket other than 0 it also reads the pixels of the copy, without a wait, and
    /// puts them into the tile memory when the GPU has them (`player/tiles.rs` of the helper).
    pub const COPY_TILE: u32 = 30;
    /// A sorted blend of the table at its place in the flush of the engine's main sorted
    /// queue: id. The engine sorted the instance with its own blends
    /// (`instance_stream::queue_blend`); the host draws it at this place in the order of the
    /// queue's draws (`Player::instance_queued`).
    pub const INSTANCE_QUEUED: u32 = 31;
    /// A shape of the table at its place in the engine's walk, in a scene with a view of its
    /// own (`instance_stream::Route::Places`): id. The host draws the view's shapes at their
    /// places, in the order of the walk's draws (`instance_stream::walk_place`,
    /// `Player::view_place`). The main view writes none: the table draws its blends at their
    /// places in the shown list.
    pub const INSTANCE_WALK: u32 = 32;
    /// A light of the light manager was destroyed (`NiDX8LightManager::RemoveLight`): its
    /// key. The engine gives the key to the next light it makes. Sent for each destroyed light,
    /// also one that never went as a [`LIGHT`] record. See `light_stream::forget`, and
    /// `Player::light_gone` of the helper.
    pub const LIGHT_GONE: u32 = 33;
    /// The lights of the world that are on (`world_lights`): the number, then their keys. Sent
    /// at the start of a world scene when the set changed. The values of each light go as
    /// [`LIGHT`] records before it. Then the object that holds each light, in the order of the keys
    /// ([`INSTANCE_OWNER`]; 0: none); a capture of before 2026-12-30 ends after the keys. Then what each
    /// object covers of its light (`lamp_shade`), a word with three bytes: the degrees from straight
    /// up, the degrees from straight down, and the size of the covering parts in world units; 0 for
    /// nothing. The helper: `RetainedSet::set_world_lights`, `set_light_holders`.
    pub const WORLD_LIGHTS: u32 = 34;
    /// The particles of a particle system's draw, before its [`INSTANCE_DRAW`]: the key of its
    /// geometry (the address of the particle data), the count, the radius, the camera's right
    /// and up in model space, then 20 bytes a particle (the position, the size, the colour), as
    /// the particle tail of a [`SHAPE`] record has them (`instance_stream`, particles plan step 2).
    /// The helper's `Renderer::particles` makes the quads under the key.
    pub const INSTANCE_PARTICLES: u32 = 35;
    /// The gamma ramp of the device (`SetGammaRamp`, a `D3DGAMMARAMP`): 256 u16 values each
    /// for red, green and blue. A state: written again after the header of a stream and of a
    /// file (see `capture::gamma_ramp`; the helper's `output_pass.rs`).
    pub const GAMMA_RAMP: u32 = 36;
    /// A texture or a level surface of the own device was freed: its handle. Its last
    /// `Release` sends it (`own_host`), on any thread. The address can come back for a later
    /// texture. The helper: `Renderer::texture_gone`.
    pub const TEXTURE_GONE: u32 = 37;
    /// A geometry data was destroyed: its handle (the address of the data) and its unique id.
    /// `NiRenderer_static::RemoveGeometryData`, from the data's destructor, sends it
    /// (`geometry_stream::gone`; from the cell worker at the next drain of `worker_events`).
    /// The helper removes the geometry only when its unique id is this one
    /// (`Renderer::geometry_gone`): a later data can get the same handle.
    pub const GEOMETRY_GONE: u32 = 38;
    /// A material record went: its handle. The main thread sends it when the record names a
    /// device texture that was freed (`material_stream::drain_freed_textures`), and when no
    /// instance names the record and no draw noted it for 1024 to 2048 frames
    /// (`material_stream::sweep`, W720). A later draw with the same content sends the record
    /// again. The helper removes the material when no instance of its table names it any more
    /// (`Player::drop_gone_materials`).
    pub const MATERIAL_GONE: u32 = 39;
    /// A move of a sent instance (`instance_stream::send_move`): the id, the rows 0 to 2 of
    /// the world matrix (12 floats), the exact translation (3 doubles), the stored translation
    /// (3 floats) and the world bound (4 floats). The other values stay those of its last
    /// [`INSTANCE`]. The helper: `Player::instance_move`.
    pub const INSTANCE_MOVE: u32 = 40;
    /// The words of an [`INSTANCE_MOVE`].
    pub const INSTANCE_MOVE_WORDS: usize = 26;
    /// The state of the UV controller of a geometry (`geometry_stream::send_uv`): the handle,
    /// the unique id, the texture set in the low half and the flags in the high half (1: the
    /// state of the vertices of the `GEOMETRY` record just before), then the U offset, the V
    /// offset, the U tiling and the V tiling of the controller. The helper:
    /// `Player::geometry_uv_record` (`uv_animation`).
    pub const GEOMETRY_UV: u32 = 41;
    /// The words of a [`GEOMETRY_UV`].
    pub const GEOMETRY_UV_WORDS: usize = 7;
    /// The targets of the morph controller of a geometry (`geometry_stream::send_morph_targets`):
    /// the handle, the unique id, the number of targets, the vertices of a target; then the
    /// positions of each target (3 floats a vertex), one target after the other. The helper:
    /// `Renderer::morph_targets` (`morph.rs`).
    pub const MORPH_TARGETS: u32 = 42;
    /// The words of the head of a [`MORPH_TARGETS`], before the positions.
    pub const MORPH_TARGETS_HEAD_WORDS: usize = 4;
    /// The weights of the targets for the new revision of a geometry (`send_morph_weights`):
    /// the handle, the unique id, the number of weights, then the weights. The helper:
    /// `Renderer::morph_weights`.
    pub const MORPH_WEIGHTS: u32 = 43;
    /// The words of the head of a [`MORPH_WEIGHTS`], before the weights.
    pub const MORPH_WEIGHTS_HEAD_WORDS: usize = 3;
    /// The game made its renderer again at a new size (`TES3Game::restartRenderer`: its
    /// Options menu, or a resize of its window): the width and the height of the picture and
    /// the game's window, as the HEADER has them. The helper makes its back buffer again
    /// (`Player::size`; the live loop does it between two frames).
    pub const SIZE: u32 = 44;
    /// The ids of the plugin's instances (`instance_stream::send_census`): the number, then the
    /// ids. The helper holds no other instance: one that it holds and this list lacks lost its
    /// [`INSTANCE_DELETE`]. A helper of an older build skips the record.
    pub const INSTANCE_CENSUS: u32 = 45;
    /// What does not change with the camera of a texture effect under a turning billboard
    /// (`effect_chain`): the id, the coordinate mode, the number of links, the world of the node
    /// above the first turning billboard (13 words), its exact place (3 doubles), each link (its
    /// kind: the billboard's mode 0 to 2, or 3 for no turn; its local transform, 13 words), the
    /// model projection (12 words). The helper: `effect_turn`.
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
    /// The PBR maps of a texture (W755, `pbr_maps`, only with the PBR maps on): the
    /// handle of the texture, the handle of its normal map, the handle of its spec map (0 for
    /// none), and the flags (`pbr_maps::FLAG_*`: `FLAG_HEIGHT` 1, `FLAG_SPEC_PBR` 2). It follows
    /// the TEXTURE records of the three. The maps go with their texture: each map has its own
    /// [`TEXTURE_GONE`].
    pub const TEXTURE_COMPANIONS: u32 = 50;
    /// The words of a [`TEXTURE_COMPANIONS`].
    pub const TEXTURE_COMPANIONS_WORDS: usize = 4;
    /// The land grid (`land_grid`, W811). The first word is 1 for a grid: then the origin in
    /// squares of 512 units (2 i32), then [`LAND_GRID_SQUARES`] texture handles of the base maps,
    /// row by row from the origin, 0 for no land. The first word is 0 for "none", alone: the land
    /// draws as before the grid. Sent at the start of a world scene when the grid changed, and
    /// again at the start of a capture file. The helper: `land_grid.rs`.
    pub const LAND_GRID: u32 = 51;
    /// The squares of the land grid: 48 x 48, the 3 x 3 loaded cells of 16 x 16 squares.
    pub const LAND_GRID_SQUARES: usize = 48 * 48;
    /// Retired (2026-12-22): the cells whose map tile recorded every shape that casts, 3 words. The
    /// distant statics of the loaded cells cast no shadow at all now, so no plugin sends it. The
    /// captures of before hold it, so the helper knows the tag and passes over the record.
    pub const MAP_MARKS: u32 = 53;
    /// The cast of a retained instance into the sun's shadow map (W437 8.1, D1438): its id, then
    /// 1 when the cast leaves it out (the engine's walk of the main world scene does not reach
    /// its shape: `animation::CastTest`) or 0 when it casts again. Sent at a change only. An
    /// `INSTANCE` record of the id sets the cast on, so after a reset the state goes again at the
    /// first test after the instance's record.
    pub const INSTANCE_CAST: u32 = 55;
    /// The object that a retained instance is part of, when that object holds a light of the world
    /// (a lantern, a brazier, a person with a torch): the instance's id, then the number of the
    /// object, which its lights have in [`WORLD_LIGHTS`]. A number is not used again. The shape
    /// casts no shadow of these lights. An `INSTANCE` record of the id takes the object away, so the
    /// plugin sends this after it.
    pub const INSTANCE_OWNER: u32 = 56;
}

/// The bits of the flags word of a [`tag::SHAPE`] record (`shape_stream`). An
/// [`tag::INSTANCE_DRAW`] has [`shape::EFFECTS`], [`shape::FOG`] and [`shape::QUEUED`] in its
/// flags as the shape record has them; an [`tag::INSTANCE`] has [`shape::RELATIVE`] and
/// [`shape::SKINNED`] (with the bits of [`instance`]).
pub mod shape {
    /// The world matrix is relative to the camera. Do not use the flags 2 and 0x200 again: old
    /// capture files have them.
    pub const RELATIVE: u32 = 1;
    /// The shape is skinned: the record has the palette of its bones after the lights. A skinned
    /// instance's world is the identity, and its bones come in `INSTANCE_BONES` records.
    pub const SKINNED: u32 = 4;
    /// The record is a particle system: the particles follow the lights, and the geometry
    /// handle is the key of the particle data. See [`super::tag::SHAPE`].
    pub const PARTICLES: u32 = 8;
    /// The record has the stages of the texture effects of the draw after the lights: for the
    /// environment map and then for the fog map, `EFFECT_STAGE_WORDS` each (zeros for an
    /// effect the draw does not have). See `shape_stream::effect_words`.
    pub const EFFECTS: u32 = 16;
    /// The record has the fog of the draw after the effects: the colour, the start and the
    /// end as `NiDX8RenderState::updateFogStates` computes them, and the range fog flag (4
    /// words). The density and the colour of a fog property change with the weather, so they
    /// come with each draw and not in the material record. See `shape_stream::fog_values`.
    pub const FOG: u32 = 32;
    /// The record is the draw of lines (`RenderLines`): its geometry has the vertices
    /// and the index list of the segments, and the helper draws it as a line list.
    pub const LINES: u32 = 64;
    /// The draw goes into the picture of the character of the inventory, and the Morrowind Code
    /// Patch has its draw function there: with the blend on it draws the shape in a way of its
    /// own (`shape_stream::code_patch_picture`). The helper draws the pass that blends in that
    /// way too.
    pub const CODE_PATCH_PICTURE: u32 = 128;
    // The flag 0x400 (the world bound at the end of the record) is retired (stream format 9): no
    // other flag takes its number.
    /// The draw is a draw of the flush of the engine's main sorted queue (`ports::base::
    /// in_main_flush`): the engine sorted it among its blends. A blend without the flag draws
    /// in place. The head of the stream says that the records carry the flag
    /// (`stream_format::HEADER_QUEUE_MARKED`).
    pub const QUEUED: u32 = 0x800;
}

/// The bits of the flags word of an [`tag::INSTANCE`] record (`instance_stream`), besides
/// [`shape::RELATIVE`] (as the shape record of the draw has it: the helper takes the
/// translation of the two the same way) and [`shape::SKINNED`] (the world is the identity).
pub mod instance {
    /// The instance is of the mode gpu: the helper draws it from its table.
    pub const BLOCK: u32 = 0x100;
    /// The engine's sorter takes the shape, from its alpha property's blend and no-sorter bits
    /// (`instance_stream::alpha_sorts`), so its places come at the flush of the queue (stream
    /// format 10).
    pub const SORTED_BLEND: u32 = 0x1000;
}

/// The bits of the flags word of a [`tag::RETAINED_SCENE`] record, the second word. What they
/// say follows comes in this order: the fog, or the colour of the fog property; then the sun.
pub mod retained_scene {
    /// The fog of the frame follows, 4 words (as [`super::shape::FOG`] of a shape record).
    pub const FOG: u32 = super::shape::FOG;
    /// The sun follows: the 26 words of the weather's sky light as the engine gives them to the
    /// device (`D3DLIGHT8`), after the fog.
    pub const SUN: u32 = 64;
    /// With the fog off, the colour of the fog property follows: one word in the place of the
    /// fog. The property keeps its colour while it is off.
    pub const FOG_COLOR: u32 = 128;
}

/// The words of a [`tag::MATERIAL`] record and the bits of its word 1 (`material_stream` of the
/// plugin, `material` of the helper).
pub mod material {
    /// The words for the properties and the textures and modes of the effects. A shorter record
    /// is refused.
    pub const PROPERTY_WORDS: usize = 91;
    /// The words of the static values of a texture effect, the values that do not change with
    /// the camera (`texture_pass_b::effect_static_words`): the environment map at
    /// [`PROPERTY_WORDS`], the fog map after it.
    pub const EFFECT_STATIC_WORDS: usize = 13;
    /// The number of words of a record: [`PROPERTY_WORDS`], then [`EFFECT_STATIC_WORDS`] for
    /// each of the two texture effects, for the stages of the table of the helper. A property
    /// with maps past the first 8 (the third decal and on) has their 5 words each after these.
    pub const WORDS: usize = PROPERTY_WORDS + 2 * EFFECT_STATIC_WORDS;

    pub const BLEND: u32 = 1;
    pub const ALPHA_TEST: u32 = 2;
    pub const DEPTH_TEST: u32 = 4;
    pub const DEPTH_WRITE: u32 = 8;
    pub const WIREFRAME: u32 = 16;
    pub const SMOOTH: u32 = 32;
    pub const DITHER: u32 = 64;
    pub const SPECULAR: u32 = 128;
    pub const FOG: u32 = 256;
    pub const STENCIL: u32 = 512;
    pub const ENVIRONMENT_MAP: u32 = 1024;
    pub const FOG_MAP: u32 = 2048;
    pub const PROJECTED_LIGHTS: u32 = 4096;
    pub const PROJECTED_SHADOWS: u32 = 8192;
    /// The fog property of the shape is its own, not the cell's: words 78 and 79 hold its
    /// colour and its density, 54 and 55 its start and end as the render state computes them.
    /// Engine-rules R11 (the skill wgpu-renderer-dev).
    pub const OWN_FOG: u32 = 16384;
    /// The alpha property has the no-sorter bit (bit 13): the engine's accumulator draws the
    /// blend at once, in the order of the scene, out of the engine's sort, and the table draws
    /// it with the opaque.
    pub const NO_SORTER: u32 = 32768;
}

// ---- the numbers of the render link that the records carry (`contract/mge_render_link.h`)

/// The calls of the render link, as a [`tag::CALL`] record names them.
pub const CALL_TEST_DEVICE: u32 = 1;
pub const CALL_BEGIN_SCENE: u32 = 2;
pub const CALL_END_SCENE: u32 = 3;
pub const CALL_CLEAR: u32 = 4;
pub const CALL_VIEWPORT: u32 = 5;
pub const CALL_PRESENT: u32 = 6;
pub const CALL_RENDER_TARGET: u32 = 7;
pub const CALL_CREATE_VERTEX_BUFFER: u32 = 8;
pub const CALL_CREATE_INDEX_BUFFER: u32 = 9;
pub const CALL_ADD_REF: u32 = 10;
pub const CALL_RELEASE: u32 = 11;
pub const CALL_BUFFER_LOCK: u32 = 12;
pub const CALL_BUFFER_UNLOCK: u32 = 13;
pub const CALL_BUFFER_DESCRIPTION: u32 = 14;
pub const CALL_TEXTURE_LEVEL: u32 = 15;
pub const CALL_CUBE_FACE: u32 = 16;
pub const CALL_SURFACE_DESCRIPTION: u32 = 17;
pub const CALL_SURFACE_LOCK: u32 = 18;
pub const CALL_SURFACE_UNLOCK: u32 = 19;
pub const CALL_CREATE_TEXTURE: u32 = 20;
pub const CALL_CREATE_DEPTH_BUFFER: u32 = 21;
pub const CALL_CREATE_IMAGE_SURFACE: u32 = 22;
pub const CALL_COPY_PIXELS: u32 = 23;
pub const CALL_GET_RENDER_TARGET: u32 = 24;
pub const CALL_GET_DEPTH_BUFFER: u32 = 25;
pub const CALL_DISCARD_BYTES: u32 = 26;

/// The commands of the render link, as a [`tag::COMMAND`] record names them.
pub const COMMAND_RENDER_STATE: u32 = 1;
pub const COMMAND_STAGE_STATE: u32 = 2;
pub const COMMAND_TRANSFORM: u32 = 3;
pub const COMMAND_DRAW_INDEXED: u32 = 4;
pub const COMMAND_DRAW: u32 = 5;

/// A flag of the scene record: `camera_origin` is valid, the camera is the world camera or the
/// first-person camera.
pub const SCENE_HAS_CAMERA_ORIGIN: u32 = 0x1;
/// A flag of the scene record: the player is in an interior cell. A renderer draws no distant
/// land then.
pub const SCENE_INTERIOR: u32 = 0x2;
/// A flag of the scene record: the game hides the sky (the application culled the sky root, or
/// there is no sky root). The world scene has no sky draw then.
pub const SCENE_SKY_HIDDEN: u32 = 0x4;
/// A flag of the scene record: the renderer's target at `BeginPaint` is the back buffer
/// (`currentRenderTarget`, the target that the device has, not the one that `SetRenderTarget`
/// asked for).
pub const SCENE_BACK_BUFFER: u32 = 0x8;
/// A flag of the scene record: the game draws the world in wireframe: the shared wireframe
/// property of `TES3Game`, which the console command ToggleWireframe turns on
/// (`link_client::game_wireframe`).
pub const SCENE_WIREFRAME: u32 = 0x10;
/// A flag of the scene record: the scene's cell is like an exterior: an exterior, or an interior
/// cell with the game's flag "behaves like an exterior" (`Cell::cellFlags` 0x80;
/// `link_client::cell_of_scene`). With no cell (the main menu) the scene is like an exterior
/// too. The one source of "like an exterior" (stream format 9).
pub const SCENE_LIKE_EXTERIOR: u32 = 0x20;
/// A flag of the scene record: the scene's camera is the world camera (`Click::world_camera`):
/// the helper takes it from here, not from the camera of an earlier scene. Stream format 10.
pub const SCENE_WORLD_CAMERA: u32 = 0x40;

/// A flag of a [`tag::SCENE_END`] record: the engine's sorted queue stays open after the scene:
/// a later scene of the same camera flushes it (`ports::base::main_queue_open`).
pub const SCENE_END_QUEUE_OPEN: u32 = 0x1;

/// The bits of `SceneV1::repeat_walk` (the word at offset 52 of a scene record, stream format 7)
/// that hold the first slot of a repeat plus 1.
pub const SCENE_REPEAT_MASK: u32 = 0xFF;
/// The bit of `SceneV1::repeat_walk` that says the plugin walks this scene's root with the
/// world walk (`world_walk::walk_due`), so that an `EVENT_WORLD_WALK` follows in the scene.
pub const SCENE_WALK_DUE: u32 = 0x100;

pub const TEXTURE_DYNAMIC: u32 = 0x1;
/// The texture is a normal map of a PBR pack (`_nh` or `_n`): the helper makes its missing mip
/// levels with the normals normalized again (W755).
pub const TEXTURE_NORMAL_MAP: u32 = 0x2;
/// The texture is a spec map of a PBR pack (`_spec`): the helper makes its missing mip levels
/// from the stored values of each channel (W755).
pub const TEXTURE_SPEC_MAP: u32 = 0x4;

/// The kinds of a scene. A scene is the time between `BeginPaint` and `EndPaint` of the
/// renderer. [`SCENE_OTHER`]: a scene of a camera the plugin does not name, or of the world
/// camera on another root (a mod's subject).
pub const SCENE_OTHER: u32 = 0;
/// The world scene of the game: the world camera on the world scene graph, the sky at its
/// start, then the world (one Click of the world camera).
pub const SCENE_WORLD: u32 = 1;
/// The sorted blends of the engine's queue in a scene of their own: the world camera with a
/// culled root (MGE XE's second Click of the world camera, when the frame has no water and no
/// shadows).
pub const SCENE_SORTED_ALPHA: u32 = 2;
/// The water scene: the world camera on the water plane and the flush of the engine's queue,
/// after the plane with the camera above the water, before it below.
pub const SCENE_WATER: u32 = 3;
/// The shadow camera: a pass of the stencil volumes.
pub const SCENE_SHADOW_VOLUME: u32 = 4;
/// The shadow casters' scene: the shadow camera's redraw of the actors that cast a stencil
/// shadow, in colour, after the world scene and its shadow volumes, into the depth of the
/// world.
pub const SCENE_SHADOW_CASTERS: u32 = 5;
/// The first-person scene of the arm camera: the arms and the weapon (and the sun glare), after
/// the world views and a clear of the depth, with the depth test on.
pub const SCENE_FIRST_PERSON: u32 = 6;
/// The user interface scene: the world views are done.
pub const SCENE_UI: u32 = 7;
pub const SCENE_RACE_MENU_HEAD: u32 = 8;
/// The splash camera: load screens and the main menu background.
pub const SCENE_SPLASH: u32 = 9;
pub const SCENE_CHARACTER_PREVIEW: u32 = 10;
pub const SCENE_LOCAL_MAP: u32 = 11;
pub const SCENE_WATER_REFLECTION: u32 = 12;

/// The classes of the object of a draw. [`CLASS_UNKNOWN`]: a shape of the world scene under no
/// root that the classes know: the actors, their parts, and objects hung elsewhere.
pub const CLASS_UNKNOWN: u32 = 0;
/// The sky dome: the shapes under the weather's sky dome node.
pub const CLASS_SKY_DOME: u32 = 1;
pub const CLASS_SKY_NIGHT: u32 = 2;
/// The clouds: the shapes under the weather's clouds node (`WeatherController::sgSkyClouds`).
pub const CLASS_SKY_CLOUDS: u32 = 3;
pub const CLASS_SKY_SUN: u32 = 4;
pub const CLASS_SKY_MOON: u32 = 5;
/// The moon shadow: the one shape "Moon Shadow" under the "Shadow Node" of each moon
/// (`Moon::ctor` 0x4443B0), the disc that keeps the stars out of the moon.
pub const CLASS_SKY_MOON_SHADOW: u32 = 6;
/// Below the sky root, but none of the known parts.
pub const CLASS_SKY_OTHER: u32 = 7;
/// The sun's glare: the shapes under the weather's sun glare node, not under the sky root. It is
/// the last class of the sky.
pub const CLASS_SUN_GLARE: u32 = 8;
pub const CLASS_WEATHER_PARTICLES: u32 = 9;
/// The water plane of the game: not a thing of the world (the extension draws its water).
pub const CLASS_WATER_PLANE: u32 = 10;
/// The land: the shapes under the engine's WorldLandscape root.
pub const CLASS_LANDSCAPE: u32 = 11;
/// A shape under the engine's root of the objects of the cells.
pub const CLASS_OBJECT: u32 = 12;
pub const CLASS_SHADOW_VOLUME: u32 = 13;
pub const CLASS_SHADOW_OVERLAY: u32 = 14;
pub const CLASS_FIRST_PERSON: u32 = 15;
pub const CLASS_UI: u32 = 16;
/// A ripple shape of the game. The ripple node is below the water plane node.
pub const CLASS_WATER_RIPPLE: u32 = 17;
/// The sky's classes, [`CLASS_SKY_FIRST`] to [`CLASS_SKY_LAST`] (1 to 8): the dome, the night,
/// the clouds, the sun, the moons, their shadows, the rest of the sky, and the sun glare.
pub const CLASS_SKY_FIRST: u32 = CLASS_SKY_DOME;
pub const CLASS_SKY_LAST: u32 = CLASS_SUN_GLARE;

/// The frame events, the kind of a [`tag::FRAME_EVENT`] record.
pub const EVENT_CLEAR: u32 = 1;
/// The renderer took a target (stream format 10: only when it took it).
pub const EVENT_SET_TARGET: u32 = 2;
pub const EVENT_SWAP: u32 = 3;
/// The walk of the world camera's root left the sky root: the world of the frame starts here
/// (`world_walk`; the header bit `stream_format::HEADER_WORLD_WALK`).
pub const EVENT_WORLD_WALK: u32 = 4;
/// The engine drew the main sorted queue of the Click (`queue_flush`): the end of its flush
/// (the header bit `stream_format::HEADER_QUEUE_FLUSH`).
pub const EVENT_QUEUE_FLUSHED: u32 = 5;
/// A view slot is free again (`view_slots`): its bit goes from every instance. a: the slot. It
/// comes after the record at which the slot's last items run (a flush's record or `FRAME_END`)
/// and before the slot's reuse: after `FRAME_END` (60 frames with no scene, a second slot, a
/// destroyed target), after a flush's record (a second slot, a destroyed target), before the
/// scene of a key that takes the slot back, and in a target's destructor for a slot whose items
/// ran. The header bit `stream_format::HEADER_SCENE_VIEWS`.
pub const EVENT_VIEW_RETIRE: u32 = 6;
/// Every view slot is open or used since the last flush (`view_slots`): the helper runs the
/// frame's work so far, as for a read of pixels. a: 0; 1 when the plugin waits for a map tile of the
/// frame (`stream_format::HEADER_TILES_IN_FRAME`).
pub const EVENT_FLUSH: u32 = 7;
/// The mod's options of a view changed (`view_options`), as a scene of the view in slot a opens.
/// b: the parts, a bit set (`MGEApi.h`, `ViewPart`). A retired slot has none. With the header
/// bit `stream_format::HEADER_SCENE_VIEWS`.
pub const EVENT_VIEW_OPTIONS: u32 = 8;
