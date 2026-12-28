//! The errors of the GPU, for the whole program (it has one device).
//!
//! - wgpu ends the program at an error that no error scope takes. Here the log names the
//!   error (with the label of the object) and the program goes on: the draw or the pass that
//!   has the error does nothing.
//! - A lost device (a reset of the driver) ends all drawing. The log says so, and the live
//!   loop tells the game process (`live.rs`), whose plugin saves the game and shows the box.
//!   wgpu 31 ends the program at a poll of a lost device, so the program polls only through
//!   [`poll`], which makes no poll after the loss (W78).
//! - `memory_lines` reports the GPU memory that wgpu's allocator holds, by the kind of object
//!   (its label), and the counts of wgpu's objects, for a long run (risk 43, the growth of the
//!   helper's memory; `MGE_XE_MEMORY_MINUTES`). The renderer adds the lines of the grow-only
//!   buffers and of the game's textures by size (`grow_only_line`, `texture_sizes_line`, W719).
//! - `memory_budget` is the one reader of the memory budget, for this crate and the helper,
//!   with `MGE_XE_GPU_BUDGET_MB` in place of the driver's budget when it is set (W719).

use crate::objects::Create;
use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::log_pipe::ExitLines;

static ERRORS: AtomicU64 = AtomicU64::new(0);
/// The index of the newest submit, for [`last_submission`].
static LAST_SUBMISSION: Mutex<Option<wgpu::SubmissionIndex>> = Mutex::new(None);
static LOST: AtomicBool = AtomicBool::new(false);
/// `test_loss` destroys the device: its loss is then handled as a loss for an unknown reason.
static TEST_LOSS: AtomicBool = AtomicBool::new(false);
/// The polls that [`poll`] made, for its tests.
static POLLS: AtomicU64 = AtomicU64::new(0);

/// The errors that the log shows in full. After them, one line for each 1000.
const ERRORS_SHOWN: u64 = 20;

/// Sets the handlers of the errors and of the loss of `device`.
pub fn watch(device: &wgpu::Device, adapter: &wgpu::AdapterInfo) {
    let name = format!(
        "{} ({:?}, driver {} {})",
        adapter.name, adapter.backend, adapter.driver, adapter.driver_info
    );
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        let count = ERRORS.fetch_add(1, Ordering::Relaxed) + 1;
        let kind = match &error {
            wgpu::Error::OutOfMemory { .. } => "out of memory",
            wgpu::Error::Validation { .. } => "validation",
            wgpu::Error::Internal { .. } => "internal",
        };
        if count <= ERRORS_SHOWN {
            println!("gpu error {count} ({kind}, adapter {name}): {error}");
            if count == ERRORS_SHOWN {
                println!("gpu error: the log shows no more errors in full, only their count");
            }
        } else if count % 1000 == 0 {
            println!("gpu error: {count} errors");
        }
    }));
    device.set_device_lost_callback(move |reason, message| {
        let destroyed = matches!(reason, wgpu::DeviceLostReason::Destroyed) && !TEST_LOSS.load(Ordering::Relaxed);
        if destroyed {
            // The program destroyed the device itself, at its end.
            return;
        }
        LOST.store(true, Ordering::Relaxed);
        println!("gpu: the device is lost ({reason:?}): {message}");
    });
}

/// The device is lost: nothing draws any more.
pub fn lost() -> bool {
    LOST.load(Ordering::Relaxed)
}

/// The number of errors since the start.
pub fn errors() -> u64 {
    ERRORS.load(Ordering::Relaxed)
}

/// Polls `device`, unless the device is lost: wgpu 31 ends the program with a panic at a poll
/// that meets a lost device, also at a poll that does not wait (W78). Gives false when the device
/// is lost, before the poll or after it; the caller then takes its path with no data.
///
/// A loss that this poll is the first call to meet still ends the program in wgpu, as the device
/// is lost only inside the poll. The panic hook names that case and ends the program with the
/// code of the loss (`crash.rs`, W849).
pub fn poll(device: &wgpu::Device, kind: wgpu::PollType) -> bool {
    if lost() {
        return false;
    }
    POLLS.fetch_add(1, Ordering::Relaxed);
    let _ = device.poll(kind);
    !lost()
}

/// The polls that [`poll`] made since the start.
#[cfg(test)]
pub(crate) fn polls() -> u64 {
    POLLS.load(Ordering::Relaxed)
}

/// Marks the device as lost with no device: for a test in a process of its own.
#[cfg(test)]
pub(crate) fn mark_lost_for_test() {
    LOST.store(true, Ordering::Relaxed);
}

/// Destroys the device, and its loss is handled as a real one: the test of the loss. The poll
/// gives the loss to the callback, as a submit or a poll does with a real loss. A second test
/// does nothing.
pub fn test_loss(device: &wgpu::Device) {
    if TEST_LOSS.swap(true, Ordering::Relaxed) {
        return;
    }
    device.destroy();
    poll(device, wgpu::PollType::Poll);
    // The callback can come later than the poll (wgpu 30, a test of 2026-10-21): the loss
    // counts from here, as it would for the driver's own report. The line comes once, also when
    // the callback came: the runner knows a test of the loss by it
    // (run_own_device.py `DEVICE_LOST_TEST_REASONS`).
    LOST.store(true, Ordering::Relaxed);
    println!("gpu: the device is lost (the test)");
}

/// Makes a GPU object under two error scopes, `Validation` and `Internal`, and gives it with the
/// first error that either scope took, or None (W317). A shader that passes naga can still fail
/// in the back end: naga's SPIR-V or HLSL writer, or DXC, at the pipeline. wgpu gives that error
/// the type `Internal`, so a scope of `Validation` alone does not take it, and the object is
/// invalid with no word to its maker. A failure of the Vulkan driver's own compile is not taken
/// by any scope: wgpu loses the device.
pub fn guarded<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> (T, Option<String>) {
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let made = make();
    let internal_error = pollster::block_on(internal.pop());
    let validation_error = pollster::block_on(validation.pop());
    (made, validation_error.or(internal_error).map(|error| error.to_string()))
}

/// `queue.submit`, with its index kept for [`last_submission`]. [`None`] when the submission
/// failed (wgpu 31): wgpu gives that error to the handler of [`watch`] as well, so it counts in
/// [`errors`] once, and the index of the last submit stays.
pub fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
    queue: &crate::queue::Queue,
    buffers: I,
) -> Option<wgpu::SubmissionIndex> {
    let index = queue.submit(buffers);
    if let (Some(index), Ok(mut last)) = (index.as_ref(), LAST_SUBMISSION.lock()) {
        *last = Some(index.clone());
    }
    index
}

/// The index of the newest [`submit`]. A wait for this index (`PollType::Wait`) ends when the
/// commands sent up to now have run, and does not wait for the submits that come after it.
pub fn last_submission() -> Option<wgpu::SubmissionIndex> {
    LAST_SUBMISSION.lock().ok().and_then(|last| last.clone())
}

/// `device.create_bind_group` for a bind group that is made for one frame. Its object counts at
/// the line of the caller ([`crate::objects`]).
#[track_caller]
pub fn frame_group(device: &wgpu::Device, descriptor: &wgpu::BindGroupDescriptor) -> wgpu::BindGroup {
    device.counted_bind_group(descriptor)
}

/// What one entry of a [`KeptGroup`] binds: the resources by their identity (wgpu compares
/// them so), with the range of a buffer.
#[derive(Clone, PartialEq)]
enum Bound {
    Buffer(wgpu::Buffer, wgpu::BufferAddress, Option<wgpu::BufferSize>),
    Sampler(wgpu::Sampler),
    View(wgpu::TextureView),
    Views(Vec<wgpu::TextureView>),
}

impl Bound {
    /// The resource of an entry, or [`None`] for a kind that a kept group does not compare.
    fn of(resource: &wgpu::BindingResource) -> Option<Bound> {
        match resource {
            wgpu::BindingResource::Buffer(range) => Some(Bound::Buffer(range.buffer.clone(), range.offset, range.size)),
            wgpu::BindingResource::Sampler(sampler) => Some(Bound::Sampler((*sampler).clone())),
            wgpu::BindingResource::TextureView(view) => Some(Bound::View((*view).clone())),
            wgpu::BindingResource::TextureViewArray(views) => {
                Some(Bound::Views(views.iter().map(|view| (*view).clone()).collect()))
            }
            _ => None,
        }
    }

    /// True when `resource` binds the same as this, compared without a copy.
    fn is(&self, resource: &wgpu::BindingResource) -> bool {
        match (self, resource) {
            (Bound::Buffer(buffer, offset, size), wgpu::BindingResource::Buffer(range)) => {
                buffer == range.buffer && *offset == range.offset && *size == range.size
            }
            (Bound::Sampler(sampler), wgpu::BindingResource::Sampler(other)) => sampler == *other,
            (Bound::View(view), wgpu::BindingResource::TextureView(other)) => view == *other,
            (Bound::Views(views), wgpu::BindingResource::TextureViewArray(others)) => {
                views.len() == others.len() && views.iter().zip(others.iter()).all(|(view, other)| view == *other)
            }
            _ => false,
        }
    }
}

/// A bind group that is kept while its layout and what each of its entries binds stay the
/// same: a frame that binds the same views, buffers and samplers again makes no group
/// ([`crate::objects`]). A group with an array of buffers or of samplers is made again at
/// each call.
#[derive(Default)]
pub struct KeptGroup {
    kept: Option<Kept>,
}

/// The group of a [`KeptGroup`] with what it binds.
struct Kept {
    layout: wgpu::BindGroupLayout,
    /// What each entry binds, by its binding; [`None`]: an entry of a kind that is not compared.
    bound: Option<Vec<(u32, Bound)>>,
    group: wgpu::BindGroup,
}

impl KeptGroup {
    /// The group of `descriptor`: the kept one when it binds the same, else a new one, which
    /// is kept. A new group counts at the line of the caller ([`crate::objects`]). The handle
    /// is a clone: it makes no GPU object.
    #[track_caller]
    pub fn get(&mut self, device: &wgpu::Device, descriptor: &wgpu::BindGroupDescriptor) -> wgpu::BindGroup {
        if !self.fits(descriptor) {
            let group = device.counted_bind_group(descriptor);
            let bound = descriptor
                .entries
                .iter()
                .map(|entry| Bound::of(&entry.resource).map(|bound| (entry.binding, bound)))
                .collect();
            self.kept = Some(Kept {
                layout: descriptor.layout.clone(),
                bound,
                group,
            });
        }
        self.kept.as_ref().expect("a group, kept or made above").group.clone()
    }

    /// True when the kept group binds what `descriptor` does.
    fn fits(&self, descriptor: &wgpu::BindGroupDescriptor) -> bool {
        self.kept.as_ref().is_some_and(|kept| {
            kept.layout == *descriptor.layout
                && kept.bound.as_ref().is_some_and(|bound| {
                    bound.len() == descriptor.entries.len()
                        && bound
                            .iter()
                            .zip(descriptor.entries)
                            .all(|((binding, bound), entry)| *binding == entry.binding && bound.is(&entry.resource))
                })
        })
    }
}

/// Two kept groups, for a group that changes between two resources from frame to frame (a history
/// that is read from one texture and written to the other). A third set of resources takes the
/// place of the group that was not used last.
#[derive(Default)]
pub struct KeptPair {
    groups: [KeptGroup; 2],
    last: usize,
}

impl KeptPair {
    /// The group of `descriptor`, as [`KeptGroup::get`] gives it.
    #[track_caller]
    pub fn get(&mut self, device: &wgpu::Device, descriptor: &wgpu::BindGroupDescriptor) -> wgpu::BindGroup {
        if !self.groups[self.last].fits(descriptor) {
            self.last = 1 - self.last;
        }
        self.groups[self.last].get(device, descriptor)
    }
}

/// The view of an aspect of a texture, kept while the texture and the aspect stay the same: a
/// call with the same texture and aspect makes no view ([`crate::objects`]).
#[derive(Default)]
pub struct KeptView {
    kept: Option<(wgpu::Texture, wgpu::TextureAspect, wgpu::TextureView)>,
}

impl KeptView {
    /// The whole view of `texture` ([`KeptView::get_aspect`] with all its aspects).
    #[track_caller]
    pub fn get(&mut self, texture: &wgpu::Texture) -> &wgpu::TextureView {
        self.get_aspect(texture, wgpu::TextureAspect::All)
    }

    /// The view of `aspect` of `texture`: the kept one for the same texture and aspect, else a
    /// new one, which is kept. A new view counts at the line of the caller ([`crate::objects`]).
    #[track_caller]
    pub fn get_aspect(&mut self, texture: &wgpu::Texture, aspect: wgpu::TextureAspect) -> &wgpu::TextureView {
        if self
            .kept
            .as_ref()
            .is_none_or(|(kept, kept_aspect, _)| kept != texture || *kept_aspect != aspect)
        {
            let view = crate::objects::CreateView::counted_view(
                texture,
                &wgpu::TextureViewDescriptor {
                    aspect,
                    ..Default::default()
                },
            );
            self.kept = Some((texture.clone(), aspect, view));
        }
        &self.kept.as_ref().expect("a view, kept or made above").2
    }
}

/// A pass of another part opened: a copy, a merge, the overlay, the map tiles, the extension's
/// own passes. `name`: the part's name in the pass report ([`crate::pass_report`]); the name of
/// its GPU stamp where it has one.
pub fn note_other_pass(name: &'static str) {
    crate::pass_report::note_other_pass(name);
}

/// The game's window in the live mode, which gets WM_CLOSE after a refusal's box ([`refuse`]);
/// 0 for a replay and for the program on its own. It owns no box: the boxes follow the rule
/// of the start without the probe (section 6.2), a thread of their own and no owner window.
static GAME_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Names the game's window, which gets WM_CLOSE after a refusal ([`refuse`]).
pub fn set_game_window(window: isize) {
    GAME_WINDOW.store(window, Ordering::Relaxed);
}

/// A test shows no box: the box lines go into the log, and the box is left out.
#[cfg(test)]
pub(crate) static NO_BOX: AtomicBool = AtomicBool::new(false);

/// The code of the refusal in progress ([`refuse`]); 0 for none.
static REFUSING: AtomicU32 = AtomicU32::new(0);

/// What a caller does while a refusal may be in progress.
#[derive(Debug, PartialEq, Eq)]
enum Turn {
    /// No refusal is in progress: a refusal shows its box, a step goes on.
    Go,
    /// The refusal with this code is in progress: the caller waits behind it.
    Wait(u32),
}

/// The turn of a caller (a refusal, or a step of the request that ended) while the refusal with
/// the code `in_progress` runs (0 for none). A refusal that took the slot itself sees 0.
fn turn(in_progress: u32) -> Turn {
    match in_progress {
        0 => Turn::Go,
        first => Turn::Wait(first),
    }
}

/// The end of a step of the request (the instance, the surface, the adapter, the device): when
/// a refusal is in progress (the watchdog refused a hang while the step ran), this thread
/// starts nothing more and waits behind it (the Architect's condition b of D388).
pub(crate) fn after_request_step() {
    if let Turn::Wait(first) = turn(REFUSING.load(Ordering::Acquire)) {
        wait_behind(&format!(
            "refusal: a step of the request ended during the refusal (code {first}); this thread waits"
        ));
    }
}

/// Logs `line` and waits without end behind the refusal in progress, whose box thread ends the
/// program. The wait answers the messages sent to this thread's windows
/// ([`answer_sent_messages`]): the main thread owns the child window in the game's window, and
/// the game's thread must not wait for it.
fn wait_behind(line: &str) -> ! {
    let mut lines = ExitLines::new();
    lines.line(line);
    lines.write_dropped_count();
    loop {
        answer_sent_messages(None);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Ends this program on a refusal with the exit `code` (10 to 29: the stream, the extension,
/// the GPU), the log lines `reasons` (one line for each line of the text) and the box `text`.
/// A refusal is an exit in progress, not a stall (the failure-path design, section 6.0), so
/// in this order: the watchdog is disarmed, the exit is announced to the plugin
/// (`stream_format::RING_ENDING`), the reason lines and the box lines go into the log, the box
/// waits for the player, the game's window gets WM_CLOSE (the close rule of section 5; without
/// the game's window, a replay, only the box), and the program ends with the code. Public for
/// the extension's own refusals.
///
/// The rule of every box of the three parts (the failure-path design of the Numidium docs,
/// sections 5 and 5.1; the plugin's and d3d8.dll's boxes follow it too): each line goes to the
/// log first as "box: "; with `MGE_XE_BOX_SECONDS=<n>` the box closes itself after n seconds,
/// through MessageBoxTimeoutW of user32 (not in the documented API, so taken by GetProcAddress;
/// without it the box is only logged); without the switch it waits for the click.
///
/// One refusal for each process: the first caller takes it, before anything else, so that no
/// later caller can announce another code than the box shows. A later caller (the main thread
/// when the driver returns after the watchdog refused a hang) waits behind it (`wait_behind`).
pub fn refuse(code: u32, reasons: &str, text: &str) -> ! {
    let in_progress = REFUSING
        .compare_exchange(0, code, Ordering::AcqRel, Ordering::Acquire)
        .unwrap_or_else(|first| first);
    if let Turn::Wait(first) = turn(in_progress) {
        wait_behind(&format!(
            "refusal: the code {code} waits behind the refusal in progress (code {first})"
        ));
    }
    crate::watchdog::disarm();
    crate::live::announce_exit(code);
    // The lines of the refusal take no lock of stdout (`ExitLines`): the watchdog is disarmed
    // now, and nothing else would end a wait there.
    let mut lines = ExitLines::new();
    for reason in reasons.lines() {
        lines.line(reason);
    }
    // A refusal during the request: the count line of the request's end does not come.
    if crate::wgpu_log::requesting() {
        if let Some(line) = crate::wgpu_log::dropped_line() {
            lines.line(&line);
        }
    }
    lines.line(&format!("refusal: the exit code {code} is announced; the box, then the end"));
    for line in text.lines() {
        lines.line(&format!("box: {line}"));
    }
    lines.write_dropped_count();
    show_box_then_end(text, code)
}

/// The end after the box: the line `closed`, WM_CLOSE to the game's window, and the exit with
/// `code`. The lines have a pipe deadline of their own: the box can wait long.
fn end_after_box(code: u32, closed: &str) -> ! {
    let mut lines = ExitLines::new();
    lines.line(closed);
    let game_window = GAME_WINDOW.load(Ordering::Relaxed);
    if game_window != 0 {
        close_window(game_window, &mut lines);
    }
    lines.write_dropped_count();
    exit_now(code)
}

/// The line after the box: the time it was up and the answer of MessageBoxW or
/// MessageBoxTimeoutW, so that the log tells the time limit from a click. MessageBoxTimeoutW
/// answered IDOK (1) at the limit on this machine, not the documented IDTIMEOUT (32000) [V Rob's
/// run, 2026-10-27]: an IDOK at or after the limit counts as the limit.
fn closed_line(shown: std::time::Duration, answer: i32, seconds: u32) -> String {
    const IDOK: i32 = 1;
    const IDTIMEOUT: i32 = 32000;
    let at_limit = seconds != 0 && shown >= std::time::Duration::from_secs(u64::from(seconds));
    let how = match answer {
        IDTIMEOUT => "the time limit",
        IDOK if at_limit => "the time limit",
        IDOK => "a click",
        0 => "no box: the call failed",
        _ => "another answer",
    };
    format!("box: closed after {:.1} s, answer {answer}: {how}", shown.as_secs_f64())
}

/// Shows the box `text`, then ends the program with `code`. The box runs on a thread of its
/// own with no owner window (the rule of the start without the probe, section 6.2), and that
/// thread ends the program when the box closes ([`end_after_box`]): nothing on the calling
/// thread must hold the end.
///
/// The calling thread is the thread of the helper's window, inside a callback of winit. It
/// waits without taking the posted messages or the paint ([`wait_for_sent_messages`]): while
/// its handler is in use, winit answers each WM_PAINT with a new one (RDW_INTERNALPAINT), and a
/// loop that takes them never sleeps (W412, the runs hob-w412-a8 to a9b).
#[cfg(windows)]
fn show_box_then_end(text: &str, code: u32) -> ! {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(window: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn GetProcAddress(module: isize, name: *const u8) -> *const core::ffi::c_void;
    }
    type MessageBoxTimeout = unsafe extern "system" fn(isize, *const u16, *const u16, u32, u16, u32) -> i32;
    const MB_ICONERROR: u32 = 0x10;
    const MB_SETFOREGROUND: u32 = 0x1_0000;
    const MB_TOPMOST: u32 = 0x4_0000;
    #[cfg(test)]
    if NO_BOX.load(Ordering::Relaxed) {
        end_after_box(code, "box: not shown: a test");
    }
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let text = wide(text);
    let caption = wide("Numidium");
    // No owner window: MB_TOPMOST keeps the box above the game's window.
    let flags = MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST;
    let seconds = crate::switches().box_seconds;
    let timed = if seconds == 0 {
        None
    } else {
        // SAFETY: the name is a zero-ended UTF-16 string, and the function that user32 gives
        // for this name has the signature of MessageBoxTimeoutW.
        let timed = unsafe {
            let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
            let function = GetProcAddress(user32, c"MessageBoxTimeoutW".as_ptr().cast());
            (!function.is_null()).then(|| std::mem::transmute::<*const core::ffi::c_void, MessageBoxTimeout>(function))
        };
        if timed.is_none() {
            end_after_box(code, "box: not shown: this Windows has no MessageBoxTimeoutW");
        }
        timed
    };
    let shown = std::thread::Builder::new().name("box".into()).spawn(move || {
        let started = Instant::now();
        // SAFETY: the strings are zero-ended UTF-16 that the thread owns until the call returns.
        let answer = unsafe {
            match timed {
                None => MessageBoxW(0, text.as_ptr(), caption.as_ptr(), flags),
                Some(timed) => timed(0, text.as_ptr(), caption.as_ptr(), flags, 0, seconds * 1000),
            }
        };
        end_after_box(code, &closed_line(started.elapsed(), answer, seconds))
    });
    match shown {
        Ok(thread) => {
            wait_for_sent_messages(&thread);
            // The box's thread ended without the end of the program (a panic), or the wait
            // failed: the join waits for the box, whose thread then ends the program.
            let _ = thread.join();
            end_after_box(code, "box: its thread ended without the end of the program")
        }
        Err(_) => end_after_box(code, "box: not shown: its thread did not start"),
    }
}

/// Waits until the box's `thread` has ended, or the wait fails ([`answer_sent_messages`]).
#[cfg(windows)]
fn wait_for_sent_messages<T>(thread: &std::thread::JoinHandle<T>) {
    use std::os::windows::io::AsRawHandle;
    answer_sent_messages(Some(thread.as_raw_handle() as isize));
}

/// Answers only the messages that other threads send to the windows of this thread
/// (QS_SENDMESSAGE, PM_QS_SENDMESSAGE) until the object `handle` is signalled or the wait fails;
/// with no handle, until the wait fails. PeekMessage runs them in their window procedures, so a
/// thread that waits for an answer, the game's among them, is not held. No posted message and no
/// paint is taken out.
#[cfg(windows)]
fn answer_sent_messages(handle: Option<isize>) {
    #[link(name = "user32")]
    extern "system" {
        fn MsgWaitForMultipleObjects(count: u32, handles: *const isize, all: i32, milliseconds: u32, wake: u32) -> u32;
        fn PeekMessageW(message: *mut [usize; 7], window: isize, first: u32, last: u32, remove: u32) -> i32;
    }
    const QS_SENDMESSAGE: u32 = 0x0040;
    const PM_REMOVE: u32 = 1;
    const PM_QS_SENDMESSAGE: u32 = QS_SENDMESSAGE << 16;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_FAILED: u32 = u32::MAX;
    const INFINITE: u32 = u32::MAX;
    let (count, handles) = match &handle {
        Some(handle) => (1, handle as *const isize),
        None => (0, std::ptr::null()),
    };
    // MSG: the window, the message, wParam, lParam, the time, the point and a private word; one
    // word each up to lParam on x86 and x64 (the message has padding on x64). Seven words hold
    // the 48 bytes of x64 and the 28 of x86.
    let mut message = [0usize; 7];
    // SAFETY: the handle is open while the caller holds its object; the message buffer has the
    // size and the alignment of MSG.
    unsafe {
        loop {
            // The sends that came before the wait, and those that woke it.
            while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE | PM_QS_SENDMESSAGE) != 0 {}
            let woken = MsgWaitForMultipleObjects(count, handles, 0, INFINITE, QS_SENDMESSAGE);
            if (count == 1 && woken == WAIT_OBJECT_0) || woken == WAIT_FAILED {
                return;
            }
        }
    }
}

#[cfg(not(windows))]
fn answer_sent_messages(_handle: Option<isize>) {}

#[cfg(not(windows))]
fn show_box_then_end(_text: &str, code: u32) -> ! {
    end_after_box(code, "box: not shown: not on Windows")
}

#[cfg(windows)]
fn close_window(window: isize, lines: &mut ExitLines) {
    #[link(name = "user32")]
    extern "system" {
        fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
    }
    const WM_CLOSE: u32 = 0x10;
    lines.line("box: the game's window gets WM_CLOSE");
    // SAFETY: PostMessageW takes any window handle; a window that is gone fails the call.
    unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
}

#[cfg(not(windows))]
fn close_window(_window: isize, _lines: &mut ExitLines) {}

/// The end of this program after the loss of its device (W849): the line of the end after
/// `lines`, then [`exit_now`] with [`EXIT_DEVICE_LOST`](crate::stream_format::EXIT_DEVICE_LOST),
/// which drains the log pipe first. No minidump: the cause is the driver, and no DLL detach then
/// runs in a lost driver. The caller announced the code before its lines (`live::announce_exit`).
pub(crate) fn end_lost(mut lines: ExitLines) -> ! {
    let code = crate::stream_format::EXIT_DEVICE_LOST;
    lines.line(&format!(
        "gpu: the device is lost: the end with the exit code {code}, no minidump"
    ));
    lines.write_dropped_count();
    exit_now(code)
}

/// Ends this program at once with `code`, for a refusal: TerminateProcess, not the orderly
/// exit, so that no thread of the program (the loader, the device) can hold the end. The
/// plugin reads the code. TerminateProcess drops what the log pipe still holds (the module
/// `log_pipe`), so the pipe is drained first: the box lines and the refusal lines must be in
/// the file. There is no flush of stdout: each print of the program ends with a newline, so
/// stdout buffers nothing, and a flush would wait for the lock of stdout, which a thread in a
/// full pipe can hold for as long as the disk holds the writes.
#[cfg(windows)]
pub fn exit_now(code: u32) -> ! {
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn TerminateProcess(process: isize, code: u32) -> i32;
    }
    // The live log goes through a pipe: its writer must put the last lines into the file first.
    crate::log_pipe::drain(crate::log_pipe::DRAIN_LIMIT);
    // SAFETY: the handle of the own process is always valid; nothing runs after the call.
    unsafe { TerminateProcess(GetCurrentProcess(), code) };
    std::process::exit(code as i32)
}

#[cfg(not(windows))]
pub fn exit_now(code: u32) -> ! {
    std::process::exit(code as i32)
}

/// The budget and the use of this process, in bytes, of the largest device-local memory heap of
/// the GPU: the driver's (`driver_memory_budget`), with the budget of `MGE_XE_GPU_BUDGET_MB` in
/// its place when the switch is set (`apply_budget_switch`). [`None`] when the driver gives none. The one reader of the budget for this crate and the helper
/// (render-link's statics and views).
pub fn memory_budget(device: &wgpu::Device) -> Option<(u64, u64)> {
    apply_budget_switch(driver_memory_budget(device), crate::switches().gpu_budget_mib)
}

/// The budget of `MGE_XE_GPU_BUDGET_MB` in place of the driver's: `real` with its budget
/// replaced by `switch_mib` MiB, and its use kept. Unset, `real`; with no real budget, [`None`]:
/// the switch acts only where the driver gives a budget.
pub(crate) fn apply_budget_switch(real: Option<(u64, u64)>, switch_mib: Option<u64>) -> Option<(u64, u64)> {
    match (real, switch_mib) {
        (Some((_, used)), Some(mib)) => Some((mib << 20, used)),
        _ => real,
    }
}

/// The start line of the budget, from the driver's budget and use and the switch.
pub(crate) fn budget_line(real: Option<(u64, u64)>, switch_mib: Option<u64>) -> String {
    match (real, switch_mib) {
        (Some((budget, used)), None) => format!(
            "gpu budget: the driver's budget {:.1} MiB, {:.1} MiB in use",
            megabytes(budget),
            megabytes(used)
        ),
        (Some((budget, used)), Some(mib)) => format!(
            "gpu budget: MGE_XE_GPU_BUDGET_MB gives {mib} MiB in place of the driver's {:.1} MiB ({:.1} MiB in use)",
            megabytes(budget),
            megabytes(used)
        ),
        (None, None) => "gpu budget: the driver gives no budget".to_string(),
        (None, Some(_)) => "gpu budget: the driver gives no budget; MGE_XE_GPU_BUDGET_MB is not used".to_string(),
    }
}

/// The driver's budget and use of this process of the GPU's own memory: from Vulkan, or from
/// Windows on Direct3D 12.
pub(crate) fn driver_memory_budget(device: &wgpu::Device) -> Option<(u64, u64)> {
    vulkan_memory_budget(device).or_else(|| dx12_memory_budget(device))
}

/// The budget and the use of the local memory of the GPU, from DXGI. [`None`] on another backend
/// than Direct3D 12.
fn dx12_memory_budget(device: &wgpu::Device) -> Option<(u64, u64)> {
    use windows::Win32::Graphics::Dxgi;
    // The adapter by its LUID, kept: the budget is read twice a second and more. Never released: at
    // the end of the process DXGI is gone before the values of a thread, and a release then raises
    // an exception.
    type Kept = ((u32, i32), ManuallyDrop<Dxgi::IDXGIAdapter3>);
    thread_local!(static ADAPTER: RefCell<Option<Kept>> = const { RefCell::new(None) });
    // SAFETY: the guard keeps the device alive, and the calls only read.
    let luid = unsafe { device.as_hal::<wgpu::hal::api::Dx12>()?.raw_device().GetAdapterLuid() };
    let key = (luid.LowPart, luid.HighPart);
    ADAPTER.with_borrow_mut(|kept| {
        if kept.as_ref().is_none_or(|(of, _)| *of != key) {
            // SAFETY: calls of DXGI with a LUID that Direct3D 12 gave.
            let adapter = unsafe {
                Dxgi::CreateDXGIFactory1::<Dxgi::IDXGIFactory4>()
                    .and_then(|factory| factory.EnumAdapterByLuid::<Dxgi::IDXGIAdapter3>(luid))
            };
            *kept = Some((key, ManuallyDrop::new(adapter.ok()?)));
        }
        let (_, adapter) = kept.as_ref()?;
        let mut info = Dxgi::DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: `info` is the structure that the call fills.
        unsafe { adapter.QueryVideoMemoryInfo(0, Dxgi::DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
        (info.Budget > 0).then_some((info.Budget, info.CurrentUsage))
    })
}

/// The budget and the use of the largest device-local memory heap of the GPU, from
/// `VK_EXT_memory_budget`, which wgpu turns on when the driver has it. [`None`] on another
/// backend than Vulkan, or without the extension.
fn vulkan_memory_budget(device: &wgpu::Device) -> Option<(u64, u64)> {
    use ash::vk;
    // SAFETY: the guard keeps the device alive, and the calls only read the properties of its
    // physical device.
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
    if !hal.enabled_device_extensions().contains(&ash::ext::memory_budget::NAME) {
        return None;
    }
    let instance = hal.shared_instance();
    // `vkGetPhysicalDeviceMemoryProperties2` is core in Vulkan 1.1.
    if instance.instance_api_version() < vk::API_VERSION_1_1 {
        return None;
    }
    let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
    // SAFETY: the physical device is the device's own, alive while `hal` is held.
    unsafe {
        instance
            .raw_instance()
            .get_physical_device_memory_properties2(hal.raw_physical_device(), &mut properties)
    };
    let memory = properties.memory_properties;
    let heaps = &memory.memory_heaps[..(memory.memory_heap_count as usize).min(vk::MAX_MEMORY_HEAPS)];
    let largest = (0..heaps.len())
        .filter(|&heap| heaps[heap].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .max_by_key(|&heap| heaps[heap].size)?;
    (budget.heap_budget[largest] > 0).then_some((budget.heap_budget[largest], budget.heap_usage[largest]))
}

/// The lines of the memory report: the GPU memory of wgpu's allocator (`generate_allocator_report`:
/// gpu-allocator on Vulkan and on Direct3D 12; [`None`] on a backend without it), by the kind
/// of object, and the counts of wgpu's objects and of the memory they hold (wgpu's `counters`).
pub fn memory_lines(device: &wgpu::Device) -> Vec<String> {
    let mut lines = match device.generate_allocator_report() {
        Some(report) => {
            let allocations: Vec<(&str, u64)> = report
                .allocations
                .iter()
                .map(|allocation| (allocation.name.as_str(), allocation.size))
                .collect();
            allocator_lines(
                &allocations,
                report.blocks.len(),
                report.total_allocated_bytes,
                report.total_reserved_bytes,
            )
        }
        None => vec!["memory: the backend gives no allocator report".to_string()],
    };
    let counters = device.get_internal_counters().hal;
    lines.push(counter_line(
        &[
            ("buffers", counters.buffers.read()),
            // No count of the textures: wgpu-hal 30.0.1 on Vulkan adds to it only for an external
            // texture (`add_raw_texture`) and takes from it at each `destroy_texture`, so it runs
            // below zero. The texture memory below and the allocator's kinds count them.
            ("texture views", counters.texture_views.read()),
            ("bind groups", counters.bind_groups.read()),
            ("bind group layouts", counters.bind_group_layouts.read()),
            ("render pipelines", counters.render_pipelines.read()),
            ("compute pipelines", counters.compute_pipelines.read()),
            ("pipeline layouts", counters.pipeline_layouts.read()),
            ("samplers", counters.samplers.read()),
            ("command encoders", counters.command_encoders.read()),
            ("shader modules", counters.shader_modules.read()),
            ("query sets", counters.query_sets.read()),
            ("fences", counters.fences.read()),
        ],
        counters.buffer_memory.read(),
        counters.texture_memory.read(),
        counters.memory_allocations.read(),
    ));
    lines
}

/// The kinds of allocations that the report names one by one, the largest first; the rest is
/// one sum.
const KINDS_SHOWN: usize = 16;

/// The kind of an allocation: its name (the object's label, or wgpu's "Unlabeled buffer") with
/// each run of digits as `#`, so that the slots and the pages of one kind are one kind.
fn allocation_kind(name: &str) -> String {
    let mut kind = String::with_capacity(name.len());
    let mut in_digits = false;
    for character in name.trim().chars() {
        if character.is_ascii_digit() {
            if !in_digits {
                kind.push('#');
            }
            in_digits = true;
        } else {
            kind.push(character);
            in_digits = false;
        }
    }
    if kind.is_empty() {
        "(no name)".to_string()
    } else {
        kind
    }
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// The allocator's part of the report, from the `(name, bytes)` of each live allocation, the
/// count of the memory blocks, and the totals: one line of the totals, then one line for each
/// kind, the largest first.
fn allocator_lines(allocations: &[(&str, u64)], blocks: usize, allocated: u64, reserved: u64) -> Vec<String> {
    let mut kinds: std::collections::BTreeMap<String, (u64, u32)> = std::collections::BTreeMap::new();
    for &(name, size) in allocations {
        let entry = kinds.entry(allocation_kind(name)).or_default();
        entry.0 += size;
        entry.1 += 1;
    }
    let mut sorted: Vec<(String, (u64, u32))> = kinds.into_iter().collect();
    sorted.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
    let mut lines = vec![format!(
        "memory: wgpu's allocator: {:.1} MB in {} allocations, {:.1} MB reserved in {} blocks ({:.1} MB free in them), {} kinds",
        megabytes(allocated),
        allocations.len(),
        megabytes(reserved),
        blocks,
        megabytes(reserved.saturating_sub(allocated)),
        sorted.len()
    )];
    for (kind, (bytes, count)) in sorted.iter().take(KINDS_SHOWN) {
        lines.push(format!("memory:   {:.1} MB in {count}: {kind}", megabytes(*bytes)));
    }
    if sorted.len() > KINDS_SHOWN {
        let (bytes, count) = sorted[KINDS_SHOWN..]
            .iter()
            .fold((0u64, 0u32), |sum, (_, (bytes, count))| (sum.0 + bytes, sum.1 + count));
        lines.push(format!(
            "memory:   {:.1} MB in {count}: the {} other kinds",
            megabytes(bytes),
            sorted.len() - KINDS_SHOWN
        ));
    }
    lines
}

/// The counts of wgpu's objects (the names and values of `counters`), and the memory of the
/// buffers and the textures and the count of the device memory allocations.
fn counter_line(counts: &[(&str, isize)], buffer_memory: isize, texture_memory: isize, allocations: isize) -> String {
    let objects: Vec<String> = counts.iter().map(|(name, value)| format!("{name} {value}")).collect();
    format!(
        "memory: wgpu's objects: {}; buffer memory {:.1} MB, texture memory {:.1} MB, {allocations} device memory allocations",
        objects.join(", "),
        buffer_memory as f64 / (1024.0 * 1024.0),
        texture_memory as f64 / (1024.0 * 1024.0)
    )
}

/// The largest need of a grow-only buffer since the last memory report (M2 of W719), in bytes:
/// [`Peak::note`] at each change of the need, [`Peak::restart`] after the report.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Peak(u64);

impl Peak {
    /// Keeps `need` when it is the largest since the last restart.
    pub fn note(&mut self, need: u64) {
        self.0 = self.0.max(need);
    }

    /// The largest need since the last restart.
    pub fn bytes(self) -> u64 {
        self.0
    }

    /// Starts again from the need now, after a memory report.
    pub fn restart(&mut self, need: u64) {
        self.0 = need;
    }
}

/// A buffer that only grows, for [`grow_only_line`]: its size, the bytes in use of a pool
/// (none for a buffer that is not a pool), and its peak need since the last memory report, all
/// in bytes.
pub(crate) struct GrowOnly {
    pub(crate) name: &'static str,
    pub(crate) size: u64,
    pub(crate) in_use: Option<u64>,
    pub(crate) peak_need: u64,
}

/// The line of the grow-only buffers in the memory report (M2 of W719), in MiB; the unit is
/// named once, after the first size.
pub(crate) fn grow_only_line(buffers: &[GrowOnly]) -> String {
    let parts: Vec<String> = buffers
        .iter()
        .enumerate()
        .map(|(index, buffer)| {
            let unit = if index == 0 { " MiB" } else { "" };
            let in_use = buffer
                .in_use
                .map_or_else(String::new, |bytes| format!(", in use {:.1}", megabytes(bytes)));
            format!(
                "{} {:.1}{unit}{in_use}, peak need {:.1}",
                buffer.name,
                megabytes(buffer.size),
                megabytes(buffer.peak_need)
            )
        })
        .collect();
    format!("memory: grow-only: {}", parts.join("; "))
}

/// The names of the classes of [`texture_class`].
pub(crate) const TEXTURE_CLASSES: [&str; 5] = ["256 or less", "512", "1024", "2048", "larger"];

/// The class of a texture in the memory report (M3 of W719), by the larger of its width and
/// height: an index into [`TEXTURE_CLASSES`].
pub(crate) fn texture_class(width: u32, height: u32) -> usize {
    match width.max(height) {
        0..=256 => 0,
        257..=512 => 1,
        513..=1024 => 2,
        1025..=2048 => 3,
        _ => 4,
    }
}

/// The line of the game's textures by size in the memory report (M3 of W719): the count and
/// the bytes of each class of [`TEXTURE_CLASSES`], then of the rendered textures, in MiB; the
/// unit is named once, after the first bytes.
pub(crate) fn texture_sizes_line(classes: &[(usize, u64); 5], rendered: (usize, u64)) -> String {
    let parts: Vec<String> = TEXTURE_CLASSES
        .iter()
        .zip(classes)
        .enumerate()
        .map(|(index, (name, (count, bytes)))| {
            let unit = if index == 0 { " MiB" } else { "" };
            format!("{name} {count}, {:.1}{unit}", megabytes(*bytes))
        })
        .collect();
    format!(
        "memory: game textures by the larger side: {}; rendered {}, {:.1}",
        parts.join("; "),
        rendered.0,
        megabytes(rendered.1)
    )
}

#[cfg(test)]
mod box_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_first_refusal_takes_the_turn_and_later_callers_wait_behind_it() {
        // The three callers of the Architect's conditions (D388). `refuse` and
        // `after_request_step` give `turn` the code in progress.
        let first_refusal = turn(0);
        let later_refusal = turn(21);
        let step_that_ended_well = turn(21);
        assert_eq!(first_refusal, Turn::Go);
        assert_eq!(later_refusal, Turn::Wait(21));
        assert_eq!(step_that_ended_well, Turn::Wait(21));
        // A step with no refusal in progress goes on.
        assert_eq!(turn(0), Turn::Go);
    }

    #[test]
    fn the_line_after_the_box_tells_the_time_limit_from_a_click() {
        let at = |seconds: f64| Duration::from_secs_f64(seconds);
        assert_eq!(
            closed_line(at(5.02), 32000, 5),
            "box: closed after 5.0 s, answer 32000: the time limit"
        );
        assert_eq!(
            closed_line(at(5.02), 1, 5),
            "box: closed after 5.0 s, answer 1: the time limit"
        );
        assert_eq!(closed_line(at(2.4), 1, 5), "box: closed after 2.4 s, answer 1: a click");
        assert_eq!(closed_line(at(30.0), 1, 0), "box: closed after 30.0 s, answer 1: a click");
        assert_eq!(
            closed_line(at(0.0), 0, 5),
            "box: closed after 0.0 s, answer 0: no box: the call failed"
        );
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;

    #[test]
    fn the_kinds_of_allocations_join_their_numbered_slots() {
        assert_eq!(allocation_kind("statics pool 12"), "statics pool #");
        assert_eq!(allocation_kind("texture array 3 page 40"), "texture array # page #");
        assert_eq!(allocation_kind("  Unlabeled buffer "), "Unlabeled buffer");
        assert_eq!(allocation_kind(""), "(no name)");
    }

    #[test]
    fn the_report_sums_each_kind_and_shows_the_largest_first() {
        const MB: u64 = 1024 * 1024;
        let allocations = [
            ("statics pool 1", 64 * MB),
            ("statics pool 2", 64 * MB),
            ("shadow map", 16 * MB),
            ("Unlabeled buffer", 2 * MB),
        ];
        let lines = allocator_lines(&allocations, 3, 146 * MB, 200 * MB);
        assert_eq!(lines[0], "memory: wgpu's allocator: 146.0 MB in 4 allocations, 200.0 MB reserved in 3 blocks (54.0 MB free in them), 3 kinds");
        assert_eq!(lines[1], "memory:   128.0 MB in 2: statics pool #");
        assert_eq!(lines[2], "memory:   16.0 MB in 1: shadow map");
        assert_eq!(lines[3], "memory:   2.0 MB in 1: Unlabeled buffer");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn the_kinds_after_the_shown_ones_are_one_sum() {
        let names: Vec<String> = (0..KINDS_SHOWN + 3)
            .map(|index| format!("kind {}", char::from(b'a' + index as u8)))
            .collect();
        let allocations: Vec<(&str, u64)> = names
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), 1000 - index as u64))
            .collect();
        let lines = allocator_lines(&allocations, 1, 0, 0);
        assert_eq!(lines.len(), 1 + KINDS_SHOWN + 1);
        assert!(
            lines.last().unwrap().ends_with(": the 3 other kinds"),
            "{}",
            lines.last().unwrap()
        );
        assert!(lines.last().unwrap().contains(" in 3: "));
    }

    /// A real device (Vulkan, else any): the report names two labelled objects by their kind
    /// and counts them. Needs a GPU: `cargo test -p nirender-host -- --ignored memory`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_device_reports_its_allocations_by_kind_and_counts_its_objects() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map(crate::queue::Queue::pair)
            .expect("a device");
        let _buffer = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("memory test pool 7"),
            size: 4 << 20,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let _texture = device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("memory test page 3"),
            size: wgpu::Extent3d {
                width: 256,
                height: 256,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let lines = memory_lines(&device);
        for line in &lines {
            println!("{line}");
        }
        assert!(lines.iter().any(|line| line.ends_with(": memory test pool #")), "{lines:?}");
        assert!(lines.iter().any(|line| line.ends_with(": memory test page #")), "{lines:?}");
        // wgpu's own buffers count too (its zero-init and staging buffers).
        let objects = lines.last().unwrap();
        let buffers: isize = objects
            .split("buffers ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        assert!(buffers >= 1 && !objects.contains("texture memory 0.0 MB"), "{objects}");
    }

    #[test]
    fn the_counter_line_names_each_count() {
        let line = counter_line(&[("buffers", 12), ("bind groups", 3)], 2 * 1024 * 1024, 0, 7);
        assert_eq!(line, "memory: wgpu's objects: buffers 12, bind groups 3; buffer memory 2.0 MB, texture memory 0.0 MB, 7 device memory allocations");
    }

    const MIB: u64 = 1 << 20;

    #[test]
    fn the_budget_switch_replaces_only_a_real_budget_and_keeps_the_use() {
        let real = Some((12_000 * MIB, 900 * MIB));
        assert_eq!(apply_budget_switch(real, None), real);
        assert_eq!(apply_budget_switch(real, Some(2048)), Some((2048 * MIB, 900 * MIB)));
        assert_eq!(apply_budget_switch(None, Some(2048)), None);
        assert_eq!(apply_budget_switch(None, None), None);
    }

    #[test]
    fn the_budget_line_names_the_driver_and_the_switch() {
        let real = Some((11_878 * MIB + MIB / 2, 1_024 * MIB));
        assert_eq!(
            budget_line(real, None),
            "gpu budget: the driver's budget 11878.5 MiB, 1024.0 MiB in use"
        );
        assert_eq!(
            budget_line(real, Some(2048)),
            "gpu budget: MGE_XE_GPU_BUDGET_MB gives 2048 MiB in place of the driver's 11878.5 MiB (1024.0 MiB in use)"
        );
        assert_eq!(budget_line(None, None), "gpu budget: the driver gives no budget");
        assert_eq!(
            budget_line(None, Some(2048)),
            "gpu budget: the driver gives no budget; MGE_XE_GPU_BUDGET_MB is not used"
        );
    }

    #[test]
    fn the_grow_only_line_gives_each_size_and_peak_need() {
        let tenths = |tenths: u64| tenths * MIB / 10;
        let buffers = [
            GrowOnly {
                name: "draw records",
                size: tenths(1572),
                in_use: None,
                peak_need: tenths(123),
            },
            GrowOnly {
                name: "morph targets",
                size: 256 * MIB,
                in_use: None,
                peak_need: tenths(1401),
            },
            GrowOnly {
                name: "game vertices",
                size: 256 * MIB,
                in_use: Some(tenths(1816)),
                peak_need: 190 * MIB,
            },
            GrowOnly {
                name: "game indexes",
                size: 48 * MIB,
                in_use: Some(tenths(428)),
                peak_need: 44 * MIB,
            },
        ];
        assert_eq!(
            grow_only_line(&buffers),
            "memory: grow-only: draw records 157.2 MiB, peak need 12.3; morph targets 256.0, peak need 140.1; \
             game vertices 256.0, in use 181.6, peak need 190.0; game indexes 48.0, in use 42.8, peak need 44.0"
        );
    }

    #[test]
    fn the_peak_keeps_the_largest_need_and_restarts_from_the_need_now() {
        let mut peak = Peak::default();
        peak.note(10);
        peak.note(40);
        peak.note(25);
        assert_eq!(peak.bytes(), 40);
        // After a report the peak starts again from the need now, also when it is lower.
        peak.restart(25);
        assert_eq!(peak.bytes(), 25);
        peak.note(30);
        peak.note(5);
        assert_eq!(peak.bytes(), 30);
    }

    #[test]
    fn a_texture_goes_in_the_class_of_its_larger_side() {
        assert_eq!(TEXTURE_CLASSES[texture_class(256, 512)], "512");
        assert_eq!(TEXTURE_CLASSES[texture_class(2048, 2048)], "2048");
        assert_eq!(TEXTURE_CLASSES[texture_class(4096, 1024)], "larger");
        assert_eq!(TEXTURE_CLASSES[texture_class(256, 256)], "256 or less");
        assert_eq!(TEXTURE_CLASSES[texture_class(257, 1)], "512");
        assert_eq!(TEXTURE_CLASSES[texture_class(1, 1025)], "2048");
    }

    #[test]
    fn the_texture_line_gives_each_class_and_the_rendered_ones() {
        let tenths = |tenths: u64| tenths * MIB / 10;
        let classes = [
            (4120, tenths(612)),
            (1210, tenths(1205)),
            (480, tenths(1803)),
            (60, tenths(951)),
            (4, 21 * MIB),
        ];
        assert_eq!(
            texture_sizes_line(&classes, (312, tenths(205))),
            "memory: game textures by the larger side: 256 or less 4120, 61.2 MiB; 512 1210, 120.5; \
             1024 480, 180.3; 2048 60, 95.1; larger 4, 21.0; rendered 312, 20.5"
        );
    }
}

#[cfg(test)]
mod submission_tests {
    use super::*;
    use std::time::Duration;

    /// A real device: after a submit, `last_submission` has an index, and a wait for it with a time
    /// limit ends. Needs a GPU: `cargo test -p nirender-host -- --ignored submission`.
    #[test]
    #[ignore = "needs a GPU with Direct3D 12"]
    fn direct3d_12_gives_a_memory_budget() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::DX12;
        let instance = wgpu::Instance::new(descriptor);
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, _queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        let (budget, used) = super::driver_memory_budget(&device).expect("a budget");
        assert!(budget > 256 << 20 && used < budget, "budget {budget}, used {used}");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn the_last_submission_can_be_waited_for() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map(crate::queue::Queue::pair)
            .expect("a device");
        let first = submit(&queue, [device.create_command_encoder(&Default::default()).finish()]).expect("the submit runs");
        let wait_for = |index: Option<wgpu::SubmissionIndex>| {
            device.poll(wgpu::PollType::Wait {
                submission_index: index,
                timeout: Some(Duration::from_secs(10)),
            })
        };
        assert!(wait_for(Some(first)).is_ok());
        let second = submit(&queue, [device.create_command_encoder(&Default::default()).finish()]);
        let last = last_submission().expect("a submit was made");
        assert!(wait_for(Some(last)).is_ok());
        drop(second);
    }
}

#[cfg(test)]
mod kept_view_tests {
    use super::*;

    /// W890: a pair keeps the groups of two buffers that take turns, and a third buffer takes the
    /// place of the one that was not used last. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_kept_pair_keeps_two_groups_that_take_turns() {
        use crate::objects::Create;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map(crate::queue::Queue::pair)
            .expect("a device");
        let layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kept pair test"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let buffers = [(); 3].map(|_| {
            device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("kept pair test"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM,
                mapped_at_creation: false,
            })
        });
        let mut pair = KeptPair::default();
        let mut group = |buffer: usize| {
            pair.get(
                &device,
                &wgpu::BindGroupDescriptor {
                    label: Some("kept pair test"),
                    layout: &layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffers[buffer].as_entire_binding(),
                    }],
                },
            )
        };
        let (first, second) = (group(0), group(1));
        assert!(first != second);
        for _ in 0..3 {
            assert!(group(0) == first && group(1) == second);
        }
        let third = group(2);
        assert!(group(1) == second && group(2) == third, "the last used group stays");
        assert!(group(0) != first, "the group of the first buffer went");
    }

    /// The kept view (W820): the same texture and aspect give the same view, as the blend pass
    /// with one sample needs for its kept group; another aspect or another texture gives a new
    /// one. Needs a GPU: `cargo test -p nirender-host -- --ignored kept_view`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_kept_view_stays_for_the_same_texture_and_aspect() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map(crate::queue::Queue::pair)
            .expect("a device");
        let depth = || {
            crate::objects::Create::counted_texture(
                &device,
                &wgpu::TextureDescriptor {
                    label: Some("kept view test"),
                    size: wgpu::Extent3d {
                        width: 4,
                        height: 4,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: crate::data::DEPTH_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        };
        let (first, second) = (depth(), depth());
        let mut kept = KeptView::default();
        let depth_only = kept.get_aspect(&first, wgpu::TextureAspect::DepthOnly).clone();
        assert!(*kept.get_aspect(&first, wgpu::TextureAspect::DepthOnly) == depth_only);
        let whole = kept.get(&first).clone();
        assert!(whole != depth_only, "another aspect: another view");
        assert!(
            *kept.get_aspect(&second, wgpu::TextureAspect::All) != whole,
            "another texture: another view"
        );
    }
}
