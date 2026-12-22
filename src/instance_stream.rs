//! The retained instances of the plugin. A shape of the safe class gets an `INSTANCE`
//! record once: its handles, its world transform with an exact translation, and the
//! colours of its material. The helper then draws the instance from its table. A change of
//! the transform, the colours or the handles sends the `INSTANCE` record again with the
//! same id. The destructor of the geometry sends `INSTANCE_DELETE`.
//!
//! What the table takes today (`reject_reason`; the rest stays on the engine's path until its
//! work is done, charter 1): a shape of the world scene of a retained class
//! (`class_retained`), with no depth test that depends on an earlier draw and no rejected node
//! kind above it (`REJECTED_KINDS`).
//! A controller on a node above moves the instance in place. A controller on the shape or on
//! one of its properties makes it a live shape: its display runs the controllers' `OnPreDisplay` and
//! notes the geometry and the material each time. A blended shape is retained. In the main
//! view, a blend that the engine sorts draws at its place in the engine's sorted queue
//! ([`capture::tag::INSTANCE_QUEUED`]), and the helper does not draw one without a place in
//! this frame. A blend that the engine does not sort draws at its place in the engine's walk
//! ([`capture::tag::INSTANCE_WALK`]) when it has one, else in the engine's order of display.
//! The class of a shape is decided once and kept until the shape is deleted.
//!
//! The modes ([`Mode`]):
//! - `off`: no instance.
//! - `gpu`: the helper draws the instance from its table. The plugin sends no draw, only the
//!   changes of the lights (`INSTANCE_LIGHTS`) and, for the main view, the list of the
//!   instances that the engine displayed (`INSTANCE_SHOWN`, `ShownList`).
//!
//! `NIRENDER_RETAINED` sets the mode at the start (default `gpu`); `nirender.retained(mode)`
//! sets it from Lua.
//!
//! In mode gpu the engine does not display a retained shape. The shape carries
//! [`RETAINED_BIT`], and the ports of its `Display` call `skipped_display`, which does the
//! checks of a draw and returns. The engine's traversal still reaches the shape, so the
//! engine's draws stay the measure of its visibility.
//!
//! The handles of an instance get a check every `CHECK_FRAMES` frames, and at its next draw
//! after a device texture goes away (`textures_changed`, `reset`). The transform and the
//! colours get a check at each draw.
//!
//! An `INSTANCE` record carries two translations: the stored one of the world transform
//! (32-bit floats) and the exact one (`camera_space::exact_translation`, 64-bit). The helper
//! takes the exact one for a record with the flag `RELATIVE`, else the stored one. A parent
//! move smaller than one float step at the shape's position is not seen.
//!
//! The tables are not synchronized: all functions run on the main thread, except
//! `queue_change`.

// The tables are keyed by engine pointers: the pointer hasher, not SipHash (`ptr_hash`).
use crate::ptr_hash::{HashMap, HashSet};

use crate::capture;
use crate::checked::Open;
use crate::engine::vcall0;
use crate::gen::layouts::{InterfaceNiTimeController, NiAVObject, NiGeometry, NiProperty, NiPropertyState, NiRTTI};
use crate::gen::layouts::{
    NiDX8LightManager_LightEntry as E, NiDynamicEffectState as DES, NiDynamicEffectState_InternalList as DL, NiLight as L,
    NiPropertyState as PS, NiTimeController as TC, NiZBufferProperty as ZP,
};
use crate::link::{
    CLASS_LANDSCAPE, CLASS_OBJECT, CLASS_SKY_DOME, CLASS_SKY_OTHER, CLASS_UNKNOWN, CLASS_WEATHER_PARTICLES,
    SCENE_CHARACTER_PREVIEW, SCENE_LOCAL_MAP, SCENE_OTHER, SCENE_RACE_MENU_HEAD, SCENE_WATER, SCENE_WATER_REFLECTION,
    SCENE_WORLD,
};
use crate::main_thread::{MainCell, MainThread};
use crate::mem::{rd, wr};
use crate::reach_queue::{Fate, ReachQueue, Source};
use crate::view_slots::{Click, Opening, ViewKey, ViewTable, VIEW_SLOTS};

const CONTROLLERS: usize = NiAVObject::controllers;
const PARENT: usize = NiAVObject::parentNode;
const WORLD: usize = NiAVObject::worldTransform;
const WORLD_TRANSLATION: usize = NiAVObject::worldTransform_translation;
/// The centre and the radius.
const WORLD_BOUND: usize = NiAVObject::worldBound;
// The flags of an instance record (`stream_records::instance`): the mode gpu, and the
// engine's sorter takes the shape (`alpha_sorts`).
use crate::stream_records::instance::{BLOCK, SORTED_BLEND};
/// `NiAVObject::flags` bit 12: the plugin's mark on a shape the helper draws from its table.
pub const RETAINED_BIT: u16 = 0x1000;
const FLAGS: usize = NiAVObject::flags;
const GEOMETRY_PROPERTY_STATE: usize = NiGeometry::spPropertyState;
const GEOMETRY_EFFECT_STATE: usize = NiGeometry::spEffectState;
const GEOMETRY_MODEL_DATA: usize = NiGeometry::spModelData;
const GEOMETRY_SKIN: usize = NiGeometry::skinInstance;
/// The words of a `NiTransform`: the rotation, the translation (from word 9), the scale.
const TRANSFORM_WORDS: usize = 13;
const MOST_LIGHTS: usize = 64;
/// The property pointers of a `NiPropertyState`: alpha first, 12 of them.
const STATE_FIRST: usize = NiPropertyState::propAlpha;
const STATE_COUNT: usize = 12;
/// A u16; bit 0 of the alpha property is the blend.
const PROPERTY_FLAGS: usize = NiProperty::flags;
/// The bits of an alpha property's flags: blending, and the no-sorter hint (bit 13).
const ALPHA_BLEND: u16 = 1;
const ALPHA_NO_SORTER: u16 = 0x2000;
/// The display of a shape calls it for each of its controllers before the draw (a morpher
/// writes its vertices then).
const SLOT_ON_PRE_DISPLAY: usize = InterfaceNiTimeController::OnPreDisplay;
const RTTI_NAME: usize = NiRTTI::name;
const RTTI_BASE: usize = NiRTTI::baseRTTI;
/// The frames between two checks of the handles of an instance. This note is a safety net for
/// changes of a retained shape's material that no event reports. Followed by events: the
/// property and effect states (`recheck`), the Lua changes (`note_change`), the live
/// controllers (each display), a texture effect's words ([`EffectWatch`]), the freed textures
/// ([`note_materials_again`]). Left to the net: a map's texture swapped in place without a Lua
/// note (59 of the 1051 changes it caught in the captures of 2026-10-27). The rechecks line
/// counts what the net finds, by group (`periodic_changes`). A group leaves the net only when
/// an event covers every path that writes it, never because a run counted 0.
const CHECK_FRAMES: u32 = 64;

/// The node kinds that keep a shape under them on the engine's path. A sort adjust node
/// draws its subtree in an order of its own, which the table does not follow. The other
/// kinds that change what or how they draw need nothing of the table, as long as the
/// engine's traversal reaches the shape. Engine-rules R5 (the skill wgpu-renderer-dev).
const REJECTED_KINDS: [&[u8]; 1] = [b"NiSortAdjustNode"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    Gpu,
}

impl Mode {
    /// The modes that `parse` takes, for a log line about a mode it does not take.
    pub const EXPECTED: &str = "off or gpu";

    pub fn parse(text: &str) -> Option<Mode> {
        match text {
            "off" => Some(Mode::Off),
            "gpu" => Some(Mode::Gpu),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Gpu => "gpu",
        }
    }
}

/// The reasons a shape is not retained, for the report.
const REASON_NODE_KIND: usize = 0;
const REASON_LATER: usize = 1;
/// The depth test of the shape is equal, greater, not equal or greater or equal: the draw
/// depends on the depth of a draw before it, so its place in the order of the game matters.
const REASON_DEPTH: usize = 2;
/// More nodes above the shape than the walk allows ([`crate::parent_chain::GUARD`]): the nodes
/// beyond are unread, so the shape stays on the engine's path.
const REASON_CHAIN: usize = 3;
const REASONS: usize = 4;

struct Instance {
    id: u32,
    class: u32,
    geometry: u32,
    material: u32,
    /// The rows 0 to 2 of the world matrix of the draw (the rotation with the scale).
    rotation: [u32; 12],
    /// The stored translation of the world transform of the shape, as bits.
    stored: [u32; 3],
    /// The colours of the material, as the shape record has them.
    colours: [u32; 14],
    /// The world bound of the shape: the centre and the radius, and its world transform.
    /// Zero for a skinned instance: its bound changes with each pose.
    bound: [f32; 4],
    /// The posed world bound of a skinned instance at its last bones (`send_bones`): the
    /// bound the engine culls the shape by (0x6F4160, 0x6D1250). `scene_end` tests it.
    posed_bound: [f32; 4],
    transform: [u32; TRANSFORM_WORDS],
    /// The keys of the lights the helper has for the instance (mode gpu), and the ambient
    /// light of its own effect state at the last lights record.
    lights: Vec<u32>,
    ambient: u32,
    /// The lights record goes at the next draw also with no change: after a reset or a change of
    /// the mode, what the helper or the capture file holds is not known (W680).
    lights_due: bool,
    /// The number of the main view's send that it joined last ([`ShownList::send`]); 0 before
    /// its first.
    listed_send: u32,
    /// A billboard node is above the shape: the game turns it for each view, and the helper
    /// saves the turn at each place of a view of its own (W592). The frame of its last display
    /// and the views that displayed it in that frame, for [`BILLBOARD_IN_TWO_VIEWS`].
    under_billboard: bool,
    views_frame: u32,
    frame_views: u32,
    /// The `INSTANCE` record with these values went into the stream or the file.
    sent: bool,
    /// The matrices of its last `INSTANCE` record were relative to the camera's origin.
    relative: bool,
    /// The values above were taken from a draw.
    filled: bool,
    /// The generation of the tables at the last check of the handles.
    generation: u32,
    /// Its material named a freed texture of the cell worker (`note_materials_again`): the
    /// next note is path B's (`texture_paths`), until the note.
    freed_mark: bool,
    /// A skinned shape (an actor). In mode gpu the helper draws it from its table, and its
    /// display sends its bones in each frame the engine displays it (`send_bones`).
    skinned: bool,
    /// A controller on the shape or on one of its properties changes its geometry or its
    /// material (a morpher, a UV controller, a flip, alpha or colour controller): the
    /// display runs the controllers' `OnPreDisplay` as the engine's display does, and
    /// notes the geometry and the material every time.
    live: bool,
    /// The shape got a new property or effect state since its classification: its next
    /// display classifies it again and notes it.
    recheck: bool,
    /// The kind of its draw (`link::DRAW_SHAPE` or `DRAW_STRIPS`), 0 until known.
    kind: u32,
    /// The game skins the shape in software, as its last display read the flag.
    software: bool,
    /// A copy of the shape's property pointers at its last display.
    properties: [usize; PROPERTY_SLOTS],
    /// The count of Lua's change notes at the last check of the notes for this shape
    /// ([`check_notes`]).
    checked: u64,
    /// The frame in which the engine's main sorted queue took the shape (`queue_blend`), or
    /// [`u32::MAX`].
    queued: u32,
    /// The number of the main view list's send ([`ShownList`]) in which the shape got its last
    /// place in the main view's flush while the list was open, or 0 (W636).
    place_send: u32,
    /// The same for a place that its draw wrote (`write_place`), not its skipped display.
    draw_place_send: u32,
    /// Its environment map and fog map at its last note of the material: the address and
    /// the version of each ([`EffectWatch`]). Another version means another material.
    effect_versions: [(usize, u32); 2],
    /// At its last display its alpha property blends without the no-sorter bit: the engine's
    /// main queue sorts it (`NiAlphaAccumulator::RegisterObject` 0x429B90), and so does the
    /// helper's table.
    sorted_blend: bool,
    /// A particle system (a `RenderPoints` draw): its particles go as an `INSTANCE_PARTICLES`
    /// record before each `INSTANCE_DRAW`, at the place of the engine's draw, and the table
    /// never draws it by itself (particles plan, step 2).
    points: bool,
    /// The frame of its last display in any scene ([`show_in_view`]), or [`u32::MAX`]. An
    /// instance with no display in the frame gets its moves and bones from [`reach_send`].
    displayed_frame: u32,
    /// A map scene made its record ([`map_record`]) and no world draw checked it yet. Its first
    /// world draw takes the full notes and counts what differs ([`MAP_CHECKS`]).
    map_made: MapMade,
    /// The alpha test of its map record ([`alpha_test_word`]).
    map_alpha: u32,
    /// What its first world draw found different so far: bits of `MAP_DIFF_*` (`consider`
    /// adds the handles and the class, `draw` the rest).
    map_diffs: u32,
    /// The helper has the instance's cast into the sun's shadow map off
    /// ([`capture::tag::INSTANCE_CAST`]). Its `INSTANCE` record sets the cast on
    /// ([`send_instance`]).
    cast_off: bool,
    /// The numbers of the last walk that visited it ([`Tables::reach_walks`]), and of the last
    /// that found it moved; 0 for none.
    walked: u32,
    walk_moved: u32,
}

/// A texture effect of the table's instances (an environment or a fog map, whose words hold no
/// projection when it moves in the play: `effect_chain`), by its address:
/// its words as the material record copies them, read at most once a frame, and a version
/// that grows when they change. An effect with a controller has a chain in place of its
/// projection words, and any other effect's projection follows its world transform
/// (`NiTextureEffect::UpdateWorldData` 0x6E3970 calls `UpdateProjection` 0x6E37C0), so a
/// move of a node above it changes the material of every shape it lights.
#[derive(Default)]
struct EffectWatch {
    words: [u32; crate::material_stream::EFFECT_SIGNATURE_WORDS],
    version: u32,
    frame: u32,
}

impl EffectWatch {
    /// The version of the effect in `frame`: `read` gives its words, at most once a frame.
    fn observe(&mut self, frame: u32, read: impl FnOnce() -> [u32; crate::material_stream::EFFECT_SIGNATURE_WORDS]) -> u32 {
        if self.version == 0 || self.frame != frame {
            self.frame = frame;
            let words = read();
            if self.version == 0 || words != self.words {
                self.words = words;
                self.version = self.version.wrapping_add(1).max(1);
            }
        }
        self.version
    }
}

/// The table's copy of the words of the texture effect `effect` (its `EffectWatch`), read
/// with no change to the watch. `None` when the table watches no such effect, or while the
/// table is open. For the count of the retained draws (`effect_cache_count`, W620).
pub fn watched_effect_words(
    mt: &MainThread,
    effect: usize,
) -> Option<[u32; crate::material_stream::EFFECT_SIGNATURE_WORDS]> {
    tables_try(mt)?.effects.get(&effect).map(|watch| watch.words)
}

/// The frames an effect stays in the watch list without a display of a shape it lights.
const EFFECT_FRAMES: u32 = 4096;

/// The property slots of `NiPropertyState` from `propAlpha` (+0x08) to `field_30` (+0x30).
const PROPERTY_SLOTS: usize = 11;

struct Tables {
    instances: HashMap<usize, Instance>,
    rejected: HashSet<usize>,
    next_id: u32,
    frame: u32,
    /// Grows when the handles of every instance need a check: the next draw of each takes
    /// the full path once.
    generation: u32,
    /// The draw in progress is of a retained shape: the shape and its id.
    pending: Option<(usize, u32)>,
    mode: Option<Mode>,
    /// The camera of the world scene in progress, for the effect checks at its end (mode
    /// gpu, `effect_chain::send_checks`).
    world_camera: usize,
    /// The kind of the scene in progress (`SCENE_*` of `link.rs`), for `skipped_display`.
    scene_kind: u32,
    /// Where the engine's displays of retained shapes go in the scene in progress.
    scene_route: Route,
    /// The view slot of the scene in progress (`view_slots`), or [`None`] for a scene that is
    /// not a view.
    scene_view: Option<u8>,
    /// The main view's list of displays ([`ShownList`]).
    shown: ShownList,
    light_records: u64,
    /// The displays the engine skipped, and the device values of the lights of the frame
    /// (built once a frame for each light, as the light manager builds its entry).
    skipped: u64,
    /// The scenes so far (`scene_begin`), and the one of the last `RETAINED_SCENE` record: one
    /// record at the start of each scene with a world (`world_scene`).
    scene_serial: u64,
    values_scene: u64,
    /// The frame of the last `RETAINED_SCENE` record and its values; the skipped shapes
    /// whose own ambient light or fog differed from them.
    scene_frame: u32,
    scene_values: (u32, Option<[u32; 4]>),
    scene_mixed: u64,
    /// The texture effects of the instances ([`EffectWatch`]), and the notes of the material
    /// of a sent instance because one of its effects changed.
    effects: HashMap<usize, EffectWatch>,
    effect_notes: u64,
    /// The instances marked for a new note because their material named a freed texture.
    texture_notes: u64,
    /// The notes that only the every-64th-frame turn made due and that found another
    /// material, by the groups of words that changed (`material_stream::GROUP_NAMES`): what
    /// that note catches that no event reports.
    periodic_changes: [u64; crate::material_stream::GROUPS],
    /// The bones of the instance in progress (`send_bones`), kept between the instances; the
    /// `INSTANCE_BONES` records, and the skinned instances hidden because their bones could
    /// not be made.
    scratch_bones: Vec<u8>,
    bone_records: u64,
    bone_failures: u64,
    /// The place records left out because the bones of the instance failed in that draw.
    places_without_bones: u64,
    /// The displays of skinned instances whose own ambient light or fog differed from the
    /// scene's values (the table draws them with the scene's).
    skin_scene_mixed: u64,
    /// The frame each light (by its index) was noted last: its values are made and its LIGHT
    /// record sent at most once a frame, whatever number of shapes it lights.
    light_noted: Vec<u32>,
    scratch_entry: [u32; E::SIZE / 4],
    scratch_lights: Vec<usize>,
    /// The keys of the lights of the shape in progress, kept between the shapes so that a
    /// display does not allocate.
    scratch_keys: Vec<u32>,
    /// The scratch buffers of [`reach_walk`], kept between its walks so that a frame with no
    /// cast change allocates nothing: the answer of each node above a shape read so far this
    /// walk ([`crate::animation::CastTest`], cleared at the walk's start), the path up from a
    /// shape to the first known answer (cleared per shape, inside
    /// `cast_withheld_by` of [`crate::animation`]), the instances to send after the walk's main
    /// loop, and the cast changes to write back into `instances`.
    scratch_cast_above: crate::ptr_hash::HashMap<usize, Option<crate::animation::CastWithheld>>,
    scratch_cast_path: Vec<usize>,
    scratch_sends: Vec<(usize, u32, Reach)>,
    scratch_cast_changes: Vec<(usize, bool)>,
    /// What each [`reach_walk`] visits, the number of the walk in progress or the last, from 1,
    /// and the root of the world scene that it read.
    reach_queue: ReachQueue,
    reach_walks: u32,
    reach_root: usize,
    fast_draws: u64,
    records: u64,
    /// The instance records sent again: for changed handles, and for changed values of
    /// the draw (the transform, the colours).
    handle_updates: u64,
    value_updates: u64,
    deletes: u64,
    /// The instances that ended with `sent` clear (`note_end`).
    ends_without_record: u64,
    /// The draws of particle instances sent as `INSTANCE_DRAW` records (particles plan, step 2).
    particle_draws: u64,
    /// The particle instances made (the log names the first 100).
    particle_instances_made: u64,
    rejected_by: [u64; REASONS],
    /// The draws that `consider` did not take, by the first cause: not a plain world draw
    /// of a retained class, no geometry handle, no material handle, the path off, the
    /// material not modelled.
    skipped_by: [u64; 5],
    /// A reset of a capture file asked for the prologue ([`prologue`]): the end of the next
    /// main view's world scene sends it, once.
    prologue_due: bool,
}

/// The main view's list of displays (form D, `INSTANCE_SHOWN`): the ids of the retained
/// instances that the engine displayed in a world or water scene into the back buffer since the
/// last send. A send goes at Present and at a read of the back buffer, whichever comes first,
/// and the list then starts again. Each send has a number; an instance keeps the number of the
/// send it joined last ([`Instance::listed_send`]), so it joins a send once.
///
/// The order of the ids is a part of the stream's contract (W535): the ids are in the order of
/// each instance's first display of the send, and an instance that leaves the list
/// ([`ShownList::remove`]) does not move the others. The helper draws the table's unsorted
/// draws in this order.
struct ShownList {
    ids: Vec<u32>,
    /// The number of the send in progress, from 1; 0 is never a number.
    send: u32,
    /// A scene of the list's kind began since the last send: the next send writes the list,
    /// even an empty one. Without such a scene (a load, mode off) no list goes.
    open: bool,
    /// The sends at Present and at a read of the back buffer, the ids sent, and the most ids
    /// of one send.
    sends: [u64; 2],
    ids_sent: u64,
    most: usize,
}

impl ShownList {
    const fn new() -> ShownList {
        ShownList {
            ids: Vec::new(),
            send: 1,
            open: false,
            sends: [0; 2],
            ids_sent: 0,
            most: 0,
        }
    }

    /// The instance joins the send in progress, once. A display before the list opened (a mode
    /// change in the middle of a scene) joins no list: the next send would carry it.
    fn add(&mut self, id: u32, listed_send: &mut u32) {
        if self.open && *listed_send != self.send {
            *listed_send = self.send;
            self.ids.push(id);
        }
    }

    /// The instance leaves the send in progress, if it joined it. The other ids keep their
    /// order (the contract of the list).
    fn remove(&mut self, id: u32, listed_send: &mut u32) {
        if *listed_send != self.send {
            return;
        }
        *listed_send = 0;
        if let Some(index) = self.ids.iter().position(|&listed| listed == id) {
            self.ids.remove(index);
        }
    }

    /// The list of the send in progress, when a scene of its kind began since the last send;
    /// the next send starts empty. `at_read`: the send is at a read of the back buffer.
    fn take(&mut self, at_read: bool) -> Option<Vec<u32>> {
        if !core::mem::take(&mut self.open) {
            return None;
        }
        let ids = core::mem::take(&mut self.ids);
        self.send = self.send.wrapping_add(1).max(1);
        self.sends[at_read as usize] += 1;
        self.ids_sent += ids.len() as u64;
        self.most = self.most.max(ids.len());
        Some(ids)
    }

    /// No list goes for the displays so far (mode off): the list is empty and closed.
    fn discard(&mut self) {
        self.ids.clear();
        self.open = false;
        self.send = self.send.wrapping_add(1).max(1);
    }

    fn line(&self) -> String {
        let sends = self.sends[0] + self.sends[1];
        format!(
            "main view list: {} sends at Present, {} at a read of the back buffer, {:.1} ids a send, the most {}",
            self.sends[0],
            self.sends[1],
            self.ids_sent as f64 / sends.max(1) as f64,
            self.most
        )
    }
}

/// The scene kinds whose displays join the main view's list, and whose displays may go into the
/// engine's main sorted queue ([`may_queue`]): the world camera on the world root or on the
/// water plane. The plugin gives no sorted-alpha scene on wgpu (`link_client::scene_kind`).
fn main_view_kind(kind: u32) -> bool {
    matches!(kind, SCENE_WORLD | SCENE_WATER)
}

/// A display in a scene of this kind and route joins the main view's list: the kind of
/// [`main_view_kind`] into the back buffer ([`Route::Main`]). A world scene into a texture (the
/// picture of a save) is not the main view.
fn lists_main_view(kind: u32, route: Route) -> bool {
    main_view_kind(kind) && route == Route::Main
}

static TABLES: MainCell<Option<Tables>> = MainCell::new(None);

/// The table, for the state summary: the id, `sent` and light list of each instance, the mode
/// and the generation. The note counts the records sent (`geometry_stream::state_part`). Not
/// `light_noted`: frames, which move by themselves.
pub fn state_part(mt: &MainThread) -> (crate::state_summary::Part, Option<Mode>, u32) {
    let t = tables(mt);
    let mut part = crate::state_summary::Part::default();
    let mut sent = 0;
    for instance in t.instances.values() {
        let mut words = vec![instance.id, instance.sent as u32];
        words.extend_from_slice(&instance.lights);
        part.add(&words);
        sent += instance.sent as u32;
    }
    let records: u64 = (*RECORD_COUNTS.get(mt))[RC_FIRST..=RC_MOVED_COLOURS].iter().sum();
    part.note = format!("sent {sent}, records sent {records}");
    (part, t.mode, t.generation)
}

/// [`tables`] when no open of them is live; [`None`] while one is. Before the first open the
/// table does not exist, and gives [`None`] too: it has no marks to clear then.
fn tables_try(mt: &MainThread) -> Option<Open<'_, Tables>> {
    TABLES.try_get(mt).and_then(|tables| tables.filter_map(Option::as_mut))
}

/// The table, for a holder of the proof of the main thread; made at the first open.
#[track_caller]
fn tables(mt: &MainThread) -> Open<'_, Tables> {
    TABLES.get(mt).map(|tables| {
        tables.get_or_insert_with(|| Tables {
            instances: HashMap::default(),
            rejected: HashSet::default(),
            next_id: 1,
            frame: 0,
            generation: 1,
            pending: None,
            mode: None,
            world_camera: 0,
            scene_kind: SCENE_OTHER,
            scene_route: Route::Main,
            scene_view: None,
            shown: ShownList::new(),
            light_records: 0,
            skipped: 0,
            scene_serial: 0,
            values_scene: u64::MAX,
            scene_frame: u32::MAX,
            scene_values: (0, None),
            scene_mixed: 0,
            effects: HashMap::default(),
            effect_notes: 0,
            texture_notes: 0,
            periodic_changes: [0; crate::material_stream::GROUPS],
            scratch_bones: Vec::new(),
            bone_records: 0,
            bone_failures: 0,
            places_without_bones: 0,
            skin_scene_mixed: 0,
            light_noted: Vec::new(),
            scratch_entry: [0; E::SIZE / 4],
            scratch_lights: Vec::new(),
            scratch_keys: Vec::new(),
            scratch_cast_above: Default::default(),
            scratch_cast_path: Vec::new(),
            scratch_sends: Vec::new(),
            scratch_cast_changes: Vec::new(),
            reach_queue: ReachQueue::default(),
            reach_walks: 0,
            reach_root: 0,
            fast_draws: 0,
            records: 0,
            handle_updates: 0,
            value_updates: 0,
            deletes: 0,
            ends_without_record: 0,
            particle_draws: 0,
            particle_instances_made: 0,
            rejected_by: [0; REASONS],
            skipped_by: [0; 5],
            prologue_due: false,
        })
    })
}

impl Instance {
    /// The records of the instance go again at its next draw: the `INSTANCE` record and its lights.
    fn records_again(&mut self) {
        self.sent = false;
        self.lights_due = true;
    }

    /// Notes the lights and the ambient light of a draw. True when their record must go: they
    /// changed, or it is due ([`Instance::lights_due`]).
    fn takes_lights(&mut self, lights: &[u32], ambient: u32) -> bool {
        if !self.lights_due && self.lights == lights && self.ambient == ambient {
            return false;
        }
        self.lights_due = false;
        self.lights.clear();
        self.lights.extend_from_slice(lights);
        self.ambient = ambient;
        true
    }

    /// An instance of a shape at its first draw: no record of it went yet.
    #[allow(clippy::too_many_arguments)]
    fn new(
        id: u32,
        class: u32,
        geometry: u32,
        material: u32,
        generation: u32,
        skinned: bool,
        live: bool,
        points: bool,
    ) -> Instance {
        Instance {
            id,
            class,
            geometry,
            material,
            rotation: [0; 12],
            software: false,
            stored: [0; 3],
            colours: [0; 14],
            bound: [0.0; 4],
            posed_bound: [0.0; 4],
            transform: [0; TRANSFORM_WORDS],
            lights: Vec::new(),
            ambient: 0xFF00_0000,
            lights_due: false,
            listed_send: 0,
            under_billboard: false,
            views_frame: 0,
            frame_views: 0,
            sent: false,
            relative: false,
            filled: false,
            generation,
            freed_mark: false,
            skinned,
            live,
            recheck: false,
            kind: 0,
            properties: [0; PROPERTY_SLOTS],
            checked: 0,
            effect_versions: [(0, 0); 2],
            sorted_blend: false,
            queued: u32::MAX,
            place_send: 0,
            draw_place_send: 0,
            points,
            displayed_frame: u32::MAX,
            map_made: MapMade::No,
            map_alpha: 0,
            map_diffs: 0,
            cast_off: false,
            walked: 0,
            walk_moved: 0,
        }
    }

    /// Its handles are current for the tables' `generation`: the next note is due again only
    /// after a raise or a mark, and the mark of path B (`texture_paths`) ends.
    fn handles_current(&mut self, generation: u32) {
        self.generation = generation;
        self.freed_mark = false;
    }

    /// The path of a freed texture (`texture_paths`) that alone makes the next note due, for
    /// the tables' `generation`. `other_due`: another cause makes the note due. `rechecked`:
    /// the recheck of this display gave another generation.
    fn texture_path(&self, generation: u32, other_due: bool, rechecked: bool) -> Option<usize> {
        (self.generation != generation && !other_due && !rechecked).then_some(if self.freed_mark {
            crate::texture_paths::FREED
        } else {
            crate::texture_paths::RAISE
        })
    }

    /// The helper draws it from its `INSTANCE_DRAW` record at the place of the engine's draw,
    /// never from its table: a sky instance, a weather drop, a particle system. The shadow map
    /// does not cast it.
    fn drawn_at_place(&self) -> bool {
        sky_table_class(self.class) || self.class == CLASS_WEATHER_PARTICLES || self.points
    }
}

impl Tables {
    /// The mode, from `NIRENDER_RETAINED` at the first call.
    fn mode(&mut self) -> Mode {
        *self.mode.get_or_insert_with(|| {
            crate::switches::parsed("NIRENDER_RETAINED", Mode::EXPECTED, Mode::parse).unwrap_or(Mode::Gpu)
        })
    }
}

/// The mode, from `NIRENDER_RETAINED` at the first call.
pub unsafe fn mode(mt: &MainThread) -> Mode {
    tables(mt).mode()
}

/// Sets the mode and returns the one before. A change of the mode sends the `INSTANCE`
/// record of each shape again at its next draw: the record says which mode draws it.
/// Engine-rules R18 (the skill wgpu-renderer-dev).
pub unsafe fn set_mode(mt: &MainThread, mode: Mode) -> Mode {
    let before = tables(mt).mode();
    // Drain the cell worker's events first: a shape it destroyed leaves the table.
    crate::worker_events::drain();
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.mode = Some(mode);
    // Only mode gpu writes the main view's list. In another mode the engine draws every shape,
    // and the helper, with no list, draws none of its table in the main view.
    if mode != Mode::Gpu {
        t.shown.discard();
    }
    if mode != before {
        // Write no mark here: the cell worker can free a kept shape at any time. In mode
        // gpu `draw` marks a shape again at its next draw; in another mode the display
        // clears a stale mark (`skipped_display_timed`).
        for instance in t.instances.values_mut() {
            instance.records_again();
        }
    }
    before
}

/// True for a class of object the plugin retains: the objects of the references, the
/// landscape, and class 0. Class 0 is a shape of the world scene under no root the classes
/// know: the actors and their parts, and objects hung elsewhere, skinned or not. The sky and
/// the weather's drops when their switches put them into the table.
pub fn class_retained(class: u32) -> bool {
    class == CLASS_OBJECT
        || class == CLASS_LANDSCAPE
        || class == CLASS_UNKNOWN
        || (sky_table_class(class) && sky_table_on())
        || (class == CLASS_WEATHER_PARTICLES && weather_table_on())
}

/// Sets or clears the mark of a retained shape.
unsafe fn mark(shape: usize, on: bool) {
    let flags: u16 = rd(shape, FLAGS);
    wr::<u16>(shape, FLAGS, if on { flags | RETAINED_BIT } else { flags & !RETAINED_BIT });
}

/// True when the retained path is in use: a mode other than off, and the matrices of the
/// draws are made by the plugin (the exact translations exist then).
unsafe fn enabled(mt: &MainThread) -> bool {
    mode(mt) != Mode::Off && crate::camera_space::own()
}

/// Forgets which instances were sent: for the start of a capture file from the stream, so
/// that the next draw of each sends its `INSTANCE` record into the file. The capture purges
/// the source textures too, so the handles of every instance get a check. The end of the next
/// main view's world scene sends the instances that its draws did not send (`prologue`),
/// unless `NIRENDER_CAPTURE_PROLOGUE=0`, which the reset reads each time.
pub unsafe fn reset(mt: &MainThread, cause: &str) {
    let prologue_on = crate::switches::on("NIRENDER_CAPTURE_PROLOGUE") != Some(false);
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    crate::log!("instances: the records go again: {cause}");
    if !prologue_on {
        crate::log!("capture: prologue: off (NIRENDER_CAPTURE_PROLOGUE=0)");
    }
    t.generation = t.generation.wrapping_add(1);
    for instance in t.instances.values_mut() {
        instance.records_again();
    }
    // The LIGHT records go again (`light_stream::reset`): the lights are noted again too.
    t.light_noted.clear();
    t.prologue_due = prologue_on;
    t.reach_queue.all_next();
}

/// Sends the ids of the instances (`INSTANCE_CENSUS`). The destroyed shapes that the cell
/// worker queued leave first, with their deletes; one that it destroys after the drain only
/// makes the list longer. So the helper holds no id that the list lacks, unless a delete was
/// lost.
///
/// # Safety
///
/// The caller does not hold the tables open: the drain and the list open them.
pub unsafe fn send_census(mt: &MainThread) {
    crate::worker_events::drain();
    if !capture::recording() {
        return;
    }
    let ids: Vec<u32> = tables(mt).instances.values().map(|instance| instance.id).collect();
    capture::instance_census(&ids);
}

/// MWSE_NATIVE_EVENT_PLAYER_CELL_CHANGED, on the main thread.
unsafe extern "C" fn player_cell_changed(_user: *mut core::ffi::c_void, _packet: *const core::ffi::c_void) {
    if let Some(t) = MainThread::here() {
        send_census(&t);
        tables(&t).reach_queue.all_next();
    }
}

/// A census at each cell change of the player, from MWSE's native event.
///
/// # Safety
///
/// As for `mwse_native::subscribe`: the listener is a function of this DLL, which stays loaded.
pub unsafe fn install_census() {
    use crate::mwse_native::{subscribe, NATIVE_EVENT_PLAYER_CELL_CHANGED};
    if let Err(error) = subscribe(NATIVE_EVENT_PLAYER_CELL_CHANGED, player_cell_changed) {
        crate::log!("instances: {error}: no census at a cell change");
    }
}

/// A scene of the game begins: the camera of the world scene is kept for the check at its
/// end.
pub unsafe fn scene_begin(mt: &MainThread, kind: u32, camera: usize, route: Route, view: u32) {
    crate::scene_kinds::begin(mt, kind);
    // The shapes destroyed on another thread leave the tables before any walk of the scene.
    crate::worker_events::drain();
    {
        let mut tables_open = tables(mt);
        let t = &mut *tables_open;
        t.scene_serial += 1;
        t.world_camera = if kind == SCENE_WORLD { camera } else { 0 };
        t.scene_kind = kind;
        t.scene_route = route;
        // `view` is the slot + 1 (`view_open`), 0 for a scene that is not a view.
        t.scene_view = view.checked_sub(1).map(|slot| slot as u8);
        if t.mode == Some(Mode::Gpu) && capture::recording() && lists_main_view(kind, route) {
            t.shown.open = true;
        }
    }
    if kind == SCENE_WORLD && camera != 0 {
        crate::animation::note_camera(mt, camera);
    }
    // A map tile records the shapes that cast (W437 (e')): before its cull, in SetCameraData.
    if kind == SCENE_LOCAL_MAP && camera != 0 && mode(mt) == Mode::Gpu {
        crate::map_casts::scene_begin(mt, camera);
    }
    // The lights of the world, the land grid and the marked cells go before the draws of the
    // world.
    if kind == SCENE_WORLD {
        crate::world_lights::send(mt);
        crate::land_grid::send(mt);
        crate::map_casts::world_scene(mt);
    }
}

/// A scene of the game ends. A view into a texture closes in the view table: it is one scene
/// (design 3.1). A view into the back buffer closes at the swap (`view_swap`). At the end of
/// the world scene the effect checks go (`effect_chain`).
pub unsafe fn scene_end(mt: &MainThread) {
    crate::map_casts::scene_end(mt);
    let (view, reach_camera) = {
        let mut tables_open = tables(mt);
        let t = &mut *tables_open;
        let camera = core::mem::replace(&mut t.world_camera, 0);
        let gpu = camera != 0 && t.mode() == Mode::Gpu && capture::recording();
        if gpu {
            crate::effect_chain::send_checks(mt, camera);
        }
        let main_view = gpu && t.scene_kind == SCENE_WORLD && t.scene_route == Route::Main;
        (t.scene_view.take(), if main_view { camera } else { 0 })
    };
    // Outside the tables: the hold applies the worker's events first, and they open them.
    if reach_camera != 0 {
        let due = core::mem::take(&mut tables(mt).prologue_due) && capture::file_takes_frames();
        main_view_end(due, || prologue(mt), || reach_send(mt, reach_camera));
    }
    if let Some(view) = view {
        if let Some(views) = VIEWS.get(mt).as_mut() {
            views.scene_end(view);
        }
    }
    crate::scene_kinds::end(mt);
}

/// The end of the main view's world scene in a capture: the prologue first when `prologue_due`,
/// then the reach send. The prologue sends the records of the instances that have none in the
/// helper. The cast test of the reach send then reads them too, so the first frame of the file
/// has their cast state (W863 item 13).
fn main_view_end(prologue_due: bool, prologue: impl FnOnce(), reach: impl FnOnce()) {
    if prologue_due {
        prologue();
    }
    reach();
}

/// What [`reach_send`] does for an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// Not checked: the frame displayed it, the helper has no record of it, the helper draws
    /// it at the place of the engine's draw, or it is out of the reach.
    Out,
    /// Checked: the helper has its values of this frame.
    Current,
    /// Its bones go (`send_bones`).
    Bones,
    /// Its moved transform goes (`reach_move`).
    Move,
}

/// True when a bound (the centre and the radius) comes within `reach` of `eye`.
fn within_reach(bound: [f32; 4], eye: [f32; 3], reach: f32) -> bool {
    let d: [f32; 3] = core::array::from_fn(|i| bound[i] - eye[i]);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - bound[3] <= reach
}

/// The cast test of [`reach_send`] reads the instance's shape: a record that the helper holds,
/// and no display of the shape in the main view's list of this frame (`main_send`, the number of
/// the list's send in progress while it is open). The engine's walk of the main world scene
/// reached a shape it listed, so the shape casts.
fn cast_tested(instance: &Instance, main_send: Option<u32>) -> bool {
    instance.filled && instance.sent && !instance.drawn_at_place() && main_send != Some(instance.listed_send)
}

/// The `INSTANCE_CAST` record that the answer `off` of the cast test needs: the new state when
/// it differs from the helper's. An instance with no record in the helper needs none: its
/// record sets the cast on.
fn cast_change(instance: &Instance, off: bool) -> Option<bool> {
    (instance.sent && off != instance.cast_off).then_some(off)
}

/// The work of [`reach_send`] for `instance` in `frame`, with the shape's world bound now.
/// `transform` reads the shape's world transform now. `shades` is the answer for a skinned one: its
/// shadow from a bound can be in the view. The bound of the last bones counts too: the helper
/// casts that pose until other bones come, and an actor that walked away from it would leave its
/// old shadow for the camera to find.
fn reach_work(
    instance: &Instance,
    frame: u32,
    bound: [f32; 4],
    eye: [f32; 3],
    reach: f32,
    shades: impl Fn([f32; 4]) -> bool,
    transform: impl FnOnce() -> [u32; TRANSFORM_WORDS],
) -> Reach {
    if instance.displayed_frame == frame || !instance.filled || !instance.sent || instance.drawn_at_place() {
        return Reach::Out;
    }
    if instance.skinned {
        return if shades(bound) || shades(instance.posed_bound) {
            Reach::Bones
        } else {
            Reach::Out
        };
    }
    if !within_reach(bound, eye, reach) {
        return Reach::Out;
    }
    if instance.transform != transform() {
        Reach::Move
    } else {
        Reach::Current
    }
}

/// The walks in which an instance gets every visit after a walk found it moved.
const MOVED_WALKS: u32 = 64;

/// When [`reach_walk`] number `walk` visits `instance` again: the actors with their rigid parts and
/// the loose objects (class 0) and what moved lately in every walk, the rest in its turn. So does
/// what is out of the world scene (an actor of a cell that the player left): nothing casts it.
fn next_visit(instance: &Instance, withheld: Option<crate::animation::CastWithheld>, walk: u32) -> Fate {
    let moved = instance.walk_moved != 0 && walk.wrapping_sub(instance.walk_moved) < MOVED_WALKS;
    let moves = instance.skinned || instance.class == CLASS_UNKNOWN || moved;
    if moves && withheld != Some(crate::animation::CastWithheld::Outside) {
        Fate::Every
    } else {
        Fate::Turns
    }
}

/// The counts of [`reach_send`], by `REACH_*`: the world scenes it ran in, the instances it
/// checked, the bones and the moves it sent, and the sends that failed.
static REACH_COUNTS: MainCell<[u64; 5]> = MainCell::new([0; 5]);
const REACH_SCENES: usize = 0;
const REACH_CHECKED: usize = 1;
const REACH_BONES: usize = 2;
const REACH_MOVES: usize = 3;
const REACH_FAILED: usize = 4;
/// The time of [`reach_send`] in the hold, and the scenes that got no hold.
static REACH_TICKS: MainCell<i64> = MainCell::new(0);
static REACH_NO_HOLD: MainCell<u64> = MainCell::new(0);
/// The instances of the table that the walks of [`reach_send`] visited (W866 4.R.1).
static REACH_WALKED: MainCell<u64> = MainCell::new(0);

/// The counts of the cast test of [`reach_send`] (W437 8.1, D1438).
struct CastCounts {
    /// The shapes tested in all walks.
    tested: u64,
    /// The last whole round of the turns: the instances that the cast leaves out, and their triangles, by
    /// [`crate::animation::CastWithheld::index`].
    withheld: [u64; crate::animation::CAST_REASONS],
    triangles: [u64; crate::animation::CAST_REASONS],
    /// The same two for the round in progress.
    round: ([u64; crate::animation::CAST_REASONS], [u64; crate::animation::CAST_REASONS]),
    /// The cast changes and the moves that an instance's turn found: each came up to
    /// `reach_queue::frames() - 1` walks late.
    late: u64,
    /// The `INSTANCE_CAST` records sent: off, then on.
    records: [u64; 2],
}

static CAST_COUNTS: MainCell<CastCounts> = MainCell::new(CastCounts {
    tested: 0,
    withheld: [0; crate::animation::CAST_REASONS],
    triangles: [0; crate::animation::CAST_REASONS],
    round: ([0; crate::animation::CAST_REASONS], [0; crate::animation::CAST_REASONS]),
    late: 0,
    records: [0; 2],
});

/// The triangles of a shape of a triangle list or of strips; 0 for another.
///
/// # Safety
///
/// `shape` points at a live `NiGeometry` of the draw kind `kind`.
unsafe fn shape_triangles(shape: usize, kind: u32) -> u64 {
    let data: usize = rd(shape, GEOMETRY_MODEL_DATA);
    if data == 0 || (kind != crate::link::DRAW_SHAPE && kind != crate::link::DRAW_STRIPS) {
        return 0;
    }
    u64::from(rd::<u16>(data, crate::gen::layouts::NiTriBasedGeomData::triangleCount))
}

/// The end of the main view's world scene in mode gpu, with the shadow map on:
/// - the cast test (W437 8.1, D1438): the helper's shadow map casts the whole table, so an
///   instance whose shape the engine's walk of the scene does not reach (`animation::CastTest`:
///   app-culled, under an app-culled node, not selected by a switch or a level of detail, under
///   no geometry, or outside the scene's graph) gets its cast off, and on again when the walk
///   reaches it. Only a change goes (`INSTANCE_CAST`). The test runs here, after the map scenes:
///   `map_casts` changes app culls during a map scene;
/// - the instances that no scene of the frame displayed, that cast, and that come within the
///   reach of the helper's shadow map from `camera`, send their moves; those whose shadow can be
///   in the view ([`crate::animation::ActorShadows`]) send their bones (W437 8.1, P1).
///
/// [`crate::reach_queue`] says which instances a walk visits: what moves in every one, the
/// statics in turns.
///
/// The walk runs under the worker's hold (`worker_events::hold`): no shape of the table is freed
/// during it.
unsafe fn reach_send(mt: &MainThread, camera: usize) {
    let reach = capture::helper_shadow_reach();
    let renderer = crate::engine::renderer();
    if reach <= 0.0 || renderer == 0 {
        tables(mt).reach_queue.no_walk();
        return;
    }
    debug_assert!(!crate::map_casts::scene_open(), "the cast test runs in a map scene");
    let eye: [f32; 3] = rd(camera, WORLD_TRANSLATION);
    let start = capture::ticks();
    let counts = crate::worker_events::hold(mt, || reach_walk(mt, renderer, camera, eye, reach));
    let totals = &mut *REACH_COUNTS.get(mt);
    match counts {
        Some(counts) => {
            for (total, n) in totals[REACH_CHECKED..].iter_mut().zip(counts) {
                *total += n;
            }
            totals[REACH_SCENES] += 1;
            *REACH_TICKS.get(mt) += capture::ticks() - start;
        }
        None => {
            tables(mt).reach_queue.no_walk();
            *REACH_NO_HOLD.get(mt) += 1;
        }
    }
}

/// The walk of [`reach_send`]: the counts from `REACH_CHECKED` on.
unsafe fn reach_walk(mt: &MainThread, renderer: usize, camera: usize, eye: [f32; 3], reach: f32) -> [u64; 4] {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let frame = t.frame;
    let main_send = t.shown.open.then_some(t.shown.send);
    let shadows = capture::helper_actor_shadows();
    t.reach_walks = t.reach_walks.wrapping_add(1).max(1);
    let walk = t.reach_walks;
    let root: usize = rd(camera, crate::gen::layouts::NiCamera::spScene);
    if core::mem::replace(&mut t.reach_root, root) != root {
        t.reach_queue.all_next();
    }
    let (visits, round_starts) = t.reach_queue.begin(crate::reach_queue::frames());
    *REACH_WALKED.get(mt) += visits.len() as u64;
    let cast_counts = &mut *CAST_COUNTS.get(mt);
    if round_starts {
        (cast_counts.withheld, cast_counts.triangles) = core::mem::take(&mut cast_counts.round);
    }
    let mut late = 0;
    let mut checked = 0;
    t.scratch_sends.clear();
    t.scratch_cast_changes.clear();
    let mut tested = 0;
    // `test` borrows the walk's scratch buffers on `t` (`above`, `path`): a frame with no new
    // chain to read costs no heap allocation here.
    let mut test = crate::animation::CastTest::new(mt, camera, &mut t.scratch_cast_above, &mut t.scratch_cast_path);
    for &visit in &visits {
        let shape = visit.shape;
        // The table's word comes first: a shape that left it may be freed.
        let Some(instance) = t.instances.get_mut(&shape).filter(|instance| instance.id == visit.id) else {
            t.reach_queue.settle(visit, Fate::Gone);
            continue;
        };
        if core::mem::replace(&mut instance.walked, walk) == walk {
            continue;
        }
        let in_turn = matches!(visit.from, Source::Turn(_));
        let reason = if cast_tested(instance, main_send) {
            tested += 1;
            test.withheld(shape)
        } else {
            None
        };
        if let Some(off) = cast_change(instance, reason.is_some()) {
            t.scratch_cast_changes.push((shape, off));
            late += u64::from(in_turn);
        }
        if let Some(reason) = reason {
            // The shadow map does not cast it: its moves and its bones can wait for its next
            // display, or for the walk that finds it reached.
            if in_turn || (round_starts && visit.from == Source::Every) {
                cast_counts.round.0[reason.index()] += 1;
                cast_counts.round.1[reason.index()] += shape_triangles(shape, instance.kind);
            }
            t.reach_queue.settle(visit, next_visit(instance, Some(reason), walk));
            continue;
        }
        let bound: [f32; 4] = rd(shape, WORLD_BOUND);
        let shades = |bound| shadows.in_world_view(mt, bound);
        match reach_work(instance, frame, bound, eye, reach, shades, || rd(shape, WORLD)) {
            Reach::Out => {}
            Reach::Current => checked += 1,
            work => {
                checked += 1;
                if work == Reach::Move {
                    instance.walk_moved = walk;
                    late += u64::from(in_turn);
                }
                t.scratch_sends.push((shape, instance.id, work));
            }
        }
        t.reach_queue.settle(visit, next_visit(instance, None, walk));
    }
    t.reach_queue.end(visits);
    cast_counts.tested += tested;
    cast_counts.late += late;
    for i in 0..t.scratch_cast_changes.len() {
        let (shape, off) = t.scratch_cast_changes[i];
        if let Some(instance) = t.instances.get_mut(&shape) {
            instance.cast_off = off;
            capture::instance_cast(instance.id, off);
            cast_counts.records[usize::from(!off)] += 1;
        }
    }
    let (mut bones, mut moves, mut failed) = (0, 0, 0);
    for i in 0..t.scratch_sends.len() {
        let (shape, id, work) = t.scratch_sends[i];
        let sent = if work == Reach::Bones {
            bones += 1;
            send_bones(mt, t, shape, id)
        } else {
            moves += 1;
            reach_move(mt, t, renderer, shape)
        };
        if !sent {
            failed += 1;
        }
    }
    [checked, bones, moves, failed]
}

/// Sends the moved transform of the instance of `shape` as its display would
/// (`display_work`): the matrix of the engine's conversion, the exact translation, and the
/// record. False when the exact translation cannot be made: the instance keeps its old values,
/// and its next display sends the move.
unsafe fn reach_move(mt: &MainThread, t: &mut Tables, renderer: usize, shape: usize) -> bool {
    let Some(exact) = crate::camera_space::exact_translation(mt, shape, 0) else {
        return false;
    };
    let Some(instance) = t.instances.get_mut(&shape) else {
        return false;
    };
    let transform: [u32; TRANSFORM_WORDS] = rd(shape, WORLD);
    crate::ports::renderer_frame::write_world_matrix(renderer, shape + WORLD);
    let world = crate::shape_stream::current_world(renderer);
    instance.rotation = core::array::from_fn(|i| world[i].to_bits());
    instance.transform = transform;
    instance.stored = [transform[9], transform[10], transform[11]];
    instance.bound = rd(shape, WORLD_BOUND);
    let relative = crate::camera_space::own();
    if instance.relative == relative {
        send_move(instance, exact);
    } else {
        instance.relative = relative;
        send_instance(mt, shape, instance, exact, relative, true);
    }
    t.records += 1;
    true
}

/// The groups of the table at a prologue ([`prologue`]), for its log line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PrologueCounts {
    /// The instances sent, the skinned ones among them, and the skinned ones whose bones failed
    /// (their `INSTANCE` record went).
    sent: u32,
    skinned: u32,
    no_bones: u32,
    /// The instances that the scene's draws sent (`sent` set).
    drawn: u32,
    /// The instances with no values of a draw: no record of them ever went.
    not_filled: u32,
    /// The instances that the helper draws at their place ([`Instance::drawn_at_place`]).
    at_place: u32,
    /// A note or the exact translation failed.
    failed: u32,
    /// The kept address does not hold the shape of the instance (R1 of verdict 1269).
    skipped: u32,
    /// The shape is in no scene graph that the engine draws ([`scene_roots`]).
    outside: u32,
    /// The triangles of the shapes in [`PrologueCounts::outside`], of the classes with a draw
    /// of the table.
    outside_triangles: u32,
    /// The shape's class has no draw of the table: particles and lines ([`ShapeCheck::NoDrawKind`]).
    no_table_draw: u32,
    /// A texture of the material needs the texture manager, which the prologue does not call
    /// under the hold ([`crate::material_stream::note_held`]).
    needs_manager: u32,
    /// A texture of the material is not in the capture file: its read between the holds failed,
    /// or it is new since the first pass.
    not_in_file: u32,
}

/// What the send of a checked instance did ([`prologue_send`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrologueSent {
    /// The record went. `posed` is false when the bones of a skinned instance did not go.
    Sent { posed: bool },
    /// A texture of the material needs the texture manager: nothing went.
    NeedsManager,
    /// A texture of the material is not in the capture file: nothing went.
    NotInFile,
    /// A note or the exact translation failed.
    Failed,
}

/// What the prologue does with an instance, before it reads the shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrologueGroup {
    Drawn,
    NotFilled,
    AtPlace,
    /// The prologue checks the shape and sends the instance.
    Candidate,
}

fn prologue_group(instance: &Instance) -> PrologueGroup {
    if instance.sent {
        PrologueGroup::Drawn
    } else if !instance.filled {
        PrologueGroup::NotFilled
    } else if instance.drawn_at_place() {
        PrologueGroup::AtPlace
    } else {
        PrologueGroup::Candidate
    }
}

/// An instance that the prologue checks, with the values of the table that the checks use.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    shape: usize,
    id: u32,
    /// The kind of its draw as the table has it, 0 when not known yet.
    kind: u32,
    geometry: u32,
    skinned: bool,
    displayed_frame: u32,
}

/// What the guard of a kept shape found ([`check_shape`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShapeCheck {
    /// The live shape of the instance: the kind of its draw and its model data.
    Live { kind: u32, model_data: usize },
    /// The shape of the instance, of a class whose draw the table does not take.
    NoDrawKind,
    /// The address holds no shape of the instance: a freed shape, another class, other data.
    NotTheShape,
}

/// The guard of a kept shape (R1 of verdict 1269), before any other read of it: the page is
/// readable, the vtable is one of a shape class, the model data has the vtable of a geometry
/// data class, and its serial (its address and its unique id) is the instance's geometry. The
/// serial lookup makes no serial. `kind` is the kind of draw that the table has, or 0.
///
/// # Safety
///
/// On the main thread, under the worker's hold: no shape of the table is freed during the call.
unsafe fn check_shape(mt: &MainThread, shape: usize, kind: u32, geometry: u32) -> ShapeCheck {
    use crate::gen::layouts::NiGeometryData as GD;
    use crate::shape_classes as classes;
    let Some(vtable) = classes::vtable_of(shape) else {
        return ShapeCheck::NotTheShape;
    };
    if !classes::is_shape(vtable) || !classes::readable(shape, NiGeometry::SIZE) {
        return ShapeCheck::NotTheShape;
    }
    let model_data: usize = rd(shape, GEOMETRY_MODEL_DATA);
    let data_live = classes::vtable_of(model_data).is_some_and(classes::is_data) && classes::readable(model_data, GD::SIZE);
    if !data_live {
        return ShapeCheck::NotTheShape;
    }
    let unique: u32 = rd(model_data, GD::uniqueID);
    if crate::geometry_stream::serial_of(mt, model_data as u32, unique) != Some(geometry) {
        return ShapeCheck::NotTheShape;
    }
    match classes::draw_kind(vtable) {
        Some(draw) if kind == 0 || kind == draw => ShapeCheck::Live { kind: draw, model_data },
        Some(_) => ShapeCheck::NotTheShape,
        None => ShapeCheck::NoDrawKind,
    }
}

/// Morrowind.exe's vtables lie in this range (its `.rdata`): a parent whose first word is
/// outside it is no node of the engine.
const ENGINE_VTABLES: core::ops::Range<usize> = 0x746000..0x7C0000;

/// The roots of the scene graphs that the engine draws: the game's world root, the scene and
/// camera roots of the cameras of the world controller, and the sky's root.
///
/// # Safety
///
/// On the main thread.
unsafe fn scene_roots(mt: &MainThread) -> Vec<usize> {
    use crate::gen::layouts::WorldController as WC;
    let mut roots = Vec::new();
    let game: usize = rd(TES3_GAME, 0);
    if game != 0 {
        roots.push(rd(game, GAME_WORLD_ROOT));
    }
    let controller: usize = rd(WORLD_CONTROLLER, 0);
    if controller != 0 {
        for field in [
            WC::worldCamera_sgRoot,
            WC::worldCamera_sgCameraRoot,
            WC::armCamera_sgRoot,
            WC::armCamera_sgCameraRoot,
            WC::menuCamera_sgRoot,
            WC::menuCamera_sgCameraRoot,
            WC::shadowCamera_sgRoot,
            WC::shadowCamera_sgCameraRoot,
            WC::splashscreenCamera_sgRoot,
            WC::splashscreenCamera_sgCameraRoot,
            WC::characterRenderTarget_sgRoot,
            WC::characterRenderTarget_sgCameraRoot,
        ] {
            roots.push(rd(controller, field));
        }
    }
    roots.push(crate::link_client::sky_root_now(mt));
    roots.retain(|&root| root != 0);
    roots
}

/// The top of the parent chain of a live shape, and the steps to it. The chain stops early at
/// a parent that cannot be read or that holds no vtable of the engine: `complete` is false then,
/// and the top is the last node that could be read.
struct ChainTop {
    top: usize,
    depth: usize,
    complete: bool,
}

unsafe fn chain_top(shape: usize) -> ChainTop {
    let mut chain = ChainTop {
        top: shape,
        depth: 0,
        complete: true,
    };
    while chain.depth < crate::parent_chain::GUARD {
        let parent: usize = rd(chain.top, PARENT);
        if parent == 0 {
            return chain;
        }
        let node = crate::shape_classes::vtable_of(parent).filter(|vtable| ENGINE_VTABLES.contains(vtable));
        if node.is_none() || !crate::shape_classes::readable(parent, NiAVObject::SIZE) {
            chain.complete = false;
            return chain;
        }
        chain.top = parent;
        chain.depth += 1;
    }
    chain.complete = false;
    chain
}

/// The class of an object of the engine, by its RTTI, with no call of the engine: each
/// `GetRTTI` of Morrowind.exe is `mov eax, imm32` and `ret` (110 of 110 in the IDA database),
/// and the function reads the RTTI from those bytes. "-" for other code or memory that cannot
/// be read.
///
/// # Safety
///
/// On the main thread, under the worker's hold.
unsafe fn class_name(object: usize) -> String {
    use crate::shape_classes::{readable, vtable_of, word_at};
    const MOV_EAX: u8 = 0xB8;
    const RET: u8 = 0xC3;
    let unknown = || String::from("-");
    let Some(vtable) = vtable_of(object) else {
        return unknown();
    };
    let Some(code) = word_at(vtable + crate::ports::ni::SLOT_GET_RTTI) else {
        return unknown();
    };
    if !readable(code, 6) || rd::<u8>(code, 0) != MOV_EAX || rd::<u8>(code, 5) != RET {
        return unknown();
    }
    let rtti: usize = rd(code, 1);
    let Some(name) = word_at(rtti + RTTI_NAME).filter(|&name| readable(name, 1)) else {
        return unknown();
    };
    core::ffi::CStr::from_ptr(name as *const core::ffi::c_char)
        .to_string_lossy()
        .into_owned()
}

/// The instances named in the session as outside the scene graphs: a line each, once.
static OUTSIDE_NAMED: MainCell<Option<HashSet<u32>>> = MainCell::new(None);
/// The most lines of the instances outside the scene graphs in a session.
const MOST_OUTSIDE_LINES: usize = 1024;

/// The triangles of the live shape of `candidate` when it is in no scene graph of `roots`
/// (0 for a class with no draw of the table), else [`None`]. Its first such prologue in the
/// session writes a line that names it (the owner's words on N1, W863).
///
/// # Safety
///
/// On the main thread, under the worker's hold, after [`check_shape`] found the shape.
unsafe fn outside_scene_graphs(mt: &MainThread, candidate: &Candidate, roots: &[usize], frame: u32) -> Option<u32> {
    use crate::gen::layouts::NiGeometryData as GD;
    use crate::gen::layouts::NiTriBasedGeomData as TBD;
    use crate::shape_classes as classes;
    let chain = chain_top(candidate.shape);
    if chain.complete && roots.contains(&chain.top) {
        return None;
    }
    let model_data: usize = rd(candidate.shape, GEOMETRY_MODEL_DATA);
    let tri_based = classes::vtable_of(candidate.shape).is_some_and(|vtable| classes::draw_kind(vtable).is_some());
    let triangles = if tri_based {
        u32::from(rd::<u16>(model_data, TBD::triangleCount))
    } else {
        0
    };
    let mut named_open = OUTSIDE_NAMED.get(mt);
    let named = named_open.get_or_insert_with(HashSet::default);
    if named.len() < MOST_OUTSIDE_LINES && named.insert(candidate.id) {
        let shown = match candidate.displayed_frame {
            u32::MAX => String::from("never"),
            shown => format!("frame {shown}"),
        };
        let top = if chain.complete {
            format!(
                "top 0x{:x} '{}' {}, depth {}",
                chain.top,
                crate::animation::node_name(chain.top),
                class_name(chain.top),
                chain.depth
            )
        } else {
            format!("no readable parent above 0x{:x}, depth {}", chain.top, chain.depth)
        };
        crate::log!(
            "capture: outside the scene graphs: instance {}, geometry {}, {triangles} triangles, shape 0x{:x} '{}' {}, data 0x{model_data:x} unique {}, {top}, shown last {shown}, frame now {frame}, ticks {}",
            candidate.id,
            candidate.geometry,
            candidate.shape,
            crate::animation::node_name(candidate.shape),
            class_name(candidate.shape),
            rd::<u32>(model_data, GD::uniqueID),
            capture::ticks()
        );
    }
    Some(triangles)
}

/// A candidate that passed the checks of the walk, with the kind of its draw and its model data.
type Checked = (Candidate, u32, usize);

/// The checks of the prologue's walk: the groups of the table, then for each candidate in the
/// order of the ids the guard (`check`), the test of the scene graphs (`outside`: the triangles
/// of an outside shape) and the class. Returns the counts and the candidates that passed.
fn prologue_candidates(
    mt: &MainThread,
    mut check: impl FnMut(&Candidate) -> ShapeCheck,
    mut outside: impl FnMut(&Candidate) -> Option<u32>,
) -> (PrologueCounts, Vec<Checked>) {
    let mut counts = PrologueCounts::default();
    let mut candidates = Vec::new();
    for (&shape, instance) in &tables(mt).instances {
        match prologue_group(instance) {
            PrologueGroup::Drawn => counts.drawn += 1,
            PrologueGroup::NotFilled => counts.not_filled += 1,
            PrologueGroup::AtPlace => counts.at_place += 1,
            PrologueGroup::Candidate => candidates.push(Candidate {
                shape,
                id: instance.id,
                kind: instance.kind,
                geometry: instance.geometry,
                skinned: instance.skinned,
                displayed_frame: instance.displayed_frame,
            }),
        }
    }
    candidates.sort_unstable_by_key(|candidate| candidate.id);
    let mut checked = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let found = check(&candidate);
        if found == ShapeCheck::NotTheShape {
            counts.skipped += 1;
            continue;
        }
        if let Some(triangles) = outside(&candidate) {
            counts.outside += 1;
            counts.outside_triangles += triangles;
            continue;
        }
        let ShapeCheck::Live { kind, model_data } = found else {
            counts.no_table_draw += 1;
            continue;
        };
        checked.push((candidate, kind, model_data));
    }
    (counts, checked)
}

/// The walk of the prologue: the checks ([`prologue_candidates`]), then the send (`send`) of
/// each candidate that passed.
fn prologue_walk(
    mt: &MainThread,
    check: impl FnMut(&Candidate) -> ShapeCheck,
    outside: impl FnMut(&Candidate) -> Option<u32>,
    mut send: impl FnMut(&Candidate, u32, usize) -> PrologueSent,
) -> PrologueCounts {
    let (mut counts, checked) = prologue_candidates(mt, check, outside);
    for (candidate, kind, model_data) in &checked {
        match send(candidate, *kind, *model_data) {
            PrologueSent::Failed => counts.failed += 1,
            PrologueSent::NeedsManager => counts.needs_manager += 1,
            PrologueSent::NotInFile => counts.not_in_file += 1,
            PrologueSent::Sent { posed } => {
                counts.sent += 1;
                if candidate.skinned {
                    counts.skinned += 1;
                    counts.no_bones += u32::from(!posed);
                }
            }
        }
    }
    counts
}

/// Sends an instance as its display would (`display_work`), without the display: the notes of
/// the material and the geometry, the `INSTANCE` record with the exact translation, and the
/// bones of a skinned instance. No controllers run, and no lights go: they go at its next
/// display. The material's note calls no texture manager and reads no texture into the file.
/// When a texture needs the manager or is not in the file, or when a note or the exact
/// translation fails, the instance stays unsent, and its next display sends it.
///
/// # Safety
///
/// On the main thread, under the worker's hold, after [`check_shape`] gave `kind` and
/// `model_data`; `renderer` is the live `NiDX8Renderer`. The tables are not open.
unsafe fn prologue_send(mt: &MainThread, renderer: usize, shape: usize, kind: u32, model_data: usize) -> PrologueSent {
    let Some(skinned) = tables(mt).instances.get(&shape).map(|instance| instance.skinned) else {
        return PrologueSent::Failed;
    };
    let property_state: usize = rd(shape, GEOMETRY_PROPERTY_STATE);
    let effect_state: usize = rd(shape, GEOMETRY_EFFECT_STATE);
    let material = match crate::material_stream::note_held(mt, renderer, property_state, effect_state) {
        Ok(material) => material,
        Err(crate::material_stream::HeldRefusal::NeedsManager) => return PrologueSent::NeedsManager,
        Err(crate::material_stream::HeldRefusal::NotInFile) => return PrologueSent::NotInFile,
    };
    let skin = if skinned { rd(shape, GEOMETRY_SKIN) } else { 0 };
    let geometry = crate::geometry_stream::note(mt, kind, model_data, skin, shape);
    if geometry == 0 || material == 0 || !crate::material_stream::last_modelled(mt) {
        return PrologueSent::Failed;
    }
    // A skinned instance keeps the identity and no bound in its record: its bones and its
    // bound go in `INSTANCE_BONES`.
    let exact = if skinned {
        [0.0; 3]
    } else {
        match crate::camera_space::exact_translation(mt, shape, 0) {
            Some(exact) => exact,
            None => return PrologueSent::Failed,
        }
    };
    let place = (!skinned).then(|| {
        let transform: [u32; TRANSFORM_WORDS] = rd(shape, WORLD);
        crate::ports::renderer_frame::write_world_matrix(renderer, shape + WORLD);
        let world = crate::shape_stream::current_world(renderer);
        let rotation: [u32; 12] = core::array::from_fn(|i| world[i].to_bits());
        (transform, rotation, rd::<[f32; 4]>(shape, WORLD_BOUND))
    });
    let colours = crate::shape_stream::material_values(property_state);
    let relative = crate::camera_space::own();
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let generation = t.generation;
    let Some(instance) = t.instances.get_mut(&shape) else {
        return PrologueSent::Failed;
    };
    if instance.kind == 0 {
        instance.kind = kind;
    }
    instance.geometry = geometry;
    instance.material = material;
    if let Some((transform, rotation, bound)) = place {
        instance.transform = transform;
        instance.rotation = rotation;
        instance.stored = [transform[9], transform[10], transform[11]];
        instance.bound = bound;
    }
    instance.colours = colours;
    instance.relative = relative;
    instance.sent = true;
    instance.handles_current(generation);
    let id = instance.id;
    send_instance(mt, shape, instance, exact, relative, true);
    t.records += 1;
    PrologueSent::Sent {
        posed: !skinned || send_bones(mt, t, shape, id),
    }
}

/// The first pass of the prologue, under the worker's hold: the textures that the materials of
/// the checked instances name and that the capture file wants, each once, with its device
/// texture. Each listed texture gets a reference, so that it lives until its read after the
/// hold ([`read_wanted_textures`]).
///
/// # Safety
///
/// On the main thread, under the worker's hold; `renderer` is the live `NiDX8Renderer`. The
/// tables are not open.
unsafe fn prologue_wanted(mt: &MainThread, renderer: usize, roots: &[usize], frame: u32) -> Vec<(usize, u32)> {
    let (_, checked) = prologue_candidates(
        mt,
        |candidate| check_shape(mt, candidate.shape, candidate.kind, candidate.geometry),
        |candidate| outside_scene_graphs(mt, candidate, roots, frame),
    );
    let mut wanted = Vec::new();
    for (candidate, _, _) in &checked {
        let property_state: usize = rd(candidate.shape, GEOMETRY_PROPERTY_STATE);
        let effect_state: usize = rd(candidate.shape, GEOMETRY_EFFECT_STATE);
        // A texture that needs the texture manager refuses the send of the second pass.
        let _ = crate::material_stream::wanted_textures(mt, renderer, property_state, effect_state, &mut wanted);
    }
    wanted.sort_unstable_by_key(|&(texture, _)| texture);
    wanted.dedup_by_key(|&mut (texture, _)| texture);
    for &(texture, _) in &wanted {
        crate::ports::ni::add_reference(texture);
    }
    wanted
}

/// Reads the textures of the prologue's first pass into the capture file, out of the worker's
/// hold, as the draws of a scene do, and gives back their references.
///
/// # Safety
///
/// On the main thread, out of the worker's hold; each texture has the reference of
/// [`prologue_wanted`].
unsafe fn read_wanted_textures(wanted: &[(usize, u32)]) {
    for &(texture, address) in wanted {
        capture::name_texture(texture, address);
        crate::ports::ni::release(texture);
    }
}

/// The prologue of a capture file (W863): at the end of the first main view's world scene
/// after a reset, each instance of the table that the scene did not send goes as its display
/// would send it, into the file and into the stream. So the replay's table at the file's start
/// is the live helper's table, also the casters out of the view.
///
/// Two passes run under the worker's hold, and the guard of each kept shape comes before any
/// other read of it in each. Under a hold, no engine call can take a lock: the material's note
/// calls no texture manager and reads no texture file. The first pass lists the textures that
/// the file wants. Between the holds the textures go into the file, before the records that
/// name them. The second pass sends. An instance whose shape is in no scene graph is named and
/// not sent. A census follows: the helper counts the listed ids that it does not hold.
///
/// # Safety
///
/// On the main thread, with the tables closed.
unsafe fn prologue(mt: &MainThread) {
    let renderer = crate::engine::renderer();
    if renderer == 0 {
        crate::log!("capture: prologue: no renderer; nothing sent");
        return;
    }
    let start = capture::ticks();
    let calls_before = crate::worker_events::held_calls();
    let walk_inputs = || (scene_roots(mt), tables(mt).frame);
    let wanted = crate::worker_events::hold(mt, || {
        let (roots, frame) = walk_inputs();
        prologue_wanted(mt, renderer, &roots, frame)
    });
    let Some(wanted) = wanted else {
        crate::log!("capture: prologue: no hold of the worker (a hold in progress, or its lock failed); nothing sent");
        send_census(mt);
        return;
    };
    read_wanted_textures(&wanted);
    let counts = crate::worker_events::hold(mt, || {
        let (roots, frame) = walk_inputs();
        prologue_walk(
            mt,
            |candidate| check_shape(mt, candidate.shape, candidate.kind, candidate.geometry),
            |candidate| outside_scene_graphs(mt, candidate, &roots, frame),
            |candidate, kind, model_data| prologue_send(mt, renderer, candidate.shape, kind, model_data),
        )
    });
    let ms = (capture::ticks() - start) as f64 * 1000.0 / capture::ticks_per_second() as f64;
    match counts {
        Some(c) => crate::log!(
            "capture: prologue: {} sent ({} skinned, {} of them with no bones), {} drawn by the scene, {} not filled, {} drawn at their place, {} failed, {} skipped: not the shape of the instance, {} outside the scene graphs ({} triangles), {} of a class with no draw of the table, {} with a texture that needs the texture manager, {} with a texture not in the file, {} textures read between the holds, {ms:.1} ms, {} calls into the worker's queue",
            c.sent,
            c.skinned,
            c.no_bones,
            c.drawn,
            c.not_filled,
            c.at_place,
            c.failed,
            c.skipped,
            c.outside,
            c.outside_triangles,
            c.no_table_draw,
            c.needs_manager,
            c.not_in_file,
            wanted.len(),
            crate::worker_events::held_calls() - calls_before
        ),
        None => crate::log!(
            "capture: prologue: no second hold of the worker (a hold in progress, or its lock failed); {} textures read, nothing sent",
            wanted.len()
        ),
    }
    send_census(mt);
}

/// How a map scene made an instance ([`map_record`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapMade {
    /// No map scene made it, or a world draw checked it.
    No,
    /// A shape that the map's tile shows.
    Drawn,
    /// A shape under a node that `map_casts` showed for the scene, whose render call it dropped.
    Dropped,
}

/// Why a map scene's display made no record ([`map_record`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapRefusal {
    /// The table is off, or no stream records.
    Off = 0,
    /// The table does not take the shape (`reject_reason`).
    Rejected = 1,
    /// `consider` made no instance: a note failed, or the material is not modelled.
    NotTaken = 2,
    /// The shape has no exact translation.
    Translation = 3,
}

/// The causes of [`MapRefusal`], for the report.
pub const MAP_REFUSALS: usize = 4;

/// The checks of a map record at its first world draw, one bit each.
const MAP_DIFF_GEOMETRY: u32 = 1;
const MAP_DIFF_MATERIAL: u32 = 2;
const MAP_DIFF_CLASS: u32 = 4;
const MAP_DIFF_PLACE: u32 = 8;
const MAP_DIFF_COLOURS: u32 = 16;
const MAP_DIFF_ALPHA_TEST: u32 = 32;
const MAP_DIFF_NAMES: [&str; 6] = ["geometry", "material", "class", "place", "colours", "alpha test"];

/// The first world draws of the map records ([`MapMade::Drawn`] in row 0, [`MapMade::Dropped`] in
/// row 1): the draws checked, the draws with any difference, then one count for each bit of
/// `MAP_DIFF_*`.
static MAP_CHECKS: MainCell<[[u64; 8]; 2]> = MainCell::new([[0; 8]; 2]);
/// The records that map scenes made, by [`MapMade`] (`Drawn`, `Dropped`).
static MAP_RECORDS: MainCell<[u64; 2]> = MainCell::new([0; 2]);

fn note_map_check(mt: &MainThread, made: MapMade, diffs: u32) {
    let row = usize::from(made == MapMade::Dropped);
    let mut checks = MAP_CHECKS.get(mt);
    checks[row][0] += 1;
    checks[row][1] += u64::from(diffs != 0);
    for (bit, count) in checks[row][2..].iter_mut().enumerate() {
        *count += u64::from(diffs & (1 << bit) != 0);
    }
}

/// The scene in progress is a tile of the local map.
fn in_map_scene(t: &Tables) -> bool {
    t.scene_kind == crate::link::SCENE_LOCAL_MAP
}

/// The alpha test of a property state, for the check of a map record: the test bit and the
/// function of the alpha property's flags, and its reference in bits 16 to 23. 0 without an
/// alpha property.
///
/// # Safety
///
/// `property_state` is 0 or a live `NiPropertyState`.
unsafe fn alpha_test_word(property_state: usize) -> u32 {
    use crate::gen::layouts::NiAlphaProperty as AP;
    let alpha: usize = if property_state != 0 {
        rd(property_state, NiPropertyState::propAlpha)
    } else {
        0
    };
    if alpha == 0 {
        return 0;
    }
    // Bit 9 turns the test on, bits 10 to 12 are its function (`NiAlphaProperty`).
    u32::from(rd::<u16>(alpha, AP::flags) & 0x1E00) | u32::from(rd::<u8>(alpha, AP::alphaTestRef)) << 16
}

/// The record of a shape that a map scene displays (`map_casts`, W437 (e')): the notes, the
/// instance, and its `INSTANCE` record with the values that a world draw of the shape gives it.
/// No place, no mark and no lights: the instance joins no view, and the table casts it into the
/// sun's shadow map from the next world scene on. The display's state push came first (the
/// Reviewer's C8), so the notes read the state of the draw. `Ok(true)` for a new record,
/// `Ok(false)` when the helper has the instance's values already.
///
/// The first world draw of the instance takes the full notes ([`seen`] leaves it out) and counts
/// what differs from this record (`MAP_CHECKS`); the values that differ go again as at any
/// change.
///
/// # Safety
///
/// On the main thread, inside the display of `shape` (a live `NiTriShape` or `NiTriStrips` that
/// is not skinned), after its state went to `renderer` (the live `NiDX8Renderer`).
pub unsafe fn map_record(
    mt: &MainThread,
    shape: usize,
    kind: u32,
    renderer: usize,
    class: u32,
    made: MapMade,
) -> Result<bool, MapRefusal> {
    if mode(mt) != Mode::Gpu || !capture::recording() {
        return Err(MapRefusal::Off);
    }
    {
        let t = tables(mt);
        if t.instances
            .get(&shape)
            .is_some_and(|instance| instance.filled && instance.sent)
        {
            return Ok(false);
        }
        if t.rejected.contains(&shape) {
            return Err(MapRefusal::Rejected);
        }
    }
    let property_state: usize = rd(shape, GEOMETRY_PROPERTY_STATE);
    let effect_state: usize = rd(shape, GEOMETRY_EFFECT_STATE);
    let geometry = crate::geometry_stream::note(mt, kind, rd(shape, GEOMETRY_MODEL_DATA), 0, shape);
    let material = crate::material_stream::note(mt, renderer, property_state, effect_state);
    consider(
        mt,
        shape,
        class_retained(class),
        false,
        false,
        class,
        geometry,
        material,
        property_state,
    );
    let Some((pending, _)) = take_pending(mt) else {
        let rejected = tables(mt).rejected.contains(&shape);
        return Err(if rejected {
            MapRefusal::Rejected
        } else {
            MapRefusal::NotTaken
        });
    };
    if pending != shape {
        return Err(MapRefusal::NotTaken);
    }
    let Some(exact) = crate::camera_space::exact_translation(mt, shape, 0) else {
        return Err(MapRefusal::Translation);
    };
    // The rows of the rotation as a world draw has them: the translation row is the only one
    // that depends on the scene's origin, and the record carries the exact translation.
    let transform: [u32; TRANSFORM_WORDS] = rd(shape, WORLD);
    crate::ports::renderer_frame::write_world_matrix(renderer, shape + WORLD);
    let world = crate::shape_stream::current_world(renderer);
    let colours = crate::shape_stream::material_values(property_state);
    let relative = crate::camera_space::own();
    let alpha = alpha_test_word(property_state);
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let Some(instance) = t.instances.get_mut(&shape) else {
        return Err(MapRefusal::NotTaken);
    };
    instance.kind = kind;
    instance.rotation = core::array::from_fn(|i| world[i].to_bits());
    instance.stored = rd(shape, WORLD_TRANSLATION);
    instance.transform = transform;
    instance.bound = rd(shape, WORLD_BOUND);
    instance.colours = colours;
    instance.relative = relative;
    instance.filled = true;
    instance.sent = true;
    instance.map_made = made;
    instance.map_alpha = alpha;
    instance.map_diffs = 0;
    send_instance(mt, shape, instance, exact, relative, true);
    t.records += 1;
    MAP_RECORDS.get(mt)[usize::from(made == MapMade::Dropped)] += 1;
    Ok(true)
}

/// The line of the map records for the report: the records that map scenes made, and the
/// checks of their first world draws.
fn map_report(mt: &MainThread) -> String {
    let records = *MAP_RECORDS.get(mt);
    let checks = *MAP_CHECKS.get(mt);
    let row = |name: &str, counts: &[u64; 8]| {
        let parts: Vec<String> = MAP_DIFF_NAMES
            .iter()
            .zip(&counts[2..])
            .map(|(name, count)| format!("{name} {count}"))
            .collect();
        format!(
            "{name}: {} first world draws, {} with a difference ({})",
            counts[0],
            counts[1],
            parts.join(", ")
        )
    };
    format!(
        "map records (W437 e'): {} of shapes the tile shows, {} of shapes under a shown door or light; {}; {}",
        records[0],
        records[1],
        row("shown", &checks[0]),
        row("dropped", &checks[1])
    )
}

/// The line of [`reach_send`] for the report, with the sizes of the lists of its queue.
unsafe fn reach_report(mt: &MainThread, [every, turns]: [usize; 2]) -> String {
    let c = *REACH_COUNTS.get(mt);
    let ms = *REACH_TICKS.get(mt) as f64 * 1000.0 / capture::ticks_per_second() as f64;
    format!(
        "reach sends (W437 P1): {} world scenes ({:.3} ms, {:.2} us each), {} with no hold; {} instances visited (now {} in every walk, {} in turns of {} walks, {} changes found in a turn); {} instances out of the frame's displays in the reach checked, {} bones sent, {} moves sent, {} failed; calls into the worker's queue during a hold {}",
        c[REACH_SCENES],
        ms,
        ms * 1000.0 / c[REACH_SCENES].max(1) as f64,
        *REACH_NO_HOLD.get(mt),
        *REACH_WALKED.get(mt),
        every,
        turns,
        crate::reach_queue::frames(),
        CAST_COUNTS.get(mt).late,
        c[REACH_CHECKED],
        c[REACH_BONES],
        c[REACH_MOVES],
        c[REACH_FAILED],
        crate::worker_events::held_calls()
    ) + "\n"
        + &cast_report(mt)
}

/// The line of the cast test of [`reach_send`] for the report.
unsafe fn cast_report(mt: &MainThread) -> String {
    let c = &*CAST_COUNTS.get(mt);
    let reasons: Vec<String> = crate::animation::CAST_REASON_NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| format!("{name} {} ({} triangles)", c.withheld[i], c.triangles[i]))
        .collect();
    format!(
        "cast test (W437 8.1): {} shapes tested; the last round of the turns left out {} instances ({} triangles): {}; records sent: {} off, {} on",
        c.tested,
        c.withheld.iter().sum::<u64>(),
        c.triangles.iter().sum::<u64>(),
        reasons.join(", "),
        c.records[0],
        c.records[1]
    )
}

/// The work of a destructor of a rendered texture that found the view table open
/// (`view_target_destroyed`): the targets whose slots wait for their keys to go. `view_open`
/// does it before it takes a slot.
static PENDING_TARGETS: MainCell<Vec<usize>> = MainCell::new(Vec::new());
/// The destructors whose work waited so.
pub static VIEW_TARGETS_WAITED: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The work that the destructors left (`PENDING_TARGETS`), before a slot is taken.
fn do_pending_destructors(mt: &MainThread) {
    let targets = core::mem::take(&mut *PENDING_TARGETS.get(mt));
    for target in targets {
        view_target_destroyed(mt, target);
    }
}

/// The instances under a billboard that a second view displayed in one frame, once for each
/// instance and frame: the helper saves the turn of each view of its own at its place, and
/// draws the shape there with it (W592).
pub static BILLBOARD_IN_TWO_VIEWS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// A billboard node of any mode is above the shape (`NiBillboardNode`). Mode 3 does not turn,
/// and no NIF block of the content has it (design 3.4a, the scan of 2026-11-03).
pub(crate) unsafe fn under_billboard(shape: usize) -> bool {
    let found = crate::parent_chain::first_answer(
        rd(shape, PARENT),
        crate::parent_chain::GUARD,
        |node| rd(node, PARENT),
        |node| crate::ports::ni::is_kind_of(node, crate::effect_chain::RTTI_BILLBOARD_NODE).then_some(()),
    );
    matches!(found, Ok(Some(())))
}

/// A display of the instance in the scene's view slot `view` ([`None`] for a scene that is not
/// a view: it counts as view 0) in the frame `frame`. With `shown`, the display is in the main
/// view's list ([`lists_main_view`]): the instance joins it. An instance under a billboard notes
/// the views of the frame ([`BILLBOARD_IN_TWO_VIEWS`]).
fn show_in_view(instance: &mut Instance, view: Option<u8>, frame: u32, shown: Option<&mut ShownList>) {
    instance.displayed_frame = frame;
    if let Some(shown) = shown {
        shown.add(instance.id, &mut instance.listed_send);
    }
    if !instance.under_billboard {
        return;
    }
    let bit = 1u32 << view.unwrap_or(crate::view_slots::MAIN_VIEW);
    if instance.views_frame != frame {
        instance.views_frame = frame;
        instance.frame_views = 0;
    }
    if instance.frame_views & bit == 0 {
        if instance.frame_views.count_ones() == 1 {
            BILLBOARD_IN_TWO_VIEWS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        instance.frame_views |= bit;
    }
}

/// A display of the instance of `shape` in the scene in progress, by `draw` or by the display
/// work ([`show_in_view`]): in a scene of [`lists_main_view`] the instance joins the main view's
/// list.
fn note_display(t: &mut Tables, shape: usize) {
    let Some(instance) = t.instances.get_mut(&shape) else { return };
    let shown = lists_main_view(t.scene_kind, t.scene_route).then_some(&mut t.shown);
    let listed = instance.listed_send;
    show_in_view(instance, t.scene_view, t.frame, shown);
    if instance.listed_send != listed {
        t.reach_queue.joined_view(shape, instance.id, instance.cast_off);
    }
}

/// True when the draw function of the instance is that of strips.
fn instance_strips(t: &Tables, shape: usize) -> bool {
    t.instances
        .get(&shape)
        .is_some_and(|instance| instance.kind == crate::link::DRAW_STRIPS)
}

/// Sends the bones of a skinned instance (`INSTANCE_BONES`) with the shape's world bound.
/// Returns false when the bones cannot be made: the instance leaves the main view's list then,
/// and is counted.
unsafe fn send_bones(mt: &MainThread, t: &mut Tables, shape: usize, id: u32) -> bool {
    let mut bones = core::mem::take(&mut t.scratch_bones);
    let software = crate::ports::draw::skinned_in_software(instance_strips(t, shape), rd(shape, GEOMETRY_MODEL_DATA));
    let result = crate::camera_space::skin_bones(mt, shape, rd(shape, GEOMETRY_SKIN), software, &mut bones);
    let sent = match result {
        Ok(count) => {
            let posed: [f32; 4] = rd(shape, WORLD_BOUND);
            capture::instance_bones(id, count, &posed, &bones);
            t.bone_records += 1;
            if let Some(instance) = t.instances.get_mut(&shape) {
                instance.posed_bound = posed;
            }
            true
        }
        Err(why) => {
            t.bone_failures += 1;
            if t.bone_failures <= 4 {
                crate::log!("instances: no bones for the skinned instance {id} (shape 0x{shape:x}): {why}; it leaves the main view's list");
            }
            if let Some(instance) = t.instances.get_mut(&shape) {
                t.shown.remove(instance.id, &mut instance.listed_send);
            }
            false
        }
    };
    t.scratch_bones = bones;
    sent
}

/// A device texture went away: the material handle of an instance can be stale. The next
/// draw of each instance notes its material and geometry again.
pub unsafe fn textures_changed(mt: &MainThread) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.generation = t.generation.wrapping_add(1);
    crate::texture_paths::raise(mt);
}

/// The frame of the instance tables (the numbers of `texture_paths`).
pub fn frame(mt: &MainThread) -> u32 {
    tables(mt).frame
}

/// The start of a draw of the engine: a pending draw that no shape record took (a skinned
/// shape whose palette failed) must not reach the next record.
pub unsafe fn begin_draw(mt: &MainThread) {
    tables(mt).pending = None;
}

/// The main view's list for the record of the frame's end (`capture::frame_end`): [`None`]
/// when no world or water scene into the back buffer began since the last send.
pub fn take_shown_list(mt: &MainThread) -> Option<Vec<u32>> {
    tables(mt).shown.take(false)
}

/// A read of the back buffer (`own_host`: a lock of it, or a copy out of it): the main view's
/// list goes before the read's record, so that the helper draws the picture that is read with
/// its own displays. The next displays start a new list.
pub fn send_shown_list(mt: &MainThread) {
    let Some(mut tables_open) = tables_try(mt) else {
        SHOWN_TABLES_BUSY.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        return;
    };
    let Some(ids) = tables_open.shown.take(true) else { return };
    drop(tables_open);
    // SAFETY: the main thread (the proof says so), in a read of the back buffer before the
    // read's own record (`own_host::read_target`).
    unsafe { capture::instance_shown(&ids) };
}

/// The reads of the back buffer that found the table open, so that their list waited for the
/// next send (the report's main view list line).
static SHOWN_TABLES_BUSY: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The end of a frame.
pub unsafe fn frame_tick(mt: &MainThread) {
    crate::worker_events::drain();
    // The change notes that Lua made on another thread (MWSE fires some events on the cell
    // worker): the main thread notes them here.
    let queued = OFF_THREAD_CHANGES
        .lock()
        .map(|mut q| core::mem::take(&mut *q))
        .unwrap_or_default();
    for address in queued {
        note_change(mt, address);
    }
    change_frame_end(mt);
    crate::material_stream::frame_end(mt);
    crate::effect_chain::frame_tick(mt);
    FRAME_DISPLAYS.get(mt).frame_end();
    crate::scene_kinds::frame_end(mt);
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.frame = t.frame.wrapping_add(1);
    // An effect that lit no displayed shape for a while goes; its address can be another
    // object's by now, and a watch made again reads it anew.
    if t.frame.is_multiple_of(EFFECT_FRAMES) {
        let now = t.frame;
        t.effects.retain(|_, watch| now.wrapping_sub(watch.frame) < EFFECT_FRAMES);
    }
    // The material handles that went and that no instance names leave the material table, and
    // the records that no instance names and no draw noted go by their age.
    if t.frame.is_multiple_of(crate::material_stream::SWEEP_FRAMES) {
        let in_use: HashSet<u32> = t.instances.values().map(|instance| instance.material).collect();
        crate::material_stream::sweep(mt, &in_use, t.frame);
    }
    drop(tables_open);
    view_present(mt);
}

/// The view slots of D82 ([`ViewTable`]), and the slots that retired and whose retirement is
/// not written yet: at Present `capture::frame_end` writes them after `FRAME_END`, and after a flush's record the
/// flush's caller does ([`write_flush_retirements`]).
static VIEWS: MainCell<Option<ViewTable>> = MainCell::new(None);
static RETIRED_VIEWS: MainCell<Vec<u8>> = MainCell::new(Vec::new());
/// The slots taken so far, for the rate of their log lines.
static VIEW_TAKES: MainCell<u64> = MainCell::new(0);

/// The take or forced flush number `n` (from 1) gets a log line: the first 64, then each power
/// of 2.
fn view_line_due(n: u64) -> bool {
    n <= 64 || n.is_power_of_two()
}

/// The words of a view key for a log line: the camera, the root, the target and the scenes of
/// the same texture key before it since the last flush (more than 0: a second slot for the key).
fn key_words(key: ViewKey) -> String {
    match key {
        ViewKey::Screen { camera } => format!("camera 0x{camera:x} into the back buffer"),
        ViewKey::Texture {
            camera,
            root,
            target,
            again,
        } => {
            format!(
                "camera 0x{camera:x}, root 0x{root:x}, target 0x{target:x}, again {again}{}",
                if again > 0 { " (a second slot for the key)" } else { "" }
            )
        }
    }
}

/// A scene starts: its view slot plus 1, for `SceneV1::view`, or 0 for a scene that is not a
/// view. 0 while the stream does not record: the slots retire only at a Present of the
/// recording (`view_present`). No scene is refused (design 3.1, the slot pressure):
/// - the retirements that waited for a recording stream go first, before any slot is taken;
/// - a slot taken back has its retirement written here, before the scene's record;
/// - a full table forces a flush: the open views into a texture close, the helper flushes at
///   `EVENT_FLUSH`, the second slots' retirements follow it, and the scene opens again.
///
/// A take of a slot and a forced flush each give a log line, at the rate of `view_line_due`.
pub fn view_open(mt: &MainThread, click: &Click) -> u32 {
    view_open_with_first(mt, click).0
}

/// [`view_open`] and, for a scene that repeats its texture key in the same flush, the slot of
/// the key's first scene plus 1 (else 0): the low byte of `SceneV1::repeat_walk`.
pub fn view_open_with_first(mt: &MainThread, click: &Click) -> (u32, u32) {
    if !capture::recording() {
        return (0, 0);
    }
    do_pending_destructors(mt);
    write_flush_retirements(mt);
    let mut views_open = VIEWS.get(mt);
    let views = views_open.get_or_insert_with(ViewTable::default);
    let mut opening = views.open(click);
    if opening == Opening::Full {
        let end = views.flush(true);
        if view_line_due(views.forced_flushes) {
            crate::log!("views: forced flush {} at frame {}: every slot is open or used since the last flush; {} views into a texture close", views.forced_flushes, views.frame(), end.closed);
        }
        let _lock = crate::sync::device_lock();
        // SAFETY: the stream records (checked above) and the device lock is held, so the
        // events go into the ring in the order of this thread's records.
        unsafe {
            capture::frame_event(crate::link::EVENT_FLUSH, 0, 0);
            for slot in end.retired {
                capture::frame_event(crate::link::EVENT_VIEW_RETIRE, slot as u32, 0);
            }
        }
        opening = views.open(click);
    }
    let Opening::Opened(opened) = opening else { return (0, 0) };
    if opened.taken_back {
        let _lock = crate::sync::device_lock();
        // SAFETY: as at the forced flush above.
        unsafe { capture::frame_event(crate::link::EVENT_VIEW_RETIRE, opened.slot as u32, 0) };
    }
    if opened.new {
        let mut takes = VIEW_TAKES.get(mt);
        *takes += 1;
        if let Some(key) = views.key(opened.slot).filter(|_| view_line_due(*takes)) {
            let back = if opened.taken_back { " (taken back)" } else { "" };
            crate::log!(
                "views: take {} at frame {}: slot {}{back}, scene kind {}, {}; {} slots in use",
                *takes,
                views.frame(),
                opened.slot,
                click.kind,
                key_words(key),
                views.in_use()
            );
        }
    }
    if opened.new {
        crate::view_options::taken(opened.slot);
    }
    if let Some(parts) = crate::view_options::scene(opened.slot, click) {
        // SAFETY: the caller is the scene start on the main thread; it writes the scene's own record next.
        unsafe { capture::frame_event(crate::link::EVENT_VIEW_OPTIONS, opened.slot as u32, parts) };
    }
    (opened.slot as u32 + 1, opened.first.map_or(0, |first| first as u32 + 1))
}

/// The view field of a scene on its route and the first slot of a repeat ([`view_open_with_first`]):
/// 0 and 0 for a scene on the engine's path, which the table does not serve (its displays set
/// no marks, `skipped_display`) and which takes no slot.
pub fn view_of_scene(mt: &MainThread, click: &Click, route: Route) -> (u32, u32) {
    if matches!(route, Route::Engine(_)) {
        return (0, 0);
    }
    view_open_with_first(mt, click)
}

/// The renderer's SwapBuffers, with the device's target (`None` for the back buffer): the open
/// views into it close in the view table.
pub fn view_swap(mt: &MainThread, target: Option<usize>) {
    if let Some(views) = VIEWS.get(mt).as_mut() {
        views.swap(target);
    }
}

/// A readback or a tile's copy runs the frame's work so far: the open views into a texture
/// close, and the second slots go. Their retirements wait for [`write_flush_retirements`] after
/// the flush's own record, so that the helper runs their views first.
pub fn view_flush(mt: &MainThread) {
    let Some(end) = VIEWS.get(mt).as_mut().map(|views| views.flush(false)) else {
        return;
    };
    RETIRED_VIEWS.get(mt).extend(end.retired);
}

/// After the record of a flush (`READ_PIXELS`, `COPY_TILE`, a copy of pixels), and before a
/// scene takes a slot: the retirements that wait. Those of a flush come after its record, so
/// that the helper runs their views first. Those that waited for a recording stream
/// (`view_target_destroyed`) can come after other records, even after another scene opened:
/// that is safe only because their slots' items ran before the retirement was queued.
pub fn write_flush_retirements(mt: &MainThread) {
    let _lock = crate::sync::device_lock();
    for slot in take_retired_views(mt) {
        // SAFETY: only a recording stream reaches the write (`write_record` checks it), and
        // the device lock is held.
        unsafe { capture::frame_event(crate::link::EVENT_VIEW_RETIRE, slot as u32, 0) };
    }
}

/// The renderer data of the rendered texture `target` is destroyed (rule 3 of the slot
/// pressure): the views into it lose their keys, before a new texture can take the same
/// address. A slot whose items ran retires at once; the others retire after the next flush
/// record or `FRAME_END` ([`ViewTable::target_gone`]). Without a recording stream the
/// retirements wait for the next point that writes them.
///
/// The engine can destroy a rendered texture while this module holds the view table: then the
/// work waits for the next `view_open` (`PENDING_TARGETS`), before any slot is taken, and
/// `VIEW_TARGETS_WAITED` counts it.
pub fn view_target_destroyed(mt: &MainThread, target: usize) {
    let Some(mut views_open) = VIEWS.try_get(mt) else {
        PENDING_TARGETS.get(mt).push(target);
        VIEW_TARGETS_WAITED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        return;
    };
    let retired = views_open.as_mut().map(|views| views.target_gone(target)).unwrap_or_default();
    drop(views_open);
    if retired.is_empty() {
        return;
    }
    if !capture::recording() {
        RETIRED_VIEWS.get(mt).extend(retired);
        return;
    }
    let _lock = crate::sync::device_lock();
    for slot in retired {
        // SAFETY: the stream records (checked above) and the device lock is held.
        unsafe { capture::frame_event(crate::link::EVENT_VIEW_RETIRE, slot as u32, 0) };
    }
}

/// The destructors of a rendered texture's renderer data off the main thread: their views keep
/// their slots until the 60-frame rule frees them.
pub static VIEW_TARGETS_OFF_MAIN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Present, the end of the frame (`frame_tick`): the views close in the view table, and the
/// second and idle slots retire.
fn view_present(mt: &MainThread) {
    let Some(end) = VIEWS.get(mt).as_mut().map(|views| views.present()) else {
        return;
    };
    RETIRED_VIEWS.get(mt).extend(end.retired);
}

/// The slots that retired and whose retirement is not written yet.
pub fn take_retired_views(mt: &MainThread) -> Vec<u8> {
    core::mem::take(&mut *RETIRED_VIEWS.get(mt))
}

/// The report line of the view slots.
fn view_report(mt: &MainThread) -> String {
    let views_open = VIEWS.get(mt);
    let Some(views) = views_open.as_ref() else {
        return "views: no scene yet".to_owned();
    };
    format!(
        "views: {} of {VIEW_SLOTS} slots in use, {} slots retired, {} root changes; {} second slots (at most {} in one flush), {} slots taken back, {} flushes forced, {} slots of a destroyed target ({} destructors off the main thread, {} waited for an open table); {} instances under a billboard displayed in two views of a frame ({} saves each view's turn)",
        views.in_use(),
        views.retired,
        views.root_changes,
        views.second_slots,
        views.most_second_in_flush,
        views.taken_back,
        views.forced_flushes,
        views.targets_gone,
        VIEW_TARGETS_OFF_MAIN.load(core::sync::atomic::Ordering::Relaxed),
        VIEW_TARGETS_WAITED.load(core::sync::atomic::Ordering::Relaxed),
        BILLBOARD_IN_TWO_VIEWS.load(core::sync::atomic::Ordering::Relaxed),
        crate::own_device::host_program()
    )
}

/// The shape is deleted (the destructor of `NiGeometry`): its instance goes, with a record
/// for the helper. `Instance::sent` does not say whether the helper holds the instance (a
/// reset clears it), and the helper ignores an id it does not hold, so the record always
/// goes. True when the shape was an instance.
pub unsafe fn forget(mt: &MainThread, shape: usize) -> bool {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.rejected.remove(&shape);
    if let Some(instance) = t.instances.remove(&shape) {
        t.note_end(&instance, "destroyed");
        if capture::recording() {
            capture::instance_delete(instance.id);
        }
        t.deletes += 1;
        return true;
    }
    false
}

/// The fast path of a draw, before the notes of the draw: true when the shape is a
/// retained instance whose handles need no check this frame. The handles of the draw are
/// then those of the instance, and the draw in progress is pending for `draw`.
pub unsafe fn seen(mt: &MainThread, shape: usize, kind: u32, class_out: &mut u32) -> Option<(u32, u32)> {
    // A destroy of a shape at this address that waits for the drain goes first (W589): the
    // shape here is then a new one, and the drain does not forget it.
    crate::worker_events::settle(mt, crate::worker_events::Key::Shape(shape));
    if mode(mt) != Mode::Gpu {
        return None;
    }
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let instance = t.instances.get_mut(&shape)?;
    // A change of MWSE's flag sends the geometry again, with the notes of the draw.
    let software = instance.skinned
        && crate::ports::draw::skinned_in_software(kind == crate::link::DRAW_STRIPS, rd(shape, GEOMETRY_MODEL_DATA));
    let software_changed = instance.software != software;
    instance.software = software;
    // An instance that a map scene made takes the full notes at its first world draw: the
    // check of its map record ([`map_record`]).
    if software_changed
        || !instance.filled
        || !instance.sent
        || instance.live
        || instance.generation != t.generation
        || instance.id.wrapping_add(t.frame) % CHECK_FRAMES == 0
        || instance.map_made != MapMade::No
    {
        return None;
    }
    *class_out = instance.class;
    t.pending = Some((shape, instance.id));
    t.fast_draws += 1;
    Some((instance.geometry, instance.material))
}

/// After the notes of a draw: decides if the shape is retained, and makes the draw in
/// progress pending for `draw` when it is. `property_state` and `effect_state` are those
/// of the renderer for the draw.
pub unsafe fn consider(
    mt: &MainThread,
    shape: usize,
    eligible: bool,
    skinned: bool,
    points: bool,
    class: u32,
    geometry: u32,
    material: u32,
    property_state: usize,
) {
    // As in `seen`: a waiting destroy at this address goes before the shape is noted (W589).
    crate::worker_events::settle(mt, crate::worker_events::Key::Shape(shape));
    let cause = if !eligible {
        Some(0)
    } else if geometry == 0 {
        Some(1)
    } else if material == 0 {
        Some(2)
    } else if !enabled(mt) {
        Some(3)
    } else if !crate::material_stream::last_modelled(mt) {
        Some(4)
    } else {
        None
    };
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    if let Some(cause) = cause {
        t.skipped_by[cause] += 1;
        return;
    }
    let map_scene = in_map_scene(t);
    if let Some(instance) = t.instances.get_mut(&shape) {
        instance.handles_current(t.generation);
        if instance.map_made != MapMade::No && !map_scene {
            instance.map_diffs |= (u32::from(instance.geometry != geometry) * MAP_DIFF_GEOMETRY)
                | (u32::from(instance.material != material) * MAP_DIFF_MATERIAL)
                | (u32::from(instance.class != class) * MAP_DIFF_CLASS);
        }
        if instance.geometry != geometry || instance.material != material || instance.class != class {
            instance.geometry = geometry;
            instance.material = material;
            instance.class = class;
            instance.sent = false;
            t.handle_updates += 1;
        }
        t.pending = Some((shape, instance.id));
        return;
    }
    if t.rejected.contains(&shape) {
        return;
    }
    let mut live = false;
    if let Some(reason) = reject_reason(shape, property_state, &mut live) {
        t.rejected.insert(shape);
        t.rejected_by[reason] += 1;
        return;
    }
    // A particle system changes its particles every frame: live from the start.
    if points {
        live = true;
        t.particle_instances_made += 1;
    }
    if points && t.particle_instances_made <= 100 {
        let text: usize = rd(shape, 8);
        let name = if text != 0 {
            core::ffi::CStr::from_ptr(text as *const core::ffi::c_char)
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        };
        let parent: usize = rd(shape, crate::gen::layouts::NiAVObject::parentNode);
        let parent_text: usize = if parent != 0 {
            rd(parent, crate::gen::layouts::NiObjectNET::name)
        } else {
            0
        };
        let parent_name = if parent_text != 0 {
            core::ffi::CStr::from_ptr(parent_text as *const core::ffi::c_char)
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        };
        crate::log!(
            "particles: instance {} of class {class}, '{name}' under '{parent_name}'",
            t.next_id
        );
    }
    // The engine changes the sky by writes of its vertices with a new revision, not with
    // controllers: a sky instance is live from the start.
    if sky_table_class(class) {
        live = true;
        let text: usize = rd(shape, 8);
        let name = if text != 0 {
            core::ffi::CStr::from_ptr(text as *const core::ffi::c_char)
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        };
        crate::log!("sky: instance {} of class {class}, '{name}'", t.next_id);
    }
    let id = t.next_id;
    t.next_id = t.next_id.wrapping_add(1).max(1);
    let generation = t.generation;
    let mut instance = Instance::new(id, class, geometry, material, generation, skinned, live, points);
    instance.under_billboard = under_billboard(shape);
    // The classification reads the shape as it is now: the notes before it are done.
    instance.checked = change_count(mt);
    t.instances.insert(shape, instance);
    t.reach_queue.made(shape, id);
    t.pending = Some((shape, id));
    // A shape that casts and that no map tile recorded (W437 (e')): the gap monitor.
    let casts = class == CLASS_OBJECT || (class == CLASS_UNKNOWN && !skinned);
    if casts && t.scene_kind == SCENE_WORLD {
        let x: f32 = rd(shape, crate::gen::layouts::NiAVObject::worldTransform_translation);
        let y: f32 = rd(shape, crate::gen::layouts::NiAVObject::worldTransform_translation + 4);
        let from_file = crate::map_casts::from_game_file(shape);
        if let Some((gaps, [cell_x, cell_y])) = crate::map_casts::note_world_instance(mt, x, y, from_file) {
            // The first gaps of a run name their shape and its parents, to find the kind of
            // shape that the tiles did not record.
            if gaps <= 16 {
                let mut names = vec![crate::animation::node_name(shape)];
                let mut node: usize = rd(shape, PARENT);
                while node != 0 && names.len() < 5 {
                    names.push(crate::animation::node_name(node));
                    node = rd(node, PARENT);
                }
                crate::log!(
                    "map casts: gap {gaps} in cell {cell_x},{cell_y} at ({x:.0}, {y:.0}): instance {id} of class {class}, under {}",
                    names.join(" < ")
                );
            }
        }
    }
}

/// Why the table does not take the shape yet, or [`None`] when it does. Each reason is a class
/// of shapes left on the engine's path: unfinished work, not a rule to keep (charter 1). `live`
/// is set when a controller on the shape or on a property changes it.
/// Engine-rules R1, R6, R7 (the skill wgpu-renderer-dev).
unsafe fn reject_reason(shape: usize, property_state: usize, live: &mut bool) -> Option<usize> {
    // A controller on the shape changes its data (a morpher, a UV controller): the shape is
    // live. A controller on a node above only moves the shape, and `skipped_display` moves
    // the instance in place.
    if rd::<usize>(shape, CONTROLLERS) != 0 {
        *live = true;
    }
    let above = crate::parent_chain::first_answer(
        rd(shape, PARENT),
        crate::parent_chain::GUARD,
        |node| rd(node, PARENT),
        |node| {
            if kind_rejected(node) {
                Some(REASON_NODE_KIND)
            } else {
                None
            }
        },
    );
    match above {
        Ok(Some(reason)) => return Some(reason),
        Ok(None) => {}
        Err(crate::parent_chain::ChainTooLong) => {
            crate::parent_chain::note_too_long("the table's reject test");
            return Some(REASON_CHAIN);
        }
    }
    if property_state != 0 {
        for slot in 0..STATE_COUNT {
            let property: usize = rd(property_state, STATE_FIRST + slot * 4);
            if property != 0 && rd::<usize>(property, CONTROLLERS) != 0 {
                // A flip, alpha or colour controller changes the material record: live.
                *live = true;
            }
        }
        // The test function of NiZBufferProperty is the NetImmerse enum, not D3DCMPFUNC:
        // 0 always, 1 less, 2 equal, 3 less or equal, 4 greater, 5 not equal, 6 greater or
        // equal, 7 never. With the test off (flags bit 0) the engine uses "always", so the
        // function counts only with the test on (engine-rules R1).
        let z: usize = rd(property_state, PS::propZBuffer);
        if z != 0 && rd::<u16>(z, PROPERTY_FLAGS) & 1 != 0 && !matches!(rd::<u32>(z, ZP::testFunction), 0 | 1 | 3 | 7) {
            return Some(REASON_DEPTH);
        }
    }
    // A texture effect is retained in any coordinate mode (engine-rules R24). The material record
    // holds the projection, or, when it moves in the play, names the chain the helper makes it from
    // (`effect_chain`).
    None
}

/// The switch of the sky (`NIRENDER_SKY`): 0 not read, 1 the census (`count`), 2 the sky's
/// instances in the table (the default; milestone 6).
static SKY_MODE: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
/// The sky shapes the census logged: once each.
static SKY_SEEN: MainCell<Vec<usize>> = MainCell::new(Vec::new());

fn sky_mode() -> u8 {
    use core::sync::atomic::Ordering::Relaxed;
    match SKY_MODE.load(Relaxed) {
        0 => {
            let mode = if crate::switches::choice("NIRENDER_SKY", &["count", "on"]) == Some("count") {
                1
            } else {
                2
            };
            SKY_MODE.store(mode, Relaxed);
            mode
        }
        mode => mode,
    }
}

/// True when the census of the sky is on.
pub fn sky_census_on() -> bool {
    sky_mode() == 1
}

/// True when the table takes the sky's shapes (milestone 6): each draw of a sky shape goes as
/// an `INSTANCE_DRAW` record in the place of the engine's shape record (`draw`).
pub fn sky_table_on() -> bool {
    sky_mode() == 2
}

/// The switch of the weather's shapes, the rain, snow and storm drops of class 9
/// (`NIRENDER_WEATHER`): 0 not read, 1 off (the default: the engine's
/// shape records), 2 the census (`count`), 3 the drops' instances in the
/// table (`on`), drawn as the sky's are.
static WEATHER_MODE: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

fn weather_mode() -> u8 {
    use core::sync::atomic::Ordering::Relaxed;
    match WEATHER_MODE.load(Relaxed) {
        0 => {
            let mode = match crate::switches::choice("NIRENDER_WEATHER", &["off", "count", "on"]) {
                Some("count") => 2,
                Some("on") => 3,
                _ => 1,
            };
            WEATHER_MODE.store(mode, Relaxed);
            mode
        }
        mode => mode,
    }
}

/// True when the census of the weather's shapes is on.
pub fn weather_census_on() -> bool {
    weather_mode() == 2
}

/// True when the table takes the weather's shapes: each draw of a drop goes as an
/// `INSTANCE_DRAW` record in the place of the engine's shape record (`draw`), as a sky shape's.
pub fn weather_table_on() -> bool {
    weather_mode() == 3
}

/// The draws of the weather instances go as `INSTANCE_DRAW` records (`nirender.weatherDraws`;
/// on when the table takes them): off, they go as the engine's shape records, for an A/B in one
/// session.
static WEATHER_DRAWS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// True when the draws of the weather instances go as `INSTANCE_DRAW` records.
pub fn weather_draws() -> bool {
    WEATHER_DRAWS.load(core::sync::atomic::Ordering::Relaxed)
}

/// Sets whether the draws of the weather instances go as `INSTANCE_DRAW` records.
pub fn set_weather_draws(on: bool) {
    WEATHER_DRAWS.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// What the table knows of a shape, for a log line: an instance (with its id and kind),
/// rejected, or not considered.
pub unsafe fn describe(mt: &MainThread, shape: usize) -> String {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    if let Some(instance) = t.instances.get(&shape) {
        format!(
            "instance {} (particles {}, class {}, live {})",
            instance.id, instance.points, instance.class, instance.live
        )
    } else if t.rejected.contains(&shape) {
        "rejected".to_string()
    } else {
        "not considered".to_string()
    }
}

/// True when the shape is a particle instance (`shape_stream::record` sends its particles
/// before its `INSTANCE_DRAW`).
pub unsafe fn is_points(mt: &MainThread, shape: usize) -> bool {
    tables(mt).instances.get(&shape).is_some_and(|instance| instance.points)
}

/// A class of the sky the table can take: the sky root's shapes in the world camera's walk.
/// The glare (class 8) draws in the first-person scene.
fn sky_table_class(class: u32) -> bool {
    (CLASS_SKY_DOME..=CLASS_SKY_OTHER).contains(&class)
}

/// The census of the sky (milestone 6, step 0) and of the weather's shapes (class 9): what the
/// table would say about a shape of those classes, without a mark or a skip; `what` names the
/// set in the log line ("sky", "weather"). Logs each shape once: the name, the class,
/// the handles, whether the material is modelled, the reject reason, live, the depth and alpha
/// flags, and the controllers on the shape, above it and on its properties.
pub unsafe fn sky_census(
    mt: &MainThread,
    what: &str,
    shape: usize,
    class: u32,
    plain_world_shape: bool,
    geometry: u32,
    material: u32,
    property_state: usize,
) {
    let seen = &mut *SKY_SEEN.get(mt);
    if seen.contains(&shape) {
        return;
    }
    seen.push(shape);
    let text: usize = rd(shape, 8);
    let name = if text != 0 {
        core::ffi::CStr::from_ptr(text as *const core::ffi::c_char)
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };
    let mut live = false;
    let reason = reject_reason(shape, property_state, &mut live);
    let (z_flags, z_function) = match if property_state != 0 {
        rd::<usize>(property_state, PS::propZBuffer)
    } else {
        0
    } {
        0 => (None, None),
        z => (Some(rd::<u16>(z, PROPERTY_FLAGS)), Some(rd::<u32>(z, ZP::testFunction))),
    };
    let alpha_flags = match if property_state != 0 {
        rd::<usize>(property_state, PS::propAlpha)
    } else {
        0
    } {
        0 => None,
        alpha => Some(rd::<u16>(alpha, PROPERTY_FLAGS)),
    };
    let mut node_controllers = 0;
    let mut node: usize = rd(shape, PARENT);
    for _ in 0..crate::parent_chain::GUARD {
        if node == 0 {
            break;
        }
        if rd::<usize>(node, CONTROLLERS) != 0 {
            node_controllers += 1;
        }
        node = rd(node, PARENT);
    }
    let property_controllers = if property_state != 0 {
        (0..STATE_COUNT)
            .filter(|slot| {
                let p: usize = rd(property_state, STATE_FIRST + slot * 4);
                p != 0 && rd::<usize>(p, CONTROLLERS) != 0
            })
            .count()
    } else {
        0
    };
    crate::log!(
        "{what} census: '{name}' class {class}, world shape {plain_world_shape}, geometry {geometry:#x}, material {material:#x}, modelled {}, reject {reason:?}, live {live}, zbuffer flags {z_flags:?} function {z_function:?}, alpha flags {alpha_flags:?}, controllers: shape {}, nodes above {node_controllers}, properties {property_controllers}",
        crate::material_stream::last_modelled(mt),
        rd::<usize>(shape, CONTROLLERS) != 0
    );
}

/// True when the run-time type of the node, or a base of it, is one of [`REJECTED_KINDS`].
unsafe fn kind_rejected(node: usize) -> bool {
    let mut rtti = crate::ports::ni::get_rtti(node);
    for _ in 0..16 {
        if rtti == 0 {
            return false;
        }
        let name: usize = rd(rtti, RTTI_NAME);
        if name != 0 {
            let text = core::ffi::CStr::from_ptr(name as *const core::ffi::c_char).to_bytes();
            if REJECTED_KINDS.iter().any(|kind| text.ends_with(kind)) {
                return true;
            }
        }
        rtti = rd(rtti, RTTI_BASE);
    }
    false
}

/// Takes the draw in progress when it is of a retained shape.
pub unsafe fn take_pending(mt: &MainThread) -> Option<(usize, u32)> {
    tables(mt).pending.take()
}

/// The causes of a rejection at the record, for the report: no geometry handle, no material
/// handle, a material the helper does not model, no exact translation.
static LATER_BY: MainCell<[u32; 4]> = MainCell::new([0; 4]);
const LATER_GEOMETRY: usize = 0;
const LATER_MATERIAL: usize = 1;
const LATER_NOT_MODELLED: usize = 2;
const LATER_TRANSLATION: usize = 3;

/// `reject_pending` with the cause counted.
unsafe fn reject_at_record(mt: &MainThread, t: &mut Tables, shape: usize, cause: usize) {
    (*LATER_BY.get(mt))[cause] += 1;
    t.reject_pending(shape, true);
}

/// The reject test at a turn of every 64th frame that no event made due (`display_work`).
/// A Lua write that no notifier reported and that rejects the shape (a depth function, a
/// controller) then reaches the table at the 64th frame, as every other write does. True
/// when the shape left the table. Else the live state is updated as at a recheck, but the
/// generation stays: a new generation would make every instance send its notes again.
unsafe fn periodic_reject(mt: &MainThread, t: &mut Tables, shape: usize, property_state: usize) -> bool {
    let rechecks = &mut *RECHECKS.get(mt);
    let mut live = false;
    if reject_reason(shape, property_state, &mut live).is_some() {
        rechecks[6] += 1;
        t.reject_pending(shape, true);
        return true;
    }
    if let Some(instance) = t.instances.get_mut(&shape) {
        if instance.live != live {
            rechecks[5] += 1;
        }
        instance.live = live || instance.live;
    }
    false
}

/// The lines of `Tables::note_end` in the log of a session; the report counts them all.
const MOST_END_LINES: u64 = 64;

impl Tables {
    /// An instance that the helper holds ends while `sent` is clear: the case in which a delete
    /// once did not go. The id is that of the helper's line of an orphan (`INSTANCE_CENSUS`).
    fn note_end(&mut self, instance: &Instance, how: &str) {
        if !instance.filled || instance.sent {
            return;
        }
        self.ends_without_record += 1;
        if self.ends_without_record <= MOST_END_LINES {
            crate::log!(
                "instances: instance {} {how} with no record since a reset: class {}, geometry {:#x}",
                instance.id,
                instance.class,
                instance.geometry
            );
        }
    }

    /// The shape of a pending draw turned out not retainable at the record (a kind of draw
    /// other than a shape, a picture of the Code Patch, no handle): it goes to the rejected
    /// set.
    unsafe fn reject_pending(&mut self, shape: usize, reason_later: bool) {
        mark(shape, false);
        // The record always goes, as in `forget`.
        if let Some(instance) = self.instances.remove(&shape) {
            self.note_end(&instance, "rejected");
            if capture::recording() {
                capture::instance_delete(instance.id);
            }
        }
        self.rejected.insert(shape);
        if reason_later {
            self.rejected_by[REASON_LATER] += 1;
        }
    }
}

/// See `Tables::reject_pending`.
pub unsafe fn reject_pending(mt: &MainThread, shape: usize, reason_later: bool) {
    tables(mt).reject_pending(shape, reason_later);
}

/// The records of a draw of a retained shape: the `INSTANCE` record when the values of the
/// draw differ from the retained ones or the record was not sent, then `INSTANCE_DRAW`.
/// `world` is the world matrix of the draw as the renderer has it (relative to the origin
/// of the scene when the plugin makes the matrices: `relative` is the flag of the shape
/// record), `effects` the stages of the texture effects of the draw and `fog` its fog, for
/// an `INSTANCE_DRAW` record.
/// Returns false when the shape has no exact translation (the draw then goes as a shape
/// record, and the shape is rejected), and in a scene of [`Route::Engine`] (the draw goes as
/// the engine's shape record, and the instance stays).
pub unsafe fn draw(
    mt: &MainThread,
    shape: usize,
    id: u32,
    world: &[f32; 16],
    relative: bool,
    colours: &[u32; 14],
    effects: Option<&[u32]>,
    fog: Option<[u32; 4]>,
    ambient: u32,
    lights: &[u32],
    bones: &[u8],
    bone_count: u32,
    queued: bool,
) -> bool {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    // A world scene into a target that the helper does not have: no table draws there, so the
    // engine's record draws the shape, as at the engine branch of `skipped_display_timed`.
    if matches!(t.scene_route, Route::Engine(_)) {
        return false;
    }
    let Some(instance) = t.instances.get_mut(&shape) else {
        return false;
    };
    if instance.class == CLASS_WEATHER_PARTICLES && !weather_draws() {
        return false;
    }
    // A skinned shape's world matrix is the identity (the palette has the transforms), so
    // only its colours and its first record send the instance again. In mode gpu the table
    // draws it with the bones of `send_bones`.
    let skinned = instance.skinned;
    // A sky instance goes as an `INSTANCE_DRAW` record at the place of the engine's draw (step
    // 2 of milestone 6): the helper draws it from its record there, in the stream's order. In
    // mode gpu the caller writes no shape record after it.
    // A particle instance goes the same way: its particles change every frame (step 2 of the
    // particles plan). A weather instance too: the drops blend, so they keep the stream's order.
    let gpu = t.mode == Some(Mode::Gpu) && !instance.drawn_at_place();
    let rotation: [u32; 12] = core::array::from_fn(|i| world[i].to_bits());
    let stored: [u32; 3] = if skinned { [0; 3] } else { rd(shape, WORLD_TRANSLATION) };
    let bound: [f32; 4] = if skinned { [0.0; 4] } else { rd(shape, WORLD_BOUND) };
    let changed = !instance.filled
        || instance.rotation != rotation
        || instance.stored != stored
        || instance.colours != *colours
        || instance.bound.map(f32::to_bits) != bound.map(f32::to_bits);
    if instance.map_made != MapMade::No {
        let place = instance.rotation != rotation
            || instance.stored != stored
            || instance.bound.map(f32::to_bits) != bound.map(f32::to_bits);
        let alpha = alpha_test_word(rd(shape, GEOMETRY_PROPERTY_STATE));
        let diffs = instance.map_diffs
            | (u32::from(place) * MAP_DIFF_PLACE)
            | (u32::from(instance.colours != *colours) * MAP_DIFF_COLOURS)
            | (u32::from(instance.map_alpha != alpha) * MAP_DIFF_ALPHA_TEST);
        note_map_check(mt, instance.map_made, diffs);
        instance.map_made = MapMade::No;
        instance.map_diffs = 0;
    }
    if changed || !instance.sent {
        let exact = if skinned {
            [0.0; 3]
        } else {
            let Some(exact) = crate::camera_space::exact_translation(mt, shape, 0) else {
                reject_at_record(mt, t, shape, LATER_TRANSLATION);
                return false;
            };
            exact
        };
        if instance.filled && changed {
            t.value_updates += 1;
            if t.value_updates <= 4 {
                let what = if instance.rotation != rotation {
                    "rotation"
                } else if instance.stored != stored {
                    "translation"
                } else {
                    "colours"
                };
                crate::log!("instances: the {what} of instance {id} changed (shape 0x{shape:x})");
            }
        }
        instance.rotation = rotation;
        instance.stored = stored;
        instance.colours = *colours;
        instance.bound = bound;
        instance.transform = rd(shape, WORLD);
        instance.filled = true;
        instance.sent = true;
        // In mode gpu the helper draws the instance from its table (the flag `BLOCK`).
        send_instance(mt, shape, instance, exact, relative, gpu);
        t.records += 1;
    }
    if gpu {
        // The helper draws the instance: the changes of its lights, and the main view's list.
        // From now on the engine does not display the shape (`skipped_display`).
        mark(shape, true);
        if instance.takes_lights(lights, ambient) {
            capture::instance_lights(id, lights, ambient);
            t.light_records += 1;
        }
        // A skinned instance whose bones cannot be made joins no main view's list (`send_bones`)
        // and writes no place: the helper draws it in no view of this frame.
        let posed = !skinned || send_bones(mt, t, shape, id);
        if posed {
            note_display(t, shape);
        }
        write_place(mt, t, shape, id, posed, queued);
        return true;
    }
    capture::instance_draw(id, ambient, effects, fog, lights, bones, bone_count, queued);
    if instance.points {
        t.particle_draws += 1;
    }
    true
}

/// The place of a table draw (the first one, or one after a change), which does not go through
/// `skipped_display`. In a scene of [`Route::Places`] every displayed shape has its place. In a
/// scene of the main view's list ([`lists_main_view`]) a draw of the flush (`queued`) has its
/// place there, as `flush_place` gives it from the next display on: the helper does not draw a
/// listed blend without one (W636). The helper draws a blend at each of its places, so this
/// place goes only to a shape that has none in the send in progress, and `flush_place` adds
/// none to it in that send. A read of the back buffer starts a new send, whose picture needs
/// its own place. A skinned instance whose bones failed (`posed` false) writes none, and is
/// counted in a scene of [`Route::Places`].
///
/// Both use the number of the send only while the list is open. A closed list (after a read of
/// the back buffer or a change to mode gpu in the middle of a scene) keeps its number for the
/// next picture. A shape drawn on a closed list is in no list, so this place is not written
/// there. The limit: if the list opens later in the same picture, a shape that was displayed
/// while it was closed can get a second place from a display or a draw.
unsafe fn write_place(mt: &MainThread, t: &mut Tables, shape: usize, id: u32, posed: bool, queued: bool) {
    if t.scene_route != Route::Places {
        if !lists_main_view(t.scene_kind, t.scene_route) || !t.shown.open || !posed || !queued {
            return;
        }
        let send = t.shown.send;
        let Some(instance) = t.instances.get_mut(&shape).filter(|i| i.place_send != send) else {
            return;
        };
        instance.place_send = send;
        instance.draw_place_send = send;
        capture::instance_queued(id);
        QUEUE_COUNTS.get(mt)[1] += 1;
        return;
    }
    if !posed {
        t.places_without_bones += 1;
    } else if queued {
        capture::instance_queued(id);
        QUEUE_COUNTS.get(mt)[1] += 1;
    } else {
        capture::instance_walk(id);
        *VIEW_PLACES.get(mt) += 1;
    }
}

/// A move of a sent instance goes as `INSTANCE_MOVE`; with `NIRENDER_COMPACT_MOVES=check` also
/// as the whole `INSTANCE` record, and the helper compares the values of the two.
fn compact_moves_check() -> bool {
    static CHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CHECK.get_or_init(|| crate::switches::choice("NIRENDER_COMPACT_MOVES", &["1", "check"]) == Some("check"))
}

/// Sends the `INSTANCE_MOVE` record of a sent instance: its rotation, its exact translation,
/// its stored translation and its bound.
unsafe fn send_move(instance: &Instance, exact: [f64; 3]) {
    let mut words = [0u32; capture::tag::INSTANCE_MOVE_WORDS];
    words[0] = instance.id;
    words[1..13].copy_from_slice(&instance.rotation);
    for (i, value) in exact.iter().enumerate() {
        let bits = value.to_bits();
        words[13 + i * 2] = bits as u32;
        words[14 + i * 2] = (bits >> 32) as u32;
    }
    words[19..22].copy_from_slice(&instance.stored);
    words[22..26].copy_from_slice(&instance.bound.map(f32::to_bits));
    capture::instance_move(&words);
}

/// Sends the words of the `INSTANCE` record of an instance of the mode gpu. The record sets the
/// instance's cast on in the helper.
/// Sends the INSTANCE record of `instance` from its fields (the one writer of the record).
/// `block`: the helper draws the instance from its table (mode gpu). The flag `RELATIVE` is as
/// the shape record of the draw has it: the helper takes the translation of the two the same
/// way; a skinned instance has the flag `SKINNED` and an identity world. The record turns the
/// helper's cast of the instance on (`tag::INSTANCE_CAST`), so the plugin's `cast_off` goes
/// back to false with it: a later change to off is then sent (`cast_change`).
unsafe fn send_instance(
    mt: &MainThread,
    shape: usize,
    instance: &mut Instance,
    exact: [f64; 3],
    relative: bool,
    block: bool,
) {
    instance.cast_off = false;
    // The engine's own mark of the sorter, from the alpha property of the shape's state, as
    // the display reads it.
    let property_state: usize = rd(shape, GEOMETRY_PROPERTY_STATE);
    let sorted = property_state != 0 && alpha_sorts(rd(property_state, PS::propAlpha));
    let flags = if relative { crate::shape_stream::RELATIVE } else { 0 }
        | if block { BLOCK } else { 0 }
        | if instance.skinned { crate::shape_stream::SKINNED } else { 0 }
        | if sorted { SORTED_BLEND } else { 0 };
    let mut words = [0u32; capture::tag::INSTANCE_HEAD_WORDS];
    words[0] = instance.id;
    words[1] = instance.class;
    words[2] = flags;
    words[3] = instance.geometry;
    words[4] = instance.material;
    words[5..17].copy_from_slice(&instance.rotation);
    for (i, value) in exact.iter().enumerate() {
        let bits = value.to_bits();
        words[17 + i * 2] = bits as u32;
        words[18 + i * 2] = (bits >> 32) as u32;
    }
    words[23..26].copy_from_slice(&instance.stored);
    words[26..40].copy_from_slice(&instance.colours);
    words[40..44].copy_from_slice(&instance.bound.map(f32::to_bits));
    let name_at: usize = rd(shape, 8);
    let name: &[u8] = if name_at != 0 {
        core::ffi::CStr::from_ptr(name_at as *const core::ffi::c_char).to_bytes()
    } else {
        &[]
    };
    (*RECORD_COUNTS.get(mt))[RC_NAME_BYTES] += name.len().min(96) as u64;
    capture::instance(&words, &name[..name.len().min(96)]);
}

/// The lights of an effect state that the light manager can turn on for a draw: not an
/// ambient light; in the order of the manager's list (the last of the state first). A light
/// that is off or too dim stays in the list: its record has zero colours
/// (`note_light_once`), so that it gives light again when it is turned on, with no new work
/// of the instance. The light manager's other gates (`setState` 0x6BB200: the replace mode
/// of the base map, the lighting mode with `useAmbientDiffuse` for `updateLights` 0x6BB6C0)
/// are rules of the helper's material (`host/src/material.rs`, `derive`): the lights are sent,
/// and a material that the engine lights with no lights does not use them.
unsafe fn state_lights(effect_state: usize, out: &mut Vec<usize>) {
    out.clear();
    if effect_state == 0 {
        return;
    }
    let mut iter: usize = rd(effect_state, DES::lights);
    let mut dropped = 0;
    while iter != 0 {
        let light: usize = rd(iter, DL::effect);
        iter = rd(iter, DL::next);
        if light == 0 {
            continue;
        }
        if crate::ports::light_manager::light_get_type(light) == 0 {
            continue;
        }
        if out.len() == MOST_LIGHTS {
            dropped += 1;
            continue;
        }
        out.push(light);
    }
    crate::light_stream::note_dropped(crate::light_stream::Cap::ShapeLights, dropped, MOST_LIGHTS);
    out.reverse();
}

/// The highest light index noted (the indexes of the lights of the game are small numbers).
const MOST_LIGHT_INDEX: usize = 1 << 20;

/// Notes a light of the game once a frame: its device light as the light manager builds its
/// entry, and its LIGHT record when the values changed (`light_stream::note_values`). Keyed
/// by the index of the light, an array and not a hash: a frame notes each light of each
/// retained shape.
unsafe fn note_light_once(mt: &MainThread, t: &mut Tables, light: usize, key: u32) {
    let counts = &mut *LIGHT_COUNTS.get(mt);
    counts[LC_NOTES] += 1;
    let k = key as usize;
    if k >= MOST_LIGHT_INDEX {
        return;
    }
    if t.light_noted.len() <= k {
        t.light_noted.resize(k + 1, u32::MAX);
    }
    if t.light_noted[k] == t.frame {
        return;
    }
    t.light_noted[k] = t.frame;
    counts[LC_BUILT] += 1;
    let entry = t.scratch_entry.as_mut_ptr() as usize;
    core::ptr::write_bytes(entry as *mut u8, 0, E::SIZE);
    wr::<u32>(entry, E::revisionId, !rd::<u32>(light, L::revisionID));
    crate::ports::light_manager::light_entry_update(entry, light);
    let mut values: [u32; 26] = rd(entry, E::d3dLight);
    // A light that is off or too dim gives no light, as the light manager does not turn it on
    // for a draw: the instances keep its key, and the record has zero colours.
    if rd::<u8>(light, L::enabled) == 0
        || rd::<f32>(light, L::dimmer) < f32::from_bits(crate::ports::light_manager::MIN_DIMMER)
    {
        values[crate::light_stream::COLOUR_WORDS].fill(0);
        counts[LC_DARK] += 1;
    }
    if crate::light_stream::note_values(mt, key, &values, crate::link_client::point_light_radius(light)) {
        counts[LC_SENT] += 1;
    }
}

/// The counts of the instance records, by `RC_*`: why a record went (the first
/// send or a new handle; a move of the transform; the bound alone; the colours alone; a move
/// and the colours), whether a moved instance is live or not; the bytes of the names; the
/// records that went as `INSTANCE_MOVE`.
static RECORD_COUNTS: MainCell<[u64; 9]> = MainCell::new([0; 9]);
const RC_FIRST: usize = 0;
const RC_MOVED: usize = 1;
const RC_BOUND: usize = 2;
const RC_COLOURS: usize = 3;
const RC_MOVED_COLOURS: usize = 4;
const RC_LIVE: usize = 5;
const RC_STILL: usize = 6;
const RC_NAME_BYTES: usize = 7;
const RC_COMPACT_MOVES: usize = 8;
/// The time from the decision to send a record to its end, on the main thread: the matrix
/// (the engine's conversion of the world transform), the exact translation, the record.
static RECORD_TICKS: MainCell<[i64; 3]> = MainCell::new([0; 3]);

unsafe fn note_record_cause(mt: &MainThread, instance: &Instance, moved: bool, bound: bool, colours: bool) {
    let c = &mut *RECORD_COUNTS.get(mt);
    let cause = match (instance.sent, moved, bound, colours) {
        (false, ..) => RC_FIRST,
        (true, true, _, false) => RC_MOVED,
        (true, true, _, true) => RC_MOVED_COLOURS,
        (true, false, true, false) => RC_BOUND,
        _ => RC_COLOURS,
    };
    c[cause] += 1;
    if instance.sent && moved {
        c[if instance.live { RC_LIVE } else { RC_STILL }] += 1;
    }
}

pub unsafe fn record_report(mt: &MainThread) -> String {
    let c = *RECORD_COUNTS.get(mt);
    let parts = (*RECORD_TICKS.get(mt)).map(|t| t as f64 * 1000.0 / capture::ticks_per_second() as f64);
    let ms: f64 = parts.iter().sum();
    let total: u64 = c[RC_FIRST..=RC_MOVED_COLOURS].iter().sum();
    format!(
        "instance records: {} ({:.3} ms, {:.2} us each: the matrix {:.3} ms, the exact translation {:.3}, the record {:.3}); first or new handle {}, moved {}, bound alone {}, colours alone {}, moved and colours {}; the moved: live {}, not live {}; name bytes {}; as INSTANCE_MOVE {}",
        total,
        ms,
        ms * 1000.0 / total.max(1) as f64,
        parts[0],
        parts[1],
        parts[2],
        c[RC_FIRST],
        c[RC_MOVED],
        c[RC_BOUND],
        c[RC_COLOURS],
        c[RC_MOVED_COLOURS],
        c[RC_LIVE],
        c[RC_STILL],
        c[RC_NAME_BYTES],
        c[RC_COMPACT_MOVES]
    )
}

/// The counts of the lights, by `LC_*`: the light loops of the displays and their
/// lights; the notes of a light, the entries built (one a light a frame), those with zero
/// colours (off or too dim), and the records sent.
static LIGHT_COUNTS: MainCell<[u64; 6]> = MainCell::new([0; 6]);
const LC_LOOPS: usize = 0;
const LC_LOOP_LIGHTS: usize = 1;
const LC_NOTES: usize = 2;
const LC_BUILT: usize = 3;
const LC_DARK: usize = 4;
const LC_SENT: usize = 5;
/// The time of the light loops of the displays.
static LIGHT_TICKS: MainCell<i64> = MainCell::new(0);

pub unsafe fn light_report(mt: &MainThread) -> String {
    let c = *LIGHT_COUNTS.get(mt);
    let ms = *LIGHT_TICKS.get(mt) as f64 * 1000.0 / capture::ticks_per_second() as f64;
    format!(
        "lights: display loops {} ({:.2} lights each, {:.3} ms, {:.2} us each); notes {}, entries built {} ({} with zero colours), records sent {}",
        c[LC_LOOPS],
        c[LC_LOOP_LIGHTS] as f64 / c[LC_LOOPS].max(1) as f64,
        ms,
        ms * 1000.0 / c[LC_LOOPS].max(1) as f64,
        c[LC_NOTES],
        c[LC_BUILT],
        c[LC_DARK],
        c[LC_SENT]
    )
}

/// Why an instance is checked again.
#[derive(Clone, Copy)]
pub enum Recheck {
    Properties = 0,
    Effects = 1,
    /// A Lua mod changed the shape or a property of it (`nirender.changed`).
    Notified = 2,
}

/// The rechecks asked for (by cause: 0 a property state, 1 an effect state, 2 a Lua
/// change), the rechecks done (3), the instances they rejected (4), the instances whose
/// live state changed (5), and the instances that the turn of every 64th frame rejected (6).
static RECHECKS: MainCell<[u64; 7]> = MainCell::new([0; 7]);

/// The objects a Lua mod changed (`nirender.changed`, from
/// `mod/MWSE/mods/nirender/notifier.lua`): [`ChangeNotes`].
static CHANGES: MainCell<Option<ChangeNotes>> = MainCell::new(None);
/// The counts of the display checks of the notes and of the shapes they hit.
static CHANGE_NOTES: MainCell<[u64; 2]> = MainCell::new([0; 2]);
/// The processor ticks of the display checks: all of them, this frame's, and the worst
/// frame's.
static CHANGE_TICKS: MainCell<[i64; 3]> = MainCell::new([0; 3]);
/// The changed objects that [`ChangeNotes`] keeps; one more clears them all.
const CHANGED_CAP: usize = 4096;

/// The objects that Lua changed, each with its stamp: the count of notes at its last note.
/// A retained shape keeps the count at its last check ([`Instance::checked`]). At its next
/// display it looks up itself and its properties ([`ChangeNotes::hits`]). No scan of the
/// table and no index of the properties' holders: the check runs only at the displays.
#[derive(Default)]
struct ChangeNotes {
    /// The notes received. The stamp of the last note.
    count: u64,
    /// The changed objects and their stamps, at most [`CHANGED_CAP`].
    changed: HashMap<usize, u64>,
    /// The stamp of the note that cleared `changed`: a shape checked before it checks again.
    cleared: u64,
    /// The number of clears.
    clears: u64,
}

impl ChangeNotes {
    fn note(&mut self, address: usize) {
        self.count += 1;
        if self.changed.len() >= CHANGED_CAP && !self.changed.contains_key(&address) {
            self.changed.clear();
            self.cleared = self.count;
            self.clears += 1;
        }
        self.changed.insert(address, self.count);
    }

    /// A shape checked at stamp `checked` must be checked again: a note after that stamp
    /// named the shape or one of its properties, or cleared the changed objects. A freed
    /// property's address used again only gives a recheck too many.
    fn hits(&self, checked: u64, shape: usize, properties: &[usize; PROPERTY_SLOTS]) -> bool {
        let after = |address: usize| address != 0 && self.changed.get(&address).is_some_and(|&stamp| stamp > checked);
        self.cleared > checked || after(shape) || properties.iter().any(|&property| after(property))
    }
}

/// The count of notes so far: the stamp of a new instance, which a note before it does not
/// hit.
unsafe fn change_count(mt: &MainThread) -> u64 {
    CHANGES.get(mt).as_ref().map_or(0, |notes| notes.count)
}

/// At a display of a retained shape: if a note came since its last check, a note of the
/// shape or of one of its `properties` marks it for a recheck at this display. In a frame
/// without notes, one compare.
unsafe fn check_notes(mt: &MainThread, instance: &mut Instance, shape: usize, properties: &[usize; PROPERTY_SLOTS]) {
    let changes_open = CHANGES.get(mt);
    let Some(notes) = changes_open.as_ref() else { return };
    if instance.checked >= notes.count {
        return;
    }
    let start = capture::ticks();
    let hit = notes.hits(instance.checked, shape, properties);
    instance.checked = notes.count;
    let counts = &mut *CHANGE_NOTES.get(mt);
    counts[0] += 1;
    if hit && !instance.recheck {
        instance.recheck = true;
        (*RECHECKS.get(mt))[Recheck::Notified as usize] += 1;
        counts[1] += 1;
    }
    let ticks = &mut *CHANGE_TICKS.get(mt);
    let pass = capture::ticks() - start;
    ticks[0] += pass;
    ticks[1] += pass;
}

/// The end of a frame for the cost of the display checks: the worst frame.
unsafe fn change_frame_end(mt: &MainThread) {
    let ticks = &mut *CHANGE_TICKS.get(mt);
    ticks[2] = ticks[2].max(ticks[1]);
    ticks[1] = 0;
}
/// The change notes made on another thread, for the main thread's next `frame_tick`.
static OFF_THREAD_CHANGES: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// A change note from a thread that is not the main thread (a Lua handler of an event that
/// MWSE fires on the cell worker): queued, never applied here.
pub fn queue_change(address: usize) {
    if address != 0 {
        if let Ok(mut queue) = OFF_THREAD_CHANGES.lock() {
            queue.push(address);
        }
    }
}

/// A Lua mod changed the object at `address` (a shape, a property, a controller's target).
/// The main thread only: other threads use `queue_change`.
pub unsafe fn note_change(mt: &MainThread, address: usize) {
    if address == 0 {
        return;
    }
    (*CHANGES.get(mt)).get_or_insert_with(ChangeNotes::default).note(address);
}

/// The materials of these handles named a device texture that was freed
/// (`material_stream::drain_freed_textures`): the instances that use one note their material
/// again at their next display, as at a change of the device textures. Before, they waited
/// for the note of every 64th frame, and the helper drew them with the freed texture until
/// then (a pinned slot keeps its view while an instance uses it).
pub fn note_materials_again(mt: &MainThread, materials: &[u32]) {
    let gone: HashSet<u32> = materials.iter().copied().collect();
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let generation = t.generation;
    let marked = mark_for_note(
        t.instances
            .values_mut()
            .map(|i| (i.material, &mut i.generation, &mut i.freed_mark)),
        &gone,
        generation,
    );
    t.texture_notes += marked;
}

/// Gives each instance whose material is in `gone` another generation than `generation`, so
/// that its next display notes its handles (`display_work`), and the mark of path B
/// (`texture_paths`). Returns their number.
fn mark_for_note<'a>(
    instances: impl Iterator<Item = (u32, &'a mut u32, &'a mut bool)>,
    gone: &HashSet<u32>,
    generation: u32,
) -> u64 {
    let mut marked = 0;
    for (material, instance_generation, freed_mark) in instances {
        if gone.contains(&material) {
            *instance_generation = generation.wrapping_sub(1);
            *freed_mark = true;
            marked += 1;
        }
    }
    marked
}

/// A shape got a new property state or effect state (`ports::state_update`): its retained
/// instance, if it has one, is classified again and noted at its next display.
pub unsafe fn recheck(mt: &MainThread, shape: usize, cause: Recheck) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    if let Some(instance) = t.instances.get_mut(&shape) {
        instance.recheck = true;
        (*RECHECKS.get(mt))[cause as usize] += 1;
    }
}

/// The switch that notes the material and the geometry of every retained shape at every
/// display, not every [`CHECK_FRAMES`] frames (`NIRENDER_NOTE_EVERY=1`,
/// `nirender.noteEvery(on)`); 255 means not read yet. Then the counters of the cost of the
/// skipped displays (`display_cost`).
static NOTE_EVERY: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(255);
static COST_CALLS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static COST_NOTES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static COST_TICKS: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);

pub fn note_every() -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    let value = NOTE_EVERY.load(Relaxed);
    if value != 255 {
        return value != 0;
    }
    let on = crate::switches::on("NIRENDER_NOTE_EVERY") == Some(true);
    NOTE_EVERY.store(on as u8, Relaxed);
    on
}

/// Sets the switch; returns the state before.
pub fn set_note_every(on: bool) -> bool {
    let before = note_every();
    NOTE_EVERY.store(on as u8, core::sync::atomic::Ordering::Relaxed);
    before
}

/// The cost of the skipped displays since the last call ([`display_cost`]); the counters reset.
pub struct DisplayCost {
    pub displays: u64,
    pub notes: u64,
    pub display_ms: f64,
}

/// The skipped displays since the last call, the notes among them, and their time. The counters
/// reset.
pub fn display_cost() -> DisplayCost {
    use core::sync::atomic::Ordering::Relaxed;
    COST_ON.store(true, Relaxed);
    let ms = |ticks: i64| ticks as f64 * 1000.0 / capture::ticks_per_second() as f64;
    DisplayCost {
        displays: COST_CALLS.swap(0, Relaxed),
        notes: COST_NOTES.swap(0, Relaxed),
        display_ms: ms(COST_TICKS.swap(0, Relaxed)),
    }
}

/// The cost of the display hook is timed only after the first `display_cost` call: the
/// timer reads at every display have a cost of their own.
static COST_ON: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The sorted blends of the table in the engine's main sorted queue: the shapes the queue
/// took (0), their places written at the flush (1), and the places of shapes the flush
/// displayed without a queue entry of their own (2: the children of a sort adjust node the
/// queue took).
static QUEUE_COUNTS: MainCell<[u64; 3]> = MainCell::new([0; 3]);

/// True when a retained shape that the engine displays now may go into the engine's main
/// sorted queue: mode gpu, a capture running, a scene of the world camera. The
/// shape ports then push the shape's state and ask the renderer's accumulator, as the
/// engine's display does (`NiTriShape::Display`); the queue sorts the table's blends with
/// the engine's own, and its flush gives their places (`flush_place`).
pub unsafe fn may_queue(mt: &MainThread) -> bool {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.mode == Some(Mode::Gpu) && capture::recording() && main_view_kind(t.scene_kind)
}

/// True in a scene of [`Route::Places`].
pub fn places_route(mt: &MainThread) -> bool {
    tables(mt).scene_route == Route::Places
}

/// Notes that the engine's main sorted queue took the shape in this frame.
pub unsafe fn note_queued(mt: &MainThread, shape: usize) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    if let Some(instance) = t.instances.get_mut(&shape) {
        instance.queued = t.frame;
        QUEUE_COUNTS.get(mt)[0] += 1;
    }
}

/// At the flush of the engine's main sorted queue: true when the queue took the shape in
/// this frame. Its display work is done; the caller writes its place (`flush_place`).
pub unsafe fn queued_now(mt: &MainThread, shape: usize) -> bool {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.instances.get(&shape).is_some_and(|i| i.queued == t.frame)
}

/// Writes the place of a retained shape in the flush of the engine's main sorted queue
/// (`INSTANCE_QUEUED`). `own` is false for a shape the flush displays without a queue entry
/// of its own. A shape whose draw wrote its place in the same send of the main view's list gets
/// no second one. On a closed list, each call writes its place (`write_place`).
pub unsafe fn flush_place(mt: &MainThread, shape: usize, own: bool) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let listed = lists_main_view(t.scene_kind, t.scene_route) && t.shown.open;
    let main_send = listed.then_some(t.shown.send);
    let Some(instance) = t.instances.get_mut(&shape) else { return };
    if let Some(send) = main_send {
        if instance.draw_place_send == send {
            return;
        }
        instance.place_send = send;
    }
    capture::instance_queued(instance.id);
    QUEUE_COUNTS.get(mt)[if own { 1 } else { 2 }] += 1;
}

/// Writes the place of a retained shape in the engine's walk (`INSTANCE_WALK`) in a scene of
/// [`Route::Places`]: there every displayed shape gets one, and the helper draws the scene's
/// shapes only at their places. In the main view the table draws a blend at its place in the
/// shown list, and the helper has no view open to take a place (`feed.rs`, `INSTANCE_WALK`), so
/// none is written (audit A9, 2026-12-21). The caller calls it only for a shape the queue did
/// not take. Engine-rules R2 (the skill wgpu-renderer-dev).
pub unsafe fn walk_place(mt: &MainThread, shape: usize) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    if t.scene_route != Route::Places {
        return;
    }
    let Some(instance) = t.instances.get(&shape) else { return };
    capture::instance_walk(instance.id);
    *VIEW_PLACES.get(mt) += 1;
}

/// The display of a retained shape by the engine (mode gpu): what the draw of the stream
/// did for the instance, without the draw. True when the engine must not display the
/// shape; false when the shape is not retained after all (the mark goes).
/// Engine-rules R5 (the skill wgpu-renderer-dev).
pub unsafe fn skipped_display(mt: &MainThread, shape: usize, kind: u32) -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    if !COST_ON.load(Relaxed) {
        return skipped_display_timed(mt, shape, kind);
    }
    let start = capture::ticks();
    let result = skipped_display_timed(mt, shape, kind);
    COST_TICKS.fetch_add(capture::ticks() - start, Relaxed);
    COST_CALLS.fetch_add(1, Relaxed);
    result
}

/// The scenes in which the engine displays a retained shape on its own path (the record path),
/// because the helper draws no table there, with their names for the report.
const ENGINE_PATH_SCENES: [(u32, &str); 4] = [
    (SCENE_LOCAL_MAP, "local map"),
    (SCENE_CHARACTER_PREVIEW, "character preview"),
    (SCENE_RACE_MENU_HEAD, "race menu head"),
    (SCENE_WATER_REFLECTION, "water reflection"),
];
/// The displays of retained shapes on the engine's path, by the scenes of [`ENGINE_PATH_SCENES`],
/// then those into a target that the helper does not have.
static ENGINE_PATH_DISPLAYS: MainCell<[u64; 5]> = MainCell::new([0; 5]);
/// The places written in the scenes of [`Route::Places`].
static VIEW_PLACES: MainCell<u64> = MainCell::new(0);
/// The displays of retained shapes in each frame, by route (D82 stage 0).
static FRAME_DISPLAYS: MainCell<FrameDisplays> = MainCell::new(FrameDisplays::new());

/// The displays of retained shapes that reach the skip, by the route of their scene: the main
/// view, the views of their own, the engine's path. The frame in progress, and over the run
/// the sum, the worst frame and the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameDisplays {
    frame: [u64; 3],
    sum: [u64; 3],
    worst: [u64; 3],
    frames: u64,
}

impl FrameDisplays {
    const NAMES: [&'static str; 3] = ["main view", "views of their own", "the engine's path"];

    const fn new() -> FrameDisplays {
        FrameDisplays {
            frame: [0; 3],
            sum: [0; 3],
            worst: [0; 3],
            frames: 0,
        }
    }

    fn count(&mut self, route: Route) {
        let index = match route {
            Route::Main => 0,
            Route::Places => 1,
            Route::Engine(_) => 2,
        };
        self.frame[index] += 1;
    }

    /// The end of a frame: its counts go into the sums.
    fn frame_end(&mut self) {
        for i in 0..3 {
            self.sum[i] += self.frame[i];
            self.worst[i] = self.worst[i].max(self.frame[i]);
        }
        self.frame = [0; 3];
        self.frames += 1;
    }

    fn line(&self) -> String {
        let frames = self.frames.max(1) as f64;
        let parts: Vec<String> = Self::NAMES
            .iter()
            .enumerate()
            .map(|(i, name)| format!("{name} {:.1} (worst {})", self.sum[i] as f64 / frames, self.worst[i]))
            .collect();
        format!("retained displays for each of {} frames: {}", self.frames, parts.join(", "))
    }
}

/// Where the engine's displays of retained shapes go in a scene.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    /// The table's main view draws them: a scene into the back buffer.
    Main,
    /// The helper draws each one at its place in a view of the scene's own: every display
    /// writes its place (`INSTANCE_WALK`), or its place in the flush of the queue. A scene
    /// into a rendered texture of the helper (a save's picture, a mod's mirror), or a scene of
    /// another camera, or of the world camera on another root, into the back buffer.
    Places,
    /// The engine draws them: the scene of `ENGINE_PATH_SCENES` at this index, or with
    /// the index 4 a target that the helper does not have.
    Engine(usize),
}

/// The route of a scene of this kind. `back_buffer`: the game draws into the back buffer;
/// `known_target`: the helper has the target of the game (the back buffer, or a rendered
/// texture of the plugin's device).
pub fn route_of(kind: u32, back_buffer: bool, known_target: bool) -> Route {
    if let Some(index) = ENGINE_PATH_SCENES.iter().position(|&(scene, _)| scene == kind) {
        return Route::Engine(index);
    }
    if back_buffer && kind != SCENE_OTHER {
        return Route::Main;
    }
    if !known_target {
        return Route::Engine(ENGINE_PATH_SCENES.len());
    }
    Route::Places
}

/// The displays of retained shapes on the engine's path outside the table's scenes, and the
/// places in the views of their own, for the `shapes:` line: the work that the table does not
/// take yet, and the work of those views.
pub fn engine_path_report(mt: &MainThread) -> String {
    let counts = *ENGINE_PATH_DISPLAYS.get(mt);
    let names = ENGINE_PATH_SCENES
        .iter()
        .map(|&(_, name)| name)
        .chain(["a target the helper lacks"]);
    let parts: Vec<String> = names.zip(counts).map(|(name, count)| format!("{name} {count}")).collect();
    format!(
        "{} displays of retained shapes on the engine's path outside the table's scenes ({}); {} in scenes into the back buffer outside the main view's list; {} places in views of their own; {}",
        counts.iter().sum::<u64>(),
        parts.join(", "),
        crate::scene_kinds::handed_back(mt),
        *VIEW_PLACES.get(mt),
        FRAME_DISPLAYS.get(mt).line()
    )
}

unsafe fn skipped_display_timed(mt: &MainThread, shape: usize, kind: u32) -> bool {
    {
        let mut tables_open = tables(mt);
        let t = &mut *tables_open;
        // Clear a stale mark here, on the shape the engine displays: `set_mode` writes no
        // mark into kept shapes.
        if t.mode != Some(Mode::Gpu) {
            mark(shape, false);
            return false;
        }
        if !capture::recording() {
            return false;
        }
        FRAME_DISPLAYS.get(mt).count(t.scene_route);
        // A scene of [`ENGINE_PATH_SCENES`] (the local map's tiles, the character preview, the
        // race menu's head, the engine's water reflection), or a scene into a target that the
        // helper does not have: the engine draws the shape on the record path (the draw is not
        // a plain world shape there, `link_client`). The mark stays: the shape is still
        // retained in the world scenes. Without this a map tile drawn at a walking cross lost
        // its landscape (records entry 55). The displays are counted ([`engine_path_report`]).
        if let Route::Engine(index) = t.scene_route {
            ENGINE_PATH_DISPLAYS.get(mt)[index] += 1;
            return false;
        }
        // A scene into the back buffer of a kind outside the main view's list (first person, a
        // shadow scene, the interface, the splash): the helper draws no table there, so the
        // engine draws the shape at its place, into the scene's target, as on Direct3D 9. The
        // mark stays, as on the engine's path. The count is by the scene's kind (W401).
        if t.scene_route == Route::Main && !main_view_kind(t.scene_kind) {
            crate::scene_kinds::hand_back(mt, t.scene_kind);
            return false;
        }
        if let Some(instance) = t.instances.get_mut(&shape) {
            if instance.kind == 0 {
                instance.kind = kind;
            }
        }
    }
    display_work(mt, shape, kind)
}

/// The work of a display of a retained shape by the engine (`skipped_display`): the
/// recheck, the live controllers, the notes when due, the transform, the scene values, the
/// lights, the visible flag.
unsafe fn display_work(mt: &MainThread, shape: usize, kind: u32) -> bool {
    let renderer = crate::engine::renderer();
    let property_state: usize = rd(shape, GEOMETRY_PROPERTY_STATE);
    let effect_state: usize = rd(shape, GEOMETRY_EFFECT_STATE);
    let (frame, generation, id, live, rechecked) = {
        let mut tables_open = tables(mt);
        let t = &mut *tables_open;
        let (frame, generation) = (t.frame, t.generation);
        let mut rechecked = false;
        let properties = if property_state != 0 {
            core::array::from_fn(|i| rd(property_state, PS::propAlpha + i * 4))
        } else {
            [0; PROPERTY_SLOTS]
        };
        // Lua changed the shape or one of its properties since its last check.
        if let Some(instance) = t.instances.get_mut(&shape) {
            check_notes(mt, instance, shape, &properties);
        }
        // A new property or effect state since the classification, or a Lua change: classify
        // again.
        if let Some(was_live) = t.instances.get_mut(&shape).filter(|i| i.recheck).map(|i| {
            i.recheck = false;
            i.live
        }) {
            let rechecks = &mut *RECHECKS.get(mt);
            rechecks[3] += 1;
            let mut live = false;
            if reject_reason(shape, property_state, &mut live).is_some() {
                rechecks[4] += 1;
                t.reject_pending(shape, true);
                return false;
            }
            if let Some(instance) = t.instances.get_mut(&shape) {
                if instance.live != live {
                    rechecks[5] += 1;
                }
                instance.live = live || was_live;
                instance.generation = instance.generation.wrapping_sub(1);
                rechecked = true;
            }
        }
        let Some(instance) = t.instances.get_mut(&shape) else {
            mark(shape, false);
            return false;
        };
        if !instance.filled || renderer == 0 {
            return false;
        }
        instance.properties = properties;
        instance.sorted_blend = alpha_sorts(instance.properties[0]);
        (frame, generation, instance.id, instance.live, rechecked)
    };
    // The controllers of a live shape run before its draw, as the engine's display runs
    // them (`NiTriShape::Display`): a morpher writes its vertices then. A controller is
    // engine code that can come back into the plugin: the tables are closed here.
    if live {
        let mut controller: usize = rd(shape, CONTROLLERS);
        while controller != 0 {
            vcall0(controller, SLOT_ON_PRE_DISPLAY);
            controller = rd(controller, TC::nextController);
        }
    }
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    // The texture effects of the shape, read while the shape displays (it holds its effect
    // state): each at most once a frame, whatever number of shapes it lights.
    let effects = if effect_state != 0 {
        [rd::<usize>(effect_state, DES::environmentMap), rd(effect_state, DES::fogMap)]
    } else {
        [0; 2]
    };
    let effect_versions = effects.map(|effect| {
        let version = if effect == 0 {
            0
        } else {
            t.effects
                .entry(effect)
                .or_default()
                .observe(frame, || crate::material_stream::effect_signature(mt, renderer, effect))
        };
        (effect, version)
    });
    let Some(instance) = t.instances.get_mut(&shape) else {
        mark(shape, false);
        return false;
    };
    let effects_changed = instance.effect_versions != effect_versions;
    // The handles, when due: every 64th frame, after a change of the device textures, for
    // a record that must go again (the start of a capture), and at every display of a
    // live shape (a new revision of the data sends the geometry again under its handle).
    // And when an effect of the shape changed: its material record copies the effect.
    // A flag of MWSE changed on the data of a skinned shape: the geometry goes again with
    // another form of its bone influences.
    let software = instance.skinned
        && crate::ports::draw::skinned_in_software(
            instance.kind == crate::link::DRAW_STRIPS,
            rd(shape, GEOMETRY_MODEL_DATA),
        );
    let software_changed = instance.software != software;
    instance.software = software;
    let other_due = note_every() || instance.live || !instance.sent || effects_changed || software_changed;
    let event_due = other_due || instance.generation != generation;
    // The path of a freed texture that alone made the note due (W454, `texture_paths`): the
    // mark of path B, else a raise of the generation (path A). A recheck also gives another
    // generation, and `reset` clears `sent`: neither is a path's.
    let texture_path = instance.texture_path(generation, other_due, rechecked);
    let due = event_due || id.wrapping_add(frame).is_multiple_of(CHECK_FRAMES);
    if due && !event_due && periodic_reject(mt, t, shape, property_state) {
        return false;
    }
    let Some(instance) = t.instances.get_mut(&shape) else {
        mark(shape, false);
        return false;
    };
    if due {
        COST_NOTES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        // A skinned geometry is packed with the bone influences of its skin.
        let skin = if instance.skinned { rd(shape, GEOMETRY_SKIN) } else { 0 };
        let note_start = texture_path.map(|_| capture::ticks());
        let geometry = crate::geometry_stream::note(mt, kind, rd(shape, GEOMETRY_MODEL_DATA), skin, shape);
        let material = crate::material_stream::note(mt, renderer, property_state, effect_state);
        if let (Some(path), Some(start)) = (texture_path, note_start) {
            crate::texture_paths::note(mt, path, frame, capture::ticks() - start);
        }
        if geometry == 0 || material == 0 || !crate::material_stream::last_modelled(mt) {
            let cause = if geometry == 0 {
                LATER_GEOMETRY
            } else if material == 0 {
                LATER_MATERIAL
            } else {
                LATER_NOT_MODELLED
            };
            reject_at_record(mt, t, shape, cause);
            return false;
        }
        instance.handles_current(generation);
        if effects_changed && instance.sent && instance.effect_versions != [(0, 0); 2] {
            t.effect_notes += 1;
        }
        instance.effect_versions = effect_versions;
        // A change that only the periodic turn found: count it by its groups of words.
        if !event_due && instance.material != material {
            if let Some(bits) = crate::material_stream::changed_groups(mt, instance.material, material) {
                for (group, count) in t.periodic_changes.iter_mut().enumerate() {
                    *count += u64::from(bits >> group & 1);
                }
            }
        }
        if instance.geometry != geometry || instance.material != material {
            instance.geometry = geometry;
            instance.material = material;
            instance.sent = false;
            t.handle_updates += 1;
        }
    }
    // The transform (the rows of the world matrix come from the engine's own conversion
    // when it moved), the bound, the colours. A skinned instance keeps the identity and no
    // bound in its record: its bones and its bound go in `INSTANCE_BONES` below.
    let skinned = instance.skinned;
    let (transform, bound): ([u32; TRANSFORM_WORDS], [f32; 4]) = if skinned {
        (instance.transform, instance.bound)
    } else {
        (rd(shape, WORLD), rd(shape, WORLD_BOUND))
    };
    let colours = crate::shape_stream::material_values(property_state);
    let moved = instance.transform != transform;
    let bound_changed = instance.bound.map(f32::to_bits) != bound.map(f32::to_bits);
    let colours_changed = instance.colours != colours;
    let changed = moved || bound_changed || colours_changed;
    if changed || !instance.sent {
        let record_ticks = &mut *RECORD_TICKS.get(mt);
        let record_start = capture::ticks();
        note_record_cause(mt, instance, moved, bound_changed, colours_changed);
        if moved {
            crate::ports::renderer_frame::write_world_matrix(renderer, shape + WORLD);
            let world = crate::shape_stream::current_world(renderer);
            instance.rotation = core::array::from_fn(|i| world[i].to_bits());
            instance.transform = transform;
            instance.stored = [transform[9], transform[10], transform[11]];
        }
        instance.bound = bound;
        instance.colours = colours;
        let matrix_end = capture::ticks();
        let exact = if skinned {
            [0.0; 3]
        } else {
            let Some(exact) = crate::camera_space::exact_translation(mt, shape, 0) else {
                reject_at_record(mt, t, shape, LATER_TRANSLATION);
                return false;
            };
            exact
        };
        if changed {
            t.value_updates += 1;
        }
        // The plugin makes the matrices of every draw relative when it owns the camera
        // space: the record says so whether or not a draw happened this frame. A move of a
        // sent instance with the same colours and space goes as the compact record.
        let relative = crate::camera_space::own();
        let move_only = instance.sent && !colours_changed && instance.relative == relative;
        instance.sent = true;
        instance.relative = relative;
        let exact_end = capture::ticks();
        if move_only {
            send_move(instance, exact);
            (*RECORD_COUNTS.get(mt))[RC_COMPACT_MOVES] += 1;
        }
        if !move_only || compact_moves_check() {
            send_instance(mt, shape, instance, exact, relative, true);
        }
        t.records += 1;
        let send_end = capture::ticks();
        record_ticks[0] += matrix_end - record_start;
        record_ticks[1] += exact_end - matrix_end;
        record_ticks[2] += send_end - exact_end;
    }
    // The bones of a skinned instance, in each frame the engine displays it.
    if skinned && !send_bones(mt, t, shape, id) {
        return false;
    }
    // The table draws a skinned part with the scene's ambient light and fog: count the parts
    // whose own values differ (the engine's light manager and render state would set those).
    if skinned && t.scene_frame == frame {
        let ambient = crate::ports::light_manager::ambient_of_state(effect_state);
        let cell_fog = crate::engine::game_fog_property();
        let fog = if cell_fog != 0 {
            crate::shape_stream::fog_values_of(renderer, cell_fog)
        } else {
            crate::shape_stream::fog_values(renderer, property_state)
        };
        if (ambient, fog) != t.scene_values {
            t.skin_scene_mixed += 1;
            if t.skin_scene_mixed <= 4 {
                crate::log!("instances: the skinned instance {id} (shape 0x{shape:x}) has other scene values: ambient {ambient:#x} fog {fog:?}, the scene's ambient {:#x} fog {:?}", t.scene_values.0, t.scene_values.1);
            }
        }
    }
    // The ambient light of this shape's effect state, and the fog of the cell's property
    // (`TES3::Game::fogProperty`, the weather's), as the light manager and the render state
    // would set them, against the frame's values (`world_scene`): a shape whose values differ
    // is counted. A shape with a fog property of its own carries that fog in its material
    // record.
    let ambient = crate::ports::light_manager::ambient_of_state(effect_state);
    let cell_fog = crate::engine::game_fog_property();
    let fog = if cell_fog != 0 {
        crate::shape_stream::fog_values_of(renderer, cell_fog)
    } else {
        crate::shape_stream::fog_values(renderer, property_state)
    };
    if t.scene_frame == frame && t.scene_values != (ambient, fog) {
        t.scene_mixed += 1;
        if t.scene_mixed <= 4 {
            crate::log!(
                "instances: the instance {id} (shape 0x{shape:x}) in the scene {} of the kind {} (frame {frame}, values of the scene {}) has other scene values: ambient {ambient:#x} fog {fog:?}, the scene's ambient {:#x} fog {:?}",
                t.scene_serial,
                t.scene_kind,
                t.values_scene,
                t.scene_values.0,
                t.scene_values.1
            );
        }
    }
    // The lights of the effect state of the shape, their device values when they changed,
    // and the keys when the set changed.
    let light_start = capture::ticks();
    let mut lights = core::mem::take(&mut t.scratch_lights);
    state_lights(effect_state, &mut lights);
    let mut keys = core::mem::take(&mut t.scratch_keys);
    keys.clear();
    for &light in &lights {
        let key: u32 = rd(light, L::index);
        note_light_once(mt, t, light, key);
        keys.push(key);
    }
    let counts = &mut *LIGHT_COUNTS.get(mt);
    counts[LC_LOOPS] += 1;
    counts[LC_LOOP_LIGHTS] += lights.len() as u64;
    *LIGHT_TICKS.get(mt) += capture::ticks() - light_start;
    t.scratch_lights = lights;
    let Some(instance) = t.instances.get_mut(&shape) else {
        t.scratch_keys = keys;
        return false;
    };
    // The ambient light of the instance's own effect state goes with its lights: the helper
    // lights each instance with its own, as the engine's light manager does for each draw,
    // without its gates (see `state_lights`).
    let ambient = crate::ports::light_manager::ambient_of_state(effect_state);
    if instance.takes_lights(&keys, ambient) {
        capture::instance_lights(id, &keys, ambient);
        t.light_records += 1;
    }
    t.scratch_keys = keys;
    note_display(t, shape);
    t.skipped += 1;
    true
}

/// The values of the world for a scene with a world, at the scene's start
/// (`link_client::send_scene`), in every mode: the ambient light of the lights on the scene's
/// root and on the game's world root (`TES3Game` +0x9C), the fog of the cell's property, and
/// the weather's sky light. The sky light affects the node "worldRoot"
/// (`WeatherController::initSkyLight` 0x43BB50); the engine's ambient lights affect the
/// effects' root and the menu (`TES3Game::initGame` 0x4185E6, 0x418D6E), so the world's ambient
/// is black unless a mod adds one. One record in a scene: a frame with a save picture has one
/// for the picture's scene and one for the world scene in the back buffer, and the helper takes
/// the latest. The table's shapes count only a difference (`scene_mixed`).
///
/// The fog colour is the scene's (`shape_stream::scene_fog_color_of`): MGE XE's for a scene
/// that it gives one, which it writes into the cell's property only later, at the scene's view.
/// The fog range is the one of the scene's camera, `frustum` (`SceneV2::frustum`): the renderer
/// takes it only at the end of `SetCameraData`, so its render state has the camera before here.
pub unsafe fn world_scene(mt: &MainThread, camera_root: usize, frustum: &[f32; 6]) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let frame = t.frame;
    if t.values_scene == t.scene_serial {
        return;
    }
    let renderer = crate::engine::renderer();
    if renderer == 0 {
        return;
    }
    let game: usize = rd(TES3_GAME, 0);
    let world_root: usize = if game != 0 { rd(game, GAME_WORLD_ROOT) } else { 0 };
    let ambient = crate::ports::light_manager::ambient_of_effect_lists(&[camera_root, world_root]);
    let cell_fog = crate::engine::game_fog_property();
    // `frustum`: left, right, top, bottom, near, far.
    let (near, far) = (frustum[4].to_bits(), frustum[5].to_bits());
    let fog = if cell_fog != 0 {
        crate::shape_stream::scene_fog_values_of(renderer, cell_fog, near, far)
    } else {
        None
    };
    let fog_color = (cell_fog != 0).then(|| crate::shape_stream::scene_fog_color_of(cell_fog));
    t.values_scene = t.scene_serial;
    t.scene_frame = frame;
    t.scene_values = (ambient, fog);
    let sun = scene_sun(mt, t);
    capture::retained_scene(ambient, fog, fog_color, sun.as_ref());
}

/// The engine's sorter takes a shape with the alpha property `alpha` (0 for none):
/// `NiAlphaAccumulator::RegisterObject` reads its blend bit and its no-sorter bit.
///
/// # Safety
/// `alpha` is 0 or points at a live `NiAlphaProperty`.
unsafe fn alpha_sorts(alpha: usize) -> bool {
    alpha != 0 && {
        let flags = rd::<u16>(alpha, PROPERTY_FLAGS);
        flags & ALPHA_BLEND != 0 && flags & ALPHA_NO_SORTER == 0
    }
}

/// `TES3Game` and its world root (MWSE `TES3Game.h`).
const TES3_GAME: usize = 0x7C6CDC;
const GAME_WORLD_ROOT: usize = crate::gen::layouts::TES3Game::worldRoot;

/// `WorldController` (0x7C67DC) -> `weatherController` -> `sgSkyLight`: the weather's
/// directional light, the sun of the hour (MWSE `TES3WeatherController.h`).
const WORLD_CONTROLLER: usize = 0x7C67DC;
const WEATHER_CONTROLLER: usize = crate::gen::layouts::WorldController::weatherController;
const SKY_LIGHT: usize = crate::gen::layouts::WeatherController::sgSkyLight;

/// The sun of the frame for the helper's own draws (the distant land, the shadows): the
/// weather controller's sky light, converted as the engine converts a light for the device
/// (`light_entry_update`, the 26 words of a `D3DLIGHT8`). The helper draws the retained
/// shapes with no draw of the engine, so it needs the sun from here. None when the light is
/// off or dim, as `note_light_once`.
unsafe fn scene_sun(mt: &MainThread, t: &mut Tables) -> Option<[u32; 26]> {
    static LOGGED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    static LAST_DIFFUSE: MainCell<[u32; 3]> = MainCell::new([0; 3]);
    let log_once = |what: String| {
        if LOGGED.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 24 {
            crate::log!("scene sun: {what}");
        }
    };
    let world: usize = rd(WORLD_CONTROLLER, 0);
    if world == 0 {
        log_once(String::from("no world controller"));
        return None;
    }
    let weather: usize = rd(world, WEATHER_CONTROLLER);
    if weather == 0 {
        log_once(String::from("no weather controller"));
        return None;
    }
    let light: usize = rd(weather, SKY_LIGHT);
    if light == 0 {
        log_once(String::from("no sky light"));
        return None;
    }
    let enabled: u8 = rd(light, L::enabled);
    let dimmer: f32 = rd(light, L::dimmer);
    if enabled == 0 || dimmer < f32::from_bits(crate::ports::light_manager::MIN_DIMMER) {
        log_once(format!(
            "the sky light 0x{light:x} is off or dim: enabled {enabled}, dimmer {dimmer}"
        ));
        return None;
    }
    let entry = t.scratch_entry.as_mut_ptr() as usize;
    core::ptr::write_bytes(entry as *mut u8, 0, E::SIZE);
    crate::ports::light_manager::light_entry_update(entry, light);
    let values: [u32; 26] = rd(entry, E::d3dLight);
    // The values go to the log when the diffuse colour changes (the hour moves it).
    let diffuse = [values[1], values[2], values[3]];
    if diffuse == *LAST_DIFFUSE.get(mt) {
        return Some(values);
    }
    *LAST_DIFFUSE.get(mt) = diffuse;
    log_once(format!(
        "frame {}: the sky light 0x{light:x} goes into the scene record: type {}, diffuse {:.3} {:.3} {:.3}, ambient {:.3} {:.3} {:.3}, direction {:.3} {:.3} {:.3}",
        t.frame,
        values[0],
        f32::from_bits(values[1]),
        f32::from_bits(values[2]),
        f32::from_bits(values[3]),
        f32::from_bits(values[9]),
        f32::from_bits(values[10]),
        f32::from_bits(values[11]),
        f32::from_bits(values[16]),
        f32::from_bits(values[17]),
        f32::from_bits(values[18])
    ));
    Some(values)
}

pub unsafe fn report(mt: &MainThread) -> String {
    // Copies of the counts: each table opens once here.
    let (rechecks, change_notes, queue_counts) = (*RECHECKS.get(mt), *CHANGE_NOTES.get(mt), *QUEUE_COUNTS.get(mt));
    let change_ms = (*CHANGE_TICKS.get(mt)).map(|ticks| ticks as f64 * 1000.0 / capture::ticks_per_second() as f64);
    let (notes, clears) = CHANGES.get(mt).as_ref().map_or((0, 0), |notes| (notes.count, notes.clears));
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    let reasons = ["node kind", "at the record", "depth function", "parent chain too long"];
    let mut rejected: Vec<String> = reasons
        .iter()
        .zip(t.rejected_by.iter())
        .filter(|(_, n)| **n != 0)
        .map(|(r, n)| format!("{r} {n}"))
        .collect();
    let later = *LATER_BY.get(mt);
    if later.iter().any(|&n| n != 0) {
        rejected.push(format!(
            "at the record by cause: geometry {}, material {}, not modelled {}, translation {}",
            later[0], later[1], later[2], later[3]
        ));
    }
    let shown_line = format!(
        "{}; {} reads of the back buffer found the table open",
        t.shown.line(),
        SHOWN_TABLES_BUSY.load(core::sync::atomic::Ordering::Relaxed)
    );
    let causes = [
        "not a plain world draw of a retained class",
        "no geometry",
        "no material",
        "path off",
        "not modelled",
    ];
    let skipped: Vec<String> = causes
        .iter()
        .zip(t.skipped_by.iter())
        .filter(|(_, n)| **n != 0)
        .map(|(r, n)| format!("{r} {n}"))
        .collect();
    format!(
        "instances: mode {}, {} retained ({} live, {} skinned, {} bone records, {} left out of the main view's list with no bones, {} places left out with no bones, {} works with other scene values), {} rejected ({}), draws not taken ({}), {} fast draws, {} displays skipped ({} with other scene values), {} instance records, {} updates of the handles, {} of the values, {} deletes ({} with no record since a reset), {} light records",
        t.mode().name(),
        t.instances.len(),
        t.instances.values().filter(|i| i.live).count(),
        t.instances.values().filter(|i| i.skinned).count(),
        t.bone_records,
        t.bone_failures,
        t.places_without_bones,
        t.skin_scene_mixed,
        t.rejected.len(),
        rejected.join(", "),
        skipped.join(", "),
        t.fast_draws,
        t.skipped,
        t.scene_mixed,
        t.records,
        t.handle_updates,
        t.value_updates,
        t.deletes,
        t.ends_without_record,
        t.light_records
    ) + "\n"
        + &format!(
            "rechecks: asked by a new property state {}, by a new effect state {}, by a Lua change {}; done {}, rejected {}, live changed {}; rejected by the turn of every 64th frame {}; Lua change notes {}, display checks {} ({:.3} ms, the worst frame {:.3} ms), shapes hit {}, clears of the changed objects {}; texture effects watched {}, materials noted again for a changed effect {}, for a freed texture {}; the note of every 64th frame found changed: {}\n",
            rechecks[0], rechecks[1], rechecks[2], rechecks[3], rechecks[4], rechecks[5], rechecks[6], notes, change_notes[0], change_ms[0], change_ms[1].max(change_ms[2]), change_notes[1], clears, t.effects.len(), t.effect_notes, t.texture_notes,
            crate::material_stream::GROUP_NAMES.iter().zip(t.periodic_changes).map(|(name, n)| format!("{name} {n}")).collect::<Vec<_>>().join(", ")
        )
        + &format!(
            "sorted queue: {} blends of the table taken, {} places written at the flush, {} places of shapes under a queued node\n",
            queue_counts[0], queue_counts[1], queue_counts[2]
        )
        + &crate::texture_paths::report_line(mt)
        + &crate::pbr_maps::report_line()
        + &{
            let engine = crate::shape_stream::engine_particle_records(mt);
            format!(
                "particles: {} particle instances ({} made), {} draws as INSTANCE_DRAW records; as the engine's shape records {} in scenes of the world camera ({} frames), {} in other scenes\n",
                t.instances.values().filter(|i| i.points).count(),
                t.particle_instances_made,
                t.particle_draws,
                engine[0],
                engine[2],
                engine[1]
            )
        }
        + &crate::animation::report()
        + "\n"
        + &light_report(mt)
        + "\n"
        + &record_report(mt)
        + "\n" + &reach_report(mt, t.reach_queue.sizes())
        + "\n" + &map_report(mt)
        + "\n" + &crate::map_casts::report(mt)
        + "\n" + &crate::worker_events::report()
        + "\n" + &crate::freed_fill::report()
        + "\n" + &crate::camera_space::skin_report(mt)
        + "\n" + &view_report(mt)
        + "\n" + &shown_line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material_stream::EFFECT_SIGNATURE_WORDS;

    /// The displays of a frame count by the route of their scene, and the worst frame of a
    /// route is its own: a frame with many displays in one route does not raise another's.
    #[test]
    fn frame_displays_count_each_route_and_its_worst_frame() {
        let mut displays = FrameDisplays::new();
        for _ in 0..3 {
            displays.count(Route::Main);
        }
        displays.count(Route::Places);
        displays.frame_end();
        displays.count(Route::Main);
        displays.count(Route::Engine(4));
        displays.count(Route::Engine(0));
        displays.frame_end();
        assert_eq!(displays.sum, [4, 1, 2]);
        assert_eq!(displays.worst, [3, 1, 2]);
        assert_eq!(displays.frames, 2);
        assert_eq!(displays.frame, [0; 3]);
        assert_eq!(
            displays.line(),
            "retained displays for each of 2 frames: main view 2.0 (worst 3), views of their own 0.5 (worst 1), the engine's path 1.0 (worst 2)"
        );
    }

    /// The route of a scene: the back buffer keeps the main view, except for a scene of another
    /// camera or root; a rendered texture of the helper gives the scene a view of its own; the
    /// engine's own scenes and a target the helper lacks stay on the engine's path.
    #[test]
    fn a_scene_takes_its_route_from_its_kind_and_its_target() {
        use crate::link::{SCENE_FIRST_PERSON, SCENE_UI};
        // The save's picture: the world camera into a rendered texture of the helper.
        assert_eq!(route_of(SCENE_WORLD, false, true), Route::Places);
        assert_eq!(route_of(SCENE_FIRST_PERSON, false, true), Route::Places);
        assert_eq!(route_of(SCENE_WORLD, true, true), Route::Main);
        assert_eq!(route_of(SCENE_UI, true, true), Route::Main);
        // A mod's camera: into its texture, or into the back buffer (another root).
        assert_eq!(route_of(SCENE_OTHER, false, true), Route::Places);
        assert_eq!(route_of(SCENE_OTHER, true, true), Route::Places);
        // A target the helper lacks: the engine draws.
        assert_eq!(route_of(SCENE_WORLD, false, false), Route::Engine(ENGINE_PATH_SCENES.len()));
        // The engine's own scenes keep their path, into any target.
        assert_eq!(route_of(SCENE_LOCAL_MAP, false, true), Route::Engine(0));
        assert_eq!(route_of(SCENE_WATER_REFLECTION, false, true), Route::Engine(3));
        assert_eq!(route_of(SCENE_CHARACTER_PREVIEW, true, true), Route::Engine(1));
    }

    /// The view field of a scene start: slot + 1 for a view, 0 for a scene that is not one. The
    /// slot of a texture view that no scene uses retires at Present after 60 frames, once.
    #[test]
    fn a_scene_start_gives_its_view_and_present_retires_idle_slots() {
        use crate::link::SCENE_SHADOW_CASTERS;
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            let world = Click {
                kind: SCENE_WORLD,
                camera: 0x7900_0000,
                root: 0x7900_1000,
                target: None,
                world_camera: true,
            };
            let shadow = Click {
                kind: SCENE_SHADOW_CASTERS,
                camera: 0x7900_2000,
                root: 0x7900_3000,
                target: None,
                world_camera: false,
            };
            let picture = Click {
                kind: SCENE_OTHER,
                camera: 0x7900_0000,
                root: 0x7900_1000,
                target: Some(0x7900_4000),
                world_camera: false,
            };
            // No view before the recording starts: no Present would retire its slot.
            assert_eq!(view_open(&mt, &picture), 0);
            capture::test_record_deletes(true);
            assert_eq!(view_open(&mt, &world), 1);
            assert_eq!(view_open(&mt, &shadow), 0);
            let picture_view = view_open(&mt, &picture);
            assert!(picture_view > 1);
            view_swap(&mt, Some(0x7900_4000));
            take_retired_views(&mt);
            let mut retired = Vec::new();
            for _ in 0..=crate::view_slots::RETIRE_FRAMES {
                view_present(&mt);
                retired.extend(take_retired_views(&mt));
            }
            assert!(retired.contains(&((picture_view - 1) as u8)), "{retired:?}");
            assert!(!retired.contains(&0), "the main view retired");
            assert!(view_report(&mt).starts_with("views: "));
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A texture view whose items ran: gives its slot. The view closes at a swap into its target
    /// and a flush runs its items.
    fn a_texture_view_whose_items_ran(mt: &MainThread, target: usize) -> u8 {
        let picture = Click {
            kind: SCENE_OTHER,
            camera: target + 0x100,
            root: target + 0x200,
            target: Some(target),
            world_camera: false,
        };
        let slot = (view_open(mt, &picture) - 1) as u8;
        view_swap(mt, Some(target));
        view_flush(mt);
        take_retired_views(mt);
        slot
    }

    /// The destructor of a rendered texture while the tables are open: no panic, and the slot
    /// of a view whose items ran retires at once. The plugin keeps no marks of a view, so
    /// nothing waits for the next scene.
    #[test]
    fn a_target_destroyed_while_the_tables_are_open_retires_its_slot_at_once() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let slot = a_texture_view_whose_items_ran(&mt, 0x7940_4000);
            {
                let _held = tables(&mt);
                view_target_destroyed(&mt, 0x7940_4000);
            }
            assert!(PENDING_TARGETS.get(&mt).is_empty());
            assert!(
                RETIRED_VIEWS.get(&mt).is_empty(),
                "the retirement waited although the stream records"
            );
            assert_eq!(VIEWS.get(&mt).as_ref().and_then(|views| views.key(slot)), None);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The destructor of a rendered texture while the view table is open: the target waits for
    /// the next scene's start, which frees its slot.
    #[test]
    fn a_target_destroyed_while_the_view_table_is_open_waits_for_the_next_scene() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let slot = a_texture_view_whose_items_ran(&mt, 0x7950_4000);
            let key = |mt: &MainThread| VIEWS.get(mt).as_ref().and_then(|views| views.key(slot));
            let kept = key(&mt);
            assert!(kept.is_some());
            {
                let _held = VIEWS.get(&mt);
                view_target_destroyed(&mt, 0x7950_4000);
            }
            assert_eq!(*PENDING_TARGETS.get(&mt), vec![0x7950_4000]);
            assert_eq!(key(&mt), kept);
            let next = Click {
                kind: SCENE_OTHER,
                camera: 0x7951_0000,
                root: 0x7951_1000,
                target: Some(0x7951_4000),
                world_camera: false,
            };
            assert!(view_open(&mt, &next) > 0);
            assert!(PENDING_TARGETS.get(&mt).is_empty());
            assert_ne!(key(&mt), kept);
            view_swap(&mt, Some(0x7951_4000));
            take_retired_views(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// An instance under a billboard that a second view displays in a frame is counted once for
    /// that frame; a third view adds nothing; the next frame starts again. A scene that is not a
    /// view counts as view 0. One not under a billboard is not counted.
    #[test]
    fn an_instance_under_a_billboard_in_two_views_of_a_frame_is_counted_once() {
        use core::sync::atomic::Ordering::Relaxed;
        let mut under = Instance::new(97, 0, 1, 2, 0, false, false, false);
        under.under_billboard = true;
        let mut plain = Instance::new(98, 0, 1, 2, 0, false, false, false);
        let count = || BILLBOARD_IN_TWO_VIEWS.load(Relaxed);
        let _turn = crate::main_thread::TestTurn::take();
        let start = count();
        show_in_view(&mut under, Some(1), 5, None);
        show_in_view(&mut under, Some(1), 5, None);
        assert_eq!(count(), start);
        show_in_view(&mut under, None, 5, None);
        assert_eq!(count(), start + 1);
        show_in_view(&mut under, Some(2), 5, None);
        assert_eq!(count(), start + 1);
        show_in_view(&mut under, Some(0), 6, None);
        assert_eq!(count(), start + 1);
        show_in_view(&mut under, Some(1), 6, None);
        assert_eq!(count(), start + 2);
        show_in_view(&mut plain, Some(1), 6, None);
        show_in_view(&mut plain, None, 6, None);
        assert_eq!(count(), start + 2);
    }

    /// A scene on the engine's path takes no slot: the local map's tile, the character preview
    /// and the water reflection come with view 0, and the slots in use do not change. A scene
    /// that the table serves takes one.
    #[test]
    fn a_scene_on_the_engine_path_takes_no_slot() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let in_use = || VIEWS.get(&mt).as_ref().map_or(0, ViewTable::in_use);
            let start = in_use();
            for kind in [SCENE_LOCAL_MAP, SCENE_CHARACTER_PREVIEW, SCENE_WATER_REFLECTION] {
                let click = Click {
                    kind,
                    camera: 0x7970_0000,
                    root: 0x7970_1000,
                    target: Some(0x7970_4000),
                    world_camera: false,
                };
                assert_eq!(view_of_scene(&mt, &click, route_of(kind, false, true)), (0, 0));
            }
            assert_eq!(in_use(), start);
            let picture = Click {
                kind: SCENE_OTHER,
                camera: 0x7970_0000,
                root: 0x7970_1000,
                target: Some(0x7970_4000),
                world_camera: false,
            };
            assert!(view_of_scene(&mt, &picture, route_of(SCENE_OTHER, false, true)).0 > 0);
            view_swap(&mt, Some(0x7970_4000));
            take_retired_views(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    #[test]
    fn a_read_or_a_copy_that_writes_no_record_does_not_flush_the_views() {
        // With no stream (the test's recording has no state) neither writes its record, so the
        // helper does not flush: the table must not either (D82 design, 3.1 rule 1a).
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let picture = Click {
                kind: SCENE_OTHER,
                camera: 0x7910_0000,
                root: 0x7910_1000,
                target: Some(0x7910_4000),
                world_camera: false,
            };
            assert!(view_open(&mt, &picture) > 0);
            let flushes = VIEWS.get(&mt).as_ref().map(ViewTable::flushes);
            assert_eq!(capture::copy_tile(0x7910_4000, 0x7910_5000), None);
            assert!(capture::read_pixels(0x7910_4000).is_none());
            assert_eq!(VIEWS.get(&mt).as_ref().map(ViewTable::flushes), flushes);
            view_swap(&mt, Some(0x7910_4000));
            take_retired_views(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The take lines: the first 64, then each power of 2; a texture key used again before a
    /// flush is named as a second slot.
    #[test]
    fn the_view_take_lines_name_a_second_slot_and_keep_their_rate() {
        assert!((1..=64).all(view_line_due));
        assert!(!view_line_due(65) && !view_line_due(127) && view_line_due(128) && view_line_due(1024));
        let again = key_words(ViewKey::Texture {
            camera: 0x10,
            root: 0x20,
            target: 0x30,
            again: 1,
        });
        assert!(again.ends_with("again 1 (a second slot for the key)"), "{again}");
        let first = key_words(ViewKey::Texture {
            camera: 0x10,
            root: 0x20,
            target: 0x30,
            again: 0,
        });
        assert!(first.ends_with("again 0"), "{first}");
        assert_eq!(
            key_words(ViewKey::Screen { camera: 0x10 }),
            "camera 0x10 into the back buffer"
        );
    }

    /// A note before a display marks the shape at that display, once. A display with no new
    /// note does no lookup. A note between two displays (a mod's view that changes a property
    /// between its renders) reaches the next display.
    #[test]
    fn a_display_checks_each_new_note_once() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            let shape = 0x7600_0000;
            let mut properties = [0; PROPERTY_SLOTS];
            properties[0] = 0x7600_1000;
            let mut instance = Instance::new(76, 0, 1, 2, 0, false, false, false);
            instance.checked = change_count(&mt);
            let checks = (*CHANGE_NOTES.get(&mt))[0];

            note_change(&mt, properties[0]);
            check_notes(&mt, &mut instance, shape, &properties);
            assert!(instance.recheck, "the display after the note did not mark the shape");
            assert_eq!(instance.checked, change_count(&mt));
            // The next display, with no new note: no check.
            instance.recheck = false;
            check_notes(&mt, &mut instance, shape, &properties);
            assert!(!instance.recheck);
            assert_eq!((*CHANGE_NOTES.get(&mt))[0], checks + 1);
            // A note of another object: a check, no mark.
            note_change(&mt, 0x7600_2000);
            check_notes(&mt, &mut instance, shape, &properties);
            assert!(!instance.recheck);
            // A note of the shape itself between two displays.
            note_change(&mt, shape);
            check_notes(&mt, &mut instance, shape, &properties);
            assert!(instance.recheck);
            assert_eq!((*CHANGE_NOTES.get(&mt))[0], checks + 3);
            change_frame_end(&mt);
            assert_eq!((*CHANGE_TICKS.get(&mt))[1], 0);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The display check marks the same shapes as a full scan of the table at the note, for
    /// the shapes displayed after the note. A shape not displayed in the note's frame is marked
    /// at its display in a later frame. A new instance is not marked by an older note of its
    /// address. A clear of the changed objects marks every shape checked before it.
    #[test]
    fn the_display_check_marks_the_same_shapes_as_a_full_scan() {
        let slots = |properties: &[usize]| {
            let mut copy = [0; PROPERTY_SLOTS];
            copy[..properties.len()].copy_from_slice(properties);
            copy
        };
        // 10 and 11 share property 100; 12 holds 101 in two slots; 13 holds 102.
        let shapes = [
            (10, slots(&[100, 0, 103])),
            (11, slots(&[100])),
            (12, slots(&[101, 101])),
            (13, slots(&[102])),
        ];
        let set = |addresses: &[usize]| addresses.iter().copied().collect::<HashSet<usize>>();
        let by_scan = |changed: &HashSet<usize>| {
            shapes
                .iter()
                .filter(|(shape, properties)| {
                    changed.contains(shape) || properties.iter().any(|p| *p != 0 && changed.contains(p))
                })
                .map(|(shape, _)| *shape)
                .collect::<HashSet<usize>>()
        };
        let all_notes = [
            set(&[100]),
            set(&[101]),
            set(&[13]),
            set(&[103, 102]),
            set(&[999]),
            set(&[100, 101, 102, 103, 10, 11, 12, 13, 999]),
        ];
        for changed in &all_notes {
            let mut notes = ChangeNotes::default();
            notes.note(5000);
            // Every shape is checked after the first note, then the notes of the case come.
            let checked = notes.count;
            for &address in changed {
                notes.note(address);
            }
            let by_display = shapes
                .iter()
                .filter(|(shape, properties)| notes.hits(checked, *shape, properties))
                .map(|(shape, _)| *shape)
                .collect::<HashSet<usize>>();
            assert_eq!(by_display, by_scan(changed), "notes {changed:?}");
            // Checked after the notes: no shape is hit again.
            assert!(shapes
                .iter()
                .all(|(shape, properties)| !notes.hits(notes.count, *shape, properties)));
        }
        assert_eq!(by_scan(&set(&[100])), set(&[10, 11]));

        // Frame 1: a note of 100; only shape 12 displays. Frame 2: a note of 101; 10 displays.
        let mut notes = ChangeNotes::default();
        notes.note(100);
        let (properties_10, properties_12) = (&shapes[0].1, &shapes[2].1);
        assert!(!notes.hits(0, 12, properties_12));
        let checked_12 = notes.count;
        notes.note(101);
        assert!(
            notes.hits(0, 10, properties_10),
            "a shape not displayed in the note's frame missed it"
        );
        assert!(notes.hits(checked_12, 12, properties_12));

        // A new instance at an address that a note named before it.
        let made = notes.count;
        assert!(!notes.hits(made, 100, &slots(&[])));
        assert!(!notes.hits(made, 77, &slots(&[101])));

        // The cap: one changed object more clears them all; every shape checked before rechecks.
        let mut notes = ChangeNotes::default();
        for address in 0..CHANGED_CAP {
            notes.note(0x1_0000 + address);
        }
        let checked = notes.count;
        assert_eq!(notes.clears, 0);
        notes.note(0x9_0000);
        assert_eq!((notes.clears, notes.changed.len()), (1, 1));
        assert!(
            notes.hits(checked, 10, properties_10),
            "a clear did not mark a shape checked before it"
        );
        assert!(!notes.hits(notes.count, 10, properties_10));
        // A note again of an object already kept clears nothing.
        notes.note(0x9_0000);
        assert_eq!(notes.clears, 1);
    }

    /// A shape that the engine does not display after a reset (a culled weapon, a shape out of
    /// the view) and that is then destroyed: the helper holds its instance, so the delete must
    /// go, or the helper draws it at its last place for the rest of the session.
    #[test]
    fn a_shape_destroyed_after_a_reset_sends_its_delete() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let mut forgotten = Instance::new(77, 0, 1, 2, 0, false, false, false);
            forgotten.filled = true;
            forgotten.sent = true;
            let mut rejected = Instance::new(78, 0, 1, 2, 0, false, false, false);
            rejected.filled = true;
            rejected.sent = true;
            // The rejection clears the shape's mark, so it needs flags to write.
            let mut rejected_shape = [0u8; 64];
            let rejected_at = rejected_shape.as_mut_ptr() as usize;
            let forgotten_at = 0x7700_0000;
            tables(&mt).instances.insert(forgotten_at, forgotten);
            tables(&mt).instances.insert(rejected_at, rejected);

            reset(&mt, "a test");
            assert!(!tables(&mt).instances[&forgotten_at].sent, "the reset did not clear the flag");
            assert!(forget(&mt, forgotten_at));
            reject_pending(&mt, rejected_at, false);
            tables(&mt).rejected.remove(&rejected_at);

            let deletes = capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
            assert_eq!(deletes, [77, 78]);
        }
    }

    /// The worker destroyed a shape, and the engine gave its address to a new shape before the
    /// drain (W589). The lookup of the new shape applies the destroy first: the old instance goes
    /// with its delete, the new shape is not the old instance, and the drain finds no event of
    /// the address to apply later.
    #[test]
    fn a_new_shape_at_a_freed_address_is_new() {
        use crate::worker_events::{queue_for_test, waits_for_test, Key};
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let shape = 0x7701_0000;
            let mut old = Instance::new(91, 0, 1, 2, 0, false, false, false);
            old.filled = true;
            old.sent = true;
            tables(&mt).instances.insert(shape, old);
            queue_for_test(Key::Shape(shape));

            let mut class = 0;
            assert_eq!(
                seen(&mt, shape, 0, &mut class),
                None,
                "the new shape took the old one's handles"
            );
            assert!(!tables(&mt).instances.contains_key(&shape));
            assert!(!waits_for_test(Key::Shape(shape)), "the drain would apply the destroy again");

            let deletes = capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
            assert_eq!(deletes, [91]);
        }
    }

    #[test]
    fn an_effect_watch_grows_its_version_only_when_the_words_change() {
        let mut watch = EffectWatch::default();
        let mut words = [0u32; EFFECT_SIGNATURE_WORDS];
        words[4] = 0.5f32.to_bits();
        let first = watch.observe(1, || words);
        assert_ne!(first, 0);
        // The same words in the next frame: the same version, so no note.
        assert_eq!(watch.observe(2, || words), first);
        // The projection turned: a new version, so the material is noted again.
        let mut turned = words;
        turned[4] = 0.0f32.to_bits();
        turned[5] = 0.5f32.to_bits();
        let second = watch.observe(3, || turned);
        assert_ne!(second, first);
        // Read at most once a frame: a second read in frame 3 is not made.
        assert_eq!(watch.observe(3, || panic!("read twice in a frame")), second);
    }

    #[test]
    fn a_freed_texture_marks_only_the_instances_of_its_materials() {
        let gone: HashSet<u32> = [7u32, 9].into_iter().collect();
        let mut instances = vec![(7u32, 5u32, false), (8, 5, false), (9, 4, false)];
        let marked = mark_for_note(instances.iter_mut().map(|(m, g, f)| (*m, g, f)), &gone, 5);
        assert_eq!(marked, 2);
        // Material 7 and 9: another generation than the tables', so a note at the next display,
        // and the mark of path B (W454).
        assert_ne!(instances[0].1, 5);
        assert_ne!(instances[2].1, 5);
        assert!(instances[0].2 && instances[2].2);
        // Material 8 named no freed texture: unchanged.
        assert_eq!(instances[1], (8, 5, false));
    }

    #[test]
    fn a_marked_instance_made_current_counts_a_later_raise_as_path_a() {
        use crate::texture_paths::{FREED, RAISE};
        let mut instance = Instance::new(80, 0, 1, 2, 5, false, false, false);
        let gone: HashSet<u32> = [2u32].into_iter().collect();
        let marked = mark_for_note(
            core::iter::once((instance.material, &mut instance.generation, &mut instance.freed_mark)),
            &gone,
            5,
        );
        assert_eq!(marked, 1);
        // The mark alone makes the note due: path B.
        assert_eq!(instance.texture_path(5, false, false), Some(FREED));
        // Another cause, or a recheck, makes the note due: no path.
        assert_eq!(instance.texture_path(5, true, false), None);
        assert_eq!(instance.texture_path(5, false, true), None);
        // The engine records it again (`consider`) before its note: the handles are current
        // and the mark ends, so a raise after it is path A.
        instance.handles_current(5);
        assert_eq!(instance.texture_path(5, false, false), None);
        assert_eq!(instance.texture_path(6, false, false), Some(RAISE));
    }

    #[test]
    fn an_effect_that_gives_no_stage_still_has_a_version() {
        let mut watch = EffectWatch::default();
        assert_ne!(watch.observe(0, || [0; EFFECT_SIGNATURE_WORDS]), 0);
    }

    /// A bound comes within the reach when its nearest point does: the distance of its centre
    /// less its radius.
    #[test]
    fn a_bound_is_within_the_reach_by_its_nearest_point() {
        let eye = [100.0, 0.0, 0.0];
        assert!(within_reach([100.0, 0.0, 0.0, 0.0], eye, 0.0));
        assert!(within_reach([600.0, 0.0, 0.0, 100.0], eye, 400.0));
        assert!(!within_reach([600.0, 0.0, 0.0, 99.0], eye, 400.0));
        assert!(within_reach([100.0, 3000.0, 4000.0, 0.0], eye, 5000.0));
    }

    /// The reach send sends only what the helper lacks: the bones of a skinned instance, and the
    /// transform of a moved one, for an instance that the frame did not display, that has its
    /// record, that the table draws, and that comes within the reach.
    #[test]
    fn the_reach_send_takes_the_instances_that_the_frame_did_not_display() {
        let (frame, eye, reach) = (5, [0.0; 3], 1000.0);
        let near = [500.0, 0.0, 0.0, 10.0];
        let far = [2000.0, 0.0, 0.0, 10.0];
        let at = [7u32; TRANSFORM_WORDS];
        let moved = [8u32; TRANSFORM_WORDS];
        let mut still = Instance::new(1, CLASS_UNKNOWN, 1, 2, 0, false, false, false);
        still.filled = true;
        still.sent = true;
        still.transform = at;
        assert_eq!(reach_work(&still, frame, near, eye, reach, |_| false, || at), Reach::Current);
        assert_eq!(reach_work(&still, frame, near, eye, reach, |_| false, || moved), Reach::Move);
        assert_eq!(reach_work(&still, frame, far, eye, reach, |_| false, || moved), Reach::Out);
        still.displayed_frame = frame;
        assert_eq!(
            reach_work(&still, frame, near, eye, reach, |_| false, || moved),
            Reach::Out,
            "displayed"
        );
        still.displayed_frame = frame - 1;
        still.sent = false;
        assert_eq!(
            reach_work(&still, frame, near, eye, reach, |_| false, || moved),
            Reach::Out,
            "no record"
        );
        let mut skinned = Instance::new(2, CLASS_UNKNOWN, 1, 2, 0, true, false, false);
        skinned.filled = true;
        skinned.sent = true;
        assert_eq!(reach_work(&skinned, frame, near, eye, reach, |_| true, || at), Reach::Bones);
        assert_eq!(reach_work(&skinned, frame, near, eye, reach, |_| false, || at), Reach::Out);
        // It walked to where its shadow is not seen, from where the helper still has its pose.
        let mut walked = Instance::new(5, CLASS_UNKNOWN, 1, 2, 0, true, false, false);
        (walked.filled, walked.sent, walked.posed_bound) = (true, true, near);
        assert_eq!(
            reach_work(&walked, frame, far, eye, reach, |b| b == near, || at),
            Reach::Bones
        );
        walked.posed_bound = far;
        assert_eq!(reach_work(&walked, frame, far, eye, reach, |b| b == near, || at), Reach::Out);
        let mut particles = Instance::new(3, CLASS_UNKNOWN, 1, 2, 0, false, false, true);
        particles.filled = true;
        particles.sent = true;
        assert_eq!(
            reach_work(&particles, frame, near, eye, reach, |_| false, || moved),
            Reach::Out,
            "at its place"
        );
    }

    /// An instance of class `class` for the tests of the prologue, with `filled` and `sent`.
    fn prologue_instance(id: u32, class: u32, filled: bool, sent: bool, skinned: bool) -> Instance {
        let mut instance = Instance::new(id, class, 1, 2, 0, skinned, false, false);
        instance.filled = filled;
        instance.sent = sent;
        instance
    }

    /// The prologue's walk (W863, test 1 of the page): of an instance that the scene displayed,
    /// one filled and not displayed, one skinned and not displayed, one of the sky's class and
    /// one not filled, it sends exactly the second and the third, in the order of the ids. A
    /// planted failure of the send counts one failed instance and leaves `sent` clear. A texture
    /// that needs the texture manager and a class with no draw of the table each have their
    /// own count, not a failure (verdict 1269 f2). A second walk tries the send of the failed
    /// and the refused instance again.
    #[test]
    fn the_prologue_sends_the_filled_instances_that_the_scene_did_not_send() {
        let _turn = crate::main_thread::TestTurn::take();
        let before = crate::shadow::main_thread_for_test();
        let mt = unsafe { MainThread::claim() };
        let kept = core::mem::take(&mut tables(&mt).instances);
        let shapes: [usize; 9] = core::array::from_fn(|i| 0x7703_0000 + i * 0x1000);
        {
            let mut t = tables(&mt);
            t.instances
                .insert(shapes[0], prologue_instance(103, CLASS_OBJECT, true, true, false));
            t.instances
                .insert(shapes[1], prologue_instance(102, CLASS_OBJECT, true, false, false));
            t.instances
                .insert(shapes[2], prologue_instance(101, CLASS_UNKNOWN, true, false, true));
            t.instances
                .insert(shapes[3], prologue_instance(104, CLASS_SKY_DOME, true, false, false));
            t.instances
                .insert(shapes[4], prologue_instance(105, CLASS_OBJECT, false, false, false));
            t.instances
                .insert(shapes[5], prologue_instance(106, CLASS_OBJECT, true, false, false));
            t.instances
                .insert(shapes[6], prologue_instance(107, CLASS_OBJECT, true, false, false));
            t.instances
                .insert(shapes[7], prologue_instance(108, CLASS_OBJECT, true, false, false));
            t.instances
                .insert(shapes[8], prologue_instance(109, CLASS_OBJECT, true, false, false));
        }
        let live = |candidate: &Candidate| match candidate.id {
            108 => ShapeCheck::NoDrawKind,
            _ => ShapeCheck::Live {
                kind: crate::link::DRAW_SHAPE,
                model_data: 0,
            },
        };
        let mut sent = Vec::new();
        let counts = prologue_walk(
            &mt,
            live,
            |_| None,
            |candidate, _, _| match candidate.id {
                106 => PrologueSent::Failed,
                107 => PrologueSent::NeedsManager,
                109 => PrologueSent::NotInFile,
                108 => panic!("a class with no draw of the table was sent"),
                id => {
                    tables(&mt).instances.get_mut(&candidate.shape).unwrap().sent = true;
                    sent.push(id);
                    PrologueSent::Sent { posed: true }
                }
            },
        );
        assert_eq!(sent, [101, 102]);
        assert_eq!(
            counts,
            PrologueCounts {
                sent: 2,
                skinned: 1,
                no_bones: 0,
                drawn: 1,
                not_filled: 1,
                at_place: 1,
                failed: 1,
                skipped: 0,
                outside: 0,
                outside_triangles: 0,
                no_table_draw: 1,
                needs_manager: 1,
                not_in_file: 1,
            }
        );
        assert!(!tables(&mt).instances[&shapes[5]].sent, "the failed instance counts as sent");
        assert!(!tables(&mt).instances[&shapes[6]].sent, "the refused instance counts as sent");
        assert!(
            !tables(&mt).instances[&shapes[8]].sent,
            "the instance with no texture in the file counts as sent"
        );
        let mut again = Vec::new();
        let counts = prologue_walk(
            &mt,
            live,
            |_| None,
            |candidate, _, _| {
                again.push(candidate.id);
                PrologueSent::Failed
            },
        );
        assert_eq!(again, [106, 107, 109]);
        assert_eq!((counts.drawn, counts.failed, counts.no_table_draw), (3, 3, 1));
        tables(&mt).instances = kept;
        crate::shadow::restore_main_thread(before);
    }

    /// An instance whose shape is outside the scene graphs is counted and not sent; a skinned
    /// instance whose bones failed is sent and counted apart.
    #[test]
    fn the_prologue_counts_the_outside_shapes_and_the_failed_bones() {
        let _turn = crate::main_thread::TestTurn::take();
        let before = crate::shadow::main_thread_for_test();
        let mt = unsafe { MainThread::claim() };
        let kept = core::mem::take(&mut tables(&mt).instances);
        {
            let mut t = tables(&mt);
            t.instances
                .insert(0x7704_0000, prologue_instance(111, CLASS_UNKNOWN, true, false, true));
            t.instances
                .insert(0x7704_1000, prologue_instance(112, CLASS_OBJECT, true, false, false));
        }
        let live = |_: &Candidate| ShapeCheck::Live {
            kind: crate::link::DRAW_SHAPE,
            model_data: 0,
        };
        let counts = prologue_walk(
            &mt,
            live,
            |candidate| (candidate.id == 112).then_some(12),
            |candidate, _, _| {
                assert_eq!(candidate.id, 111, "an outside shape was sent");
                PrologueSent::Sent { posed: false }
            },
        );
        assert_eq!(
            (
                counts.sent,
                counts.skinned,
                counts.no_bones,
                counts.outside,
                counts.outside_triangles
            ),
            (1, 1, 1, 1, 12)
        );
        tables(&mt).instances = kept;
        crate::shadow::restore_main_thread(before);
    }

    /// A shape for the guard's tests: the words of an `NiGeometry` with `vtable`, whose model
    /// data has `data_vtable` and `unique`. The two blocks must live as long as the shape is used.
    fn guard_shape(vtable: usize, data_vtable: usize, unique: u32) -> (Vec<u32>, Vec<u32>) {
        use crate::gen::layouts::NiGeometryData as GD;
        let mut data = vec![0u32; GD::SIZE / 4 + 1];
        data[0] = data_vtable as u32;
        data[GD::uniqueID / 4] = unique;
        let mut shape = vec![0u32; NiGeometry::SIZE / 4 + 1];
        shape[0] = vtable as u32;
        shape[GEOMETRY_MODEL_DATA / 4] = data.as_ptr() as u32;
        (shape, data)
    }

    /// The guard of a kept shape (W863, test 2 of the page; R1 of verdict 1269): a destroyed
    /// shape (the vtable of `NiRefObject`), model data with another unique id, and model data
    /// with no vtable of a data class are not the shape of the instance. The walk skips and
    /// counts each, sends nothing for it, and leaves `sent` clear.
    #[test]
    fn the_guard_skips_a_shape_that_is_not_the_instances() {
        const TRI_SHAPE: usize = 0x7508B0;
        const TRI_SHAPE_DATA: usize = 0x750860;
        const REF_OBJECT: usize = 0x7469B8;
        let _turn = crate::main_thread::TestTurn::take();
        let before = crate::shadow::main_thread_for_test();
        let mt = unsafe { MainThread::claim() };
        let blocks = [
            guard_shape(TRI_SHAPE, TRI_SHAPE_DATA, 7),
            guard_shape(REF_OBJECT, TRI_SHAPE_DATA, 7),
            guard_shape(TRI_SHAPE, TRI_SHAPE_DATA, 8),
            guard_shape(TRI_SHAPE, REF_OBJECT, 7),
            guard_shape(0x74FCE8, TRI_SHAPE_DATA, 7),
        ];
        let shape = |i: usize| blocks[i].0.as_ptr() as usize;
        // The serial of each data with the unique id 7, as a note of a draw makes it.
        let serial = |i: usize| unsafe { crate::geometry_stream::stream_handle(&mt, blocks[i].1.as_ptr() as u32, 7) };
        let serials: Vec<u32> = (0..blocks.len()).map(serial).collect();
        let draw_shape = crate::link::DRAW_SHAPE;
        unsafe {
            assert_eq!(
                check_shape(&mt, shape(0), 0, serials[0]),
                ShapeCheck::Live {
                    kind: draw_shape,
                    model_data: blocks[0].1.as_ptr() as usize
                }
            );
            assert_eq!(
                check_shape(&mt, shape(0), crate::link::DRAW_STRIPS, serials[0]),
                ShapeCheck::NotTheShape
            );
            assert_eq!(
                check_shape(&mt, shape(0), 0, serials[1]),
                ShapeCheck::NotTheShape,
                "another geometry"
            );
            for i in 1..4 {
                assert_eq!(
                    check_shape(&mt, shape(i), 0, serials[i]),
                    ShapeCheck::NotTheShape,
                    "block {i}"
                );
            }
            assert_eq!(check_shape(&mt, shape(4), 0, serials[4]), ShapeCheck::NoDrawKind);
            assert_eq!(check_shape(&mt, 0x10, 0, serials[0]), ShapeCheck::NotTheShape, "no page");
        }
        let kept = core::mem::take(&mut tables(&mt).instances);
        for i in 1..4 {
            let mut instance = prologue_instance(120 + i as u32, CLASS_OBJECT, true, false, false);
            instance.geometry = serials[i];
            tables(&mt).instances.insert(shape(i), instance);
        }
        let counts = prologue_walk(
            &mt,
            |candidate| unsafe { check_shape(&mt, candidate.shape, candidate.kind, candidate.geometry) },
            |candidate| panic!("the instance {} was read past the guard", candidate.id),
            |candidate, _, _| panic!("the instance {} was sent", candidate.id),
        );
        assert_eq!((counts.skipped, counts.sent, counts.failed), (3, 0, 0));
        assert!(tables(&mt).instances.values().all(|instance| !instance.sent));
        tables(&mt).instances = kept;
        crate::shadow::restore_main_thread(before);
    }

    /// A shape whose parent chain ends at a node with no parent that is not a listed root is
    /// outside the scene graphs (verdict 1269 f2): the walk counts it and its triangles, sends
    /// nothing, and names it in one line of the session. With that node as a root, the shape is
    /// inside.
    #[test]
    fn a_chain_to_a_node_that_is_no_root_is_outside() {
        const TRI_SHAPE: usize = 0x7508B0;
        const TRI_SHAPE_DATA: usize = 0x750860;
        // A vtable address of the engine's range: the chain reads no further into the node.
        const NODE: u32 = 0x0075_0000;
        const ID: u32 = 131;
        let _turn = crate::main_thread::TestTurn::take();
        let before = crate::shadow::main_thread_for_test();
        let mt = unsafe { MainThread::claim() };
        let mut node = vec![0u32; NiAVObject::SIZE / 4 + 1];
        node[0] = NODE;
        let (mut shape_words, mut data) = guard_shape(TRI_SHAPE, TRI_SHAPE_DATA, 7);
        shape_words[PARENT / 4] = node.as_ptr() as u32;
        data[crate::gen::layouts::NiTriBasedGeomData::triangleCount / 4] = 12;
        let shape = shape_words.as_ptr() as usize;
        let candidate = Candidate {
            shape,
            id: ID,
            kind: crate::link::DRAW_SHAPE,
            geometry: 0,
            skinned: false,
            displayed_frame: u32::MAX,
        };
        let named = |mt: &MainThread| {
            let open = OUTSIDE_NAMED.get(mt);
            let set = open.as_ref();
            (
                set.map_or(0, |named| named.len()),
                set.is_some_and(|named| named.contains(&ID)),
            )
        };
        let (lines_before, _) = named(&mt);
        let other_root = [0x1234_5678usize];
        unsafe {
            assert_eq!(outside_scene_graphs(&mt, &candidate, &[node.as_ptr() as usize], 5), None);
        }
        let kept = core::mem::take(&mut tables(&mt).instances);
        tables(&mt)
            .instances
            .insert(shape, prologue_instance(ID, CLASS_OBJECT, true, false, false));
        for walk in 0..2 {
            let counts = prologue_walk(
                &mt,
                |_| ShapeCheck::Live {
                    kind: crate::link::DRAW_SHAPE,
                    model_data: data.as_ptr() as usize,
                },
                |candidate| unsafe { outside_scene_graphs(&mt, candidate, &other_root, 5) },
                |candidate, _, _| panic!("the outside instance {} was sent", candidate.id),
            );
            assert_eq!(
                (counts.outside, counts.outside_triangles, counts.sent, counts.failed),
                (1, 12, 0, 0),
                "walk {walk}"
            );
            assert_eq!(named(&mt), (lines_before + 1, true), "walk {walk}: one line in the session");
        }
        tables(&mt).instances = kept;
        crate::shadow::restore_main_thread(before);
    }

    /// A reset asks for the prologue (W863, test 3 of the page: `tee` and `tee_frames` reset the
    /// table), and the end of the next main view's scene takes the ask once. With no file that
    /// takes frames, the ask is taken and nothing is sent (test 4).
    #[test]
    fn a_reset_asks_for_the_prologue_once() {
        let _turn = crate::main_thread::TestTurn::take();
        let before = crate::shadow::main_thread_for_test();
        let mt = unsafe { MainThread::claim() };
        unsafe { reset(&mt, "a test") };
        assert!(tables(&mt).prologue_due);
        assert!(!capture::file_takes_frames(), "a test has a capture file");
        assert!(core::mem::take(&mut tables(&mt).prologue_due));
        assert!(!tables(&mt).prologue_due);
        crate::shadow::restore_main_thread(before);
    }

    /// The prologue goes before the reach send, so that the cast test reads the instances that
    /// the prologue sent (W863 item 13). With no prologue due, only the reach send runs.
    #[test]
    fn the_prologue_goes_before_the_cast_test() {
        let order = core::cell::RefCell::new(Vec::new());
        main_view_end(
            true,
            || order.borrow_mut().push("prologue"),
            || order.borrow_mut().push("reach"),
        );
        assert_eq!(*order.borrow(), ["prologue", "reach"]);
        order.borrow_mut().clear();
        main_view_end(
            false,
            || order.borrow_mut().push("prologue"),
            || order.borrow_mut().push("reach"),
        );
        assert_eq!(*order.borrow(), ["reach"]);
    }

    /// The cast test (W437 8.1, D1438) reads every instance with a record in the helper, except
    /// one that the main view's list holds in this send and one drawn only at its place.
    #[test]
    fn the_cast_test_reads_the_instances_out_of_the_main_view() {
        let mut instance = Instance::new(1, CLASS_OBJECT, 1, 2, 0, false, false, false);
        assert!(!cast_tested(&instance, Some(3)), "no record");
        instance.filled = true;
        instance.sent = true;
        assert!(cast_tested(&instance, Some(3)));
        assert!(cast_tested(&instance, None), "a closed list holds nothing");
        instance.listed_send = 3;
        assert!(!cast_tested(&instance, Some(3)), "listed in the main view");
        assert!(cast_tested(&instance, Some(4)), "listed in an earlier send");
        // A display in another scene (a reflection, the first person) does not stop the test.
        instance.listed_send = 0;
        instance.displayed_frame = 9;
        assert!(cast_tested(&instance, Some(3)));
        let mut particles = Instance::new(2, CLASS_OBJECT, 1, 2, 0, false, false, true);
        particles.filled = true;
        particles.sent = true;
        assert!(!cast_tested(&particles, Some(3)), "at its place");
    }

    /// The actors, the loose objects and what moved lately get a visit in every walk; a static, and
    /// an actor out of the world scene, in its turn.
    #[test]
    fn what_can_move_is_in_every_walk() {
        use crate::animation::{CastWithheld, Withheld};
        let instance = |class, skinned| Instance::new(1, class, 1, 2, 0, skinned, false, false);
        let (actor, loose) = (instance(CLASS_OBJECT, true), instance(CLASS_UNKNOWN, false));
        let mut fixed = instance(CLASS_OBJECT, false);
        for mover in [&actor, &loose] {
            assert_eq!(next_visit(mover, None, 100), Fate::Every);
            assert_eq!(next_visit(mover, Some(CastWithheld::Walk(Withheld::Above)), 100), Fate::Every);
            assert_eq!(next_visit(mover, Some(CastWithheld::Outside), 100), Fate::Turns);
        }
        assert_eq!(next_visit(&fixed, None, 1), Fate::Turns);
        fixed.walk_moved = 100;
        assert_eq!(next_visit(&fixed, None, 100 + MOVED_WALKS - 1), Fate::Every);
        assert_eq!(next_visit(&fixed, None, 100 + MOVED_WALKS), Fate::Turns);
    }

    /// A state goes only at a change, and only for an instance whose record the helper has; a
    /// record of the instance sets the cast on.
    #[test]
    fn the_instance_record_has_one_writer() {
        // `send_instance` resets `cast_off` with each record, as the helper turns the cast on at
        // each record; a second writer without the reset left the two sides apart (2026-12-21).
        let source = include_str!("instance_stream.rs");
        let call = concat!("capture::", "instance(&words");
        assert_eq!(source.matches(call).count(), 1, "one writer of the INSTANCE record");
    }

    /// W680: after a reset the lights record goes one time with no change, also for an instance
    /// with no lights and for one whose list is now empty; a new instance sends only a change.
    #[test]
    fn the_lights_go_again_after_a_reset() {
        let mut instance = Instance::new(1, CLASS_OBJECT, 1, 2, 0, false, false, false);
        assert!(
            !instance.takes_lights(&[], 0xFF00_0000),
            "a new instance: what the helper starts with"
        );
        assert!(instance.takes_lights(&[], 0xFF10_2030), "the ambient light changed");
        assert!(!instance.takes_lights(&[], 0xFF10_2030));
        instance.records_again();
        assert!(!instance.sent);
        assert!(instance.takes_lights(&[], 0xFF10_2030), "the same values after a reset");
        assert!(!instance.takes_lights(&[], 0xFF10_2030), "one time");
        assert!(instance.takes_lights(&[7], 0xFF10_2030));
        instance.records_again();
        assert!(instance.takes_lights(&[], 0xFF10_2030), "the helper can hold the old list");
    }

    #[test]
    fn the_cast_state_goes_at_a_change() {
        let mut instance = Instance::new(1, CLASS_OBJECT, 1, 2, 0, false, false, false);
        assert_eq!(cast_change(&instance, true), None, "no record in the helper");
        instance.sent = true;
        assert_eq!(cast_change(&instance, false), None);
        assert_eq!(cast_change(&instance, true), Some(true));
        instance.cast_off = true;
        assert_eq!(cast_change(&instance, true), None);
        assert_eq!(cast_change(&instance, false), Some(false));
        // A reset: the record goes again at the next display, and it sets the cast on.
        instance.sent = false;
        assert_eq!(cast_change(&instance, false), None);
    }

    /// A display in any scene marks the instance as displayed in the frame.
    #[test]
    fn a_display_marks_the_frame_of_the_instance() {
        let mut instance = Instance::new(4, CLASS_UNKNOWN, 1, 2, 0, false, false, false);
        assert_eq!(instance.displayed_frame, u32::MAX);
        show_in_view(&mut instance, Some(2), 9, None);
        assert_eq!(instance.displayed_frame, 9);
    }

    /// Instances for the tests of the main view's list (form D), in mode gpu. Each shape is a
    /// block of zeroed memory, so that `draw` can read it, and its instance has the values of a
    /// draw with the zero world: a draw of it takes the table's branch and writes no record.
    struct ListTest {
        _memory: Vec<Vec<u32>>,
        shapes: Vec<usize>,
        mode: Option<Mode>,
    }

    impl ListTest {
        fn new(mt: &MainThread, ids: &[u32]) -> ListTest {
            let memory: Vec<Vec<u32>> = ids.iter().map(|_| vec![0u32; 0x100]).collect();
            let shapes: Vec<usize> = memory.iter().map(|block| block.as_ptr() as usize).collect();
            let mut tables_open = tables(mt);
            let t = &mut *tables_open;
            for (&shape, &id) in shapes.iter().zip(ids) {
                let mut instance = Instance::new(id, CLASS_UNKNOWN, 1, 2, t.generation, false, false, false);
                instance.filled = true;
                instance.sent = true;
                t.instances.insert(shape, instance);
            }
            t.shown.discard();
            let mode = t.mode.replace(Mode::Gpu);
            ListTest {
                _memory: memory,
                shapes,
                mode,
            }
        }

        /// The table as it was before the test.
        fn end(self, mt: &MainThread) {
            let mut tables_open = tables(mt);
            let t = &mut *tables_open;
            for shape in &self.shapes {
                t.instances.remove(shape);
            }
            t.shown.discard();
            t.mode = self.mode;
        }
    }

    /// A draw of the retained shape, with the values of [`ListTest`].
    unsafe fn table_draw(mt: &MainThread, shape: usize, id: u32) -> bool {
        table_draw_from(mt, shape, id, false)
    }

    /// As [`table_draw`], in the flush of the engine's main sorted queue with `queued`.
    unsafe fn table_draw_from(mt: &MainThread, shape: usize, id: u32, queued: bool) -> bool {
        draw(
            mt,
            shape,
            id,
            &[0.0; 16],
            true,
            &[0; 14],
            None,
            None,
            0xFF00_0000,
            &[],
            &[],
            0,
            queued,
        )
    }

    /// A shape of [`ListTest`] as `consider` leaves a new one for its first draw: its instance
    /// has no values and no record, and the shape has no mark. Its alpha property blends, and
    /// the engine sorts it. The memory of its properties must live as long as the shape is used.
    unsafe fn new_sorted_blend(mt: &MainThread, shape: usize) -> [Vec<u32>; 2] {
        let mut alpha = vec![0u32; 0x20];
        let mut property_state = vec![0u32; 0x20];
        wr::<u16>(alpha.as_mut_ptr() as usize, PROPERTY_FLAGS, ALPHA_BLEND);
        wr(
            property_state.as_mut_ptr() as usize,
            PS::propAlpha,
            alpha.as_mut_ptr() as usize,
        );
        wr(shape, GEOMETRY_PROPERTY_STATE, property_state.as_mut_ptr() as usize);
        assert!(alpha_sorts(rd(rd(shape, GEOMETRY_PROPERTY_STATE), PS::propAlpha)));
        let mut tables_open = tables(mt);
        let t = &mut *tables_open;
        let instance = t.instances.get_mut(&shape).unwrap();
        instance.filled = false;
        instance.sent = false;
        mark(shape, false);
        [alpha, property_state]
    }

    /// The ids of the places in the queue among the records of `capture::test_record_tags`.
    fn places(records: &[(u32, u32)]) -> Vec<u32> {
        let queued = records.iter().filter(|record| record.0 == capture::tag::INSTANCE_QUEUED);
        queued.map(|record| record.1).collect()
    }

    /// A world scene that begins in mode off, and then mode gpu: its list stays closed.
    unsafe fn begin_scene_on_a_closed_list(mt: &MainThread) {
        set_mode(mt, Mode::Off);
        scene_begin(mt, SCENE_WORLD, 0, Route::Main, 1);
        set_mode(mt, Mode::Gpu);
        assert!(!tables(mt).shown.open);
    }

    /// The next frame, for `queued_now`.
    fn next_frame(mt: &MainThread) {
        let mut t = tables(mt);
        t.frame = t.frame.wrapping_add(1);
    }

    /// The ids of the main view's send in progress.
    fn listed_ids(mt: &MainThread) -> Vec<u32> {
        tables(mt).shown.ids.clone()
    }

    /// A world display joins view 0's list once, however often the engine displays the shape
    /// before the send.
    #[test]
    fn a_world_display_joins_view_0s_list_once() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[71, 72]);
            let (a, b) = (test.shapes[0], test.shapes[1]);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert!(table_draw(&mt, a, 71));
            assert!(table_draw(&mt, a, 71));
            assert!(table_draw(&mt, b, 72));
            assert!(table_draw(&mt, a, 71));
            assert_eq!(listed_ids(&mt), vec![71, 72]);
            assert_eq!(take_shown_list(&mt), Some(vec![71, 72]));
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The water scene's displays (the queue's flush at its end) join the same list as the
    /// world's: one list for the frame, each id once.
    #[test]
    fn a_water_display_joins_the_same_list() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[73, 74]);
            let (a, b) = (test.shapes[0], test.shapes[1]);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert!(table_draw(&mt, a, 73));
            scene_end(&mt);
            scene_begin(&mt, SCENE_WATER, 0, Route::Main, 1);
            assert!(table_draw(&mt, a, 73));
            assert!(table_draw(&mt, b, 74));
            scene_end(&mt);
            assert_eq!(take_shown_list(&mt), Some(vec![73, 74]));
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// At Present the list is the record before `FRAME_END`; the next send starts empty, and a
    /// frame with no world or water scene into the back buffer sends no list.
    #[test]
    fn the_list_goes_before_frame_end_and_starts_again() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[75]);
            let a = test.shapes[0];
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert!(table_draw(&mt, a, 75));
            let shown = take_shown_list(&mt);
            let records = capture::frame_end_records(5, 9, shown.as_deref(), &[3]);
            let tags: Vec<u32> = records.iter().map(|(tag, _)| *tag).collect();
            assert_eq!(
                tags,
                vec![
                    capture::tag::INSTANCE_SHOWN,
                    capture::tag::FRAME_END,
                    capture::tag::FRAME_EVENT
                ]
            );
            assert_eq!(records[0].1, [1u32.to_le_bytes(), 75u32.to_le_bytes()].concat());
            // No scene of the list since the send: no list at the next Present.
            assert_eq!(take_shown_list(&mt), None);
            // The next frame's world scene lists the shape again, in a new send.
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert_eq!(take_shown_list(&mt), Some(vec![]));
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert!(table_draw(&mt, a, 75));
            assert_eq!(take_shown_list(&mt), Some(vec![75]));
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// Mode off writes no list: the switch drops the list so far, and a world scene in mode off
    /// opens none.
    #[test]
    fn mode_off_writes_no_list() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[76]);
            let a = test.shapes[0];
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert!(table_draw(&mt, a, 76));
            set_mode(&mt, Mode::Off);
            assert_eq!(take_shown_list(&mt), None);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            assert_eq!(take_shown_list(&mt), None);
            assert!(listed_ids(&mt).is_empty());
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The two predicates on one kind set: `may_queue` takes the world and the water scene into
    /// any target (the picture of a save keeps the engine's sort); the list takes them only into
    /// the back buffer (`Route::Main`). No other kind is in the set.
    #[test]
    fn may_queue_needs_the_kind_and_the_list_needs_the_kind_and_route_main() {
        use crate::link::{
            SCENE_FIRST_PERSON, SCENE_SHADOW_CASTERS, SCENE_SHADOW_VOLUME, SCENE_SORTED_ALPHA, SCENE_SPLASH, SCENE_UI,
        };
        assert!(main_view_kind(SCENE_WORLD) && main_view_kind(SCENE_WATER));
        for kind in [
            SCENE_OTHER,
            SCENE_SORTED_ALPHA,
            SCENE_SHADOW_VOLUME,
            SCENE_SHADOW_CASTERS,
            SCENE_FIRST_PERSON,
            SCENE_UI,
            SCENE_SPLASH,
            SCENE_LOCAL_MAP,
        ] {
            assert!(!main_view_kind(kind), "kind {kind}");
            assert!(!lists_main_view(kind, Route::Main), "kind {kind}");
        }
        assert!(lists_main_view(SCENE_WORLD, Route::Main));
        assert!(lists_main_view(SCENE_WATER, Route::Main));
        assert!(!lists_main_view(SCENE_WORLD, Route::Places));
        assert!(!lists_main_view(SCENE_WORLD, Route::Engine(ENGINE_PATH_SCENES.len())));
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[]);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Places, 2);
            assert!(may_queue(&mt));
            scene_begin(&mt, SCENE_FIRST_PERSON, 0, Route::Main, 0);
            assert!(!may_queue(&mt));
            scene_begin(&mt, SCENE_WATER, 0, Route::Main, 1);
            assert!(may_queue(&mt));
            scene_end(&mt);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A display in a scene into a rendered texture (a mod's mirror) writes its place and joins
    /// no list.
    #[test]
    fn a_display_into_a_rendered_texture_writes_a_place_and_joins_no_list() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[77]);
            let a = test.shapes[0];
            scene_begin(&mt, SCENE_OTHER, 0, Route::Places, 3);
            let places = *VIEW_PLACES.get(&mt);
            walk_place(&mt, a);
            assert_eq!(*VIEW_PLACES.get(&mt), places + 1);
            note_display(&mut tables(&mt), a);
            assert!(listed_ids(&mt).is_empty());
            assert_eq!(take_shown_list(&mt), None);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A world scene into a texture (the picture of a save): `draw` still takes the table's
    /// branch (the mark, and the place of the scene's view), and the shape joins no list.
    #[test]
    fn a_world_scene_into_a_texture_keeps_the_table_branch_and_joins_no_list() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[78]);
            let a = test.shapes[0];
            scene_begin(&mt, SCENE_WORLD, 0, Route::Places, 2);
            let places = *VIEW_PLACES.get(&mt);
            assert!(table_draw(&mt, a, 78));
            assert_eq!(*VIEW_PLACES.get(&mt), places + 1);
            assert_ne!(rd::<u16>(a, FLAGS) & RETAINED_BIT, 0);
            assert!(listed_ids(&mt).is_empty());
            assert_eq!(take_shown_list(&mt), None);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// In a scene of [`Route::Places`] a draw whose bones failed writes no place and is counted;
    /// a posed draw writes its place. (The bones themselves need the game's renderer.)
    #[test]
    fn a_draw_with_failed_bones_writes_no_place() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[79]);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Places, 2);
            let places = *VIEW_PLACES.get(&mt);
            let left_out = tables(&mt).places_without_bones;
            write_place(&mt, &mut tables(&mt), test.shapes[0], 79, false, false);
            assert_eq!(*VIEW_PLACES.get(&mt), places);
            assert_eq!(tables(&mt).places_without_bones, left_out + 1);
            write_place(&mt, &mut tables(&mt), test.shapes[0], 79, true, false);
            assert_eq!(*VIEW_PLACES.get(&mt), places + 1);
            assert_eq!(tables(&mt).places_without_bones, left_out + 1);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The first draw of a new sorted blend in the flush, in the world or the water scene, sends
    /// its record, joins the main view's list and then writes its place in that flush: the
    /// helper does not draw a listed blend without one (W636). The next frame has no place of
    /// its own until the engine displays the shape again, and then it has one.
    #[test]
    fn the_first_draw_of_a_sorted_blend_in_the_flush_writes_its_place() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            for (kind, id) in [(SCENE_WORLD, 82), (SCENE_WATER, 83)] {
                let test = ListTest::new(&mt, &[id]);
                let a = test.shapes[0];
                let _properties = new_sorted_blend(&mt, a);
                scene_begin(&mt, kind, 0, Route::Main, 1);
                let records = tables(&mt).records;
                capture::test_record_tags(true);
                assert!(table_draw_from(&mt, a, id, true));
                let written = capture::test_record_tags(true);
                assert_eq!(tables(&mt).records, records + 1, "kind {kind}: its first record");
                assert_ne!(rd::<u16>(a, FLAGS) & RETAINED_BIT, 0, "kind {kind}");
                assert_eq!(listed_ids(&mt), [id], "kind {kind}: the helper takes it as displayed");
                assert_eq!(places(&written), [id], "kind {kind}: its place in this frame's flush");
                let at = |tag| written.iter().position(|&record| record == (tag, id)).unwrap();
                assert!(at(capture::tag::INSTANCE) < at(capture::tag::INSTANCE_QUEUED), "kind {kind}");

                assert_eq!(take_shown_list(&mt), Some(vec![id]));
                {
                    let mut t = tables(&mt);
                    t.frame = t.frame.wrapping_add(1);
                }
                assert!(!queued_now(&mt, a), "kind {kind}");
                scene_begin(&mt, kind, 0, Route::Main, 1);
                assert!(places(&capture::test_record_tags(true)).is_empty(), "kind {kind}");
                note_queued(&mt, a);
                assert!(queued_now(&mt, a), "kind {kind}");
                flush_place(&mt, a, true);
                assert_eq!(places(&capture::test_record_tags(false)), [id], "kind {kind}");
                test.end(&mt);
            }
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A shape gets one place when its first draw in the flush and a display of it in the same
    /// frame both could write one: a display from its own entry of the queue or under a node
    /// that the queue took, another draw, and a display before the draw. The water scene of the
    /// same frame adds none. After a read of the back buffer, the next picture has its own.
    #[test]
    fn a_first_draw_and_a_display_in_the_same_send_give_one_place() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[88, 89]);
            let (a, b) = (test.shapes[0], test.shapes[1]);
            let _properties = (new_sorted_blend(&mt, a), new_sorted_blend(&mt, b));
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            capture::test_record_tags(true);
            assert!(table_draw_from(&mt, a, 88, true));
            flush_place(&mt, a, false);
            note_queued(&mt, a);
            flush_place(&mt, a, true);
            assert!(table_draw_from(&mt, a, 88, true));
            scene_end(&mt);
            scene_begin(&mt, SCENE_WATER, 0, Route::Main, 1);
            flush_place(&mt, a, false);
            assert!(table_draw_from(&mt, a, 88, true));
            assert_eq!(places(&capture::test_record_tags(true)), [88]);

            flush_place(&mt, b, false);
            assert!(table_draw_from(&mt, b, 89, true));
            assert_eq!(places(&capture::test_record_tags(true)), [89]);

            send_shown_list(&mt);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            capture::test_record_tags(true);
            flush_place(&mt, a, true);
            assert!(table_draw_from(&mt, b, 89, true));
            assert_eq!(places(&capture::test_record_tags(false)), [88, 89]);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The place of a first draw stands where the flush displays the shape, between the places
    /// of the blends that the queue took as table shapes. Each has one place.
    #[test]
    fn the_place_of_a_first_draw_keeps_the_order_of_the_flush() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[84, 85, 86]);
            let (a, new, c) = (test.shapes[0], test.shapes[1], test.shapes[2]);
            let _properties = new_sorted_blend(&mt, new);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            for shape in [c, a] {
                note_queued(&mt, shape);
            }
            capture::test_record_tags(true);
            flush_place(&mt, a, true);
            assert!(table_draw_from(&mt, new, 85, true));
            flush_place(&mt, c, true);
            assert_eq!(places(&capture::test_record_tags(false)), [84, 85, 86]);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A draw of the main view's kinds writes no place in the queue when the flush does not
    /// draw it, or when its bones failed. A draw in another kind of scene or on the engine's
    /// path writes none, and a draw in a scene of [`Route::Places`] writes one.
    #[test]
    fn only_a_posed_draw_of_the_flush_writes_a_place_in_the_queue() {
        use crate::link::{SCENE_FIRST_PERSON, SCENE_UI};
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[87]);
            let a = test.shapes[0];
            let _properties = new_sorted_blend(&mt, a);
            capture::test_record_tags(true);
            for kind in [SCENE_WORLD, SCENE_WATER] {
                scene_begin(&mt, kind, 0, Route::Main, 1);
                assert!(table_draw(&mt, a, 87));
                write_place(&mt, &mut tables(&mt), a, 87, false, true);
            }
            for kind in [SCENE_FIRST_PERSON, SCENE_UI] {
                scene_begin(&mt, kind, 0, Route::Main, 0);
                assert!(table_draw_from(&mt, a, 87, true));
            }
            scene_begin(&mt, SCENE_WORLD, 0, Route::Engine(ENGINE_PATH_SCENES.len()), 3);
            assert!(!table_draw_from(&mt, a, 87, true));
            assert!(places(&capture::test_record_tags(true)).is_empty());
            scene_begin(&mt, SCENE_WORLD, 0, Route::Places, 2);
            assert!(table_draw_from(&mt, a, 87, true));
            assert_eq!(places(&capture::test_record_tags(false)), [87]);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The list is closed when mode gpu starts in the middle of a scene, and Present then does
    /// not change the number of its send. A draw of the flush on the closed list writes no
    /// place, and the display of the next frame writes its own.
    #[test]
    fn a_draw_before_the_list_opens_does_not_block_the_next_frames_place() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[90]);
            let a = test.shapes[0];
            let _properties = new_sorted_blend(&mt, a);
            begin_scene_on_a_closed_list(&mt);
            capture::test_record_tags(true);
            assert!(table_draw_from(&mt, a, 90, true));
            let closed = places(&capture::test_record_tags(true));
            assert_eq!(take_shown_list(&mt), None);

            next_frame(&mt);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            note_display(&mut tables(&mt), a);
            flush_place(&mt, a, true);
            assert_eq!(listed_ids(&mt), [90]);
            assert_eq!(places(&capture::test_record_tags(false)), [90]);
            assert!(closed.is_empty());
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A read of the back buffer in the middle of a scene closes the list. A draw of the flush
    /// after it writes no place. A new world scene before Present opens the list with the same
    /// number, and the display there writes its place.
    #[test]
    fn a_draw_after_a_read_does_not_block_the_place_of_the_next_scene() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[91]);
            let a = test.shapes[0];
            let _properties = new_sorted_blend(&mt, a);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            send_shown_list(&mt);
            capture::test_record_tags(true);
            assert!(table_draw_from(&mt, a, 91, true));
            let closed = places(&capture::test_record_tags(true));
            scene_end(&mt);

            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            note_display(&mut tables(&mt), a);
            flush_place(&mt, a, true);
            assert_eq!(listed_ids(&mt), [91]);
            assert_eq!(places(&capture::test_record_tags(false)), [91]);
            assert!(closed.is_empty());
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The other way: a display on a closed list writes its place, and it does not block the
    /// place of a draw of the flush in the next frame.
    #[test]
    fn a_display_before_the_list_opens_does_not_block_the_next_frames_draw() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[92]);
            let a = test.shapes[0];
            let _properties = new_sorted_blend(&mt, a);
            begin_scene_on_a_closed_list(&mt);
            capture::test_record_tags(true);
            flush_place(&mt, a, true);
            assert_eq!(places(&capture::test_record_tags(true)), [92]);
            assert_eq!(take_shown_list(&mt), None);

            next_frame(&mt);
            scene_begin(&mt, SCENE_WORLD, 0, Route::Main, 1);
            capture::test_record_tags(true);
            assert!(table_draw_from(&mt, a, 92, true));
            assert_eq!(listed_ids(&mt), [92]);
            assert_eq!(places(&capture::test_record_tags(false)), [92]);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A world display into a target that the helper does not have ([`Route::Engine`] with the
    /// last index) goes as the engine's shape record: `draw` returns false before any instance
    /// work, writes no place and no mark, and the shape joins no list.
    #[test]
    fn a_world_display_into_a_target_the_helper_lacks_goes_as_the_engines_record() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[80]);
            let a = test.shapes[0];
            scene_begin(&mt, SCENE_WORLD, 0, Route::Engine(ENGINE_PATH_SCENES.len()), 3);
            let places = *VIEW_PLACES.get(&mt);
            assert!(!table_draw(&mt, a, 80));
            assert_eq!(*VIEW_PLACES.get(&mt), places);
            assert_eq!(rd::<u16>(a, FLAGS) & RETAINED_BIT, 0);
            assert!(listed_ids(&mt).is_empty());
            assert_eq!(take_shown_list(&mt), None);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// A retained shape displayed in a scene into the back buffer of a kind outside the main
    /// view's list (first person, the interface) goes back to the engine: the display is not
    /// skipped, the mark stays, and the shape joins no list.
    #[test]
    fn a_display_in_a_first_person_scene_goes_back_to_the_engine() {
        use crate::link::{DRAW_SHAPE, SCENE_FIRST_PERSON, SCENE_UI};
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[79]);
            let a = test.shapes[0];
            mark(a, true);
            let handed_back = crate::scene_kinds::handed_back(&mt);
            for kind in [SCENE_FIRST_PERSON, SCENE_UI] {
                scene_begin(&mt, kind, 0, Route::Main, 0);
                assert!(!skipped_display(&mt, a, DRAW_SHAPE), "kind {kind}");
                assert_ne!(rd::<u16>(a, FLAGS) & RETAINED_BIT, 0, "kind {kind}");
            }
            assert_eq!(crate::scene_kinds::handed_back(&mt), handed_back + 2);
            assert_eq!(take_shown_list(&mt), None);
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }

    /// The order of the main view's list is a part of the stream's contract (W535): the ids
    /// are in the order of their first add of the send, an id joins once, and an id that
    /// leaves does not move the others. An id that left and comes again joins at the end.
    #[test]
    fn the_shown_list_keeps_the_order_of_the_first_displays() {
        let mut list = ShownList::new();
        list.open = true;
        let mut sends = [0u32; 5];
        for (id, send) in [10u32, 11, 12, 13, 14].into_iter().zip(sends.iter_mut()) {
            list.add(id, send);
        }
        list.add(11, &mut sends[1]);
        assert_eq!(list.ids, [10, 11, 12, 13, 14], "an id joins once, at its first add");
        list.remove(11, &mut sends[1]);
        assert_eq!(list.ids, [10, 12, 13, 14], "a removal keeps the order of the others");
        list.remove(10, &mut sends[0]);
        assert_eq!(list.ids, [12, 13, 14]);
        list.add(11, &mut sends[1]);
        assert_eq!(list.ids, [12, 13, 14, 11]);
        assert_eq!(list.take(false), Some(vec![12, 13, 14, 11]));
    }

    /// A kept shape whose depth function a Lua write changes in place to "greater", with no
    /// notifier call, leaves the table at its next turn of every 64th frame (W70). With "less
    /// or equal" it stays.
    #[test]
    fn the_64th_frame_turn_rejects_a_depth_function_changed_in_place() {
        let _turn = crate::main_thread::TestTurn::take();
        unsafe {
            let before = crate::shadow::main_thread_for_test();
            let mt = MainThread::claim();
            capture::test_record_deletes(true);
            let test = ListTest::new(&mt, &[81]);
            let shape = test.shapes[0];
            let mut z_buffer = vec![0u32; 0x20];
            let mut property_state = vec![0u32; 0x20];
            let (z, state) = (z_buffer.as_mut_ptr() as usize, property_state.as_mut_ptr() as usize);
            wr(state, PS::propZBuffer, z);
            wr::<u16>(z, PROPERTY_FLAGS, 1);
            wr::<u32>(z, ZP::testFunction, 3);
            let rejects = (*RECHECKS.get(&mt))[6];

            assert!(!periodic_reject(&mt, &mut tables(&mt), shape, state));
            assert!(tables(&mt).instances.contains_key(&shape));
            assert_eq!((*RECHECKS.get(&mt))[6], rejects);

            wr::<u32>(z, ZP::testFunction, 4);
            assert!(periodic_reject(&mt, &mut tables(&mt), shape, state));
            assert!(!tables(&mt).instances.contains_key(&shape));
            assert_eq!((*RECHECKS.get(&mt))[6], rejects + 1);

            assert!(tables(&mt).rejected.remove(&shape));
            test.end(&mt);
            capture::test_record_deletes(false);
            crate::shadow::restore_main_thread(before);
        }
    }
}

/// For the tests of `own_host`: a world scene into the back buffer opens the main view's list,
/// and the instance `id` joins it.
#[cfg(test)]
pub fn test_list_one(mt: &MainThread, id: u32) {
    let mut tables_open = tables(mt);
    let t = &mut *tables_open;
    t.shown.discard();
    t.shown.open = true;
    let mut listed_send = 0;
    t.shown.add(id, &mut listed_send);
}

/// For the tests of `own_host`: the ids of the main view's send in progress, whether a send
/// goes, and the sends at a read of the back buffer so far.
#[cfg(test)]
pub fn test_shown_state(mt: &MainThread) -> (Vec<u32>, bool, u64) {
    let t = tables(mt);
    (t.shown.ids.clone(), t.shown.open, t.shown.sends[1])
}
