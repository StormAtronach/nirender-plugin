//! The game's own screenshot (PrintScreen, `WorldControllerRenderTarget::takeScreenshot` 0x42E620)
//! follows `Screen Shot Enable` of Morrowind.ini.
//!
//! The engine never tests the setting at the key. At its start it asks Direct3D 8 for a back buffer
//! that can be locked only when the setting is on; with it off the lock fails, so the game draws the
//! scene again, writes no file and shows a message. The own device lets each lock through, so the
//! game wrote its BMP file with the setting off too. Here the setting is tested first: with it off,
//! nothing of the game's screenshot runs, and no message shows beside MGE XE's own screenshot.

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::gen::layouts::TES3Game;
use crate::hook::{self, Cleanup};
use crate::mem::rd;

const TAKE_SCREENSHOT: usize = 0x42E620;
/// push -1; push the address of the function's exception handler.
const TAKE_SCREENSHOT_HEAD: [u8; 7] = [0x6A, 0xFF, 0x68, 0xA4, 0x94, 0x72, 0x00];
/// The address of the `TES3Game`.
const GAME: usize = 0x7C6CDC;

/// The engine's function, through the trampoline of the hook.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// `takeScreenshot` with the setting on, nothing with it off.
unsafe extern "C" fn take_screenshot(target: usize) {
    let game: usize = rd(GAME, 0);
    if game != 0 && rd::<u8>(game, TES3Game::screenShotEnabled) != 0 {
        crate::engine::thiscall0(ORIGINAL.load(Ordering::Relaxed), target);
    }
}

/// Puts the hook on the game's function. When it fails, the game writes its file at each screenshot.
///
/// # Safety
///
/// As for [`hook::install_raw`], once.
pub unsafe fn install() {
    let detour = take_screenshot as unsafe extern "C" fn(usize) as usize;
    match hook::install_raw(TAKE_SCREENSHOT, &TAKE_SCREENSHOT_HEAD, &[], detour, 0, Cleanup::Callee) {
        Ok(original) => ORIGINAL.store(original, Ordering::Relaxed),
        Err(error) => crate::log!("the game's screenshot: {error}: it saves a BMP file with Screen Shot Enable off too"),
    }
}
