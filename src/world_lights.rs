//! The lights of the world: the point lights that the engine placed in the world and has not
//! taken out, from MWSE's events (`NATIVE_EVENT_LIGHT_PLACED`, `NATIVE_EVENT_LIGHT_REMOVED`).
//! At the start of each world scene the main thread sends the values of each light that
//! changed (`light_stream::note_values`) and, when the set changed, the keys of the lights that
//! are on (`capture::world_lights`). In its world mode the helper lights a pixel with these
//! lights, in place of the lights that the engine chose for each draw.
//!
//! A light counts only while it is in the active cells (`in_active_cells`): the engine does not
//! take the lights of the exterior out when the player goes into an interior.
//!
//! The removal can come on the engine's cell worker (the destruction of a reference of an
//! unloaded cell). The set is under a lock, and the listener takes the light out at once. The
//! main thread reads a light only under the lock, so it never reads a light after its removal.
//! The destruction of a light (`NiDX8LightManager::RemoveLight`, `forget_destroyed`) takes it out
//! too.

use crate::ptr_hash::HashMap;
use core::ffi::c_void;
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::gen::layouts::{NiLight as L, Record as REC, Reference as REF};
use crate::lamp_shade::Shade;
use crate::main_thread::MainThread;
use crate::mem::rd;
use crate::mwse_native::{LightPlacedV1, LightRemovedV1};

/// The state of a light of the set: the revision of the values sent last (0: none), whether
/// the light was on and in the active cells at the last send, and the cell of its last
/// placement (0: none came with a cell).
#[derive(Clone, Copy, Default)]
struct Sent {
    revision: u32,
    on: bool,
    cell: usize,
    /// The number of the object that holds the light ([`Owners`]), 0 for none.
    owner: u32,
    /// What that object covers of the light.
    shade: Shade,
}

/// The objects that hold a light that is on, by their scene node: a number for each, never used
/// again (an address comes back).
#[derive(Default)]
struct Owners {
    numbers: HashMap<usize, u32>,
    last: u32,
}

impl Owners {
    /// The number of the object with this scene node, and whether the object is new.
    fn number(&mut self, node: usize) -> (u32, bool) {
        if let Some(&number) = self.numbers.get(&node) {
            return (number, false);
        }
        self.last += 1;
        self.numbers.insert(node, self.last);
        (self.last, true)
    }
}

/// The vtable of the `TES3ObjectExtraData` that the engine hangs on the scene node of each
/// reference (`NI::ObjectNET::getTes3ExtraData` of MWSE).
const VTABLE_TES3_EXTRA_DATA: usize = 0x74A774;
/// The most extra data of a node that are read: a guard against a broken chain.
const EXTRA_GUARD: usize = 64;

/// The scene node of the object that holds the light, and its reference: the nearest node above it
/// with the engine's link to a reference. [`None`]: a light that is in the scene by itself.
///
/// # Safety
///
/// `light` is a live `NiLight`, and the nodes above it are live.
unsafe fn object_of(light: usize) -> Option<(usize, usize)> {
    use crate::gen::layouts::{NiAVObject as AV, NiExtraData as EXTRA};
    let found = crate::parent_chain::first_answer(
        rd(light, AV::parentNode),
        crate::parent_chain::GUARD,
        |node| rd(node, AV::parentNode),
        |node| {
            let mut extra: usize = rd(node, AV::extraData);
            for _ in 0..EXTRA_GUARD {
                if extra == 0 {
                    break;
                }
                if rd::<usize>(extra, 0) == VTABLE_TES3_EXTRA_DATA {
                    // The first field after those of the base class.
                    return Some((node, rd(extra, EXTRA::SIZE)));
                }
                extra = rd(extra, EXTRA::next);
            }
            None
        },
    );
    found.ok().flatten()
}

/// What the object with this scene node covers of the light. A lamp of the world has the shade of
/// its kind, which is read one time for all lamps of the kind (`shades`, by the base object). A
/// person who carries a torch has none.
///
/// # Safety
///
/// `node` and `light` are of [`object_of`], and `reference` is 0 or live.
unsafe fn shade_of(shades: &mut HashMap<usize, Shade>, node: usize, reference: usize, light: usize) -> Shade {
    let base: usize = if reference == 0 { 0 } else { rd(reference, REF::entity) };
    if base == 0 || rd::<[u8; 4]>(base, REC::tag) != *b"LIGH" {
        return Shade::default();
    }
    if let Some(&shade) = shades.get(&base) {
        return shade;
    }
    match crate::lamp_shade::read(node, light) {
        Some(shade) => {
            shades.insert(base, shade);
            shade
        }
        None => Shade::default(),
    }
}

/// The number of the object that a shape is part of, 0 when that object holds no light that is on.
///
/// # Safety
///
/// `shape` is a live shape of the world, and the nodes above it are live.
pub unsafe fn owner_of(shape: usize) -> u32 {
    use crate::gen::layouts::NiAVObject as AV;
    with_set(|set| {
        if set.owners.numbers.is_empty() {
            return 0;
        }
        let found = crate::parent_chain::first_answer(
            shape,
            crate::parent_chain::GUARD,
            |node| rd(node, AV::parentNode),
            |node| set.owners.numbers.get(&node).copied(),
        );
        found.ok().flatten().unwrap_or(0)
    })
    .unwrap_or(0)
}

/// `TES3::DataHandler` (the pointer at 0x7C67E0); a cell's flags, bit 1 an interior.
const DATA_HANDLER: usize = 0x7C67E0;
const CURRENT_INTERIOR_CELL: usize = crate::gen::layouts::DataHandler::currentInteriorCell;
const CELL_FLAGS: usize = crate::gen::layouts::Cell::cellFlags;
/// For `describe`.
const CELL_NAME: usize = crate::gen::layouts::Cell::name;
const CELL_INTERIOR: u32 = 1;

/// Whether a light placed in `cell` is in the active cells. A change from an exterior to an
/// interior detaches the exterior's scene without taking its lights out
/// (`DataHandler::cellChangeToInterior` 0x489050 resets only the lights of an interior it
/// leaves), so in an interior only the lights placed in it count. A light placed only on other
/// references (`game_updateLightHelper2`, no cell) counts in an exterior.
///
/// The read of a kept cell is safe (lifetime rule 3, W589): the engine frees a cell only in
/// `RecordsHandler::clearAllRecords`, at the game's start and at its exit [IDA 0x4B8741], so a
/// cell lives through the play.
unsafe fn in_active_cells(cell: usize, interior: usize) -> bool {
    if interior != 0 {
        return cell == interior;
    }
    cell == 0 || rd::<u32>(cell, CELL_FLAGS) & CELL_INTERIOR == 0
}

struct WorldSet {
    /// The lights by their address.
    lights: HashMap<usize, Sent>,
    owners: Owners,
    /// The shade of each kind of lamp, by its base object, which lives through the play.
    shades: HashMap<usize, Shade>,
    /// The set changed since the keys went.
    changed: bool,
}

static SET: Mutex<Option<WorldSet>> = Mutex::new(None);
static INSTALLED: crate::sync::InstallState = crate::sync::InstallState::new();
static PLACED: AtomicU64 = AtomicU64::new(0);
/// The placements of a light whose attenuation gives another radius than the placement's.
static RADIUS_OTHER: AtomicU64 = AtomicU64::new(0);
static REMOVED: AtomicU64 = AtomicU64::new(0);
/// The lights destroyed while in the set: the engine destroyed them without a removal.
static DESTROYED_IN_SET: AtomicU64 = AtomicU64::new(0);
static KEY_RECORDS: AtomicU64 = AtomicU64::new(0);
/// The lights on and in the active cells at the last record of the keys.
static LAST_KEYS: AtomicU64 = AtomicU64::new(0);
static MOST: AtomicU64 = AtomicU64::new(0);

fn with_set<R>(f: impl FnOnce(&mut WorldSet) -> R) -> Option<R> {
    let mut guard = SET.lock().ok()?;
    Some(f(guard.get_or_insert_with(|| WorldSet {
        lights: HashMap::default(),
        owners: Owners::default(),
        shades: HashMap::default(),
        changed: true,
    })))
}

/// Listens to MWSE's two events. The removal first: without it a light of an unloaded cell
/// would stay in the set. A refusal leaves the plugin without the lights of the world: the
/// helper's world mode then has no lights. A refused placement ends the removal's
/// subscription too, so that a later try subscribes it once.
///
/// # Safety
///
/// No condition of its own: `INSTALLED` (a `sync::InstallState`) lets one caller install at a
/// time. It is `unsafe` because of the calls of MWSE's table.
pub unsafe fn install() {
    if !INSTALLED.begin() {
        return;
    }
    use crate::mwse_native::{subscribe, unsubscribe, NATIVE_EVENT_LIGHT_PLACED, NATIVE_EVENT_LIGHT_REMOVED};
    let removal = match subscribe(NATIVE_EVENT_LIGHT_REMOVED, removed) {
        Ok(handle) => handle,
        Err(error) => {
            crate::log!("world lights: {error}: no lights of the world");
            INSTALLED.finish(false);
            return;
        }
    };
    if let Err(error) = subscribe(NATIVE_EVENT_LIGHT_PLACED, placed) {
        crate::log!("world lights: {error}: no lights of the world");
        // The removal goes too: a later try subscribes it again, not a second time.
        unsubscribe(removal);
        INSTALLED.finish(false);
        return;
    }
    INSTALLED.finish(true);
    crate::log!("world lights: MWSE reports each light placed in the world and each light removed");
}

/// MWSE_NATIVE_EVENT_LIGHT_PLACED, on the main thread.
unsafe extern "C" fn placed(_user: *mut c_void, packet: *const c_void) {
    let packet = &*(packet as *const LightPlacedV1);
    if packet.light == 0 {
        return;
    }
    PLACED.fetch_add(1, Ordering::Relaxed);
    // The radius the engine passed, before a module's light attach radius changes it.
    if let Some(t) = MainThread::here() {
        crate::light_stream::note_radius(&t, rd(packet.light as usize, L::index), packet.radius as f32);
    }
    // The fade takes the radius from the attenuation: a light whose placement says another.
    let radius = crate::link_client::point_light_radius(packet.light as usize);
    if (radius - packet.radius as f32).abs() > 1.0 && RADIUS_OTHER.fetch_add(1, Ordering::Relaxed) < 10 {
        crate::log!(
            "world lights: a light placed with the radius {}, its attenuation gives {radius}",
            packet.radius
        );
    }
    with_set(|set| {
        // A new light is off until a send finds it on: that send gives the keys again.
        let sent = set.lights.entry(packet.light as usize).or_default();
        if packet.cell != 0 {
            sent.cell = packet.cell as usize;
        }
        MOST.fetch_max(set.lights.len() as u64, Ordering::Relaxed);
    });
}

/// MWSE_NATIVE_EVENT_LIGHT_REMOVED, on the main thread or on the cell worker.
unsafe extern "C" fn removed(_user: *mut c_void, packet: *const c_void) {
    let packet = &*(packet as *const LightRemovedV1);
    REMOVED.fetch_add(1, Ordering::Relaxed);
    with_set(|set| {
        if set.lights.remove(&(packet.light as usize)).is_some() {
            set.changed = true;
        }
    });
}

/// A light is destroyed (`NiDX8LightManager::RemoveLight`, on any thread): it leaves the set if
/// the engine did not remove it first.
pub fn forget_destroyed(light: usize) {
    with_set(|set| {
        if set.lights.remove(&light).is_some() {
            set.changed = true;
            DESTROYED_IN_SET.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// The next send gives every light and the keys again: for the start of a capture file.
pub fn resend() {
    with_set(|set| {
        // The cell of a light stays: only a placement gives it.
        for sent in set.lights.values_mut() {
            sent.revision = 0;
            sent.on = false;
        }
        // The shapes get their objects again too.
        set.owners.numbers.clear();
        set.changed = true;
    });
}

/// At the start of a world scene: the values of each light of the set that changed, then the
/// keys of the lights that are on when the set changed.
///
/// # Safety
///
/// The lights of the set are live `NiLight`s. A light leaves the set at MWSE's removal event and at
/// `NiDX8LightManager::RemoveLight` 0x6BB4E0. The second comes before the free of the light:
/// `NiLight::dtor` 0x6F99F0 calls it through `NiRenderer_static::RemoveEffect` 0x6F5090 and
/// `NiDX8Renderer::PurgeEffect` 0x6AC5D0, before `NiLight::deleting_dtor` 0x6F99D0 frees the
/// light. \[I\] Every light class ends in `NiLight::dtor`. The game's data handler is 0 or live.
pub unsafe fn send(t: &MainThread) {
    if !INSTALLED.is_installed() {
        return;
    }
    // The lights are read under the lock; the records go after it.
    let mut values: Vec<(u32, [u32; 26], f32)> = Vec::new();
    let data_handler: usize = rd(DATA_HANDLER, 0);
    let interior: usize = if data_handler != 0 {
        rd(data_handler, CURRENT_INTERIOR_CELL)
    } else {
        0
    };
    let mut new_owners: Vec<(usize, u32)> = Vec::new();
    let keys = with_set(|set| {
        let mut changed = core::mem::replace(&mut set.changed, false);
        for (&light, sent) in set.lights.iter_mut() {
            let on = rd::<u8>(light, L::enabled) != 0 && in_active_cells(sent.cell, interior);
            if on != sent.on {
                sent.on = on;
                changed = true;
            }
            // Read in each frame: a torch goes from the ground into a hand.
            let object = if on { object_of(light) } else { None };
            let owner = object.map_or(0, |(node, _)| {
                let (number, new) = set.owners.number(node);
                if new {
                    new_owners.push((node, number));
                }
                number
            });
            if on && owner != sent.owner {
                changed = true;
                sent.shade = object.map_or(Shade::default(), |(node, reference)| {
                    shade_of(&mut set.shades, node, reference, light)
                });
            }
            sent.owner = owner;
            let revision: u32 = rd(light, L::revisionID);
            if on && revision != sent.revision {
                sent.revision = revision;
                values.push((
                    rd(light, L::index),
                    crate::ports::light_manager::d3d_light_of(light),
                    crate::link_client::point_light_radius(light),
                ));
            }
        }
        // An object with no light that is on goes: its address can come back.
        if changed {
            let held: Vec<u32> = set.lights.values().map(|sent| sent.owner).collect();
            set.owners.numbers.retain(|_, number| held.contains(number));
        }
        changed.then(|| {
            set.lights
                .iter()
                .filter(|(_, sent)| sent.on)
                .map(|(&light, sent)| (rd::<u32>(light, L::index), (sent.owner, sent.shade.word())))
                .unzip::<u32, (u32, u32), Vec<u32>, (Vec<u32>, Vec<u32>)>()
        })
    })
    .flatten();
    for (key, values, radius) in &values {
        crate::light_stream::note_values(t, *key, values, *radius);
    }
    // The shapes that the helper has. A shape that comes later has its object after its record.
    for (node, owner) in new_owners {
        crate::instance_stream::send_owner(t, node, owner);
    }
    if let Some((keys, (owners, shades))) = keys {
        crate::capture::world_lights(&keys, &owners, &shades);
        KEY_RECORDS.fetch_add(1, Ordering::Relaxed);
        LAST_KEYS.store(keys.len() as u64, Ordering::Relaxed);
    }
}

/// One line for each light of the set, for a check in a live session
/// (`nirender.worldLights()`): the key, the position, the cell of the last placement with a
/// cell, whether the last send had it on, and its shade when it has one.
///
/// # Safety
///
/// The lights of the set are live `NiLight`s, as for [`send`], and the cell of each is 0 or a live
/// cell whose name is 0 or a C string.
pub unsafe fn describe() -> Vec<String> {
    let name_of = |cell: usize| -> String {
        if cell == 0 {
            return String::from("-");
        }
        let at: usize = rd(cell, CELL_NAME);
        if at == 0 {
            return format!("0x{cell:x}");
        }
        core::ffi::CStr::from_ptr(at as *const core::ffi::c_char)
            .to_string_lossy()
            .into_owned()
    };
    with_set(|set| {
        set.lights
            .iter()
            .map(|(&light, sent)| {
                let p: [f32; 3] = rd(light, L::worldTransform_translation);
                format!(
                    "{} {:.0} {:.0} {:.0} [{}] {}{}",
                    rd::<u32>(light, L::index),
                    p[0],
                    p[1],
                    p[2],
                    name_of(sent.cell),
                    if sent.on { "on" } else { "off" },
                    if sent.shade == Shade::default() {
                        String::new()
                    } else {
                        let shade = sent.shade;
                        format!(
                            ", shade {} from above, {} from below, {} units",
                            shade.top, shade.bottom, shade.size
                        )
                    }
                )
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The records of the keys sent, for the state summary.
pub fn key_records() -> u64 {
    KEY_RECORDS.load(Ordering::Relaxed)
}

/// The report line.
pub fn report() -> String {
    let now = with_set(|set| set.lights.len()).unwrap_or(0);
    format!(
        "world lights: {} placed events ({} with another radius by the attenuation), {} removed events, {} lights now (at most {}), {} destroyed without a removal, {} records of the keys, {} lights in the last",
        PLACED.load(Ordering::Relaxed),
        RADIUS_OTHER.load(Ordering::Relaxed),
        REMOVED.load(Ordering::Relaxed),
        now,
        MOST.load(Ordering::Relaxed),
        DESTROYED_IN_SET.load(Ordering::Relaxed),
        KEY_RECORDS.load(Ordering::Relaxed),
        LAST_KEYS.load(Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_keeps_its_number_and_a_number_never_comes_back() {
        let mut owners = Owners::default();
        assert_eq!(owners.number(0x1000), (1, true));
        assert_eq!(owners.number(0x2000), (2, true));
        assert_eq!(owners.number(0x1000), (1, false));
        owners.numbers.remove(&0x1000);
        assert_eq!(owners.number(0x1000), (3, true));
    }
}
