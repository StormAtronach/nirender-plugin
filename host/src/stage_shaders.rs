//! A fragment shader for each stage state of the draws (W293, option E2 of W279). The world
//! shader's `fs` interprets the Direct3D stages of a draw for each pixel: it loads the codes
//! of each stage from the draw's record and switches on them. A stage key holds the codes that
//! `fs` switches on (the stage count, the colour and alpha operations and their arguments, the
//! alpha test function), and the facts of the draw that choose the branches of `fs` and of the
//! extension's shade (the bits of `counts.w` in [`SHADE_BITS`], the lighting and normal flags,
//! whether the draw takes the scene's values, whether it adds to the picture, whether it is
//! flat-shaded, and whether it has a plane). The codes and the facts are the override constants of
//! one fragment module, which each key's pipeline gives ([`StageKey::constants`], W530): the
//! module is the world shader's own text with the stage facts' block as overrides
//! ([`fragment_source`]), so every stage key shares it. With the constants, `fs` takes one written
//! step for each stage of the key, and the reads of the stages past the count give white. The
//! arithmetic is the same function as the uber-shader's loop (`stage_step` of `shader.wgsl`); the
//! switches, the branches that the key's draws cannot take and the record loads go.
//!
//! The world shader stays as the uber-shader: it draws a key until that key's pipeline is made,
//! when a pipeline fails, past the cap on the keys, and with `MGE_XE_STAGE_SHADERS=0`. It is
//! also the reference of the look test (W293).
//!
//! The uber-shader draws the same picture, so a rewrite or a pipeline that fails shows in no
//! picture: only the speed goes. Three things make it loud (W523). The rewrite searches the
//! block that it needs one time in the crate's own text only, so the text of an extension or of
//! a mod's file cannot make it fail ([`fragment_source`]), and it names the part that refused
//! ([`RewriteRefusal`]). The report counts the failures and the draws on the uber-shader by
//! cause ([`StageShaders::report`]). And a replay, which makes each pipeline at its first use,
//! ends with an exit code of its own when it has one of them ([`StageShaders::replay_fault`]); a
//! live session only reports them.
//!
//! A live helper makes the pipelines on a thread of its own, so a new key costs a few frames
//! of the uber-shader and not a hitch [I: wgpu's own locks can still hold the frame]. A
//! replay makes them at once, so that its frames are the same from the first. The pipelines
//! of a live session go to a list in the user's folder (`%LOCALAPPDATA%\MGE XE`, never the
//! game folder), one file for each install and format of the list (W640 part 1). The install is the
//! helper's working folder, the Morrowind folder ([`install_text`]); an install that moves starts
//! with no list. The next start makes them in its first frames, behind the keys of first use, and
//! the list's keys take at most half of the cap. The keys are draw states, so a list of another
//! world text is read: a new `shader.wgsl`, a changed core mod, tier C and each switch of the world
//! text (W317) keep the keys of the sessions before them, and each key is made with the text of
//! this start. The world text's hash stays in the list's first line as a record only. A list key
//! that this text cannot make is counted apart in the report, and the next write drops it. A list
//! that cannot be read, of another format, or that cannot be written, leaves each key to its first
//! use, with a line in the log.
//!
//! The list keeps the uber-shader's own pipelines too (a stage part of the word 0, [`LIST_FORMAT`]):
//! the uber-shader draws each stage key until its pipeline is made, so these are the pipelines of
//! the first frames. A live start sends the list's pipelines of the uber-shader to the thread first,
//! all at once, and then the list's stage keys while the thread has few jobs. A start with no list
//! (or a list of another format, which is not read) takes a fixed seed in their place ([`UBER_SET`]:
//! the keys of the uber-shader that the frame thread made in a start with no list), so that a first
//! start is as quick as one with a list of them. The frame thread takes such a pipeline at the key's
//! first draw, and makes a key itself only when the thread has not given it back yet. The report
//! counts both.
//!
//! The list keeps what draws used, not all that the thread made: each line has its age, the sessions
//! since a draw last used the pipeline. The recent lines ([`RECENT_AGE`]) go first, in the order of
//! their first draws, and a game load waits for them ([`StageShaders::readiness`]). The others, and
//! the keys of the seed that the list does not have, go behind them, and an old line leaves the list
//! ([`KEPT_AGE`]).
//!
//! A debug view with code in the world shader ([`crate::debug_lines::world_variant`]) draws
//! with a variant of the world shader's text. A module is kept by its variant, so a draw of the
//! view never takes a module of normal play, or the reverse. The pipelines of
//! a variant do not go to the list, and a change of the variant drops them.

use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::BuildHasher;
use std::path::PathBuf;
use std::sync::mpsc;

use crate::data::{DrawData, PipelineKey, STAGES, TARGET_SCENE, TARGET_TEXTURE};
use crate::depth;

/// The most stage keys of a session; a draw of a key past them takes the uber-shader.
pub(crate) const MAX_KEYS: usize = 256;
/// The first line of the list, then [`LIST_FORMAT`] and the hash of the world shader's text.
const LIST_HEADER: &str = "numidium stage pipelines";
/// The format of the list's lines; it is in the list's file name too ([`list_name`]). 3: the
/// key's shade bits have [`crate::NO_LIGHTS_BIT`]. 4: the key has the add bit (`adds`). 5: the
/// key has the flat and the plane bits, and its shade bits have the sky bits 4 and 8 (W300). 6:
/// the key has 8 stages (W20). 7: a line keeps a pipeline of the uber-shader too: after the 21
/// words of the pipeline key comes the stage part, the word 0 alone for the uber-shader
/// ([`GENERAL_TEXT`]), or the word 1 ([`STAGE_TEXT`]) and the stage key's words. A list of format 6
/// has another file name, so it is not read: the first start with format 7 starts with no list
/// (the seed, [`UBER_SET`]). The area bit 8192 (W632, [`crate::AREA_READ_BIT`]) is in the shade
/// word; a line written before it reads as before, so the format does not change. The same holds for the PBR bit 4096 (W755, [`crate::PBR_BIT`]), the land bit 16384 (W811,
/// [`crate::LAND_BIT`]), and for the pipeline key's target
/// (W766) in word 20, where a line written before it has 0, the target of the scene. 8: each line
/// starts with its age, the number of sessions since a draw last used the pipeline.
const LIST_FORMAT: u32 = 8;
/// The bit of `PipelineKey::glows` in word 20 of a line, beside the target. A line written before it has 0.
const GLOWS_WORD: u32 = 256;
/// A pipeline of the list goes first, and a game load waits for it, when a draw used it in one of the
/// last sessions: its age is at most this. More than one session, because a session that ends in the
/// main menu draws nothing of the world.
const RECENT_AGE: u32 = 2;
/// The list drops a pipeline that no draw used for more sessions than this.
const KEPT_AGE: u32 = 20;
/// The frames between two writes of a changed list.
const SAVE_FRAMES: u32 = 600;
/// The list's pipelines go to the thread while it has fewer jobs than this, so that a key of
/// first use waits behind at most this many of them.
const LIST_BATCH: usize = 4;
/// The stage keys that the list may take; the rest of the cap is for the keys of first use.
const LIST_KEYS: usize = MAX_KEYS / 2;
/// The words of a stage key in the list: 9 facts, then 7 codes for each stage.
const KEY_FACTS: usize = 9;
const KEY_WORDS: usize = KEY_FACTS + STAGES * 7;

/// The samples of a key of [`UBER_SET`] that draws into the frame's targets. [`StageShaders::warm_uber`] puts
/// the frame's count in its place: it is the user's multisample setting.
const FRAME_SAMPLES: u32 = 0;
/// The base of a key of [`UBER_SET`] that draws into the frame's targets: a filled triangle list with the
/// stencil off, drawn by the uber-shader in normal play.
const UBER: PipelineKey = PipelineKey {
    fvf: 0,
    stride: 0,
    topology: 4,
    blend: [0; 3],
    depth: [0; 3],
    cull: 0,
    fill: 3,
    stencil: [0; 7],
    color_write: 0,
    samples: FRAME_SAMPLES,
    target: TARGET_SCENE,
    stages: 0,
    debug: 0,
    past_far: false,
    part: crate::data::DrawPart::Picture,
    glows: false,
};
/// The base of a key of [`UBER_SET`] that draws into a texture of the game: one sample.
const TEXTURE: PipelineKey = PipelineKey {
    samples: 1,
    target: TARGET_TEXTURE,
    ..UBER
};
/// The stencil states of [`UBER_SET`], in Direct3D's numbers: enable, fail, depth fail, pass, function, mask, write
/// mask. The test always passes and the pass replaces the value.
const STENCIL_WRITE: [u32; 7] = [1, 1, 1, 3, 8, u32::MAX, u32::MAX];
/// The test always passes, and a depth fail increments the value (saturated).
const STENCIL_INCREMENT: [u32; 7] = [1, 1, 4, 1, 8, u32::MAX, u32::MAX];
/// The test always passes, and a depth fail decrements the value (saturated).
const STENCIL_DECREMENT: [u32; 7] = [1, 1, 5, 1, 8, u32::MAX, u32::MAX];
/// The test passes where the value is not the reference; nothing is written.
const STENCIL_NOT_EQUAL: [u32; 7] = [1, 1, 1, 1, 6, u32::MAX, u32::MAX];

/// The first key of [`UBER_SET`] with `frame_samples`: the key whose pipeline shows that a world
/// shader's text holds on the device (W317, `Renderer::settle_world_shader`).
pub(crate) fn first_world_key(frame_samples: u32) -> PipelineKey {
    PipelineKey {
        samples: frame_samples,
        ..UBER_SET[0]
    }
}

/// The seed of the list's pipelines of the uber-shader (D306), in their order of first use: the keys that the frame
/// thread made of the uber-shader in a live start with no list (run 20261111-193018-d306-step1: the test interior,
/// Seyda Neen, the Census and Excise Office, Vivec). A start with no list warms them as the list's own
/// ([`StageShaders::warm_uber`]), so that a first start does not make them on the frame thread in play; the list
/// then keeps them with the session's other keys. A key that the frame needs before the thread gives it back is made
/// on the frame thread, as before.
#[rustfmt::skip]
const UBER_SET: [PipelineKey; 48] = [
    PipelineKey { fvf: 322, stride: 24, blend: [0, 2, 1], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 6], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 322, stride: 24, blend: [1, 5, 6], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [0, 2, 1], depth: [1, 1, 8], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 2], depth: [1, 0, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 2], depth: [1, 0, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 322, stride: 24, blend: [1, 2, 2], depth: [1, 0, 8], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 15, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 4444, stride: 52, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 15, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 15, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 8, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 15, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 8, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 4380, stride: 48, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 15, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 4380, stride: 48, blend: [1, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 8, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 6], depth: [1, 1, 4], cull: 1, color_write: 15, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 2, 1], depth: [1, 1, 4], cull: 1, color_write: 8, stencil: STENCIL_WRITE, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 2], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 2], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 9, 2], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 3, 2], depth: [1, 0, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 6], depth: [1, 0, 4], cull: 1, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 4380, stride: 48, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [0, 2, 1], depth: [1, 1, 4], cull: 1, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 0, 8], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 0, 4], cull: 3, color_write: 7, ..TEXTURE },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 4444, stride: 52, blend: [0, 2, 1], depth: [1, 1, 4], cull: 1, color_write: 7, ..UBER },
    PipelineKey { fvf: 4380, stride: 48, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 4636, stride: 56, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [0, 2, 1], depth: [1, 1, 4], cull: 3, color_write: 7, ..UBER },
    PipelineKey { fvf: 4444, stride: 52, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [0, 2, 1], depth: [1, 1, 4], cull: 3, color_write: 7, ..UBER },
    PipelineKey { fvf: 258, stride: 20, blend: [1, 5, 6], depth: [1, 0, 4], cull: 3, color_write: 7, stencil: STENCIL_INCREMENT, ..UBER },
    PipelineKey { fvf: 258, stride: 20, blend: [1, 5, 6], depth: [1, 0, 4], cull: 2, color_write: 7, stencil: STENCIL_DECREMENT, ..UBER },
    PipelineKey { fvf: 258, stride: 20, blend: [1, 1, 3], depth: [1, 0, 8], cull: 2, color_write: 7, stencil: STENCIL_NOT_EQUAL, ..UBER },
    PipelineKey { fvf: 274, stride: 32, blend: [1, 5, 2], depth: [1, 0, 8], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 786, stride: 48, blend: [1, 5, 2], depth: [1, 0, 8], cull: 2, color_write: 7, ..UBER },
    PipelineKey { fvf: 338, stride: 36, blend: [1, 5, 6], depth: [1, 0, 4], cull: 2, color_write: 15, ..TEXTURE },
    PipelineKey { fvf: 4444, stride: 52, blend: [0, 2, 1], depth: [1, 1, 4], cull: 2, color_write: 15, ..TEXTURE },
];
// The bits of `counts.w` in a stage key (`draw_bits::SHADE_BITS`, the bits of the list with
// `stage_key`): each one chooses a branch of `fs` or of the extension's shade. The sky's bits
// (`SKY_BITS`) are among them.
use crate::draw_bits::SHADE_BITS;
pub(crate) use crate::draw_bits::SKY_BITS;

/// The codes that `fs` switches on for a draw. Only the stages below `count` are kept; the
/// rest are 0, so that two draws that differ only in an unused stage share a key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) struct StageKey {
    count: u8,
    /// The colour operation and its arguments 1, 2 and 0 of each stage.
    color: [[u8; 4]; STAGES],
    /// The alpha operation and its arguments 1 and 2 of each stage.
    alpha: [[u8; 3]; STAGES],
    /// The alpha test function, 0 for none.
    alpha_test: u8,
    /// The bits of [`SHADE_BITS`] in the record's `counts.w`.
    shade: u32,
    /// `flags.x` (the lighting) and `flags.y` (the vertex has a normal) of the record.
    lit: u8,
    normal: u8,
    /// Bit 4 of `light_range.w`: the draw takes the scene's values (`from_scene`).
    scene: bool,
    /// Bit 64 of `light_range.w`: the draw adds to the picture ([`crate::adds_to_picture`]),
    /// and `fogged` makes it darker in the fog.
    adds: bool,
    /// Bit 16 of `light_range.w`: the draw is flat-shaded ([`crate::flat_shading_bit`]).
    flat: bool,
    /// The draw has a plane: the record's `clip_plane` is not 0. A draw with the scene's values
    /// takes the scene's plane, which is 0 except in the scene slots of the water-plane split
    /// (`Player::split_slots`); a table draw with such a slot takes its key with the plane
    /// ([`StageShaders::id_with_scene_plane`]). The record of a draw takes its plane after its
    /// key, so the places that give it one take the key again ([`StageShaders::id_with_plane`];
    /// the test `each_write_of_a_plane_is_known`).
    plane: bool,
}

/// The shade word of a line of the list as the key's shade bits, or None when the word has a bit
/// outside `bits` (the shade bits of the build that reads it, [`SHADE_BITS`]): such a line is not a
/// key of this build.
fn shade_of(word: u32, bits: u32) -> Option<u32> {
    (word & !bits == 0).then_some(word)
}

impl StageKey {
    /// The key of a draw's record, or None when a code does not fit (the uber-shader draws it).
    pub(crate) fn of(data: &DrawData) -> Option<StageKey> {
        let count = data.counts[1];
        if count as usize > STAGES {
            return None;
        }
        let small = |value: u32| u8::try_from(value).ok();
        let scene = data.light_range[3] & crate::draw_bits::FROM_SCENE_BIT != 0;
        let mut key = StageKey {
            count: count as u8,
            alpha_test: small(data.more[2])?,
            shade: data.counts[3] & SHADE_BITS,
            lit: small(data.flags[0])?,
            normal: small(data.flags[1])?,
            scene,
            adds: data.light_range[3] & crate::ADDS_BIT != 0,
            flat: data.light_range[3] & crate::FLAT_BIT != 0,
            plane: !scene && data.clip_plane != [0.0; 4],
            ..Default::default()
        };
        for stage in 0..count as usize {
            let s = data.stage(stage);
            for part in 0..4 {
                key.color[stage][part] = small(s.color[part])?;
            }
            for part in 0..3 {
                key.alpha[stage][part] = small(s.alpha[part])?;
            }
        }
        Some(key)
    }

    /// The constants of the fragment stage of the key's pipeline: `FIXED` true, each fact of the
    /// key, the stage count, and the codes of each stage as one word for the colour and one for
    /// the alpha, by their names in the stage facts' block of `shader.wgsl` ([`FACT_NAMES`]). A
    /// word holds the codes in its bytes from the lowest, as `stage_codes` of the shader reads
    /// them; a u32 is exact in the f64 of a constant.
    pub(crate) fn constants(&self) -> StageConstants {
        let flag = |fact: bool| f64::from(u8::from(fact));
        let word = |codes: &[u8]| f64::from(codes.iter().rev().fold(0u32, |word, &code| (word << 8) | u32::from(code)));
        let facts = [
            1.0,
            f64::from(self.shade),
            f64::from(self.lit),
            f64::from(self.normal),
            flag(self.scene),
            flag(self.flat),
            flag(self.adds),
            flag(self.plane),
            f64::from(self.alpha_test),
            f64::from(self.count),
        ];
        let colors = self.color.map(|codes| word(&codes));
        let alphas = self.alpha.map(|codes| word(&codes));
        let values: Vec<f64> = facts.into_iter().chain(colors).chain(alphas).collect();
        std::array::from_fn(|index| (FACT_NAMES[index], values[index]))
    }

    /// The key as a line of numbers for the list.
    fn words(&self) -> Vec<u32> {
        let mut words = vec![
            self.count as u32,
            self.alpha_test as u32,
            self.shade,
            self.lit as u32,
            self.normal as u32,
            self.scene as u32,
            self.adds as u32,
            self.flat as u32,
            self.plane as u32,
        ];
        for stage in 0..STAGES {
            words.extend(self.color[stage].iter().map(|&v| v as u32));
            words.extend(self.alpha[stage].iter().map(|&v| v as u32));
        }
        words
    }

    fn from_words(words: &[u32]) -> Option<StageKey> {
        if words.len() != KEY_WORDS {
            return None;
        }
        let small = |value: u32| u8::try_from(value).ok();
        let shade = shade_of(words[2], SHADE_BITS)?;
        let flag = |word: u32| match word {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let mut key = StageKey {
            count: small(words[0])?,
            alpha_test: small(words[1])?,
            shade,
            lit: small(words[3])?,
            normal: small(words[4])?,
            scene: flag(words[5])?,
            adds: flag(words[6])?,
            flat: flag(words[7])?,
            plane: flag(words[8])?,
            ..Default::default()
        };
        // A draw with the scene's values has no plane of its own ([`StageKey::of`]).
        if key.count as usize > STAGES || (key.scene && key.plane) {
            return None;
        }
        for stage in 0..STAGES {
            let at = KEY_FACTS + stage * 7;
            for part in 0..4 {
                key.color[stage][part] = small(words[at + part])?;
            }
            for part in 0..3 {
                key.alpha[stage][part] = small(words[at + 4 + part])?;
            }
        }
        Some(key)
    }
}

/// The names of the facts and the stage codes in the stage facts' block of `shader.wgsl`, in the
/// order of [`StageKey::constants`]: the facts, the count, the colour word of each stage, the
/// alpha word of each stage.
const FACT_NAMES: [&str; 10 + 2 * STAGES] = [
    "FIXED",
    "FIXED_SHADE",
    "FIXED_LIT",
    "FIXED_NORMAL",
    "FIXED_SCENE",
    "FIXED_FLAT",
    "FIXED_ADDS",
    "FIXED_PLANE",
    "FIXED_ALPHA_TEST",
    "FIXED_COUNT",
    "FIXED_COLOR_0",
    "FIXED_COLOR_1",
    "FIXED_COLOR_2",
    "FIXED_COLOR_3",
    "FIXED_COLOR_4",
    "FIXED_COLOR_5",
    "FIXED_COLOR_6",
    "FIXED_COLOR_7",
    "FIXED_ALPHA_0",
    "FIXED_ALPHA_1",
    "FIXED_ALPHA_2",
    "FIXED_ALPHA_3",
    "FIXED_ALPHA_4",
    "FIXED_ALPHA_5",
    "FIXED_ALPHA_6",
    "FIXED_ALPHA_7",
];

/// The constants of a stage pipeline's fragment stage ([`StageKey::constants`]).
pub(crate) type StageConstants = [(&'static str, f64); FACT_NAMES.len()];

/// The fragment module of every stage key, made from the world shader's text: the crate's own text
/// with each `const` of the stage facts' block as an `override` ([`stage_facts_as_overrides`]),
/// and the extension's text as it is. Each key's pipeline gives the constants
/// ([`StageKey::constants`]); no other part of the text is searched or replaced. A
/// [`RewriteRefusal`] when the block is not as the rewrite needs it (then the uber-shader draws
/// every key).
///
/// The block is searched in the crate's own part of the text only: the text before
/// [`crate::request::EXTENSION_BEGIN`]. The text of an extension or of a mod's file is not ours,
/// and a second copy of a mark in it changes nothing. The first such line is the boundary, so a
/// copy of the line itself in a mod's text changes nothing either. A text with no such line is the
/// crate's own as a whole.
pub(crate) fn fragment_source(world: &str) -> Result<String, RewriteRefusal> {
    let (own, extension) = match world.split_once(crate::request::EXTENSION_BEGIN) {
        Some((own, extension)) => (own, Some(extension)),
        None => (world, None),
    };
    let own = stage_facts_as_overrides(own)?;
    Ok(match extension {
        Some(extension) => format!("{own}{}{extension}", crate::request::EXTENSION_BEGIN),
        None => own,
    })
}

/// Why the rewrite of a stage key's text failed: the part of the world shader's text that the
/// rewrite looked for, how many times the text has it, and what the rewrite wanted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewriteRefusal {
    /// The part, in words.
    pub part: String,
    /// How many times the text has the part.
    pub found: usize,
    /// What the rewrite wanted of it, in words.
    pub wanted: &'static str,
}

/// The rewrite wanted the part one time.
const ONE: &str = "1 wanted";

impl RewriteRefusal {
    fn count(part: String, found: usize, wanted: &'static str) -> RewriteRefusal {
        RewriteRefusal { part, found, wanted }
    }
}

impl std::fmt::Display for RewriteRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {} in the text, {}", self.part, self.found, self.wanted)
    }
}

/// Where the one copy of `part_text` is in `text`, or the refusal with the count of its copies.
fn one(text: &str, part_text: &str, part: impl Fn() -> String) -> Result<usize, RewriteRefusal> {
    match text.matches(part_text).count() {
        1 => Ok(text.find(part_text).expect("a text that matches one time is found")),
        found => Err(RewriteRefusal::count(part(), found, ONE)),
    }
}

/// The length of the first line of `text`, without its line end.
fn line_length(text: &str) -> usize {
    text.find('\n').unwrap_or(text.len())
}

/// The mark before the stage facts' block of the world shader's text, and the line after it.
const STAGE_FACTS_BEGIN: &str = "// STAGE FACTS BEGIN";
const STAGE_FACTS_END: &str = "// STAGE FACTS END\n";

/// The crate's own text with each fact of the stage facts' block declared as an `override` in
/// place of a `const`: the text of a stage module (the Architect's section 6.2). The general text
/// keeps the block as it is, so the general shader and every vertex stage declare no override,
/// and wgpu compiles them one time. Each name of [`FACT_NAMES`] must have one `const` line in the
/// block, and the block no other `const` line.
fn stage_facts_as_overrides(own: &str) -> Result<String, RewriteRefusal> {
    let begin = one(own, STAGE_FACTS_BEGIN, || "the begin mark of the stage facts".to_string())?;
    let end = one(own, STAGE_FACTS_END, || "the end mark of the stage facts".to_string())?;
    let start = (begin + line_length(&own[begin..]) + 1).min(own.len());
    if start > end {
        return Err(RewriteRefusal::count(
            "the end mark of the stage facts after its begin mark".to_string(),
            0,
            ONE,
        ));
    }
    let block = &own[start..end];
    let declarations: Vec<&str> = block.lines().filter_map(|line| line.strip_prefix("const ")).collect();
    for name in FACT_NAMES {
        let declared = declarations
            .iter()
            .filter(|declaration| declaration.strip_prefix(name).is_some_and(|rest| rest.starts_with(':')))
            .count();
        if declared != 1 {
            return Err(RewriteRefusal::count(
                format!("the declaration of {name} in the stage facts"),
                declared,
                ONE,
            ));
        }
    }
    if declarations.len() != FACT_NAMES.len() {
        return Err(RewriteRefusal::count(
            "a declaration in the stage facts that is no fact".to_string(),
            declarations.len() - FACT_NAMES.len(),
            "0 wanted",
        ));
    }
    let overrides: String = block
        .lines()
        .map(|line| match line.strip_prefix("const ") {
            Some(declaration) => format!("override {declaration}\n"),
            None => format!("{line}\n"),
        })
        .collect();
    Ok(format!("{}{overrides}{}", &own[..start], &own[end..]))
}

/// The kinds of stage key that [`stage_rewrite_refusals`] tries, each with its name: keys with
/// no stage, with every stage and an alpha test, with each kind of bump stage, one key for each
/// fact, and one with every bit of [`SHADE_BITS`]. No key changes the text since W530 step 2;
/// the kinds test the constants.
fn kinds() -> Vec<(&'static str, StageKey)> {
    let mut plain = StageKey {
        count: 1,
        shade: 1 | 128,
        lit: 1,
        normal: 1,
        ..Default::default()
    };
    // Stage 0: MODULATE of the texture and the diffuse; the later stages: ADD of the texture and
    // the current colour.
    plain.color[0] = [4, 2, 0, 1];
    plain.alpha[0] = [4, 2, 0];
    let mut every_stage = StageKey {
        count: STAGES as u8,
        alpha_test: 5,
        ..plain
    };
    for stage in 1..STAGES {
        every_stage.color[stage] = [7, 2, 1, 1];
        every_stage.alpha[stage] = [1, 1, 0];
    }
    let shade = |bits: u32| StageKey { shade: bits, ..plain };
    // Stage 1 a bump stage (22, and 23 with luminance) that moves the read of stage 2.
    let bump = |op: u8| {
        let mut key = StageKey { count: 3, ..plain };
        key.color[1] = [op, 2, 1, 1];
        key.color[2] = [4, 2, 0, 1];
        key.alpha[1] = [1, 1, 0];
        key.alpha[2] = [1, 1, 0];
        key
    };
    vec![
        ("a plain key", plain),
        ("a key with no stage", StageKey { count: 0, ..plain }),
        ("a key with every stage and an alpha test", every_stage),
        ("a key with a bump stage", bump(22)),
        ("a key with a bump stage with luminance", bump(23)),
        ("a key with a plane", StageKey { plane: true, ..plain }),
        ("a flat key", StageKey { flat: true, ..plain }),
        ("a key of the scene", StageKey { scene: true, ..plain }),
        ("a key that adds to the picture", StageKey { adds: true, ..plain }),
        ("a key of the sky", shade(SKY_BITS)),
        ("a key with the clouds hook's bit", shade(crate::CLOUDS_HOOK_BIT)),
        ("a key with the particle hook's bit", shade(crate::PARTICLE_HOOK_BIT)),
        ("a key with no lights", shade(crate::NO_LIGHTS_BIT)),
        ("a key of a soft particle", shade(crate::SOFT_BIT)),
        ("a key with every shade bit", shade(SHADE_BITS)),
    ]
}

/// The kinds of stage key whose text the rewrite cannot make from a world shader's text
/// ([`crate::world_shader_source`], in either texture tier), each as
/// "(the kind): (the part that refused)". Empty when the rewrite makes a text for each kind.
/// Every kind has the same text since W530 step 2, so a refusal names every kind.
///
/// For a test of an extension's text with no GPU. The helper draws with the crate's text and the
/// extension's, and a rewrite that fails on that text fails only at run time, where the
/// uber-shader then draws every key.
pub fn stage_rewrite_refusals(world_source: &str) -> Vec<String> {
    let Err(refusal) = fragment_source(world_source) else {
        return Vec::new();
    };
    kinds().into_iter().map(|(kind, _)| format!("{kind}: {refusal}")).collect()
}

/// The hash of a text, for the list's check that it was written for this world shader. A list of
/// another hash is still read: its keys are made again (verdict 1002).
fn text_hash(text: &str) -> u64 {
    rustc_hash::FxBuildHasher.hash_one(text)
}

fn pipeline_words(key: &PipelineKey) -> Vec<u32> {
    let mut words = vec![key.fvf, key.stride, key.topology];
    words.extend(key.blend);
    words.extend(key.depth);
    words.push(key.cull);
    words.push(key.fill);
    words.extend(key.stencil);
    words.push(key.color_write);
    words.push(key.samples);
    words.push(key.target | if key.glows { GLOWS_WORD } else { 0 });
    words
}

fn pipeline_from_words(words: &[u32]) -> Option<PipelineKey> {
    if words.len() != 21 {
        return None;
    }
    Some(PipelineKey {
        fvf: words[0],
        stride: words[1],
        topology: words[2],
        blend: words[3..6].try_into().ok()?,
        depth: words[6..9].try_into().ok()?,
        cull: words[9],
        fill: words[10],
        stencil: words[11..18].try_into().ok()?,
        color_write: words[18],
        samples: words[19],
        // Word 20 was the place of the stage key's id, which the list does not keep, with 0 in
        // it: a line written before the target reads as a key of the scene.
        target: words[20] & !GLOWS_WORD,
        stages: 0,
        // The list keeps no variant.
        debug: 0,
        past_far: false,
        part: crate::data::DrawPart::Picture,
        glows: words[20] & GLOWS_WORD != 0,
    })
}

/// The key of a pipeline of the list as a draw has it now: the list does not say whether the draw
/// goes past the far plane ([`depth::draws_past_far`]).
fn as_drawn(key: PipelineKey) -> PipelineKey {
    PipelineKey {
        past_far: depth::draws_past_far(key.blend, key.depth),
        ..key
    }
}

/// A pipeline of the list (`stages` 0) with its stage key; [`None`] for a pipeline of the
/// uber-shader.
type Listed = (PipelineKey, Option<StageKey>);

/// The line of the list of a pipeline ([`LIST_FORMAT`]): the words of the pipeline key, then the
/// stage part: [`GENERAL_TEXT`] alone, or [`STAGE_TEXT`] and the words of the stage key.
fn listed_line((pipeline, stage): &Listed) -> String {
    let stage_part = match stage {
        None => vec![GENERAL_TEXT],
        Some(stage) => std::iter::once(STAGE_TEXT).chain(stage.words()).collect(),
    };
    let words: Vec<String> = pipeline_words(pipeline)
        .into_iter()
        .chain(stage_part)
        .map(|w| w.to_string())
        .collect();
    words.join(" ")
}

/// The pipeline of a line of the list ([`listed_line`]), or [`None`] for a line that is not one:
/// another count of words, a word that is not a number, or a stage part of another kind.
fn listed_from_line(line: &str) -> Option<Listed> {
    let words: Vec<u32> = line.split_whitespace().map(|word| word.parse().ok()).collect::<Option<_>>()?;
    let (pipeline, stage_part) = words.split_at_checked(21)?;
    let pipeline = pipeline_from_words(pipeline)?;
    match stage_part {
        [GENERAL_TEXT] => Some((pipeline, None)),
        [STAGE_TEXT, stage @ ..] => Some((pipeline, Some(StageKey::from_words(stage)?))),
        _ => None,
    }
}

/// The name of the thread that makes the pipelines of a live session ([`StageShaders::start`]).
pub(crate) const THREAD_NAME: &str = "stage pipelines";

/// The name of a fragment module: [`GENERAL_TEXT`] or [`STAGE_TEXT`] ([`StageShaders::module_of`])
/// and its world variant (`PipelineKey::debug`).
type ModuleId = (u32, u32);

/// The text of a fragment module: the general text (the uber-shader), or the one text of every
/// stage key ([`fragment_source`]).
const GENERAL_TEXT: u32 = 0;
const STAGE_TEXT: u32 = 1;

/// A pipeline to make on the thread: its key, its module, the module's text when the thread has
/// no such module yet, and the constants of its fragment stage (a stage key's; none for the uber
/// set).
struct Job {
    key: PipelineKey,
    module: ModuleId,
    source: Option<String>,
    constants: Option<StageConstants>,
}

/// The constants of a job or a pipeline as the slice that the pipeline takes.
fn constants_slice(constants: &Option<StageConstants>) -> &[(&'static str, f64)] {
    constants.as_ref().map_or(&[], |constants| &constants[..])
}

struct Done {
    key: PipelineKey,
    pipeline: Option<wgpu::RenderPipeline>,
}

/// The stage keys of the session and their pipelines that are not made yet.
pub(crate) struct StageShaders {
    pub(crate) on: bool,
    /// A replay makes a key's pipeline at its first use, on the frame's thread.
    sync: bool,
    world_source: String,
    world_hash: u64,
    /// The world variant of the frames (`PipelineKey::debug`), 0 in normal play, and the world
    /// shader's text of that variant; None when the variant's text cannot be made.
    variant: u32,
    variant_source: Option<String>,
    ids: FxHashMap<StageKey, u32>,
    /// The keys by id; id 0 is the uber-shader.
    keys: Vec<StageKey>,
    /// The fragment modules of a replay; None for a module that failed.
    modules: FxHashMap<ModuleId, Option<wgpu::ShaderModule>>,
    /// The modules that the thread has.
    sent_modules: FxHashSet<ModuleId>,
    /// The modules whose text the rewrite cannot make.
    failed_sources: FxHashSet<ModuleId>,
    pending: FxHashSet<PipelineKey>,
    failed: FxHashSet<PipelineKey>,
    jobs: Option<mpsc::Sender<Job>>,
    done: Option<mpsc::Receiver<Done>>,
    /// The install's folder that names the list ([`install_text`]), for the list's log lines.
    install: Option<String>,
    list: Option<PathBuf>,
    /// The lines of the list as the start read them, in their order, each with its age.
    loaded: Vec<(Listed, u32)>,
    /// The recent pipelines of the list ([`RECENT_AGE`]) not yet sent to the thread (`stages` 0), with
    /// their stage keys; [`None`] for a pipeline of the uber-shader.
    queued: VecDeque<Listed>,
    /// The other pipelines of the list, and the keys of [`UBER_SET`] that it does not have. They go to the
    /// thread after `queued`, and no game load waits for them.
    queued_older: VecDeque<Listed>,
    /// The stage pipelines that the list sent to the thread and that it has not given back yet; true for a
    /// recent one.
    list_pending: FxHashMap<PipelineKey, bool>,
    /// The stage pipelines of normal play that the thread made, until their first draw.
    stage_ready: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    /// The pipelines that a draw of this session used, for the list, each with its place in the order of
    /// the first draws.
    drawn: FxHashMap<Listed, usize>,
    changed: bool,
    frames_since_save: u32,
    // Counts for the report.
    pub(crate) made_count: u32,
    pub(crate) from_list: u32,
    /// The list's pipelines left out: their stage key is past the list's share of the cap.
    pub(crate) list_left_out: u32,
    /// The list's pipelines whose text the rewrite of this world text refused, and those whose
    /// pipeline failed on the thread: apart from the keys of first use, so that stale keys show.
    pub(crate) list_refused: u32,
    pub(crate) list_failed: u32,
    /// The stage keys whose text the rewrite could not make, by id, each with its refusal.
    refused: BTreeMap<u32, String>,
    /// The stage keys with a text whose module or pipeline failed, by id.
    failed_pipelines: BTreeSet<u32>,
    /// The draws with a stage key that the uber-shader drew, by cause: the key's rewrite failed, its module or
    /// pipeline failed, or the thread had not made its pipeline yet (a live session only).
    draws_refused: u64,
    draws_failed: u64,
    draws_not_made: u64,
    pub(crate) past_cap: u64,
    /// The draws whose record has a code that does not fit a stage key: the uber-shader draws them.
    pub(crate) no_key: u64,
    /// The pipelines of the uber-shader that the list (or its seed, [`UBER_SET`]) sent to the thread, in their
    /// order. A search of it comes only at the first draw of a key of the uber-shader.
    uber_set: Vec<PipelineKey>,
    /// The pipelines of the set that the thread made, until their first draw.
    uber_ready: FxHashMap<PipelineKey, wgpu::RenderPipeline>,
    /// The keys of the set that have drawn.
    uber_drawn: FxHashSet<PipelineKey>,
    /// The keys of the set whose pipeline the thread made before their first draw.
    uber_ahead: u32,
    /// The keys of the set that drew first with a pipeline of the frame thread: the sign that the set is late or stale.
    uber_late: u32,
    /// The draws that took their key again after their record took a plane ([`StageShaders::id_with_plane`]): the split
    /// copies, and the draws of a view with a plane.
    again_split: u64,
    again_view: u64,
    /// The stage keys that a draw asked a pipeline for while it was not ready: filled on the miss path only, so that
    /// the frame thread pays no insert for each draw. In a session that starts with no list, the keys not in it are
    /// the keys that no draw asked for (the key without a plane of a draw that is drawn only as its copies with a
    /// plane): each costs its place under the cap and no module. In a session with a list, a key whose pipeline the
    /// list made first is not in it either.
    not_ready: FxHashSet<u32>,
}

impl StageShaders {
    /// The stage shaders of a session, made at their first use (a replay) until [`StageShaders::start`].
    pub(crate) fn new(on: bool, world_source: &str) -> StageShaders {
        StageShaders {
            on,
            sync: true,
            world_source: world_source.to_string(),
            world_hash: text_hash(world_source),
            variant: 0,
            variant_source: None,
            ids: FxHashMap::default(),
            keys: vec![StageKey::default()],
            modules: FxHashMap::default(),
            sent_modules: FxHashSet::default(),
            failed_sources: FxHashSet::default(),
            pending: FxHashSet::default(),
            failed: FxHashSet::default(),
            jobs: None,
            done: None,
            install: None,
            list: None,
            loaded: Vec::new(),
            queued: VecDeque::new(),
            queued_older: VecDeque::new(),
            list_pending: FxHashMap::default(),
            stage_ready: FxHashMap::default(),
            drawn: FxHashMap::default(),
            changed: false,
            frames_since_save: 0,
            made_count: 0,
            from_list: 0,
            list_left_out: 0,
            list_refused: 0,
            list_failed: 0,
            refused: BTreeMap::new(),
            failed_pipelines: BTreeSet::new(),
            draws_refused: 0,
            draws_failed: 0,
            draws_not_made: 0,
            past_cap: 0,
            no_key: 0,
            uber_set: Vec::new(),
            uber_ready: FxHashMap::default(),
            uber_drawn: FxHashSet::default(),
            uber_ahead: 0,
            uber_late: 0,
            again_split: 0,
            again_view: 0,
            not_ready: FxHashSet::default(),
        }
    }

    /// The stage shaders of a new world text in the same session (W317's switch of the world shader).
    /// The stage keys keep their ids: the retained table keeps the id of each shape for its life. The
    /// counts of the key table go with it: a shape that got id 0 past the cap or with no key keeps the
    /// 0 and does not ask again. All that comes from the text starts again: the modules, the refusals,
    /// the list and the thread. The old value drops here, and its drop saves the old text's list.
    pub(crate) fn switched(mut self, world_source: &str) -> StageShaders {
        // StageShaders has a Drop, so a struct update cannot move fields out of a value: each kept field is
        // set on the new value.
        let mut next = StageShaders::new(self.on, world_source);
        next.ids = std::mem::take(&mut self.ids);
        next.keys = std::mem::take(&mut self.keys);
        next.past_cap = self.past_cap;
        next.no_key = self.no_key;
        next
    }

    /// The id of the stage key of a record that took a plane after its key: the split copy of a draw, or a draw of a
    /// view with a plane (`view`). The plane is a fact of the key ([`StageKey::plane`]).
    pub(crate) fn id_with_plane(&mut self, data: &DrawData, view: bool) -> u32 {
        if view {
            self.again_view += 1;
        } else {
            self.again_split += 1;
        }
        self.id_of(data)
    }

    /// The id of the stage key of a table draw (a record with the scene's values) that draws with
    /// a scene slot of the water-plane split: its key with the plane. 0 (the uber-shader, which
    /// reads the scene's plane) as [`StageShaders::id_of`].
    pub(crate) fn id_with_scene_plane(&mut self, data: &DrawData) -> u32 {
        if !self.on {
            return 0;
        }
        self.again_split += 1;
        let Some(key) = StageKey::of(data) else {
            self.no_key += 1;
            return 0;
        };
        self.intern(StageKey { plane: true, ..key })
    }

    /// The id of a draw's stage key, 0 (the uber-shader) when the feature is off, the key does
    /// not fit, or the cap is reached.
    pub(crate) fn id_of(&mut self, data: &DrawData) -> u32 {
        if !self.on {
            return 0;
        }
        let Some(key) = StageKey::of(data) else {
            self.no_key += 1;
            return 0;
        };
        self.intern(key)
    }

    fn intern(&mut self, key: StageKey) -> u32 {
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        if self.keys.len() > MAX_KEYS {
            self.past_cap += 1;
            return 0;
        }
        let id = self.keys.len() as u32;
        self.keys.push(key);
        self.ids.insert(key, id);
        id
    }

    /// The world shader's text of a variant: the text of normal play for 0, else the text of
    /// the frames' variant. None for an older variant, or when the variant's text cannot be made.
    pub(crate) fn world_text(&self, variant: u32) -> Option<&str> {
        match variant {
            0 => Some(&self.world_source),
            _ if variant == self.variant => self.variant_source.as_deref(),
            _ => None,
        }
    }

    fn source_of(&self, (text, variant): ModuleId) -> Result<String, RewriteRefusal> {
        let absent = |part: &str| RewriteRefusal::count(part.to_string(), 0, ONE);
        let world = self
            .world_text(variant)
            .ok_or_else(|| absent("the world shader's text of the variant"))?;
        match text {
            GENERAL_TEXT => Ok(world.to_string()),
            STAGE_TEXT => fragment_source(world),
            _ => Err(absent("the stage key of the id")),
        }
    }

    /// The module of a key's pipeline: the general text for a key of the uber-shader, else the one
    /// text of every stage key; each in the key's variant.
    fn module_of(&self, key: &PipelineKey) -> ModuleId {
        if key.stages == 0 {
            return (GENERAL_TEXT, key.debug);
        }
        // An id past the keys has no key, and the text of its module is refused (`source_of`).
        if self.keys.get(key.stages as usize).is_none() {
            return (u32::MAX, key.debug);
        }
        (STAGE_TEXT, key.debug)
    }

    /// The constants of the fragment stage of a key's pipeline: its stage key's facts; none for a
    /// key of the uber-shader.
    fn constants_of(&self, key: &PipelineKey) -> Option<StageConstants> {
        match key.stages {
            0 => None,
            id => self.keys.get(id as usize).map(StageKey::constants),
        }
    }

    /// The world variant of the frames ([`crate::debug_lines::world_variant`]). A change drops
    /// what the stage shaders keep of the old variant: its modules, the marks of its modules that
    /// the thread has, and its pending and failed pipelines. A pipeline of the old variant that
    /// the thread gives back later is discarded ([`StageShaders::receive`]); the caller drops
    /// the pipelines that it keeps.
    pub(crate) fn set_variant(&mut self, variant: u32) {
        if variant == self.variant {
            return;
        }
        let old = self.variant;
        self.variant = variant;
        self.variant_source = match variant {
            0 => None,
            _ => {
                let source = crate::request::world_variant_source(&self.world_source, variant);
                if source.is_none() {
                    println!(
                        "debug view: the world shader has no one DEBUG_VIEW line; variant {variant} draws as normal play"
                    );
                }
                source
            }
        };
        if old != 0 {
            self.modules.retain(|&(_, v), _| v != old);
            self.sent_modules.retain(|&(_, v)| v != old);
            self.failed_sources.retain(|&(_, v)| v != old);
            self.pending.retain(|key| key.debug != old);
            self.failed.retain(|key| key.debug != old);
        }
    }

    /// Starts the thread that makes the pipelines of a live session, and gives it the pipelines of
    /// the list, the uber-shader's first; with no list the keys of [`UBER_SET`] (`frame_samples`:
    /// the samples of the frame's targets).
    pub(crate) fn start(&mut self, maker: crate::renderer::PipelineMaker, frame_samples: u32) {
        if !self.on {
            return;
        }
        let (jobs, job_receiver) = mpsc::channel::<Job>();
        let (done_sender, done) = mpsc::channel::<Done>();
        let spawned = std::thread::Builder::new().name(THREAD_NAME.into()).spawn(move || {
            let mut modules: FxHashMap<ModuleId, Option<wgpu::ShaderModule>> = FxHashMap::default();
            while let Ok(job) = job_receiver.recv() {
                let id = job.module;
                if let Some(source) = job.source {
                    // The first module of a variant drops the modules of the variant before it.
                    let variant = id.1;
                    if variant != 0 {
                        modules.retain(|&(_, v), _| v == 0 || v == variant);
                    }
                    modules.insert(id, maker.module("stage shaders", &source));
                }
                let pipeline = modules
                    .get(&id)
                    .and_then(|module| module.as_ref())
                    .and_then(|module| maker.make(job.key, module, constants_slice(&job.constants)));
                let done = Done { key: job.key, pipeline };
                if done_sender.send(done).is_err() {
                    break;
                }
            }
        });
        if spawned.is_err() {
            println!("stage shaders: the thread of the pipelines cannot start; the uber-shader draws every key");
            self.on = false;
            return;
        }
        self.jobs = Some(jobs);
        self.done = Some(done);
        self.sync = false;
        self.install = install_folder();
        self.list = list_path(self.install.as_deref());
        self.load_list();
        self.warm_uber(frame_samples);
    }

    /// Sends the list's recent pipelines of the uber-shader to the thread, all at once and ahead of its
    /// stage keys: the uber-shader draws every key whose pipeline is not made yet. The keys of
    /// [`UBER_SET`] (with `frame_samples` in place of [`FRAME_SAMPLES`]) go at once when the list gave
    /// nothing (no list, or one not read). Else those that the list does not have go with its older
    /// pipelines, the uber-shader's first: the frame's thread makes one that is late. The first job
    /// carries the world shader's own text as the module of the uber-shader.
    fn warm_uber(&mut self, frame_samples: u32) {
        let seed = UBER_SET.map(|key| {
            let samples = if key.samples == FRAME_SAMPLES {
                frame_samples
            } else {
                key.samples
            };
            (PipelineKey { samples, ..key }, None)
        });
        if self.queued.is_empty() && self.queued_older.is_empty() {
            self.queued.extend(seed);
        } else {
            let listed: FxHashSet<Listed> = self.queued.iter().chain(&self.queued_older).copied().collect();
            self.queued_older.extend(seed.iter().filter(|key| !listed.contains(key)));
        }
        let is_uber = |(_, stage): &Listed| stage.is_none();
        let (mut older, older_stage): (VecDeque<Listed>, VecDeque<Listed>) =
            std::mem::take(&mut self.queued_older).into_iter().partition(is_uber);
        older.extend(older_stage);
        self.queued_older = older;
        let (uber, stage): (VecDeque<Listed>, VecDeque<Listed>) =
            std::mem::take(&mut self.queued).into_iter().partition(is_uber);
        self.queued = stage;
        for (key, _) in uber {
            if !self.send_uber(key) {
                return;
            }
        }
    }

    /// Sends a pipeline of the uber-shader of the list to the thread, once; false when the thread
    /// is gone. Its first draw takes it ([`StageShaders::uber_pipeline`]).
    fn send_uber(&mut self, key: PipelineKey) -> bool {
        let key = as_drawn(key);
        if self.uber_set.contains(&key) || self.uber_drawn.contains(&key) {
            return true;
        }
        if !self.send(key) {
            return false;
        }
        self.uber_set.push(key);
        true
    }

    /// Notes a pipeline of the uber-shader of normal play that the frame thread made for a draw, for the
    /// list: the next start makes it on the thread.
    pub(crate) fn note_uber_made(&mut self, key: PipelineKey) {
        if key.stages == 0 && key.debug == 0 {
            self.note_drawn(key);
        }
    }

    /// A pipeline as the list has it, or [`None`] for a stage key that this session does not have.
    fn listed(&self, key: PipelineKey) -> Option<Listed> {
        let stage = match key.stages {
            0 => None,
            id => Some(*self.keys.get(id as usize)?),
        };
        let pipeline = PipelineKey {
            stages: 0,
            past_far: false,
            ..key
        };
        Some((pipeline, stage))
    }

    /// Notes the first draw with a pipeline of normal play, for the list.
    fn note_drawn(&mut self, key: PipelineKey) {
        if self.list.is_none() {
            return;
        }
        let Some(listed) = self.listed(key) else { return };
        let place = self.drawn.len();
        if let std::collections::hash_map::Entry::Vacant(entry) = self.drawn.entry(listed) {
            entry.insert(place);
            self.changed = true;
        }
    }

    /// Takes a pipeline that cannot be made off the list.
    fn drop_listed(&mut self, key: PipelineKey) {
        if let Some(listed) = self.listed(key) {
            self.loaded.retain(|(of_list, _)| *of_list != listed);
        }
    }

    /// The pipeline of a key of the uber-shader in normal play, when the thread made it as a key
    /// of [`UBER_SET`] before its first draw; None otherwise, and the caller makes it.
    pub(crate) fn uber_pipeline(&mut self, key: PipelineKey) -> Option<wgpu::RenderPipeline> {
        if !self.uber_set.contains(&key) || !self.uber_drawn.insert(key) {
            return None;
        }
        let pipeline = self.uber_ready.remove(&key);
        if pipeline.is_some() {
            self.uber_ahead += 1;
            self.note_drawn(key);
        } else {
            self.uber_late += 1;
        }
        pipeline
    }

    /// The list's file and the install that it serves, for the list's log lines.
    fn list_place(&self, path: &std::path::Path) -> String {
        format!(
            "{} (the install {})",
            path.display(),
            self.install.as_deref().unwrap_or("not known")
        )
    }

    fn load_list(&mut self) {
        let Some(path) = self.list.clone() else {
            println!(
                "stage shaders: no folder for the list (LOCALAPPDATA, or the working folder: the install {}); each key is made at its first use",
                self.install.as_deref().unwrap_or("not known")
            );
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => {
                println!(
                    "stage shaders: no list at {}; each key is made at its first use",
                    self.list_place(&path)
                );
                return;
            }
        };
        let mut lines = text.lines();
        // The first line: the header, the format, and the hash of the world text that wrote the list.
        let format = format!("{LIST_HEADER} {LIST_FORMAT} ");
        let Some(written_for) = lines.next().and_then(|line| line.strip_prefix(format.as_str())) else {
            println!(
                "stage shaders: the list at {} is of another format; it is not used",
                self.list_place(&path)
            );
            return;
        };
        let world = format!("{:016x}", self.world_hash);
        if written_for != world {
            println!(
                "stage shaders: the list at {} was written for another world text ({written_for}, now {world}); its keys are made with this text",
                self.list_place(&path)
            );
        }
        let mut dropped = 0;
        for line in lines {
            let entry = line
                .split_once(' ')
                .and_then(|(age, listed)| Some((listed_from_line(listed)?, age.parse().ok()?)));
            let Some((listed, age)) = entry else {
                dropped += 1;
                continue;
            };
            self.loaded.push((listed, age));
            match age {
                0..=RECENT_AGE => self.queued.push_back(listed),
                _ => self.queued_older.push_back(listed),
            }
        }
        if dropped != 0 {
            println!(
                "stage shaders: {dropped} lines of the list at {} not read",
                self.list_place(&path)
            );
        }
        println!(
            "stage shaders: {} pipelines of the list, and then {} not drawn in the last {} sessions, at {} are made behind the keys of first use",
            self.queued.len(),
            self.queued_older.len(),
            RECENT_AGE + 1,
            self.list_place(&path)
        );
    }

    /// Sends the list's pipelines to the thread while it has fewer than [`LIST_BATCH`] jobs, the recent
    /// ones first. A pipeline whose stage key would pass [`LIST_KEYS`] is left out.
    fn send_queued(&mut self) {
        while self.pending.len() < LIST_BATCH {
            let recent = !self.queued.is_empty();
            let Some(listed) = self.queued.pop_front().or_else(|| self.queued_older.pop_front()) else {
                return;
            };
            if self.drawn.contains_key(&listed) {
                continue;
            }
            let (pipeline, Some(stage)) = listed else {
                if !self.send_uber(listed.0) {
                    return;
                }
                continue;
            };
            let id = match self.ids.get(&stage) {
                Some(&id) => id,
                None if self.keys.len() <= LIST_KEYS => self.intern(stage),
                None => {
                    self.list_left_out += 1;
                    continue;
                }
            };
            let key = as_drawn(PipelineKey { stages: id, ..pipeline });
            if id == 0 || self.pending.contains(&key) || self.stage_ready.contains_key(&key) {
                continue;
            }
            if self.send(key) {
                self.from_list += 1;
                self.list_pending.insert(key, recent);
            } else if self.failed_sources.contains(&self.module_of(&key)) {
                self.list_refused += 1;
                self.drop_listed(key);
            }
        }
    }

    /// Sends a pipeline to the thread; false when the thread is gone.
    fn send(&mut self, key: PipelineKey) -> bool {
        // The module's text goes with the first pipeline of its text and variant; a key
        // whose text the rewrite cannot make is not sent.
        let id = self.module_of(&key);
        let source = if self.sent_modules.contains(&id) {
            None
        } else if self.failed_sources.contains(&id) {
            return false;
        } else {
            match self.source_of(id) {
                Ok(source) => Some(source),
                Err(refusal) => {
                    self.note_refusal(id, key.stages, &refusal);
                    return false;
                }
            }
        };
        let constants = self.constants_of(&key);
        let Some(jobs) = &self.jobs else { return false };
        if jobs
            .send(Job {
                key,
                module: id,
                source,
                constants,
            })
            .is_err()
        {
            return false;
        }
        self.sent_modules.insert(id);
        self.pending.insert(key);
        true
    }

    /// Takes the pipelines that the thread made.
    pub(crate) fn receive(&mut self, pipelines: &mut rustc_hash::FxHashMap<PipelineKey, std::rc::Rc<wgpu::RenderPipeline>>) {
        let Some(done) = &self.done else { return };
        // The failed pipelines are noted after the loop, which holds the channel.
        let mut failed = Vec::new();
        let mut failed_of_list = Vec::new();
        while let Ok(Done { key, pipeline }) = done.try_recv() {
            self.pending.remove(&key);
            let of_list = self.list_pending.remove(&key).is_some();
            // The list does not keep the pipelines of the other parts: a draw waits for none.
            if key.part != crate::data::DrawPart::Picture {
                match pipeline {
                    Some(pipeline) => {
                        pipelines.insert(key, std::rc::Rc::new(pipeline));
                    }
                    None => failed.push(key),
                }
                continue;
            }
            // A key of the uber set waits for its first draw ([`StageShaders::uber_pipeline`]). When the frame thread
            // made it first, the thread's copy is not needed.
            if key.stages == 0 {
                match pipeline {
                    Some(pipeline) if !self.uber_drawn.contains(&key) => {
                        self.uber_ready.insert(key, pipeline);
                    }
                    Some(_) => {}
                    None => {
                        println!("stage shaders: a pipeline of the uber set failed; the frame makes it at its first draw");
                        failed_of_list.push(key);
                    }
                }
                continue;
            }
            // A pipeline of a variant that a change dropped (`set_variant`) is discarded.
            if key.debug != 0 && key.debug != self.variant {
                continue;
            }
            match pipeline {
                Some(pipeline) => {
                    self.made_count += 1;
                    // The list keeps the pipelines of normal play only: one of them waits for its first
                    // draw ([`StageShaders::pipeline`]), which notes it.
                    if key.debug == 0 {
                        self.stage_ready.insert(key, pipeline);
                    } else {
                        pipelines.insert(key, std::rc::Rc::new(pipeline));
                    }
                }
                None => {
                    if of_list {
                        self.list_failed += 1;
                        failed_of_list.push(key);
                    }
                    failed.push(key);
                }
            }
        }
        for key in failed {
            self.note_failed_pipeline(key);
        }
        for key in failed_of_list {
            self.drop_listed(key);
        }
        self.send_queued();
    }

    /// A module whose text the rewrite cannot make: the uber-shader draws its keys. One line for each
    /// module and variant, named by the stage key that asked first (`key`), with the part that refused.
    fn note_refusal(&mut self, id: ModuleId, key: u32, refusal: &RewriteRefusal) {
        if self.failed_sources.insert(id) {
            self.refused.entry(key).or_insert_with(|| refusal.to_string());
            println!("stage shaders: the rewrite of stage key {key} failed ({refusal}); the uber-shader draws it");
        }
    }

    /// A pipeline of a stage key that failed: the uber-shader draws it. A key whose rewrite failed has its own
    /// line and count ([`StageShaders::note_refusal`]); this is a key that has a text.
    fn note_failed_pipeline(&mut self, key: PipelineKey) {
        let id = self.module_of(&key);
        if self.failed.insert(key) && !self.failed_sources.contains(&id) {
            self.failed_pipelines.insert(key.stages);
            if key.part != crate::data::DrawPart::Picture {
                println!(
                    "stage shaders: the {:?} pipeline of stage key {} failed; its draws stay out of that pass",
                    key.part, key.stages
                );
                return;
            }
            println!(
                "stage shaders: the pipeline of stage key {} failed; the uber-shader draws it",
                key.stages
            );
        }
    }

    /// Counts a draw with a stage key that the uber-shader draws, by its cause.
    fn count_uber_draw(&mut self, key: &PipelineKey) {
        let id = self.module_of(key);
        if self.failed_sources.contains(&id) {
            self.draws_refused += 1;
        } else if self.failed.contains(key) {
            self.draws_failed += 1;
        } else {
            self.draws_not_made += 1;
        }
    }

    /// The pipeline of a key with a stage key, or None: then the caller draws with the uber-shader.
    pub(crate) fn pipeline(
        &mut self,
        key: PipelineKey,
        maker: &crate::renderer::PipelineMaker,
        pipelines: &mut rustc_hash::FxHashMap<PipelineKey, std::rc::Rc<wgpu::RenderPipeline>>,
    ) -> Option<std::rc::Rc<wgpu::RenderPipeline>> {
        if let Some(pipeline) = pipelines.get(&key) {
            return Some(pipeline.clone());
        }
        if let Some(pipeline) = self.stage_ready.remove(&key) {
            let pipeline = std::rc::Rc::new(pipeline);
            pipelines.insert(key, pipeline.clone());
            self.note_drawn(key);
            return Some(pipeline);
        }
        self.not_ready.insert(key.stages);
        if self.failed.contains(&key) {
            self.count_uber_draw(&key);
            return None;
        }
        if self.sync {
            let Some(pipeline) = self.make_now(key, maker) else {
                self.note_failed_pipeline(key);
                self.count_uber_draw(&key);
                return None;
            };
            let pipeline = std::rc::Rc::new(pipeline);
            pipelines.insert(key, pipeline.clone());
            self.made_count += 1;
            return Some(pipeline);
        }
        if !self.pending.contains(&key) && !self.send(key) {
            self.note_failed_pipeline(key);
        }
        self.count_uber_draw(&key);
        None
    }

    /// Makes the pipeline of a key at once, with its module at the module's first key: for a replay.
    fn make_now(&mut self, key: PipelineKey, maker: &crate::renderer::PipelineMaker) -> Option<wgpu::RenderPipeline> {
        let id = self.module_of(&key);
        if !self.modules.contains_key(&id) {
            let module = match self.source_of(id) {
                Ok(source) => maker.module("stage shaders", &source),
                Err(refusal) => {
                    self.note_refusal(id, key.stages, &refusal);
                    None
                }
            };
            self.modules.insert(id, module);
        }
        let constants = self.constants_of(&key);
        let module = self.modules.get(&id)?.as_ref()?;
        maker.make(key, module, constants_slice(&constants))
    }

    /// The pipeline of a part of a draw that is not its picture (the depth pass, the normals), or None:
    /// the draw then stays out of that pass. That changes no pixel of the picture before the post
    /// chain, so the frame's thread never makes one in a live session.
    pub(crate) fn part_pipeline(
        &mut self,
        key: PipelineKey,
        maker: &crate::renderer::PipelineMaker,
        pipelines: &mut rustc_hash::FxHashMap<PipelineKey, std::rc::Rc<wgpu::RenderPipeline>>,
    ) -> Option<std::rc::Rc<wgpu::RenderPipeline>> {
        if let Some(pipeline) = pipelines.get(&key) {
            return Some(pipeline.clone());
        }
        if self.failed.contains(&key) || self.pending.contains(&key) {
            return None;
        }
        if !self.sync {
            if !self.send(key) {
                self.note_failed_pipeline(key);
            }
            return None;
        }
        match self.make_now(key, maker) {
            Some(pipeline) => {
                let pipeline = std::rc::Rc::new(pipeline);
                pipelines.insert(key, pipeline.clone());
                Some(pipeline)
            }
            None => {
                self.note_failed_pipeline(key);
                None
            }
        }
    }

    /// The stage shaders are on (`MGE_XE_STAGE_SHADERS`): the thread of the pipelines can make those
    /// of the other parts ([`StageShaders::part_pipeline`]).
    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// The fault of a replay, or None. A replay makes each pipeline at its first use, so there every draw with
    /// a stage key has its own pipeline, and a capture of ours never passes the cap of the keys. A failed
    /// rewrite, a failed pipeline, a draw with a stage key on the uber-shader and a draw past the cap are each
    /// a fault there: the picture is the same, and only the speed is lost, so nothing else shows it. The line
    /// has every failed key and each count. A live session has no such fault: there the thread makes the
    /// pipelines behind the draws, and the helper never ends for this.
    pub(crate) fn replay_fault(&self) -> Option<String> {
        let uber_draws = self.draws_refused + self.draws_failed + self.draws_not_made;
        let none = self.refused.is_empty() && self.failed_pipelines.is_empty() && uber_draws == 0 && self.past_cap == 0;
        if !self.sync || none {
            return None;
        }
        Some(format!(
            "stage shaders: a fault of the replay: {}; {}; the uber-shader drew {uber_draws} draws that have a stage key ({} after a failed rewrite, {} after a failed pipeline, {} with a pipeline not made); {} draws past the cap of {MAX_KEYS} keys",
            self.refused_text(),
            self.failed_pipelines_text(),
            self.draws_refused,
            self.draws_failed,
            self.draws_not_made,
            self.past_cap
        ))
    }

    /// The stage shaders as a check ([`crate::checks`]): the stage keys judged, and the faults.
    /// A failed rewrite and a failed pipeline are faults in every session. In a replay, which
    /// makes each pipeline at its first use, a draw with a stage key on the uber-shader and a
    /// draw past the cap are faults too ([`StageShaders::replay_fault`]).
    pub(crate) fn check(&self) -> crate::checks::Check {
        let failed = (self.refused.len() + self.failed_pipelines.len()) as u64;
        let of_a_replay = match self.sync {
            true => self.draws_refused + self.draws_failed + self.draws_not_made + self.past_cap,
            false => 0,
        };
        crate::checks::Check::new(
            crate::checks::STAGE_SHADERS,
            (self.keys.len() - 1) as u64,
            failed + of_a_replay,
        )
    }

    /// "N rewrites failed", with each key and the refusal of each.
    fn refused_text(&self) -> String {
        let mut text = format!("{} rewrites failed", self.refused.len());
        for (index, (id, refusal)) in self.refused.iter().enumerate() {
            text.push_str(if index == 0 { " (" } else { "; " });
            text.push_str(&format!("stage key {id}: {refusal}"));
        }
        if !self.refused.is_empty() {
            text.push(')');
        }
        text
    }

    /// "N pipelines failed", with the keys.
    fn failed_pipelines_text(&self) -> String {
        let ids: Vec<String> = self.failed_pipelines.iter().map(u32::to_string).collect();
        match ids.is_empty() {
            true => "0 pipelines failed".to_string(),
            false => format!("{} pipelines failed (stage keys {})", ids.len(), ids.join(", ")),
        }
    }

    /// The list's recent pipelines still to come: those not sent to the thread, and those sent that it
    /// has not given back.
    pub(crate) fn list_left(&self) -> (usize, usize) {
        let sent = self.list_pending.values().filter(|recent| **recent).count();
        (self.queued.len(), sent)
    }

    /// What the stage shaders still make for the frames to come, for the extension
    /// ([`crate::Extension::host_readiness`]): the list's recent pipelines not made yet.
    pub(crate) fn readiness(&self) -> crate::HostReadiness {
        let (queued, sent) = self.list_left();
        crate::HostReadiness {
            list_jobs: queued + sent,
        }
    }

    /// After a frame: writes the list when it changed, at most every [`SAVE_FRAMES`] frames.
    pub(crate) fn after_frame(&mut self) {
        self.frames_since_save += 1;
        if self.changed && self.frames_since_save >= SAVE_FRAMES {
            self.save();
        }
    }

    /// Writes the list when it changed: the pipelines that this session drew, in the order of their first
    /// draws and with the age 0, then the other lines that the start read, one session older. So the
    /// lines stay in the order of their age.
    pub(crate) fn save(&mut self) {
        self.frames_since_save = 0;
        if !self.changed {
            return;
        }
        self.changed = false;
        let Some(path) = self.list.clone() else { return };
        let mut text = format!("{LIST_HEADER} {LIST_FORMAT} {:016x}\n", self.world_hash);
        let mut drawn: Vec<(&Listed, usize)> = self.drawn.iter().map(|(listed, place)| (listed, *place)).collect();
        drawn.sort_unstable_by_key(|(_, place)| *place);
        let not_drawn = self
            .loaded
            .iter()
            .filter(|(listed, age)| *age < KEPT_AGE && !self.drawn.contains_key(listed))
            .map(|(listed, age)| (listed, age + 1));
        for (listed, age) in drawn.into_iter().map(|(listed, _)| (listed, 0)).chain(not_drawn) {
            text.push_str(&format!("{age} {}\n", listed_line(listed)));
        }
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, text));
        if let Err(error) = written {
            println!(
                "stage shaders: the list at {} cannot be written ({error}); the next start makes each key at its first use",
                self.list_place(&path)
            );
            self.list = None;
        }
    }

    /// The line of the report: the keys and the pipelines, then what failed, each kind with its keys, then the
    /// draws that the uber-shader took, by cause. A replay with a number other than 0 after "pipelines made"
    /// (but the draws with no key) ends with [`StageShaders::replay_fault`]; a live session only reports, and the
    /// draws with a pipeline not made are its cold start (the list says whether it had one).
    pub(crate) fn report(&self) -> String {
        let made = match (self.sync, self.from_list) {
            (true, _) => "made at the first use".to_string(),
            (false, 0) => "made on a thread, with no list: a cold start".to_string(),
            (false, _) => "made on a thread, with a list".to_string(),
        };
        format!(
            "stage shaders: {} ({made}), {} stage keys (cap {MAX_KEYS}), {} pipelines made ({} sent from the list, {} of the list refused by the rewrite, {} of the list failed, {} of the list left out past its share of the cap); {}; {}; draws on the uber-shader with a stage key: {} after a failed rewrite, {} after a failed pipeline, {} with a pipeline not made; {} draws past the cap, {} draws with no key",
            if self.on { "on" } else { "off" },
            self.keys.len() - 1,
            self.made_count,
            self.from_list,
            self.list_refused,
            self.list_failed,
            self.list_left_out,
            self.refused_text(),
            self.failed_pipelines_text(),
            self.draws_refused,
            self.draws_failed,
            self.draws_not_made,
            self.past_cap,
            self.no_key
        )
    }

    /// The facts of the keys of W300: how many keys have each one, the keys that asked for a pipeline that was not
    /// ready ([`StageShaders::not_ready`]), the modules made (a replay's here, a live session's sent to the thread; not
    /// the uber-shader's), and the draws that took their key again with a plane.
    pub(crate) fn facts_report(&self) -> String {
        let keys = &self.keys[1..];
        let count = |fact: fn(&StageKey) -> bool| keys.iter().filter(|key| fact(key)).count();
        let asked = self.not_ready.iter().filter(|&&id| id != 0).count();
        let modules = self
            .modules
            .iter()
            .filter(|(id, module)| id.0 != 0 && module.is_some())
            .count()
            + self.sent_modules.iter().filter(|id| id.0 != 0).count();
        format!(
            "stage key facts: {} with a plane, {} flat, {} of the sky (bit 4 or 8), {} of the scene (the table); {} keys asked for a pipeline that was not ready in this session, {} did not (cap {MAX_KEYS}); {} stage modules made; draws that took their key again with a plane: {} split copies, {} of a view",
            count(|key| key.plane),
            count(|key| key.flat),
            count(|key| key.shade as u32 & SKY_BITS != 0),
            count(|key| key.scene),
            asked,
            keys.len() - asked,
            modules,
            self.again_split,
            self.again_view
        )
    }

    /// The report of [`UBER_SET`]: the keys sent to the thread, made before their first draw, drawn first with a
    /// pipeline of the frame thread (late, or a key that the thread could not make), and not drawn in the session,
    /// by their place from 1 among the keys sent (the table's place, unless the frame has one sample).
    pub(crate) fn uber_set_report(&self) -> String {
        let not_drawn: Vec<String> = self
            .uber_set
            .iter()
            .enumerate()
            .filter(|(_, key)| !self.uber_drawn.contains(key))
            .map(|(index, _)| (index + 1).to_string())
            .collect();
        format!(
            "uber set: {} keys sent, {} made before their first draw, {} drawn first on the frame thread, {} not drawn{}{}",
            self.uber_set.len(),
            self.uber_ahead,
            self.uber_late,
            not_drawn.len(),
            if not_drawn.is_empty() { "" } else { ": " },
            not_drawn.join(" ")
        )
    }
}

impl Drop for StageShaders {
    /// The end of the session writes the list once more, when it changed.
    fn drop(&mut self) {
        self.save();
    }
}

/// The list: `MGE_XE_PIPELINE_LIST` when set, else [`list_name`] of the install in `%LOCALAPPDATA%\MGE XE`.
/// None with no such folder or no install.
fn list_path(install: Option<&str>) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("MGE_XE_PIPELINE_LIST") {
        return Some(PathBuf::from(path));
    }
    let install = install?;
    std::env::var_os("LOCALAPPDATA").map(|folder| PathBuf::from(folder).join("MGE XE").join(list_name(install)))
}

/// The install of this helper: its working folder, the Morrowind folder, as [`install_text`]; None when the
/// folder cannot be read.
fn install_folder() -> Option<String> {
    std::env::current_dir().ok().map(|folder| install_text(&folder))
}

/// The text of an install's folder that names its list: absolute, lower case (a Windows path does not depend on
/// case), with backslashes and no separator at the end. Two spellings of one folder give one text.
fn install_text(folder: &std::path::Path) -> String {
    let absolute = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let text = absolute.to_string_lossy().replace('/', "\\").to_lowercase();
    text.trim_end_matches('\\').to_string()
}

/// The list's file name, with the list's format and the hash of the install's folder: two installs and two
/// builds with another format of the key do not write over each other's list, and one install keeps one list
/// across its world texts. The hash is FNV-1a, so that a new toolchain keeps the name.
fn list_name(install: &str) -> String {
    let hash = install.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("numidium-stage-pipelines-{LIST_FORMAT}-{hash:016x}.txt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::RECORD_STAGES;
    use crate::debug_lines::view_id;
    use bytemuck::Zeroable;
    use std::collections::HashSet;

    fn world() -> String {
        world_of(crate::request::TextureTier::A)
    }

    fn world_of(tier: crate::request::TextureTier) -> String {
        crate::request::world_shader_source(&crate::extension::extension_shaders(None), tier)
    }

    fn key(count: u8, alpha_test: u8) -> StageKey {
        let mut key = StageKey {
            count,
            alpha_test,
            shade: 1 | 128,
            lit: 1,
            normal: 1,
            ..Default::default()
        };
        // Stage 0: MODULATE of the texture and the diffuse; stage 1: ADD of the texture and
        // the current colour (an environment map after the base map).
        key.color[0] = [4, 2, 0, 1];
        key.alpha[0] = [4, 2, 0];
        if count > 1 {
            key.color[1] = [7, 2, 1, 1];
            key.alpha[1] = [1, 1, 0];
        }
        key
    }

    /// The stage text is valid WGSL, and naga takes the constants of each kind of key with it.
    #[test]
    fn the_stage_text_gives_valid_wgsl_with_each_key() {
        let source = fragment_source(&world()).expect("the rewrite finds its block");
        crate::assert_wgsl("stage shader", &source);
        for (count, test) in [(0, 0), (1, 0), (1, 5), (2, 0), (6, 7)] {
            with_constants(&source, &key(count, test).constants()).unwrap_or_else(|error| panic!("{count} {test}: {error}"));
        }
    }

    /// The overrides of a stage module with a key's constants, as wgpu gives them to naga at a
    /// pipeline's making: Ok, or naga's error.
    fn with_constants(source: &str, constants: &[(&str, f64)]) -> Result<(), String> {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(source).map_err(|error| error.emit_to_string(source))?;
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .map_err(|error| error.emit_to_string(source))?;
        let mut values = naga::back::PipelineConstants::default();
        for &(name, value) in constants {
            values.insert(name.to_string(), value);
        }
        naga::back::pipeline_constants::process_overrides(&module, &info, Some((naga::ShaderStage::Fragment, "fs")), &values)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// The constants of a key's pipeline are the facts of its key, its stage count and its stage
    /// codes, by their names in the stage facts' block, for each kind of key; naga takes them with
    /// the stage module, as wgpu gives them at a pipeline's making. The null: the general text
    /// declares no override, so it takes no constant.
    #[test]
    fn the_constants_of_a_pipeline_are_the_facts_and_the_codes_of_its_key() {
        let world = world();
        let source = fragment_source(&world).unwrap();
        let flag = |fact: bool| if fact { 1.0 } else { 0.0 };
        for (kind, key) in kinds() {
            let constants = key.constants();
            let mut expected = vec![
                ("FIXED".to_string(), 1.0),
                ("FIXED_SHADE".to_string(), f64::from(key.shade)),
                ("FIXED_LIT".to_string(), f64::from(key.lit)),
                ("FIXED_NORMAL".to_string(), f64::from(key.normal)),
                ("FIXED_SCENE".to_string(), flag(key.scene)),
                ("FIXED_FLAT".to_string(), flag(key.flat)),
                ("FIXED_ADDS".to_string(), flag(key.adds)),
                ("FIXED_PLANE".to_string(), flag(key.plane)),
                ("FIXED_ALPHA_TEST".to_string(), f64::from(key.alpha_test)),
                ("FIXED_COUNT".to_string(), f64::from(key.count)),
            ];
            for (stage, [op, a1, a2, a0]) in key.color.iter().enumerate() {
                let word = u32::from(*op) + 256 * u32::from(*a1) + 65536 * u32::from(*a2) + 16777216 * u32::from(*a0);
                expected.push((format!("FIXED_COLOR_{stage}"), f64::from(word)));
            }
            for (stage, [op, a1, a2]) in key.alpha.iter().enumerate() {
                let word = u32::from(*op) + 256 * u32::from(*a1) + 65536 * u32::from(*a2);
                expected.push((format!("FIXED_ALPHA_{stage}"), f64::from(word)));
            }
            let named: Vec<(String, f64)> = constants.iter().map(|&(name, value)| (name.to_string(), value)).collect();
            assert_eq!(named, expected, "{kind}");
            with_constants(&source, &constants).unwrap_or_else(|error| panic!("{kind}: {error}"));
        }
        // The highest code in each byte: the word stays exact.
        let mut high = key(6, 255);
        high.color = [[255; 4]; STAGES];
        high.alpha = [[255; 3]; STAGES];
        let constants = high.constants();
        assert_eq!(constants[10], ("FIXED_COLOR_0", f64::from(u32::MAX)));
        assert_eq!(constants[10 + STAGES], ("FIXED_ALPHA_0", f64::from(0x00ff_ffffu32)));
        with_constants(&source, &constants).unwrap();
        let error = with_constants(&world, &key(1, 0).constants()).unwrap_err();
        assert!(error.contains("not found in the shader"), "{error}");
    }

    /// Every stage key shares one module, whatever its facts and codes (W530 step 2); the general
    /// text is the module of the uber-shader. The null: an id past the keys has no module's text.
    #[test]
    fn every_stage_key_shares_one_module() {
        let mut shaders = StageShaders::new(true, &world());
        let mut modules = Vec::new();
        for (kind, stage) in kinds() {
            let id = shaders.intern(stage);
            modules.push((kind, shaders.module_of(&pipeline_key(id, 0))));
        }
        assert!(modules.len() >= 14, "{modules:?}");
        assert!(modules.iter().all(|&(_, module)| module == (STAGE_TEXT, 0)), "{modules:?}");
        assert_eq!(shaders.module_of(&pipeline_key(0, 0)), (GENERAL_TEXT, 0));
        // A variant is a module of its own.
        let id = shaders.intern(key(1, 0));
        assert_eq!(
            shaders.module_of(&pipeline_key(id, view_id::LIGHTS)),
            (STAGE_TEXT, view_id::LIGHTS)
        );
        let past = shaders.module_of(&pipeline_key(shaders.keys.len() as u32, 0));
        assert_eq!(shaders.source_of(past).unwrap_err().part, "the stage key of the id");
    }

    /// A stage module's text is the general text with the stage facts' block as overrides: no fact
    /// is searched or replaced, and the facts are read through their functions. The null: the
    /// general text keeps the block as `const`.
    #[test]
    fn a_stage_text_declares_the_facts_as_overrides() {
        let world = world();
        let source = fragment_source(&world).unwrap();
        for name in FACT_NAMES {
            assert_eq!(source.matches(&format!("\noverride {name}: ")).count(), 1, "{name}");
            assert_eq!(source.matches(&format!("\nconst {name}: ")).count(), 0, "{name}");
            assert_eq!(world.matches(&format!("\nconst {name}: ")).count(), 1, "{name}");
            assert_eq!(world.matches(&format!("\noverride {name}: ")).count(), 0, "{name}");
        }
        for read in [
            "fn from_scene() -> bool {\n    if FIXED { return FIXED_SCENE; }\n",
            "fn draw_flat() -> bool {\n    if FIXED { return FIXED_FLAT; }\n",
            "    if draw_adds() { return color * clear; }\n",
            "draw_has_plane(clip_plane)",
            "    if draw_flat() {\n        inp.color = inp.color_flat;",
            "(draw_counts_w() & NO_LIGHTS_BIT) != 0u && !draw_flat()",
            "    if draw_alpha_test() != 0u && !compare(draw_alpha_test(), floor(current.a * 255.0 + 0.5), ",
            "fn stage_count() -> u32 {\n    if FIXED { return FIXED_COUNT; }\n",
            "        if stage_count() != 0u && (draw_counts_w() & PER_PIXEL_BIT) == 0u {",
            "    let op = stage_color(index).x;\n    if index >= stage_count() || (op != 22u && op != 23u) {",
            "    if index >= stage_count() || stage_color(index).x != 23u {",
        ] {
            assert_eq!(source.matches(read).count(), 1, "{read}");
            assert_eq!(world.matches(read).count(), 1, "{read}");
        }
        crate::assert_wgsl("stage shader", &source);
    }

    /// No part of the text but the block changes (W530 step 2): the stage text with its overrides
    /// as `const` again is the general text. The null: a text whose rewrite also changed a line
    /// outside the block (the step 1 form left out the reads past the count) is not.
    #[test]
    fn only_the_block_of_the_stage_facts_changes() {
        let world = world();
        let source = fragment_source(&world).unwrap();
        assert_ne!(source, world);
        assert_eq!(source.replace("\noverride FIXED", "\nconst FIXED"), world);
        let changed = source.replacen("    texels[5] = stage_texel(", "    texels[5] = vec4f(1.0); // ", 1);
        assert_ne!(changed.replace("\noverride FIXED", "\nconst FIXED"), world);
    }

    /// The two paths of `stages_of`, which `fs` calls, call one function for the arithmetic of a stage: the general loop over
    /// the record's count, and one written step for each stage under the key's count. No other line
    /// of `fs` or `stages_of` holds the arithmetic or reads the stage codes of the record.
    #[test]
    fn both_paths_of_fs_call_one_step() {
        let shader = include_str!("shader.wgsl");
        let text_of = |function: &str| {
            let start = shader.find(&format!("\nfn {function}(")).expect(function);
            &shader[start..start + shader[start..].find("\n}\n").expect("the end of the function")]
        };
        let (fs, stages) = (text_of("fs_body"), text_of("stages_of"));
        assert_eq!(stages.matches("stage_step(").count(), STAGES + 1, "{stages}");
        assert!(!fs.contains("stage_step("));
        assert!(fs.contains("var current = stages_of(diffuse, texels);"));
        for stage in 0..STAGES {
            let step = format!(
                "        if FIXED_COUNT > {stage}u {{ current = stage_step(stage_color({stage}u), stage_alpha({stage}u), read[{stage}], diffuse, current); }}\n"
            );
            assert_eq!(stages.matches(&step).count(), 1, "{step}");
        }
        let looped = "        for (var i = 0u; i < stage_count(); i++) {\n            current = stage_step(stage_color(i), stage_alpha(i), read[i], diffuse, current);\n        }\n";
        assert_eq!(stages.matches(looped).count(), 1);
        for record in [".color.", ".alpha.", "counts.y", "operation("] {
            assert!(!fs.contains(record), "fs reads {record} outside the functions");
            assert!(!stages.contains(record), "stages_of reads {record} outside the functions");
        }
        assert_eq!(shader.matches("\nfn stage_step(").count(), 1);
    }

    /// A block of the stage facts that is not as the rewrite needs it is named with its count; no key
    /// gets a text.
    #[test]
    fn a_broken_block_of_the_stage_facts_is_named() {
        let world = world();
        let refusal = |text: &str| fragment_source(text).unwrap_err().to_string();
        assert_eq!(
            refusal(&world.replacen(STAGE_FACTS_BEGIN, "// gone", 1)),
            "the begin mark of the stage facts: 0 in the text, 1 wanted"
        );
        assert_eq!(
            refusal(&world.replacen("const FIXED_FLAT: bool = false;\n", "", 1)),
            "the declaration of FIXED_FLAT in the stage facts: 0 in the text, 1 wanted"
        );
        let extra = world.replacen(STAGE_FACTS_END, &format!("const FIXED_MORE: u32 = 0u;\n{STAGE_FACTS_END}"), 1);
        assert_eq!(
            refusal(&extra),
            "a declaration in the stage facts that is no fact: 1 in the text, 0 wanted"
        );
    }

    #[test]
    fn the_key_takes_the_facts_of_the_record() {
        let mut data = DrawData::zeroed();
        data.counts[3] = 1 | 4 | 32 | 64;
        data.flags = [1, 1, 0, 0];
        data.light_range[3] = 4 | 1 | crate::ADDS_BIT;
        let key = StageKey::of(&data).unwrap();
        assert_eq!(
            (key.shade, key.lit, key.normal, key.scene, key.adds, key.flat, key.plane),
            (1 | 4 | 32, 1, 1, true, true, false, false)
        );
        // A bit outside SHADE_BITS (64) does not split a key.
        let mut other = data;
        other.counts[3] = 1 | 4 | 32;
        assert_eq!(StageKey::of(&other), Some(key));
        // The land bit (16384, W811) splits a key: the bit of the removed light at the corners of
        // a particle had that value before it.
        other.counts[3] |= crate::LAND_BIT;
        assert_ne!(StageKey::of(&other), Some(key));
    }

    #[test]
    fn the_flat_and_the_plane_are_facts_of_the_key() {
        let mut data = DrawData::zeroed();
        data.counts[3] = 1;
        let plain = StageKey::of(&data).unwrap();
        data.light_range[3] = 16;
        let flat = StageKey::of(&data).unwrap();
        assert!(flat.flat && !plain.flat);
        data.light_range[3] = 0;
        data.clip_plane = [0.0, 0.0, 1.0, -5.0];
        let plane = StageKey::of(&data).unwrap();
        assert!(plane.plane && !plain.plane);
        // A draw with the scene's values takes the scene's plane, which is 0: no plane.
        data.light_range[3] = 4;
        assert!(!StageKey::of(&data).unwrap().plane);
    }

    /// W746: a table draw in a scene slot of the water-plane split takes its key with the plane,
    /// or a stage pipeline would draw it whole (`draw_has_plane` is false for a key with none).
    /// The key differs from the draw's own key only in the plane.
    #[test]
    fn a_table_draw_with_a_split_scene_takes_the_key_with_the_plane() {
        let mut data = DrawData::zeroed();
        data.counts[3] = 1;
        data.light_range[3] = 4;
        let mut shaders = StageShaders::new(true, &world());
        let own = shaders.id_of(&data);
        let split = shaders.id_with_scene_plane(&data);
        assert!(own != 0 && split != 0 && own != split);
        assert_eq!(shaders.id_with_scene_plane(&data), split);
        let (own_key, split_key) = (shaders.keys[own as usize], shaders.keys[split as usize]);
        assert!(split_key.plane && !own_key.plane);
        assert_eq!(
            StageKey {
                plane: false,
                ..split_key
            },
            own_key
        );

        let mut off = StageShaders::new(false, &world());
        assert_eq!(off.id_with_scene_plane(&data), 0);
    }

    /// No capture of the play set has a flat-shaded draw or the shadow of a moon. So the key is
    /// their test: a key with the bit and the same key without it share their module, and their
    /// constants differ only in the bit's fact.
    #[test]
    fn the_flat_bit_and_the_moon_bit_change_only_their_constants() {
        let base = key(1, 0);
        let flat = StageKey { flat: true, ..base };
        let moon = StageKey {
            shade: base.shade | 8,
            ..base
        };
        for (other, changed) in [
            (flat, ("FIXED_FLAT", 1.0)),
            (moon, ("FIXED_SHADE", f64::from(base.shade | 8))),
        ] {
            let differ: Vec<(&str, f64)> = base
                .constants()
                .iter()
                .zip(other.constants())
                .filter(|(before, after)| **before != *after)
                .map(|(_, after)| after)
                .collect();
            assert_eq!(differ, [changed]);
        }
        // The shader tests the moon's bit in the bits that `draw_counts_w` gives.
        assert_eq!(
            world()
                .matches("(draw_counts_w() & (CLOUDS_HOOK_BIT | SKY_BITS)) != 0u")
                .count(),
            1
        );
    }

    #[test]
    fn each_write_of_a_plane_is_known() {
        // The plane is a fact of the stage key, taken from the record. A scene's plane must stay
        // 0 (a scene's draw has no plane in its key), and a record that takes a plane after its
        // key must take its key again. So each write of a plane in the crate is one of these.
        // When a new write fails here, do not only add it to the list: a write to a record takes
        // the key again right after it (`key.stages = stage_shaders.id_with_plane(..)`, as the two
        // here do), and a scene's plane stays 0, or `StageKey::of` must read the scene's plane
        // for a scene's draw first. A key with no plane for a record with one draws the far side.
        let known = [
            ("player/draws.rs", "data.clip_plane = plane_of_draw(plane, draw.origin);"),
            ("replay.rs", "data.clip_plane = plane_of_draw(plane, kept.origin);"),
            ("player/water_plane.rs", "clip_plane: Some(plane),"),
            ("retained.rs", "clip_plane: [0.0; 4],"),
            // W746: the scene slots of the water-plane split. Their table draws take the key with
            // the plane (`id_with_scene_plane` in `draw_retained`); slot 0 keeps a plane of 0.
            (
                "player/water_plane.rs",
                "scene.clip_plane = plane_of_draw(plane, self.retained.light_origin());",
            ),
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![root.clone()];
        let mut found = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let name = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                let text = std::fs::read_to_string(&path).unwrap();
                // The writes outside the test modules (rustfmt ends a module with "}" alone).
                let mut in_tests = false;
                let mut last = "";
                for line in text.lines() {
                    if line.starts_with("mod ") && last == "#[cfg(test)]" {
                        in_tests = true;
                    }
                    let code = line.trim();
                    let write = code.contains("clip_plane =") && !code.contains("clip_plane ==")
                        || code.contains("clip_plane[")
                        || code.starts_with("clip_plane:");
                    if !in_tests && write {
                        found.push((name.clone(), code.to_string()));
                    }
                    if in_tests && line == "}" {
                        in_tests = false;
                    }
                    last = line;
                }
            }
        }
        found.sort();
        let mut expected: Vec<(String, String)> = known.iter().map(|&(f, l)| (f.to_string(), l.to_string())).collect();
        expected.sort();
        assert_eq!(found, expected);
    }

    /// A switch of the world text keeps each stage key at its id, so that an id the retained table kept
    /// still names its key and the rewrite finds it (live run G3 of 2026-11-16: "the stage key of the id: 0 in
    /// the text, 1 wanted" after the switch). The key's module is the stage text of the new text. The
    /// null: stage shaders made new for the text lose the id.
    #[test]
    fn a_switch_of_the_world_text_keeps_the_ids_of_the_stage_keys() {
        let mut data = DrawData::zeroed();
        data.counts[3] = 1 | 128;
        data.flags = [1, 1, 0, 0];
        let mut shaders = StageShaders::new(true, &world());
        let id = shaders.id_of(&data);
        assert_ne!(id, 0);
        let module = shaders.module_of(&pipeline_key(id, 0));
        assert!(shaders.source_of(module).is_ok());
        shaders.past_cap = 3;
        shaders.no_key = 2;

        let switched_text = format!("{}\n// switched\n", world());
        let mut switched = shaders.switched(&switched_text);
        let switched_module = switched.module_of(&pipeline_key(id, 0));
        assert_eq!(
            switched_module,
            (STAGE_TEXT, 0),
            "the key's module is the stage text of the new text"
        );
        assert!(switched.source_of(switched_module).unwrap().ends_with("\n// switched\n"));
        assert!(switched.source_of(switched_module).is_ok());
        assert_eq!(switched.id_of(&data), id);
        let fresh = StageShaders::new(true, &switched_text);
        let fresh_module = fresh.module_of(&pipeline_key(id, 0));
        assert!(fresh.source_of(fresh_module).is_err());

        // The counts of the key table go with the keys: the shapes that got id 0 do not ask again.
        assert_eq!((switched.past_cap, switched.no_key), (3, 2));

        // A key that is new after the switch takes the next id.
        data.light_range[3] = crate::ADDS_BIT;
        assert_eq!(switched.id_of(&data), id + 1);
    }

    #[test]
    fn the_add_bit_is_a_constant_of_the_key() {
        // A draw that adds and one that does not take two keys with one module; the add bit is a
        // constant of each key's pipeline, which `fogged` reads through `draw_adds` (W287).
        let mut data = DrawData::zeroed();
        data.counts[3] = 1 | 128;
        data.flags = [1, 1, 0, 0];
        let other = StageKey::of(&data).unwrap();
        data.light_range[3] = crate::ADDS_BIT;
        let adding = StageKey::of(&data).unwrap();
        assert_ne!(other, adding);
        let adds = |key: &StageKey| {
            key.constants()
                .iter()
                .find(|(name, _)| *name == "FIXED_ADDS")
                .map(|&(_, value)| value)
        };
        assert_eq!((adds(&other), adds(&adding)), (Some(0.0), Some(1.0)));

        let world = world();
        let fogged = &world[world.find("fn fogged(").unwrap()..];
        let fogged = &fogged[..fogged.find("\n}\n").unwrap()];
        assert!(fogged.contains("if draw_adds() {"), "{fogged}");
    }

    #[test]
    fn no_lights_is_a_fact_of_the_key() {
        let mut data = DrawData::zeroed();
        data.counts[3] = 1 | 16 | 128 | 512;
        data.flags = [1, 0, 1, 0];
        let lit = StageKey::of(&data).unwrap();
        data.counts[3] |= crate::NO_LIGHTS_BIT;
        let without_lights = StageKey::of(&data).unwrap();
        assert_ne!(lit, without_lights);
        assert_eq!(u32::from(without_lights.shade), 1 | 16 | 128 | 512 | crate::NO_LIGHTS_BIT);
    }

    /// A stage pipeline leaves out the reads past its count: each read of stages 1 to 5 goes through
    /// `stage_texel`, which gives white at and past the key's count, and the bump reads take the count
    /// and the operation through their functions. The general text keeps every read (FIXED false).
    #[test]
    fn the_reads_past_the_count_give_white_in_a_stage_pipeline() {
        let shader = include_str!("shader.wgsl");
        for stage in 1..STAGES {
            let before = stage - 1;
            let read = format!(
                "    texels[{stage}] = stage_texel({stage}u, bump_light({before}u, texels[{before}], stage_read_{stage}("
            );
            assert_eq!(shader.matches(&read).count(), 1, "{read}");
            assert_eq!(
                shader
                    .matches(&format!(" + bump_move({before}u, texels[{before}]))));\n"))
                    .count(),
                1,
                "{stage}"
            );
        }
        let texel = "fn stage_texel(index: u32, texel: vec4f) -> vec4f {\n    if FIXED && index >= FIXED_COUNT {\n        return vec4f(1.0);\n    }\n    return texel;\n}\n";
        assert_eq!(shader.matches(texel).count(), 1);
    }

    /// Each mark of the stage facts is in the crate's text one time, and neither holds the text that
    /// the join rewrites in an extension's text.
    #[test]
    fn the_marks_of_the_stage_facts_are_in_the_shader_one_time() {
        let shader = include_str!("shader.wgsl");
        assert_eq!(shader.matches(STAGE_FACTS_BEGIN).count(), 1);
        assert_eq!(shader.matches(STAGE_FACTS_END).count(), 1);
        for mark in [
            STAGE_FACTS_BEGIN,
            STAGE_FACTS_END,
            crate::request::EXTENSION_BEGIN,
            crate::request::EXTENSION_END,
        ] {
            assert!(!mark.contains("draw."), "{mark}");
        }
        let world = world();
        assert_eq!(world.matches(crate::request::EXTENSION_BEGIN).count(), 1);
        assert_eq!(world.matches(crate::request::EXTENSION_END).count(), 1);
    }

    /// A mark that is gone, or there two times, is named with its count; no key gets a text.
    #[test]
    fn a_broken_mark_of_the_stage_facts_is_named() {
        let world = world();
        let no_end = world.replacen(STAGE_FACTS_END, "", 1);
        let refusal = fragment_source(&no_end).unwrap_err();
        assert_eq!((refusal.part.as_str(), refusal.found), ("the end mark of the stage facts", 0));
        let two_begins = world.replacen(STAGE_FACTS_END, &format!("{STAGE_FACTS_END}{STAGE_FACTS_BEGIN}\n"), 1);
        let refusal = fragment_source(&two_begins).unwrap_err();
        assert_eq!(
            (refusal.part.as_str(), refusal.found),
            ("the begin mark of the stage facts", 2)
        );
        assert_eq!(
            refusal.to_string(),
            "the begin mark of the stage facts: 2 in the text, 1 wanted"
        );
        let refusals = stage_rewrite_refusals(&no_end);
        assert_eq!(refusals.len(), kinds().len());
        assert_eq!(
            refusals[0],
            "a plain key: the end mark of the stage facts: 0 in the text, 1 wanted"
        );
    }

    /// The text of an extension or of a mod's file can hold a second copy of each part that the rewrite needs
    /// one time: the rewrite searches those parts in the crate's own text only, so each kind of key still gets
    /// its text, and the copies stay as the mod wrote them. The null: the same text with no boundary line gives
    /// no text for any kind.
    #[test]
    fn a_second_copy_of_a_part_in_the_extensions_text_changes_nothing() {
        let copies = [
            "// STAGE FACTS BEGIN\n",
            "const FIXED: bool = false;\n",
            "const FIXED_COUNT: u32 = 0u;\n",
            "// STAGE FACTS END\n",
            "// EXTENSION TEXT BEGIN: the crate's own text ends here.\n",
        ];
        // The mod's text here is not code that compiles: the rewrite works on the text and does not read WGSL.
        let mod_text: String = copies.concat();
        let own = crate::extension::extension_shaders(None);
        let world = crate::request::world_shader_source(&format!("{own}{mod_text}"), crate::request::TextureTier::A);
        assert_eq!(stage_rewrite_refusals(&world), Vec::<String>::new());
        let source = fragment_source(&world).unwrap();
        for copy in &copies[..copies.len() - 1] {
            assert!(source.contains(copy), "the copy is as the mod wrote it: {copy}");
        }

        // The null: with no boundary line the whole text is searched, and every kind is refused.
        let no_boundary = world.replacen(crate::request::EXTENSION_BEGIN, "", 1);
        let refusals = stage_rewrite_refusals(&no_boundary);
        assert_eq!(refusals.len(), kinds().len(), "{refusals:?}");
        assert!(refusals[0].ends_with("2 in the text, 1 wanted"), "{}", refusals[0]);
    }

    /// The rewrite makes a text for each kind of key on the crate's own text, in both forms of the world
    /// shader.
    #[test]
    fn the_rewrite_makes_a_text_for_each_kind_of_key() {
        let world = world();
        assert_eq!(stage_rewrite_refusals(&world), Vec::<String>::new());
        assert_eq!(
            stage_rewrite_refusals(&world_of(crate::request::TextureTier::C)),
            Vec::<String>::new()
        );
    }

    /// The pixel stages use the texels in their reads (`stage_texels`) and in the calls of the stage step only
    /// (the loops and the written steps of `fs_body` and of `alpha_of_stages`, which names them `read`).
    #[test]
    fn fs_reads_the_texels_only_in_the_reads_and_the_stage_steps() {
        let shader = include_str!("shader.wgsl");
        let function = |name: &str| {
            let start = shader.find(&format!("\nfn {name}(")).expect(name);
            &shader[start..start + shader[start..].find("\n}\n").expect("the end of the function")]
        };
        let text = ["stage_texels", "alpha_of_stages", "fs_body"].map(function).concat();
        let reads: Vec<String> = (0..STAGES).map(|stage| format!("    texels[{stage}] = ")).collect();
        let mut read_lines = 0;
        for line in text.lines().filter(|line| line.contains("texels[") || line.contains("read[")) {
            if reads.iter().any(|read| line.starts_with(read.as_str())) {
                read_lines += 1;
            } else {
                assert!(
                    line.contains("stage_step("),
                    "a use of the texels that is no read and no step: {line}"
                );
            }
        }
        assert_eq!(read_lines, STAGES);
    }

    #[test]
    fn the_tier_c_text_rewrites_too() {
        let world = world_of(crate::request::TextureTier::C);
        assert!(fragment_source(&world).is_ok());
    }

    #[test]
    fn a_key_and_a_pipeline_go_through_the_list() {
        let stage = StageKey {
            scene: true,
            adds: true,
            ..key(2, 5)
        };
        assert_eq!(StageKey::from_words(&stage.words()), Some(stage));
        let own = StageKey {
            flat: true,
            plane: true,
            shade: 1 | 8,
            ..key(2, 5)
        };
        assert_eq!(StageKey::from_words(&own.words()), Some(own));
        // A bit outside SHADE_BITS is not a key of this build.
        let mut words = stage.words();
        words[2] |= 64;
        assert_eq!(StageKey::from_words(&words), None);
        // The add bit is a flag: another value is not a key of this build.
        let mut words = stage.words();
        words[6] = 2;
        assert_eq!(StageKey::from_words(&words), None);
        // A draw with the scene's values has no plane.
        let mut words = stage.words();
        words[8] = 1;
        assert_eq!(StageKey::from_words(&words), None);
        // A line of format 4 (7 facts) is not a key of this build.
        assert_eq!(StageKey::from_words(&stage.words()[2..]), None);
        let pipeline = PipelineKey {
            fvf: 0x152,
            stride: 24,
            topology: 4,
            blend: [1, 5, 6],
            depth: [1, 0, 4],
            cull: 1,
            fill: 3,
            stencil: [0; 7],
            color_write: 7,
            samples: 1,
            target: TARGET_SCENE,
            stages: 0,
            debug: 0,
            past_far: false,
            part: crate::data::DrawPart::Picture,
            glows: false,
        };
        let words = pipeline_words(&pipeline);
        assert_eq!(pipeline_from_words(&words), Some(pipeline));
        let light = PipelineKey { glows: true, ..pipeline };
        assert_eq!(pipeline_from_words(&pipeline_words(&light)), Some(light));
    }

    /// Lines of a list of format 5 written before W632 (the run of 2026-11-24 12:41 in Outlander-test,
    /// numidium-stage-pipelines-5-88e8546d1bca4a32.txt, one line of each of six shade words). The shade
    /// words of its 248 lines are 0, 4, 8, 657, 659, 689, 1024 and 33425: none has the area bit. Format 6
    /// (W20) adds two stages to a key; [`list_words`] gives the same keys in format 6.
    const LIST_LINES_BEFORE_W632: [&str; 6] = [
        "338 36 4 1 5 6 1 0 4 2 3 0 0 0 0 0 0 0 15 1 0 1 0 0 1 1 0 0 0 0 4 2 0 1 4 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
        "338 36 4 1 5 6 1 0 8 2 3 0 0 0 0 0 0 0 7 4 0 1 0 8 1 1 0 0 0 0 4 2 0 1 4 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
        "338 36 4 1 5 6 1 0 4 2 3 0 0 0 0 0 0 0 7 4 0 2 0 657 1 1 0 0 0 1 4 2 0 1 4 2 0 7 2 1 1 1 2 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
        "274 32 4 0 2 1 1 1 4 2 3 0 0 0 0 0 0 0 7 4 0 1 0 689 1 1 0 0 0 0 4 2 0 1 4 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
        "338 36 4 1 5 6 1 0 8 2 3 0 0 0 0 0 0 0 7 4 0 1 0 1024 1 1 0 0 0 0 4 2 0 1 4 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
        "274 32 4 1 5 6 1 0 4 1 3 0 0 0 0 0 0 0 7 4 0 1 0 33425 1 1 0 0 0 1 4 2 0 1 4 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
    ];

    /// The words of a line of [`LIST_LINES_BEFORE_W632`] in format 6: the stages past the six of format 5
    /// are unused, 7 words of 0 each.
    fn list_words(line: &str) -> Vec<u32> {
        let mut words: Vec<u32> = line.split_whitespace().map(|word| word.parse().unwrap()).collect();
        words.extend(std::iter::repeat_n(0, (STAGES - 6) * 7));
        words
    }

    /// The Architect's list ruling for W632 (a): a line written before the area bit reads to
    /// the same pipeline and the same key, with no area read, and writes back the same words: the area
    /// bit needs no new format.
    #[test]
    fn a_list_line_from_before_the_area_bit_reads_as_before() {
        for line in LIST_LINES_BEFORE_W632 {
            let words = list_words(line);
            assert_eq!(words.len(), 21 + KEY_WORDS, "{line}");
            let pipeline = pipeline_from_words(&words[..21]).expect(line);
            let key = StageKey::from_words(&words[21..]).expect(line);
            assert_eq!(key.shade as u32 & crate::AREA_READ_BIT, 0, "{line}");
            // The old list wrote 0 in the place of the target (`StageShaders::save`).
            let mut again = pipeline_words(&pipeline);
            again.extend(key.words());
            assert_eq!(again, words, "{line}");
        }
    }

    /// (b): a key with the area bit writes its words and reads back equal, and the bit is a fact of the
    /// key: it splits a key from the same key without it. (c): a build without the bit (the shade
    /// bits before W632) drops a line with it, and only such lines.
    #[test]
    fn the_area_bit_goes_through_the_list() {
        let mut data = DrawData::zeroed();
        data.counts[3] = 1 | 128 | crate::AREA_READ_BIT;
        let with = StageKey::of(&data).unwrap();
        assert_eq!(with.shade as u32, 1 | 128 | crate::AREA_READ_BIT);
        assert_eq!(StageKey::from_words(&with.words()), Some(with));
        data.counts[3] = 1 | 128;
        assert_ne!(StageKey::of(&data), Some(with));
        let before = SHADE_BITS & !crate::AREA_READ_BIT;
        assert_eq!(shade_of(with.words()[2], before), None);
        for line in LIST_LINES_BEFORE_W632 {
            let shade = list_words(line)[23];
            assert_eq!(shade_of(shade, before), shade_of(shade, SHADE_BITS), "{line}");
            assert!(shade_of(shade, before).is_some(), "{line}");
        }
    }

    /// The list is named by the install's folder and the format (W640 part 1): two spellings of one folder give
    /// one file, two folders two files, and the format is in the name.
    #[test]
    fn the_list_is_named_by_the_install_and_the_format() {
        let one = install_text(std::path::Path::new(r"D:\Modlists\Outlander-test\Stock Game Folder"));
        assert_eq!(one, r"d:\modlists\outlander-test\stock game folder");
        let spellings = [
            r"d:\modlists\outlander-test\stock game folder\",
            "D:/Modlists/Outlander-test/Stock Game Folder",
            "D:/Modlists/Outlander-test/Stock Game Folder/",
        ];
        for spelling in spellings {
            assert_eq!(install_text(std::path::Path::new(spelling)), one, "{spelling}");
        }
        let other = install_text(std::path::Path::new(r"D:\GOG\Morrowind\Morrowind"));
        assert_ne!(list_name(&one), list_name(&other));
        // The FNV-1a hash of the text: a new toolchain keeps the name.
        assert_eq!(
            list_name(""),
            format!("numidium-stage-pipelines-{LIST_FORMAT}-cbf29ce484222325.txt")
        );
        assert!(list_name(&one).starts_with(&format!("numidium-stage-pipelines-{LIST_FORMAT}-")));
    }

    /// A file of a test's list in the temporary folder, apart for each process and test.
    fn test_list(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("nirender-stage-list-{}-{name}.txt", std::process::id()))
    }

    /// Stage shaders whose list is `path`, with one made pipeline that the list keeps.
    fn writer_of(world_source: &str, path: &std::path::Path) -> StageShaders {
        let mut shaders = StageShaders::new(true, world_source);
        shaders.list = Some(path.to_path_buf());
        shaders.drawn.insert((pipeline_key(0, 0), Some(key(1, 0))), 0);
        shaders.changed = true;
        shaders
    }

    /// A list that another world text wrote is read, and its keys go to the thread (W640 part 1). The null: the
    /// list's world hash is not this text's.
    #[test]
    fn a_list_of_another_world_text_is_read_and_sent() {
        let path = test_list("another-text");
        writer_of(&world(), &path).save();
        let other_text = format!("{}\n// an update\n", world());
        let (mut shaders, job_receiver) = live_shaders_of(&other_text);
        assert_ne!(shaders.world_hash, text_hash(&world()));
        shaders.list = Some(path.clone());
        shaders.load_list();
        assert_eq!(shaders.queued.len(), 1);
        shaders.send_queued();
        let jobs: Vec<Job> = job_receiver.try_iter().collect();
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            PipelineKey {
                stages: 0,
                ..jobs[0].key
            },
            pipeline_key(0, 0)
        );
        assert_eq!(shaders.keys[jobs[0].key.stages as usize], key(1, 0));
        assert_eq!(shaders.from_list, 1);
        std::fs::remove_file(&path).unwrap();
    }

    /// A list of another format of the lines is not read; a format whose number starts with this one's is another.
    #[test]
    fn a_list_of_another_format_is_not_read() {
        let path = test_list("another-format");
        writer_of(&world(), &path).save();
        let written = std::fs::read_to_string(&path).unwrap();
        let this_format = format!("{LIST_HEADER} {LIST_FORMAT} ");
        assert!(written.starts_with(&this_format));
        for other in [
            format!("{LIST_HEADER} {} ", LIST_FORMAT - 1),
            format!("{LIST_HEADER} {LIST_FORMAT}0 "),
        ] {
            std::fs::write(&path, written.replacen(&this_format, &other, 1)).unwrap();
            let mut shaders = StageShaders::new(true, &world());
            shaders.list = Some(path.clone());
            shaders.load_list();
            assert!(shaders.queued.is_empty(), "{other}");
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// The list keeps the age of each line: the pipelines that the session drew come first with the age 0, in the
    /// order of their first draws, the others get one session older, and one past [`KEPT_AGE`] goes. A second save
    /// of the same session changes no age. The recent lines go to the thread first, and they alone hold a load.
    #[test]
    fn the_list_keeps_the_age_of_each_pipeline() {
        let path = test_list("ages");
        let entry = |fvf: u32| {
            (
                PipelineKey {
                    fvf,
                    ..pipeline_key(0, 0)
                },
                Some(key(1, 0)),
            )
        };
        let line = |fvf: u32, age: u32| format!("{age} {}", listed_line(&entry(fvf)));
        let written = [
            line(1, 0),
            line(2, RECENT_AGE),
            line(3, RECENT_AGE + 1),
            line(4, KEPT_AGE - 1),
            line(5, KEPT_AGE),
        ];
        let header = format!("{LIST_HEADER} {LIST_FORMAT} {:016x}", text_hash(&world()));
        std::fs::write(&path, format!("{header}\n{}\n", written.join("\n"))).unwrap();

        let (mut shaders, _jobs) = live_shaders();
        shaders.list = Some(path.clone());
        shaders.load_list();
        assert_eq!(shaders.queued, [entry(1), entry(2)]);
        assert_eq!(shaders.queued_older, [entry(3), entry(4), entry(5)]);
        assert_eq!(shaders.readiness().list_jobs, 2);
        shaders.send_queued();
        assert_eq!(shaders.list_pending.len(), LIST_BATCH);
        assert_eq!(shaders.readiness().list_jobs, 2, "the older ones in the thread do not count");

        let id = shaders.intern(key(1, 0));
        for fvf in [9, 3, 9] {
            shaders.note_drawn(PipelineKey {
                fvf,
                ..pipeline_key(id, 0)
            });
        }
        let after = [line(9, 0), line(3, 0), line(1, 1), line(2, RECENT_AGE + 1), line(4, KEPT_AGE)];
        for _ in 0..2 {
            shaders.changed = true;
            shaders.save();
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(text.lines().skip(1).collect::<Vec<_>>(), after);
        }
        shaders.list = None;
        std::fs::remove_file(&path).unwrap();
    }

    /// A switch of the world text (W317) writes the old text's keys to the install's one list, and the new text's
    /// start reads them from it: the list's path does not depend on the text.
    #[test]
    fn a_switch_of_the_world_text_keeps_the_list() {
        let path = test_list("switch");
        let old = writer_of(&world(), &path);
        let switched_text = format!("{}\n// switched\n", world());
        // The old value drops in `switched` and its drop writes the list.
        let mut switched = old.switched(&switched_text);
        assert!(path.is_file());
        switched.list = Some(path.clone());
        switched.load_list();
        assert_eq!(switched.queued.len(), 1);
        assert_eq!(switched.queued[0], (pipeline_key(0, 0), Some(key(1, 0))));
        switched.list = None;
        std::fs::remove_file(&path).unwrap();
    }

    /// A key of the list whose text the rewrite refuses counts as the list's, apart from a key of first use; a
    /// key of the list whose pipeline fails on the thread too.
    #[test]
    fn a_list_key_that_this_text_cannot_make_is_counted_as_the_lists() {
        let broken = world().replacen(STAGE_FACTS_END, "", 1);
        let (mut shaders, _jobs) = live_shaders_of(&broken);
        shaders.queued.push_back((pipeline_key(0, 0), Some(key(1, 0))));
        shaders.queued.push_back((
            PipelineKey {
                cull: 2,
                ..pipeline_key(0, 0)
            },
            Some(key(1, 0)),
        ));
        shaders.send_queued();
        assert_eq!((shaders.list_refused, shaders.list_failed, shaders.from_list), (2, 0, 0));
        assert!(shaders.report().contains(
            "(0 sent from the list, 2 of the list refused by the rewrite, 0 of the list failed, 0 of the list left out"
        ));
        assert_eq!(shaders.draws_refused, 0, "no draw yet");
    }

    #[test]
    fn unused_stages_do_not_split_a_key() {
        let mut a = DrawData::zeroed();
        a.counts[1] = 1;
        a.stages[0].color = [4, 2, 0, 1];
        let mut b = a;
        b.stages[3].color = [7, 2, 1, 0];
        assert_eq!(StageKey::of(&a), StageKey::of(&b));
    }

    fn pipeline_key(stages: u32, debug: u32) -> PipelineKey {
        PipelineKey {
            fvf: 0x152,
            stride: 24,
            topology: 4,
            blend: [1, 5, 6],
            depth: [1, 0, 4],
            cull: 1,
            fill: 3,
            stencil: [0; 7],
            color_write: 7,
            samples: 1,
            target: TARGET_SCENE,
            stages,
            debug,
            past_far: false,
            part: crate::data::DrawPart::Picture,
            glows: false,
        }
    }

    /// The list keeps no variant: a key of a variant reads back from its words as the key of
    /// normal play.
    #[test]
    fn the_list_words_keep_no_variant() {
        let words = pipeline_words(&pipeline_key(0, view_id::LIGHTS));
        assert_eq!(pipeline_from_words(&words), Some(pipeline_key(0, 0)));
    }

    /// A stage module is kept by its stage key and its variant: the first pipeline of a variant
    /// sends the variant's text, though the thread has the module of normal play of that key.
    #[test]
    fn a_stage_module_is_kept_by_its_key_and_its_variant() {
        let mut shaders = StageShaders::new(true, &world());
        let (jobs, received) = mpsc::channel();
        shaders.jobs = Some(jobs);
        let id = shaders.intern(key(1, 0));
        shaders.set_variant(view_id::LIGHTS);
        assert!(shaders.send(pipeline_key(id, 0)));
        assert!(shaders.send(pipeline_key(id, view_id::LIGHTS)));
        assert!(shaders.send(PipelineKey {
            cull: 2,
            ..pipeline_key(id, view_id::LIGHTS)
        }));
        let texts: Vec<Option<String>> = received.try_iter().map(|job| job.source).collect();
        assert_eq!(texts.len(), 3);
        let normal = texts[0].as_deref().expect("the text of normal play");
        let variant = texts[1].as_deref().expect("the text of the variant");
        assert!(normal.contains("const DEBUG_VIEW: u32 = 0u;"));
        assert!(variant.contains("const DEBUG_VIEW: u32 = 1u;"));
        crate::assert_wgsl("stage shader of a variant", variant);
        // The second pipeline of the variant takes the module that the thread has.
        assert_eq!(texts[2], None);
    }

    /// A key whose rewrite fails is named with the part that refused, and its draws count as draws after a
    /// failed rewrite. A live session has no fault of a replay for it; the same counts in a replay are a fault,
    /// in one line with the key and each count.
    #[test]
    fn a_failed_rewrite_is_counted_with_its_key_and_its_draws() {
        // A world text with no end mark of the stage facts: no key gets a text.
        let broken = world().replacen(STAGE_FACTS_END, "", 1);
        let mut shaders = StageShaders::new(true, &broken);
        let (jobs, _received) = mpsc::channel();
        shaders.jobs = Some(jobs);
        shaders.sync = false;
        let id = shaders.intern(key(1, 0));
        let pipeline = pipeline_key(id, 0);
        // As `pipeline` does for a key whose send fails, and then for each of its draws.
        assert!(!shaders.send(pipeline));
        shaders.note_failed_pipeline(pipeline);
        shaders.count_uber_draw(&pipeline);
        shaders.count_uber_draw(&pipeline);
        // A second pipeline of the same key adds no second line and no second key.
        let other = PipelineKey { cull: 2, ..pipeline };
        assert!(!shaders.send(other));
        shaders.note_failed_pipeline(other);
        shaders.count_uber_draw(&other);

        let refusal = "the end mark of the stage facts: 0 in the text, 1 wanted";
        assert_eq!(shaders.refused.iter().collect::<Vec<_>>(), [(&id, &refusal.to_string())]);
        assert!(shaders.failed_pipelines.is_empty());
        assert_eq!(
            (shaders.draws_refused, shaders.draws_failed, shaders.draws_not_made),
            (3, 0, 0)
        );
        let counts = format!(
            "1 rewrites failed (stage key {id}: {refusal}); 0 pipelines failed; draws on the uber-shader with a stage key: 3 after a failed rewrite, 0 after a failed pipeline, 0 with a pipeline not made; 0 draws past the cap, 0 draws with no key"
        );
        assert!(shaders.report().ends_with(&counts), "{}", shaders.report());
        assert_eq!(shaders.replay_fault(), None, "a live session has no fault of a replay");

        shaders.sync = true;
        let fault = shaders.replay_fault().expect("a replay with a failed rewrite");
        assert_eq!(
            fault,
            format!(
                "stage shaders: a fault of the replay: 1 rewrites failed (stage key {id}: {refusal}); 0 pipelines failed; the uber-shader drew 3 draws that have a stage key (3 after a failed rewrite, 0 after a failed pipeline, 0 with a pipeline not made); 0 draws past the cap of {MAX_KEYS} keys"
            )
        );
    }

    /// A pipeline that the thread could not make is a failed pipeline, apart from a failed rewrite; a draw of
    /// a key that waits for the thread is a draw with a pipeline not made. A replay with no failure and no such
    /// draw has no fault, and a draw past the cap is one.
    #[test]
    fn a_failed_pipeline_and_a_pipeline_not_made_are_counted_apart() {
        let mut shaders = StageShaders::new(true, &world());
        let (jobs, _received) = mpsc::channel();
        shaders.jobs = Some(jobs);
        let (done_sender, done) = mpsc::channel();
        shaders.done = Some(done);
        shaders.sync = false;
        let id = shaders.intern(key(1, 0));
        let pipeline = pipeline_key(id, 0);
        assert!(shaders.send(pipeline));
        shaders.count_uber_draw(&pipeline);
        done_sender
            .send(Done {
                key: pipeline,
                pipeline: None,
            })
            .unwrap();
        let mut pipelines = rustc_hash::FxHashMap::default();
        shaders.receive(&mut pipelines);
        shaders.count_uber_draw(&pipeline);

        assert!(shaders.refused.is_empty());
        assert_eq!(shaders.failed_pipelines.iter().collect::<Vec<_>>(), [&id]);
        assert_eq!(
            (shaders.draws_refused, shaders.draws_failed, shaders.draws_not_made),
            (0, 1, 1)
        );
        assert!(shaders
            .report()
            .contains(&format!("0 rewrites failed; 1 pipelines failed (stage keys {id}); ")));
        assert!(shaders.report().contains("(made on a thread, with no list: a cold start)"));
        assert_eq!(shaders.replay_fault(), None);
        shaders.sync = true;
        assert!(shaders.replay_fault().unwrap().contains("1 pipelines failed (stage keys 1)"));

        let mut clean = StageShaders::new(true, &world());
        assert_eq!(clean.replay_fault(), None);
        assert!(clean.report().contains("(made at the first use)"));
        clean.past_cap = 3;
        let fault = clean.replay_fault().expect("a replay past the cap");
        assert!(fault.ends_with("3 draws past the cap of 256 keys"), "{fault}");
    }

    /// A change of the variant drops what the stage shaders keep of the old one, and a job of
    /// the old variant that comes back later is discarded.
    #[test]
    fn a_change_of_the_variant_drops_the_old_one() {
        let mut shaders = StageShaders::new(true, &world());
        let (jobs, _received) = mpsc::channel();
        shaders.jobs = Some(jobs);
        let (done_sender, done) = mpsc::channel();
        shaders.done = Some(done);
        shaders.sync = false;
        let id = shaders.intern(key(1, 0));
        let lights = pipeline_key(id, view_id::LIGHTS);
        let layers = pipeline_key(id, view_id::SHADOW_LAYERS);

        shaders.set_variant(view_id::LIGHTS);
        assert!(shaders.send(lights));
        shaders.failed.insert(PipelineKey { cull: 2, ..lights });
        shaders.set_variant(view_id::SHADOW_LAYERS);
        assert!(shaders.pending.is_empty() && shaders.failed.is_empty() && shaders.sent_modules.is_empty());
        assert_eq!(shaders.world_text(view_id::LIGHTS), None);
        assert!(shaders.world_text(view_id::SHADOW_LAYERS).is_some());

        // The job of the dropped variant fails late: it is not a failed pipeline of the session.
        // A failed job of the variant of the frames is.
        done_sender
            .send(Done {
                key: lights,
                pipeline: None,
            })
            .unwrap();
        done_sender
            .send(Done {
                key: layers,
                pipeline: None,
            })
            .unwrap();
        let mut pipelines = rustc_hash::FxHashMap::default();
        shaders.receive(&mut pipelines);
        assert!(!shaders.failed.contains(&lights));
        assert!(shaders.failed.contains(&layers));
        assert_eq!(shaders.failed_pipelines.iter().collect::<Vec<_>>(), [&id]);

        shaders.set_variant(0);
        assert!(shaders.failed.is_empty());
        assert_eq!(shaders.world_text(view_id::SHADOW_LAYERS), None);
    }

    /// A change of the key's layout breaks the words of the list: each key of the uber set must come back from its
    /// words, with the frame's samples of a multisampled frame and of a frame with one sample.
    #[test]
    fn each_key_of_the_uber_set_comes_back_from_its_words() {
        for frame_samples in [4, 1] {
            for key in UBER_SET {
                let samples = if key.samples == FRAME_SAMPLES {
                    frame_samples
                } else {
                    key.samples
                };
                let key = PipelineKey { samples, ..key };
                let words = pipeline_words(&key);
                assert_eq!(pipeline_from_words(&words), Some(key));
            }
        }
    }

    /// A shaders of a live session with a channel of its own in place of the thread.
    fn live_shaders() -> (StageShaders, mpsc::Receiver<Job>) {
        live_shaders_of(&world())
    }

    /// [`live_shaders`] of the world text `world_source`.
    fn live_shaders_of(world_source: &str) -> (StageShaders, mpsc::Receiver<Job>) {
        let mut shaders = StageShaders::new(true, world_source);
        let (jobs, job_receiver) = mpsc::channel::<Job>();
        shaders.jobs = Some(jobs);
        shaders.sync = false;
        (shaders, job_receiver)
    }

    #[test]
    fn the_uber_set_goes_to_the_thread_in_its_order_with_the_module_first() {
        let (mut shaders, job_receiver) = live_shaders();
        shaders.warm_uber(4);
        let jobs: Vec<Job> = job_receiver.try_iter().collect();
        assert_eq!(jobs.len(), UBER_SET.len());
        assert_eq!(jobs[0].source.as_deref(), Some(shaders.world_source.as_str()));
        assert!(jobs[1..].iter().all(|job| job.source.is_none()));
        for (job, key) in jobs.iter().zip(UBER_SET) {
            let samples = if key.samples == FRAME_SAMPLES { 4 } else { key.samples };
            assert_eq!(job.key, PipelineKey { samples, ..key });
            assert_eq!((job.key.stages, job.key.debug), (0, 0));
        }
        assert_eq!(shaders.pending.len(), UBER_SET.len());
        assert!(shaders.sent_modules.contains(&(0, 0)));
    }

    #[test]
    fn with_a_list_the_uber_set_is_not_sent() {
        let (mut shaders, job_receiver) = live_shaders();
        shaders.queued.push_back((UBER_SET[0], Some(key(1, 0))));
        shaders.warm_uber(4);
        assert_eq!(job_receiver.try_iter().count(), 0);
        assert!(shaders.uber_set.is_empty() && shaders.pending.is_empty());
        assert_eq!(shaders.queued.len(), 1, "the stage key waits for `send_queued`");
    }

    /// B12: the list keeps a pipeline of the uber-shader as a line of its own (the stage part 0) next to a
    /// stage key's (the stage part 1 and the key's words); a start sends the list's pipelines of the
    /// uber-shader at once, ahead of its stage keys and with the world text as their module, and no seed.
    /// The null: a line with another stage part, or with a stage part of the uber-shader and more words,
    /// is not read.
    #[test]
    fn the_list_keeps_the_uber_shaders_pipelines_and_sends_them_first() {
        let uber = PipelineKey {
            samples: 4,
            ..UBER_SET[3]
        };
        let stage = (pipeline_key(0, 0), Some(key(1, 0)));
        let uber_line = listed_line(&(uber, None));
        assert!(
            uber_line.ends_with(" 0") && uber_line.split_whitespace().count() == 22,
            "{uber_line}"
        );
        assert_eq!(listed_from_line(&uber_line), Some((uber, None)));
        let stage_line = listed_line(&stage);
        assert_eq!(stage_line.split_whitespace().count(), 22 + KEY_WORDS);
        assert_eq!(listed_from_line(&stage_line), Some(stage));
        let other_part = format!("{} 2", uber_line.strip_suffix(" 0").unwrap());
        for bad in [format!("{uber_line} 0"), other_part] {
            assert_eq!(listed_from_line(&bad), None, "{bad}");
        }
        // A line of format 6: the stage key's words straight after the pipeline's.
        let old_line = stage_line.replacen(&format!(" {STAGE_TEXT} "), " ", 1);
        assert_eq!(old_line.split_whitespace().count(), 21 + KEY_WORDS);
        assert_eq!(listed_from_line(&old_line), None);

        let path = test_list("uber");
        let mut writer = StageShaders::new(true, &world());
        writer.list = Some(path.clone());
        writer.note_uber_made(uber);
        writer.drawn.insert(stage, 1);
        assert!(writer.changed);
        drop(writer);
        let (mut shaders, job_receiver) = live_shaders();
        shaders.list = Some(path.clone());
        shaders.load_list();
        assert_eq!(shaders.queued.len(), 2);
        shaders.warm_uber(1);
        let jobs: Vec<Job> = job_receiver.try_iter().collect();
        assert_eq!(jobs.len(), 1, "the list's one pipeline of the uber-shader, and no seed");
        assert_eq!((jobs[0].key, jobs[0].module), (uber, (GENERAL_TEXT, 0)));
        assert_eq!(jobs[0].source.as_deref(), Some(shaders.world_source.as_str()));
        assert_eq!(shaders.uber_set, [uber]);
        assert_eq!(shaders.queued, [stage]);
        assert_eq!(shaders.queued_older.len(), UBER_SET.len(), "the seed waits behind the list");
        shaders.list = None;
        std::fs::remove_file(&path).unwrap();
    }

    /// B12: a pipeline of the uber-shader that the frame thread made for a draw goes to the list; one that the
    /// thread could not make, one of a variant, one with a stage key and one of a session with no list do not.
    #[test]
    fn a_made_pipeline_of_the_uber_shader_goes_to_the_list() {
        let (mut shaders, _job_receiver) = live_shaders();
        shaders.list = Some(test_list("uber-made"));
        let (done_sender, done) = mpsc::channel::<Done>();
        shaders.done = Some(done);
        shaders.warm_uber(4);
        let first = shaders.uber_set[0];
        shaders.changed = false;
        // A failed one does not.
        done_sender
            .send(Done {
                key: first,
                pipeline: None,
            })
            .unwrap();
        let mut pipelines = rustc_hash::FxHashMap::default();
        shaders.receive(&mut pipelines);
        assert!(shaders.drawn.is_empty() && !shaders.changed);
        let frame = PipelineKey { fvf: 2, ..first };
        shaders.note_uber_made(frame);
        shaders.note_uber_made(PipelineKey {
            debug: view_id::LIGHTS,
            ..first
        });
        shaders.note_uber_made(PipelineKey { stages: 1, ..first });
        assert_eq!(shaders.drawn.keys().copied().collect::<Vec<_>>(), [(frame, None)]);
        assert!(shaders.changed);
        shaders.list = None;
        shaders.changed = false;
        shaders.note_uber_made(PipelineKey { fvf: 3, ..first });
        assert!(!shaders.changed, "no list, nothing to keep");
    }

    #[test]
    fn with_one_sample_a_key_of_the_frame_and_a_key_of_a_texture_stay_apart() {
        let (mut shaders, job_receiver) = live_shaders();
        shaders.warm_uber(1);
        let keys: Vec<PipelineKey> = job_receiver.try_iter().map(|job| job.key).collect();
        let resolved: HashSet<PipelineKey> = UBER_SET.iter().map(|key| PipelineKey { samples: 1, ..*key }).collect();
        assert_eq!(keys.len(), resolved.len());
        assert_eq!(keys.iter().copied().collect::<HashSet<_>>(), resolved);
        assert!(keys.iter().all(|key| key.samples == 1));
        // The two targets have their own formats (`Renderer::pass_format`), so a key of the frame
        // and a key of a texture with equal states are two pipelines.
        assert!(keys.iter().any(|key| key.target == TARGET_SCENE));
        assert!(keys.iter().any(|key| key.target == TARGET_TEXTURE));
    }

    #[test]
    fn a_key_of_the_set_drawn_before_the_thread_gives_it_back_counts_late_once() {
        let (mut shaders, _job_receiver) = live_shaders();
        shaders.warm_uber(4);
        let first = shaders.uber_set[0];
        let outside = PipelineKey { fvf: 2, ..first };
        assert!(shaders.uber_pipeline(outside).is_none());
        assert!(shaders.uber_pipeline(first).is_none());
        assert!(shaders.uber_pipeline(first).is_none());
        assert_eq!((shaders.uber_ahead, shaders.uber_late), (0, 1));

        // The thread's late copy is dropped: the frame made the key.
        let (done_sender, done) = mpsc::channel::<Done>();
        shaders.done = Some(done);
        done_sender
            .send(Done {
                key: first,
                pipeline: None,
            })
            .unwrap();
        let mut pipelines = rustc_hash::FxHashMap::default();
        shaders.receive(&mut pipelines);
        assert!(!shaders.pending.contains(&first));
        assert!(shaders.uber_ready.is_empty());
        assert!(pipelines.is_empty());
        assert!(shaders.drawn.is_empty(), "the list keeps no pipeline that failed");

        let report = shaders.uber_set_report();
        assert!(
            report.starts_with(&format!(
                "uber set: {} keys sent, 0 made before their first draw, 1 drawn first on the frame thread, {} not drawn: 2 3 ",
                UBER_SET.len(),
                UBER_SET.len() - 1
            )),
            "{report}"
        );
    }

    /// Each kind of key makes its pipeline with its constants through the renderer's maker: naga
    /// checks the values of the overrides only when a pipeline is made. The null: a constant that the
    /// module does not declare fails the pipeline. Needs a GPU:
    /// `cargo test -- --ignored one_pipeline_for_each_kind --test-threads=1` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn one_pipeline_for_each_kind_of_key() {
        let (renderer, _) = crate::Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        let world = renderer.stage_shaders.world_source.clone();
        let pipeline = PipelineKey {
            samples: 1,
            stages: 1,
            ..UBER_SET[0]
        };
        // One module for every kind, as the stage shaders make it.
        let source = fragment_source(&world).unwrap();
        let module = renderer.maker.module("stage shaders", &source).expect("the module");
        for (kind, key) in kinds() {
            assert!(renderer.maker.make(pipeline, &module, &key.constants()).is_some(), "{kind}");
        }
        assert!(renderer.maker.make(pipeline, &module, &[("FIXED_GONE", 1.0)]).is_none());
    }

    /// The null of the constants (the Architect's section 6.5): pictures cannot tell "the
    /// constants are in effect" from "`FIXED` is false everywhere". A pipeline whose constant
    /// differs from the draw's record on purpose writes the constant's value into its one pixel;
    /// the same module with no constant given, and the general text, write the record's. The text
    /// is the crate's stage facts' block, as the general text and as a stage module has it
    /// ([`stage_facts_as_overrides`]), and the crate's own functions of a fact, of the stage count
    /// and of the stage codes (W530 step 2), over a record with those fields. Needs a GPU:
    /// `cargo test -- --ignored a_constant_in_effect` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_constant_in_effect_shows_in_the_pixel_and_no_constant_shows_the_record() {
        use crate::objects::{Create, CreateView};
        let shader = include_str!("shader.wgsl");
        let block = &shader[shader.find(STAGE_FACTS_BEGIN).unwrap()..];
        let block = &block[..block.find(STAGE_FACTS_END).unwrap() + STAGE_FACTS_END.len()];
        let function = |head: &str| {
            let function = &shader[shader.find(head).unwrap_or_else(|| panic!("{head}"))..];
            function[..function.find("\n}\n").unwrap() + 3].to_string()
        };
        let functions: String = [
            "fn draw_alpha_test() -> u32 {",
            "fn stage_count() -> u32 {",
            "fn stage_codes(word: u32) -> vec4u {",
            "fn stage_record(index: u32) -> u32 {",
            "fn stage_place(index: u32) -> u32 {",
            "fn stage_color(index: u32) -> vec4u {",
            "fn stage_alpha(index: u32) -> vec3u {",
        ]
        .map(function)
        .concat();
        // The pixel holds four values in the bytes of its red: the alpha test, the stage count,
        // argument 0 of the colour of stage 2, and argument 1 of the alpha of stage 4. Its green
        // holds argument 0 of the colour and argument 1 of the alpha of the last stage (W20),
        // which is in the overflow record.
        let general = format!(
            "struct Stage {{ color: vec4u, alpha: vec4u, slots: vec4u }}\n\
             struct Draw {{ more: vec4u, counts: vec4u, stages: array<Stage, RECORD_STAGES> }}\n\
             const RECORD_STAGES: u32 = {RECORD_STAGES}u;\n\
             @group(0) @binding(0) var<storage, read> draws: array<Draw>;\n\
             var<private> record: u32;\n\
             {block}{functions}\
             @vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {{\n\
             \x20   let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;\n\
             \x20   return vec4f(corner, 0.0, 1.0);\n\
             }}\n\
             @fragment fn fs() -> @location(0) vec4u {{\n\
             \x20   let last = {last}u;\n\
             \x20   return vec4u(draw_alpha_test() | (stage_count() << 8u) | (stage_color(2u).w << 16u) | (stage_alpha(4u).y << 24u), stage_color(last).w | (stage_alpha(last).y << 8u), 0u, 1u);\n\
             }}\n",
            last = STAGES - 1
        );
        let stage = stage_facts_as_overrides(&general).unwrap();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        // The record and its overflow record after it. A stage is 12 words: the colour, the alpha
        // and the slots. The record: the alpha test 3, the count 1, argument 0 of the colour of
        // stage 2 is 9, argument 1 of the alpha of stage 4 is 11. The key's constants say 5, 6, 13
        // and 17.
        const RECORD_WORDS: usize = 8 + 12 * RECORD_STAGES;
        let stage_word = |stage: usize| {
            if stage < RECORD_STAGES {
                8 + stage * 12
            } else {
                RECORD_WORDS + 8 + (stage - RECORD_STAGES) * 12
            }
        };
        let mut words = vec![0u32; 2 * RECORD_WORDS];
        words[2] = 3;
        words[5] = 1;
        words[stage_word(2) + 3] = 9;
        words[stage_word(4) + 4 + 1] = 11;
        // The overflow record is the next: slots.w of stage 0.
        words[stage_word(0) + 8 + 3] = 1;
        // The last stage: argument 0 of its colour is 29, argument 1 of its alpha 31. The key says
        // 19 and 23.
        words[stage_word(STAGES - 1) + 3] = 29;
        words[stage_word(STAGES - 1) + 4 + 1] = 31;
        let record = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("the record"),
            contents: bytemuck::cast_slice(&words),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let target = device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("one pixel"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg32Uint,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let read = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("the pixel"),
            size: wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let pixel = |source: &str, constants: &[(&str, f64)]| -> [u32; 2] {
            let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("the null"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("the null"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::TextureFormat::Rg32Uint.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("the null"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: record.as_entire_binding(),
                }],
            });
            let view = target.counted_view(&Default::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("the null"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([encoder.finish()]);
            read.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let mapped = read.slice(..).get_mapped_range().expect("the pixel");
            let words = bytemuck::cast_slice::<u8, u32>(&mapped[..8]);
            let value = [words[0], words[1]];
            drop(mapped);
            read.unmap();
            value
        };

        let mut key = StageKey {
            alpha_test: 5,
            count: STAGES as u8,
            ..key(1, 0)
        };
        key.color[2][3] = 13;
        key.alpha[4][1] = 17;
        key.color[STAGES - 1][3] = 19;
        key.alpha[STAGES - 1][1] = 23;
        let of_key = [5 | ((STAGES as u32) << 8) | (13 << 16) | (17 << 24), 19 | (23 << 8)];
        let of_record = [3 | (1 << 8) | (9 << 16) | (11 << 24), 29 | (31 << 8)];
        assert_eq!(pixel(&stage, &key.constants()), of_key, "the constants");
        assert_eq!(pixel(&stage, &[]), of_record, "no constant: the record");
        assert_eq!(pixel(&general, &[]), of_record, "the general text: the record");
    }

    /// A job that the list sent is the list's until the thread gives it back.
    #[test]
    fn a_job_of_the_list_is_the_lists_until_the_thread_gives_it_back() {
        let mut shaders = StageShaders::new(true, &world());
        let (jobs, _jobs_received) = mpsc::channel();
        shaders.jobs = Some(jobs);
        let (done_sender, done) = mpsc::channel();
        shaders.done = Some(done);
        shaders.sync = false;
        shaders.queued.push_back((pipeline_key(0, 0), Some(key(1, 0))));
        shaders.send_queued();
        assert_eq!(shaders.list_left(), (0, 1));
        let sent = *shaders.list_pending.keys().next().expect("the list's job");
        done_sender
            .send(Done {
                key: sent,
                pipeline: None,
            })
            .unwrap();
        shaders.receive(&mut rustc_hash::FxHashMap::default());
        assert_eq!(shaders.list_left(), (0, 0));
        // The report counts it as the list's failure (W640 part 1).
        assert_eq!((shaders.list_failed, shaders.list_refused), (1, 0));
    }

    /// The readiness of W640 part 3: the list's pipelines not sent and those sent and not given back,
    /// down to 0 when the thread gave back the last one. A key of first use adds nothing to it.
    #[test]
    fn the_readiness_counts_the_lists_pipelines_until_the_last_comes_back() {
        let (mut shaders, job_receiver) = live_shaders();
        let (done_sender, done) = mpsc::channel();
        shaders.done = Some(done);
        for cull in 1..=5 {
            shaders.queued.push_back((
                PipelineKey {
                    cull,
                    ..pipeline_key(0, 0)
                },
                Some(key(1, 0)),
            ));
        }
        assert_eq!(shaders.readiness(), crate::HostReadiness { list_jobs: 5 });
        shaders.send_queued();
        assert_eq!(shaders.list_left(), (1, LIST_BATCH));
        assert_eq!(shaders.readiness().list_jobs, 5);
        let jobs: Vec<Job> = job_receiver.try_iter().collect();

        let give_back = |key: PipelineKey| done_sender.send(Done { key, pipeline: None }).unwrap();
        jobs.iter().for_each(|job| give_back(job.key));
        shaders.receive(&mut rustc_hash::FxHashMap::default());
        // The receive sent the last one.
        assert_eq!(shaders.readiness().list_jobs, 1);
        let last: Vec<Job> = job_receiver.try_iter().collect();
        assert_eq!(last.len(), 1);
        give_back(last[0].key);
        shaders.receive(&mut rustc_hash::FxHashMap::default());
        assert_eq!(shaders.readiness(), crate::HostReadiness::default());

        // A key of first use is no job of the list.
        let id = shaders.intern(key(2, 0));
        assert!(shaders.send(pipeline_key(id, 0)));
        assert_eq!(shaders.readiness().list_jobs, 0);
    }
}
