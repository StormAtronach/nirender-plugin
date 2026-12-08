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

#[link(name = "user32")]
extern "system" {
    fn SetWindowLongA(window: usize, index: i32, value: u32) -> u32;
    fn SetWindowPos(window: usize, after: usize, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn GetWindowRect(window: usize, rect: *mut i32) -> i32;
    fn MonitorFromWindow(window: usize, flags: u32) -> usize;
}

extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
}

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

/// Puts `window` (a top window) at `rect`, without a border, and logs where it is after the
/// move: "placed", or "NOT PLACED" with the rectangle and the monitor that Windows gives. `what`
/// names the case in the line, and `monitor` is the target monitor's handle. No retry. True
/// when the window is placed.
///
/// # Safety
///
/// Calls the Win32 functions of the window; on the window's own thread, outside the device
/// state's guard (the calls send the window's messages at once).
pub unsafe fn place(window: usize, rect: [i32; 4], flags: u32, monitor: usize, what: &str) -> bool {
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
}
