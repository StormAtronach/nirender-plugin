//! The errors of the GPU, and the counts of two kinds of work, for the whole program (it has
//! one device).
//!
//! - wgpu ends the program at an error that no error scope takes. Here the log names the
//!   error (with the label of the object) and the program goes on: the draw or the pass that
//!   has the error does nothing.
//! - A lost device (a reset of the driver) ends all drawing. The log says so, and the live
//!   loop tells the game process (`live.rs`), whose plugin saves the game and shows the box.
//! - `submit` and `frame_group` count the submits to the queue and the bind groups that are
//!   made for one frame, with their CPU time, for the marks of a scenario.
//! - `memory_lines` reports the GPU memory that wgpu's allocator holds, by the kind of object
//!   (its label), and the counts of wgpu's objects, for a long run (risk 43, the growth of the
//!   helper's memory; `MGE_XE_MEMORY_MINUTES`).

use crate::objects::Create;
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
static SUBMITS: AtomicU64 = AtomicU64::new(0);
static SUBMIT_NANOS: AtomicU64 = AtomicU64::new(0);
static GROUPS: AtomicU64 = AtomicU64::new(0);
static GROUP_NANOS: AtomicU64 = AtomicU64::new(0);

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

/// Destroys the device, and its loss is handled as a real one: the test of the loss. The poll
/// gives the loss to the callback, as a submit or a poll does with a real loss.
pub fn test_loss(device: &wgpu::Device) {
    TEST_LOSS.store(true, Ordering::Relaxed);
    device.destroy();
    let _ = device.poll(wgpu::PollType::Poll);
    // The callback can come later than the poll (wgpu 30, a test of 2026-10-21): the loss
    // counts from here, as it would for the driver's own report.
    if !LOST.swap(true, Ordering::Relaxed) {
        println!("gpu: the device is lost (the test)");
    }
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

/// `queue.submit`, counted. [`None`] when the submission failed (wgpu 31): wgpu gives that error
/// to the handler of [`watch`] as well, so it counts in [`errors`] once, and the index of the last
/// submit stays.
pub fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(
    queue: &wgpu::Queue,
    buffers: I,
) -> Option<wgpu::SubmissionIndex> {
    let start = Instant::now();
    let index = queue.submit(buffers);
    SUBMITS.fetch_add(1, Ordering::Relaxed);
    SUBMIT_NANOS.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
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

/// `device.create_bind_group`, counted: for a bind group that is made for one frame. Its
/// object counts at the line of the caller ([`crate::objects`]).
#[track_caller]
pub fn frame_group(device: &wgpu::Device, descriptor: &wgpu::BindGroupDescriptor) -> wgpu::BindGroup {
    let start = Instant::now();
    let group = device.counted_bind_group(descriptor);
    GROUPS.fetch_add(1, Ordering::Relaxed);
    GROUP_NANOS.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    group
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
        let same = self.kept.as_ref().is_some_and(|kept| {
            kept.layout == *descriptor.layout
                && kept.bound.as_ref().is_some_and(|bound| {
                    bound.len() == descriptor.entries.len()
                        && bound
                            .iter()
                            .zip(descriptor.entries)
                            .all(|((binding, bound), entry)| *binding == entry.binding && bound.is(&entry.resource))
                })
        });
        if !same {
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
}

/// The whole view of a texture, kept while the texture stays the same: a call with the same
/// texture makes no view ([`crate::objects`]).
#[derive(Default)]
pub struct KeptView {
    kept: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl KeptView {
    /// The view of `texture`: the kept one for the same texture, else a new one, which is kept.
    /// A new view counts at the line of the caller ([`crate::objects`]).
    #[track_caller]
    pub fn get(&mut self, texture: &wgpu::Texture) -> &wgpu::TextureView {
        if self.kept.as_ref().is_none_or(|(kept, _)| kept != texture) {
            let view = crate::objects::CreateView::counted_view(texture, &Default::default());
            self.kept = Some((texture.clone(), view));
        }
        &self.kept.as_ref().expect("a view, kept or made above").1
    }
}

/// Why a pass on the game's targets opened (`Player::open_pass`), for the census of the passes.
#[derive(Clone, Copy)]
pub enum PassReason {
    FrameStart,
    Flush,
    Target,
    Clear,
    WorldStart,
    AfterCopy,
    AfterExtension,
}

/// The names of [`PassReason`], in its order.
pub const PASS_REASONS: [&str; 7] = [
    "the frame's start",
    "a flush",
    "a target",
    "a clear",
    "the world's start",
    "after a copy",
    "after the extension",
];

static PASSES: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
static BEGUN_PASSES: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
static DRAWN_PASSES: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
static TABLE_PASSES: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
static ARRAY_BINDS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The number of counts in [`passes`].
pub const PASS_COUNTS: usize = 33;

/// Who bound the group of the texture arrays, for the census of the passes.
#[derive(Clone, Copy)]
pub enum BindOrigin {
    /// A draw of the game (`Player::issue`).
    Game,
    /// The table's draws in the game's pass (the main view, the sorted blends).
    Table,
    /// A replay for the extension: its own passes (the reflection, the shadows) or its calls.
    Replay,
    /// A draw of the game before the world or after the post chain, with the small group of
    /// its own textures (`Renderer::small_array_group`).
    Small,
}

/// A pass on the game's targets was asked for.
pub fn note_pass(reason: PassReason) {
    PASSES[reason as usize].fetch_add(1, Ordering::Relaxed);
}

/// A pass on the game's targets began (`Player::begin_pass`). `reason`: that of the last ask
/// for it.
pub fn note_pass_begun(reason: PassReason) {
    BEGUN_PASSES[reason as usize].fetch_add(1, Ordering::Relaxed);
}

/// A pass on the game's targets ended with a draw of the game or of the table; `table`: with
/// a draw of the table.
pub fn note_drawn_pass(reason: PassReason, table: bool) {
    DRAWN_PASSES[reason as usize].fetch_add(1, Ordering::Relaxed);
    if table {
        TABLE_PASSES[reason as usize].fetch_add(1, Ordering::Relaxed);
    }
}

/// A pass of another part opened: a copy, a merge, the overlay, the map tiles, the extension's
/// own passes. `name`: the part's name in the census and in the pass report
/// ([`crate::pass_report`]); the name of its GPU stamp where it has one.
pub fn note_other_pass(name: &'static str) {
    crate::pass_report::note_other_pass(name);
}

/// A pass of another part opened inside a part that notes itself: the census counts it by
/// `name`, the pass report has no part for it ([`crate::pass_report::note_inner_pass`]).
pub fn note_inner_pass(name: &'static str) {
    crate::pass_report::note_inner_pass(name);
}

/// The bind group of the texture arrays was set in a pass.
pub fn note_array_bind(origin: BindOrigin) {
    ARRAY_BINDS[origin as usize].fetch_add(1, Ordering::Relaxed);
}

/// The census of the passes since the start, by [`PassReason`]: the passes asked for (0..7),
/// begun (7..14), with a draw (14..21) and with a draw of the table (21..28); then the other
/// passes (the sum of [`crate::pass_report`]'s passes by name), and the binds of the texture arrays by [`BindOrigin`] (29..33).
pub fn passes() -> [u64; PASS_COUNTS] {
    let mut out = [0u64; PASS_COUNTS];
    for (slot, count) in out
        .iter_mut()
        .zip(PASSES.iter().chain(&BEGUN_PASSES).chain(&DRAWN_PASSES).chain(&TABLE_PASSES))
    {
        *slot = count.load(Ordering::Relaxed);
    }
    out[28] = crate::pass_report::passes().values().sum();
    for (slot, count) in out[29..].iter_mut().zip(ARRAY_BINDS.iter()) {
        *slot = count.load(Ordering::Relaxed);
    }
    out
}

/// The census as a line of the log: `delta` against the counts at the last mark, and `named`,
/// the other passes by name against the same mark, for `frames` frames.
pub fn pass_line(delta: &[u64; PASS_COUNTS], named: &[(&str, u64)], frames: u64) -> String {
    let per = |n: u64| n as f64 / frames.max(1) as f64;
    let others: Vec<String> = named
        .iter()
        .filter(|(_, n)| *n != 0)
        .map(|(name, n)| format!("{name} {:.2}", per(*n)))
        .collect();
    let part = |counts: &[u64]| {
        let reasons: Vec<String> = PASS_REASONS
            .iter()
            .zip(counts)
            .filter(|(_, n)| **n != 0)
            .map(|(name, n)| format!("{name} {:.2}", per(*n)))
            .collect();
        format!("{:.2} ({})", per(counts.iter().sum()), reasons.join(", "))
    };
    format!(
        "passes: on the game's targets for each frame {} asked for, {} begun, {} with a draw, {} with a draw of the table; {:.2} other passes ({}); {:.2} binds of the whole texture arrays ({:.2} by the game's draws, {:.2} by the table, {:.2} by the replays), {:.2} binds of a small group",
        part(&delta[..7]),
        part(&delta[7..14]),
        part(&delta[14..21]),
        part(&delta[21..28]),
        per(delta[28]),
        others.join(", "),
        per(delta[29] + delta[30] + delta[31]),
        per(delta[29]),
        per(delta[30]),
        per(delta[31]),
        per(delta[32])
    )
}

/// The counts since the start: submits and their nanoseconds, bind groups made for a frame
/// and their nanoseconds.
pub fn work() -> [u64; 4] {
    [
        SUBMITS.load(Ordering::Relaxed),
        SUBMIT_NANOS.load(Ordering::Relaxed),
        GROUPS.load(Ordering::Relaxed),
        GROUP_NANOS.load(Ordering::Relaxed),
    ]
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
    let caption = wide("MGE XE");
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

/// The budget and the use of this process of the largest device-local memory heap of the GPU,
/// from `VK_EXT_memory_budget`, which wgpu turns on when the driver has it. [`None`] on another
/// backend than Vulkan, or without the extension. The same function as `memory_budget` of the
/// helper's `statics.rs` (render-link); one function for both crates is a follow-up of W762.
pub(crate) fn memory_budget(device: &wgpu::Device) -> Option<(u64, u64)> {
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
        let (device, _queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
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
}

#[cfg(test)]
mod submission_tests {
    use super::*;
    use std::time::Duration;

    /// A real device: after a submit, `last_submission` has an index, and a wait for it with a time
    /// limit ends. Needs a GPU: `cargo test -p nirender-host -- --ignored submission`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_last_submission_can_be_waited_for() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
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
