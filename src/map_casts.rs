//! The tiles of the local map as a source of the table's records, and the marks of their cells
//! (W437 (e'); the Reviewer's verdicts 1256 f6 to f8).
//!
//! On a cell cross the engine draws the map tile of each new cell, before the world scene of the
//! frame (`DataHandler::updateCellThreadLoader` 0x486620 \[V\]; that it comes before is \[I\] from
//! the call order):
//! 1. `MapController::sub_420DB0` moves the world's own nodes of the 9 grid cells (the interior
//!    cell in an interior) into the map's scene: `sub_420FB0` attaches each cell's statics node
//!    to the map's objects node, its activators node to the map's pick node, its land to the
//!    map's land node. A map display therefore names the same shape as a world display.
//!    `sub_420FB0` also app-culls the scene node of each reference in the cell's persistent,
//!    actor and temporary lists whose base is not an activator, a container or a static.
//! 2. `MapController::sub_41FEA0` draws each new tile: `NiCamera::Click` of the map camera,
//!    1e6 above the cell's centre, with a frustum of +-0.004096 at a unit's distance
//!    (`TES3Game::initGame` 0x417880): the cell's square at the height 0. A tile that the cell
//!    keeps draws no scene (`Cell::sub_4E3210`).
//! 3. `MapController::sub_421100` moves the nodes back. `sub_4212F0` clears the culls of step 1,
//!    except on a reference with the flag 0x800 (disabled).
//!
//! In each map scene this module:
//! - at the scene's start, before the cull (`NiCamera::Click` 0x6CC7B0 calls `SetCameraData`, then
//!   `BeginPaint`, then `CullShow`), clears the app cull of the doors and the lights. The distant
//!   land generator parses five base types (statics, activators, doors, containers, lights:
//!   `read_plugin` and `from_plugin` of the distantland crate's `usage/src/info/load.rs`); the map
//!   shows the first three, so these two are left. Only a reference that `sub_4212F0` would show
//!   again counts: not deleted (`Reference::getVisualNode` 0x4E81A0 gives no node then), not
//!   disabled, with a scene node that is culled now. At the scene's end the module culls exactly
//!   those nodes again;
//! - at each display of a shape under the map's objects node (class `CLASS_OBJECT`, as the
//!   world's object root gives it) or its pick node (`CLASS_UNKNOWN`), after the state push, makes
//!   the table's record of the shape (`instance_stream::map_record`), with no place;
//! - drops the render call of a shape under a node that it showed, so the tile is the engine's
//!   picture (the Reviewer's C8: the state push and the record first, then no render call and no
//!   accumulator);
//! - marks the tile's cell when the scene made a record of each shape that casts (C5), and no
//!   reference of the cell has an `NiLODNode` under its scene node (verdict 1256 f9 C11): the map
//!   camera, 1e6 above the cell, shows another level than the world view, so the tile did not
//!   record the level that the world draws.
//!
//! A world scene that makes a new instance that casts in a marked cell is a gap: the cell loses its
//! mark (C10). A gap of a reference that the game made at run time, with no source file, keeps the
//! mark (f11): it has no distant static, and the table casts it when it is seen.
//!
//! The marks go to the helper (`capture::tag::MAP_MARKS`) at a change: the 3 x 3 cells of the
//! grid and one bit for each marked one. A mark lives while its cell is in the grid. A cell that
//! leaves the grid loses it; a revisit with a kept tile draws no map scene, so the cell keeps the
//! double cast. The shadow sets of the distant statics skip a place only when its footprint is in
//! one marked cell (render-link's `statics.rs`).
//!
//! The switch `NIRENDER_MAP_DOORS` is for the null test of the tile's pixels (check 4 of verdict
//! 1256 f7): `off` shows no door and no light (and marks no cell), `keep` shows them and does not
//! drop their render calls. Unset: shown and dropped.

use core::sync::atomic::{AtomicBool, Ordering};

use crate::engine::{vcall0, vcall1, WORLD_CONTROLLER};
use crate::gen::layouts::{
    Cell as CELL, Cell_ExteriorData as CX, DataHandler as DH, DataHandler_ExteriorData as ED, Entity as EN,
    EntityList as EL, InterfaceNiAVObject as IAV, InterfaceNiTimeController as ITC, MapController as MC, NiAVObject as AV,
    NiExtraData as EXTRA, NiGeometry as G, NiNode as NODE, NiObjectNET as NET, NiTimeController as TC, Record as REC,
    Reference as REF, WorldController as WC,
};
use crate::instance_stream::{MapMade, MapRefusal, MAP_REFUSALS};
use crate::link::{CLASS_OBJECT, CLASS_UNKNOWN, DRAW_SHAPE, DRAW_STRIPS};
use crate::main_thread::{MainCell, MainThread};
use crate::mem::rd;

/// `TES3::DataHandler` (the pointer at 0x7C67E0).
const DATA_HANDLER: usize = 0x7C67E0;
/// The side of an exterior cell.
const CELL_SIDE: f32 = 8192.0;
/// `RecordFlags_Delete` and `RecordFlags_Disabled` of a reference (the IDA enum `RecordFlags`).
const FLAG_DELETED: u32 = 0x20;
const FLAG_DISABLED: u32 = 0x800;
/// The base types that the distant land generator takes and the map does not show.
const SHOWN_TYPES: [[u8; 4]; 2] = [*b"DOOR", *b"LIGH"];
/// The most references that one list of a cell is walked for: a guard against a broken chain.
const LIST_GUARD: usize = 1 << 16;
/// The most nodes of one reference that the walk for an `NiLODNode` reads: past it, the reference
/// counts as one with an `NiLODNode`.
const NODE_GUARD: usize = 1 << 14;
/// The run-time type of the engine's extra data that names a node's reference (MWSE's
/// `RTTIStaticPtr::TES3ObjectExtraData`). Its reference follows the `NiExtraData` part (MWSE's
/// `NI::Tes3ExtraData::reference` at 0x14).
const RTTI_REFERENCE_DATA: usize = 0x7CE280;
const EXTRA_REFERENCE: usize = EXTRA::SIZE;
/// The most parents and extra data records read for a shape's reference.
const EXTRA_GUARD: usize = 256;

/// How the map scenes treat the doors and the lights (`NIRENDER_MAP_DOORS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doors {
    /// Shown, recorded, and their render calls dropped.
    On,
    /// Not shown: the map's tiles as the engine draws them. No cell is marked.
    Off,
    /// Shown and drawn: the null test's arm that must change the tile.
    Keep,
}

fn doors() -> Doors {
    static DOORS: std::sync::OnceLock<Doors> = std::sync::OnceLock::new();
    *DOORS.get_or_init(|| match crate::switches::choice("NIRENDER_MAP_DOORS", &["off", "keep"]) {
        Some("off") => Doors::Off,
        Some("keep") => Doors::Keep,
        _ => Doors::On,
    })
}

/// The map scene in progress.
struct Tile {
    /// The tile's exterior cell, or `None` in an interior.
    cell: Option<[i32; 2]>,
    /// The engine's cell of the tile, or 0 when the grid has none at `cell`.
    cell_record: usize,
    /// The map's objects node and pick node.
    objects: usize,
    pick: usize,
    /// The nodes of the doors and the lights whose cull the scene cleared.
    shown: Vec<usize>,
    /// Displays of shapes that cast and got no record: the cell gets no mark.
    refused: u32,
    /// Displays of shapes that cast: with none, the scene is empty and gives no verdict.
    displays: u32,
}

/// What a display under the map's nodes is ([`classify`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The table's class, or `None` outside the map's objects and pick nodes (the land, the
    /// water).
    pub class: Option<u32>,
    /// A node that the scene showed is above the shape.
    pub shown: bool,
}

/// The class and the shown node of a shape from its parent chain: `parent` gives a node's
/// parent (0 at the root). The walk stops at the map's objects or pick node, or after `guard`
/// nodes (no class then).
pub fn classify(
    shape: usize,
    objects: usize,
    pick: usize,
    shown: &[usize],
    guard: usize,
    parent: impl Fn(usize) -> usize,
) -> Place {
    let mut place = Place {
        class: None,
        shown: false,
    };
    let mut node = parent(shape);
    for _ in 0..guard {
        if node == 0 {
            break;
        }
        if node == objects {
            place.class = Some(CLASS_OBJECT);
            break;
        }
        if node == pick {
            place.class = Some(CLASS_UNKNOWN);
            break;
        }
        if shown.contains(&node) {
            place.shown = true;
        }
        node = parent(node);
    }
    place
}

/// The marked cells, and the record of them that went last.
#[derive(Default)]
struct Marks {
    cells: Vec<[i32; 2]>,
    /// The cells that a gap unmarked (verdict 1256 f9 C10): no tile marks them again until they
    /// leave the grid.
    spoiled: Vec<[i32; 2]>,
    sent: Option<Option<MarksRecord>>,
}

impl Marks {
    /// A gap at `cell` (`note_world_instance`): a marked cell loses its mark for as long as it
    /// stays in the grid, so its distant statics cast again. True when the cell was marked.
    fn unmark_by_gap(&mut self, cell: [i32; 2]) -> bool {
        let Some(at) = self.cells.iter().position(|marked| *marked == cell) else {
            return false;
        };
        self.cells.swap_remove(at);
        self.spoiled.push(cell);
        true
    }
}

/// The words of a `MAP_MARKS` record: the smallest cell of the 3 x 3 grid, and bit `3 * y + x`
/// for the marked cell at `(x, y)` from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarksRecord {
    pub origin: [i32; 2],
    pub mask: u32,
}

/// The marks that stay in the grid `grid` (the cells of the 9 entries; `None` in an interior or
/// without a 3 x 3 block) and their record: `None` for no mark.
pub fn keep_marks(marks: &mut Vec<[i32; 2]>, grid: Option<&[[i32; 2]]>) -> Option<MarksRecord> {
    let Some(grid) = grid else {
        marks.clear();
        return None;
    };
    marks.retain(|cell| grid.contains(cell));
    let origin = [grid.iter().map(|c| c[0]).min()?, grid.iter().map(|c| c[1]).min()?];
    let block = grid.len() == 9
        && grid
            .iter()
            .all(|c| (0..3).contains(&(c[0] - origin[0])) && (0..3).contains(&(c[1] - origin[1])));
    if !block {
        return None;
    }
    let mask = marks.iter().fold(0, |mask, cell| {
        mask | 1 << (3 * (cell[1] - origin[1]) + (cell[0] - origin[0]))
    });
    (mask != 0).then_some(MarksRecord { origin, mask })
}

struct State {
    tile: Option<Tile>,
    /// The cell of the last map scene's tile: the engine reads that tile back after the scene
    /// (`map_tiles`, for its test dump).
    last_tile: Option<[i32; 2]>,
    marks: Marks,
    /// Map scenes, tiles marked, doors and lights shown, shown nodes culled again, shown nodes
    /// that were no longer shown at the end, drops of render calls, records made, displays with
    /// a record already, mark records sent, the gaps (instances that cast and that a world scene
    /// made first in a marked cell), of the records made those under a billboard node, the new
    /// instances of references made at run time in marked cells (no gap), and the exterior
    /// tiles not marked by their [`Unmarked`] reason.
    counts: [u64; STATE_COUNTS],
    refusals: [u64; MAP_REFUSALS + 1],
}

static STATE: MainCell<State> = MainCell::new(State {
    tile: None,
    last_tile: None,
    marks: Marks {
        cells: Vec::new(),
        spoiled: Vec::new(),
        sent: None,
    },
    counts: [0; STATE_COUNTS],
    refusals: [0; MAP_REFUSALS + 1],
});
/// A map scene is open: the display ports test this before they claim the main thread.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Set at the start of the link: the module reads the engine's memory only in the game.
static INSTALLED: crate::sync::InstallState = crate::sync::InstallState::new();

/// A map scene is open: this module cleared the app cull of some nodes and culls them again at
/// the scene's end.
pub fn scene_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// The number of counts of the state.
const STATE_COUNTS: usize = 17;
const SCENES: usize = 0;
const MARKED: usize = 1;
const SHOWN: usize = 3;
const CULLED_AGAIN: usize = 4;
const NOT_SHOWN_AT_END: usize = 5;
const DROPS: usize = 6;
const MADE: usize = 7;
const KNOWN: usize = 8;
const SENT: usize = 9;
const GAPS: usize = 10;
const BILLBOARDS: usize = 11;
const RUN_TIME: usize = 13;
/// The exterior tiles not marked, one count for each [`Unmarked`] reason.
const MISSING_RECORD_ONLY: usize = 2;
const LOD_ONLY: usize = 12;
const BOTH: usize = 14;
const OTHER: usize = 15;
/// The exterior map scenes that displayed no shape that casts ([`Verdict::Empty`]).
const EMPTY: usize = 16;

/// Why an exterior map tile did not mark its cell ([`verdict`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmarked {
    /// A shape that casts got no record, and no reference has an `NiLODNode`.
    MissingRecordOnly,
    /// Each shape that casts got its record, and a reference has an `NiLODNode` (C11).
    LodOnly,
    /// Both reasons.
    Both,
    /// Neither: a gap unmarked the cell before (C10), the doors are off, a shown node was culled
    /// at the scene's end, or the grid has no cell at the tile.
    Other,
}

impl Unmarked {
    /// The index of the reason's count in the state's counts.
    fn count(self) -> usize {
        match self {
            Unmarked::MissingRecordOnly => MISSING_RECORD_ONLY,
            Unmarked::LodOnly => LOD_ONLY,
            Unmarked::Both => BOTH,
            Unmarked::Other => OTHER,
        }
    }
}

/// The verdict of an exterior map scene ([`verdict`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The tile marks its cell.
    Marks,
    /// The scene displayed no shape that casts: a later scene of a cell drawn before, which
    /// tells nothing of the cell. No mark and no reason.
    Empty,
    /// The tile marks no cell, for this reason.
    Unmarked(Unmarked),
}

/// The verdict of a map scene: `None` for an interior scene (no cell, no mark). `empty` is a
/// scene with no display of a shape that casts, `missing` a shape that casts with no record, `lod`
/// a reference of the cell with an `NiLODNode`, and `other` any other reason of
/// [`Unmarked::Other`].
pub fn verdict(exterior: bool, empty: bool, missing: bool, lod: bool, other: bool) -> Option<Verdict> {
    if !exterior {
        return None;
    }
    if empty {
        return Some(Verdict::Empty);
    }
    let reason = match (missing, lod) {
        (true, true) => Some(Unmarked::Both),
        (true, false) => Some(Unmarked::MissingRecordOnly),
        (false, true) => Some(Unmarked::LodOnly),
        (false, false) => other.then_some(Unmarked::Other),
    };
    Some(reason.map_or(Verdict::Marks, Verdict::Unmarked))
}

/// The refusal count of a skinned shape, after those of [`MapRefusal`].
const REFUSAL_SKINNED: usize = MAP_REFUSALS;

/// Lets the module read the engine's memory. The link calls it at its start.
pub fn install() {
    if INSTALLED.begin() {
        INSTALLED.finish(true);
    }
}

/// The grid cells of the data handler: the 9 entries' cells, or the interior cell. Their exterior
/// grids too, for an exterior with 9 cells.
///
/// # Safety
///
/// On the main thread; the data handler is 0 or live, and so are the cells of its entries.
unsafe fn grid_cells() -> (Vec<usize>, Option<Vec<[i32; 2]>>) {
    let data_handler: usize = rd(DATA_HANDLER, 0);
    if data_handler == 0 {
        return (Vec::new(), None);
    }
    let interior: usize = rd(data_handler, DH::currentInteriorCell);
    if interior != 0 {
        return (vec![interior], None);
    }
    let mut cells = Vec::with_capacity(9);
    let mut grids = Vec::with_capacity(9);
    for i in 0..9 {
        let entry: usize = rd(data_handler, DH::arrayExteriorCellData + i * 4);
        let cell: usize = if entry != 0 { rd(entry, ED::cell) } else { 0 };
        if cell == 0 {
            continue;
        }
        cells.push(cell);
        let exterior = cell + CELL::data;
        grids.push([rd::<i32>(exterior, CX::gridX), rd::<i32>(exterior, CX::gridY)]);
    }
    (cells, Some(grids))
}

/// The scene node of a reference that the module shows: a door or a light, not deleted, not
/// disabled.
///
/// # Safety
///
/// `reference` is a live reference of a cell's list.
unsafe fn shown_node(reference: usize) -> Option<usize> {
    let base: usize = rd(reference, REF::entity);
    if base == 0 || !SHOWN_TYPES.contains(&rd::<[u8; 4]>(base, REC::tag)) {
        return None;
    }
    if rd::<u32>(reference, EN::recordFlags) & (FLAG_DELETED | FLAG_DISABLED) != 0 {
        return None;
    }
    let node: usize = rd(reference, EN::sceneNode);
    (node != 0).then_some(node)
}

/// True when a reference of `cell` has an `NiLODNode` under its scene node (C11). The walk reads
/// the references of the cell's three lists, deleted and disabled ones too.
///
/// # Safety
///
/// On the main thread; `cell` is a live cell of the grid, with live references and nodes.
unsafe fn cell_has_lod(cell: usize) -> bool {
    // NiLODNode comes from NiSwitchNode, which comes from NiNode: the run-time types are filled
    // at the game's start, so the base is read here.
    let node_type: usize = rd(crate::animation::RTTI_SWITCH_NODE, crate::ports::ni::RTTI_BASE);
    for list in [
        CELL::refrlistPersistentRefs,
        CELL::refrlistActors,
        CELL::refrlistTemporaryRefs,
    ] {
        let mut reference: usize = rd(cell + list, EL::first);
        for _ in 0..LIST_GUARD {
            if reference == 0 {
                break;
            }
            let node: usize = rd(reference, EN::sceneNode);
            if node != 0 && has_lod(node, node_type) {
                return true;
            }
            reference = rd(reference, EN::nextInCollection);
        }
    }
    false
}

/// True when `root` or a node under it is an `NiLODNode`, or when the tree has more than
/// [`NODE_GUARD`] nodes. `node_type` is the run-time type of `NiNode`.
///
/// # Safety
///
/// `root` is a live `NiAVObject` with live children.
unsafe fn has_lod(root: usize, node_type: usize) -> bool {
    let mut open = vec![root];
    let mut read = 0;
    while let Some(node) = open.pop() {
        read += 1;
        if read > NODE_GUARD || crate::ports::ni::is_kind_of(node, crate::animation::RTTI_LOD_NODE) {
            return true;
        }
        if !crate::ports::ni::is_kind_of(node, node_type) {
            continue;
        }
        let count = rd::<u32>(node, NODE::kChildren_endIndex) as usize;
        let children: usize = rd(node, NODE::kChildren_storage);
        for index in 0..count {
            let child: usize = rd(children, index * 4);
            if child != 0 {
                open.push(child);
            }
        }
    }
    false
}

/// False when the reference of `shape` was made at run time: it has no source file (f11). True
/// for a reference of a game file, and for a shape with no reference that the walk finds. The
/// walk goes up the parents to the first node with the engine's reference extra data, as MWSE's
/// `getTes3Reference(true)`.
///
/// # Safety
///
/// On the main thread; `shape` is a live `NiAVObject` with live parents and extra data.
pub unsafe fn from_game_file(shape: usize) -> bool {
    let mut node = shape;
    for _ in 0..EXTRA_GUARD {
        if node == 0 {
            return true;
        }
        let mut extra: usize = rd(node, NET::extraData);
        for _ in 0..EXTRA_GUARD {
            if extra == 0 {
                break;
            }
            if crate::ports::ni::is_kind_of(extra, RTTI_REFERENCE_DATA) {
                let reference: usize = rd(extra, EXTRA_REFERENCE);
                return reference == 0 || rd::<usize>(reference, EN::sourceMod) != 0;
            }
            extra = rd(extra, EXTRA::next);
        }
        node = rd(node, AV::parentNode);
    }
    true
}

/// A map scene starts (`instance_stream::scene_begin`), before its cull: the marks that left the
/// grid go, and the doors and the lights of the grid's cells are shown.
///
/// # Safety
///
/// On the main thread, in `SetCameraData` of the map camera's `NiCamera::Click`, after
/// `MapController::sub_420DB0` (the engine's order of a map tile). `camera` is the live map camera.
pub unsafe fn scene_begin(t: &MainThread, camera: usize) {
    if !INSTALLED.is_installed() || !crate::capture::recording() {
        return;
    }
    let world_controller: usize = rd(WORLD_CONTROLLER, 0);
    let map: usize = if world_controller != 0 {
        rd(world_controller, WC::mapController)
    } else {
        0
    };
    if map == 0 {
        return;
    }
    let (cells, grid) = grid_cells();
    send_marks(t, grid.as_deref());
    let cell = grid.is_some().then(|| {
        let x: f32 = rd(camera, AV::worldTransform_translation);
        let y: f32 = rd(camera, AV::worldTransform_translation + 4);
        [(x / CELL_SIDE).floor() as i32, (y / CELL_SIDE).floor() as i32]
    });
    // `grid_cells` gives the cells and their grids in one order.
    let cell_record = match (cell, grid.as_deref()) {
        (Some(cell), Some(grids)) => grids.iter().position(|g| *g == cell).map_or(0, |at| cells[at]),
        _ => 0,
    };
    let mut shown = Vec::new();
    if doors() != Doors::Off {
        for cell in cells {
            for list in [
                CELL::refrlistPersistentRefs,
                CELL::refrlistActors,
                CELL::refrlistTemporaryRefs,
            ] {
                let mut reference: usize = rd(cell + list, EL::first);
                for _ in 0..LIST_GUARD {
                    if reference == 0 {
                        break;
                    }
                    if let Some(node) = shown_node(reference) {
                        if vcall0(node, IAV::GetAppCulled) & 0xFF != 0 {
                            vcall1(node, IAV::SetAppCulled, 0);
                            shown.push(node);
                        }
                    }
                    reference = rd(reference, EN::nextInCollection);
                }
            }
        }
    }
    let mut state = STATE.get(t);
    state.counts[SCENES] += 1;
    state.counts[SHOWN] += shown.len() as u64;
    state.tile = Some(Tile {
        cell,
        cell_record,
        objects: rd(map, MC::nodeObjects),
        pick: rd(map, MC::nodePick),
        shown,
        refused: 0,
        displays: 0,
    });
    OPEN.store(true, Ordering::Relaxed);
}

/// The display of a shape in a map scene, after its state went to the renderer: the record of a
/// shape that casts, and true when the display drops the render call (a shape under a shown
/// door or light). The controllers run then, as the display would run them.
///
/// # Safety
///
/// On the main thread, in a display port, after the state push of `shape` (a live geometry of
/// the draw kind `kind`) to `renderer` (the live `NiDX8Renderer`).
pub unsafe fn display(shape: usize, renderer: usize, kind: u32) -> bool {
    if !OPEN.load(Ordering::Relaxed) {
        return false;
    }
    let Some(t) = MainThread::here() else {
        return false;
    };
    let t = &t;
    let place = {
        let state = STATE.get(t);
        let Some(tile) = state.tile.as_ref() else {
            return false;
        };
        classify(
            shape,
            tile.objects,
            tile.pick,
            &tile.shown,
            crate::parent_chain::GUARD,
            |node| rd(node, AV::parentNode),
        )
    };
    let Some(class) = place.class else {
        return false;
    };
    let cast_kind = kind == DRAW_SHAPE || kind == DRAW_STRIPS;
    if cast_kind {
        if let Some(tile) = STATE.get(t).tile.as_mut() {
            tile.displays += 1;
        }
        let made = if place.shown { MapMade::Dropped } else { MapMade::Drawn };
        let outcome = if rd::<usize>(shape, G::skinInstance) != 0 {
            Err(REFUSAL_SKINNED)
        } else {
            crate::instance_stream::map_record(t, shape, kind, renderer, class, made).map_err(|r: MapRefusal| r as usize)
        };
        let mut state = STATE.get(t);
        match outcome {
            Ok(true) => {
                state.counts[MADE] += 1;
                if crate::instance_stream::under_billboard(shape) {
                    state.counts[BILLBOARDS] += 1;
                }
            }
            Ok(false) => state.counts[KNOWN] += 1,
            Err(cause) => {
                state.refusals[cause] += 1;
                if let Some(tile) = state.tile.as_mut() {
                    tile.refused += 1;
                }
            }
        }
    }
    if !place.shown || doors() != Doors::On {
        return false;
    }
    let mut controller: usize = rd(shape, AV::controllers);
    while controller != 0 {
        vcall0(controller, ITC::OnPreDisplay);
        controller = rd(controller, TC::nextController);
    }
    STATE.get(t).counts[DROPS] += 1;
    true
}

/// A map scene ends (`instance_stream::scene_end`): the shown nodes are culled again, and the
/// tile's cell is marked when every shape that casts got its record.
///
/// # Safety
///
/// On the main thread, after `EndPaint` of the map camera's `NiCamera::Click`. The shown nodes
/// are those of [`scene_begin`]: the engine destroys no reference inside a Click.
pub unsafe fn scene_end(t: &MainThread) {
    if !OPEN.swap(false, Ordering::Relaxed) {
        return;
    }
    let Some(tile) = STATE.get(t).tile.take() else {
        return;
    };
    let mut not_shown = 0;
    for &node in &tile.shown {
        if vcall0(node, IAV::GetAppCulled) & 0xFF != 0 {
            not_shown += 1;
        }
        vcall1(node, IAV::SetAppCulled, 1);
    }
    // The LOD walk runs on each exterior tile, also on one with a missing record, so that the
    // counts tell the two reasons apart.
    let lod = tile.cell.is_some() && tile.cell_record != 0 && cell_has_lod(tile.cell_record);
    {
        let mut state = STATE.get(t);
        state.counts[CULLED_AGAIN] += tile.shown.len() as u64;
        state.counts[NOT_SHOWN_AT_END] += not_shown;
        state.last_tile = tile.cell;
        let spoiled = tile.cell.is_some_and(|cell| state.marks.spoiled.contains(&cell));
        let other = spoiled || not_shown != 0 || doors() == Doors::Off || tile.cell_record == 0;
        let empty = tile.displays == 0;
        match (tile.cell, verdict(tile.cell.is_some(), empty, tile.refused != 0, lod, other)) {
            (Some(cell), Some(Verdict::Marks)) => {
                state.counts[MARKED] += 1;
                if !state.marks.cells.contains(&cell) {
                    state.marks.cells.push(cell);
                }
            }
            (_, Some(Verdict::Unmarked(reason))) => state.counts[reason.count()] += 1,
            (_, Some(Verdict::Empty)) => state.counts[EMPTY] += 1,
            _ => {}
        }
    }
    let (_, grid) = grid_cells();
    send_marks(t, grid.as_deref());
}

/// The start of a world scene (`instance_stream::scene_begin`): the marks of the cells that left
/// the grid go before the world's draws, and so before the helper's cast.
///
/// # Safety
///
/// On the main thread; the data handler is 0 or live.
pub unsafe fn world_scene(t: &MainThread) {
    if !INSTALLED.is_installed() || !crate::capture::recording() {
        return;
    }
    let (_, grid) = grid_cells();
    send_marks(t, grid.as_deref());
}

/// Keeps the marks in the grid and sends their record when it changed.
fn send_marks(t: &MainThread, grid: Option<&[[i32; 2]]>) {
    let mut state = STATE.get(t);
    state
        .marks
        .spoiled
        .retain(|cell| grid.is_some_and(|grid| grid.contains(cell)));
    let record = keep_marks(&mut state.marks.cells, grid);
    if state.marks.sent == Some(record) {
        return;
    }
    state.marks.sent = Some(record);
    state.counts[SENT] += 1;
    drop(state);
    // SAFETY: the writer reads no engine memory.
    unsafe { crate::capture::map_marks(record.map(|r| (r.origin, r.mask))) };
}

/// A world scene made a new instance that casts, at `x`, `y` (`instance_stream::consider`): a
/// gap when its cell is marked, as the cell's tile did not record it. Other shapes of the same
/// kind can be out of the view, so the cell loses its mark (verdict 1256 f9 C10): the next world
/// scene sends the changed record, and the cell's distant statics cast again. An instance of a
/// reference made at run time (`from_file` false, [`from_game_file`]) is no gap (f11). Gives the
/// count of the gaps and the cell for a gap, for the log line of the caller.
pub fn note_world_instance(t: &MainThread, x: f32, y: f32, from_file: bool) -> Option<(u64, [i32; 2])> {
    let cell = [(x / CELL_SIDE).floor() as i32, (y / CELL_SIDE).floor() as i32];
    let mut state = STATE.get(t);
    if !from_file {
        if state.marks.cells.contains(&cell) {
            state.counts[RUN_TIME] += 1;
        }
        return None;
    }
    if !state.marks.unmark_by_gap(cell) {
        return None;
    }
    state.counts[GAPS] += 1;
    Some((state.counts[GAPS], cell))
}

/// The cell of the last map scene's tile, or [`None`] (an interior, or no scene yet).
pub fn last_tile_cell(t: &MainThread) -> Option<[i32; 2]> {
    STATE.get(t).last_tile
}

/// The next change sends the marks again: for the start of a capture file.
pub fn reset(t: &MainThread) {
    STATE.get(t).marks.sent = None;
}

/// The line of the counts for the report.
pub fn report(t: &MainThread) -> String {
    let state = STATE.get(t);
    let c = state.counts;
    let r = state.refusals;
    format!(
        "map scenes (W437 e'): {} scenes; {} exterior tiles marked; not marked: missing record only {}, NiLODNode only {}, both {}, other (a gap before, doors off, culled at the end, no grid cell) {}; {} empty exterior scenes (no shape that casts: no verdict); {} doors and lights shown, {} culled again ({} were culled already at the end); {} render calls dropped; {} records made, {} known; refused: table off {}, rejected {}, not taken {}, no exact translation {}, skinned {}; {} billboard records; {} mark records, {} cells marked now; {} gaps (new instances in marked cells; each unmarked its cell), {} cells unmarked now; {} new instances of run-time references in marked cells (no gap) (doors {:?})",
        c[SCENES],
        c[MARKED],
        c[MISSING_RECORD_ONLY],
        c[LOD_ONLY],
        c[BOTH],
        c[OTHER],
        c[EMPTY],
        c[SHOWN],
        c[CULLED_AGAIN],
        c[NOT_SHOWN_AT_END],
        c[DROPS],
        c[MADE],
        c[KNOWN],
        r[MapRefusal::Off as usize],
        r[MapRefusal::Rejected as usize],
        r[MapRefusal::NotTaken as usize],
        r[MapRefusal::Translation as usize],
        r[REFUSAL_SKINNED],
        c[BILLBOARDS],
        c[SENT],
        state.marks.cells.len(),
        c[GAPS],
        state.marks.spoiled.len(),
        c[RUN_TIME],
        doors()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain from a table of parents: `parents[i]` is the parent of node `i`.
    fn chain(parents: &[usize]) -> impl Fn(usize) -> usize + '_ {
        move |node| parents.get(node).copied().unwrap_or(0)
    }

    #[test]
    fn a_shape_under_the_objects_node_is_an_object_and_under_the_pick_node_unknown() {
        // 1 the map root, 2 objects, 3 pick, 4 a cell's statics node, 5 a shape, 6 a door node,
        // 7 a shape of the door.
        let parents = [0, 0, 1, 1, 2, 4, 3, 6];
        let object = classify(5, 2, 3, &[], 64, chain(&parents));
        assert_eq!(
            object,
            Place {
                class: Some(CLASS_OBJECT),
                shown: false
            }
        );
        let door = classify(7, 2, 3, &[6], 64, chain(&parents));
        assert_eq!(
            door,
            Place {
                class: Some(CLASS_UNKNOWN),
                shown: true
            }
        );
    }

    #[test]
    fn a_shape_outside_the_two_nodes_has_no_class() {
        // 8 the land node under the root, 9 a land shape.
        let parents = [0, 0, 1, 1, 2, 4, 3, 6, 1, 8];
        assert_eq!(
            classify(9, 2, 3, &[], 64, chain(&parents)),
            Place {
                class: None,
                shown: false
            }
        );
        // A chain longer than the guard has no class.
        assert_eq!(classify(5, 2, 3, &[], 1, chain(&parents)).class, None);
    }

    fn grid(x: i32, y: i32) -> Vec<[i32; 2]> {
        (0..3).flat_map(|j| (0..3).map(move |i| [x + i, y + j])).collect()
    }

    #[test]
    fn a_mark_is_a_bit_of_the_grid_from_its_smallest_cell() {
        let mut marks = vec![[10, 20], [12, 22]];
        let record = keep_marks(&mut marks, Some(&grid(10, 20)));
        assert_eq!(
            record,
            Some(MarksRecord {
                origin: [10, 20],
                mask: 1 | 1 << 8
            })
        );
    }

    #[test]
    fn a_cell_that_leaves_the_grid_loses_its_mark() {
        let mut marks = vec![[10, 20], [12, 22]];
        // The grid moved one cell in x: (10, 20) left it.
        let record = keep_marks(&mut marks, Some(&grid(11, 20)));
        assert_eq!(marks, vec![[12, 22]]);
        assert_eq!(
            record,
            Some(MarksRecord {
                origin: [11, 20],
                mask: 1 << 7
            })
        );
        // Back to the old grid: the mark of (10, 20) does not come back.
        assert_eq!(
            keep_marks(&mut marks, Some(&grid(10, 20))),
            Some(MarksRecord {
                origin: [10, 20],
                mask: 1 << 8
            })
        );
    }

    #[test]
    fn an_interior_or_a_grid_that_is_not_a_block_has_no_marks_record() {
        let mut marks = vec![[10, 20]];
        let mut broken = grid(10, 20);
        broken[4] = [40, 40];
        assert_eq!(keep_marks(&mut marks, Some(&broken)), None);
        assert_eq!(keep_marks(&mut marks, Some(&grid(10, 20)[..8])), None);
        assert_eq!(keep_marks(&mut marks, None), None);
        assert!(marks.is_empty());
    }

    /// Verdict 1256 f9 C10: a gap unmarks its cell once, and only a marked cell.
    #[test]
    fn a_gap_unmarks_its_cell_and_spoils_it() {
        let mut marks = Marks {
            cells: vec![[10, 20], [11, 20]],
            spoiled: Vec::new(),
            sent: None,
        };
        assert!(marks.unmark_by_gap([10, 20]));
        assert_eq!((marks.cells.clone(), marks.spoiled.clone()), (vec![[11, 20]], vec![[10, 20]]));
        assert!(!marks.unmark_by_gap([10, 20]));
        assert!(!marks.unmark_by_gap([12, 20]));
        assert_eq!(
            keep_marks(&mut marks.cells, Some(&grid(10, 20))),
            Some(MarksRecord {
                origin: [10, 20],
                mask: 1 << 1
            })
        );
    }

    /// Verdict 1256 f17: each exterior tile that marks no cell has one reason; the two reasons of
    /// C5 and C11 count apart and together, and an interior scene has no verdict.
    #[test]
    fn an_unmarked_tile_has_one_reason_and_an_interior_none() {
        let unmarked = |reason| Some(Verdict::Unmarked(reason));
        assert_eq!(
            verdict(true, false, true, false, false),
            unmarked(Unmarked::MissingRecordOnly)
        );
        assert_eq!(verdict(true, false, false, true, false), unmarked(Unmarked::LodOnly));
        assert_eq!(verdict(true, false, true, true, false), unmarked(Unmarked::Both));
        assert_eq!(verdict(true, false, false, false, true), unmarked(Unmarked::Other));
        assert_eq!(verdict(true, false, true, true, true), unmarked(Unmarked::Both));
        assert_eq!(verdict(true, false, false, false, false), Some(Verdict::Marks));
        assert_eq!(verdict(false, false, true, true, true), None, "interior");
        assert_eq!(verdict(false, false, false, false, false), None, "interior");
    }

    /// Verdict 1256 f18: a later scene of a cell that displays no shape that casts gives no
    /// verdict: it neither marks the cell nor counts a reason, also with an NiLODNode.
    #[test]
    fn an_empty_scene_marks_nothing() {
        assert_eq!(verdict(true, true, false, false, false), Some(Verdict::Empty));
        assert_eq!(verdict(true, true, false, true, false), Some(Verdict::Empty));
        assert_eq!(verdict(true, true, false, false, true), Some(Verdict::Empty));
        assert_eq!(verdict(false, true, false, false, false), None, "interior");
    }

    /// The four reasons count apart from each other and from the other counts.
    #[test]
    fn each_reason_has_its_own_count() {
        let reasons = [
            Unmarked::MissingRecordOnly,
            Unmarked::LodOnly,
            Unmarked::Both,
            Unmarked::Other,
        ];
        let mut counts: Vec<usize> = reasons.iter().map(|r| r.count()).collect();
        counts.extend([
            EMPTY,
            SCENES,
            MARKED,
            SHOWN,
            CULLED_AGAIN,
            NOT_SHOWN_AT_END,
            DROPS,
            MADE,
            KNOWN,
            SENT,
            GAPS,
            BILLBOARDS,
            RUN_TIME,
        ]);
        let size = STATE_COUNTS;
        assert!(counts.iter().all(|&c| c < size));
        counts.sort_unstable();
        counts.dedup();
        assert_eq!(counts.len(), size, "each count once");
    }
}
