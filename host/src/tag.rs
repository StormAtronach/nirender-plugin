//! The tags of the records of the stream (`stream_records::tag`, shared with the plugin, whose
//! `src/capture.rs` writes them), and the length that a record of each tag needs before the
//! player reads it ([`needed`]).

use crate::retained::BONE_BYTES;
use crate::stream_records::shape::{EFFECTS, FOG};
use crate::{
    word, CALL_CLEAR, CALL_COPY_PIXELS, CALL_CREATE_TEXTURE, CALL_RENDER_TARGET, CALL_TEXTURE_LEVEL, CALL_VIEWPORT,
    COMMAND_TRANSFORM, EFFECT_STAGE_WORDS,
};

// The tags and the words of their heads: their one home is `stream_records::tag`, which the
// plugin's `capture::tag` is too.
pub use crate::stream_records::tag::*;

/// The tags of the records that can need new GPU objects (a texture, morph targets, a new
/// size, a new gamma ramp, a texture or a material that went from the arrays that groups
/// bind): a frame with one of them is not steady for the count of the GPU objects
/// ([`crate::objects`]). A `MATERIAL`, a `GEOMETRY`, an `INSTANCE` and an `EFFECT_CHAIN`
/// record count only with a handle, an id or a size that is new (`Player::feed`): the plugin
/// sends the known ones again, and a known effect chain each frame with its new values. A
/// geometry, an instance or an effect chain that goes frees its place and needs no object.
pub const CONTENT: [u32; 7] = [HEADER, SIZE, TEXTURE, TEXTURE_GONE, MATERIAL_GONE, MORPH_TARGETS, GAMMA_RAMP];

/// Every tag of this build. A new tag goes here with its constant, read by the player or not:
/// a test asks that each constant is here.
pub const KNOWN: [u32; 51] = [
    TEXTURE,
    SCENE_BEGIN,
    SCENE_END,
    FRAME_EVENT,
    OBJECT,
    COMMAND,
    CALL,
    FRAME_END,
    HEADER,
    TEXTURE_UPDATE,
    READ_PIXELS,
    SHOT,
    DRAW_UP,
    EXTENSION,
    MARK,
    GEOMETRY,
    MATERIAL,
    SHAPE,
    LIGHT,
    OVERLAY,
    INSTANCE,
    INSTANCE_DRAW,
    INSTANCE_DELETE,
    INSTANCE_LIGHTS,
    RETAINED_SCENE,
    INSTANCE_BONES,
    COPY_TILE,
    INSTANCE_QUEUED,
    INSTANCE_WALK,
    LIGHT_GONE,
    WORLD_LIGHTS,
    INSTANCE_PARTICLES,
    GAMMA_RAMP,
    TEXTURE_GONE,
    GEOMETRY_GONE,
    MATERIAL_GONE,
    INSTANCE_MOVE,
    GEOMETRY_UV,
    MORPH_TARGETS,
    MORPH_WEIGHTS,
    SIZE,
    INSTANCE_CENSUS,
    EFFECT_CHAIN,
    EFFECT_TURN_CHECK,
    EFFECT_CHAIN_GONE,
    INSTANCE_SHOWN,
    TEXTURE_COMPANIONS,
    LAND_GRID,
    MAP_MARKS,
    INSTANCE_CAST,
    INSTANCE_OWNER,
];

/// A tag that this build knows ([`KNOWN`]). A record of another tag comes from a plugin of
/// another build: the player counts it (`Counts::unknown_records`).
pub fn is_known(tag: u32) -> bool {
    KNOWN.contains(&tag)
}

/// The least length of a record of the tag: its fixed part, which holds the counts of the
/// variable parts ([`needed`] takes it from there). The lengths are those of the fixed parts
/// the plugin writes (`src/capture.rs` of the plugin); `tools/check_stream_tags.py` compares
/// them in the commit hook. 0 for a tag the player does not read, or reads with a check of its
/// own on the whole record.
pub fn least_length(tag: u32) -> usize {
    match tag {
        // The width, the height, the window and the abilities of the stream.
        HEADER => 16,
        // The handle, the unique id, the width, the height, the levels, the format, then
        // the table of the offsets of the levels (levels + 1 words), the widths and the
        // heights (a word each for each level).
        TEXTURE => 36,
        // The handle, the level, the width, the height, the format, the size.
        TEXTURE_UPDATE => 24,
        // `SceneV2` of the link: 88 bytes, with the origin at 24, the view at 48, the word of
        // the repeat and the walk at 52, the frustum at 56, and MGE XE's fog colour and flags at
        // 80 and 84.
        SCENE_BEGIN => 88,
        // The flags (`SCENE_END_*` of the plugin's `link.rs`).
        SCENE_END => 4,
        FRAME_EVENT => 8,
        // The request, the texture, the generation of the reply memory.
        READ_PIXELS => 12,
        // The head of a call: kind, result, handle, the index of the data.
        CALL => 16,
        COMMAND => 16,
        OBJECT => 12,
        EXTENSION => 4,
        DRAW_UP => 20,
        GEOMETRY => GEOMETRY_HEAD_WORDS * 4,
        MATERIAL => 4,
        SHAPE => SHAPE_HEAD_WORDS * 4,
        // The key, the device values (104 bytes), the radius.
        LIGHT => 112,
        INSTANCE => INSTANCE_HEAD_WORDS * 4,
        INSTANCE_DRAW => 12,
        INSTANCE_DELETE => 4,
        // The id, the count, then the keys and the ambient.
        INSTANCE_LIGHTS => 12,
        RETAINED_SCENE => 8,
        INSTANCE_BONES => 24,
        COPY_TILE => 12,
        INSTANCE_QUEUED => 4,
        INSTANCE_WALK => 4,
        LIGHT_GONE => 4,
        WORLD_LIGHTS => 4,
        // The key, the count, the radius, the camera's right and up.
        INSTANCE_PARTICLES => 36,
        GAMMA_RAMP => 1536,
        TEXTURE_GONE => 4,
        GEOMETRY_GONE => 8,
        MATERIAL_GONE => 4,
        INSTANCE_MOVE => INSTANCE_MOVE_WORDS * 4,
        GEOMETRY_UV => GEOMETRY_UV_WORDS * 4,
        MORPH_TARGETS => MORPH_TARGETS_HEAD_WORDS * 4,
        MORPH_WEIGHTS => MORPH_WEIGHTS_HEAD_WORDS * 4,
        SIZE => 12,
        INSTANCE_CENSUS => 4,
        // A chain with no links: the head and the model projection.
        EFFECT_CHAIN => (crate::effect_turn::HEAD_WORDS + crate::effect_turn::MODEL_WORDS) * 4,
        EFFECT_TURN_CHECK => EFFECT_TURN_CHECK_WORDS * 4,
        EFFECT_CHAIN_GONE => 4,
        // The count of the ids.
        INSTANCE_SHOWN => 4,
        // The texture, its normal map, its spec map and the flags.
        TEXTURE_COMPANIONS => TEXTURE_COMPANIONS_WORDS * 4,
        // The first word: 1 for a grid, 0 for none.
        LAND_GRID => 4,
        // The origin and the mask.
        // The id and the state.
        INSTANCE_CAST => 8,
        // The id and the object.
        INSTANCE_OWNER => 8,
        _ => 0,
    }
}

/// The length that a record of the tag needs before the player reads it: its fixed part
/// ([`least_length`]), and the variable parts that the counts and the indexes of the fixed
/// part name, as the reader of the tag takes them (`player/feed.rs`, `renderer.rs`). A record
/// shorter than this is refused by `Player::feed` with one line, never read past its end.
/// While the record is shorter than its fixed part, the fixed part is the answer (the counts
/// cannot be read yet). The parts whose end a reader takes from the record's own length are
/// not in it, and those reads stop at the end: the pixels of a texture (each level is cut to
/// what the record has, and the rest of the level is zero), the particles of a particle
/// instance (the count is cut to the whole particles that the record has).
pub fn needed(tag: u32, data: &[u8]) -> usize {
    let head = least_length(tag);
    if data.len() < head {
        return head;
    }
    let count = |at: usize| word(data, at) as usize;
    let sum = |parts: &[usize]| parts.iter().fold(0usize, |total, part| total.saturating_add(*part));
    match tag {
        // The offsets (levels + 1), the widths and the heights of the levels.
        TEXTURE => sum(&[36, count(16).saturating_add(1).saturating_mul(4), count(16).saturating_mul(8)]),
        // The strip lengths (u16 each, rounded to words), the vertices, the index entries.
        GEOMETRY => {
            let lengths = (count(28).saturating_mul(2).saturating_add(3)) & !3;
            let head = sum(&[
                head,
                lengths,
                count(20).saturating_mul(count(16)),
                count(24).saturating_mul(2),
            ]);
            // A shape that the game skins in software: the bone influences after the indexes.
            if word(data, 12) & crate::influences::FVF_INFLUENCES == 0 {
                return head;
            }
            if data.len() < head.saturating_add(4) {
                return head.saturating_add(4);
            }
            sum(&[head, 4, count(head).saturating_mul(crate::influences::ENTRY_BYTES as usize)])
        }
        MORPH_TARGETS => sum(&[head, count(8).saturating_mul(count(12)).saturating_mul(12)]),
        MORPH_WEIGHTS => sum(&[head, count(8).saturating_mul(4)]),
        INSTANCE_LIGHTS => sum(&[12, count(4).saturating_mul(4)]),
        INSTANCE_BONES => sum(&[24, count(4).saturating_mul(BONE_BYTES)]),
        EFFECT_CHAIN => sum(&[head, count(8).saturating_mul(crate::effect_turn::LINK_WORDS * 4)]),
        INSTANCE_SHOWN => sum(&[4, count(0).saturating_mul(4)]),
        // A grid: the origin and the handles after the first word.
        LAND_GRID if word(data, 0) == 1 => sum(&[4, 8, LAND_GRID_SQUARES * 4]),
        // The keys of the lights, the texture effects, the fog, the bones.
        SHAPE => {
            let flags = word(data, 8);
            let effects = if flags & EFFECTS != 0 { 2 * EFFECT_STAGE_WORDS * 4 } else { 0 };
            let fog = if flags & FOG != 0 { 16 } else { 0 };
            sum(&[head, count(12).saturating_mul(4), effects, fog, count(140).saturating_mul(64)])
        }
        // The texture effects, the fog, then the count of the lights and the keys; the bones
        // of a skinned draw after them are checked by the reader.
        INSTANCE_DRAW => {
            let flags = word(data, 8);
            let effects = if flags & EFFECTS != 0 { 2 * EFFECT_STAGE_WORDS * 4 } else { 0 };
            let fog = if flags & FOG != 0 { 16 } else { 0 };
            let count_at = sum(&[12, effects, fog]);
            if data.len() < count_at.saturating_add(4) {
                return count_at.saturating_add(4);
            }
            sum(&[count_at, 4, count(count_at).saturating_mul(4)])
        }
        // The arguments after the head, by the kind of the call: the words that the reader
        // takes, and for the viewport the index of its data.
        CALL => match word(data, 0) {
            CALL_VIEWPORT => sum(&[16, count(12).saturating_mul(4)]),
            CALL_CREATE_TEXTURE => 16 + 20,
            CALL_TEXTURE_LEVEL => 16 + 8,
            CALL_RENDER_TARGET => 16 + 4,
            CALL_COPY_PIXELS => 16 + 16,
            CALL_CLEAR => 16 + 24,
            _ => 16,
        },
        // A transform: the 16 floats of the matrix after the head. A transform with a null
        // matrix is the head alone (the plugin's `bytes_at` of a null address is empty): it
        // is valid, and the reader takes no matrix from it.
        COMMAND => {
            if word(data, 0) == COMMAND_TRANSFORM && data.len() != 16 {
                16 + 64
            } else {
                16
            }
        }
        _ => head,
    }
}

/// The name of a tag, for the line of a refused record.
pub fn name(tag: u32) -> &'static str {
    match tag {
        TEXTURE => "texture",
        SCENE_BEGIN => "scene begin",
        SCENE_END => "scene end",
        FRAME_EVENT => "frame event",
        OBJECT => "object",
        COMMAND => "command",
        CALL => "call",
        FRAME_END => "frame end",
        HEADER => "header",
        TEXTURE_UPDATE => "texture update",
        READ_PIXELS => "read pixels",
        SHOT => "shot",
        DRAW_UP => "draw up",
        EXTENSION => "extension",
        MARK => "mark",
        GEOMETRY => "geometry",
        MATERIAL => "material",
        SHAPE => "shape",
        LIGHT => "light",
        OVERLAY => "overlay",
        INSTANCE => "instance",
        INSTANCE_DRAW => "instance draw",
        INSTANCE_DELETE => "instance delete",
        INSTANCE_LIGHTS => "instance lights",
        RETAINED_SCENE => "retained scene",
        INSTANCE_BONES => "instance bones",
        COPY_TILE => "copy tile",
        INSTANCE_QUEUED => "instance queued",
        INSTANCE_WALK => "instance walk",
        LIGHT_GONE => "light gone",
        WORLD_LIGHTS => "world lights",
        INSTANCE_PARTICLES => "instance particles",
        GAMMA_RAMP => "gamma ramp",
        TEXTURE_GONE => "texture gone",
        GEOMETRY_GONE => "geometry gone",
        MATERIAL_GONE => "material gone",
        INSTANCE_MOVE => "instance move",
        GEOMETRY_UV => "geometry uv",
        MORPH_TARGETS => "morph targets",
        MORPH_WEIGHTS => "morph weights",
        SIZE => "size",
        INSTANCE_CENSUS => "instance census",
        EFFECT_CHAIN => "effect chain",
        EFFECT_TURN_CHECK => "effect turn check",
        EFFECT_CHAIN_GONE => "effect chain gone",
        INSTANCE_SHOWN => "instance shown",
        TEXTURE_COMPANIONS => "texture companions",
        LAND_GRID => "land grid",
        MAP_MARKS => "map marks",
        INSTANCE_CAST => "instance cast",
        INSTANCE_OWNER => "instance owner",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tag the player reads: all the known tags.
    const READ_TAGS: [u32; 51] = [
        HEADER,
        TEXTURE,
        TEXTURE_UPDATE,
        SCENE_BEGIN,
        SCENE_END,
        FRAME_EVENT,
        OBJECT,
        COMMAND,
        CALL,
        FRAME_END,
        READ_PIXELS,
        SHOT,
        DRAW_UP,
        EXTENSION,
        MARK,
        GEOMETRY,
        MATERIAL,
        SHAPE,
        LIGHT,
        OVERLAY,
        INSTANCE,
        INSTANCE_DRAW,
        INSTANCE_DELETE,
        INSTANCE_LIGHTS,
        RETAINED_SCENE,
        INSTANCE_BONES,
        COPY_TILE,
        INSTANCE_QUEUED,
        INSTANCE_WALK,
        LIGHT_GONE,
        WORLD_LIGHTS,
        INSTANCE_PARTICLES,
        GAMMA_RAMP,
        TEXTURE_GONE,
        GEOMETRY_GONE,
        MATERIAL_GONE,
        INSTANCE_MOVE,
        GEOMETRY_UV,
        MORPH_TARGETS,
        MORPH_WEIGHTS,
        SIZE,
        INSTANCE_CENSUS,
        EFFECT_CHAIN,
        EFFECT_TURN_CHECK,
        EFFECT_CHAIN_GONE,
        INSTANCE_SHOWN,
        TEXTURE_COMPANIONS,
        LAND_GRID,
        MAP_MARKS,
        INSTANCE_CAST,
        INSTANCE_OWNER,
    ];

    #[test]
    fn the_test_reads_every_known_tag() {
        let known: Vec<u32> = (1..=INSTANCE_OWNER).filter(|&tag| is_known(tag)).collect();
        let mut read = READ_TAGS.to_vec();
        read.sort();
        assert_eq!(read, known);
    }

    #[test]
    fn a_transform_with_a_null_matrix_is_valid() {
        let mut record = vec![0u8; 16];
        record[0..4].copy_from_slice(&COMMAND_TRANSFORM.to_le_bytes());
        assert_eq!(needed(COMMAND, &record), 16);
        record.resize(40, 0);
        assert_eq!(needed(COMMAND, &record), 80);
    }

    /// A record of the tag with every part the reader takes: the fixed part, and variable
    /// parts with counts of 1 or 2, so that a cut inside any part is a short record.
    fn full_record(tag: u32) -> Vec<u8> {
        let mut record = vec![0u8; least_length(tag)];
        let put = |record: &mut Vec<u8>, at: usize, value: u32| record[at..at + 4].copy_from_slice(&value.to_le_bytes());
        match tag {
            TEXTURE => {
                put(&mut record, 16, 2);
                record.resize(36 + 3 * 4 + 2 * 8, 0);
            }
            GEOMETRY => {
                put(&mut record, 16, 8);
                put(&mut record, 20, 2);
                put(&mut record, 24, 3);
                put(&mut record, 28, 1);
                record.resize(32 + 4 + 16 + 6, 0);
            }
            MORPH_TARGETS => {
                put(&mut record, 8, 1);
                put(&mut record, 12, 2);
                record.resize(16 + 24, 0);
            }
            MORPH_WEIGHTS => {
                put(&mut record, 8, 2);
                record.resize(20, 0);
            }
            INSTANCE_LIGHTS => {
                put(&mut record, 4, 2);
                record.resize(20, 0);
            }
            EFFECT_CHAIN => {
                put(&mut record, 8, 2);
                let whole = record.len() + 2 * crate::effect_turn::LINK_WORDS * 4;
                record.resize(whole, 0);
            }
            INSTANCE_BONES => {
                put(&mut record, 4, 1);
                record.resize(24 + BONE_BYTES, 0);
            }
            INSTANCE_SHOWN => {
                put(&mut record, 0, 2);
                record.resize(4 + 2 * 4, 0);
            }
            LAND_GRID => {
                put(&mut record, 0, 1);
                record.resize(4 + 8 + LAND_GRID_SQUARES * 4, 0);
            }
            SHAPE => {
                put(&mut record, 8, EFFECTS | FOG);
                put(&mut record, 12, 1);
                put(&mut record, 140, 1);
                record.resize(144 + 4 + 2 * EFFECT_STAGE_WORDS * 4 + 16 + 64, 0);
            }
            INSTANCE_DRAW => {
                put(&mut record, 8, EFFECTS | FOG);
                let count_at = 12 + 2 * EFFECT_STAGE_WORDS * 4 + 16;
                record.resize(count_at + 8, 0);
                put(&mut record, count_at, 1);
            }
            CALL => {
                put(&mut record, 0, CALL_CLEAR);
                record.resize(16 + 24, 0);
            }
            COMMAND => {
                put(&mut record, 0, COMMAND_TRANSFORM);
                record.resize(80, 0);
            }
            _ => {}
        }
        record
    }

    #[test]
    fn every_cut_of_every_record_is_refused_and_the_whole_is_taken() {
        for tag in READ_TAGS {
            let record = full_record(tag);
            for cut in 0..record.len() {
                // The head of a transform alone is a whole record: a transform with a null
                // matrix (`a_transform_with_a_null_matrix_is_valid`).
                if tag == COMMAND && cut == 16 {
                    continue;
                }
                let needed = needed(tag, &record[..cut]);
                assert!(
                    needed > cut,
                    "tag {tag} ({}): a record of {cut} bytes passes with {needed} needed",
                    name(tag)
                );
                assert!(
                    needed <= record.len(),
                    "tag {tag} ({}): {needed} needed from a cut of {cut} bytes, more than the whole record of {}",
                    name(tag),
                    record.len()
                );
            }
            assert!(
                needed(tag, &record) <= record.len(),
                "tag {tag} ({}): the whole record is refused",
                name(tag)
            );
        }
    }

    #[test]
    fn a_viewport_call_needs_its_data_at_the_index() {
        let mut record = vec![0u8; 16];
        record[0..4].copy_from_slice(&CALL_VIEWPORT.to_le_bytes());
        record[12..16].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(needed(CALL, &record), 16 + 12);
        // A count that does not fit into the memory: the record is refused, no overflow.
        record[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(needed(CALL, &record) > record.len());
    }

    #[test]
    fn a_short_read_gives_zero_and_counts() {
        let before = crate::reads_past_end();
        assert_eq!(word(&[1, 2], 0), 0);
        assert_eq!(crate::double(&[1, 2, 3, 4], 0), 0.0);
        assert_eq!(word(&[1, 0, 0, 0], usize::MAX), 0);
        assert_eq!(crate::reads_past_end(), before + 3);
    }

    #[test]
    fn every_record_with_a_fixed_head_has_a_least_length() {
        for tag in [
            HEADER,
            TEXTURE,
            TEXTURE_UPDATE,
            SCENE_BEGIN,
            SCENE_END,
            FRAME_EVENT,
            READ_PIXELS,
            CALL,
            COMMAND,
            OBJECT,
            GEOMETRY,
            MATERIAL,
            SHAPE,
            LIGHT,
            INSTANCE,
            INSTANCE_DRAW,
            INSTANCE_DELETE,
            INSTANCE_LIGHTS,
            RETAINED_SCENE,
            INSTANCE_BONES,
            COPY_TILE,
            INSTANCE_QUEUED,
            INSTANCE_WALK,
            LIGHT_GONE,
            WORLD_LIGHTS,
            INSTANCE_PARTICLES,
            GAMMA_RAMP,
            TEXTURE_GONE,
            GEOMETRY_GONE,
            MATERIAL_GONE,
            INSTANCE_MOVE,
            GEOMETRY_UV,
            MORPH_TARGETS,
            MORPH_WEIGHTS,
            SIZE,
            INSTANCE_SHOWN,
            TEXTURE_COMPANIONS,
            LAND_GRID,
            INSTANCE_CAST,
            INSTANCE_OWNER,
        ] {
            assert!(least_length(tag) > 0, "tag {tag} has no least length");
        }
    }

    #[test]
    fn instance_shown_has_a_least_length_of_4() {
        assert_eq!(least_length(INSTANCE_SHOWN), 4);
        // The count, then its ids: an empty list is the count alone.
        assert_eq!(needed(INSTANCE_SHOWN, &0u32.to_le_bytes()), 4);
        assert_eq!(needed(INSTANCE_SHOWN, &3u32.to_le_bytes()), 4 + 3 * 4);
    }

    #[test]
    fn the_records_without_a_head_have_none() {
        for tag in [FRAME_END, SHOT, MARK, OVERLAY, 0, 2, 7, 99] {
            assert_eq!(least_length(tag), 0, "tag {tag}");
        }
    }

    #[test]
    fn a_geometry_with_bone_influences_needs_its_list() {
        let mut record = vec![0u8; 32];
        record[12..16].copy_from_slice(&crate::influences::FVF_INFLUENCES.to_le_bytes());
        // No vertex and no index: the count of the list is next, then 3 entries.
        assert_eq!(needed(GEOMETRY, &record), 36);
        record.extend_from_slice(&3u32.to_le_bytes());
        assert_eq!(needed(GEOMETRY, &record), 36 + 24);
        record[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(needed(GEOMETRY, &record), 32);
    }

    /// Each tag of `stream_records::tag` is in [`KNOWN`], so that a new tag the player does not
    /// read is not counted as a record of another build.
    #[test]
    fn every_tag_constant_is_known() {
        let source = include_str!("../../src/stream_records.rs");
        let at = source.find("pub mod tag {").expect("the module tag");
        let module = &source[at..at + source[at..].find("\n}\n").expect("the end of the module tag")];
        let constants: Vec<u32> = module
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("pub const ")?.split_once(": u32 = "))
            .filter_map(|(_, value)| value.trim_end_matches(';').parse().ok())
            .collect();
        assert_eq!(constants.len(), KNOWN.len(), "the tag constants were not found");
        for tag in constants {
            assert!(is_known(tag), "tag {tag} is a constant but not in KNOWN");
        }
        assert!(!is_known(0) && !is_known(INSTANCE_OWNER + 1));
    }

    #[test]
    fn the_scene_record_is_the_packet_of_the_link() {
        // `SceneV2` of `src/link.rs` of the plugin is 88 bytes. The origin is read at 24.
        assert_eq!(least_length(SCENE_BEGIN), 88);
    }

    #[test]
    fn a_scene_record_has_its_slot() {
        use crate::engine::views::scene_view;
        let mut record = vec![0u8; 56];
        record[48..52].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(scene_view(&record), Some(2));
        // 0: a scene that is not a view; past the 32 slots: no slot.
        record[48..52].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(scene_view(&record), None);
        record[48..52].copy_from_slice(&33u32.to_le_bytes());
        assert_eq!(scene_view(&record), None);
        record[48..52].copy_from_slice(&32u32.to_le_bytes());
        assert_eq!(scene_view(&record), Some(31));
    }
}
