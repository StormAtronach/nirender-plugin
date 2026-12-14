//! Detours on engine functions.
//!
//! The entry of the engine function gets a jump to an entry thunk. The thunk calls the Rust
//! detour and puts ECX and EDX back. The compiler of Morrowind.exe knew what each callee
//! leaves in the registers, and the callers use this. A trampoline holds the displaced entry
//! instructions and jumps back. Thus the Rust code can still call the engine function.

use core::ffi::c_void;

use crate::gen::funcs::{Func, FUNCS};
use crate::win;

const ARENA_SIZE: usize = 0x20000;

/// The executable arena of the plugin: its base (0 until the first allocation) and the bytes
/// in use. One lock covers both, so allocations of parallel threads (the unit tests, and the
/// lazy install of view_options) cannot get the same place.
static ARENA: std::sync::Mutex<(usize, usize)> = std::sync::Mutex::new((0, 0));

fn arena() -> std::sync::MutexGuard<'static, (usize, usize)> {
    ARENA.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a hook wrote at the entry of a function: the jump to its thunk with the fill of NOPs up
/// to the stolen length, and the bytes that were there before it. The census of a recheck
/// compares the function with `displaced` in place of `jump` (`census::compared`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnWrite {
    pub jump: Vec<u8>,
    pub displaced: Vec<u8>,
}

/// The entry writes of the hooks, with the entry address of each. No path removes a hook, so
/// an entry stays for the session.
static OWN_WRITES: std::sync::Mutex<Vec<(usize, OwnWrite)>> = std::sync::Mutex::new(Vec::new());

/// The write of the hook whose entry is `ea`, if the plugin has a hook there.
pub fn own_write(ea: usize) -> Option<OwnWrite> {
    let writes = OWN_WRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    writes.iter().find(|(at, _)| *at == ea).map(|(_, write)| write.clone())
}

fn note_own_write(ea: usize, write: OwnWrite) {
    let mut writes = OWN_WRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    writes.retain(|(at, _)| *at != ea);
    writes.push((ea, write));
}

pub fn find(ea: usize) -> Option<&'static Func> {
    FUNCS.binary_search_by_key(&ea, |f| f.ea).ok().map(|i| &FUNCS[i])
}

/// Copies `bytes` into executable memory of the plugin's arena; returns their address.
///
/// # Safety
///
/// Any thread may call it: the lock of the arena covers the reservation and the copy.
pub(crate) unsafe fn arena_alloc(bytes: &[u8]) -> Option<usize> {
    let mut state = arena();
    let (base, used) = &mut *state;
    if *base == 0 {
        *base = win::VirtualAlloc(
            core::ptr::null_mut(),
            ARENA_SIZE,
            win::MEM_COMMIT_RESERVE,
            win::PAGE_EXECUTE_READWRITE,
        ) as usize;
        if *base == 0 {
            return None;
        }
    }
    let aligned = (bytes.len() + 15) & !15;
    if *used + aligned > ARENA_SIZE {
        return None;
    }
    let addr = *base + *used;
    *used += aligned;
    core::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
    Some(addr)
}

fn rel32(from_next: usize, to: usize) -> [u8; 4] {
    (to.wrapping_sub(from_next) as u32).to_le_bytes()
}

/// Tells which code removes the stack arguments of the function from the stack.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cleanup {
    /// For thiscall and stdcall, the function removes its arguments.
    Callee,
    /// For cdecl, the caller removes them.
    Caller,
}

/// The code of an entry thunk for a detour with `stack_args` 4-byte stack arguments.
/// `at` is the address of the thunk.
pub fn entry_thunk_code(at: usize, detour: usize, stack_args: usize, cleanup: Cleanup) -> Vec<u8> {
    let mut code = vec![0x52, 0x51]; // push edx; push ecx
                                     // This pushes the arguments again, the last one first. After each push the next argument
                                     // is at the same offset.
    let offset = 8 + 4 * stack_args;
    assert!(offset < 0x80);
    for _ in 0..stack_args {
        code.extend_from_slice(&[0xFF, 0x74, 0x24, offset as u8]); // push dword [esp+offset]
    }
    code.push(0xE8); // call detour
    let next = at + code.len() + 4;
    code.extend_from_slice(&rel32(next, detour));
    if cleanup == Cleanup::Caller && stack_args > 0 {
        // The detour is also cdecl, and it left the copies on the stack.
        code.extend_from_slice(&[0x83, 0xC4, (4 * stack_args) as u8]); // add esp, n
    }
    code.extend_from_slice(&[0x59, 0x5A]); // pop ecx; pop edx
    if cleanup == Cleanup::Callee && stack_args > 0 {
        code.push(0xC2); // ret n
        code.extend_from_slice(&((4 * stack_args) as u16).to_le_bytes());
    } else {
        code.push(0xC3);
    }
    code
}

/// Installs a detour on the engine function at `ea`. Returns the address to call for the
/// engine function itself.
///
/// # Safety
///
/// `ea` is the entry of the game function that the table names. `detour` is a function of the ABI
/// that `stack_args` and `cleanup` give. No other thread runs the first bytes of the function while
/// the call writes the jump: the jump is written without a pause of the other threads.
pub unsafe fn install(ea: usize, detour: usize, stack_args: usize, cleanup: Cleanup) -> Result<usize, String> {
    let func = find(ea).ok_or_else(|| format!("0x{ea:x} is not in the function table"))?;
    if !func.pic {
        return Err("the entry instructions cannot be moved".into());
    }
    let relocs: Vec<usize> = func.relocs.iter().filter(|&&o| o != 0).map(|&o| o as usize).collect();
    install_raw(ea, &func.head[..func.steal], &relocs, detour, stack_args, cleanup)
}

/// True when the entry bytes in memory, `live`, are the instructions of `head`. The 4 bytes at
/// each offset of `relocs` are the target of a call or a jump: another mod can change it (MWSE
/// sends the call of `NiDX8Renderer::deleting_dtor` to its own function), and the trampoline
/// keeps the target that is in memory. The opcode before them must still be the same.
fn head_matches(live: &[u8], head: &[u8], relocs: &[usize]) -> bool {
    let in_target = |at: usize| relocs.iter().any(|&offset| (offset..offset + 4).contains(&at));
    live.len() == head.len() && (0..head.len()).all(|at| in_target(at) || live[at] == head[at])
}

/// Does the same as `install`, for a function outside the table. `head` holds the whole
/// instructions that the jump displaces. When the function is shorter than the jump, `head`
/// holds all of the function. `relocs` are the offsets in `head` of the 32-bit relative
/// targets of calls and jumps.
///
/// # Safety
///
/// As for [`install`]; `ea` points at at least 16 readable bytes of code, `head` holds whole
/// instructions, and each offset of `relocs` is the place of a 32-bit relative target inside
/// `head`.
pub unsafe fn install_raw(
    ea: usize,
    head: &[u8],
    relocs: &[usize],
    detour: usize,
    stack_args: usize,
    cleanup: Cleanup,
) -> Result<usize, String> {
    let live = core::slice::from_raw_parts(ea as *const u8, 16);
    if live[0] == 0xE9 && head[0] != 0xE9 {
        // Another mod already has a jump here. The trampoline keeps its target.
        let rel = u32::from_le_bytes([live[1], live[2], live[3], live[4]]) as usize;
        let target = (ea + 5).wrapping_add(rel);
        let at = arena_alloc(&[0xE9, 0, 0, 0, 0]).ok_or("no memory for a trampoline")?;
        core::ptr::copy_nonoverlapping(rel32(at + 5, target).as_ptr(), (at + 1) as *mut u8, 4);
        return finish(ea, at, 5, detour, stack_args, cleanup);
    }
    let steal = head.len();
    if !head_matches(&live[..steal], head, relocs) {
        return Err(format!(
            "entry bytes differ from the database: {:02x?} against {:02x?}",
            &live[..steal],
            head
        ));
    }
    let mut code = head.to_vec();
    let whole = steal < 5;
    if whole {
        // The function is shorter than the jump. It ends in a return. The jump can use the
        // padding after it. The jump must not use the start of the next function.
        if live[steal..5].iter().any(|&b| b != 0x90 && b != 0xCC) {
            return Err("no padding after a function shorter than 5 bytes".into());
        }
    } else {
        code.extend_from_slice(&[0xE9, 0, 0, 0, 0]);
    }
    let at = arena_alloc(&code).ok_or("no memory for a trampoline")?;
    if !whole {
        core::ptr::copy_nonoverlapping(rel32(at + steal + 5, ea + steal).as_ptr(), (at + steal + 1) as *mut u8, 4);
    }
    for &offset in relocs {
        let rel = u32::from_le_bytes([live[offset], live[offset + 1], live[offset + 2], live[offset + 3]]) as usize;
        let target = (ea + offset + 4).wrapping_add(rel);
        core::ptr::copy_nonoverlapping(rel32(at + offset + 4, target).as_ptr(), (at + offset) as *mut u8, 4);
    }
    finish(ea, at, steal.max(5), detour, stack_args, cleanup)
}

unsafe fn finish(
    ea: usize,
    trampoline: usize,
    steal: usize,
    detour: usize,
    stack_args: usize,
    cleanup: Cleanup,
) -> Result<usize, String> {
    // Reserve the place of the thunk first, because its code depends on its address.
    let size = entry_thunk_code(0, detour, stack_args, cleanup).len();
    let thunk = arena_alloc(&vec![0xCC; size]).ok_or("no memory for a thunk")?;
    let code = entry_thunk_code(thunk, detour, stack_args, cleanup);
    core::ptr::copy_nonoverlapping(code.as_ptr(), thunk as *mut u8, code.len());
    // The new code: the trampoline (the displaced head and the jump back, at most `steal` + 5
    // bytes) and the thunk.
    for (at, len) in [(trampoline, steal + 5), (thunk, code.len())] {
        win::FlushInstructionCache(win::GetCurrentProcess(), at as *const c_void, len);
    }

    let mut jump = vec![0xE9];
    jump.extend_from_slice(&rel32(ea + 5, thunk));
    jump.resize(steal, 0x90);
    let displaced = core::slice::from_raw_parts(ea as *const u8, jump.len()).to_vec();
    if !win::patch(ea, &jump) {
        return Err("could not write the jump".into());
    }
    note_own_write(ea, OwnWrite { jump, displaced });
    Ok(trampoline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_table_is_sorted_and_findable() {
        assert!(FUNCS.windows(2).all(|w| w[0].ea < w[1].ea));
        let f = find(0x65ED60).expect("SetRenderState");
        assert_eq!(f.name, "NiRenderState::SetRenderState");
        assert!(f.steal >= 5 && f.pic);
        assert!(find(0x65ED61).is_none());
    }

    #[test]
    fn thunk_for_a_thiscall_with_three_stack_arguments() {
        let code = entry_thunk_code(0x1000, 0x2000, 3, Cleanup::Callee);
        assert_eq!(&code[..2], &[0x52, 0x51]);
        // three pushes of [esp+20]
        assert_eq!(
            &code[2..14],
            &[0xFF, 0x74, 0x24, 20, 0xFF, 0x74, 0x24, 20, 0xFF, 0x74, 0x24, 20]
        );
        assert_eq!(code[14], 0xE8);
        let rel = u32::from_le_bytes([code[15], code[16], code[17], code[18]]) as usize;
        assert_eq!(0x1000 + 19 + rel, 0x2000);
        assert_eq!(&code[19..], &[0x59, 0x5A, 0xC2, 12, 0]);
    }

    #[test]
    fn thunk_for_a_cdecl_function_leaves_the_arguments_to_the_caller() {
        let code = entry_thunk_code(0, 0x100, 2, Cleanup::Caller);
        assert_eq!(&code[code.len() - 6..], &[0x83, 0xC4, 8, 0x59, 0x5A, 0xC3]);
        let none = entry_thunk_code(0, 0x100, 0, Cleanup::Callee);
        assert_eq!(*none.last().unwrap(), 0xC3);
    }

    #[test]
    fn a_call_with_another_target_in_the_head_matches() {
        // NiDX8Renderer::deleting_dtor: push esi; mov esi, ecx; call NiDX8Renderer::dtor.
        let func = find(0x6A9D80).unwrap();
        let head = &func.head[..func.steal];
        let relocs = [4];
        assert_eq!(func.relocs[0], 4);
        assert!(head_matches(head, head, &relocs));
        // MWSE e2b957c25d sends the call to its own function in MWSE.dll.
        let mut live = head.to_vec();
        live[4..8].copy_from_slice(&[0x38, 0xE5, 0x50, 0x03]);
        assert!(head_matches(&live, head, &relocs));
        // Without the offset of the target, the same bytes do not match.
        assert!(!head_matches(&live, head, &[]));
    }

    #[test]
    fn the_trampoline_keeps_the_call_target_that_is_in_memory() {
        // A scratch copy of the head of NiDX8Renderer::deleting_dtor whose call goes to `live_target`;
        // the database head names `database_target`.
        unsafe {
            let block = win::VirtualAlloc(
                core::ptr::null_mut(),
                0x1000,
                win::MEM_COMMIT_RESERVE,
                win::PAGE_EXECUTE_READWRITE,
            ) as usize;
            assert_ne!(block, 0);
            let (database_target, live_target) = (block + 0x100, block + 0x200);
            let call = |target: usize| rel32(block + 8, target);
            let mut head = vec![0x56, 0x8B, 0xF1, 0xE8];
            head.extend_from_slice(&call(database_target));
            let mut live = vec![0x56, 0x8B, 0xF1, 0xE8];
            live.extend_from_slice(&call(live_target));
            live.extend_from_slice(&[0xC3; 8]);
            core::ptr::copy_nonoverlapping(live.as_ptr(), block as *mut u8, live.len());

            let trampoline = install_raw(block, &head, &[4], block + 0x300, 1, Cleanup::Callee).expect("the head matches");
            assert_eq!(crate::site::call_target(trampoline + 3), live_target);
            // The jump of the detour is at the entry now.
            assert_eq!(*(block as *const u8), 0xE9);
        }
    }

    #[test]
    fn the_hook_records_its_jump_and_the_bytes_it_displaced() {
        unsafe {
            let block = win::VirtualAlloc(
                core::ptr::null_mut(),
                0x1000,
                win::MEM_COMMIT_RESERVE,
                win::PAGE_EXECUTE_READWRITE,
            ) as usize;
            assert_ne!(block, 0);
            // push ebp; mov ebp, esp; sub esp, 8: a head of 6 bytes, so the jump has one NOP of fill.
            let head = [0x55, 0x8B, 0xEC, 0x83, 0xEC, 0x08];
            let mut live = head.to_vec();
            live.extend_from_slice(&[0xC3; 10]);
            core::ptr::copy_nonoverlapping(live.as_ptr(), block as *mut u8, live.len());

            install_raw(block, &head, &[], block + 0x300, 0, Cleanup::Callee).expect("the head matches");
            let write = own_write(block).expect("a write at the entry");
            assert_eq!(write.displaced, head);
            assert_eq!(write.jump.as_slice(), core::slice::from_raw_parts(block as *const u8, 6));
            assert_eq!((write.jump[0], write.jump[5]), (0xE9, 0x90));
            assert!(own_write(block + 1).is_none());
        }
    }

    #[test]
    fn another_opcode_or_another_byte_in_the_head_does_not_match() {
        let func = find(0x6A9D80).unwrap();
        let head = &func.head[..func.steal];
        let relocs = [4];
        // A jump in place of the call.
        let mut live = head.to_vec();
        live[3] = 0xE9;
        assert!(!head_matches(&live, head, &relocs));
        // Another first instruction.
        let mut live = head.to_vec();
        live[0] = 0x55;
        assert!(!head_matches(&live, head, &relocs));
    }
}
