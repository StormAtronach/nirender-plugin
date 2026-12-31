//! A Direct3D 8 of the plugin: the game gets its `IDirect3D8` and its `IDirect3DDevice8` from
//! here, and no Direct3D device is in the process.
//!
//! The `d3d8.dll` of this repository is a small file in the game folder. Its
//! `Direct3DCreate8` loads this plugin and calls `nirender_direct3d_create8`. The objects that
//! the game then gets answer the questions of the start (capabilities, formats, display
//! modes) as the Direct3D of the testing computer did, and they make resources with memory of
//! their own: the objects of `own_host`.
//!
//! This device draws nothing itself. The picture comes from the ports: they send state
//! packets through the render link, the plugin is the host of the link, and the stream goes
//! to the host program, which `CreateDevice` starts. A state call or a draw call that does
//! not come from a port does not reach the helper. Only `SetTransform` (the view and the
//! projection) and `DrawPrimitiveUP` (the films) go into the stream.
//!
//! The device has the recorder of `device` on it, as a device of Direct3D has. Every call
//! gets the one answer of [`answer`], in two ways: from the recorder through [`route`] while
//! the link is on, and from the device's own methods (`base_call`) when the link is off.

use core::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};

use crate::checked::Open;
use crate::link::*;
use crate::monitors::{self, Monitor};
use crate::own_host::Kept;
use crate::sync::{DeviceLock, LockCell};

const OK: u32 = 0;
const NO_INTERFACE: u32 = 0x8000_4002;
const INVALID_CALL: u32 = 0x8876_086C;
const NOT_AVAILABLE: u32 = 0x8876_086A;

#[link(name = "user32")]
extern "system" {
    fn MonitorFromWindow(window: usize, flags: u32) -> usize;
    fn GetClientRect(window: usize, rect: *mut i32) -> i32;
    fn GetAncestor(window: usize, flags: u32) -> usize;
}

extern "system" {
    fn GetModuleHandleExA(flags: u32, address: *const core::ffi::c_void, module: *mut usize) -> i32;
    fn GetModuleFileNameA(module: usize, name: *mut u8, size: u32) -> u32;
    fn GetCurrentProcessId() -> u32;
    fn CreateProcessA(
        application: *const u8,
        command_line: *mut u8,
        process_attributes: *const u8,
        thread_attributes: *const u8,
        inherit: i32,
        flags: u32,
        environment: *const u8,
        directory: *const u8,
        startup: *const u8,
        information: *mut usize,
    ) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn TerminateProcess(process: isize, code: u32) -> i32;
    fn GetExitCodeProcess(process: isize, code: *mut u32) -> i32;
    fn GetLastError() -> u32;
}

/// The process of the host program that `start_stream` started, or 0.
static HOST_PROCESS: AtomicIsize = AtomicIsize::new(0);
/// The file name of the host program that `start_stream` started.
static HOST_PROGRAM: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The file name of the host program, for the log lines and the boxes that name it: the file
/// that `start_stream` started; before a start, the file that it starts (the file of
/// NIRENDER_HOST_EXE, which is numidium.exe in the game, else nirender-host.exe).
pub fn host_program() -> String {
    if let Some(started) = HOST_PROGRAM.get() {
        return started.clone();
    }
    crate::switches::text("NIRENDER_HOST_EXE").map_or_else(|| "nirender-host.exe".to_string(), |path| file_name_of(&path))
}

/// The file name of `path`, or `path` when it has none.
fn file_name_of(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned())
}

/// The log of the helper that `start_stream` started last, and the time just before its start
/// (W869): the minidump of that helper is beside the log.
static HELPER_LOG: std::sync::Mutex<Option<(String, std::time::SystemTime)>> = std::sync::Mutex::new(None);

/// The file name of the minidump of the helper that `start_stream` started last, when that
/// helper wrote one; else `None`. The stop box names the file (`failure.rs`). A helper that a
/// kill or a lost device ended wrote none.
pub fn helper_dump() -> Option<String> {
    let (log, started) = HELPER_LOG.lock().unwrap().clone()?;
    dump_of_helper(&host_program(), &log, started)
}

/// The file name of the minidump of the program `program` with the log `log`
/// ([`crate::dump_name::dump_path_of`]), when the file is there and was written at or after
/// `started`. A minidump of an earlier session can have the same name: it is older.
fn dump_of_helper(program: &str, log: &str, started: std::time::SystemTime) -> Option<String> {
    let stem = std::path::Path::new(program).file_stem()?;
    let path = crate::dump_name::dump_path_of(stem, Some(log));
    let written = std::fs::metadata(&path).and_then(|metadata| metadata.modified()).ok()?;
    (written >= started).then(|| file_name_of(&path.to_string_lossy()))
}

/// The window of the game that the device draws into, from the start of the stream, or 0:
/// a stop box closes it when the box closes (`failure.rs`).
static GAME_WINDOW: AtomicUsize = AtomicUsize::new(0);

/// The window of the game, or 0 before the device is made.
pub fn game_window() -> usize {
    GAME_WINDOW.load(Ordering::Relaxed)
}

/// The game showed a frame. When the host program has ended, no new picture goes into the
/// window: the plugin logs the exit code and starts the failure path (`failure`: the
/// autosave, then the box), unless the host program ended on a refusal of its own, which it
/// named in its own box. The host program ends after the game at the end of a session, so
/// this finds a crash, its watchdog, `end_host` or a kill only. A device that the host
/// program lost does not end it: the host program says so in a message (`capture.rs`).
/// Returns true when the host program has ended: the stream then ends. `allowance` is the
/// host program's allowance word (`stream_format::RING_ALLOWANCE`), for the box of a stall.
pub unsafe fn check_host(allowance: u32, showed_a_frame: bool) -> bool {
    let process = HOST_PROCESS.load(Ordering::Relaxed);
    // WAIT_OBJECT_0: the process has ended.
    if process == 0 || WaitForSingleObject(process, 0) != 0 {
        return false;
    }
    HOST_PROCESS.store(0, Ordering::Relaxed);
    let mut code = 0u32;
    GetExitCodeProcess(process, &mut code);
    CloseHandle(process);
    crate::log!(
        "own device: {} ended with the exit code {code:#x}; the window gets no new picture",
        host_program()
    );
    // MGE XE stops a wait for an answer of the helper, which no ended helper gives (W869): the
    // hold of a game load in the engine's loading bar.
    crate::link_client::stream_message(crate::stream_format::MESSAGE_STREAM_ENDED, &[]);
    // The host program ended on a refusal of its own (a stream of another build, no device):
    // it named the reason in its log and in its own message box.
    if crate::stream_format::helper_said_why(code) {
        crate::log!(
            "own device: the exit code is a refusal of {}, which showed its message (nirender-host.log has the reason)",
            host_program()
        );
        return true;
    }
    let cause = crate::failure::Cause::of_exit_code(code, allowance);
    if cause.asks_for_dx12(showed_a_frame) && !DX12_AFTER_A_LOSS.swap(true, Ordering::Relaxed) {
        crate::log!(
            "own device: {} lost its graphics device before its first frame: it starts with Direct3D 12 from now on, for this session",
            host_program()
        );
    }
    crate::failure::found(cause);
    true
}

/// Ends the host program with the exit code `code`, when it runs: for a host program that
/// reads no record (the ring wait of `capture.rs`). `check_host` then finds the code.
///
/// # Safety
///
/// The process handle of `HOST_PROCESS` is one that `start_stream` made and `check_host` has
/// not closed: the handle stays open until `check_host` finds the end.
pub unsafe fn end_host(code: u32) {
    let process = HOST_PROCESS.load(Ordering::Relaxed);
    if process != 0 && TerminateProcess(process, code) != 0 {
        crate::log!("own device: {} is ended with the exit code {code}", host_program());
        // TerminateProcess returns before the process has ended. The wait lets the check of
        // the host at this frame end find the exit code before the stream stops
        // (`capture::frame_end`): after the stop no frame end checks again. The decision
        // does not wait for it: the code and the box stand.
        let started = std::time::Instant::now();
        // WAIT_OBJECT_0: the process has ended.
        if WaitForSingleObject(process, 2000) == 0 {
            crate::log!("own device: {} ended in {} ms", host_program(), started.elapsed().as_millis());
        } else {
            crate::log!(
                "own device: {} had not ended after 2 s (a driver call); akulakhan.dll goes on",
                host_program()
            );
        }
    }
}

/// True when the host program that `start_stream` started has ended; its exit code stays for
/// `check_host`. For the wait for room in a full ring (`capture.rs`).
///
/// # Safety
///
/// Called under the device lock, as `check_host` is: the handle is closed only there.
pub unsafe fn host_ended() -> bool {
    let process = HOST_PROCESS.load(Ordering::Relaxed);
    // WAIT_OBJECT_0: the process has ended.
    process != 0 && WaitForSingleObject(process, 0) == 0
}

/// The D3DCAPS8 of the device of the testing computer (MGE XE on DXVK), from
/// `nirender.dumpDevice`, so that the game makes the same choices as there. One change:
/// `MaxActiveLights` (word 40, byte 0xA0) is 32, not 8. The engine's renderer does not read
/// this word. `updateLights` (0x6BB6C0) enables every light of the effect state. The only cap
/// is 7 lights of a node's own list (`NiNode::PushLocalEffects` 0x6C8F00), 32 with
/// `distant_land.expanded_light_limit`. `MaxTextureWidth` and `MaxTextureHeight` (words 22 and
/// 23) stay 16384, the helper's most: the helper starts at the end of `CreateDevice`, after the
/// game can read these caps, so the plugin cannot know an adapter's smaller limit. The helper
/// makes a larger rendered texture smaller (`target_size` in the host).
const CAPS: [u32; 53] = [
    0x00000001, 0x00000000, 0x00020000, 0x200a0000, 0x00000420, 0x8000000f, 0x00000000, 0x001bbef0, 0x00000ef2, 0x00f37191,
    0x000000ff, 0x00001fff, 0x00001fff, 0x000000ff, 0x00084208, 0x0001ecc5, 0x03030700, 0x03030300, 0x03030300, 0x0000003f,
    0x0000003f, 0x0000001f, 0x00004000, 0x00004000, 0x00000800, 0x00002000, 0x00004000, 0x00000010, 0x501502f9, 0xccbebc20,
    0xccbebc20, 0x4cbebc20, 0x4cbebc20, 0x00000000, 0x000000ff, 0x00180008, 0x03feffff, 0x00000008, 0x00000008, 0x0000003b,
    0x00000020, 0x00000008, 0x00000004, 0x00000000, 0x46000000, 0x00ffffff, 0x00ffffff, 0x00000010, 0x000000ff, 0x00000000,
    0x00000100, 0x00000000, 0x477fe000,
];

/// D3DFMT_X8R8G8B8, the format of the display and of the back buffer.
const DISPLAY_FORMAT: u32 = 22;

/// The formats accepted for a depth buffer (usage 2), for a texture that the game draws into
/// (usage 1) and for a texture: the columns of the shared table (`texture_formats`), which are
/// what the Direct3D of the testing computer accepted. The game does not start with a shorter
/// list, and the helper makes each of them.
fn accepted(usage: u32, format: u32) -> bool {
    crate::texture_formats::format(format).is_some_and(|row| {
        if usage & 2 != 0 {
            row.depth
        } else if usage & 1 != 0 {
            row.target
        } else {
            row.texture
        }
    })
}

struct State {
    /// The D3DPRESENT_PARAMETERS of `CreateDevice` or of the last `Reset`.
    parameters: [u32; 13],
    focus_window: u32,
    behavior: u32,
    /// The viewport of `CreateDevice` or of the last `Reset`.
    viewport: [u32; 6],
    textures: [Kept; 8],
    vertex_shader: u32,
    stream: (Kept, u32),
    indices: (Kept, u32),
    /// The monitors as the adapters, the primary first (`monitors::read`), read once.
    monitors: Vec<Monitor>,
    /// The adapter of `CreateDevice`.
    adapter: u32,
}

static STATE: LockCell<Option<State>> = LockCell::new(None);
static PRESENT: AtomicBool = AtomicBool::new(false);
static DEVICE: AtomicUsize = AtomicUsize::new(0);

#[track_caller]
fn state<'a>(lock: &'a DeviceLock) -> Open<'a, State> {
    STATE.get(lock).map(|state| {
        state.get_or_insert_with(|| State {
            parameters: [0; 13],
            focus_window: 0,
            behavior: 0,
            viewport: [0, 0, 640, 480, 0, 1.0f32.to_bits()],
            textures: [Kept::default(); 8],
            vertex_shader: 0,
            stream: (Kept::default(), 0),
            indices: (Kept::default(), 0),
            monitors: Vec::new(),
            adapter: 0,
        })
    })
}

/// True when the game got its Direct3D from this module.
#[inline]
pub fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

/// The size of the back buffer.
pub unsafe fn size() -> (u32, u32) {
    let lock = crate::sync::device_lock();
    let s = state(&lock);
    (s.parameters[0].max(1), s.parameters[1].max(1))
}

/// A COM object of this module: the method table and the reference count.
#[repr(C)]
struct Object {
    table: *const usize,
    references: u32,
}

/// A method table with one word before it and room after it: the recorder of `device`
/// copies 160 words of a device table and the word before them.
struct Table(core::cell::UnsafeCell<[usize; 162]>);
unsafe impl Sync for Table {}

static DIRECT3D_TABLE: Table = Table(core::cell::UnsafeCell::new([0; 162]));
static DEVICE_TABLE: Table = Table(core::cell::UnsafeCell::new([0; 162]));

unsafe fn new_object(table: &'static Table, methods: &[usize]) -> usize {
    let words = &mut *table.0.get();
    // A method past the interface must not be a jump to 0.
    words.fill(d3d_nothing as *const () as usize);
    words[1..1 + methods.len()].copy_from_slice(methods);
    Box::into_raw(Box::new(Object {
        table: words.as_ptr().add(1),
        references: 1,
    })) as usize
}

unsafe fn put(out: u32, words: &[u32]) -> u32 {
    if out == 0 {
        return INVALID_CALL;
    }
    core::ptr::copy_nonoverlapping(words.as_ptr(), out as usize as *mut u32, words.len());
    OK
}

// ---- IDirect3D8

unsafe extern "system" fn d3d_nothing(_this: usize) -> u32 {
    OK
}

unsafe extern "system" fn d3d_query_interface(_this: usize, _id: u32, out: *mut usize) -> u32 {
    if !out.is_null() {
        *out = 0;
    }
    NO_INTERFACE
}

unsafe extern "system" fn d3d_add_reference(this: *mut Object) -> u32 {
    (*this).references += 1;
    (*this).references
}

/// The objects of this module stay for the life of the process.
unsafe extern "system" fn d3d_release(this: *mut Object) -> u32 {
    (*this).references = (*this).references.saturating_sub(1).max(1);
    (*this).references
}

unsafe extern "system" fn d3d_register_software_device(_this: usize, _function: u32) -> u32 {
    OK
}

/// One adapter for each monitor (`monitors`), and more up to the game's `Adapter` value when
/// it is past them.
unsafe extern "system" fn d3d_adapter_count(_this: usize) -> u32 {
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    read_monitors(&mut s);
    let wanted = game_adapter();
    let count = monitors::adapter_count(s.monitors.len(), wanted);
    if wanted >= s.monitors.len() as u32 && count > wanted && !ADAPTER_PAST_LOGGED.swap(true, Ordering::Relaxed) {
        crate::log!(
            "own device: the game's Adapter value {wanted} is past the {} monitors: adapter {wanted} is the primary monitor",
            s.monitors.len()
        );
    }
    count
}

/// The game's adapter, the registry value `Adapter` that `NiApplication::ReadSettings` read
/// into the game object before the renderer is made; 0 without the game object.
unsafe fn game_adapter() -> u32 {
    let game: usize = crate::mem::rd(0x7C6CDC, 0);
    if game == 0 {
        return 0;
    }
    crate::mem::rd(game, crate::gen::layouts::TES3Game::adapterID)
}

/// The log line of an `Adapter` value past the monitors, once.
static ADAPTER_PAST_LOGGED: AtomicBool = AtomicBool::new(false);

/// A D3DADAPTER_IDENTIFIER8 has 1068 bytes: the driver and the description, 512 bytes each.
/// The description names the monitor's display device.
unsafe extern "system" fn d3d_adapter_identifier(_this: usize, adapter: u32, _flags: u32, out: *mut u8) -> u32 {
    if out.is_null() {
        return INVALID_CALL;
    }
    let description = {
        let lock = crate::sync::device_lock();
        let mut s = state(&lock);
        read_monitors(&mut s);
        match s.monitors.get(monitors::monitor_of(adapter, s.monitors.len())) {
            Some(monitor) => format!("Numidium render link ({})", monitor.name()),
            None => "Numidium render link".to_string(),
        }
    };
    core::ptr::write_bytes(out, 0, 1068);
    for (at, text) in [(0usize, &b"akulakhan.dll"[..]), (512, description.as_bytes())] {
        core::ptr::copy_nonoverlapping(text.as_ptr(), out.add(at), text.len().min(511));
    }
    OK
}

/// Reads the monitors and their display modes, once.
unsafe fn read_monitors(s: &mut State) {
    if !s.monitors.is_empty() {
        return;
    }
    s.monitors = monitors::read();
    // Once, also when the system gave no monitor (then the next call reads again).
    if !DPI_LOGGED.swap(true, Ordering::Relaxed) {
        crate::log!(
            "own device: the DPI awareness of the game: {}",
            monitors::dpi_awareness()
                .unwrap_or("not known (no GetThreadDpiAwarenessContext before Windows 10, version 1607)")
        );
    }
    for (adapter, monitor) in s.monitors.iter().enumerate() {
        crate::log!(
            "own device: adapter {adapter}: {}{}, {} x {} at {}, {}, {} modes",
            monitor.name(),
            if monitor.primary { " (primary)" } else { "" },
            monitor.current[0],
            monitor.current[1],
            monitor.rect[0],
            monitor.rect[1],
            monitor.modes.len()
        );
    }
}

/// The DPI line of the log, once.
static DPI_LOGGED: AtomicBool = AtomicBool::new(false);

/// The monitor of `adapter`, or None when the system gave no monitor.
fn monitor(s: &State, adapter: u32) -> Option<&Monitor> {
    s.monitors.get(monitors::monitor_of(adapter, s.monitors.len()))
}

/// The current mode of the monitor of `adapter`: width, height, refresh rate.
fn current_mode(s: &State, adapter: u32) -> [u32; 3] {
    monitor(s, adapter).map_or([640, 480, 60], |monitor| monitor.current)
}

unsafe extern "system" fn d3d_adapter_mode_count(_this: usize, adapter: u32) -> u32 {
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    read_monitors(&mut s);
    monitor(&s, adapter).map_or(1, |monitor| monitor.modes.len() as u32)
}

/// A D3DDISPLAYMODE: width, height, refresh rate, format.
unsafe extern "system" fn d3d_enum_adapter_modes(_this: usize, adapter: u32, index: u32, out: u32) -> u32 {
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    read_monitors(&mut s);
    let mode = match monitor(&s, adapter) {
        Some(monitor) => monitor.modes.get(index as usize).copied(),
        None => (index == 0).then(|| current_mode(&s, adapter)),
    };
    match mode {
        Some(mode) => put(out, &[mode[0], mode[1], mode[2], DISPLAY_FORMAT]),
        None => INVALID_CALL,
    }
}

unsafe extern "system" fn d3d_adapter_display_mode(_this: usize, adapter: u32, out: u32) -> u32 {
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    read_monitors(&mut s);
    let mode = current_mode(&s, adapter);
    put(out, &[mode[0], mode[1], mode[2], DISPLAY_FORMAT])
}

/// Only the hardware device, D3DDEVTYPE_HAL.
unsafe extern "system" fn d3d_check_device_type(
    _this: usize,
    _adapter: u32,
    kind: u32,
    display: u32,
    back: u32,
    _windowed: u32,
) -> u32 {
    if kind == 1 && (display == 21 || display == 22) && (back == 21 || back == 22) {
        OK
    } else {
        NOT_AVAILABLE
    }
}

/// Usage: 1 is a target of draws and 2 is a depth buffer.
unsafe extern "system" fn d3d_check_device_format(
    _this: usize,
    _adapter: u32,
    _kind: u32,
    _display: u32,
    usage: u32,
    _resource: u32,
    format: u32,
) -> u32 {
    if accepted(usage, format) {
        OK
    } else {
        NOT_AVAILABLE
    }
}

/// The host program draws without multisampling.
unsafe extern "system" fn d3d_check_multisample(
    _this: usize,
    _adapter: u32,
    _kind: u32,
    _format: u32,
    _windowed: u32,
    samples: u32,
) -> u32 {
    if samples <= 1 {
        OK
    } else {
        NOT_AVAILABLE
    }
}

unsafe extern "system" fn d3d_check_depth_match(
    _this: usize,
    _adapter: u32,
    _kind: u32,
    _display: u32,
    _target: u32,
    depth: u32,
) -> u32 {
    if accepted(2, depth) {
        OK
    } else {
        NOT_AVAILABLE
    }
}

unsafe extern "system" fn d3d_device_caps(_this: usize, _adapter: u32, _kind: u32, out: u32) -> u32 {
    put(out, &CAPS)
}

/// The monitor of the adapter; MONITOR_DEFAULTTOPRIMARY when the system gave no monitor.
unsafe extern "system" fn d3d_adapter_monitor(_this: usize, adapter: u32) -> u32 {
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    read_monitors(&mut s);
    match monitor(&s, adapter) {
        Some(monitor) => monitor.handle as u32,
        None => MonitorFromWindow(0, 1) as u32,
    }
}

unsafe extern "system" fn d3d_create_device(
    this: *mut Object,
    adapter: u32,
    _kind: u32,
    window: u32,
    behavior: u32,
    parameters: *mut u32,
    out: *mut usize,
) -> u32 {
    if parameters.is_null() || out.is_null() {
        return INVALID_CALL;
    }
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    read_monitors(&mut s);
    s.adapter = adapter;
    s.focus_window = window;
    let placement = accept_parameters(&mut s, parameters);
    s.behavior = behavior;
    let (width, height, game_window, windowed) = (s.parameters[0], s.parameters[1], device_window(&s), s.parameters[7] != 0);
    // A second device: the game made its renderer again (`TES3Game::restartRenderer`: its
    // Options menu, or a resize of its window, `resolution`). The device, the stream and the
    // helper stay, and the stream gets the new size; the old renderer's releases went through
    // this device before, as deletes of the stream.
    let existing = DEVICE.load(Ordering::Relaxed);
    if existing != 0 {
        crate::log!("own device: made again, {width} x {height} (the game made its renderer again); the device, the stream and {} stay", host_program());
        drop(s);
        place(placement);
        crate::own_host::resize_targets(width, height);
        crate::capture::resize(width, height, game_window);
        d3d_add_reference(existing as *mut Object);
        d3d_add_reference(this);
        *out = existing;
        return OK;
    }
    let device = new_object(&DEVICE_TABLE, &method_table());
    DEVICE.store(device, Ordering::Relaxed);
    d3d_add_reference(this);
    crate::log!(
        "own device: made, {} x {}, window {:#x}, behavior {behavior:#x}",
        s.parameters[0],
        s.parameters[1],
        device_window(&s)
    );
    // The window's messages come out of the state (`Placement`); the helper then starts on
    // the placed window. A windowed game's window gets a sizing frame, and its size is watched
    // (`resolution`). The watch comes before the placement, so that the WM_SIZE of the
    // placement goes through the plugin's window procedure and not to the game's (W626).
    drop(s);
    // GA_ROOT: the game's top window; the device window can be its child.
    let top = GetAncestor(game_window as usize, 2);
    if top != 0 {
        if windowed {
            crate::resolution::frame_for_sizing(top);
        }
        crate::resolution::watch(top);
    }
    place(placement);
    let s = state(&lock);
    start_stream(&s, 0);
    *out = device;
    OK
}

/// Takes the D3DPRESENT_PARAMETERS of `CreateDevice` or `Reset`: the back buffer's width (0),
/// height (1) and format (2), the count of back buffers (3), the device window (6) and windowed
/// (7). A size of 0 is the inside of the window when windowed, and the size of the adapter's
/// monitor in fullscreen (`monitors::back_buffer_size`). The game reads the values back. In
/// fullscreen it returns where the window goes ([`placement`]), for [`place`] after the state's
/// guard drops.
unsafe fn accept_parameters(s: &mut State, parameters: *mut u32) -> Option<Placement> {
    let given = core::slice::from_raw_parts_mut(parameters, 13);
    let windowed = given[7] != 0;
    let window = if given[6] != 0 { given[6] } else { s.focus_window };
    let mut client = [0i32; 4];
    if window != 0 {
        GetClientRect(window as usize, client.as_mut_ptr());
    }
    let mode = current_mode(s, s.adapter);
    let monitor_size = monitor(s, s.adapter).map_or([mode[0], mode[1]], Monitor::size);
    let client_size = [(client[2] - client[0]).max(0) as u32, (client[3] - client[1]).max(0) as u32];
    [given[0], given[1]] = monitors::back_buffer_size([given[0], given[1]], windowed, client_size, monitor_size);
    if given[2] == 0 {
        given[2] = DISPLAY_FORMAT;
    }
    given[3] = given[3].max(1);
    s.parameters.copy_from_slice(given);
    s.viewport = [0, 0, given[0], given[1], 0, 1.0f32.to_bits()];
    crate::resolution::note_back_buffer(given[0], given[1], windowed);
    if windowed {
        None
    } else {
        placement(s, window as usize, [given[0], given[1]])
    }
}

/// Where a fullscreen window goes: the game's top window and the adapter's monitor. The two
/// calls that place it ([`place`]) send the window's messages at once (WM_STYLECHANGED,
/// WM_WINDOWPOSCHANGED, WM_SIZE): they run after the state's guard drops, so that a window
/// procedure or a hook that calls the device does not open the state a second time.
#[derive(Clone, Copy)]
struct Placement {
    window: usize,
    rect: [i32; 4],
    /// The handle of the adapter's monitor, for the read-back.
    monitor: usize,
}

/// Puts the window of a fullscreen game over its monitor, without a border, and logs where it
/// is after the move ([`crate::window_place::place`]). Outside the state's guard
/// ([`Placement`]).
unsafe fn place(placement: Option<Placement>) {
    let Some(Placement { window, rect, monitor }) = placement else {
        crate::window_place::stop_keeping();
        return;
    };
    crate::window_place::place(window, rect, crate::window_place::COVER_FLAGS, monitor, "fullscreen");
    // The window stays there: a move of another program off the target is undone (W730).
    crate::window_place::keep_fullscreen(window, rect, monitor);
}

/// The window of a fullscreen game over the adapter's monitor, without a border ([`place`]).
/// The engine leaves its fullscreen window as `WinMain` made it (320 x 240, with a caption;
/// `NiDX8Application::initMainWindow` 0x42991F), for Direct3D 8 to size; the wgpu path has
/// no fullscreen of its own and changes no display mode, so the plugin sizes it. The helper
/// scales a back buffer of another size than the monitor to the monitor, with its aspect kept
/// (black bars where the aspects differ; `window_pass` of the helper). The size is logged once.
unsafe fn placement(s: &State, window: usize, size: [u32; 2]) -> Option<Placement> {
    let monitor = monitor(s, s.adapter)?;
    // GA_ROOT: the top window of the game; the device window can be its child.
    let top = if window != 0 { GetAncestor(window, 2) } else { 0 };
    if top == 0 {
        return None;
    }
    let [left, top_edge, right, bottom] = monitor.rect;
    crate::log!(
        "own device: fullscreen on adapter {} ({}): the window covers it, {} x {} at {}, {}",
        s.adapter,
        monitor.name(),
        right - left,
        bottom - top_edge,
        left,
        top_edge
    );
    if size != monitor.size() && !FULLSCREEN_SIZE_LOGGED.swap(true, Ordering::Relaxed) {
        crate::log!(
            "own device: the fullscreen size {} x {} is not the size of the monitor, {} x {} (its mode {} x {}): {} scales the picture to the monitor",
            size[0],
            size[1],
            monitor.size()[0],
            monitor.size()[1],
            monitor.current[0],
            monitor.current[1],
            host_program()
        );
    }
    Some(Placement {
        window: top,
        rect: monitor.rect,
        monitor: monitor.handle,
    })
}

/// The log line of a fullscreen size other than the monitor's mode, once.
static FULLSCREEN_SIZE_LOGGED: AtomicBool = AtomicBool::new(false);

unsafe fn device_window(s: &State) -> u32 {
    if s.parameters[6] != 0 {
        s.parameters[6]
    } else {
        s.focus_window
    }
}

/// Starts the stream and the host program that draws it in the window of the game. The
/// host program is `nirender-host.exe`: the file that the environment variable
/// NIRENDER_HOST_EXE names, or the one in the folder of this plugin. When the start fails
/// (no ring, no program, or `CreateProcessA` fails), the game would run with no picture: the
/// failure path then shows its box and closes the game (`failure::Cause::NotStarted`).
///
/// `restart` is 0 at the start of the device, and n for the n-th restart of the session after
/// a failure (`restart`): the ring and the log of the helper then have names of their own, so
/// the log of the helper that failed stays. True when the helper started.
unsafe fn start_stream(s: &State, restart: u32) -> bool {
    crate::own_host::activate();
    GAME_WINDOW.store(device_window(s) as usize, Ordering::Relaxed);
    let name = ring_name(GetCurrentProcessId(), restart);
    // 128 MB: a record must fit the ring whole, and the largest level of a texture of a
    // modded install is 64 MiB (4096 x 4096 ARGB, or 8192 x 8192 DXT5), which a 64 MB ring
    // misses by the record's head. A level over the ring is dropped and counted.
    let megabytes = crate::switches::number_from_to("NIRENDER_RING_MB", 128, 1, 512);
    // A ring that the system cannot give (its commit charge) is tried once at 64 MB, the
    // size of before; a failed `start_direct` has started nothing.
    let started = crate::capture::start_direct(&name, megabytes, s.parameters[0], s.parameters[1], device_window(s)).or_else(|problem| {
        if megabytes <= 64 {
            return Err(problem);
        }
        crate::log!("own device: no ring of {megabytes} MB ({problem}); a ring of 64 MB is tried, and a texture level over it is dropped");
        crate::capture::start_direct(&name, 64, s.parameters[0], s.parameters[1], device_window(s))
    });
    if let Err(problem) = started {
        crate::log!("own device: no stream: {problem}");
        crate::failure::found(crate::failure::Cause::NotStarted(crate::failure::NotStarted::NoRing));
        return false;
    }
    let program = crate::switches::text("NIRENDER_HOST_EXE")
        .filter(|path| std::path::Path::new(path).is_file())
        .or_else(|| {
            let mut module = 0usize;
            let mut path = [0u8; 600];
            // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
            GetModuleHandleExA(4, start_stream as *const core::ffi::c_void, &mut module);
            let length = GetModuleFileNameA(module, path.as_mut_ptr(), 512) as usize;
            let folder = std::path::Path::new(core::str::from_utf8(&path[..length]).ok()?)
                .parent()?
                .join("nirender-host.exe");
            folder.is_file().then(|| folder.to_string_lossy().into_owned())
        });
    let Some(program) = program else {
        crate::log!("own device: no host program: NIRENDER_HOST_EXE names no file, and there is no nirender-host.exe beside akulakhan.dll; the stream {name} has no reader");
        crate::failure::found(crate::failure::Cause::NotStarted(crate::failure::NotStarted::NoProgram));
        return false;
    };
    // A second start of the stream finds the same program: the first name stays.
    let _ = HOST_PROGRAM.set(file_name_of(&program));
    let mut command = format!("\"{program}\" --live {name} --embed");
    let backend = if DX12_AFTER_A_LOSS.load(Ordering::Relaxed) {
        Some("dx12")
    } else {
        crate::switches::choice("NIRENDER_BACKEND", &["vulkan", "dx12"])
    };
    if let Some(backend) = backend {
        command.push_str(&format!(" --backend {backend}"));
    }
    // More arguments for the host program, for a test.
    if let Some(more) = crate::switches::text("NIRENDER_HOST_ARGS") {
        command.push_str(&format!(" {more}"));
    }
    // The text of the host program goes into a file: the one that NIRENDER_HOST_LOG names, or
    // nirender-host.log in the folder of the game.
    let log = crate::switches::text("NIRENDER_HOST_LOG").unwrap_or_else(|| "nirender-host.log".into());
    let log = std::path::absolute(&log)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or(log);
    let log = restart_log_name(&log, restart);
    command.push_str(&format!(" --log \"{log}\""));
    let mut line = command.clone().into_bytes();
    line.push(0);
    // A STARTUPINFOA has 68 bytes and starts with its size.
    let mut startup = [0u8; 68];
    startup[0] = 68;
    let mut information = [0usize; 4];
    let start_time = std::time::SystemTime::now();
    let started = CreateProcessA(
        core::ptr::null(),
        line.as_mut_ptr(),
        core::ptr::null(),
        core::ptr::null(),
        0,
        0,
        core::ptr::null(),
        core::ptr::null(),
        startup.as_ptr(),
        information.as_mut_ptr(),
    );
    if started == 0 {
        // Read before any other call of Windows can change it.
        let error = GetLastError();
        crate::log!(
            "own device: {} NOT started (Windows error {error}): {command}",
            host_program()
        );
        crate::failure::found(crate::failure::Cause::NotStarted(crate::failure::NotStarted::NotCreated(
            error,
        )));
        return false;
    }
    // The process stays open: `check_host` asks it whether it has ended.
    HOST_PROCESS.store(information[0] as isize, Ordering::Relaxed);
    CloseHandle(information[1] as isize);
    *HELPER_LOG.lock().unwrap() = Some((log, start_time));
    crate::log!(
        "own device: {} started at {}: {command}",
        host_program(),
        crate::log::utc_time()
    );
    true
}

/// A helper of this session lost its graphics device before its first frame
/// (`failure::Cause::asks_for_dx12`): each later one gets `--backend dx12`, which wins over the
/// settings file. The file stays as the player wrote it.
static DX12_AFTER_A_LOSS: AtomicBool = AtomicBool::new(false);

/// The name of the ring of the stream: `nirender-<pid>`, and `nirender-<pid>-<n>` for the n-th
/// restart. The reply, the tiles and the messages of the stream take it in their names.
fn ring_name(process: u32, restart: u32) -> String {
    if restart == 0 {
        format!("nirender-{process}")
    } else {
        format!("nirender-{process}-{restart}")
    }
}

/// The log of the helper of the n-th restart: `-restart<n>` before the extension of `log`
/// (`failure::helper_suffix`), so that the log of the helper that failed stays. The helper
/// keeps the file of the session before as `<log>.1` (`host/src/cli.rs`, `log_to`).
fn restart_log_name(log: &str, restart: u32) -> String {
    let suffix = crate::failure::helper_suffix(restart);
    if suffix.is_empty() {
        return log.to_string();
    }
    let path = std::path::Path::new(log);
    match (path.file_stem(), path.extension()) {
        (Some(stem), Some(extension)) => path
            .with_file_name(format!("{}{suffix}.{}", stem.to_string_lossy(), extension.to_string_lossy()))
            .to_string_lossy()
            .into_owned(),
        _ => format!("{log}{suffix}"),
    }
}

/// Starts a new helper on a new stream after a failure of the one before (W849): the n-th
/// restart of the session. The stream then has the state that the helper before had
/// (`capture::restarted`). A failure of the start takes the failure path as at the first start.
///
/// # Safety
///
/// On the main thread (`t`), outside the device lock, after `check_host` found the end of the
/// helper before (the restart design, 4.2): `failure::handled` only.
pub unsafe fn restart(number: u32, t: &crate::main_thread::MainThread) {
    crate::log!("own device: restart {number} of the session: a new {} starts", host_program());
    let started = {
        let lock = crate::sync::device_lock();
        let s = state(&lock);
        start_stream(&s, number)
    };
    // The device lock is free again: `capture::restarted` changes tables of the main thread, and
    // its snapshot takes the lock itself.
    if started {
        crate::capture::restarted(t);
    }
}

/// Puts data of another program into the stream, for its part in the renderer: `id` is a
/// number that the two parts agree on. With the bit `capture::EXTENSION_KEPT` the data is a
/// state: the stream and each capture file start with its last record. The `d3d8.dll` of MGE
/// XE calls it.
#[no_mangle]
pub unsafe extern "C" fn nirender_stream_extension(id: u32, data: *const u8, length: u32) {
    if !data.is_null() && length != 0 && length < (1 << 20) {
        crate::capture::extension(id, core::slice::from_raw_parts(data, length as usize));
    }
}

/// Puts MGE XE's borderless window (a windowed game, `width` x `height`) on the monitor of the
/// device's adapter, without a border, with MGE XE's alignment (`align_x`, `align_y`: 0 the
/// monitor's left or top edge, 1 its middle, 2 its right or bottom edge;
/// [`crate::window_place::borderless_rect`]). The adapter is the one of `CreateDevice`, which
/// the game takes from its `Adapter` setting, so the borderless window goes where a fullscreen
/// game would (W732). The `d3d8.dll` of MGE XE calls it when the engine has made its UI. 1 when
/// the window is placed, 0 when it is not (no window, no monitor, or the read-back differs).
///
/// # Safety
///
/// On the window's own thread (the game's main thread), outside a call of the device.
#[no_mangle]
pub unsafe extern "C" fn nirender_place_borderless(
    window: usize,
    width: u32,
    height: u32,
    align_x: i32,
    align_y: i32,
) -> u32 {
    // GA_ROOT: the game's top window.
    let top = if window != 0 { GetAncestor(window, 2) } else { 0 };
    let target = {
        let lock = crate::sync::device_lock();
        let mut s = state(&lock);
        read_monitors(&mut s);
        let adapter = s.adapter;
        monitor(&s, adapter).map(|monitor| (adapter, monitor.name().to_owned(), monitor.rect, monitor.handle))
    };
    let Some((adapter, name, monitor_rect, monitor)) = target.filter(|_| top != 0) else {
        crate::log!("own device: borderless: no window or no monitor; the window stays where it is");
        return 0;
    };
    let rect = crate::window_place::borderless_rect(monitor_rect, [width, height], [align_x, align_y]);
    crate::log!("own device: borderless on adapter {adapter} ({name}), {width} x {height}, alignment {align_x}, {align_y}");
    // Outside the state's guard: the move sends the window's messages at once. The player may
    // move a borderless window: no keep.
    crate::window_place::stop_keeping();
    u32::from(crate::window_place::place(
        top,
        rect,
        crate::window_place::BORDERLESS_FLAGS,
        monitor,
        "borderless",
    ))
}

/// The setting `graphics.minimize_on_alt_tab` of MGE XE: 1 to minimise a game without a window
/// frame when the player goes to another program (`resolution::minimise_when_left`), 0 not to. The
/// `d3d8.dll` of MGE XE calls it before it asks for the Direct3D 8 of the plugin.
#[no_mangle]
pub extern "C" fn nirender_minimize_on_alt_tab(on: u32) {
    crate::resolution::minimise_when_left(on != 0);
}

/// The build id of this plugin, zero-ended, for the log of the `d3d8.dll` of MGE XE at the
/// plugin's load. A plugin without this export is from before the handshake.
#[no_mangle]
pub extern "C" fn nirender_build_id() -> *const u8 {
    crate::BUILD_ID_C.as_ptr()
}

/// The refusal of the renderer, for the box of MGE XE's `d3d8.dll`, which asks it when
/// [`nirender_direct3d_create8`] gives no Direct3D 8. Null when the plugin did not refuse;
/// else the cause, a zero-ended ASCII text alive for the session. `code_changed` (may be
/// null) gets 1 when the plugin wrote into the game's code before its refusal (its texture
/// rule or a detour), and MGE XE then closes the game; 0 when nothing of the plugin is in the
/// game's code, and the game then runs on its own Direct3D 8. A plugin without this export
/// counts as code changed.
///
/// # Safety
/// `code_changed` is null or points to a writable `u32`.
#[no_mangle]
pub unsafe extern "C" fn nirender_refusal(code_changed: *mut u32) -> *const u8 {
    if !crate::install::refused() {
        return core::ptr::null();
    }
    if !code_changed.is_null() {
        // SAFETY: the caller gives a writable u32 or null (checked above).
        *code_changed = u32::from(crate::install::code_changed());
    }
    crate::install::refusal_text().map_or(c"not known".as_ptr().cast(), |text| text.as_ptr().cast())
}

/// The `Direct3DCreate8` of the plugin. The `d3d8.dll` of MGE XE calls it, once at the start
/// and again each time the game makes its renderer again (a change of its resolution,
/// `TES3Game::restartRenderer`): a second call gives the same `IDirect3D8`, whose second
/// `CreateDevice` gives the same device and keeps the stream and the helper (`capture::resize`).
#[no_mangle]
pub unsafe extern "C" fn nirender_direct3d_create8(_sdk_version: u32) -> usize {
    if crate::install::refuse_without_ports() {
        crate::log!("own device: the game asked for a Direct3D 8; refused (see above): it gets none from akulakhan.dll");
        return 0;
    }
    PRESENT.store(true, Ordering::Relaxed);
    let methods: [usize; 16] = [
        d3d_query_interface as *const () as usize,
        d3d_add_reference as *const () as usize,
        d3d_release as *const () as usize,
        d3d_register_software_device as *const () as usize,
        d3d_adapter_count as *const () as usize,
        d3d_adapter_identifier as *const () as usize,
        d3d_adapter_mode_count as *const () as usize,
        d3d_enum_adapter_modes as *const () as usize,
        d3d_adapter_display_mode as *const () as usize,
        d3d_check_device_type as *const () as usize,
        d3d_check_device_format as *const () as usize,
        d3d_check_multisample as *const () as usize,
        d3d_check_depth_match as *const () as usize,
        d3d_device_caps as *const () as usize,
        d3d_adapter_monitor as *const () as usize,
        d3d_create_device as *const () as usize,
    ];
    static DIRECT3D: AtomicUsize = AtomicUsize::new(0);
    let mut object = DIRECT3D.load(Ordering::Relaxed);
    if object == 0 {
        object = new_object(&DIRECT3D_TABLE, &methods);
        DIRECT3D.store(object, Ordering::Relaxed);
        crate::log!("own device: the game asked for a Direct3D 8; it gets the one of akulakhan.dll");
    } else {
        d3d_add_reference(object as *mut Object);
    }
    object
}

// ---- IDirect3DDevice8

/// Adds a reference to a resource through its method table (`AddRef`, slot 1).
unsafe fn resource_add_reference(object: u32) {
    if object != 0 {
        let table: usize = *(object as usize as *const usize);
        let add: unsafe extern "system" fn(u32) -> u32 = core::mem::transmute(*((table + 4) as *const usize));
        add(object);
    }
}

const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// The device's answer to a call. Returns [`None`] for a method that needs nothing here.
///
/// The one router of the device calls: the methods of the device (`base_call`) and, while
/// the link is on, the device hook ([`route`]) answer here. `a` are the arguments without the
/// device; `slot` is the place of the method in `IDirect3DDevice8` (`d3d::DEVICE_*` / 4).
pub unsafe fn answer(slot: usize, a: &[u32]) -> Option<u32> {
    use crate::d3d::*;
    use crate::own_host::direct_call as call;
    let lock = crate::sync::device_lock();
    let mut s = state(&lock);
    let device = DEVICE.load(Ordering::Relaxed) as *mut Object;
    Some(match slot * 4 {
        DEVICE_QUERY_INTERFACE => {
            if a[1] != 0 {
                *(a[1] as usize as *mut usize) = 0;
            }
            NO_INTERFACE
        }
        DEVICE_ADD_REF => d3d_add_reference(device),
        DEVICE_RELEASE => d3d_release(device),
        DEVICE_TEST_COOPERATIVE_LEVEL => call(CALL_TEST_DEVICE, a),
        // A number of bytes, not a result.
        DEVICE_GET_AVAILABLE_TEXTURE_MEM => 0x4000_0000,
        DEVICE_RESOURCE_MANAGER_DISCARD_BYTES => call(CALL_DISCARD_BYTES, a),
        DEVICE_GET_DIRECT3D => {
            let direct3d = nirender_direct3d_create8(0);
            put(a[0], &[direct3d as u32])
        }
        DEVICE_GET_DEVICE_CAPS => put(a[0], &CAPS),
        DEVICE_GET_DISPLAY_MODE => {
            let mode = current_mode(&s, s.adapter);
            put(a[0], &[mode[0], mode[1], mode[2], DISPLAY_FORMAT])
        }
        // Adapter, device type, focus window, behavior.
        DEVICE_GET_CREATION_PARAMETERS => put(a[0], &[s.adapter, 1, s.focus_window, s.behavior]),
        DEVICE_CREATE_ADDITIONAL_SWAP_CHAIN | DEVICE_CREATE_VOLUME_TEXTURE | DEVICE_CREATE_CUBE_TEXTURE => INVALID_CALL,
        DEVICE_RESET => {
            if a[0] == 0 {
                return Some(INVALID_CALL);
            }
            let placement = accept_parameters(&mut s, a[0] as usize as *mut u32);
            let (width, height, window) = (s.parameters[0], s.parameters[1], device_window(&s));
            crate::log!("own device: reset, {width} x {height}");
            // Outside the state's guard (`Placement`).
            drop(s);
            place(placement);
            crate::own_host::resize_targets(width, height);
            crate::capture::resize(width, height, window);
            OK
        }
        DEVICE_PRESENT => call(CALL_PRESENT, a),
        // GetBackBuffer(index, type, address): the surface that the host gives as the first
        // render target. The state closes first: the first call makes the surface, and its
        // size comes from `size`, which opens the state.
        DEVICE_GET_BACK_BUFFER => {
            drop(s);
            call(CALL_GET_RENDER_TARGET, &a[2..3])
        }
        // Not in a vertical blank, line 0.
        DEVICE_GET_RASTER_STATUS => put(a[0], &[0, 0]),
        DEVICE_SET_GAMMA_RAMP => {
            // SetGammaRamp(flags, ramp): the helper applies it to the picture of the window.
            if a[1] != 0 {
                crate::capture::gamma_ramp(&*(a[1] as usize as *const [u8; crate::capture::GAMMA_RAMP_BYTES]));
            }
            OK
        }
        DEVICE_GET_GAMMA_RAMP => {
            if a[0] != 0 {
                let ramp = crate::capture::gamma_ramp_now();
                core::ptr::copy_nonoverlapping(ramp.as_ptr(), a[0] as usize as *mut u8, ramp.len());
            }
            OK
        }
        DEVICE_CREATE_TEXTURE => call(CALL_CREATE_TEXTURE, a),
        DEVICE_CREATE_VERTEX_BUFFER => call(CALL_CREATE_VERTEX_BUFFER, a),
        DEVICE_CREATE_INDEX_BUFFER => call(CALL_CREATE_INDEX_BUFFER, a),
        // CreateRenderTarget(width, height, format, multisample, lockable, address)
        DEVICE_CREATE_RENDER_TARGET => call(CALL_CREATE_IMAGE_SURFACE, &[a[0], a[1], a[2], a[5]]),
        DEVICE_CREATE_DEPTH_STENCIL_SURFACE => call(CALL_CREATE_DEPTH_BUFFER, a),
        DEVICE_CREATE_IMAGE_SURFACE => call(CALL_CREATE_IMAGE_SURFACE, a),
        DEVICE_COPY_RECTS => call(CALL_COPY_PIXELS, a),
        // The host keeps the target (`own_host`, `CURRENT_TARGET`).
        DEVICE_SET_RENDER_TARGET => call(CALL_RENDER_TARGET, a),
        // The surface of the back buffer, whatever the target is: the host's answer, as in play
        // since the link took the calls of the frame. (The device kept the last target before.)
        // As for GetBackBuffer, the state closes before the surface can be made.
        DEVICE_GET_RENDER_TARGET => {
            drop(s);
            call(CALL_GET_RENDER_TARGET, a)
        }
        DEVICE_GET_DEPTH_STENCIL_SURFACE => {
            drop(s);
            call(CALL_GET_DEPTH_BUFFER, a)
        }
        DEVICE_BEGIN_SCENE => call(CALL_BEGIN_SCENE, a),
        DEVICE_END_SCENE => call(CALL_END_SCENE, a),
        DEVICE_CLEAR => call(CALL_CLEAR, a),
        // SetTransform(state, matrix): the view and the projection go into the stream, with
        // the change of MGE XE (`link_client::stream_transform`). The device keeps none.
        DEVICE_SET_TRANSFORM => {
            drop(s);
            crate::link_client::stream_transform(a[0], a[1]);
            OK
        }
        // GetTransform(state, matrix): the identity. The device keeps no transform: the game
        // reads its own copies.
        DEVICE_GET_TRANSFORM => {
            if a[1] == 0 {
                return Some(INVALID_CALL);
            }
            *(a[1] as usize as *mut [f32; 16]) = IDENTITY;
            OK
        }
        // The stream has the viewport. The device keeps the one of `CreateDevice` or `Reset`,
        // for `GetViewport`.
        DEVICE_SET_VIEWPORT => call(CALL_VIEWPORT, a),
        DEVICE_GET_VIEWPORT => put(a[0], &s.viewport),
        // 17 floats.
        DEVICE_GET_MATERIAL => put(a[0], &[0; 17]),
        // A D3DLIGHT8 has 26 words.
        DEVICE_GET_LIGHT => put(a[1], &[0; 26]),
        DEVICE_GET_LIGHT_ENABLE => put(a[1], &[0]),
        DEVICE_GET_CLIP_PLANE => put(a[1], &[0; 4]),
        // The stream has no render state and no texture stage state: the helper takes a draw's
        // state from its material record.
        DEVICE_SET_RENDER_STATE | DEVICE_SET_TEXTURE_STAGE_STATE => OK,
        // GetRenderState(state, address): the value in the game's record
        // (`link_client::game_render_state`). The Code Patch asks for the blend state before a
        // draw into a rendered texture.
        DEVICE_GET_RENDER_STATE => put(a[1], &[crate::link_client::game_render_state(a[0])]),
        // CreateStateBlock(type, address of the token)
        DEVICE_CREATE_STATE_BLOCK => put(a[1], &[1]),
        DEVICE_GET_CLIP_STATUS => put(a[0], &[0, 0]),
        DEVICE_GET_TEXTURE => {
            // GetTexture(stage, address)
            // A handle this device kept, as a getter returns it: the handle while its object
            // lives (`Kept::live`). The device holds no count on what it keeps (unlike Direct3D
            // 8), so the object can have been released since, and its address taken by
            // another. A count added through a released handle writes into freed memory.
            let texture = s.textures.get(a[0] as usize).map_or(0, |kept| kept.live());
            resource_add_reference(texture);
            put(a[1], &[texture])
        }
        DEVICE_SET_TEXTURE => {
            if let Some(texture) = s.textures.get_mut(a[0] as usize) {
                *texture = Kept::of(a[1]);
            }
            OK
        }
        // GetTextureStageState(stage, state, address): the value in the game's record. The
        // Code Patch keeps the alpha operation of stage 0 and puts it back after its draws.
        DEVICE_GET_TEXTURE_STAGE_STATE => put(a[2], &[crate::link_client::game_stage_state(a[0], a[1])]),
        // One pass.
        DEVICE_VALIDATE_DEVICE => put(a[0], &[1]),
        // Not in this device.
        DEVICE_GET_INFO | DEVICE_GET_PALETTE_ENTRIES | DEVICE_GET_CURRENT_TEXTURE_PALETTE => INVALID_CALL,
        // The helper draws from the records: a draw call goes nowhere.
        DEVICE_DRAW_PRIMITIVE | DEVICE_DRAW_INDEXED_PRIMITIVE => OK,
        DEVICE_DRAW_PRIMITIVE_UP => {
            // DrawPrimitiveUP(type, primitives, vertices, bytes of a vertex): the films of
            // the game.
            let length = crate::device::vertex_count(a[0], a[1]) * a[3];
            if a[2] != 0 && length != 0 {
                let vertices = core::slice::from_raw_parts(a[2] as usize as *const u8, length as usize);
                crate::capture::draw_up(s.textures[0].live(), s.vertex_shader, a[3], a[0], a[1], vertices);
            }
            OK
        }
        // No shaders and no software vertex work in this device.
        DEVICE_PROCESS_VERTICES | DEVICE_CREATE_VERTEX_SHADER | DEVICE_CREATE_PIXEL_SHADER => INVALID_CALL,
        DEVICE_SET_VERTEX_SHADER => {
            s.vertex_shader = a[0];
            OK
        }
        DEVICE_GET_VERTEX_SHADER => put(a[0], &[s.vertex_shader]),
        // The read of a shader constant, of a shader declaration or of a shader function.
        DEVICE_GET_VERTEX_SHADER_CONSTANT
        | DEVICE_GET_VERTEX_SHADER_DECLARATION
        | DEVICE_GET_VERTEX_SHADER_FUNCTION
        | DEVICE_GET_PIXEL_SHADER_CONSTANT
        | DEVICE_GET_PIXEL_SHADER_FUNCTION => INVALID_CALL,
        DEVICE_SET_STREAM_SOURCE => {
            // SetStreamSource(stream, buffer, stride)
            if a[0] == 0 {
                s.stream = (Kept::of(a[1]), a[2]);
                #[cfg(feature = "rig")]
                crate::resource::wrap(a[1] as usize);
            }
            OK
        }
        DEVICE_GET_STREAM_SOURCE => {
            let stream = s.stream.0.live();
            resource_add_reference(stream);
            put(a[1], &[stream]);
            put(a[2], &[s.stream.1])
        }
        DEVICE_SET_INDICES => {
            s.indices = (Kept::of(a[0]), a[1]);
            #[cfg(feature = "rig")]
            crate::resource::wrap(a[0] as usize);
            OK
        }
        DEVICE_GET_INDICES => {
            let indices = s.indices.0.live();
            resource_add_reference(indices);
            put(a[0], &[indices]);
            put(a[1], &[s.indices.1])
        }
        DEVICE_GET_PIXEL_SHADER => put(a[0], &[0]),
        _ => return None,
    })
}

/// A device call through the device hook (`device::locked_device_call`) while the link is on:
/// the call of a port or of other code (game code outside the renderer, a game function that
/// another mod changed, a patch). The call gets [`answer`]; a method with no answer is taken
/// and not done (`own_host::take`). Returns [`None`] when the link is off: the call goes on to
/// the device's methods, which answer the same way (`base_call`).
pub unsafe fn route(slot: usize, args: &[u32]) -> Option<u32> {
    use crate::d3d::*;
    if !crate::link_client::link_on() || !crate::own_host::active() || !present() {
        return None;
    }
    if matches!(
        slot * 4,
        DEVICE_TEST_COOPERATIVE_LEVEL
            | DEVICE_PRESENT
            | DEVICE_BEGIN_SCENE
            | DEVICE_END_SCENE
            | DEVICE_CLEAR
            | DEVICE_SET_VIEWPORT
            | DEVICE_SET_RENDER_TARGET
    ) {
        crate::link_client::note_frame_call(slot * 4 == DEVICE_PRESENT);
    }
    if let Some(result) = answer(slot, args) {
        return Some(result);
    }
    // No device is behind the link. The call ends here.
    if !crate::own_host::nothing_to_do(slot, args, crate::device::caller()) {
        crate::own_host::take(slot);
    }
    Some(0)
}

/// A call that came to the device's methods: the link is off, or the recorder is not on the
/// device.
unsafe fn base_call(slot: usize, _this: usize, args: &[u32]) -> u32 {
    answer(slot, args).unwrap_or(OK)
}

macro_rules! methods {
    ($( $slot:literal => $name:ident ( $($a:ident),* ); )*) => {
        $(
            unsafe extern "system" fn $name(this: usize $(, $a: u32)*) -> u32 {
                base_call($slot, this, &[$($a),*])
            }
        )*
        fn method_table() -> [usize; crate::device::SLOTS] {
            [$( $name as *const () as usize ),*]
        }
    };
}

methods! {
    0 => m0(a, b); 1 => m1(); 2 => m2(); 3 => m3(); 4 => m4(); 5 => m5(a); 6 => m6(a); 7 => m7(a); 8 => m8(a); 9 => m9(a);
    10 => m10(a, b, c); 11 => m11(a, b, c); 12 => m12(a); 13 => m13(a, b); 14 => m14(a); 15 => m15(a, b, c, d);
    16 => m16(a, b, c); 17 => m17(a); 18 => m18(a, b); 19 => m19(a);
    20 => m20(a, b, c, d, e, f, g); 21 => m21(a, b, c, d, e, f, g, h); 22 => m22(a, b, c, d, e, f); 23 => m23(a, b, c, d, e);
    24 => m24(a, b, c, d, e); 25 => m25(a, b, c, d, e, f); 26 => m26(a, b, c, d, e); 27 => m27(a, b, c, d);
    28 => m28(a, b, c, d, e); 29 => m29(a, b);
    30 => m30(a); 31 => m31(a, b); 32 => m32(a); 33 => m33(a); 34 => m34(); 35 => m35(); 36 => m36(a, b, c, d, e, f);
    37 => m37(a, b); 38 => m38(a, b); 39 => m39(a, b);
    40 => m40(a); 41 => m41(a); 42 => m42(a); 43 => m43(a); 44 => m44(a, b); 45 => m45(a, b); 46 => m46(a, b); 47 => m47(a, b);
    48 => m48(a, b); 49 => m49(a, b);
    50 => m50(a, b); 51 => m51(a, b); 52 => m52(); 53 => m53(a); 54 => m54(a); 55 => m55(a); 56 => m56(a); 57 => m57(a, b);
    58 => m58(a); 59 => m59(a);
    60 => m60(a, b); 61 => m61(a, b); 62 => m62(a, b, c); 63 => m63(a, b, c); 64 => m64(a); 65 => m65(a, b, c); 66 => m66(a, b);
    67 => m67(a, b); 68 => m68(a); 69 => m69(a);
    70 => m70(a, b, c); 71 => m71(a, b, c, d, e); 72 => m72(a, b, c, d); 73 => m73(a, b, c, d, e, f, g, h); 74 => m74(a, b, c, d, e);
    75 => m75(a, b, c, d); 76 => m76(a); 77 => m77(a); 78 => m78(a); 79 => m79(a, b, c);
    80 => m80(a, b, c); 81 => m81(a, b, c); 82 => m82(a, b, c); 83 => m83(a, b, c); 84 => m84(a, b, c); 85 => m85(a, b);
    86 => m86(a, b); 87 => m87(a, b); 88 => m88(a); 89 => m89(a);
    90 => m90(a); 91 => m91(a, b, c); 92 => m92(a, b, c); 93 => m93(a, b, c); 94 => m94(a, b, c); 95 => m95(a, b, c); 96 => m96(a);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The accepted formats are the lists of the testing computer, as before the shared table
    /// (A3c), and the helper makes each texture and target of them.
    #[test]
    fn the_accepted_formats_are_the_testing_computers_and_the_helper_makes_them() {
        const DXT: [u32; 5] = [0x3154_5844, 0x3254_5844, 0x3354_5844, 0x3454_5844, 0x3554_5844];
        const TARGET: [u32; 13] = [0x15, 0x16, 0x17, 0x18, 0x19, 0x1c, 0x32, 0x33, 0x3c, 0x3d, 0x3e, 0x3f, 0x40];
        const TEXTURE_ONLY: [u32; 3] = [0x1a, 0x1e, 0x34];
        const DEPTH: [u32; 3] = [75, 77, 80];
        let probed = (0..=0x100u32).chain(DXT).chain([crate::d3d::D3DFMT_BC7]);
        for format in probed {
            assert_eq!(accepted(2, format), DEPTH.contains(&format), "depth {format:#x}");
            assert_eq!(accepted(1, format), TARGET.contains(&format), "target {format:#x}");
            let texture = TARGET.contains(&format) || TEXTURE_ONLY.contains(&format) || DXT.contains(&format);
            assert_eq!(accepted(0, format), texture, "texture {format:#x}");
            if accepted(0, format) || accepted(1, format) {
                let row = crate::texture_formats::format(format).unwrap();
                assert_ne!(row.made, crate::texture_formats::Made::No, "{format:#x}");
            }
        }
    }

    /// A restart has its own ring and its own log; the first start keeps the names of before.
    #[test]
    fn a_restart_names_its_ring_and_its_log() {
        assert_eq!(ring_name(4242, 0), "nirender-4242");
        assert_eq!(ring_name(4242, 2), "nirender-4242-2");
        let log = r"D:\Game\nirender-host.log";
        assert_eq!(restart_log_name(log, 0), log);
        assert_eq!(restart_log_name(log, 1), r"D:\Game\nirender-host-restart1.log");
        assert_eq!(restart_log_name(r"D:\Game\host", 3), r"D:\Game\host-restart3");
    }

    /// The log lines name the host program by the file that the plugin starts: numidium.exe in
    /// the game, nirender-host.exe in the harness.
    #[test]
    fn the_host_program_is_named_by_its_file() {
        assert_eq!(file_name_of(r"D:\Games\Morrowind\numidium.exe"), "numidium.exe");
        assert_eq!(file_name_of("C:/results/run/nirender-host.exe"), "nirender-host.exe");
        assert_eq!(file_name_of("nirender-host.exe"), "nirender-host.exe");
    }

    /// The box names the minidump of the helper that failed only when that helper wrote it
    /// (W869): no file, or a file older than the helper's start (an earlier session's), is none.
    #[test]
    fn the_dump_of_a_helper_is_one_written_after_its_start() {
        let folder = std::env::temp_dir().join(format!("nirender-w869-dump-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("nirender-host.log").to_string_lossy().into_owned();
        let second_log = folder.join("nirender-host-restart2.log").to_string_lossy().into_owned();
        let now = std::time::SystemTime::now();

        assert_eq!(dump_of_helper("numidium.exe", &log, now), None, "no file");

        let dump = folder.join("numidium.dmp");
        std::fs::write(&dump, b"MDMP").unwrap();
        let written = std::fs::metadata(&dump).unwrap().modified().unwrap();
        let later = written + std::time::Duration::from_secs(1);
        assert_eq!(
            dump_of_helper("numidium.exe", &log, later),
            None,
            "a file of before the start"
        );
        assert_eq!(dump_of_helper("numidium.exe", &log, written).as_deref(), Some("numidium.dmp"));
        assert_eq!(
            dump_of_helper("numidium.exe", &second_log, written),
            None,
            "the dump of another helper"
        );

        let second = folder.join("numidium-restart2.dmp");
        std::fs::write(&second, b"MDMP").unwrap();
        let second_written = std::fs::metadata(&second).unwrap().modified().unwrap();
        assert_eq!(
            dump_of_helper("numidium.exe", &second_log, second_written).as_deref(),
            Some("numidium-restart2.dmp")
        );

        std::fs::remove_file(&dump).unwrap();
        std::fs::remove_file(&second).unwrap();
        std::fs::remove_dir(&folder).unwrap();
    }
}
