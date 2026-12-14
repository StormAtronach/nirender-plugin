//! The live check of the re-entrancy map (`moreFPS/docs/Numidium Project/notes/reentrancy`):
//! with `NIRENDER_ENTRY_TRACE=1` each way into the plugin that makes a proof (the proof of
//! the main thread, the device lock) and each call of the plugin into the engine notes its
//! place on a stack of its thread. An entry made while another entry is live is a nesting:
//! the log gets the outer entry, the newest call-out since it, and the inner entry, once for
//! each triple. A nesting with no call-out between the two entries is the plugin's own code.
//! Without the switch each place costs the read of one flag.

use core::cell::RefCell;
use core::panic::Location;
use std::sync::atomic::{AtomicBool, Ordering};

type Place = &'static Location<'static>;

static ON: AtomicBool = AtomicBool::new(false);
static READ: std::sync::Once = std::sync::Once::new();

thread_local! {
    /// The live entries and call-outs of this thread, in their order.
    static STACK: RefCell<Vec<(bool, Place)>> = const { RefCell::new(Vec::new()) };
}

/// The triples (outer entry, call-out or none, inner entry) that were logged.
static LOGGED: std::sync::Mutex<Vec<(usize, usize, usize)>> = std::sync::Mutex::new(Vec::new());

#[inline(always)]
fn on() -> bool {
    READ.call_once(|| ON.store(crate::switches::on("NIRENDER_ENTRY_TRACE") == Some(true), Ordering::Relaxed));
    ON.load(Ordering::Relaxed)
}

/// A live entry or call-out; it leaves the stack when it ends.
pub struct Mark(());

impl Drop for Mark {
    fn drop(&mut self) {
        let _ = STACK.try_with(|stack| stack.borrow_mut().pop());
    }
}

/// An entry into the plugin at the place of the caller.
#[track_caller]
#[inline(always)]
pub fn entry() -> Option<Mark> {
    // The place of the caller: a closure would give its own place.
    let here = Location::caller();
    on().then(|| push(true, here))
}

/// A call of the plugin into the engine at the place of the caller.
#[track_caller]
#[inline(always)]
pub fn call_out() -> Option<Mark> {
    let here = Location::caller();
    on().then(|| push(false, here))
}

#[cold]
#[inline(never)]
fn push(is_entry: bool, here: Place) -> Mark {
    let _ = STACK.try_with(|stack| {
        let mut stack = stack.borrow_mut();
        if is_entry {
            if let Some(outer) = stack.iter().rposition(|&(entry, _)| entry) {
                let call = stack[outer + 1..]
                    .iter()
                    .rev()
                    .find(|&&(entry, _)| !entry)
                    .map(|&(_, place)| place);
                note(stack[outer].1, call, here);
            }
        }
        stack.push((is_entry, here));
    });
    Mark(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// True if `key`, a place of a logged triple, is the line `line` of this file.
    fn is_here(key: usize, line: u32) -> bool {
        if key == 0 {
            return false;
        }
        // SAFETY: a nonzero key is the address of a `&'static Location` (see `note`).
        let place = unsafe { &*(key as *const Location) };
        place.file() == file!() && place.line() == line
    }

    // Other tests run on parallel threads, and once ON is true they log their own nestings
    // (the device lock, the main-thread proof). So each check looks for the triples at this
    // test's own places, never at the length of LOGGED.
    #[test]
    fn a_nested_entry_is_noted_with_the_call_out_between() {
        READ.call_once(|| {});
        ON.store(true, Ordering::Relaxed);
        let (outer, outer_line) = (entry(), line!());
        let mut loop_lines = (0, 0);
        // The same triple twice.
        for _ in 0..2 {
            let (_call, call_line) = (call_out(), line!());
            let (_inner, inner_line) = (entry(), line!());
            loop_lines = (call_line, inner_line);
        }
        drop(outer);
        assert_eq!(STACK.with(|stack| stack.borrow().len()), 0);
        // Noted once, at the places of this test, not of the module's closures.
        let (call_line, inner_line) = loop_lines;
        let own = LOGGED
            .lock()
            .unwrap()
            .iter()
            .filter(|&&(outer, call, inner)| {
                is_here(outer, outer_line) && is_here(call, call_line) && is_here(inner, inner_line)
            })
            .count();
        assert_eq!(own, 1, "the test's own triple is noted once");

        // Entries one after the other are no nesting.
        let (first, first_line) = (entry(), line!());
        drop(first);
        let (second, second_line) = (entry(), line!());
        drop(second);
        let nested = LOGGED
            .lock()
            .unwrap()
            .iter()
            .any(|&(_, _, inner)| is_here(inner, first_line) || is_here(inner, second_line));
        assert!(!nested, "an entry after another one is noted as a nesting");
    }
}

fn note(outer: Place, call: Option<Place>, inner: Place) {
    let key = (
        outer as *const _ as usize,
        call.map_or(0, |place| place as *const _ as usize),
        inner as *const _ as usize,
    );
    let Ok(mut logged) = LOGGED.lock() else { return };
    if logged.contains(&key) {
        return;
    }
    logged.push(key);
    drop(logged);
    match call {
        Some(call) => crate::log!("entries: {outer} -> call-out {call} -> {inner}"),
        None => crate::log!("entries: {outer} -> own code -> {inner}"),
    }
}
