//! The material of a draw as a record of facts, for the retained pipeline.
//!
//! The record has the values of the properties of the shape (texturing with its maps, alpha,
//! material, vertex colour, z-buffer, stencil, fog, wireframe, shade, dither, specular) and
//! of its dynamic effects (the environment map, the fog map, the counts of projected lights
//! and shadows). The helper derives the state of the draw from these facts.
//!
//! A record goes out once for each distinct content (a hash of the words). The texture of a
//! map is the device texture that the texture manager gives for it, the same handle that
//! the state packet has.

use core::mem::transmute;

use crate::ptr_hash::{HashMap, HashSet};

use crate::checked::Open;
use crate::engine;
use crate::gen::layouts;
use crate::gen::layouts::{
    NiAlphaProperty as AP, NiDX8Renderer as R, NiDynamicEffectState as DES, NiDynamicEffectState_InternalList as LIST,
    NiPropertyState as PS, NiStencilProperty as SP, NiTexturingProperty as NTP, NiTexturingProperty_BumpMap as BUMP,
    NiTexturingProperty_Map as MAP, NiVertexColorProperty as VC, NiZBufferProperty as ZP,
};
use crate::main_thread::{MainCell, MainThread};
use crate::mem::rd;

/// The number of words of a record, and the bits of word 1: their one home is
/// `stream_records::material`, which the helper shares.
pub use crate::stream_records::material::{
    ALPHA_TEST, BLEND, DEPTH_TEST, DEPTH_WRITE, DITHER, ENVIRONMENT_MAP, FOG, FOG_MAP, NO_SORTER, OWN_FOG, PROJECTED_LIGHTS,
    PROJECTED_SHADOWS, SMOOTH, SPECULAR, STENCIL, WIREFRAME, WORDS,
};
const NI_TEXTURE_RENDERER_DATA: usize = layouts::NiTexture::rendererData;
const SOURCE_DATA_D3D_TEXTURE: usize = layouts::NiDX8SourceTextureData::d3dTexture;
const SOURCE_TEXTURE_IS_STATIC: usize = layouts::NiSourceTexture::isStatic;
/// The table of `NiDX8SourceTextureData`: a rendered texture has another renderer data.
const VTBL_SOURCE_TEXTURE_DATA: u32 = 0x74F770;
/// The flags of a property (u16).
const PROPERTY_FLAGS: usize = layouts::NiProperty::flags;
/// The fields of a `NiTextureEffect` (see `texture_pass_b`).
const EFFECT_ENABLED: usize = layouts::NiTextureEffect::enabled;
const EFFECT_TEXTURE: usize = layouts::NiTextureEffect::sourceTexture;
const EFFECT_FILTER_MODE: usize = layouts::NiTextureEffect::filterMode;
const EFFECT_CLAMP_MODE: usize = layouts::NiTextureEffect::clampMode;
const EFFECT_COORDINATE_MODE: usize = layouts::NiTextureEffect::coordMode;

/// The handles given to a content, for the session: the check hash of the content
/// ([`hash`]) and whether its record is sent now. A handle names one content for the whole
/// session: a second content with the same handle steps to the next free handle
/// (`handle_of`), and a handle whose record went (`MATERIAL_GONE`) keeps its content. The
/// helper keeps the first content of a handle.
static HANDLES: MainCell<Option<HashMap<u32, Handle>>> = MainCell::new(None);
/// The steps past the handle of another content: one for each note of a content whose
/// first handle another content has (a collision of the first hash).
static COLLISIONS: MainCell<u64> = MainCell::new(0);

#[derive(Clone, Copy)]
struct Handle {
    check: u32,
    sent: bool,
    /// The record went (`MATERIAL_GONE`), with a freed texture or by its age: [`GONE_UNAGED`]
    /// until a sweep notes the frame, then the frame of that sweep; 0 while it is not gone.
    gone_since: u32,
    /// The sweeps since a note found this content or an instance named it ([`sweep`]).
    idle_sweeps: u8,
    /// The record went by its age ([`sweep`]) and no note sent it again yet.
    aged: bool,
}

/// A gone record whose age the next sweep starts.
const GONE_UNAGED: u32 = u32::MAX;

/// The frames between two sweeps of the handles ([`sweep`]), and the least age of a gone
/// handle that leaves the table.
pub const SWEEP_FRAMES: u32 = 1024;
/// The sweeps after which a sent record that nothing notes or names goes by its age. A flipbook
/// (`NiFlipController`) is a content for each of its pictures, noted one time in each turn: this
/// is longer than a turn (257 pictures at 15 a second are about 2500 frames at 144 a second), so
/// a turn sends no record again (W720).
const AGE_SWEEPS: u8 = 8;
/// The handles the sweeps took out of the table.
static SWEPT: MainCell<u64> = MainCell::new(0);

/// The counts of the records that went by their age ([`sweep`], W720), and the frame of the
/// most records sent, for the frame times near a burst.
struct AgeCounts {
    /// The records that went by their age, and those that a note sent again after that, in the
    /// session.
    went: u64,
    sent_again: u64,
    /// The same since the last sweep.
    went_since: u64,
    sent_again_since: u64,
    /// The records sent in this frame: new contents, records sent again after they went by
    /// their age, and contents whose handle had left the table.
    this_frame: u32,
    /// The most records sent in one frame since the last sweep, and the performance counter
    /// at the end of that frame (`capture::ticks`, the clock of PresentMon's `TimeInQPC`).
    most_since: (u32, i64),
    /// The most records sent in one frame, in the session.
    most: u32,
}

static AGE: MainCell<AgeCounts> = MainCell::new(AgeCounts {
    went: 0,
    sent_again: 0,
    went_since: 0,
    sent_again_since: 0,
    this_frame: 0,
    most_since: (0, 0),
    most: 0,
});

/// A hash of each group of the words of each sent record ([`GROUP_NAMES`]), made when the
/// record goes and dropped when it is unsent: what a new note of an instance changed.
static SENT_GROUPS: MainCell<Option<HashMap<u32, [u32; GROUPS]>>> = MainCell::new(None);

#[track_caller]
fn sent_groups<'a>(t: &'a MainThread) -> Open<'a, HashMap<u32, [u32; GROUPS]>> {
    SENT_GROUPS.get(t).map(|groups| groups.get_or_insert_with(HashMap::default))
}

/// The groups of the words of a record, for the count of what a note of an instance finds
/// changed (`instance_stream`, the note of every 64th frame).
pub const GROUPS: usize = 11;
pub const GROUP_NAMES: [&str; GROUPS] = [
    "flags and alpha",
    "texturing and map modes",
    "a map's texture",
    "bump",
    "vertex colour",
    "z-buffer and stencil",
    "own fog",
    "an effect's texture",
    "an effect's modes",
    "projected lights and shadows",
    "an effect's projection",
];

/// The group of a word of the record (the layout of [`note`]).
fn group_of(word: usize) -> usize {
    match word {
        // The maps past the first 8: the texture, then its modes.
        at if at >= WORDS => {
            if (at - WORDS).is_multiple_of(5) {
                2
            } else {
                1
            }
        }
        8 | 13 | 18 | 23 | 28 | 33 | 38 | 43 => 2,
        6..=47 => 1,
        48..=53 => 3,
        54 | 55 | 78..=80 => 6,
        68 | 69 => 4,
        70..=77 => 5,
        81 | 85 => 7,
        82..=84 | 86..=88 => 8,
        89 | 90 => 9,
        91.. => 10,
        // The size, the flags, alpha, and the words 56 to 67 that stay 0.
        _ => 0,
    }
}

/// A hash of each group of the words (FNV-1a).
fn group_hashes(words: &[u32]) -> [u32; GROUPS] {
    let mut hashes = [0x811C_9DC5u32; GROUPS];
    for (index, &word) in words.iter().enumerate() {
        let hash = &mut hashes[group_of(index)];
        *hash = (*hash ^ word).wrapping_mul(0x0100_0193);
    }
    hashes
}

/// The groups whose hashes differ, as bits (bit `g` for [`GROUP_NAMES`]`[g]`).
fn differing_groups(a: &[u32; GROUPS], b: &[u32; GROUPS]) -> u16 {
    (0..GROUPS).filter(|&g| a[g] != b[g]).fold(0, |bits, g| bits | 1 << g)
}

/// The groups of words in which the records of two sent handles differ, as bits; [`None`]
/// when one of them is not sent now.
pub fn changed_groups(t: &MainThread, old: u32, new: u32) -> Option<u16> {
    let groups = sent_groups(t);
    Some(differing_groups(groups.get(&old)?, groups.get(&new)?))
}
static RECORDS: MainCell<u64> = MainCell::new(0);
/// The records sent, by each device texture they name (its serial): a freed texture takes them
/// with it (`drain_freed_textures`). A handle in a list can be stale (its record went with
/// another texture): it goes only if it is still sent, and then it names this texture (a
/// handle names one content for the session, [`HANDLES`]).
static BY_TEXTURE: MainCell<Option<HashMap<u32, Vec<u32>>>> = MainCell::new(None);
/// The `MATERIAL_GONE` records sent.
static GONE: MainCell<u64> = MainCell::new(0);
/// The environment and fog maps that gave no stage at a note, as in the engine's pass build:
/// 0 the pass held 8 stages before the map, 1 the texture has no device texture (format 14).
static NO_STAGE: MainCell<[u64; 2]> = MainCell::new([0; 2]);
/// The lines of [`note_no_stage`] for each condition in the log of a session.
const MOST_NO_STAGE_LINES: u64 = 4;

/// Counts an environment or fog map that gives no stage for one of the engine's two conditions,
/// and logs the first ones. An effect that is off or has no texture is not counted.
unsafe fn note_no_stage(t: &MainThread, effect: usize, stage: crate::ports::texture_pass_b::EffectStage) {
    use crate::ports::texture_pass_b::EffectStage;
    let (condition, what) = match stage {
        EffectStage::Full => (0, "the pass holds 8 stages before it"),
        EffectStage::NoDeviceTexture => (1, "its texture has no device texture (format 14)"),
        EffectStage::Given | EffectStage::Off => return,
    };
    let counts = &mut *NO_STAGE.get(t);
    counts[condition] += 1;
    if counts[condition] <= MOST_NO_STAGE_LINES {
        crate::log!(
            "material: the texture effect {effect:#x} (texture {:#x}) gives no stage: {what}",
            rd::<usize>(effect, EFFECT_TEXTURE)
        );
    }
}
/// The words of a record that hold a device texture: the 8 maps, the environment map, the
/// fog map.
const TEXTURE_WORDS: [usize; 10] = [8, 13, 18, 23, 28, 33, 38, 43, 81, 85];
/// The flags of the last record noted: the helper models a material without projected
/// lights and shadows.
static LAST_FLAGS: MainCell<u32> = MainCell::new(0);

/// The shape's own shade, dither and specular properties from its NIF go into the record
/// (see `note`). Off by default: the game never showed them. `nirender.nifShading(on)`.
static NIF_SHADING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// True when the record takes the shape's own shade, dither and specular properties.
pub fn nif_shading() -> bool {
    NIF_SHADING.load(core::sync::atomic::Ordering::Relaxed)
}

pub fn set_nif_shading(on: bool) {
    NIF_SHADING.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn last_modelled(t: &MainThread) -> bool {
    *LAST_FLAGS.get(t) & (PROJECTED_LIGHTS | PROJECTED_SHADOWS) == 0
}

#[track_caller]
fn handles<'a>(t: &'a MainThread) -> Open<'a, HashMap<u32, Handle>> {
    HANDLES.get(t).map(|handles| handles.get_or_insert_with(HashMap::default))
}

/// The material handles, for the state summary: each content, whether the helper has its
/// record, the groups of words sent, and the materials of each texture. The note counts the
/// records sent (`geometry_stream::state_part`).
pub fn state_part(t: &MainThread) -> crate::state_summary::Part {
    let mut part = crate::state_summary::Part::default();
    let mut sent = 0;
    for (&id, handle) in handles(t).iter() {
        part.add(&[id, handle.check, handle.sent as u32]);
        sent += handle.sent as u32;
    }
    for (&id, groups) in sent_groups(t).iter() {
        let mut words = vec![crate::state_summary::GROUPS_ITEM, id];
        words.extend_from_slice(groups);
        part.add(&words);
    }
    for (&texture, materials) in by_texture(t).iter() {
        let mut words = vec![crate::state_summary::BY_TEXTURE_ITEM, texture];
        let mut sorted = materials.clone();
        sorted.sort_unstable();
        words.extend(sorted);
        part.add(&words);
    }
    part.note = format!("sent {sent}, records sent {}", *RECORDS.get(t));
    part
}

/// Takes the record of a handle off the sent ones. True when it was sent.
fn unsend(t: &MainThread, handle: u32) -> bool {
    sent_groups(t).remove(&handle);
    handles(t)
        .get_mut(&handle)
        .is_some_and(|h| core::mem::replace(&mut h.sent, false))
}

/// Forgets the records that were sent: for a capture file from the stream. The handles keep
/// their contents.
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn reset(t: &MainThread) {
    for h in handles(t).values_mut() {
        h.sent = false;
    }
    sent_groups(t).clear();
    by_texture(t).clear();
}

/// Forgets these records: the next draw with each content sends it again.
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn forget(t: &MainThread, handles: &[u32]) {
    for &handle in handles {
        unsend(t, handle);
    }
}

/// The handle of a content with the hash `first` and the check hash `check`, and whether its
/// record must go now. The first free handle from `first` on, or the one that has this
/// content.
fn handle_of(t: &MainThread, first: u32, check: u32) -> (u32, bool) {
    let mut table = handles(t);
    let mut handle = first;
    loop {
        match table.get_mut(&handle) {
            Some(h) if h.check == check => {
                h.gone_since = 0;
                h.idle_sweeps = 0;
                if core::mem::take(&mut h.aged) {
                    let mut age = AGE.get(t);
                    age.sent_again += 1;
                    age.sent_again_since += 1;
                }
                return (handle, !core::mem::replace(&mut h.sent, true));
            }
            Some(_) => {
                *COLLISIONS.get(t) += 1;
                handle = handle.wrapping_add(1).max(1);
            }
            None => {
                table.insert(
                    handle,
                    Handle {
                        check,
                        sent: true,
                        gone_since: 0,
                        idle_sweeps: 0,
                        aged: false,
                    },
                );
                return (handle, true);
            }
        }
    }
}

#[track_caller]
fn by_texture<'a>(t: &'a MainThread) -> Open<'a, HashMap<u32, Vec<u32>>> {
    BY_TEXTURE
        .get(t)
        .map(|by_texture| by_texture.get_or_insert_with(HashMap::default))
}

/// The records that name a device texture that was freed go: each gets a `MATERIAL_GONE`
/// record, and a later draw with the same content sends it again. A new texture at the same
/// address has another serial (`own_host::serial_of`), so its records are others. The table's
/// instances that use one of them note their material again at their next display
/// (`instance_stream::note_materials_again`).
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn drain_freed_textures(t: &MainThread) {
    let freed = crate::own_host::take_freed_textures();
    if freed.is_empty() {
        return;
    }
    // Path B of a freed texture (W454, `texture_paths`): the drain's time, with the marks.
    let start = crate::capture::ticks();
    let mut gone = Vec::new();
    for texture in freed {
        let Some(materials) = by_texture(t).remove(&texture) else {
            continue;
        };
        for handle in materials {
            if unsend(t, handle) {
                crate::capture::material_gone(handle);
                if let Some(h) = handles(t).get_mut(&handle) {
                    h.gone_since = GONE_UNAGED;
                }
                *GONE.get(t) += 1;
                gone.push(handle);
            }
        }
    }
    if !gone.is_empty() {
        crate::instance_stream::note_materials_again(t, &gone);
    }
    let frame = crate::instance_stream::frame(t);
    crate::texture_paths::drain(t, frame, crate::capture::ticks() - start);
}

/// The handles of records that went with their textures leave the table when no instance
/// names them (`in_use`) and a sweep at least [`SWEEP_FRAMES`] frames ago found them gone.
/// Their content names a freed texture's serial, which never comes again, so without this
/// the table grows over a session. The helper has dropped such a record by then: it drops a
/// gone material at its next scan when no instance names it, within 64 frames. Only then can
/// another content take the handle without the helper keeping the old one. A record unsent
/// by the start of a capture (`reset`) never got a `MATERIAL_GONE`, so it stays.
///
/// A sent record also goes by its age (W720): when no instance names it and no note found its
/// content for [`AGE_SWEEPS`] sweeps, it gets a `MATERIAL_GONE` and its handle
/// then ages as above. Without this, a record whose textures all stay loaded (the textures that
/// many cells share) stays in the helper for the session after the last shape that drew it went
/// (Q-BB, the held materials of the W65 walks). A later note of the content sends it again.
/// While no stream records, no note comes, so nothing goes by its age.
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn sweep(t: &MainThread, in_use: &HashSet<u32>, frame: u32) {
    let (removed, aged) = sweep_table(&mut handles(t), in_use, frame, crate::capture::recording());
    *SWEPT.get(t) += removed;

    if !aged.is_empty() {
        let mut groups = sent_groups(t);
        for handle in &aged {
            groups.remove(handle);
        }
        drop(groups);
        // A list keeps no handle that went, so that a note that sends it again puts it in once.
        let went: HashSet<u32> = aged.iter().copied().collect();
        by_texture(t).retain(|_, materials| {
            materials.retain(|handle| !went.contains(handle));
            !materials.is_empty()
        });
        for &handle in &aged {
            crate::capture::material_gone(handle);
        }
    }

    let mut age = AGE.get(t);
    age.went += aged.len() as u64;
    age.went_since += aged.len() as u64;
    if age.went_since != 0 || age.sent_again_since != 0 {
        crate::log!(
            "material age: frame {frame}, tick {}: {} records went by their age, {} sent again since the last sweep, the most records sent in one frame {} (tick {}); {} handles",
            crate::capture::ticks(),
            age.went_since,
            age.sent_again_since,
            age.most_since.0,
            age.most_since.1,
            handles(t).len()
        );
    }
    age.went_since = 0;
    age.sent_again_since = 0;
    age.most_since = (0, 0);
}

/// The end of a frame: the records sent in it count for the most in one frame.
pub fn frame_end(t: &MainThread) {
    let mut age = AGE.get(t);
    let this_frame = core::mem::take(&mut age.this_frame);
    if this_frame > age.most_since.0 {
        age.most_since = (this_frame, crate::capture::ticks());
    }
    age.most = age.most.max(this_frame);
}

/// One sweep of the handles ([`sweep`]): the count of the handles that left the table, and the
/// handles whose records go by their age now (only with `age`).
fn sweep_table(table: &mut HashMap<u32, Handle>, in_use: &HashSet<u32>, frame: u32, age: bool) -> (u64, Vec<u32>) {
    let before = table.len();
    let mut aged = Vec::new();
    table.retain(|handle, h| {
        if h.sent {
            let idle = if in_use.contains(handle) { 0 } else { h.idle_sweeps };
            h.idle_sweeps = idle.saturating_add(1);
            if age && idle >= AGE_SWEEPS {
                h.sent = false;
                h.gone_since = GONE_UNAGED;
                h.aged = true;
                aged.push(*handle);
            }
            return true;
        }
        if h.gone_since == 0 || in_use.contains(handle) {
            return true;
        }
        if h.gone_since == GONE_UNAGED {
            h.gone_since = frame.max(1);
            return true;
        }
        frame.wrapping_sub(h.gone_since) < SWEEP_FRAMES
    });
    ((before - table.len()) as u64, aged)
}

/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn report(t: &MainThread) -> String {
    let (sent, all) = {
        let table = handles(t);
        (table.values().filter(|h| h.sent).count(), table.len())
    };
    // One open of the table: a second open in the same expression is a nested open.
    let [after_eight_stages, without_device_texture] = *NO_STAGE.get(t);
    let (went, sent_again, most) = {
        let age = AGE.get(t);
        (age.went, age.sent_again, age.most)
    };
    format!(
        "material: {} records, {} distinct sent now, {} handles in the session, {} gone with their textures, {} gone by their age ({} sent again), the most records sent in one frame {}, {} handles swept, {} steps past the handle of another content (collisions of the first hash, at each note); environment and fog maps with no stage: {} after 8 stages, {} without a device texture",
        *RECORDS.get(t),
        sent,
        all,
        *GONE.get(t),
        went,
        sent_again,
        most,
        *SWEPT.get(t),
        *COLLISIONS.get(t),
        after_eight_stages,
        without_device_texture
    )
}

/// The state of a held note ([`note_held`], [`wanted_textures`]): the note of the prologue of a
/// capture file (W863), which runs under the worker's hold. A held note calls no texture
/// manager and reads no texture into the file: both take locks of the engine that the cell
/// worker can hold while it waits for the hold.
#[derive(Default)]
struct HeldNote {
    /// A texture needs the texture manager.
    needs_manager: bool,
    /// The capture file does not have a texture yet.
    not_in_file: bool,
    /// When set, the note lists the textures that the file wants, with their device textures,
    /// and it never makes a record.
    wanted: Option<Vec<(usize, u32)>>,
}

/// The held note in progress, or [`None`] for a note of a draw.
static HELD_NOTE: MainCell<Option<HeldNote>> = MainCell::new(None);

/// Why a held note made no record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldRefusal {
    /// A texture needs the texture manager.
    NeedsManager,
    /// The capture file does not have a texture yet.
    NotInFile,
}

/// [`note`] under the worker's hold, for the prologue of a capture file (W863). It takes the
/// device textures only from loaded static textures, and it makes no record when a texture
/// needs the texture manager or is not in the capture file yet. Then the next display of the
/// shape notes its material.
///
/// # Safety
///
/// As [`note`].
pub unsafe fn note_held(
    t: &MainThread,
    renderer: usize,
    property_state: usize,
    effect_state: usize,
) -> Result<u32, HeldRefusal> {
    *HELD_NOTE.get(t) = Some(HeldNote::default());
    let handle = note(t, renderer, property_state, effect_state);
    let held = HELD_NOTE.get(t).take().unwrap_or_default();
    if held.needs_manager {
        Err(HeldRefusal::NeedsManager)
    } else if held.not_in_file {
        Err(HeldRefusal::NotInFile)
    } else {
        Ok(handle)
    }
}

/// Adds to `wanted` the textures of the material that the capture file wants, each with its
/// device texture, as a held note finds them. It makes no record. For the first pass of the
/// prologue (W863): the prologue reads these textures into the file after the hold.
///
/// # Safety
///
/// As [`note`].
pub unsafe fn wanted_textures(
    t: &MainThread,
    renderer: usize,
    property_state: usize,
    effect_state: usize,
    wanted: &mut Vec<(usize, u32)>,
) -> Result<(), HeldRefusal> {
    *HELD_NOTE.get(t) = Some(HeldNote {
        wanted: Some(core::mem::take(wanted)),
        ..HeldNote::default()
    });
    note(t, renderer, property_state, effect_state);
    let held = HELD_NOTE.get(t).take().unwrap_or_default();
    *wanted = held.wanted.unwrap_or_default();
    if held.needs_manager {
        Err(HeldRefusal::NeedsManager)
    } else {
        Ok(())
    }
}

/// True when a held note is in progress and a texture refused it, or when it lists the wanted
/// textures: [`note`] makes no record then.
fn held_note_makes_no_record(t: &MainThread) -> bool {
    HELD_NOTE
        .get(t)
        .as_ref()
        .is_some_and(|held| held.needs_manager || held.not_in_file || held.wanted.is_some())
}

/// True when a texture effect of `effect_state` has a texture with no renderer data. For such
/// a texture, `NiDX8TextureManager::GetFormatFromTexture` makes the renderer data, and that
/// takes the engine's lock of the source texture data. The test reads every effect of the
/// lists, also those that give no stage.
///
/// # Safety
///
/// `effect_state` is 0 or a live dynamic effect state whose effects are each 0 or live.
unsafe fn effect_texture_without_data(effect_state: usize) -> bool {
    if effect_state == 0 {
        return false;
    }
    let lacks_data = |effect: usize| {
        let texture: usize = if effect != 0 { rd(effect, EFFECT_TEXTURE) } else { 0 };
        texture != 0 && rd::<usize>(texture, NI_TEXTURE_RENDERER_DATA) == 0
    };
    let list_lacks_data = |head: usize| {
        let mut node = head;
        let mut nodes = 0;
        while node != 0 && nodes < 64 {
            if lacks_data(rd(node, LIST::effect)) {
                return true;
            }
            node = rd(node, LIST::next);
            nodes += 1;
        }
        false
    };
    list_lacks_data(rd(effect_state, DES::projLights))
        || list_lacks_data(rd(effect_state, DES::projShadows))
        || lacks_data(rd(effect_state, DES::environmentMap))
        || lacks_data(rd(effect_state, DES::fogMap))
}

/// The address of the device texture of a loaded static texture, from its renderer data
/// (`NiDX8SourceTextureData::d3dTexture`). [`None`] for any other texture.
///
/// # Safety
///
/// `texture` is a live texture of the scene graph.
unsafe fn loaded_static_address(texture: usize) -> Option<u32> {
    let address = loaded_texture_address(texture)?;
    (rd::<u8>(texture, SOURCE_TEXTURE_IS_STATIC) != 0).then_some(address)
}

/// The address of the device texture of `texture` in a held note: that of a loaded static
/// texture, 0 without a texture. A texture that needs the texture manager refuses the note and
/// gives 0. A texture that the capture file wants goes into the list of the note, or refuses
/// the note when it has no list. Nothing is read into the file.
///
/// # Safety
///
/// `texture` is 0 or a live texture of the scene graph.
unsafe fn held_address(t: &MainThread, texture: usize) -> u32 {
    if texture == 0 {
        return 0;
    }
    let mut held_open = HELD_NOTE.get(t);
    let Some(held) = held_open.as_mut() else {
        return 0;
    };
    let Some(address) = loaded_static_address(texture) else {
        held.needs_manager = true;
        return 0;
    };
    if crate::capture::texture_wanted(texture, address) {
        match held.wanted.as_mut() {
            Some(wanted) => wanted.push((texture, address)),
            None => held.not_in_file = true,
        }
    }
    address
}

/// The device texture of a texture of the scene graph, from the texture manager of the
/// renderer (slot 2 of its table: `PrepareTextureForRendering`), as the stream names it (its
/// serial, `own_host::serial_of`). 0 without a texture. In a held note, the manager is not
/// called and no texture is read into the file ([`held_address`]).
unsafe fn device_texture(t: &MainThread, renderer: usize, texture: usize) -> u32 {
    if HELD_NOTE.get(t).is_some() {
        return crate::capture::stream_handle(held_address(t, texture));
    }
    let address = device_texture_address(renderer, texture);
    if crate::capture::file_open() && texture != 0 {
        crate::capture::name_texture(texture, address);
    }
    crate::capture::stream_handle(address)
}

/// The address of the device texture of a source texture whose renderer data has one, with no
/// call of the texture manager; `None` when the texture has no device texture yet. For the land
/// grid (`land_grid`), which reads shapes that are not drawn: it names the textures in a capture
/// file itself.
///
/// # Safety
///
/// On the game's thread: `texture` is a live texture of the scene graph.
pub unsafe fn loaded_texture_address(texture: usize) -> Option<u32> {
    let data: usize = rd(texture, NI_TEXTURE_RENDERER_DATA);
    if data == 0 || rd::<u32>(data, 0) != VTBL_SOURCE_TEXTURE_DATA {
        return None;
    }
    let address: u32 = rd(data, SOURCE_DATA_D3D_TEXTURE);
    (address != 0).then_some(address)
}

/// The address of the device texture of a texture of the scene graph (see `device_texture`).
unsafe fn device_texture_address(renderer: usize, texture: usize) -> u32 {
    if texture == 0 {
        return 0;
    }
    // A static texture that is loaded has its device texture in its renderer data
    // (`NiDX8SourceTextureData::d3dTexture`): no call of the manager for it. A texture that
    // is not static goes to the manager at each draw, as the engine's draw does: its update
    // copies a new revision of the pixel data (a mod that changes the pixels), and returns at
    // once when there is none.
    if let Some(loaded) = loaded_static_address(texture) {
        return loaded;
    }
    let manager: usize = rd(renderer, R::textureManager);
    let (mut created, mut mipmapped) = (0u32, 0u32);
    let prepare: unsafe extern "thiscall" fn(usize, usize, *mut u32, *mut u32) -> usize =
        transmute(rd::<usize>(rd::<usize>(manager, 0), 8));
    prepare(manager, texture, &mut created, &mut mipmapped) as u32
}

/// Two hashes of the words, one multiply and one rotation for each word in each: the record
/// is hashed at every draw. The first gives the handle; the second, with other constants, is
/// the check that tells two contents with the same first hash apart (`handle_of`). The two
/// run side by side in one pass.
fn hash(words: &[u32]) -> (u32, u32) {
    let (mut h, mut c): (u32, u32) = (0x811C_9DC5, 0x2545_F491);
    for &w in words {
        h = (h ^ w).wrapping_mul(0x9E37_79B1).rotate_left(13);
        c = (c ^ w).wrapping_mul(0x85EB_CA77).rotate_left(17);
    }
    (h.max(1), c)
}

/// Notes the material of a shape that is about to be drawn: sends its record when the
/// content is new. Returns the handle (the hash), or 0 without a property state.
///
/// # Safety
///
/// `renderer` points at the live `NiDX8Renderer`; `property_state` is 0 or a live `NiPropertyState`
/// whose properties are each 0 or live, with live maps and textures; `effect_state` is 0 or a live
/// dynamic effect state whose effects are each 0 or live. The function reads at most 64 effects of
/// each list.
pub unsafe fn note(t: &MainThread, renderer: usize, property_state: usize, effect_state: usize) -> u32 {
    if !crate::capture::recording() || property_state == 0 {
        return 0;
    }
    let flags_of = |property: usize| {
        if property != 0 {
            rd::<u16>(property, PROPERTY_FLAGS) as u32
        } else {
            0
        }
    };
    let mut w = [0u32; WORDS];
    w[0] = WORDS as u32;
    let mut flags = 0;
    let mut maps_past_the_8: Vec<u32> = Vec::new();

    // Alpha.
    let alpha: usize = rd(property_state, PS::propAlpha);
    let af = flags_of(alpha);
    if af & 1 != 0 {
        flags |= BLEND;
    }
    if (af >> 9) & 1 != 0 {
        flags |= ALPHA_TEST;
    }
    if (af >> 13) & 1 != 0 {
        flags |= NO_SORTER;
    }
    w[2] = (af >> 1) & 0xF;
    w[3] = (af >> 5) & 0xF;
    w[4] = (af >> 10) & 7;
    w[5] = if alpha != 0 {
        rd::<u8>(alpha, AP::alphaTestRef) as u32
    } else {
        0
    };

    // Texturing: the apply mode, the decal count as the pipeline counts it, the maps.
    let texturing: usize = rd(property_state, PS::propTexturing);
    if texturing != 0 {
        w[6] = rd(texturing, NTP::applyMode);
        let maps: usize = rd(texturing, NTP::maps_storage);
        let end: u32 = rd(texturing, NTP::maps_endIndex);
        let mut decals = end.wrapping_sub(6);
        if decals == 1 && crate::ports::ni::texturing_map(maps, crate::ports::ni::MAP_DECAL_0) == 0 {
            decals = 0;
        }
        w[7] = if end >= 6 { decals } else { 0 };
        let map_words = |map: usize| -> [u32; 5] {
            let texture: usize = rd(map, MAP::texture);
            [
                device_texture(t, renderer, texture),
                rd(map, MAP::clampMode),
                rd(map, MAP::filterMode),
                rd(map, MAP::texCoordSet),
                (texture != 0) as u32,
            ]
        };
        for i in 8..end as usize {
            let map: usize = rd(maps, i * 4);
            maps_past_the_8.extend_from_slice(&if map != 0 { map_words(map) } else { [0; 5] });
        }
        for i in 0..8usize {
            let map: usize = if (i as u32) < end { rd(maps, i * 4) } else { 0 };
            let at = 8 + i * 5;
            if map != 0 {
                w[at..at + 5].copy_from_slice(&map_words(map));
                if i == 5 {
                    w[48] = rd(map, BUMP::lumaScale);
                    w[49] = rd(map, BUMP::lumaOffset);
                    for k in 0..4 {
                        w[50 + k] = rd(map, BUMP::bumpMat + k * 4);
                    }
                }
            }
        }
    }

    // The colours, the shininess and the alpha of the material are in the shape record:
    // controllers change them for each frame, and the hash of this record must not change
    // with them. Words 54 to 67 stay 0.

    // Vertex colour.
    let vertex_color: usize = rd(property_state, PS::propVertexColor);
    if vertex_color != 0 {
        w[68] = rd(vertex_color, VC::sourceMode);
        w[69] = rd(vertex_color, VC::lightingMode);
    }

    // Z-buffer.
    let z: usize = rd(property_state, PS::propZBuffer);
    let zf = flags_of(z);
    if zf & 1 != 0 {
        flags |= DEPTH_TEST;
    }
    if zf & 2 != 0 {
        flags |= DEPTH_WRITE;
    }
    w[70] = if z != 0 { rd(z, ZP::testFunction) } else { 0 };

    // Stencil.
    let stencil: usize = rd(property_state, PS::propStencil);
    if stencil != 0 {
        if rd::<u8>(stencil, SP::enabled) != 0 {
            flags |= STENCIL;
        }
        for (k, field) in [
            SP::testFunc,
            SP::reference,
            SP::mask,
            SP::failAction,
            SP::zFailAction,
            SP::passAction,
            SP::drawMode,
        ]
        .into_iter()
        .enumerate()
        {
            w[71 + k] = rd(stencil, field);
        }
    }

    // Fog.
    let fog: usize = rd(property_state, PS::propFog);
    let ff = flags_of(fog);
    if (ff >> 1) & 1 != 0 {
        flags |= FOG;
    }
    // The density and the colour of the cell's fog change with the weather at each frame:
    // they are not in the record (the helper takes that fog from the render states). A fog
    // property of the shape's own is static: its colour, density, start and end go in.
    if fog != 0 {
        w[80] = (ff >> 3) & 3;
        if fog != engine::game_fog_property() {
            if let Some(values) = crate::shape_stream::fog_values_of(renderer, fog) {
                flags |= OWN_FOG;
                w[78] = values[0];
                w[79] = rd(fog, crate::gen::layouts::NiFogProperty::density);
                w[54] = values[1];
                w[55] = values[2];
            }
        }
    }

    // Wireframe, shade, dither, specular. The engine takes the last three from its global
    // properties; the shape's own (from its NIF) sit in the slots of its property state
    // (`setProperty` stores a property at `propAlpha + 4 * type`: dither 8, specular 9,
    // shade 10) and nothing of the engine reads them. With `nif_shading` on, the record
    // takes the shape's own when it has one.
    if flags_of(rd(property_state, PS::propWireframe)) & 1 != 0 {
        flags |= WIREFRAME;
    }
    let own_or_global = |slot: usize, global: usize| -> usize {
        let own: usize = if nif_shading() { rd(property_state, slot) } else { 0 };
        if own != 0 {
            own
        } else {
            global
        }
    };
    if flags_of(own_or_global(
        0x30,
        engine::property_state_global_shade_property(property_state),
    )) & 1
        != 0
    {
        flags |= SMOOTH;
    }
    if flags_of(own_or_global(
        0x28,
        engine::property_state_global_dither_property(property_state),
    )) & 1
        != 0
    {
        flags |= DITHER;
    }
    if flags_of(own_or_global(
        0x2C,
        engine::property_state_global_specular_property(property_state),
    )) & 1
        != 0
    {
        flags |= SPECULAR;
    }

    // The dynamic effects. A held note stops before the stage tests when an effect texture
    // has no renderer data ([`effect_texture_without_data`]).
    if let Some(held) = HELD_NOTE.get(t).as_mut() {
        if effect_texture_without_data(effect_state) {
            held.needs_manager = true;
            return 0;
        }
    }
    if effect_state != 0 {
        use crate::ports::texture_pass_b::{effect_gives_stage, effect_stages_before, EffectStage};
        let stages_before = effect_stages_before(renderer, effect_state);
        let effect_words = |effect: usize, before: u32, at: usize, static_at: usize, w: &mut [u32; WORDS]| -> bool {
            let stage = effect_gives_stage(renderer, effect, before);
            if stage != EffectStage::Given {
                note_no_stage(t, effect, stage);
                return false;
            }
            let texture: usize = rd(effect, EFFECT_TEXTURE);
            w[at] = device_texture(t, renderer, texture);
            w[at + 1] = rd(effect, EFFECT_CLAMP_MODE);
            w[at + 2] = rd(effect, EFFECT_FILTER_MODE);
            w[at + 3] = rd(effect, EFFECT_COORDINATE_MODE);
            // The world projection of the effect, for the stage of a retained draw.
            let r#static = effect_projection_words(t, renderer, effect);
            w[static_at..static_at + r#static.len()].copy_from_slice(&r#static);
            true
        };
        if effect_words(rd(effect_state, DES::environmentMap), stages_before[0], 81, 91, &mut w) {
            flags |= ENVIRONMENT_MAP;
        }
        if effect_words(rd(effect_state, DES::fogMap), stages_before[1], 85, 104, &mut w) {
            flags |= FOG_MAP;
        }
        let count = |head: usize| {
            let mut n = 0u32;
            let mut node = head;
            while node != 0 && n < 64 {
                let effect: usize = rd(node, LIST::effect);
                if effect != 0 && rd::<u8>(effect, EFFECT_ENABLED) != 0 && rd::<usize>(effect, EFFECT_TEXTURE) != 0 {
                    n += 1;
                }
                node = rd(node, LIST::next);
            }
            n
        };
        w[89] = count(rd(effect_state, DES::projLights));
        w[90] = count(rd(effect_state, DES::projShadows));
        if w[89] != 0 {
            flags |= PROJECTED_LIGHTS;
        }
        if w[90] != 0 {
            flags |= PROJECTED_SHADOWS;
        }
    }
    if held_note_makes_no_record(t) {
        return 0;
    }
    w[1] = flags;
    *LAST_FLAGS.get(t) = flags;

    w[0] = (WORDS + maps_past_the_8.len()) as u32;
    let joined: Vec<u32>;
    let words: &[u32] = if maps_past_the_8.is_empty() {
        &w
    } else {
        joined = [&w[..], &maps_past_the_8[..]].concat();
        &joined
    };
    let (first, check) = hash(words);
    let (handle, new) = handle_of(t, first, check);
    if new {
        send(t, handle, words);
    }
    handle
}

/// Sends the record `words` of `handle`, and notes it as sent: the hashes of its groups, and
/// the handle under each device texture that the record names.
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
unsafe fn send(t: &MainThread, handle: u32, words: &[u32]) {
    AGE.get(t).this_frame += 1;
    crate::capture::material(handle, words);
    sent_groups(t).insert(handle, group_hashes(words));
    *RECORDS.get(t) += 1;
    for at in TEXTURE_WORDS.into_iter().chain((WORDS..words.len()).step_by(5)) {
        if words[at] != 0 {
            by_texture(t).entry(words[at]).or_default().push(handle);
        }
    }
}

/// The bit of the flags word of an effect in a record: the effect moves in the play, with a
/// turning billboard or a controller, and the first word of its matrix is the id of its chain
/// (`effect_chain`).
const EFFECT_TURNS: u32 = 0x8000_0000;

/// The projection words of an effect in a record. An effect under a turning billboard names its
/// chain in place of them: its projection changes with the camera, and the helper makes it.
unsafe fn effect_projection_words(
    t: &MainThread,
    renderer: usize,
    effect: usize,
) -> [u32; crate::ports::texture_pass_b::EFFECT_STATIC_WORDS] {
    let mut words = crate::ports::texture_pass_b::effect_static_words(renderer, effect);
    if crate::effect_chain::note(t, effect) {
        let flags = words[12];
        words = [0; crate::ports::texture_pass_b::EFFECT_STATIC_WORDS];
        words[0] = effect as u32;
        words[12] = flags | EFFECT_TURNS;
    }
    words
}

/// The words of a texture effect that [`note`] copies into a material record, with the
/// source texture in place of its device texture: the state, the texture, the modes and the
/// world projection. Equal words give the same material; all zeros for an effect that gives
/// no stage.
pub const EFFECT_SIGNATURE_WORDS: usize = 4 + crate::ports::texture_pass_b::EFFECT_STATIC_WORDS;

/// See [`EFFECT_SIGNATURE_WORDS`].
///
/// # Safety
///
/// `renderer` points at the live `NiDX8Renderer`; `effect` is 0 or a live `NiTextureEffect` with
/// live nodes above it.
pub unsafe fn effect_signature(t: &MainThread, renderer: usize, effect: usize) -> [u32; EFFECT_SIGNATURE_WORDS] {
    let mut words = [0u32; EFFECT_SIGNATURE_WORDS];
    if let Some(head) = effect_signature_head(effect) {
        words[..4].copy_from_slice(&head);
        words[4..].copy_from_slice(&effect_projection_words(t, renderer, effect));
    }
    words
}

/// The words of [`effect_signature`] with the static projection words also for an effect
/// with a turning chain, read with no side effect: no note of the chain. For the count of the
/// retained draws (`effect_cache_count`, W620).
///
/// # Safety
///
/// As [`effect_signature`].
pub unsafe fn effect_signature_read(renderer: usize, effect: usize) -> [u32; EFFECT_SIGNATURE_WORDS] {
    let mut words = [0u32; EFFECT_SIGNATURE_WORDS];
    if let Some(head) = effect_signature_head(effect) {
        words[..4].copy_from_slice(&head);
        words[4..].copy_from_slice(&crate::ports::texture_pass_b::effect_static_words(renderer, effect));
    }
    words
}

/// True when the words of [`effect_signature`] name a turning chain in place of the
/// projection: the helper makes the projection of such an effect.
pub fn effect_signature_turns(words: &[u32; EFFECT_SIGNATURE_WORDS]) -> bool {
    words[EFFECT_SIGNATURE_WORDS - 1] & EFFECT_TURNS != 0
}

/// The texture and the three modes of an effect; `None` for an effect that gives no stage.
///
/// # Safety
///
/// `effect` is 0 or a live `NiTextureEffect`.
unsafe fn effect_signature_head(effect: usize) -> Option<[u32; 4]> {
    if effect == 0 || rd::<u8>(effect, EFFECT_ENABLED) == 0 {
        return None;
    }
    let texture: usize = rd(effect, EFFECT_TEXTURE);
    if texture == 0 {
        return None;
    }
    Some([
        texture as u32,
        rd(effect, EFFECT_CLAMP_MODE),
        rd(effect, EFFECT_FILTER_MODE),
        rd(effect, EFFECT_COORDINATE_MODE),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle(sent: bool, gone_since: u32) -> Handle {
        Handle {
            check: 1,
            sent,
            gone_since,
            idle_sweeps: AGE_SWEEPS,
            aged: false,
        }
    }

    #[test]
    fn a_gone_handle_leaves_only_when_unused_and_old_enough() {
        let mut table: HashMap<u32, Handle> = HashMap::default();
        table.insert(1, handle(false, GONE_UNAGED));
        table.insert(2, handle(false, GONE_UNAGED));
        table.insert(3, handle(true, 0));
        table.insert(4, handle(false, 0));
        let in_use: HashSet<u32> = [2u32].into_iter().collect();
        // The first sweep starts the age of 1; 2 is named by an instance; 3 is sent; 4 was
        // unsent by a capture's start, never gone. No stream records: nothing goes by its age.
        assert_eq!(sweep_table(&mut table, &in_use, 100, false), (0, vec![]));
        assert_eq!(sweep_table(&mut table, &in_use, 100 + SWEEP_FRAMES - 1, false), (0, vec![]));
        assert_eq!(sweep_table(&mut table, &in_use, 100 + SWEEP_FRAMES, false), (1, vec![]));
        assert!(!table.contains_key(&1));
        assert!(table.contains_key(&2) && table.contains_key(&3) && table.contains_key(&4));
    }

    /// W720: a picture of a flipbook is noted one time in each turn. With a turn of several
    /// sweeps no picture goes by its age; when the notes end, it goes after the whole age.
    #[test]
    fn a_picture_of_a_long_flipbook_keeps_its_record_from_turn_to_turn() {
        let mut table: HashMap<u32, Handle> = HashMap::default();
        table.insert(1, handle(true, 0));
        let nothing = HashSet::default();
        let mut frame = 0;
        let mut sweeps = |table: &mut HashMap<u32, Handle>, count: u8| {
            (0..count)
                .map(|_| {
                    frame += SWEEP_FRAMES;
                    sweep_table(table, &nothing, frame, true).1.len()
                })
                .sum::<usize>()
        };
        for _turn in 0..5 {
            table.get_mut(&1).unwrap().idle_sweeps = 0;
            assert_eq!(sweeps(&mut table, AGE_SWEEPS), 0);
        }
        assert_eq!(sweeps(&mut table, 1), 1);
    }

    #[test]
    fn a_sent_record_goes_by_its_age_only_when_no_instance_names_it_and_no_note_found_it() {
        let mut table: HashMap<u32, Handle> = HashMap::default();
        // 1 was noted one sweep after 4 was; 2 is named by an instance; 3 is noted again between
        // the sweeps; 4 was not noted for the whole age.
        for id in 1..=3 {
            let mut noted = handle(true, 0);
            noted.idle_sweeps = AGE_SWEEPS - 1;
            table.insert(id, noted);
        }
        table.insert(4, handle(true, 0));
        let in_use: HashSet<u32> = [2u32].into_iter().collect();

        assert_eq!(sweep_table(&mut table, &in_use, SWEEP_FRAMES, true), (0, vec![4]));
        table.get_mut(&3).unwrap().idle_sweeps = 0;
        assert_eq!(sweep_table(&mut table, &in_use, 2 * SWEEP_FRAMES, true), (0, vec![1]));
        assert!(table.values().filter(|h| h.sent).count() == 2 && table[&2].sent && table[&3].sent);
        assert!(table[&1].aged && table[&1].gone_since == GONE_UNAGED);

        // A record that went ages as one that went with its texture: the sweep after it went
        // starts its age, and the sweep after that takes the handle out. 4 leaves at the third
        // sweep, 1 at the fourth; 2 and 3 are named by instances now.
        let in_use: HashSet<u32> = [2u32, 3].into_iter().collect();
        assert_eq!(sweep_table(&mut table, &in_use, 3 * SWEEP_FRAMES, true), (1, vec![]));
        assert!(!table.contains_key(&4) && table.contains_key(&1));
        assert_eq!(sweep_table(&mut table, &in_use, 4 * SWEEP_FRAMES, true), (1, vec![]));
        assert!(!table.contains_key(&1));
        assert!(table[&2].sent && table[&3].sent);
    }

    /// A record that went by its age and that a note sends again is once in the list of its
    /// texture (W720, the Reviewer's condition): the sweep takes it out of the lists, and the
    /// send puts it in again.
    #[test]
    fn a_record_that_went_by_its_age_and_came_again_is_once_in_its_texture_list() {
        let t = crate::main_thread::MainThread::for_test();
        crate::capture::test_record_deletes(true);
        crate::capture::test_record_tags(true);
        let texture = 0x7200_0101;
        let mut words = [0u32; WORDS];
        words[0] = WORDS as u32;
        words[1] = 0x7200;
        words[8] = texture;
        let (first, check) = hash(&words);
        let in_use = HashSet::default();
        let listed = |t: &MainThread, handle: u32| {
            by_texture(t)
                .get(&texture)
                .map_or(0, |materials| materials.iter().filter(|&&listed| listed == handle).count())
        };
        let sent_again_before = AGE.get(&t).sent_again;

        let (handle, new) = handle_of(&t, first, check);
        assert!(new);
        // SAFETY: `send` and `sweep` read no engine memory; `t` is the test's main thread.
        unsafe { send(&t, handle, &words) };
        assert_eq!(listed(&t, handle), 1);

        // The sweeps of the whole age, and the one that finds the record that old: it goes.
        for n in 1..=u32::from(AGE_SWEEPS) + 1 {
            // SAFETY: as above.
            unsafe { sweep(&t, &in_use, n * SWEEP_FRAMES) };
        }
        let tags = crate::capture::test_record_tags(true);
        assert!(tags.contains(&(crate::capture::tag::MATERIAL_GONE, handle)), "{tags:?}");
        assert_eq!(listed(&t, handle), 0);

        let (again, new) = handle_of(&t, first, check);
        assert_eq!((again, new), (handle, true));
        unsafe { send(&t, handle, &words) };
        assert_eq!(listed(&t, handle), 1);
        assert_eq!(AGE.get(&t).sent_again, sent_again_before + 1);

        crate::capture::test_record_tags(false);
        crate::capture::test_record_deletes(false);
    }

    #[test]
    fn the_groups_follow_the_layout_of_the_record() {
        assert_eq!(GROUP_NAMES[group_of(8)], "a map's texture");
        assert_eq!(GROUP_NAMES[group_of(9)], "texturing and map modes");
        assert_eq!(GROUP_NAMES[group_of(81)], "an effect's texture");
        assert_eq!(GROUP_NAMES[group_of(89)], "projected lights and shadows");
        assert_eq!(GROUP_NAMES[group_of(91)], "an effect's projection");
        assert_eq!(GROUP_NAMES[group_of(WORDS - 1)], "an effect's projection");
        // The maps past the first 8.
        assert_eq!(GROUP_NAMES[group_of(WORDS)], "a map's texture");
        assert_eq!(GROUP_NAMES[group_of(WORDS + 1)], "texturing and map modes");
        assert_eq!(GROUP_NAMES[group_of(WORDS + 4)], "texturing and map modes");
        assert_eq!(GROUP_NAMES[group_of(WORDS + 5)], "a map's texture");
    }

    #[test]
    fn a_changed_word_shows_in_its_group_only() {
        let words = [3u32; WORDS];
        let mut other = words;
        other[13] = 4;
        let bits = differing_groups(&group_hashes(&words), &group_hashes(&other));
        assert_eq!(bits, 1 << 2);
        assert_eq!(differing_groups(&group_hashes(&words), &group_hashes(&words)), 0);
    }

    /// The report opens each table once: two opens of one table in one expression panic at the
    /// end of a run (W95, the walk of 2026-11-10).
    #[test]
    fn the_report_opens_each_table_once() {
        let t = crate::main_thread::MainThread::for_test();
        // SAFETY: `report` reads no engine memory, and `t` is the test's main thread.
        let line = unsafe { report(&t) };
        assert!(line.contains("0 after 8 stages, 0 without a device texture"), "{line}");
    }

    /// A texture that the capture file wants (D1 of verdict 1269 f3): the listing note of the
    /// prologue's first pass lists it with its device texture and makes no record, and the held
    /// note of the second pass refuses it as not in the file. Neither reads it into the file.
    #[test]
    fn a_texture_that_the_file_wants_is_listed_then_refused() {
        let t = crate::main_thread::MainThread::for_test();
        let mut data = vec![0u32; layouts::NiDX8SourceTextureData::SIZE / 4];
        data[0] = VTBL_SOURCE_TEXTURE_DATA;
        data[SOURCE_DATA_D3D_TEXTURE / 4] = 0x2345_6780;
        let mut texture = vec![0u8; layouts::NiSourceTexture::SIZE];
        texture[NI_TEXTURE_RENDERER_DATA..NI_TEXTURE_RENDERER_DATA + 4]
            .copy_from_slice(&(data.as_ptr() as u32).to_le_bytes());
        texture[SOURCE_TEXTURE_IS_STATIC] = 1;
        let at = texture.as_ptr() as usize;
        crate::capture::WANTED_IN_TEST.store(at, core::sync::atomic::Ordering::Relaxed);
        // SAFETY: the texture is a block of the size of an `NiSourceTexture` whose renderer data
        // is a block of the size of an `NiDX8SourceTextureData`.
        unsafe {
            *HELD_NOTE.get(&t) = Some(HeldNote {
                wanted: Some(Vec::new()),
                ..HeldNote::default()
            });
            assert_eq!(held_address(&t, at), 0x2345_6780);
            assert!(held_note_makes_no_record(&t), "a listing note made a record");
            let listing = HELD_NOTE.get(&t).take().unwrap();
            assert_eq!(listing.wanted, Some(vec![(at, 0x2345_6780)]));
            assert!(!listing.not_in_file && !listing.needs_manager);

            *HELD_NOTE.get(&t) = Some(HeldNote::default());
            assert_eq!(held_address(&t, at), 0x2345_6780);
            assert!(HELD_NOTE.get(&t).as_ref().is_some_and(|held| held.not_in_file));
            assert!(held_note_makes_no_record(&t));
            *HELD_NOTE.get(&t) = None;
        }
        crate::capture::WANTED_IN_TEST.store(0, core::sync::atomic::Ordering::Relaxed);
    }

    /// In a held note (W863, C1 of verdict 1269 f2), a texture that is not loaded or not static
    /// refuses the note, and a loaded static texture gives its own device texture. Neither
    /// calls the texture manager. An effect texture with no renderer data refuses a held note
    /// too (D2 of verdict 1269 f3), in an effect list and as a map.
    #[test]
    fn a_texture_that_needs_the_manager_refuses_the_held_note() {
        let t = crate::main_thread::MainThread::for_test();
        let texture = |data: usize, is_static: u8| {
            let mut bytes = vec![0u8; layouts::NiSourceTexture::SIZE];
            bytes[NI_TEXTURE_RENDERER_DATA..NI_TEXTURE_RENDERER_DATA + 4].copy_from_slice(&(data as u32).to_le_bytes());
            bytes[SOURCE_TEXTURE_IS_STATIC] = is_static;
            bytes
        };
        let mut data = vec![0u32; layouts::NiDX8SourceTextureData::SIZE / 4];
        data[0] = VTBL_SOURCE_TEXTURE_DATA;
        data[SOURCE_DATA_D3D_TEXTURE / 4] = 0x1234_5670;
        let loaded = texture(data.as_ptr() as usize, 1);
        let not_static = texture(data.as_ptr() as usize, 0);
        let not_loaded = texture(0, 1);
        let refused = |t: &MainThread| HELD_NOTE.get(t).as_ref().is_some_and(|held| held.needs_manager);
        // SAFETY: each texture is a block of the size of an `NiSourceTexture`, and its renderer
        // data is 0 or a block of the size of an `NiDX8SourceTextureData`.
        unsafe {
            *HELD_NOTE.get(&t) = Some(HeldNote::default());
            assert_eq!(held_address(&t, 0), 0);
            assert_eq!(held_address(&t, loaded.as_ptr() as usize), 0x1234_5670);
            assert!(!refused(&t), "a loaded static texture refused the note");
            assert!(!held_note_makes_no_record(&t));
            for (name, texture) in [("not static", &not_static), ("not loaded", &not_loaded)] {
                *HELD_NOTE.get(&t) = Some(HeldNote::default());
                assert_eq!(held_address(&t, texture.as_ptr() as usize), 0, "{name}");
                assert!(refused(&t), "{name}");
                assert!(held_note_makes_no_record(&t), "{name}");
            }
            *HELD_NOTE.get(&t) = None;
        }

        let effect_of = |texture: &Vec<u8>| {
            let mut words = vec![0u32; layouts::NiTextureEffect::SIZE / 4 + 1];
            words[EFFECT_TEXTURE / 4] = texture.as_ptr() as u32;
            words
        };
        let with_data = effect_of(&loaded);
        let without_data = effect_of(&not_loaded);
        let mut node = vec![0u32; LIST::SIZE / 4 + 1];
        node[LIST::effect / 4] = without_data.as_ptr() as u32;
        let state = |field: usize, value: usize| {
            let mut words = vec![0u32; DES::SIZE / 4 + 1];
            words[field / 4] = value as u32;
            words
        };
        let cases = [
            ("no effects", state(DES::environmentMap, 0), false),
            (
                "a map with data",
                state(DES::environmentMap, with_data.as_ptr() as usize),
                false,
            ),
            ("a map without data", state(DES::fogMap, without_data.as_ptr() as usize), true),
            ("a list without data", state(DES::projShadows, node.as_ptr() as usize), true),
        ];
        for (name, effect_state, lacks) in &cases {
            // SAFETY: each state is a block of the size of an `NiDynamicEffectState`, whose
            // effects and list nodes are blocks of their sizes.
            let found = unsafe { effect_texture_without_data(effect_state.as_ptr() as usize) };
            assert_eq!(found, *lacks, "{name}");
        }
    }
}
