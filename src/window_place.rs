//! The placement of the game's window on the monitor of its adapter, without a border: over the
//! whole monitor for a fullscreen game (`own_device`'s `place`), and at the game's window size
//! for MGE XE's borderless window (`nirender_place_borderless`, W732). The two calls are the
//! style (WS_POPUP | WS_VISIBLE) and one `SetWindowPos`; then the window's rectangle and its
//! monitor are read back and logged in one line, with the results and the Windows errors of the
//! two calls (W730: a start whose window seemed to stay on the primary monitor had no line that
//! showed where the window was).
//!
//! The calls send the window's messages at once (WM_STYLECHANGED, WM_WINDOWPOSCHANGED, WM_SIZE,
//! WM_MOVE): a caller calls [`place`] outside the device state's guard.
//!
//! Two more logs show what happens after the placement (W730: a start by hand put the window on
//! the primary monitor; a start by the harness did not):
//! - Once, at the first placement: the process's start information (`GetStartupInfoW`). Windows
//!   gives its `wShowWindow` to the process's first `ShowWindow`, and a process that the taskbar
//!   or a jump list starts gets the handle of that taskbar's monitor in `hStdOutput` (Windows 8
//!   and later; the STARTUPINFOW page of the Windows documentation).
//! - From the first frame after each placement ([`check_frame`], at MWSE's FRAME_STARTED): the
//!   window's rectangle, its monitor and the foreground window, at the first frame and at each
//!   change, for at most [`WATCH_MS`] ms and [`WATCH_LINES`] lines.
//! - At each move of the placed window by another caller than the placement ([`note_window_pos`],
//!   from the plugin's window procedure on the game's top window): the old and the new
//!   rectangle, the sender, the cursor and its monitor, the foreground window, and the return
//!   addresses on the stack, for at most [`MOVES_MS`] ms and [`MOVES_LINES`] lines (W730: in a
//!   start by hand the window went to 0, 0 of the primary monitor before the first frame).
//!
//! A fullscreen window stays at its target ([`keep_at_target`]): in a start from Mod Organizer,
//! a show request of another program (SWP_ASYNCWINDOWPOS, with only system code on the game's
//! stack) moved it to 0, 0 of the cursor's monitor.
//!
//! The placement line and the lines of the moves also give the window's placement (its show
//! state and the rectangle of its normal state, where a restore puts it) and the time of day in
//! UTC: the helper's window lines have the same clock (W730: which program moves the window,
//! and when).

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

#[link(name = "user32")]
extern "system" {
    fn SetWindowLongA(window: usize, index: i32, value: u32) -> u32;
    fn SetWindowPos(window: usize, after: usize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn GetWindowRect(window: usize, rect: *mut i32) -> i32;
    fn MonitorFromWindow(window: usize, flags: u32) -> usize;
    fn GetForegroundWindow() -> usize;
    fn GetMonitorInfoA(monitor: usize, info: *mut u8) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn MonitorFromPoint(point: Point, flags: u32) -> usize;
    fn InSendMessageEx(reserved: usize) -> u32;
    fn IsIconic(window: usize) -> i32;
    fn GetWindowPlacement(window: usize, placement: *mut WindowPlacement) -> i32;
}

extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
    fn GetStartupInfoW(info: *mut StartupInfo);
    fn GetTickCount() -> u32;
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
}

/// POINT.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

/// WINDOWPOS, the lParam of WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED.
#[repr(C)]
struct WindowPos {
    window: usize,
    after: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
}

/// WINDOWPLACEMENT: the show state of a window, and its rectangle in the normal state
/// (`normal`, in workspace coordinates: the monitor's work area, the same as the screen's when
/// no taskbar is on the left or the top). A restore of the window goes back to `normal`.
#[repr(C)]
#[derive(Default)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    show: u32,
    min_position: Point,
    max_position: Point,
    normal: [i32; 4],
}

/// STARTUPINFOW, with its pointers and handles as `usize`.
#[repr(C)]
#[derive(Default)]
struct StartupInfo {
    size: u32,
    reserved: usize,
    desktop: usize,
    title: usize,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    columns: u32,
    rows: u32,
    fill: u32,
    flags: u32,
    show_window: u16,
    reserved_size: u16,
    reserved_data: usize,
    input: usize,
    output: usize,
    error: usize,
}

/// The process's start information is logged once.
static STARTUP_LOGGED: AtomicBool = AtomicBool::new(false);

/// How long, and for how many lines, the frames check the placed window.
pub const WATCH_MS: u32 = 120_000;
pub const WATCH_LINES: u32 = 6;

/// The last placement, which the frames check ([`check_frame`]).
struct Watch {
    window: usize,
    rect: [i32; 4],
    monitor: usize,
    what: &'static str,
    placed_at: u32,
    frames: u32,
    lines: u32,
    last: Option<Seen>,
}

/// What a frame sees of the placed window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Seen {
    placed: bool,
    foreground: bool,
}

static WATCHING: AtomicBool = AtomicBool::new(false);
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// How long, and for how many lines, the window procedure logs the moves of the placed window
/// ([`note_window_pos`]).
pub const MOVES_MS: u32 = 300_000;
pub const MOVES_LINES: u32 = 12;
/// The most return addresses in a line of a move's callers.
const MOST_CALLERS: usize = 16;
/// How far up the stack the scan for return addresses reads.
const STACK_SCAN_BYTES: usize = 16 * 1024;

/// The last placement, whose moves the window procedure logs.
struct Moves {
    window: usize,
    what: &'static str,
    placed_at: u32,
    lines: u32,
    /// The window's rectangle at the last WM_WINDOWPOSCHANGED, or at the placement.
    last: [i32; 4],
}

static MOVES_WATCHED: AtomicBool = AtomicBool::new(false);
static MOVES: Mutex<Option<Moves>> = Mutex::new(None);
/// The plugin's own placement runs: its moves are not logged as moves, and not kept.
static PLACING: AtomicBool = AtomicBool::new(false);

/// The fullscreen window that the window procedure keeps at its target ([`keep_at_target`]), 0
/// for none, the target (left, top, right, bottom), and the handle of the target's monitor.
static KEPT_WINDOW: AtomicUsize = AtomicUsize::new(0);
static KEPT_RECT: [AtomicI32; 4] = [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0)];
static KEPT_MONITOR: AtomicUsize = AtomicUsize::new(0);
/// The keeps so far; the first [`KEEP_LINES`] get a line.
static KEEPS_LOGGED: AtomicU32 = AtomicU32::new(0);
pub const KEEP_LINES: u32 = 20;
/// The place of a minimised window.
const MINIMISED_PLACE: i32 = -32000;

const WM_WINDOWPOSCHANGING: u32 = 0x0046;
const WM_WINDOWPOSCHANGED: u32 = 0x0047;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_SHOWWINDOW: u32 = 0x0040;
/// The request came from SetWindowPos of another thread or process with this flag. Windows
/// runs it on the window's own thread when that thread reads its messages, so
/// `InSendMessageEx` gives 0 for it, as for a call of this thread.
const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
const MEM_COMMIT: u32 = 0x1000;
/// PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY.
const PAGE_EXECUTABLE: u32 = 0x10 | 0x20 | 0x40 | 0x80;
const PAGE_GUARD: u32 = 0x100;

const GWL_STYLE: i32 = -16;
/// WS_POPUP | WS_VISIBLE.
const POPUP_VISIBLE: u32 = 0x8000_0000 | 0x1000_0000;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_NOCOPYBITS: u32 = 0x0100;
const MONITOR_DEFAULTTONULL: u32 = 0;

/// The flags of a fullscreen window's move: the z-order and the activation stay as they are
/// (the probe of W730: the window stays on its monitor; a game that is not the foreground
/// window waits for it, which no flag here changes).
pub const COVER_FLAGS: u32 = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
/// The flags of the borderless window's move, as MGE XE's `setupBorderlessWindow` had them,
/// with SWP_FRAMECHANGED for the new style.
pub const BORDERLESS_FLAGS: u32 = SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_NOZORDER | SWP_FRAMECHANGED;

/// The rectangle (left, top, right, bottom) of a borderless window of `size` on a monitor:
/// MGE XE's rule, inside the monitor in place of the primary's `SM_CXSCREEN`. An alignment of 0
/// puts the window at the monitor's left (top) edge, 1 at its middle, 2 at its right (bottom)
/// edge; a window larger than the monitor starts at its edge.
pub fn borderless_rect(monitor: [i32; 4], size: [u32; 2], align: [i32; 2]) -> [i32; 4] {
    let [left, top, right, bottom] = monitor;
    let [width, height] = [size[0] as i32, size[1] as i32];
    let x = left + (align[0] * (right - left - width) / 2).max(0);
    let y = top + (align[1] * (bottom - top - height) / 2).max(0);
    [x, y, x + width, y + height]
}

/// Whether a window is where it was put: its rectangle is the target, and it is on the target's
/// monitor.
pub fn placed(target: [i32; 4], target_monitor: usize, rect: [i32; 4], monitor: usize) -> bool {
    rect == target && monitor == target_monitor
}

/// The event of a frame that the check logs, or `None` for a frame with no change: the first
/// frame, a move off the target or back, or a change of the foreground window.
fn frame_event(last: Option<Seen>, now: Seen) -> Option<&'static str> {
    let Some(last) = last else {
        return Some("the first frame");
    };
    match (last.placed, now.placed, last.foreground, now.foreground) {
        (true, false, ..) => Some("MOVED"),
        (false, true, ..) => Some("back at the target"),
        (.., false, true) => Some("the game took the foreground"),
        (.., true, false) => Some("the game lost the foreground"),
        _ => None,
    }
}

/// The monitor rectangle (left, top, right, bottom) of `handle`, when it is a monitor's handle.
unsafe fn monitor_rect(handle: usize) -> Option<[i32; 4]> {
    // MONITORINFO: its size at 0, the monitor's rectangle at 4, the work area at 20, the flags
    // at 36; 40 bytes in all.
    let mut info = [0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    if handle == 0 || GetMonitorInfoA(handle, info.as_mut_ptr()) == 0 {
        return None;
    }
    let int = |at: usize| i32::from_le_bytes([info[at], info[at + 1], info[at + 2], info[at + 3]]);
    Some([int(4), int(8), int(12), int(16)])
}

/// Logs the process's start information, once.
unsafe fn log_startup_info() {
    if STARTUP_LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut info = StartupInfo {
        size: core::mem::size_of::<StartupInfo>() as u32,
        ..StartupInfo::default()
    };
    GetStartupInfoW(&mut info);
    let output = match monitor_rect(info.output) {
        Some([left, top, right, bottom]) => format!("a monitor at {left}, {top} to {right}, {bottom}"),
        None => "not a monitor".to_owned(),
    };
    crate::log!(
        "own device: the start information of the process: flags {:#x}, show {}, position {}, {}, size {} x {}, standard output {:#x} ({output})",
        info.flags,
        info.show_window,
        info.x,
        info.y,
        info.width,
        info.height,
        info.output,
    );
}

/// Notes the placement for the frames' check, in place of the one before.
fn watch(window: usize, rect: [i32; 4], monitor: usize, what: &'static str, now_ms: u32) {
    if let Ok(mut last) = WATCH.lock() {
        *last = Some(Watch {
            window,
            rect,
            monitor,
            what,
            placed_at: now_ms,
            frames: 0,
            lines: 0,
            last: None,
        });
        WATCHING.store(true, Ordering::Relaxed);
    }
}

/// The frame's check of the last placement: one line at the first frame and at each change (a
/// move off the target or back, a change of the foreground window), until [`WATCH_MS`] ms
/// after the placement or [`WATCH_LINES`] lines.
///
/// # Safety
///
/// Calls the Win32 functions of the window; on the main thread (MWSE's FRAME_STARTED).
pub unsafe fn check_frame() {
    if !WATCHING.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut guard) = WATCH.lock() else {
        return;
    };
    let Some(watch) = guard.as_mut() else {
        return;
    };
    watch.frames += 1;
    let elapsed = GetTickCount().wrapping_sub(watch.placed_at);

    let mut now = [0i32; 4];
    let read = GetWindowRect(watch.window, now.as_mut_ptr()) != 0;
    let now_monitor = MonitorFromWindow(watch.window, MONITOR_DEFAULTTONULL);
    let seen = Seen {
        placed: read && placed(watch.rect, watch.monitor, now, now_monitor),
        foreground: GetForegroundWindow() == watch.window,
    };
    if let Some(event) = frame_event(watch.last, seen) {
        watch.lines += 1;
        crate::log!(
            "own device: {} window, frame {} ({elapsed} ms after its placement): {event}; it is {} x {} at {}, {}, monitor {now_monitor:#x}, {}; the foreground window is {}",
            watch.what,
            watch.frames,
            now[2] - now[0],
            now[3] - now[1],
            now[0],
            now[1],
            if seen.placed { "at the target" } else { "NOT at the target" },
            if seen.foreground { "the game's" } else { "another window" },
        );
    }
    watch.last = Some(seen);

    if elapsed >= WATCH_MS || watch.lines >= WATCH_LINES {
        crate::log!(
            "own device: {} window: the frames' check ends at frame {}",
            watch.what,
            watch.frames
        );
        *guard = None;
        WATCHING.store(false, Ordering::Relaxed);
    }
}

/// The rectangle that a WINDOWPOS asks for, from the window's `current` rectangle: SWP_NOMOVE
/// keeps the place and SWP_NOSIZE keeps the size.
fn requested_rect(current: [i32; 4], pos: [i32; 4], flags: u32) -> [i32; 4] {
    let [x, y] = if flags & SWP_NOMOVE != 0 {
        [current[0], current[1]]
    } else {
        [pos[0], pos[1]]
    };
    let [width, height] = if flags & SWP_NOSIZE != 0 {
        [current[2] - current[0], current[3] - current[1]]
    } else {
        [pos[2], pos[3]]
    };
    [x, y, x + width, y + height]
}

/// Whether the 6 bytes before an address end with a call: a `call rel32` (E8), or a `call` of
/// the group FF /2 with a ModRM of 1, 2 or 5 bytes in all (a register, a register with an 8-bit
/// offset, an address or a register with a 32-bit offset). The stack scan keeps such addresses
/// as return addresses.
fn follows_a_call(before: [u8; 6]) -> bool {
    let call_group = |opcode: u8, modrm: u8| opcode == 0xFF && modrm & 0x38 == 0x10;
    before[1] == 0xE8
        || call_group(before[4], before[5])
        || call_group(before[3], before[4])
        || call_group(before[0], before[1])
}

/// Whether the page of `address` is committed code that can be read.
unsafe fn readable_code(address: usize) -> bool {
    matches!(
        crate::overlay::page_state(address),
        Some((state, protect)) if state == MEM_COMMIT && protect & PAGE_EXECUTABLE != 0 && protect & PAGE_GUARD == 0
    )
}

/// The return addresses on the current stack, the nearest first, as `module+offset`: the
/// values that point into code of a module just after a call ([`follows_a_call`]). A scan of
/// the stack and not a walk of its frames, as a release build of the plugin keeps no frame
/// pointers; so a line can hold an old address that a returned call left there. The plugin's
/// own addresses are left out.
unsafe fn callers() -> Vec<String> {
    let mut low = 0usize;
    let mut high = 0usize;
    GetCurrentThreadStackLimits(&mut low, &mut high);
    let here = &low as *const usize as usize;
    if here < low || here >= high {
        return Vec::new();
    }
    let own = crate::census::module_base_of(callers as *const () as usize);
    let end = high.min(here + STACK_SCAN_BYTES);

    let mut found = Vec::new();
    let mut slot = here & !(core::mem::size_of::<usize>() - 1);
    while slot + core::mem::size_of::<usize>() <= end && found.len() < MOST_CALLERS {
        let value = (slot as *const usize).read();
        slot += core::mem::size_of::<usize>();
        let module = crate::census::module_base_of(value);
        if module == 0 || module == own || value < module + 6 {
            continue;
        }
        if !readable_code(value - 6) || !readable_code(value - 1) {
            continue;
        }
        let before = ((value - 6) as *const [u8; 6]).read_unaligned();
        if follows_a_call(before) {
            found.push(crate::crash::place(value));
        }
    }
    found
}

/// "W x H at L, T" for a rectangle (left, top, right, bottom).
fn size_and_place(rect: [i32; 4]) -> String {
    format!("{} x {} at {}, {}", rect[2] - rect[0], rect[3] - rect[1], rect[0], rect[1])
}

/// The window placement of `window` for a log line: its show state, the placement's flags and
/// the rectangle of its normal state ([`WindowPlacement`]).
unsafe fn placement(window: usize) -> String {
    let mut placement = WindowPlacement {
        length: core::mem::size_of::<WindowPlacement>() as u32,
        ..Default::default()
    };
    if GetWindowPlacement(window, &mut placement) == 0 {
        return "placement: not read".to_owned();
    }
    placement_text(placement.show, placement.flags, placement.normal)
}

/// "placement: show N, flags 0xF, normal W x H at L, T".
fn placement_text(show: u32, flags: u32, normal: [i32; 4]) -> String {
    format!("placement: show {show}, flags {flags:#x}, normal {}", size_and_place(normal))
}

/// The sender of a WM_WINDOWPOS* message for a log line, from the result of `InSendMessageEx`
/// and the message's flags.
fn sender(sent: u32, flags: u32) -> String {
    if sent != 0 {
        format!("sent by another thread (InSendMessageEx {sent:#x})")
    } else if flags & SWP_ASYNCWINDOWPOS != 0 {
        "an asynchronous request (SWP_ASYNCWINDOWPOS) of another thread or process, run on this thread".to_owned()
    } else {
        "sent by this thread".to_owned()
    }
}

/// The facts of a window message of `window` with `flags` for a log line: the sender
/// ([`sender`]), the cursor and its monitor, the foreground window, the window's placement
/// ([`placement`]) and the time of day in UTC (`log::utc_time`). True with the text when
/// the message runs on this thread with no send of another thread (a call of this thread, or an
/// asynchronous request): then the stack shows where this thread was.
unsafe fn circumstances(window: usize, flags: u32) -> (String, bool) {
    let sent = InSendMessageEx(0);
    let mut cursor = Point::default();
    let cursor_read = GetCursorPos(&mut cursor) != 0;
    let cursor_monitor = if cursor_read {
        MonitorFromPoint(cursor, MONITOR_DEFAULTTONULL)
    } else {
        0
    };
    let text = format!(
        "{}; the cursor at {}, {}, monitor {cursor_monitor:#x}; the foreground window is {}; {}; at {}",
        sender(sent, flags),
        cursor.x,
        cursor.y,
        if GetForegroundWindow() == window {
            "the game's"
        } else {
            "another window"
        },
        placement(window),
        crate::log::utc_time(),
    );
    (text, sent == 0)
}

/// Whether the fullscreen window keeps its target in place of a requested rectangle: a request
/// that changes the window's rectangle to another than the target. A minimised window, and its
/// minimise (the place -32000, -32000), stay as Windows asks.
fn keeps_target(current: [i32; 4], requested: [i32; 4], target: [i32; 4], minimised: bool) -> bool {
    let minimises = requested[0] == MINIMISED_PLACE && requested[1] == MINIMISED_PLACE;
    !minimised && !minimises && requested != current && requested != target
}

/// Whether the target's monitor still has the target's rectangle (`None`: the monitor is gone).
/// When it was unplugged, or its place or resolution changed, Windows moves the window to fit,
/// and the keep ends: the target would be off the desktop or on another place of it.
fn monitor_still_target(monitor: Option<[i32; 4]>, target: [i32; 4]) -> bool {
    monitor == Some(target)
}

/// The window procedure's keep of a fullscreen window at its target (W730): a
/// WM_WINDOWPOSCHANGING that would move or size the window off the target gets the target's
/// place and size, and the rest of the request (its show and z-order parts) stays. A Direct3D 8
/// fullscreen device kept its window on its adapter's monitor in the same way; without the keep,
/// a show request of another program in a start from Mod Organizer put the window at 0, 0 of the
/// cursor's monitor. One line for each keep, with the facts of the request, at most
/// [`KEEP_LINES`] lines.
///
/// # Safety
///
/// `message` and `lparam` are those of the window procedure of `window`, on its thread. True when
/// the request was changed to the target.
pub unsafe fn keep_at_target(window: usize, message: u32, lparam: isize) -> bool {
    if message != WM_WINDOWPOSCHANGING
        || lparam == 0
        || PLACING.load(Ordering::Relaxed)
        || KEPT_WINDOW.load(Ordering::Relaxed) != window
    {
        return false;
    }
    let mut current = [0i32; 4];
    if GetWindowRect(window, current.as_mut_ptr()) == 0 {
        return false;
    }
    let target = KEPT_RECT.each_ref().map(|side| side.load(Ordering::Relaxed));
    let pos = &mut *(lparam as *mut WindowPos);
    let requested = requested_rect(current, [pos.x, pos.y, pos.width, pos.height], pos.flags);
    if !keeps_target(current, requested, target, IsIconic(window) != 0) {
        return false;
    }
    let monitor = monitor_rect(KEPT_MONITOR.load(Ordering::Relaxed));
    if !monitor_still_target(monitor, target) {
        stop_keeping();
        let now = monitor.map_or_else(|| "gone".to_owned(), size_and_place);
        crate::log!("own device: fullscreen window: its monitor changed (now {now}); the keep ends");
        return false;
    }
    let asked_flags = pos.flags;
    pos.x = target[0];
    pos.y = target[1];
    pos.width = target[2] - target[0];
    pos.height = target[3] - target[1];
    pos.flags &= !(SWP_NOMOVE | SWP_NOSIZE);

    let logged = KEEPS_LOGGED.fetch_add(1, Ordering::Relaxed);
    if logged < KEEP_LINES {
        let (facts, this_thread) = circumstances(window, asked_flags);
        crate::log!(
            "own device: fullscreen window kept at the target: a WM_WINDOWPOSCHANGING asked for {} (flags {asked_flags:#x}) and gets {}; {facts}",
            size_and_place(requested),
            size_and_place(target),
        );
        if this_thread {
            crate::log!("  return addresses on the stack, the nearest first: {}", callers().join(", "));
        }
    } else if logged == KEEP_LINES {
        crate::log!("own device: fullscreen window kept at the target: the next keeps are not logged");
    }
    true
}

/// Whether a request that leaves the window's rectangle as it is still names a place, a size or a
/// show: one without SWP_NOMOVE, without SWP_NOSIZE, or with SWP_SHOWWINDOW. A change of the
/// z-order alone (both NOMOVE and NOSIZE, no show), which every activation sends, does not.
fn names_a_place(flags: u32) -> bool {
    flags & SWP_SHOWWINDOW != 0 || flags & (SWP_NOMOVE | SWP_NOSIZE) != SWP_NOMOVE | SWP_NOSIZE
}

/// The window procedure keeps `window`, a fullscreen window, at `rect`, the rectangle of the
/// monitor `monitor` ([`keep_at_target`]).
pub fn keep_fullscreen(window: usize, rect: [i32; 4], monitor: usize) {
    for (side, value) in KEPT_RECT.iter().zip(rect) {
        side.store(value, Ordering::Relaxed);
    }
    KEPT_MONITOR.store(monitor, Ordering::Relaxed);
    KEPT_WINDOW.store(window, Ordering::Relaxed);
}

/// No window is kept: the game is not fullscreen.
pub fn stop_keeping() {
    KEPT_WINDOW.store(0, Ordering::Relaxed);
}

/// A note of the window procedure on the game's top window (`resolution`), for a
/// WM_WINDOWPOSCHANGING or WM_WINDOWPOSCHANGED that changes the place or the size of the placed
/// window: one line with the old and the new rectangle, the flags, the sender, the cursor and its
/// monitor, and the foreground window; for a change that runs on this thread with no send of
/// another thread (a call of this thread, or an asynchronous request of another thread or
/// process), a second line with the return addresses on the stack (a scan for addresses just
/// after a call). A
/// WM_WINDOWPOSCHANGING that asks for the window's current place gets a line too when it names a
/// place, a size or a show (no SWP_NOMOVE, no SWP_NOSIZE, or SWP_SHOWWINDOW): a request of
/// another program that the keep has nothing to change in shows so. A request that the keep
/// changed (`kept`) has the keep's line.
/// Nothing for the plugin's own placement, and nothing after [`MOVES_MS`] ms or [`MOVES_LINES`]
/// lines.
///
/// # Safety
///
/// `message` and `lparam` are those of the window procedure of `window`, on its thread.
pub unsafe fn note_window_pos(window: usize, message: u32, lparam: isize, kept: bool) {
    if !MOVES_WATCHED.load(Ordering::Relaxed)
        || PLACING.load(Ordering::Relaxed)
        || (message != WM_WINDOWPOSCHANGING && message != WM_WINDOWPOSCHANGED)
        || lparam == 0
        || kept
    {
        return;
    }
    // The procedure can run inside a call that holds the lock: no wait.
    let Ok(mut guard) = MOVES.try_lock() else {
        return;
    };
    let Some(moves) = guard.as_mut().filter(|moves| moves.window == window) else {
        return;
    };
    let elapsed = GetTickCount().wrapping_sub(moves.placed_at);
    if elapsed >= MOVES_MS || moves.lines >= MOVES_LINES {
        crate::log!("own device: {} window: the moves' log ends", moves.what);
        *guard = None;
        MOVES_WATCHED.store(false, Ordering::Relaxed);
        return;
    }

    let mut current = [0i32; 4];
    if GetWindowRect(window, current.as_mut_ptr()) == 0 {
        return;
    }
    let pos = &*(lparam as *const WindowPos);
    let (name, from, to) = if message == WM_WINDOWPOSCHANGING {
        let to = requested_rect(current, [pos.x, pos.y, pos.width, pos.height], pos.flags);
        ("WM_WINDOWPOSCHANGING", current, to)
    } else {
        let from = moves.last;
        moves.last = current;
        ("WM_WINDOWPOSCHANGED", from, current)
    };
    let same_place = from == to;
    if same_place && !(message == WM_WINDOWPOSCHANGING && names_a_place(pos.flags)) {
        return;
    }
    moves.lines += 1;

    let change = if same_place {
        format!("a request for its current place, {}", size_and_place(to))
    } else {
        format!("from {} to {}", size_and_place(from), size_and_place(to))
    };
    let (facts, this_thread) = circumstances(window, pos.flags);
    crate::log!(
        "own device: {} window, {name} ({elapsed} ms after its placement): {change}, flags {:#x}; {facts}",
        moves.what,
        pos.flags,
    );
    if message == WM_WINDOWPOSCHANGING && this_thread {
        crate::log!("  return addresses on the stack, the nearest first: {}", callers().join(", "));
    }
}

/// Notes the placement for the window procedure's log of its moves, in place of the one before.
fn watch_moves(window: usize, what: &'static str, now_ms: u32, rect: [i32; 4]) {
    if let Ok(mut last) = MOVES.lock() {
        *last = Some(Moves {
            window,
            what,
            placed_at: now_ms,
            lines: 0,
            last: rect,
        });
        MOVES_WATCHED.store(true, Ordering::Relaxed);
    }
}

/// Puts `window` (a top window) at `rect`, without a border, and logs where it is after the
/// move: "placed", or "NOT PLACED" with the rectangle and the monitor that Windows gives. `what`
/// names the case in the line, and `monitor` is the target monitor's handle. No retry. True
/// when the window is placed. The frames then check the placement ([`check_frame`]).
///
/// # Safety
///
/// Calls the Win32 functions of the window; on the window's own thread, outside the device
/// state's guard (the calls send the window's messages at once).
pub unsafe fn place(window: usize, rect: [i32; 4], flags: u32, monitor: usize, what: &'static str) -> bool {
    log_startup_info();
    let [left, top, right, bottom] = rect;
    // The window procedure logs no move of the plugin's own placement.
    PLACING.store(true, Ordering::Relaxed);
    // SetWindowLongA gives the old style, which can be 0 without a fault: the error tells.
    SetLastError(0);
    let previous_style = SetWindowLongA(window, GWL_STYLE, POPUP_VISIBLE);
    let style_error = GetLastError();
    SetLastError(0);
    let moved = SetWindowPos(window, 0, left, top, right - left, bottom - top, flags);
    let move_error = GetLastError();
    PLACING.store(false, Ordering::Relaxed);

    let mut now = [0i32; 4];
    let read = GetWindowRect(window, now.as_mut_ptr()) != 0;
    let now_monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONULL);
    let done = read && placed(rect, monitor, now, now_monitor);
    crate::log!(
        "own device: {what}: {} (target {} x {} at {left}, {top}, monitor {monitor:#x}); the window is {} x {} at {}, {}, monitor {now_monitor:#x}; the style call gave {previous_style:#x} (error {style_error}), the move gave {moved} (error {move_error}); {}; at {}",
        if done { "placed" } else { "NOT PLACED" },
        right - left,
        bottom - top,
        now[2] - now[0],
        now[3] - now[1],
        now[0],
        now[1],
        placement(window),
        crate::log::utc_time(),
    );
    let now_ms = GetTickCount();
    watch(window, rect, monitor, what, now_ms);
    watch_moves(window, what, now_ms, now);
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    // The two monitors of the owner's computer: the primary, and a second one on its left.
    const PRIMARY: [i32; 4] = [0, 0, 3840, 2160];
    const LEFT: [i32; 4] = [-3840, 0, 0, 2160];

    #[test]
    fn a_borderless_window_takes_its_place_inside_the_chosen_monitor() {
        // Alignment 0: the monitor's top left corner.
        assert_eq!(borderless_rect(LEFT, [1920, 1080], [0, 0]), [-3840, 0, -1920, 1080]);
        // Alignment 1: the middle of the monitor.
        assert_eq!(borderless_rect(LEFT, [1920, 1080], [1, 1]), [-2880, 540, -960, 1620]);
        // Alignment 2: the right and bottom edges.
        assert_eq!(borderless_rect(LEFT, [1920, 1080], [2, 2]), [-1920, 1080, 0, 2160]);
        // The primary keeps MGE XE's old result.
        assert_eq!(borderless_rect(PRIMARY, [1920, 1080], [1, 1]), [960, 540, 2880, 1620]);
    }

    #[test]
    fn a_borderless_window_of_the_monitors_size_or_larger_starts_at_its_edge() {
        assert_eq!(borderless_rect(LEFT, [3840, 2160], [1, 1]), LEFT);
        assert_eq!(borderless_rect(LEFT, [4000, 2400], [2, 2]), [-3840, 0, 160, 2400]);
    }

    #[test]
    fn a_window_is_placed_only_at_the_target_on_the_target_monitor() {
        assert!(placed(LEFT, 2, LEFT, 2));
        assert!(!placed(LEFT, 2, PRIMARY, 2));
        assert!(!placed(LEFT, 2, LEFT, 1));
    }

    const PLACED_BEHIND: Seen = Seen {
        placed: true,
        foreground: false,
    };
    const PLACED_IN_FRONT: Seen = Seen {
        placed: true,
        foreground: true,
    };
    const MOVED_IN_FRONT: Seen = Seen {
        placed: false,
        foreground: true,
    };

    #[test]
    fn the_frames_check_logs_the_first_frame_and_each_change() {
        assert_eq!(frame_event(None, PLACED_BEHIND), Some("the first frame"));
        assert_eq!(frame_event(Some(PLACED_BEHIND), PLACED_BEHIND), None);
        assert_eq!(
            frame_event(Some(PLACED_BEHIND), PLACED_IN_FRONT),
            Some("the game took the foreground")
        );
        assert_eq!(
            frame_event(Some(PLACED_IN_FRONT), PLACED_BEHIND),
            Some("the game lost the foreground")
        );
        assert_eq!(frame_event(Some(PLACED_IN_FRONT), MOVED_IN_FRONT), Some("MOVED"));
        assert_eq!(frame_event(Some(MOVED_IN_FRONT), PLACED_IN_FRONT), Some("back at the target"));
    }

    #[test]
    fn a_move_and_a_foreground_change_in_one_frame_give_the_move() {
        assert_eq!(frame_event(Some(PLACED_BEHIND), MOVED_IN_FRONT), Some("MOVED"));
    }

    #[test]
    fn a_move_asks_for_its_place_and_size_unless_its_flags_keep_them() {
        let current = [-3840, 0, 0, 2160];
        let pos = [0, 0, 3840, 2160];
        assert_eq!(requested_rect(current, pos, 0), [0, 0, 3840, 2160]);
        assert_eq!(requested_rect(current, pos, SWP_NOMOVE), current);
        assert_eq!(
            requested_rect(current, [0, 0, 1920, 1080], SWP_NOMOVE),
            [-3840, 0, -1920, 1080]
        );
        assert_eq!(requested_rect(current, pos, SWP_NOSIZE), [0, 0, 3840, 2160]);
        assert_eq!(requested_rect(current, pos, SWP_NOMOVE | SWP_NOSIZE), current);
    }

    #[test]
    fn a_fullscreen_window_keeps_its_target_against_a_move_or_a_size() {
        let target = LEFT;
        // Start 5 of W730: a move to 0, 0 of the primary.
        assert!(keeps_target(target, PRIMARY, target, false));
        // A new size on the target's monitor.
        assert!(keeps_target(target, [-3840, 0, -1920, 1080], target, false));
        // A request that keeps the rectangle, or asks for the target, is left as it is.
        assert!(!keeps_target(target, target, target, false));
        assert!(!keeps_target(PRIMARY, target, target, false));
    }

    #[test]
    fn the_keep_ends_when_the_monitor_is_gone_or_has_another_rectangle() {
        assert!(monitor_still_target(Some(LEFT), LEFT));
        // Unplugged.
        assert!(!monitor_still_target(None, LEFT));
        // Another resolution, or another place on the desktop.
        assert!(!monitor_still_target(Some([-2560, 0, 0, 1440]), LEFT));
        assert!(!monitor_still_target(Some([3840, 0, 7680, 2160]), LEFT));
    }

    #[test]
    fn the_placement_text_has_the_show_state_the_flags_and_the_normal_rectangle() {
        assert_eq!(
            placement_text(1, 0, [0, 0, 3840, 2160]),
            "placement: show 1, flags 0x0, normal 3840 x 2160 at 0, 0"
        );
        assert_eq!(
            placement_text(3, 2, [-3840, 0, 0, 2160]),
            "placement: show 3, flags 0x2, normal 3840 x 2160 at -3840, 0"
        );
    }

    #[test]
    fn a_request_for_the_current_place_is_logged_when_it_names_a_place_or_a_show() {
        // Start 5 of W730: 0xc061, SWP_NOSIZE with a place and a show.
        assert!(names_a_place(0xc061));
        assert!(names_a_place(SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW));
        assert!(names_a_place(SWP_NOSIZE));
        assert!(names_a_place(0));
        // A change of the z-order alone, as an activation sends it.
        assert!(!names_a_place(SWP_NOMOVE | SWP_NOSIZE | 0x0010));
    }

    #[test]
    fn an_asynchronous_request_is_not_named_a_call_of_this_thread() {
        // The flags of start 5 of W730 and of the R1 runs: SWP_ASYNCWINDOWPOS with no send.
        for flags in [0xc061, 0xc063, 0xc077] {
            assert_eq!(
                sender(0, flags),
                "an asynchronous request (SWP_ASYNCWINDOWPOS) of another thread or process, run on this thread"
            );
        }
        assert_eq!(sender(0, SWP_NOZORDER | SWP_NOACTIVATE), "sent by this thread");
        // A send of another thread names the send, whatever the flags.
        assert_eq!(sender(0x1, 0xc061), "sent by another thread (InSendMessageEx 0x1)");
    }

    #[test]
    fn a_minimise_and_a_minimised_window_are_left_to_windows() {
        let minimise = [-32000, -32000, -32000 + 160, -32000 + 28];
        assert!(!keeps_target(LEFT, minimise, LEFT, false));
        assert!(!keeps_target(minimise, PRIMARY, LEFT, true));
    }

    #[test]
    fn a_return_address_follows_a_call() {
        // call rel32
        assert!(follows_a_call([0x90, 0xE8, 1, 2, 3, 4]));
        // call [address]: FF 15 and 4 bytes
        assert!(follows_a_call([0xFF, 0x15, 1, 2, 3, 4]));
        // call eax: FF D0
        assert!(follows_a_call([0, 0, 0, 0, 0xFF, 0xD0]));
        // call [esi+8]: FF 56 08
        assert!(follows_a_call([0, 0, 0, 0xFF, 0x56, 0x08]));
        // jmp eax (FF E0) and plain data are no calls.
        assert!(!follows_a_call([0, 0, 0, 0, 0xFF, 0xE0]));
        assert!(!follows_a_call([0x11, 0x22, 0x33, 0x44, 0x55, 0x66]));
    }

    #[test]
    fn the_start_information_has_the_layout_of_startupinfow() {
        // 68 bytes on i686 (4-byte pointers), 104 on x86_64.
        let expected = if core::mem::size_of::<usize>() == 4 { 68 } else { 104 };
        assert_eq!(core::mem::size_of::<StartupInfo>(), expected);
    }
}
