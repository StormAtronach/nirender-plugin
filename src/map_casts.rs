//! The tiles of the local map as a source of the table's records (W437 (e'); the Reviewer's
//! verdicts 1256 f6 to f8).
//!
//! In the loaded cells only the game's own shapes cast a sun shadow, from the helper's table: the
//! distant statics do not cast there (render-link's `LoadedCells` of `statics.rs`). A shape comes
//! into the table when the engine draws it. The map tiles give the shapes of a new cell before the
//! camera saw them, so a building behind the player has its shadow in the first frame. A cell
//! whose tile the engine kept from an earlier visit draws no tile: a shape there casts from the
//! first frame in which it is in view.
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
//!   accumulator).
//!
//! The switch `NIRENDER_MAP_DOORS` is for the null test of the tile's pixels (check 4 of verdict
//! 1256 f7): `off` shows no door and no light, `keep` shows them and does not
//! drop their render calls. Unset: shown and dropped.

use core::sync::atomic::{AtomicBool, Ordering};

use crate::engine::{vcall0, vcall1, WORLD_CONTROLLER};
use crate::gen::layouts::{
    Cell as CELL, Cell_ExteriorData as CX, DataHandler as DH, DataHandler_ExteriorData as ED, Entity as EN,
    EntityList as EL, InterfaceNiAVObject as IAV, InterfaceNiTimeController as ITC, MapController as MC, NiAVObject as AV,
    NiGeometry as G, NiTimeController as TC, Record as REC, Reference as REF, WorldController as WC,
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
/// How the map scenes treat the doors and the lights (`NIRENDER_MAP_DOORS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doors {
    /// Shown, recorded, and their render calls dropped.
    On,
    /// Not shown: the map's tiles as the engine draws them.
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
    /// The map's objects node and pick node.
    objects: usize,
    pick: usize,
    /// The nodes of the doors and the lights whose cull the scene cleared.
    shown: Vec<usize>,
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

struct State {
    tile: Option<Tile>,
    /// The cell of the last map scene's tile: the engine reads that tile back after the scene
    /// (`map_tiles`, for its test dump).
    last_tile: Option<[i32; 2]>,
    /// Map scenes, doors and lights shown, shown nodes culled again, shown nodes that were no
    /// longer shown at the end, drops of render calls, records made, displays with a record
    /// already, and of the records made those under a billboard node.
    counts: [u64; STATE_COUNTS],
    refusals: [u64; MAP_REFUSALS + 1],
}

static STATE: MainCell<State> = MainCell::new(State {
    tile: None,
    last_tile: None,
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
const STATE_COUNTS: usize = 8;
const SCENES: usize = 0;
const SHOWN: usize = 1;
const CULLED_AGAIN: usize = 2;
const NOT_SHOWN_AT_END: usize = 3;
const DROPS: usize = 4;
const MADE: usize = 5;
const KNOWN: usize = 6;
const BILLBOARDS: usize = 7;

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

/// A map scene starts (`instance_stream::scene_begin`), before its cull: the doors and the
/// lights of the grid's cells are shown.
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
    let cell = grid.is_some().then(|| {
        let x: f32 = rd(camera, AV::worldTransform_translation);
        let y: f32 = rd(camera, AV::worldTransform_translation + 4);
        [(x / CELL_SIDE).floor() as i32, (y / CELL_SIDE).floor() as i32]
    });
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
        objects: rd(map, MC::nodeObjects),
        pick: rd(map, MC::nodePick),
        shown,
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
            Err(cause) => state.refusals[cause] += 1,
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

/// A map scene ends (`instance_stream::scene_end`): the shown nodes are culled again.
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
    let mut state = STATE.get(t);
    state.counts[CULLED_AGAIN] += tile.shown.len() as u64;
    state.counts[NOT_SHOWN_AT_END] += not_shown;
    state.last_tile = tile.cell;
}

/// The cell of the last map scene's tile, or [`None`] (an interior, or no scene yet).
pub fn last_tile_cell(t: &MainThread) -> Option<[i32; 2]> {
    STATE.get(t).last_tile
}

/// The line of the counts for the report.
pub fn report(t: &MainThread) -> String {
    let state = STATE.get(t);
    let c = state.counts;
    let r = state.refusals;
    format!(
        "map scenes (W437 e'): {} scenes; {} doors and lights shown, {} culled again ({} were culled already at the end); {} render calls dropped; {} records made, {} known; refused: table off {}, rejected {}, not taken {}, no exact translation {}, skinned {}; {} billboard records (doors {:?})",
        c[SCENES],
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
}
