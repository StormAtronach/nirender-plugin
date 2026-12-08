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

use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[link(name = "user32")]
extern "system" {
    fn SetWindowLongA(window: usize, index: i32, value: u32) -> u32;
    fn SetWindowPos(window: usize, after: usize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn GetWindowRect(window: usize, rect: *mut i32) -> i32;
    fn MonitorFromWindow(window: usize, flags: u32) -> usize;
    fn GetForegroundWindow() -> usize;
    fn GetMonitorInfoA(monitor: usize, info: *mut u8) -> i32;
}

extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
    fn GetStartupInfoW(info: *mut StartupInfo);
    fn GetTickCount() -> u32;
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
    // SetWindowLongA gives the old style, which can be 0 without a fault: the error tells.
    SetLastError(0);
    let previous_style = SetWindowLongA(window, GWL_STYLE, POPUP_VISIBLE);
    let style_error = GetLastError();
    SetLastError(0);
    let moved = SetWindowPos(window, 0, left, top, right - left, bottom - top, flags);
    let move_error = GetLastError();

    let mut now = [0i32; 4];
    let read = GetWindowRect(window, now.as_mut_ptr()) != 0;
    let now_monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONULL);
    let done = read && placed(rect, monitor, now, now_monitor);
    crate::log!(
        "own device: {what}: {} (target {} x {} at {left}, {top}, monitor {monitor:#x}); the window is {} x {} at {}, {}, monitor {now_monitor:#x}; the style call gave {previous_style:#x} (error {style_error}), the move gave {moved} (error {move_error})",
        if done { "placed" } else { "NOT PLACED" },
        right - left,
        bottom - top,
        now[2] - now[0],
        now[3] - now[1],
        now[0],
        now[1],
    );
    watch(window, rect, monitor, what, GetTickCount());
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
    fn the_start_information_has_the_layout_of_startupinfow() {
        // 68 bytes on i686 (4-byte pointers), 104 on x86_64.
        let expected = if core::mem::size_of::<usize>() == 4 { 68 } else { 104 };
        assert_eq!(core::mem::size_of::<StartupInfo>(), expected);
    }
}
