//! The land grid (W811 step 3; design w811-near-ground-v2, section 10.3): the base texture of
//! each 512-unit square of the 3 x 3 loaded exterior cells, for the helper's ground blend.
//!
//! The retained table holds only the land shapes that were drawn, so the grid comes from the
//! engine's 9 land render slots, drawn or not. At the start of each world scene the plugin reads
//! the 9 entries of `DataHandler::arrayExteriorCellData`. Each entry has its loading state, its
//! cell and its land render slot; a slot has its `Land` and 16 subcell nodes of 16 shapes each
//! (`LandscapeData::createGeom` 0x412BF0). For each shape the plugin takes the square key
//! `floor(centre / 512)` of the shape's world bound, and the base map of its texturing property
//! as the stream's texture handle.
//!
//! The record [`crate::capture::tag::LAND_GRID`] goes only when the grid changed: the word 1,
//! the origin of the grid (the smallest cell grid of the 9, times 16), then 48 x 48 texture
//! handles, row by row from the origin (index `(y - origin y) * 48 + (x - origin x)`), 0 for
//! "no land". The record "none" (the word 0 alone) tells the helper to draw the land as before
//! the grid.
//!
//! The rules:
//! - An entry that is null, has no cell, or is not loaded (loading state 1): nothing new goes,
//!   and the helper keeps the last grid. The background loader `game_threadLoadCells` 0x48FC90
//!   takes a slot at state 2, holds it at 3 while it fills the shapes on its own thread
//!   (0x48FEBA, 0x48FEF8), and then sets 1, 2 or 4. So a slot at 1 is not written by that thread.
//! - The 9 cells must be the 3 x 3 block from the smallest grid. Otherwise nothing new goes.
//! - A land whose grid differs from its cell's, a key outside its cell's squares, or two shapes
//!   in one square: "none", and one log line for each kind of fault.
//! - A slot with no land (`LandscapeData::land` 0, `loadLandAndUpdateGeom` 0x4133A0): its
//!   squares are 0. `Cell::getOrCreateLand` 0x4E2790 gives every loaded exterior cell a land, so
//!   this is an empty slot.
//! - An interior: "none", once.
//! - A child of a subcell node that is not an `NiGeometry` (a mod or a tool can attach one):
//!   the walk skips it and counts it.
//!
//! A capture that starts sends the last grid again ([`reset`]).

use std::time::Instant;

use crate::gen::layouts::{
    Cell as CELL, Cell_ExteriorData as CX, DataHandler as DH, DataHandler_ExteriorData as ED,
    DataHandler_LandscapeData as LD, Land as LAND, NiAVObject as AV, NiGeometry as G, NiNode as N, NiPropertyState as PS,
    NiTexturingProperty as NTP, NiTexturingProperty_Map as MAP,
};
use crate::main_thread::{MainCell, MainThread};
use crate::mem::rd;

/// `TES3::DataHandler` (the pointer at 0x7C67E0).
const DATA_HANDLER: usize = 0x7C67E0;
/// The RTTI of `NiGeometry` (`NiGeometry::GetRTTI` 0x6F4C90).
const RTTI_NI_GEOMETRY: usize = 0x7DEA2C;
/// The squares of a side of the grid: 3 cells of 16.
pub const SIDE: usize = 48;
/// The squares of the grid.
pub const SQUARES: usize = SIDE * SIDE;
/// The squares of a side of a cell (`LandscapeData::createGeom` 0x412BF0: 4 x 4 subcells of
/// 4 x 4 shapes).
const CELL_SQUARES: i32 = 16;
/// The units of a side of a square.
const SQUARE_UNITS: f32 = 512.0;
/// `DataHandler::ExteriorData::loadingFlags`: loaded (MWSE `ExteriorDataLoadingState::Loaded`).
const LOADED: u32 = 1;
/// The subcell nodes of a slot, and the shapes of a subcell node.
const SUBCELLS: usize = 16;
const SHAPES: usize = 16;
/// The frames of the walk's time that the report keeps.
const TIMES_KEPT: usize = 300;

/// One shape of a land slot: the centre of its world bound and its texture handle (0 for a
/// base map with no renderer data).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub centre: [f32; 2],
    pub handle: u32,
}

/// One of the 9 entries, as the walk read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The entry is there, has a cell and is loaded.
    pub loaded: bool,
    /// The grid of the entry's cell.
    pub cell: [i32; 2],
    /// The slot's land: its grid and its shapes. `None` for a slot with no land.
    pub land: Option<([i32; 2], Vec<Shape>)>,
}

/// A fault that makes the grid "none".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A land's grid differs from its cell's.
    LandCell,
    /// A shape's key is outside its cell's squares.
    KeyOutside,
    /// Two shapes have the key of one square.
    KeyTwice,
}

/// What a walk gives.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The grid: its origin in squares and the handles.
    Grid([i32; 2], Box<[u32; SQUARES]>),
    /// The land draws as before the grid.
    None(Fault),
    /// Nothing new: an entry is not loaded.
    NotLoaded,
    /// Nothing new: the cells are not one 3 x 3 block.
    NotABlock,
}

/// The grid of the 9 entries. Pure: the unit tests give it entries of their own.
pub fn build(entries: &[Entry]) -> Outcome {
    if entries.len() != 9 || entries.iter().any(|entry| !entry.loaded) {
        return Outcome::NotLoaded;
    }
    let low = [
        entries.iter().map(|entry| entry.cell[0]).min().unwrap_or(0),
        entries.iter().map(|entry| entry.cell[1]).min().unwrap_or(0),
    ];
    let mut cells: Vec<[i32; 2]> = entries
        .iter()
        .map(|entry| [entry.cell[0] - low[0], entry.cell[1] - low[1]])
        .collect();
    cells.sort_unstable();
    let block: Vec<[i32; 2]> = (0..3).flat_map(|x| (0..3).map(move |y| [x, y])).collect();
    if cells != block {
        return Outcome::NotABlock;
    }

    let origin = [low[0] * CELL_SQUARES, low[1] * CELL_SQUARES];
    let mut handles = Box::new([0u32; SQUARES]);
    let mut filled = vec![false; SQUARES];
    for entry in entries {
        let Some((land_grid, shapes)) = &entry.land else { continue };
        if *land_grid != entry.cell {
            return Outcome::None(Fault::LandCell);
        }
        let first = [entry.cell[0] * CELL_SQUARES, entry.cell[1] * CELL_SQUARES];
        for shape in shapes {
            let key = [
                (shape.centre[0] / SQUARE_UNITS).floor() as i32,
                (shape.centre[1] / SQUARE_UNITS).floor() as i32,
            ];
            let inside = (0..2).all(|axis| key[axis] >= first[axis] && key[axis] < first[axis] + CELL_SQUARES);
            if !inside {
                return Outcome::None(Fault::KeyOutside);
            }
            let index = (key[1] - origin[1]) as usize * SIDE + (key[0] - origin[0]) as usize;
            if core::mem::replace(&mut filled[index], true) {
                return Outcome::None(Fault::KeyTwice);
            }
            handles[index] = shape.handle;
        }
    }
    Outcome::Grid(origin, handles)
}

/// A grid as it goes: the origin in squares and the handle of each square, row by row.
type Grid = ([i32; 2], Box<[u32; SQUARES]>);

/// What went last, and the counts of the walks.
struct State {
    /// The last grid that went, `Some(None)` after "none", `None` when nothing went since the
    /// start or a [`reset`].
    sent: Option<Option<Grid>>,
    walks: u64,
    grids_sent: u64,
    nones_sent: u64,
    not_loaded: u64,
    not_a_block: u64,
    faults: [u64; 3],
    /// The squares of the last grid whose base map had no renderer data.
    no_data_last: u32,
    /// The most such squares in one walk.
    no_data_most: u32,
    /// The squares of the last grid with no land, with the squares with no renderer data.
    no_land_last: u32,
    /// The children of the subcell nodes in the last walk that are not an `NiGeometry`.
    not_shapes_last: u32,
    /// The most such children in one walk.
    not_shapes_most: u32,
    /// The walk's time, microseconds, of the last [`TIMES_KEPT`] walks.
    times: Vec<f32>,
    next_time: usize,
}

static STATE: MainCell<State> = MainCell::new(State {
    sent: None,
    walks: 0,
    grids_sent: 0,
    nones_sent: 0,
    not_loaded: 0,
    not_a_block: 0,
    faults: [0; 3],
    no_data_last: 0,
    no_data_most: 0,
    no_land_last: 0,
    not_shapes_last: 0,
    not_shapes_most: 0,
    times: Vec::new(),
    next_time: 0,
});

/// Set at the start of the link, so that [`send`] reads the engine's memory only in the game,
/// never in a unit test that calls `scene_begin`.
static INSTALLED: crate::sync::InstallState = crate::sync::InstallState::new();

/// Lets [`send`] read the engine's land render slots. The link calls it at its start, beside
/// the installs of the other parts. The land grid has no hook of its own.
pub fn install() {
    if INSTALLED.begin() {
        INSTALLED.finish(true);
    }
}

/// What one walk read.
struct Walk {
    entries: Vec<Entry>,
    /// The squares whose base map had no renderer data.
    no_data: u32,
    /// The children of the subcell nodes that are not an `NiGeometry`: the walk skips them.
    not_shapes: u32,
    /// The base maps and their device textures, only while a capture file is open: [`send`]
    /// names them in the file when a changed grid goes.
    textures: Vec<(usize, u32)>,
}

/// The texture handle of a shape's base map, and whether its texture has no renderer data (0
/// then). With `textures`, the base map and its device texture go into it.
///
/// # Safety
///
/// `shape` is a live `NiGeometry` of a loaded slot, on the main thread.
unsafe fn base_map(shape: usize, textures: Option<&mut Vec<(usize, u32)>>) -> (u32, bool) {
    let state: usize = rd(shape, G::spPropertyState);
    let texturing: usize = if state != 0 { rd(state, PS::propTexturing) } else { 0 };
    if texturing == 0 || rd::<u32>(texturing, NTP::maps_endIndex) == 0 {
        return (0, false);
    }
    let maps: usize = rd(texturing, NTP::maps_storage);
    let map = crate::ports::ni::texturing_map(maps, crate::ports::ni::MAP_BASE);
    let texture: usize = if map != 0 { rd(map, MAP::texture) } else { 0 };
    if texture == 0 {
        return (0, false);
    }
    let Some(address) = crate::material_stream::loaded_texture_address(texture) else {
        return (0, true);
    };
    if let Some(textures) = textures {
        textures.push((texture, address));
    }
    (crate::capture::stream_handle(address), false)
}

/// The 9 entries of the game and the counts of the walk. `None` in an interior or without a
/// data handler. With `name`, the walk lists the base maps for the capture file.
///
/// # Safety
///
/// On the main thread, outside a load of the main thread. The data handler is 0 or live; a
/// loaded slot's shapes are live (see the module's rules).
unsafe fn read_entries(name: bool) -> Option<Walk> {
    let data_handler: usize = rd(DATA_HANDLER, 0);
    if data_handler == 0 || rd::<usize>(data_handler, DH::currentInteriorCell) != 0 {
        return None;
    }
    let mut entries = Vec::with_capacity(9);
    let mut no_data = 0;
    let mut not_shapes = 0;
    let mut textures = Vec::new();
    for i in 0..9 {
        let entry: usize = rd(data_handler, DH::arrayExteriorCellData + i * 4);
        let cell: usize = if entry != 0 { rd(entry, ED::cell) } else { 0 };
        if entry == 0 || cell == 0 || rd::<u32>(entry, ED::loadingFlags) != LOADED {
            entries.push(Entry {
                loaded: false,
                cell: [0, 0],
                land: None,
            });
            continue;
        }
        let exterior = cell + CELL::data;
        let cell_grid = [rd::<i32>(exterior, CX::gridX), rd::<i32>(exterior, CX::gridY)];
        let slot: usize = rd(entry, ED::landscape);
        let land: usize = if slot != 0 { rd(slot, LD::land) } else { 0 };
        let land = if land != 0 {
            let land_grid = [rd::<i32>(land, LAND::gridX), rd::<i32>(land, LAND::gridY)];
            let mut shapes = Vec::with_capacity(SUBCELLS * SHAPES);
            for subcell in 0..SUBCELLS {
                let node: usize = rd(slot, LD::arrayNodes + subcell * 4);
                if node == 0 {
                    continue;
                }
                let children: usize = rd(node, N::kChildren_storage);
                let count = rd::<u32>(node, N::kChildren_endIndex) as usize;
                for k in 0..count {
                    let shape: usize = rd(children, k * 4);
                    if shape == 0 {
                        continue;
                    }
                    // A child that a mod or a tool attached can be of another type.
                    if !crate::ports::ni::is_kind_of(shape, RTTI_NI_GEOMETRY) {
                        not_shapes += 1;
                        continue;
                    }
                    let (handle, missing) = base_map(shape, name.then_some(&mut textures));
                    no_data += missing as u32;
                    shapes.push(Shape {
                        centre: [rd(shape, AV::worldBound_centre_x), rd(shape, AV::worldBound_centre_y)],
                        handle,
                    });
                }
            }
            Some((land_grid, shapes))
        } else {
            None
        };
        entries.push(Entry {
            loaded: true,
            cell: cell_grid,
            land,
        });
    }
    Some(Walk {
        entries,
        no_data,
        not_shapes,
        textures,
    })
}

/// At the start of a world scene: the walk, and the record when the grid changed.
///
/// # Safety
///
/// On the main thread at the start of a world scene (`instance_stream::scene_begin`): no load of
/// the main thread runs then.
pub unsafe fn send(t: &MainThread) {
    if !INSTALLED.is_installed() || !crate::capture::recording() {
        return;
    }
    let began = Instant::now();
    let walk = read_entries(crate::capture::file_open());
    let outcome = walk.as_ref().map(|walk| build(&walk.entries));
    let micros = began.elapsed().as_secs_f32() * 1e6;

    let mut state = STATE.get(t);
    state.walks += 1;
    if state.times.len() < TIMES_KEPT {
        state.times.push(micros);
    } else {
        let at = state.next_time;
        state.times[at] = micros;
    }
    state.next_time = (state.next_time + 1) % TIMES_KEPT;
    if let Some(walk) = &walk {
        state.not_shapes_last = walk.not_shapes;
        state.not_shapes_most = state.not_shapes_most.max(walk.not_shapes);
    }

    let next: Option<Grid> = match outcome {
        Some(Outcome::NotLoaded) => {
            state.not_loaded += 1;
            return;
        }
        Some(Outcome::NotABlock) => {
            state.not_a_block += 1;
            return;
        }
        Some(Outcome::Grid(origin, handles)) => {
            let no_data = walk.as_ref().map_or(0, |walk| walk.no_data);
            state.no_data_last = no_data;
            state.no_data_most = state.no_data_most.max(no_data);
            state.no_land_last = handles.iter().filter(|&&handle| handle == 0).count() as u32;
            Some((origin, handles))
        }
        Some(Outcome::None(fault)) => {
            let kind = fault as usize;
            if state.faults[kind] == 0 {
                crate::log!(
                    "land grid: {fault:?}: the land draws as before the grid (walk {})",
                    state.walks
                );
            }
            state.faults[kind] += 1;
            None
        }
        // An interior.
        None => None,
    };
    if state.sent.as_ref() == Some(&next) {
        return;
    }
    match &next {
        Some((origin, handles)) => {
            // The file gets each base map of the grid once, before the record that names it.
            if let Some(mut textures) = walk.map(|walk| walk.textures) {
                textures.sort_unstable_by_key(|&(_, address)| address);
                textures.dedup_by_key(|&mut (_, address)| address);
                for (texture, address) in textures {
                    crate::capture::name_texture(texture, address);
                }
            }
            crate::capture::land_grid(Some((*origin, &handles[..])));
            state.grids_sent += 1;
        }
        None => {
            crate::capture::land_grid(None);
            state.nones_sent += 1;
        }
    }
    state.sent = Some(next);
}

/// The next walk sends the grid again: for the start of a capture file.
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn reset(t: &MainThread) {
    STATE.get(t).sent = None;
}

/// One line of the counts and of the walk's time (`nirender.landGrid()`).
///
/// # Safety
///
/// No condition of its own: the function reads no engine memory. `t` is the proof of the main
/// thread.
pub unsafe fn report(t: &MainThread) -> String {
    let state = STATE.get(t);
    let mut times = state.times.clone();
    times.sort_unstable_by(f32::total_cmp);
    let median = times.get(times.len() / 2).copied().unwrap_or(0.0);
    let most = times.last().copied().unwrap_or(0.0);
    format!(
        "land grid: {} walks, {} grids and {} nones sent, kept the last grid {} times (not loaded) and {} times \
         (not a 3 x 3 block), faults {} land/cell {} key outside {} key twice, squares with no renderer data {} \
         (most {}), squares with no land {} (with the squares with no renderer data), children that are not \
         shapes {} (most {}), walk median {:.1} us and most {:.1} us over {} walks",
        state.walks,
        state.grids_sent,
        state.nones_sent,
        state.not_loaded,
        state.not_a_block,
        state.faults[Fault::LandCell as usize],
        state.faults[Fault::KeyOutside as usize],
        state.faults[Fault::KeyTwice as usize],
        state.no_data_last,
        state.no_data_most,
        state.no_land_last,
        state.not_shapes_last,
        state.not_shapes_most,
        median,
        most,
        times.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 9 entries of the cells from (`x`, `y`) on, every shape at its square's centre with
    /// the handle `1000 + index in the grid`.
    fn full(x: i32, y: i32) -> Vec<Entry> {
        let mut entries = Vec::new();
        for cx in x..x + 3 {
            for cy in y..y + 3 {
                entries.push(entry([cx, cy], x, y));
            }
        }
        entries
    }

    fn entry(cell: [i32; 2], x: i32, y: i32) -> Entry {
        let mut shapes = Vec::new();
        for sx in 0..CELL_SQUARES {
            for sy in 0..CELL_SQUARES {
                let key = [cell[0] * CELL_SQUARES + sx, cell[1] * CELL_SQUARES + sy];
                let index = (key[1] - y * CELL_SQUARES) * SIDE as i32 + (key[0] - x * CELL_SQUARES);
                shapes.push(Shape {
                    centre: [key[0] as f32 * 512.0 + 256.0, key[1] as f32 * 512.0 + 256.0],
                    handle: 1000 + index as u32,
                });
            }
        }
        Entry {
            loaded: true,
            cell,
            land: Some((cell, shapes)),
        }
    }

    fn grid(outcome: Outcome) -> ([i32; 2], Box<[u32; SQUARES]>) {
        match outcome {
            Outcome::Grid(origin, handles) => (origin, handles),
            other => panic!("not a grid: {other:?}"),
        }
    }

    #[test]
    fn a_full_3_by_3_fills_every_square_row_by_row() {
        // Negative cells: the floor of the key, not a cast toward 0.
        let (origin, handles) = grid(build(&full(-3, -10)));
        assert_eq!(origin, [-48, -160]);
        for (index, &handle) in handles.iter().enumerate() {
            assert_eq!(handle, 1000 + index as u32);
        }
    }

    #[test]
    fn a_cell_with_no_land_leaves_its_squares_at_0() {
        let mut entries = full(0, 0);
        entries[4].land = None;
        let (_, handles) = grid(build(&entries));
        // The centre cell (1, 1): squares 16 to 31 on both axes.
        assert_eq!(handles[16 * SIDE + 16], 0);
        assert_eq!(handles[31 * SIDE + 31], 0);
        assert_eq!(handles.iter().filter(|&&handle| handle == 0).count(), 256);
    }

    #[test]
    fn a_row_with_no_land_keeps_the_origin_of_the_cells() {
        let mut entries = full(5, 7);
        // The cells with the smallest y: no land in the 3 of them.
        for entry in entries.iter_mut().filter(|entry| entry.cell[1] == 7) {
            entry.land = None;
        }
        let (origin, handles) = grid(build(&entries));
        assert_eq!(origin, [80, 112]);
        assert_eq!(handles.iter().filter(|&&handle| handle == 0).count(), 3 * 256);
        assert_eq!(handles[16 * SIDE], 1000 + 16 * SIDE as u32);
    }

    #[test]
    fn a_key_twice_in_one_square_is_none() {
        let mut entries = full(0, 0);
        let (_, shapes) = entries[0].land.as_mut().unwrap();
        shapes[1].centre = shapes[0].centre;
        assert_eq!(build(&entries), Outcome::None(Fault::KeyTwice));
    }

    #[test]
    fn a_key_outside_its_cells_squares_is_none() {
        let mut entries = full(0, 0);
        let (_, shapes) = entries[0].land.as_mut().unwrap();
        // One square past the cell's 16 on x, inside the grid.
        shapes[0].centre[0] += 16.0 * 512.0;
        assert_eq!(build(&entries), Outcome::None(Fault::KeyOutside));
    }

    #[test]
    fn a_slot_with_a_cell_outside_the_3_by_3_sends_nothing() {
        let mut entries = full(0, 0);
        entries[8] = entry([3, 2], 0, 0);
        assert_eq!(build(&entries), Outcome::NotABlock);
    }

    #[test]
    fn a_land_whose_grid_differs_from_its_cells_is_none() {
        let mut entries = full(0, 0);
        entries[2].land.as_mut().unwrap().0 = [9, 9];
        assert_eq!(build(&entries), Outcome::None(Fault::LandCell));
    }

    #[test]
    fn an_entry_that_is_not_loaded_sends_nothing() {
        // The background loader holds the slot at state 3: the walk reads it as not loaded.
        let mut entries = full(0, 0);
        entries[3].loaded = false;
        assert_eq!(build(&entries), Outcome::NotLoaded);
    }
}
