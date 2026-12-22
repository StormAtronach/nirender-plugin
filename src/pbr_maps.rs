//! The PBR maps of a texture (W755, `render.pbr_materials` of mgeXE.toml): its normal map and its spec map,
//! found by the name of its file, as the PBR texture packs name them and as OpenMW finds them. A
//! pack changes no NIF: `textures\rock.dds` has `textures\rock_nh.dds` (a normal map with a height
//! in its alpha) or `textures\rock_n.dds`, and `textures\rock_SPEC.dds` (red metal, green
//! roughness, blue ambient occlusion, alpha 1 - subsurface). The search goes from the base
//! texture's name to its maps, never the other way: some textures of the game end in `_n` (a neck,
//! `tx_b_n_argonian_f_n.dds`) and have maps of their own.
//!
//! The plugin reads each map with the engine's file system and image converter
//! (`texture_link::read_companion`), sends it as a texture of its own, and then a
//! `TEXTURE_COMPANIONS` record that names the base texture and its maps. The base texture holds
//! a reference to each map, and its free releases them (`own_host::set_companions`).
//!
//! A texture made on the main thread (the port of `NiDX8SourceTextureData_static::Create`) gets
//! its maps at once. A texture that the cell worker makes goes into a queue: the game function
//! holds its critical section there, and the main thread reads the maps at its next drain of the
//! worker's events. With the maps off nothing here runs: no file is opened, and the stream and
//! the capture files are as before.

use core::sync::atomic::{AtomicU64, AtomicU8, Ordering::Relaxed};
use std::ffi::{CStr, CString};
use std::sync::Mutex;

use crate::main_thread::MainThread;

/// The flag of a [`crate::capture::tag::TEXTURE_COMPANIONS`] record: the normal map is an `_nh`
/// map, with a height in its alpha.
pub const FLAG_HEIGHT: u32 = 1;
/// The flag of a [`crate::capture::tag::TEXTURE_COMPANIONS`] record: the spec map follows the
/// PBR convention. A spec map of the old kind is not sent ([`crate::pbr_kind`]).
pub const FLAG_SPEC_PBR: u32 = 2;

/// The maps of a texture, in the order of `own_host`'s `companions`.
pub const NORMAL: usize = 0;
pub const SPEC: usize = 1;

/// The flag of the texture record of the map `map` ([`NORMAL`] or [`SPEC`]): its role, for the
/// filter of the mip levels that the helper makes (W755).
pub const fn role_flag(map: usize) -> u32 {
    if map == NORMAL {
        crate::link::TEXTURE_NORMAL_MAP
    } else {
        crate::link::TEXTURE_SPEC_MAP
    }
}

/// The order of the search of the maps: the spec map first, and the normal map only for a texture
/// with a spec map. So a texture without one opens one file and gets no maps. It also keeps the
/// `_n` search away from the colour textures of the game: a texture `X` whose search finds
/// `X_n.dds`, a colour texture of the game (24 names of the game end in `_n`), has no spec map
/// unless a pack gives one, and a pack gives `X_nh.dds` with it, which the search tries first.
const SEARCH_ORDER: [usize; 2] = [SPEC, NORMAL];

/// The ends of the names of the maps, in the order of their search, with their flags.
const NORMAL_ENDS: [(&str, u32); 2] = [("_nh.dds", FLAG_HEIGHT), ("_n.dds", 0)];
const SPEC_ENDS: [(&str, u32); 1] = [("_spec.dds", FLAG_SPEC_PBR)];

/// The switch, read once: 0 not read yet, 1 off, 2 on.
static SWITCH: AtomicU8 = AtomicU8::new(0);

/// The player's setting `render.pbr_materials`, from `MGE_PbrMaterials` of the d3d8.dll of MGE XE.
/// It has read its settings when it was loaded, so the answer is there before the first texture.
/// False without that function: the d3d8.dll of this repository, or one of another version.
#[cfg(not(test))]
fn setting() -> bool {
    // SAFETY: the function of the module takes nothing and gives a number, and the module stays.
    unsafe {
        let module = crate::link_client::host_module();
        if module == 0 {
            return false;
        }
        let answer = crate::win::GetProcAddress(module as *mut core::ffi::c_void, c"MGE_PbrMaterials".as_ptr().cast());
        !answer.is_null() && core::mem::transmute::<*mut core::ffi::c_void, unsafe extern "C" fn() -> u32>(answer)() != 0
    }
}
#[cfg(test)]
fn setting() -> bool {
    false
}

/// True when the PBR maps are on: `MGE_XE_PBR` (1 or 0) when it is set, else the setting.
pub fn on() -> bool {
    match SWITCH.load(Relaxed) {
        0 => {
            let on = crate::switches::on("MGE_XE_PBR").unwrap_or_else(setting);
            SWITCH.store(if on { 2 } else { 1 }, Relaxed);
            on
        }
        value => value == 2,
    }
}

/// The name of a file without its extension: the text before the last `.` after the last
/// folder separator, or the whole name when it has none.
pub fn stem(name: &str) -> &str {
    let folder_end = name.rfind(['\\', '/']).map_or(0, |at| at + 1);
    match name[folder_end..].rfind('.') {
        Some(dot) => &name[..folder_end + dot],
        None => name,
    }
}

/// The names that the search of a map of the texture `base` tries, in order, with their flags.
pub fn candidates(base: &str, map: usize) -> Vec<(String, u32)> {
    let ends: &[(&str, u32)] = if map == NORMAL { &NORMAL_ENDS } else { &SPEC_ENDS };
    let stem = stem(base);
    ends.iter().map(|(end, flags)| (format!("{stem}{end}"), *flags)).collect()
}

/// The first file of the search of a map that opens, with its flags.
///
/// # Safety
///
/// As [`crate::ports::texture_link::file_opens_named`].
#[cfg(not(test))]
unsafe fn first_that_opens(base: &str, map: usize) -> Option<(CString, u32)> {
    candidates(base, map).into_iter().find_map(|(name, flags)| {
        let name = CString::new(name).ok()?;
        crate::ports::texture_link::file_opens_named(&name).then_some((name, flags))
    })
}

/// The file name of a source texture, or [`None`] for a texture with no file.
///
/// # Safety
///
/// `texture` is a live `NiSourceTexture`.
#[cfg(not(test))]
unsafe fn base_name(texture: usize) -> Option<String> {
    let filename: usize = crate::mem::rd(texture, crate::gen::layouts::NiSourceTexture::filenameOnPC);
    name_at(filename)
}

/// The text of a C string, or [`None`] for a null pointer.
///
/// # Safety
///
/// `at` is 0 or points at a string that ends with a zero.
unsafe fn name_at(at: usize) -> Option<String> {
    (at != 0).then(|| CStr::from_ptr(at as *const core::ffi::c_char).to_string_lossy().into_owned())
}

/// The file of the map `map` of the source texture `texture` and its flags, for a capture file
/// (`capture::name_companions`): the file that the search finds now.
///
/// # Safety
///
/// `texture` is a live `NiSourceTexture`; on a thread of the game, without the device lock.
#[cfg(not(test))]
pub unsafe fn file_of(texture: usize, map: usize) -> Option<(CString, u32)> {
    first_that_opens(&base_name(texture)?, map)
}

/// Reads the file `name` of the map `map` and gives `write` its record, with the map's role flag
/// ([`crate::ports::texture_link::read_companion`], [`role_flag`]).
///
/// # Safety
///
/// As [`crate::ports::texture_link::read_companion`].
#[cfg(not(test))]
pub unsafe fn read_named(name: &CStr, map: usize, write: impl FnOnce(&crate::link::TextureV1)) -> bool {
    crate::ports::texture_link::read_companion(name, role_flag(map), write)
}

/// The counts of the report line ([`report_line`]).
static BASES_WITH_MAPS: AtomicU64 = AtomicU64::new(0);
static BASES_WITHOUT: AtomicU64 = AtomicU64::new(0);
static MAPS_MADE: AtomicU64 = AtomicU64::new(0);
static MAPS_FREED: AtomicU64 = AtomicU64::new(0);
static READS_FAILED: AtomicU64 = AtomicU64::new(0);
static QUEUED: AtomicU64 = AtomicU64::new(0);
static OLD_KIND: AtomicU64 = AtomicU64::new(0);
static NAMES_LOGGED: AtomicU64 = AtomicU64::new(0);

/// A map went with its texture (`own_host`'s release).
pub fn note_freed() {
    MAPS_FREED.fetch_add(1, Relaxed);
}

/// The textures that wait for the main thread to read their maps: the texture's handle, with a
/// reference that the queue holds, and the name of its file.
static WAITING: Mutex<Vec<(usize, CString)>> = Mutex::new(Vec::new());

/// The texture `handle` of the own device, made from the file `filename` on the main thread by
/// the port of `Create`: its maps now, or at the next drain when the device lock is held here.
///
/// # Safety
///
/// `handle` is a live texture of the own host; `filename` is 0 or a string that ends with a zero.
#[cfg(not(test))]
pub unsafe fn made(_t: &MainThread, handle: usize, filename: usize) {
    if !on() {
        return;
    }
    if crate::sync::device_lock_held_here() {
        queue(handle, filename);
        return;
    }
    if let Some(name) = name_at(filename) {
        attach(handle, &name);
    }
}

/// Puts the texture `handle`, made from the file `filename`, into the queue of the main thread,
/// with a reference. From any thread.
///
/// # Safety
///
/// `handle` is a live texture of the own host; `filename` is 0 or a string that ends with a zero.
pub unsafe fn queue(handle: usize, filename: usize) {
    if !on() {
        return;
    }
    let Some(name) = name_at(filename).and_then(|name| CString::new(name).ok()) else {
        return;
    };
    crate::d3d::com_add_ref(handle);
    QUEUED.fetch_add(1, Relaxed);
    WAITING
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push((handle, name));
}

/// The main thread reads the maps of the textures in the queue, and lets go of their
/// references: a texture that went meanwhile is freed then, with its maps.
///
/// # Safety
///
/// On the main thread.
pub unsafe fn drain(_t: &MainThread) {
    if !on() || crate::sync::device_lock_held_here() {
        return;
    }
    let waiting = std::mem::take(&mut *WAITING.lock().unwrap_or_else(|poison| poison.into_inner()));
    for (handle, name) in waiting {
        #[cfg(not(test))]
        attach(handle, &name.to_string_lossy());
        crate::d3d::com_release(handle);
    }
}

/// Reads the maps of the texture `handle`, whose file is `base`, sends them, and gives them to
/// the texture. The spec map comes first, and a texture without one gets no maps: the helper
/// lights only a texture with a spec map with the PBR light ([`SEARCH_ORDER`]). A specular map of
/// the old kind ([`crate::pbr_kind`]) counts as none, so the texture keeps the light of the game.
///
/// # Safety
///
/// On the main thread, without the device lock; `handle` is a live texture of the own host.
#[cfg(not(test))]
unsafe fn attach(handle: usize, base: &str) {
    let mut maps = [0u32; 2];
    let mut flags = 0;
    for map in SEARCH_ORDER {
        let made = &mut maps[map];
        let Some((name, map_flags)) = first_that_opens(base, map) else {
            if map == SPEC {
                break;
            }
            continue;
        };
        let mut old_kind = false;
        let read = read_named(&name, map, |description| {
            old_kind = map == SPEC && !is_pbr_map(description);
            if !old_kind {
                *made = crate::link_client::texture_create(description) as u32;
            }
        });
        if old_kind {
            if OLD_KIND.fetch_add(1, Relaxed) < 64 {
                crate::log!(
                    "pbr maps: {} is a specular map of the old kind: {base} keeps the light of the game",
                    name.to_string_lossy()
                );
            }
            break;
        }
        if !read || *made == 0 {
            READS_FAILED.fetch_add(1, Relaxed);
            if NAMES_LOGGED.fetch_add(1, Relaxed) < 16 {
                crate::log!("pbr maps: the map {} of {base} does not read", name.to_string_lossy());
            }
            *made = 0;
            if map == SPEC {
                break;
            }
            continue;
        }
        flags |= map_flags;
        MAPS_MADE.fetch_add(1, Relaxed);
    }
    if maps == [0; 2] {
        BASES_WITHOUT.fetch_add(1, Relaxed);
        return;
    }
    if !crate::own_host::set_companions(handle as u32, maps) {
        for map in maps.into_iter().filter(|&m| m != 0) {
            crate::d3d::com_release(map as usize);
        }
        return;
    }
    crate::capture::texture_companions(handle as u32, maps[NORMAL], maps[SPEC], flags);
    let bases = BASES_WITH_MAPS.fetch_add(1, Relaxed) + 1;
    if NAMES_LOGGED.fetch_add(1, Relaxed) < 16 {
        crate::log!(
            "pbr maps: {base}: normal map {}, spec map {} (texture {bases} with maps)",
            match (maps[NORMAL] != 0, flags & FLAG_HEIGHT != 0) {
                (false, _) => "none",
                (true, true) => "_nh",
                (true, false) => "_n",
            },
            if maps[SPEC] != 0 { "yes" } else { "none" }
        );
    }
}

/// Whether the texels of a spec map are those of a PBR map ([`crate::pbr_kind`]). A format that the
/// check does not read counts as one.
///
/// # Safety
///
/// `map` describes pixels that live now.
#[cfg(not(test))]
unsafe fn is_pbr_map(map: &crate::link::TextureV1) -> bool {
    let (width, height) = (map.width as usize, map.height as usize);
    let blocks = width.div_ceil(4) * height.div_ceil(4);
    let bytes = match &map.d3d_format.to_le_bytes() {
        b"DXT1" => blocks * 8,
        b"DXT3" | b"DXT5" => blocks * 16,
        _ if map.bytes_per_pixel == 4 => width * height * 4,
        _ => return true,
    };
    let pixels = core::slice::from_raw_parts(map.pixels.add(*map.level_offsets as usize), bytes);
    crate::pbr_kind::is_pbr(map.d3d_format, width, height, pixels).unwrap_or(true)
}

/// One line of the counts for the plugin's report, or nothing with the switch off.
pub fn report_line() -> String {
    if !on() {
        return String::new();
    }
    let [with, without, made, freed, failed, queued, old] = [
        &BASES_WITH_MAPS,
        &BASES_WITHOUT,
        &MAPS_MADE,
        &MAPS_FREED,
        &READS_FAILED,
        &QUEUED,
        &OLD_KIND,
    ]
    .map(|count| count.load(Relaxed));
    format!(
        "pbr maps: {with} textures with maps, {without} without; maps made {made}, freed {freed}, live {}; reads failed {failed}; textures queued for the main thread {queued}; specular maps of the old kind {old}\n",
        made.saturating_sub(freed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stem_drops_the_extension_of_the_file_only() {
        assert_eq!(stem("textures\\tx_rock.dds"), "textures\\tx_rock");
        assert_eq!(stem("Data Files\\textures\\tx_rock.tga"), "Data Files\\textures\\tx_rock");
        // A dot in a folder name is not the extension.
        assert_eq!(stem("textures\\v1.2\\tx_rock"), "textures\\v1.2\\tx_rock");
        assert_eq!(stem("tx_rock"), "tx_rock");
    }

    #[test]
    fn the_search_tries_the_height_map_first_then_the_normal_map() {
        let names = candidates("textures\\tx_rock.tga", NORMAL);
        assert_eq!(
            names,
            [
                ("textures\\tx_rock_nh.dds".to_string(), FLAG_HEIGHT),
                ("textures\\tx_rock_n.dds".to_string(), 0)
            ]
        );
        assert_eq!(
            candidates("textures\\tx_rock.dds", SPEC),
            [("textures\\tx_rock_spec.dds".to_string(), FLAG_SPEC_PBR)]
        );
    }

    /// A texture of the game whose name ends in `_n` is a base texture: its maps are its own name
    /// with the ends. The search of `tx_b_n_argonian_f` names it as a normal map (the `_n` end), so
    /// the spec map comes first ([`SEARCH_ORDER`]), and the `_nh` map of a pack comes before it.
    #[test]
    fn a_base_texture_that_ends_in_n_has_maps_of_its_own() {
        let base = "textures\\tx_b_n_argonian_f_n.dds";
        assert_eq!(candidates(base, NORMAL)[0].0, "textures\\tx_b_n_argonian_f_n_nh.dds");
        assert_eq!(candidates(base, SPEC)[0].0, "textures\\tx_b_n_argonian_f_n_spec.dds");
        let other = candidates("textures\\tx_b_n_argonian_f.dds", NORMAL);
        assert_eq!(other.iter().position(|(name, _)| name == base), Some(1));
        assert_eq!(other[0].0, "textures\\tx_b_n_argonian_f_nh.dds");
        assert_eq!(SEARCH_ORDER, [SPEC, NORMAL]);
    }

    /// W755 mips: each map's record names its role, so the helper takes the filter of the role
    /// for the levels it makes; the base textures keep the flags of the game (no role bit).
    #[test]
    fn each_map_names_its_role_in_its_record() {
        assert_eq!(role_flag(NORMAL), crate::link::TEXTURE_NORMAL_MAP);
        assert_eq!(role_flag(SPEC), crate::link::TEXTURE_SPEC_MAP);
        let roles = crate::link::TEXTURE_NORMAL_MAP | crate::link::TEXTURE_SPEC_MAP;
        assert_eq!(roles & crate::link::TEXTURE_DYNAMIC, 0);
        assert_eq!(crate::link::TEXTURE_NORMAL_MAP & crate::link::TEXTURE_SPEC_MAP, 0);
    }

    #[test]
    fn the_report_line_is_empty_with_the_switch_off() {
        SWITCH.store(1, Relaxed);
        assert!(report_line().is_empty());
        SWITCH.store(0, Relaxed);
    }
}
