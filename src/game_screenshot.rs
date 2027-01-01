//! The game's own screenshot (PrintScreen, `WorldControllerRenderTarget::takeScreenshot` 0x42E620)
//! follows `Screen Shot Enable` of Morrowind.ini.
//!
//! The engine never tests the setting at the key. At its start it asks Direct3D 8 for a back buffer
//! that can be locked only when the setting is on; with it off the lock fails, so the game draws the
//! scene again, writes no file and shows a message. The own device lets each lock through, so the
//! game wrote its BMP file with the setting off too. Here the setting is tested first: with it off,
//! nothing of the game's screenshot runs, and no message shows beside MGE XE's own screenshot.

use crate::gen::layouts::TES3Game;
use crate::mem::rd;
use crate::mwse_native;

const TAKE_SCREENSHOT: usize = 0x42E620;
/// The address of the `TES3Game`.
const GAME: usize = 0x7C6CDC;

/// `takeScreenshot` with the setting on, nothing with it off. MWSE calls it at the screenshot key of
/// the game.
///
/// # Safety
///
/// `target` is the `WorldControllerRenderTarget` of the game's `WorldController`. On the main thread.
pub unsafe extern "fastcall" fn take_screenshot(target: usize, _unused: usize) {
    let game: usize = rd(GAME, 0);
    if game != 0 && rd::<u8>(game, TES3Game::screenShotEnabled) != 0 {
        crate::engine::thiscall0(TAKE_SCREENSHOT, target);
    }
}

/// Takes MWSE's override of the game's screenshot. When it fails, the game writes its file at each
/// screenshot.
///
/// # Safety
///
/// Called once, on the main thread.
pub unsafe fn install() {
    let function = take_screenshot as unsafe extern "fastcall" fn(usize, usize) as usize;
    if let Err(error) = mwse_native::claim(mwse_native::NATIVE_OVERRIDE_SCREENSHOT, function) {
        crate::log!("the game's screenshot: {error}: it saves a BMP file with Screen Shot Enable off too");
    }
}
