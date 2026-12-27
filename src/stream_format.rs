//! The format of the stream between the plugin and the helper: one number that both compare.
//!
//! This file is the one home of the number. The plugin crate has it as `stream_format`, and
//! the host crate (`host/src/lib.rs`) reads the same file with a `#[path]` module: the two
//! crates share no dependency, and a copy would drift. The file uses nothing of either crate.
//!
//! The plugin writes the number into the HEADER record, the first record of the ring and of
//! every capture file, after the plugin's build id. The live helper reads it before anything
//! else and stops on a difference (`live::run`); a replay stops on a difference too (D131).
//!
//! Bump [`STREAM_FORMAT`] with a change of the meaning or the offset of a word of the ring
//! head, of the start of the records, of a record tag's layout or meaning, or of the HEADER
//! record; name the bump in the commit message. A new word in the free area of the ring head,
//! read as 0 from an older writer whose 0 means the behaviour before the word, needs none.
//!
//! The file is also the one home of the exit codes of the helper that the plugin reads, of
//! the ids of the messages of the helper for the game process, and of the layout of the
//! HEADER record and of the shared memories of a stream (the ring, the reply memory, the
//! tile memory, the message memory). `tools/check_handshake.py` refuses a second definition
//! of any constant of this file in the two crates and in mgeHost64.
//!
//! The exit codes of numidium.exe (the failure-path design, section 4):
//!
//! | code | meaning |
//! | --- | --- |
//! | 0 | ended as asked |
//! | 1 to 9 | its IPC host mode (`error.rs` of mgeHost64) |
//! | 10 to 29 | a refusal with a message box of its own: 10 the stream format, 11 the extension format, 20 the GPU or the window ([`EXIT_GPU`]), 21 a driver that gave no answer at the start ([`EXIT_GPU_HANG`]) |
//! | 30 | the watchdog of the helper: its frame thread made no progress for [`STALL_SECONDS`]; numidium.dmp written |
//! | 31 | the plugin ended the helper: no read of the ring for the limit of its allowance ([`limit`]) |
//! | 32 | the plugin ended a helper that is too old for the ring head ([`EXIT_HELPER_TOO_OLD`]) |
//! | 33 | as 30, while a write to the disk waited ([`EXIT_STALLED_DISK`]) |
//! | 34 | the graphics device was lost; no minidump ([`EXIT_DEVICE_LOST`]) |
//! | 40, 41 | a replay only: a fault of the stage shaders ([`EXIT_REPLAY_STAGE_SHADERS`]) or of a check ([`EXIT_REPLAY_CHECKS`]) |
//! | 0xc0000409 | a Rust panic (the fast fail of the abort); numidium.dmp written by the panic hook |
//! | other 0xC... | an exception (0xc0000005 an access violation); numidium.dmp written by the exception filter |
//!
//! The plugin's `check_host` reads them: for 10 to 29 the helper showed its message and the
//! plugin adds no second box ([`helper_said_why`]); for the rest the plugin runs the failure
//! path (`failure.rs`: the autosave, then its box).
//!
//! The words of the head of the ring ([`RING_HEAD`] bytes; each has its constant below, the
//! one home of its offset for the plugin and the host crate):
//!
//! | offset | type | writer | word |
//! | --- | --- | --- | --- |
//! | 0 | u32 | plugin | the magic |
//! | 4 | u32 | plugin | the capacity of the data |
//! | 8 | u64 | plugin | the bytes written |
//! | 16 | u64 | helper | the bytes read |
//! | 24 | u32 | plugin | 1 when the game closed the stream |
//! | 32 | u32 | helper | the classes the helper draws itself |
//! | 36 | u32 | helper | 1 while the helper waits for a record |
//! | 40 | f32 | helper | the reach of the shadow map |
//! | 44 | u32 | helper | the busy time of a frame, microseconds |
//! | 48 | u64 | helper | the bytes read at the last frame shown |
//! | 56 | u64 | helper | the time of the last frame shown, ticks |
//! | 64 | i64 | plugin | the start of the next frame of the game, ticks |
//! | 72 | u32 | plugin | the game waits for the helper (Ryker's `fix/plugin-limits`) |
//! | 76 | u32 | helper | [`RING_ALLOWANCE`]: the seconds a step of the helper's frame thread may take |
//! | 80 | u32 | helper | [`RING_ENDING`]: the exit code that the helper announced, 0 for none |
//! | 84 | 3 x f32 | helper | [`RING_SHADOW_SWEEP`]: how far and where a shadow falls |
//! | 96 | f32 | helper | [`RING_ACTOR_SHADOWS`]: the distance of the actors' shadows |
//!
//! The free area of the ring head: 100 to 127.

/// The format of the stream that this build writes and reads. 2: the SIZE record (the game
/// made its renderer again at a new size, 2026-10-28). 3: the bone influences after the indexes
/// of a GEOMETRY record, for a shape that the game skins in software (2026-11-02). A helper of
/// format 2 would read such a vertex's list as its weights. 4: the records EFFECT_CHAIN,
/// EFFECT_TURN_CHECK and EFFECT_CHAIN_GONE, and a material record whose effect has the bit
/// 0x80000000 in its flags word and the id of its chain in the first word of its matrix
/// (2026-11-02). A helper of format 3 would draw such a stage with the id as a matrix word. 5: the
/// decal count of a material record is the whole count, and the maps past the 8 follow its words
/// (2026-11-02). A helper of format 4 would draw only two decals. 6: an `INSTANCE_STATE` record
/// of 12 bytes names its view slot (the retired header bit 1024, 2026-11-03). A helper of format 5
/// would read it as view 0 and hide a mirror's shape in the main view. 7: the word at offset 52
/// of a scene record (56 bytes) holds the first slot of a repeat in its low byte and the bit
/// `link::SCENE_WALK_DUE` (2026-11-04). A helper of format 6 would read a 0 there as a walk
/// that it expects, and wait for an event that does not come. 8: the record `INSTANCE_SHOWN`
/// carries the main view's displays, and `INSTANCE_STATE` no longer goes for the views (form D,
/// 2026-11-08). A helper of format 7 would draw nothing of the table in the main view. 9: the
/// scene flag `link::SCENE_LIKE_EXTERIOR` is the one source of "the cell is like an exterior",
/// and MGE XE's environment record no longer has it (W84, 2026-11-09). A helper of format 8 would
/// take every cell for a plain interior. A shape record no longer ends with the world bound of the
/// shape (the retired flag 0x400; no reader since the D126 batch 1). 10: the facts of a scene come
/// with its record (W298, 2026-11-10): the scene record (88 bytes) has the flag
/// `link::SCENE_WORLD_CAMERA`, the camera's position for every camera, its frustum, and MGE XE's
/// fog colour of the scene; a scene of the kind `SCENE_OTHER` has the walk event too;
/// `RETAINED_SCENE` comes at the start of each scene with a world, with MGE XE's fog colour when
/// MGE XE gives one; an instance record has the flag 0x1000 of the engine's sorter; and
/// `EVENT_SET_TARGET` comes only when the renderer took the target. A helper of format 9 would
/// take the position of a camera that is not relative for an origin. The tags `MAP_MARKS` (53)
/// and `INSTANCE_CAST` (55) came at format 10 with no bump (W437, 2026-12-16): the extension
/// format 7 of MGE XE is their guard.
pub const STREAM_FORMAT: u32 = 10;

/// The bytes of a HEADER record: the width and the height of the picture, the window of the
/// game, the abilities of the stream, the stream format, then the build id of the plugin as
/// ASCII, zero-padded. A HEADER of 16 bytes comes from a plugin before the handshake.
pub const HEADER_WIDTH_AT: usize = 0;
pub const HEADER_HEIGHT_AT: usize = 4;
pub const HEADER_WINDOW_AT: usize = 8;
pub const HEADER_ABILITIES_AT: usize = 12;
pub const HEADER_FORMAT_AT: usize = 16;
pub const HEADER_BUILD_ID_AT: usize = 20;
pub const HEADER_BUILD_ID_BYTES: usize = 64;
pub const HEADER_BYTES: usize = HEADER_BUILD_ID_AT + HEADER_BUILD_ID_BYTES;

/// A bit of the abilities word of the HEADER: the shape records carry the flag
/// `shape_stream::QUEUED` for the draws of the engine's main sorted queue.
pub const HEADER_QUEUE_MARKED: u32 = 1;
/// A bit of the same word: the world camera's Click marks the end of the sky's walk with the
/// frame event `link::EVENT_WORLD_WALK` (`world_walk`); the host starts the world there.
pub const HEADER_WORLD_WALK: u32 = 2;
/// A bit of the same word: the scene records carry `link::SCENE_BACK_BUFFER`.
pub const HEADER_SCENE_TARGET: u32 = 4;
/// A bit of the same word: the end of the flush of the main sorted queue comes as the frame
/// event `link::EVENT_QUEUE_FLUSHED` (`queue_flush`).
pub const HEADER_QUEUE_FLUSH: u32 = 8;
/// A bit of the same word: a retained blend that the engine draws in its walk has its place
/// there as the record `INSTANCE_WALK`.
pub const HEADER_WALK_PLACES: u32 = 16;
/// A bit of the same word: the scene records carry `link::SCENE_WIREFRAME`.
pub const HEADER_SCENE_WIREFRAME: u32 = 32;
/// A bit of the same word: the header says how the game combines an environment map
/// ([`HEADER_ENVMAP_LIT`]).
pub const HEADER_ENVMAP_KNOWN: u32 = 64;
/// A bit of the same word: the game's environment map stages take the lit colour (the
/// Morrowind Code Patch's hook, `texture_pipeline::envmap_lit` of the plugin).
pub const HEADER_ENVMAP_LIT: u32 = 128;
/// A bit of the same word: a `COPY_TILE` runs with the other work of its frame, in its order, and
/// the plugin does not count on a flush there. Before it waits for a tile of the frame in
/// progress, it sends `link::EVENT_FLUSH` with a 1.
pub const HEADER_TILES_IN_FRAME: u32 = 1024;
/// A bit of the same word: in a scene into a rendered texture, and in a scene of the back
/// buffer of `link::SCENE_OTHER`, every retained shape the engine displays has its place as
/// `INSTANCE_WALK` (or `INSTANCE_QUEUED`), and the helper draws the scene's shapes there in a
/// view of the scene's own (`instance_stream::Route::Places`).
pub const HEADER_VIEW_PLACES: u32 = 256;
/// A bit of the same word: the scene records carry the view slot (`link::SceneV1::view`, a
/// record of 56 bytes) and, since stream format 7, `link::SceneV1::repeat_walk`; a slot that
/// retires comes as the frame event `link::EVENT_VIEW_RETIRE` (`view_slots`).
pub const HEADER_SCENE_VIEWS: u32 = 512;
// The bit 1024 of the same word is retired (form D): the plugin kept one visibility bit for
// each view under it. No other ability takes it.
/// The number of view slots (`view_slots`): one bit of a `u32` mask for each. The view field
/// of a scene record holds a slot plus 1, so its values are 0 to `VIEW_SLOTS`.
pub const VIEW_SLOTS: usize = 32;

// The shared memories of a stream. The plugin makes each one, named after the ring; the
// helper opens it. The words of the ring head are in the table at the head of this file.

/// The names of the kernel objects of a stream are the ring's own name with a suffix. The
/// event that the plugin sets after a write while the helper waits for a record
/// ([`RING_WAITING`]).
pub const RECORDS_EVENT: &str = "-records";
/// The event that the helper sets when it has shown a frame, for the pacing of the game.
pub const SHOWN_EVENT: &str = "-shown";
/// The event that the helper sets after a read while the game waits for one
/// ([`RING_GAME_WAITING`]).
pub const READ_EVENT: &str = "-read";
/// The reply memory; one of a later generation has the generation after it
/// ([`reply_memory_name`]).
pub const REPLY_MEMORY: &str = ".reply";
/// The tile memory.
/// The name has the number of the slots: a helper with another number must not open it.
pub const TILES_MEMORY: &str = ".tiles16";
/// The message memory.
pub const MESSAGES_MEMORY: &str = ".messages";

/// The name of the reply memory of the ring `ring` in its generation `generation`:
/// `<ring>.reply`, then `<ring>.reply<generation>` after it grew.
pub fn reply_memory_name(ring: &str, generation: u32) -> String {
    if generation == 0 {
        format!("{ring}{REPLY_MEMORY}")
    } else {
        format!("{ring}{REPLY_MEMORY}{generation}")
    }
}

/// The first word of the ring head: the plugin made this memory.
pub const RING_MAGIC: u32 = 0x474E_5232;
/// The bytes of the ring head: the data starts here. A record can go around the end of the
/// data.
pub const RING_HEAD: usize = 128;
/// The number of data bytes (u32).
pub const RING_CAPACITY: usize = 4;
/// The bytes that the game wrote (u64).
pub const RING_WRITTEN: usize = 8;
/// The bytes that the helper read (u64).
pub const RING_READ: usize = 16;
/// 1 when the game closed the stream (u32).
pub const RING_CLOSED: usize = 24;
/// The classes of the game that the helper draws itself (one bit for each `CLASS_*`),
/// written by the helper at each frame, read by the plugin (`helper_takes`).
pub const RING_TAKES: usize = 32;
/// The helper waits for a record (1 while it does): the game sets the event of the ring
/// after a write only then.
pub const RING_WAITING: usize = 36;
/// The reach of the helper's shadow map in units of the world (the bits of an f32; 0
/// without shadows), for the animation policy of the plugin (`animation`).
pub const RING_SHADOW_REACH: usize = 40;
/// The way of the sun's light in the world times the length of the shadows that the helper's
/// culls keep (3 f32): a caster at `p` can shade the places from `p` to `p` + this. Zero without
/// shadows, and from a helper that does not write it: then [`RING_SHADOW_REACH`] alone says what
/// animates out of the view.
pub const RING_SHADOW_SWEEP: usize = 84;
/// How far from the camera the actors cast into the helper's shadow map, in units of the world
/// (f32): out of the view, they animate only within it. Read only with a sweep that is not zero.
pub const RING_ACTOR_SHADOWS: usize = 96;
/// The helper's busy time for each frame, in microseconds (u32), written at each frame it
/// shows, for the pacing of the game (`pacing` of the plugin).
pub const RING_BUSY: usize = 44;
/// The bytes that the helper had read at the end of the last frame that it showed (u64).
pub const RING_DONE_AT: usize = 48;
/// The time when the helper showed that frame, in ticks of the performance counter (u64).
pub const RING_DONE_TIME: usize = 56;
/// When the game starts its next frame (i64, ticks of the performance counter; `i64::MAX`
/// from the end of a frame to the start of the next), written by the pacing: while the game
/// writes a frame the helper waits for its records awake, and else it sleeps.
pub const RING_NEXT_START: usize = 64;
/// The game waits for the helper to read (1 while it does: for room in the ring, or for the
/// frame before the last one at the end of a frame): the helper sets the event
/// `<name>-read` after a read only then, and the game's wait ends on it.
pub const RING_GAME_WAITING: usize = 72;

/// The reply memory (`<ring>.reply`, `.reply<generation>` after it grew): the helper's answer
/// to a `READ_PIXELS` record. The number of the request (u32; the helper writes it last).
pub const REPLY_REQUEST: usize = 0;
/// The width and the height of the answer (u32 each); a width of 0: no such target.
pub const REPLY_WIDTH: usize = 4;
pub const REPLY_HEIGHT: usize = 8;
/// The number of pixel bytes that the memory holds (u32; the plugin writes it).
pub const REPLY_CAPACITY: usize = 12;
/// The bytes of the head: the pixels start here, 4 bytes each, blue first.
pub const REPLY_HEAD: usize = 16;

/// The tile memory (`<ring>.tiles`): the pixels of a `COPY_TILE` read, in the slot of its
/// ticket (the ticket modulo [`TILE_SLOTS`]). The plugin has at most this many tickets open,
/// so a slot is free when the helper writes it. The first frame outdoors has 9 tiles, a change of
/// cell 6. Another number needs another name of the memory ([`TILES_MEMORY`]).
pub const TILE_SLOTS: usize = 16;
/// The pixel bytes of a slot: a tile of 512 x 512 at most.
pub const TILE_BYTES: usize = 512 * 512 * 4;
/// The words of the head of a slot (u32 each): the ticket (the helper writes it last), the
/// width (0: no pixels for the ticket), the height, one unused word.
pub const TILE_TICKET: usize = 0;
pub const TILE_WIDTH: usize = 4;
pub const TILE_HEIGHT: usize = 8;
/// The bytes of the head of a slot: its pixels start here, 4 bytes each, blue first. A slot
/// is `TILE_HEAD + TILE_BYTES` bytes.
pub const TILE_HEAD: usize = 16;

/// The message memory (`<ring>.messages`): the messages of the helper's extension for the
/// game process, records of the number, the length and the bytes, which can go around the
/// end of the data. The first word of its head.
pub const MESSAGES_MAGIC: u32 = 0x4753_4D31;
/// The number of data bytes (u32; the plugin writes it).
pub const MESSAGES_CAPACITY: usize = 4;
/// The bytes that the helper wrote (u64), and that the game read (u64).
pub const MESSAGES_WRITTEN: usize = 8;
pub const MESSAGES_READ: usize = 16;
/// The bytes of the head: the data starts here.
pub const MESSAGES_HEAD: usize = 32;
/// The plugin's own message to MGE XE (`MGE_StreamMessage`, no bytes): a new helper took over
/// the stream after a failure (W849). MGE XE then sends its settings, its shader states and the
/// state of its distant land again at its next Present (`StreamRestartedId` in
/// mged3d8device.cpp). The plugin's own messages start at 0x100; the messages of the helper's
/// extension have the numbers below it (1: the distant land).
pub const MESSAGE_STREAM_RESTARTED: u32 = 0x100;
/// The plugin's own message to MGE XE (no bytes): the helper has ended (W869). MGE XE then
/// stops a wait for the helper's answer, the hold of a game load in the engine's loading bar,
/// until [`MESSAGE_STREAM_RESTARTED`] names a new helper (`StreamEndedId` in
/// mged3d8device.cpp).
pub const MESSAGE_STREAM_ENDED: u32 = 0x101;

/// The exit codes of the helper when the parts do not match. The helper's own table: 0 ok,
/// 1 to 9 its IPC host mode (`error.rs` of mgeHost64), 10 to 29 a refusal with a message box
/// (10 the stream format, 11 the extension format or no hello record, 20 to 29 the device or
/// the window), 30 to 39 a stall, an end by the plugin or a lost device, 40 to 49 a check of a replay (never a
/// live session). The plugin's `check_host` reads them with
/// [`helper_said_why`]: the helper showed its message, the plugin shows none.
pub const EXIT_STREAM_FORMAT: u32 = 10;
pub const EXIT_EXTENSION_FORMAT: u32 = 11;
/// The exit code of the GAME, not of the helper: MGE XE's `d3d8.dll` closes the game with it
/// after its box, when the plugin refused the renderer after it changed the game's code (the
/// plugin's export `nirender_refusal` says so, or the plugin has no such export). No helper
/// runs then. In this table so that no helper code takes the number.
pub const EXIT_PLUGIN_REFUSED: u32 = 12;
/// The GPU or the window cannot be used: no adapter on any backend, no binding arrays with
/// their room, no BC compression, too few sampled textures, no surface. The live start exits
/// with it, after its own box.
pub const EXIT_GPU: u32 = 20;
/// The graphics driver gave no answer at the start: the request of the device was not done
/// after [`REQUEST_SECONDS`]. The watchdog thread of the helper refuses with its own box.
pub const EXIT_GPU_HANG: u32 = 21;
/// The seconds the request of the device may take before the helper refuses with
/// [`EXIT_GPU_HANG`]: the limit of a long step, under the plugin's own limit.
pub const REQUEST_SECONDS: u64 = LOADING_SECONDS;

/// The watchdog of the helper found its frame thread stalled and ended the program. With a
/// write to the disk that waited, the code is [`EXIT_STALLED_DISK`].
pub const EXIT_STALLED: u32 = 30;
/// A panic of the helper: the fast fail of the abort after the panic hook (`int 29h`, the
/// status STATUS_STACK_BUFFER_OVERRUN). The hook announces it before its dump.
pub const EXIT_PANIC: u32 = 0xC000_0409;
/// The plugin ended the helper, which read no record for the limit of [`limit`].
pub const EXIT_NOT_ANSWERING: u32 = 31;
/// The plugin ended the helper, which is older than the words of the ring head
/// ([`helper_too_old`]).
pub const EXIT_HELPER_TOO_OLD: u32 = 32;
/// The watchdog of the helper found its frame thread stalled, as for [`EXIT_STALLED`], while a
/// write to the disk of its log writer or its picture writer had waited for at least
/// [`DISK_HELD_SECONDS`]: a disk that holds the writes, the cause of the stall in all
/// likelihood. The helper's log can lack its last lines then, and its minidump can be empty:
/// the same disk holds their writes. The plugin's box and log name the disk with this code
/// (`failure::Cause::StalledOnDisk`); a runner reads it in the plugin's line "own device: the
/// host program ended with the exit code 0x21".
pub const EXIT_STALLED_DISK: u32 = 33;
/// The helper lost its graphics device (W849): the device-lost callback of wgpu, or a panic after
/// the loss (wgpu 31 panics at a poll that is the first call to meet the loss). The frame loop and
/// the panic hook end the helper with this code after their lines, with no minidump: the cause is
/// the driver. The plugin's box names the loss (`failure::Cause::LostDevice`).
pub const EXIT_DEVICE_LOST: u32 = 34;
/// The seconds that a write to the disk has waited at a stall when the watchdog ends the
/// helper with [`EXIT_STALLED_DISK`] in place of [`EXIT_STALLED`].
pub const DISK_HELD_SECONDS: u64 = 2;
/// A replay drew with the uber-shader where a stage shader was due, or passed the cap of the
/// stage keys (the helper's `stage shaders: a fault of the replay` line names each key and each
/// count). The pictures are right; the speed that the stage shaders give is lost, which no
/// picture shows. Only a replay ends with it, after its pictures and its report. A live session
/// never ends for this: there the uber-shader draws and the log has the line.
pub const EXIT_REPLAY_STAGE_SHADERS: u32 = 40;
/// A replay found a fault of a check that can change a picture: draws of a world before the
/// extension's parts, a place of a view of its own with no view, a read past the end of a record,
/// a record of an unknown tag, an error of the GPU's device (the helper's `checks: a fault of
/// the replay` line names each check with its counts; the `check <name>: N judged, M faults`
/// lines of the report have every check). Only a replay ends with it, after its pictures and
/// its report, and also when the stage shaders have a fault too. A live session never ends for
/// a check.
pub const EXIT_REPLAY_CHECKS: u32 = 41;
/// The seconds without a step of the frame thread after which the watchdog ends the helper.
pub const STALL_SECONDS: u64 = 5;
/// The seconds a step may take while the extension of the helper loads (the distant land
/// after a game load): the watchdog's limit then, and the allowance it writes.
pub const LOADING_SECONDS: u64 = 30;

/// The word of the ring head where the helper writes the seconds that a step of its frame
/// thread may take: [`STALL_SECONDS`] when its frames start, [`LOADING_SECONDS`] while its
/// extension loads. 0 before the frames start (and from a helper older than the word).
pub const RING_ALLOWANCE: usize = 76;
/// The seconds the plugin gives the helper over its allowance before it ends it: the
/// plugin's limit is the later of the two, as the last resort is.
pub const ALLOWANCE_MARGIN_SECONDS: u64 = 5;
/// The seconds the plugin gives the helper while the allowance word is 0: the helper's own
/// limit for its first record (`live.rs`).
pub const FIRST_RECORD_SECONDS: u64 = 60;

/// The word of the ring head where the helper announces its exit before it ends on purpose:
/// the code it will exit with, 0 while it announced none (and from a helper older than the
/// word). A refusal writes its code (10 to 29) before its box (`gpu::refuse` of the host
/// crate), so that no limit ends the helper while the player reads the box. The watchdog
/// (30), the panic hook ([`EXIT_PANIC`]) and the exception filter (the exception code) write
/// theirs before the dump (`crash.rs`): a dump that hangs is ended by the plugin after
/// [`ENDING_SECONDS`] with that code, so that the box names the crash or the stall.
pub const RING_ENDING: usize = 80;
/// The seconds the plugin gives a helper that announced an exit outside 10 to 29 (a crash or a
/// stall that writes its dump), from the first look that sees the announcement; then the
/// plugin ends the helper with the announced code.
pub const ENDING_SECONDS: u64 = 10;

/// The one limit of the plugin on a helper that reads no record while records wait, at the
/// end of a frame and in the wait for room in a full ring alike, from the two words that the
/// helper writes ([`RING_ENDING`], [`RING_ALLOWANCE`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// No exit announced: the read counter unchanged for this many seconds is a stall, and
    /// the plugin ends the helper with [`EXIT_NOT_ANSWERING`].
    Silence(u64),
    /// A refusal is announced: its box is up, and the helper ends when the player closes it.
    None,
    /// Another exit is announced: this many seconds after the plugin saw it, the plugin ends
    /// the helper with the announced code.
    Ending(u64),
}

/// The limit for the announced exit `ending` and the allowance word `allowance`.
pub fn limit(ending: u32, allowance: u32) -> Limit {
    if ending == 0 {
        Limit::Silence(not_answering_limit(allowance))
    } else if helper_said_why(ending) {
        Limit::None
    } else {
        Limit::Ending(ENDING_SECONDS)
    }
}

/// True when the announced exit `ending` ends the game's wait for room in a full ring at once,
/// and holds the end of the stream until the helper's process has ended: a refusal (10 to 29).
/// That helper reads no more records, and it ends only when its box closes. A game thread that
/// waits for the helper keeps the box up (W412, the runs hob-w412-a2 to a5); the box's owner is
/// the game's window \[I\]. The game goes on with no picture: its writes go nowhere (the ring
/// has failed), and its own loop takes the box's WM_CLOSE.
pub fn refusal_frees_the_game(ending: u32) -> bool {
    helper_said_why(ending)
}

/// The seconds without a read, while records wait, after which the plugin ends the helper
/// with [`EXIT_NOT_ANSWERING`], for the allowance word of the ring head.
pub fn not_answering_limit(allowance: u32) -> u64 {
    if allowance == 0 {
        FIRST_RECORD_SECONDS
    } else {
        u64::from(allowance) + ALLOWANCE_MARGIN_SECONDS
    }
}

/// True when the helper ended with one of its refusals (10 to 29): it named the reason in a
/// message box and in its log, and the plugin adds no second box.
pub fn helper_said_why(exit_code: u32) -> bool {
    (10..=29).contains(&exit_code)
}

/// True for a helper older than the allowance word, which is too old to refuse a stream of
/// another format: it read a whole frame (`read` is past `frame_end`, the end of a frame in the
/// ring, 0 before the first), and the word is still 0. Every newer helper writes the word
/// before it reads a frame. `ending`: an announced exit has a rule of its own ([`limit`]).
pub fn helper_too_old(ending: u32, allowance: u32, read: u64, frame_end: u64) -> bool {
    ending == 0 && allowance == 0 && frame_end != 0 && read >= frame_end
}

/// The format number of a HEADER record: 0 for a record from before the handshake.
pub fn header_format(header: &[u8]) -> u32 {
    match header.get(HEADER_FORMAT_AT..HEADER_FORMAT_AT + 4) {
        Some(bytes) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        None => 0,
    }
}

/// The build id of the plugin that wrote a HEADER record, or a text for a plugin before the
/// handshake.
pub fn header_build_id(header: &[u8]) -> String {
    let Some(bytes) = header.get(HEADER_BUILD_ID_AT..HEADER_BUILD_ID_AT + HEADER_BUILD_ID_BYTES) else {
        return "a build from before the handshake".to_string();
    };
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// The build id as the HEADER record carries it: ASCII, cut to the field, zero-padded.
pub fn build_id_bytes(build_id: &str) -> [u8; HEADER_BUILD_ID_BYTES] {
    let mut bytes = [0u8; HEADER_BUILD_ID_BYTES];
    for (slot, byte) in bytes.iter_mut().zip(build_id.bytes().filter(u8::is_ascii)) {
        *slot = byte;
    }
    bytes
}

/// What a HEADER record says about its writer, when the reader takes it.
#[derive(Debug, PartialEq, Eq)]
pub struct Writer {
    pub format: u32,
    pub build_id: String,
}

/// Compares the format of a HEADER record with this build's. `reader` names the reader
/// (its program and its build id) for the message of a refusal, which names both builds.
pub fn accept_header(header: &[u8], reader: &str) -> Result<Writer, String> {
    let writer = Writer {
        format: header_format(header),
        build_id: header_build_id(header),
    };
    if writer.format == STREAM_FORMAT {
        return Ok(writer);
    }
    let writes = if writer.format == 0 {
        "writes a stream with no format number".to_string()
    } else {
        format!("writes the stream format {}", writer.format)
    };
    Err(format!(
        "The parts of Numidium, the renderer of MGE XE, do not match.\n\
         akulakhan.dll ({}) {writes}.\n\
         {reader} reads the stream format {STREAM_FORMAT}.\n\
         Install akulakhan.dll, numidium.exe and d3d8.dll from one archive.",
        writer.build_id
    ))
}

/// The values of the switch `NIRENDER_WAKE_BATCH` (W415), the bytes of a batch for the wake for
/// a batch. The wake for a batch is on by default (W467, the owner's D430): the game wakes the
/// helper when a batch is full, after the records of a frame's end, at a full ring and at a
/// record for which it then waits; the helper sleeps as soon as it has no record. With
/// [`WAKE_BATCH_OFF`], the game wakes a sleeping helper after every record ([`RING_WAITING`]),
/// and the helper stays awake while the game writes its frame. The plugin and the helper read
/// the switch, each where it reads its other switches, and take its values here.
pub const WAKE_BATCH_BYTES: core::ops::RangeInclusive<u64> = 4096..=1 << 30;
/// The bytes of a batch when the switch is not set, or has a value that is not one of its
/// values: the batch of the A/B of W415 (the Narsis market, build f298).
pub const WAKE_BATCH_DEFAULT: u64 = 65536;
/// The value of the switch that turns the wake for a batch off.
pub const WAKE_BATCH_OFF: u64 = 0;
/// A record counts in a batch with its bytes up to this, so that a few large records do not
/// set every wake.
pub const WAKE_RECORD_CAP: u64 = 16 * 1024;

/// The values of the switch in words, for the log line of a bad value.
pub fn wake_batch_expected() -> String {
    format!(
        "a number of bytes from {} to {}, or {} for off",
        WAKE_BATCH_BYTES.start(),
        WAKE_BATCH_BYTES.end(),
        WAKE_BATCH_OFF
    )
}

/// What a bad value of the switch gives, for its log line.
pub fn wake_batch_taken() -> String {
    format!("the default, a batch of {WAKE_BATCH_DEFAULT} bytes")
}

/// The text of the switch: `Some(Some(bytes))` for a batch of [`WAKE_BATCH_BYTES`],
/// `Some(None)` for [`WAKE_BATCH_OFF`], or [`None`] for a text that is neither.
pub fn wake_batch(text: &str) -> Option<Option<u64>> {
    match text.trim().parse::<u64>().ok()? {
        WAKE_BATCH_OFF => Some(None),
        bytes => WAKE_BATCH_BYTES.contains(&bytes).then_some(Some(bytes)),
    }
}

/// The bytes of a batch, or [`None`] for the wake after every record, from the switch as
/// [`wake_batch`] read it: [`WAKE_BATCH_DEFAULT`] when the switch is not set or has a bad value.
pub fn wake_batch_of(switch: Option<Option<u64>>) -> Option<u64> {
    switch.unwrap_or(Some(WAKE_BATCH_DEFAULT))
}

/// The state of the wake for a batch in words, for the log of the start.
pub fn wake_batch_state(batch: Option<u64>) -> String {
    match batch {
        Some(bytes) => format!("on, a batch of {bytes} bytes"),
        None => "off: a wake after every record".to_string(),
    }
}

/// The count of a batch after a record of `bytes` (with its head), from `unwoken` since the
/// last wake: the new count, and whether the batch of `batch` bytes is full (the count is then
/// 0 again).
pub fn batch_step(unwoken: u64, bytes: u64, batch: u64) -> (u64, bool) {
    let unwoken = unwoken + bytes.min(WAKE_RECORD_CAP);
    if unwoken >= batch {
        (0, true)
    } else {
        (unwoken, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(format: u32, build_id: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in [1920u32, 1080, 0x1234, 7, format] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&build_id_bytes(build_id));
        bytes
    }

    #[test]
    fn a_header_of_this_format_passes_with_its_build_id() {
        let accepted = accept_header(&header(STREAM_FORMAT, "nirender v0.3.2 81ab9a6"), "numidium.exe (x)").unwrap();
        assert_eq!(
            accepted,
            Writer {
                format: STREAM_FORMAT,
                build_id: "nirender v0.3.2 81ab9a6".into()
            }
        );
    }

    #[test]
    fn a_header_of_another_format_is_refused_with_both_builds_named() {
        let message = accept_header(
            &header(STREAM_FORMAT + 1, "nirender v9.9.9 abcdef0"),
            "numidium.exe (numidium v0.21.0 846ed77)",
        )
        .unwrap_err();
        assert!(
            message.contains(&format!(
                "akulakhan.dll (nirender v9.9.9 abcdef0) writes the stream format {}",
                STREAM_FORMAT + 1
            )),
            "{message}"
        );
        assert!(
            message.contains(&format!(
                "numidium.exe (numidium v0.21.0 846ed77) reads the stream format {STREAM_FORMAT}"
            )),
            "{message}"
        );
        assert!(message.contains("one archive"), "{message}");
    }

    #[test]
    fn a_header_from_before_the_handshake_has_the_format_0_and_is_refused() {
        let old = header(0, "")[..16].to_vec();
        assert_eq!(header_format(&old), 0);
        assert_eq!(header_build_id(&old), "a build from before the handshake");
        let message = accept_header(&old, "numidium.exe (x)").unwrap_err();
        assert!(
            message.contains("akulakhan.dll (a build from before the handshake) writes a stream with no format number"),
            "{message}"
        );
    }

    #[test]
    fn the_refusals_of_the_helper_are_the_codes_10_to_29() {
        assert!(helper_said_why(EXIT_STREAM_FORMAT) && helper_said_why(EXIT_EXTENSION_FORMAT) && helper_said_why(20));
        // The IPC host mode's codes, a stall and the codes of Windows for a crash are not.
        assert!(!helper_said_why(0) && !helper_said_why(3) && !helper_said_why(30) && !helper_said_why(EXIT_PANIC));
        assert!(!helper_said_why(EXIT_STALLED) && !helper_said_why(EXIT_NOT_ANSWERING));
        assert!(!helper_said_why(EXIT_STALLED_DISK));
        // The plugin shows the box of a lost device.
        assert!(!helper_said_why(EXIT_DEVICE_LOST));
        // The plugin shows the box of a helper too old to refuse.
        assert!(!helper_said_why(EXIT_HELPER_TOO_OLD));
    }

    #[test]
    fn a_helper_that_read_a_frame_without_the_allowance_word_is_too_old() {
        assert!(helper_too_old(0, 0, 5000, 5000));
        assert!(helper_too_old(0, 0, 6000, 5000));
        // A helper with the word, of any value.
        assert!(!helper_too_old(0, STALL_SECONDS as u32, 6000, 5000));
        assert!(!helper_too_old(0, LOADING_SECONDS as u32, 6000, 5000));
        // Before the first frame's end, and while the frame is not read yet: it can still
        // be making its device, with the word at 0.
        assert!(!helper_too_old(0, 0, 6000, 0));
        assert!(!helper_too_old(0, 0, 4999, 5000));
        // A refusal that announced its exit: its box is up.
        assert!(!helper_too_old(EXIT_STREAM_FORMAT, 0, 6000, 5000));
    }

    /// The words of one head, as (offset, bytes): each is aligned to its size, none overlaps
    /// another, and all end before `head`. Gives the end of the last word.
    fn words_fit(words: &[(usize, usize)], head: usize) -> usize {
        let mut sorted = words.to_vec();
        sorted.sort();
        let mut end = 0;
        for &(offset, bytes) in &sorted {
            assert_eq!(offset % bytes, 0, "the word at {offset} is not aligned to its {bytes} bytes");
            assert!(offset >= end, "the word at {offset} overlaps the word before it");
            end = offset + bytes;
        }
        assert!(end <= head, "the words end at {end}, after the head of {head} bytes");
        end
    }

    #[test]
    fn the_words_of_each_shared_memory_fit_its_head() {
        let magic = (0, 4);
        let ring = [
            magic,
            (RING_CAPACITY, 4),
            (RING_WRITTEN, 8),
            (RING_READ, 8),
            (RING_CLOSED, 4),
            (RING_TAKES, 4),
            (RING_WAITING, 4),
            (RING_SHADOW_REACH, 4),
            (RING_BUSY, 4),
            (RING_DONE_AT, 8),
            (RING_DONE_TIME, 8),
            (RING_NEXT_START, 8),
            (RING_GAME_WAITING, 4),
            (RING_ALLOWANCE, 4),
            (RING_ENDING, 4),
            (RING_SHADOW_SWEEP, 4),
            (RING_SHADOW_SWEEP + 4, 4),
            (RING_SHADOW_SWEEP + 8, 4),
            (RING_ACTOR_SHADOWS, 4),
        ];
        // The free area of the head (the doc of this file) starts after the last word.
        assert_eq!(words_fit(&ring, RING_HEAD), 100);
        words_fit(
            &[(REPLY_REQUEST, 4), (REPLY_WIDTH, 4), (REPLY_HEIGHT, 4), (REPLY_CAPACITY, 4)],
            REPLY_HEAD,
        );
        words_fit(&[(TILE_TICKET, 4), (TILE_WIDTH, 4), (TILE_HEIGHT, 4)], TILE_HEAD);
        words_fit(
            &[magic, (MESSAGES_CAPACITY, 4), (MESSAGES_WRITTEN, 8), (MESSAGES_READ, 8)],
            MESSAGES_HEAD,
        );
        // The HEADER record: its words one after the other, then the build id.
        let header = [
            (HEADER_WIDTH_AT, 4),
            (HEADER_HEIGHT_AT, 4),
            (HEADER_WINDOW_AT, 4),
            (HEADER_ABILITIES_AT, 4),
            (HEADER_FORMAT_AT, 4),
        ];
        assert_eq!(words_fit(&header, HEADER_BYTES), HEADER_BUILD_ID_AT);
    }

    #[test]
    fn the_reply_memory_has_its_generation_after_its_suffix() {
        assert_eq!(reply_memory_name("nirender-1", 0), "nirender-1.reply");
        assert_eq!(reply_memory_name("nirender-1", 3), "nirender-1.reply3");
    }

    #[test]
    fn an_announced_refusal_has_no_limit_and_another_exit_10_s() {
        assert_eq!(limit(0, STALL_SECONDS as u32), Limit::Silence(10));
        assert_eq!(limit(0, 0), Limit::Silence(60));
        assert_eq!(limit(EXIT_STREAM_FORMAT, 5), Limit::None);
        assert_eq!(limit(EXIT_EXTENSION_FORMAT, 30), Limit::None);
        assert_eq!(limit(EXIT_GPU, 0), Limit::None);
        assert_eq!(limit(EXIT_STALLED, 30), Limit::Ending(10));
        assert_eq!(limit(EXIT_STALLED_DISK, 5), Limit::Ending(10));
        assert_eq!(limit(EXIT_PANIC, 5), Limit::Ending(10));
        assert_eq!(limit(EXIT_DEVICE_LOST, 5), Limit::Ending(10));
        assert_eq!(limit(0xC000_0005, 30), Limit::Ending(10));
    }

    #[test]
    fn only_an_announced_refusal_frees_the_game_from_the_wait_for_room() {
        for ending in [10, EXIT_STREAM_FORMAT, EXIT_EXTENSION_FORMAT, EXIT_GPU, 29] {
            assert!(refusal_frees_the_game(ending), "{ending}");
        }
        for ending in [
            0,
            9,
            30,
            EXIT_STALLED,
            EXIT_PANIC,
            EXIT_NOT_ANSWERING,
            EXIT_HELPER_TOO_OLD,
            EXIT_STALLED_DISK,
            EXIT_DEVICE_LOST,
            0xC000_0005,
        ] {
            assert!(!refusal_frees_the_game(ending), "{ending}");
        }
    }

    #[test]
    fn the_plugin_gives_the_helper_its_allowance_and_5_s() {
        assert_eq!(not_answering_limit(0), 60);
        assert_eq!(not_answering_limit(STALL_SECONDS as u32), 10);
        assert_eq!(not_answering_limit(LOADING_SECONDS as u32), 35);
    }

    #[test]
    fn the_build_id_is_cut_to_its_field_and_zero_padded() {
        let long = "x".repeat(HEADER_BUILD_ID_BYTES + 8);
        let bytes = build_id_bytes(&long);
        assert!(bytes.iter().all(|&byte| byte == b'x'));
        let short = build_id_bytes("v1 abc");
        assert_eq!(&short[..6], b"v1 abc");
        assert!(short[6..].iter().all(|&byte| byte == 0));
        assert_eq!(header_build_id(&header(STREAM_FORMAT, "v1 abc")), "v1 abc");
        assert_eq!(header(STREAM_FORMAT, "v1 abc").len(), HEADER_BYTES);
    }

    #[test]
    fn the_wake_batch_switch_takes_bytes_in_its_range_or_off() {
        assert_eq!(wake_batch("65536"), Some(Some(65536)));
        assert_eq!(wake_batch(" 4096 "), Some(Some(4096)));
        assert_eq!(wake_batch("0"), Some(None));
        assert_eq!(wake_batch(" 0 "), Some(None));
        assert_eq!(wake_batch("4095"), None);
        assert_eq!(wake_batch("1073741825"), None);
        assert_eq!(wake_batch("64k"), None);
        assert_eq!(wake_batch(""), None);
        assert_eq!(
            wake_batch_expected(),
            "a number of bytes from 4096 to 1073741824, or 0 for off"
        );
    }

    #[test]
    fn the_wake_batch_is_on_by_default_and_off_only_by_its_off_value() {
        // Not set, or a bad value: the default batch.
        assert_eq!(wake_batch_of(None), Some(WAKE_BATCH_DEFAULT));
        assert_eq!(wake_batch_of(wake_batch("64k")), Some(65536));
        assert_eq!(wake_batch_of(wake_batch("16384")), Some(16384));
        assert_eq!(wake_batch_of(wake_batch(&WAKE_BATCH_OFF.to_string())), None);
        assert_eq!(wake_batch_of(wake_batch("00")), None);
        assert!(WAKE_BATCH_BYTES.contains(&WAKE_BATCH_DEFAULT));
        assert_eq!(wake_batch_state(Some(65536)), "on, a batch of 65536 bytes");
        assert_eq!(wake_batch_state(None), "off: a wake after every record");
        assert_eq!(wake_batch_taken(), "the default, a batch of 65536 bytes");
    }

    #[test]
    fn a_batch_counts_each_record_up_to_the_cap() {
        // Small records add up; the record that fills the batch wakes, and the count starts again.
        let (count, full) = batch_step(0, 1000, 4096);
        assert_eq!((count, full), (1000, false));
        let (count, full) = batch_step(count, 3096, 4096);
        assert_eq!((count, full), (0, true));
        // A record of 126 KB counts as 16 KiB: four of them fill a batch of 64 KiB.
        let mut count = 0;
        let mut wakes = 0;
        for _ in 0..8 {
            let (next, full) = batch_step(count, 126_000, 64 * 1024);
            count = next;
            wakes += u32::from(full);
        }
        assert_eq!((wakes, count), (2, 0));
    }
}
