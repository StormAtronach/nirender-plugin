//! The shapes of the loaded cells as a source of the table's records, for the sun's shadow map.
//!
//! In the loaded cells only the game's own shapes cast a sun shadow, from the helper's table: the
//! distant statics do not cast there (`LoadedCells` of the helper's `statics.rs`). A shape comes
//! into the table when the engine draws it, so a building behind the player would have no shadow
//! until it was in view once. This module reads each cell one time, at the first world scene
//! after the cell is loaded, and makes the records of its shapes ([`cell_record`]).
//!
//! The read takes the references with the five base types that the distant land generator parses
//! (`read_plugin` and `from_plugin` of the distantland crate's `usage/src/info/load.rs`), and
//! under each scene node the shapes that the engine's walk would reach
//! (`animation::walk_reaches`). A reference that a script shows later casts from the
//! first frame in which it is in view.
//!
//! The read is in the world scene, and not in the scenes of the local map's tiles: there the
//! engine puts the nodes under the map's root, with other properties, and it draws no tile for a
//! cell whose tile it kept.

use crate::gen::layouts::{
    Cell as CELL, DataHandler as DH, DataHandler_ExteriorData as ED, Entity as EN, EntityList as EL, NiAVObject as AV,
    NiGeometry as G, NiNode as NODE, Record as REC, Reference as REF,
};
use crate::instance_stream::{cell_record, CellRefusal, CELL_REFUSALS};
use crate::link::{DRAW_SHAPE, DRAW_STRIPS};
use crate::main_thread::{MainCell, MainThread};
use crate::mem::rd;
use crate::ports::ni::is_kind_of;

/// `TES3::DataHandler` (the pointer at 0x7C67E0).
const DATA_HANDLER: usize = 0x7C67E0;
/// `DataHandler::ExteriorData::loadingFlags`: loaded (MWSE `ExteriorDataLoadingState::Loaded`).
const LOADED: u32 = 1;
/// `RecordFlags_Delete` and `RecordFlags_Disabled` of a reference (the IDA enum `RecordFlags`).
const FLAG_DELETED: u32 = 0x20;
const FLAG_DISABLED: u32 = 0x800;
/// The base types that the distant land generator takes.
const CAST_TYPES: [[u8; 4]; 5] = [*b"STAT", *b"ACTI", *b"CONT", *b"DOOR", *b"LIGH"];
/// The most references that one list of a cell is walked for: a guard against a broken chain.
const LIST_GUARD: usize = 1 << 16;
/// Bit 0 of the flags of a `NiAVObject`, which `NiAVObject::GetAppCulled` 0x442B30 reads.
const APP_CULLED: u16 = 0x01;
/// The deepest node that the walk down a scene node goes to: a guard against a cycle.
const DEPTH_GUARD: usize = 64;
/// The run-time types of `NiNode`, `NiTriShape` and `NiTriStrips`.
pub(crate) const RTTI_NI_NODE: usize = 0x7DDEB8;
const RTTI_NI_TRI_SHAPE: usize = 0x7DE550;
const RTTI_NI_TRI_STRIPS: usize = 0x7DE5A8;

/// The number of counts of the state: the cells read, their references, the records made, the
/// shapes with a record already.
const COUNTS: usize = 4;
const CELLS: usize = 0;
const REFERENCES: usize = 1;
const MADE: usize = 2;
const KNOWN: usize = 3;
/// The refusal count of a skinned shape, after those of [`CellRefusal`].
const REFUSAL_SKINNED: usize = CELL_REFUSALS;

struct State {
    /// The loaded cells whose shapes were read.
    read: Vec<usize>,
    counts: [u64; COUNTS],
    refusals: [u64; CELL_REFUSALS + 1],
    /// The time of all reads, and of the longest one, in ticks.
    ticks: i64,
    longest: i64,
}

static STATE: MainCell<State> = MainCell::new(State {
    read: Vec::new(),
    counts: [0; COUNTS],
    refusals: [0; CELL_REFUSALS + 1],
    ticks: 0,
    longest: 0,
});
/// Set at the start of the link: the module reads the engine's memory only in the game.
static INSTALLED: crate::sync::InstallState = crate::sync::InstallState::new();

/// Lets the module read the engine's memory. The link calls it at its start.
pub fn install() {
    if INSTALLED.begin() {
        INSTALLED.finish(true);
    }
}

/// The interior cell, or the loaded cells of the 9 exterior entries.
///
/// # Safety
///
/// On the main thread; the data handler is 0 or live, and so are the cells of its entries.
unsafe fn loaded_cells() -> Vec<usize> {
    let data_handler: usize = rd(DATA_HANDLER, 0);
    if data_handler == 0 {
        return Vec::new();
    }
    let interior: usize = rd(data_handler, DH::currentInteriorCell);
    if interior != 0 {
        return vec![interior];
    }
    (0..9)
        .map(|i| rd::<usize>(data_handler, DH::arrayExteriorCellData + i * 4))
        .filter(|&entry| entry != 0 && rd::<u32>(entry, ED::loadingFlags) == LOADED)
        .map(|entry| rd::<usize>(entry, ED::cell))
        .filter(|&cell| cell != 0)
        .collect()
}

/// The cells of `loaded` that are not in `read`. `read` becomes `loaded`, so a cell that comes
/// back is new again: the engine can have made its models again.
fn new_cells(read: &mut Vec<usize>, loaded: Vec<usize>) -> Vec<usize> {
    let new = loaded.iter().copied().filter(|cell| !read.contains(cell)).collect();
    *read = loaded;
    new
}

/// The scene node of a reference that can cast: of one of [`CAST_TYPES`], not deleted, not
/// disabled.
///
/// # Safety
///
/// `reference` is a live reference of a cell's list.
unsafe fn cast_node(reference: usize) -> Option<usize> {
    let base: usize = rd(reference, REF::entity);
    if base == 0 || !CAST_TYPES.contains(&rd::<[u8; 4]>(base, REC::tag)) {
        return None;
    }
    if rd::<u32>(reference, EN::recordFlags) & (FLAG_DELETED | FLAG_DISABLED) != 0 {
        return None;
    }
    let node: usize = rd(reference, EN::sceneNode);
    (node != 0).then_some(node)
}

/// Adds the shapes under `node` that the engine's walk reaches, each with its draw kind.
///
/// # Safety
///
/// `node` is a live `NiAVObject` of the world's scene graph.
pub(crate) unsafe fn shapes_under(node: usize, depth: usize, shapes: &mut Vec<(usize, u32)>) {
    if is_kind_of(node, RTTI_NI_TRI_SHAPE) {
        shapes.push((node, DRAW_SHAPE));
    } else if is_kind_of(node, RTTI_NI_TRI_STRIPS) {
        shapes.push((node, DRAW_STRIPS));
    } else if depth < DEPTH_GUARD && is_kind_of(node, RTTI_NI_NODE) {
        let children: usize = rd(node, NODE::kChildren_storage);
        for i in 0..rd::<u32>(node, NODE::kChildren_endIndex) as usize {
            let child: usize = rd(children, i * 4);
            if child != 0 && crate::animation::walk_reaches(node, child) {
                shapes_under(child, depth + 1, shapes);
            }
        }
    }
}

/// A world scene starts (`instance_stream::scene_begin`): the records of the shapes of each cell
/// that was not loaded at the last world scene.
///
/// # Safety
///
/// On the main thread, in `SetCameraData` of the world camera's `NiCamera::Click`: the cells and
/// their references are live, and the scene graph is up to date.
pub unsafe fn world_scene(t: &MainThread) {
    if !INSTALLED.is_installed() || !crate::capture::recording() {
        return;
    }
    let renderer = crate::engine::renderer();
    if renderer == 0 {
        return;
    }
    let cells = new_cells(&mut STATE.get(t).read, loaded_cells());
    if cells.is_empty() {
        return;
    }
    let start = crate::capture::ticks();
    let mut shapes = Vec::new();
    let mut references = 0;
    for &cell in &cells {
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
                if let Some(node) = cast_node(reference) {
                    if rd::<u16>(node, AV::flags) & APP_CULLED == 0 {
                        references += 1;
                        shapes_under(node, 0, &mut shapes);
                    }
                }
                reference = rd(reference, EN::nextInCollection);
            }
        }
    }
    let mut counts = [cells.len() as u64, references, 0, 0];
    let mut refusals = [0; CELL_REFUSALS + 1];
    for (shape, kind) in shapes {
        if rd::<usize>(shape, G::skinInstance) != 0 {
            refusals[REFUSAL_SKINNED] += 1;
            continue;
        }
        match cell_record(t, shape, kind, renderer, crate::link_client::shape_class(t, shape)) {
            Ok(true) => counts[MADE] += 1,
            Ok(false) => counts[KNOWN] += 1,
            Err(cause) => refusals[cause as usize] += 1,
        }
    }
    let ticks = crate::capture::ticks() - start;
    let mut state = STATE.get(t);
    for (total, n) in state.counts.iter_mut().zip(counts) {
        *total += n;
    }
    for (total, n) in state.refusals.iter_mut().zip(refusals) {
        *total += n;
    }
    state.ticks += ticks;
    state.longest = state.longest.max(ticks);
}

/// The line of the counts for the report.
pub fn report(t: &MainThread) -> String {
    let state = STATE.get(t);
    let c = state.counts;
    let r = state.refusals;
    let ms = |ticks: i64| ticks as f64 * 1000.0 / crate::capture::ticks_per_second() as f64;
    format!(
        "cell casts: {} cells read, {} references; {} records made, {} known; refused: table off {}, rejected {}, not taken {}, no exact translation {}, skinned {}; {:.1} ms, the longest read {:.1} ms",
        c[CELLS],
        c[REFERENCES],
        c[MADE],
        c[KNOWN],
        r[CellRefusal::Off as usize],
        r[CellRefusal::Rejected as usize],
        r[CellRefusal::NotTaken as usize],
        r[CellRefusal::Translation as usize],
        r[REFUSAL_SKINNED],
        ms(state.ticks),
        ms(state.longest)
    )
}

#[cfg(test)]
mod tests {
    use super::new_cells;

    #[test]
    fn a_cell_is_new_when_it_comes_and_when_it_comes_back() {
        let mut read = Vec::new();
        assert_eq!(new_cells(&mut read, vec![1, 2, 3]), [1, 2, 3]);
        assert!(new_cells(&mut read, vec![3, 1, 2]).is_empty());
        assert_eq!(new_cells(&mut read, vec![2, 3, 4]), [4]);
        assert_eq!(new_cells(&mut read, vec![1, 2, 3]), [1]);
        assert!(new_cells(&mut read, Vec::new()).is_empty());
        assert_eq!(new_cells(&mut read, vec![1]), [1]);
    }
}
