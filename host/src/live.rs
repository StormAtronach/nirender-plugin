//! The live mode: the records come from a ring in shared memory while the game runs, and
//! the frames go into a window.

use crate::objects::{Create, CreateSurfaceView, CreateView};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};
use winit::raw_window_handle::{RawWindowHandle, Win32WindowHandle};
use winit::window::{Window, WindowId};

use super::{copy_picture, option, save_picture, switches, target_texture, Player, Renderer, Status};

extern "system" {
    fn OpenFileMappingA(access: u32, inherit: i32, name: *const u8) -> isize;
    fn MapViewOfFile(mapping: isize, access: u32, offset_high: u32, offset_low: u32, bytes: usize) -> *mut u8;
    fn UnmapViewOfFile(base: *const u8) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn IsWindow(window: isize) -> i32;
    fn GetClientRect(window: isize, rect: *mut [i32; 4]) -> i32;
    fn OpenEventA(access: u32, inherit: i32, name: *const u8) -> isize;
    fn SetEvent(event: isize) -> i32;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn WaitForMultipleObjects(count: u32, handles: *const isize, all: i32, milliseconds: u32) -> u32;
    fn CreateWaitableTimerExW(security: *const u8, name: *const u16, flags: u32, access: u32) -> isize;
    fn SetWaitableTimer(timer: isize, due: *const i64, period: i32, routine: usize, argument: usize, resume: i32) -> i32;
}

/// The result of [`WaitForSingleObject`] when the event ended the wait.
const WAIT_OBJECT_0: u32 = 0;
/// The time limit of a wait for a record, in the 100 ns units of [`SetWaitableTimer`]: 1 ms.
const RECORD_WAIT_LIMIT: i64 = 10_000;

/// The wait for a record on the ring's event, 1 ms at most ([`Ring::wait_for_record`]). The
/// limit is a high-resolution waitable timer, waited together with the event. This program
/// does not raise the timer resolution, so a plain 1 ms limit of [`WaitForSingleObject`] ends at
/// the next tick of the system timer, up to 15.6 ms later. Where the system refuses the
/// timer's flag, the wait is the plain one.
struct RecordWait {
    /// The event the plugin sets after a write while this program waits; 0 without one.
    event: isize,
    /// The timer of the limit; 0 when the system refused it (or with no event).
    timer: isize,
}

impl RecordWait {
    fn new(event: isize) -> RecordWait {
        let timer = if event == 0 {
            0
        } else {
            // CREATE_WAITABLE_TIMER_HIGH_RESOLUTION (2), TIMER_ALL_ACCESS. Not a manual-reset
            // timer: a wait takes its signal.
            // SAFETY: no name and no security attributes; a refusal gives 0.
            unsafe { CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 2, 0x1F_0003) }
        };
        RecordWait { event, timer }
    }

    /// What the wait is, for the log.
    fn kind(&self) -> &'static str {
        match (self.event, self.timer) {
            (0, _) => "a yield (the plugin has no event)",
            (_, 0) => "the plain wait (the system refused the high-resolution timer)",
            _ => "a high-resolution timer",
        }
    }

    /// Waits on the event, 1 ms at most. True when the event ended the wait, false at the limit.
    fn wait(&self) -> bool {
        // SAFETY: the event and the timer are handles that this program opened and never closes.
        unsafe {
            let due = -RECORD_WAIT_LIMIT;
            if self.timer == 0 || SetWaitableTimer(self.timer, &due, 0, 0, 0, 0) == 0 {
                return WaitForSingleObject(self.event, 1) == WAIT_OBJECT_0;
            }
            // The event is first: when both are signalled, the wait gives the lowest index.
            let handles = [self.event, self.timer];
            WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) == WAIT_OBJECT_0
        }
    }
}

// The layout of the HEADER record and of the shared memories of a stream: their one home,
// shared with the plugin.
use super::stream_format::{
    HEADER_HEIGHT_AT, HEADER_WIDTH_AT, HEADER_WINDOW_AT, MESSAGES_CAPACITY, MESSAGES_HEAD, MESSAGES_MAGIC, MESSAGES_MEMORY,
    MESSAGES_READ, MESSAGES_WRITTEN, READ_EVENT, RECORDS_EVENT, REPLY_CAPACITY, REPLY_HEAD, REPLY_HEIGHT, REPLY_REQUEST,
    REPLY_WIDTH, RING_ACTOR_SHADOWS, RING_BUSY, RING_CAPACITY, RING_CLOSED, RING_DONE_AT, RING_DONE_TIME, RING_GAME_WAITING,
    RING_HEAD, RING_MAGIC, RING_NEXT_START, RING_READ, RING_SHADOW_REACH, RING_SHADOW_SWEEP, RING_TAKES, RING_WAITING,
    RING_WRITTEN, SHOWN_EVENT, TILES_MEMORY, TILE_BYTES, TILE_HEAD, TILE_HEIGHT, TILE_SLOTS, TILE_TICKET, TILE_WIDTH,
};

/// The word [`RING_ENDING`](super::stream_format::RING_ENDING) of the ring head, or null
/// before the ring is open: [`announce_exit`] writes it from any thread.
static ENDING_WORD: AtomicPtr<AtomicU32> = AtomicPtr::new(std::ptr::null_mut());

/// Tells the plugin that this program ends with `code` on purpose: its limits then follow the
/// code (`stream_format::limit`), not the read counter. Without a ring (a replay, the program
/// on its own) it does nothing.
pub(crate) fn announce_exit(code: u32) {
    let word = ENDING_WORD.load(Ordering::Acquire);
    if !word.is_null() {
        // SAFETY: the pointer is into the head of the ring, which stays mapped until the end
        // of the program (the ring is never unmapped), and is 4-aligned for the AtomicU32.
        unsafe { (*word).store(code, Ordering::Release) };
    }
}

/// What the wait for a record does after a look that found none.
#[derive(Clone, Copy, PartialEq, Debug)]
enum LookAction {
    /// A yield, then the next look.
    Yield,
    /// The game writes its frame: the looks with a yield start again.
    Again,
    /// A block on the ring's event.
    Block,
}

/// The looks with a yield before a block: `today` (`MGE_XE_WAIT_YIELDS`, 256) for the wait of
/// today; 0 with the wake for a batch (`NIRENDER_WAKE_BATCH`), as the game then wakes this
/// program for its batches. While a tile read is in progress the wait of today stays, because
/// this program gives the game the tile's pixels only between its looks.
fn look_yields(today: u32, wake_batch: bool, tile_reads_open: bool) -> u32 {
    if wake_batch && !tile_reads_open {
        0
    } else {
        today
    }
}

/// The action after the `looks`-th look with no record (from 1), with `yields` looks that
/// yield (`MGE_XE_WAIT_YIELDS`, 256): `yields` yields, then a block, or the yields again
/// while the game writes (`game_writes`, read only then). With 0 the wait blocks at once.
fn look_action(looks: u32, yields: u32, game_writes: impl FnOnce() -> bool) -> LookAction {
    if looks <= yields {
        LookAction::Yield
    } else if yields > 0 && game_writes() {
        LookAction::Again
    } else {
        LookAction::Block
    }
}

/// Where the game is when this program has no record: [`Ring::game_phase`].
#[derive(Clone, Copy, PartialEq)]
enum GamePhase {
    Writes,
    BetweenFrames,
    Waiting,
    Long,
    NoPacing,
}

struct Ring {
    base: *mut u8,
    capacity: u64,
    /// The wait on the event the plugin sets when it writes while this program waits; its
    /// event is 0 with a plugin that has none (this program then yields instead).
    record: RecordWait,
    /// The event `<ring>-shown` of the pacing, set when this program has shown a frame; 0
    /// without the pacing.
    shown_event: isize,
    /// The event `<ring>-read`, set after a read while the game says it waits for one
    /// ([`RING_GAME_WAITING`]); 0 with a plugin that has none (the game's wait then ends by
    /// its own time limit).
    read_event: isize,
}

impl Ring {
    /// Opens the ring that the plugin made. Waits for it for some seconds.
    fn open(name: &str) -> Ring {
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        let start = Instant::now();
        loop {
            // FILE_MAP_ALL_ACCESS
            let mapping = unsafe { OpenFileMappingA(0xF001F, 0, text.as_ptr()) };
            if mapping != 0 {
                let base = unsafe { MapViewOfFile(mapping, 0xF001F, 0, 0, 0) };
                assert!(!base.is_null(), "the shared memory does not map");
                assert_eq!(unsafe { (base as *const u32).read() }, RING_MAGIC, "not a ring of the plugin");
                let capacity = unsafe { (base.add(RING_CAPACITY) as *const u32).read() } as u64;
                // EVENT_ALL_ACCESS.
                let mut event_name = format!("{name}{RECORDS_EVENT}").into_bytes();
                event_name.push(0);
                let event = unsafe { OpenEventA(0x1F0003, 0, event_name.as_ptr()) };
                let mut shown_name = format!("{name}{SHOWN_EVENT}").into_bytes();
                shown_name.push(0);
                let shown_event = unsafe { OpenEventA(0x1F0003, 0, shown_name.as_ptr()) };
                let mut read_name = format!("{name}{READ_EVENT}").into_bytes();
                read_name.push(0);
                // SAFETY: the name is a NUL-ended byte string that lives for the call; a
                // missing event gives 0, which the reader tests before each use.
                let read_event = unsafe { OpenEventA(0x1F0003, 0, read_name.as_ptr()) };
                // SAFETY: the offset of the word is inside the mapped head of the ring.
                ENDING_WORD.store(
                    unsafe { base.add(super::stream_format::RING_ENDING) }.cast(),
                    Ordering::Release,
                );
                // SAFETY: as above; the offset 76 of the word is 4-aligned within the head, as
                // an `AtomicU32` needs. The `Ring` has no `Drop`: the head stays mapped.
                super::watchdog::set_allowance_word(unsafe { base.add(super::stream_format::RING_ALLOWANCE) }.cast());
                return Ring {
                    base,
                    capacity,
                    record: RecordWait::new(event),
                    shown_event,
                    read_event,
                };
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "no shared memory with the name {name}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Tells the plugin the classes of the game that the helper draws itself, and the
    /// reach of the shadow map, the way of its shadows and the distance of the actors' shadows.
    fn set_takes(&self, classes: u32, shadow_reach: f32, sweep: [f32; 3], actor_shadows: f32) {
        let word = |offset: usize, value: u32| unsafe {
            (*(self.base.add(offset) as *const std::sync::atomic::AtomicU32)).store(value, Ordering::Release);
        };
        word(RING_TAKES, classes);
        word(RING_SHADOW_REACH, shadow_reach.to_bits());
        for (i, value) in sweep.iter().enumerate() {
            word(RING_SHADOW_SWEEP + i * 4, value.to_bits());
        }
        word(RING_ACTOR_SHADOWS, actor_shadows.to_bits());
    }

    fn counter(&self, offset: usize) -> &AtomicU64 {
        unsafe { &*(self.base.add(offset) as *const AtomicU64) }
    }

    /// Tells the plugin that a frame is shown, for its pacing: the bytes read up to the end
    /// of the frame, the time (ticks of the performance counter) and the busy time of this
    /// program for a frame, in microseconds.
    fn shown(&self, time: i64, busy_us: u32) {
        let read = self.counter(RING_READ).load(Ordering::Relaxed);
        unsafe { (*(self.base.add(RING_BUSY) as *const std::sync::atomic::AtomicU32)).store(busy_us, Ordering::Release) };
        self.counter(RING_DONE_TIME).store(time as u64, Ordering::Release);
        self.counter(RING_DONE_AT).store(read, Ordering::Release);
        if self.shown_event != 0 {
            unsafe { SetEvent(self.shown_event) };
        }
    }

    /// Where the game is, by the start of its frame from the pacing: it writes a frame (from
    /// 0.5 ms before its start, for 50 ms at most), it is between two frames, it waits for the
    /// start of its next frame, or it writes for longer (a load), or there is no pacing. While
    /// it writes, the next record comes soon and this program waits awake, so that its core
    /// does not go to sleep between the records.
    fn game_phase(&self) -> GamePhase {
        let start =
            unsafe { (*(self.base.add(RING_NEXT_START) as *const std::sync::atomic::AtomicI64)).load(Ordering::Acquire) };
        let rate = super::overlay::ticks_per_second();
        let now = super::overlay::ticks();
        match start {
            0 => GamePhase::NoPacing,
            i64::MAX => GamePhase::BetweenFrames,
            start if now < start - rate / 2000 => GamePhase::Waiting,
            start if now > start + rate / 20 => GamePhase::Long,
            _ => GamePhase::Writes,
        }
    }

    fn closed(&self) -> bool {
        unsafe { (self.base.add(RING_CLOSED) as *const u32).read_volatile() != 0 }
    }

    /// Waits for a record, 1 ms at most: says so in the head of the ring, looks once
    /// more (a write between the look and the wait would be missed otherwise), then
    /// waits on the event, which the plugin sets after a write while the word is set.
    /// The store of the word and the load of the count are SeqCst, as the plugin's
    /// store of the count and load of the word are. Without the event it yields.
    ///
    /// Gives `Some(woken)` after a wait on the event, with `woken` true when the game's event
    /// ended it and false at the time limit; [`None`] when it did not wait.
    fn wait_for_record(&self) -> Option<bool> {
        if self.record.event == 0 {
            std::thread::yield_now();
            return None;
        }
        let waiting = unsafe { &*(self.base.add(RING_WAITING) as *const std::sync::atomic::AtomicU32) };
        waiting.store(1, Ordering::SeqCst);
        let read = self.counter(RING_READ).load(Ordering::Relaxed);
        let woken = (self.counter(RING_WRITTEN).load(Ordering::SeqCst) - read < 8).then(|| self.record.wait());
        waiting.store(0, Ordering::SeqCst);
        woken
    }

    fn copy_out(&self, at: u64, to: &mut [u8]) {
        let start = (at % self.capacity) as usize;
        let first = to.len().min(self.capacity as usize - start);
        unsafe {
            std::ptr::copy_nonoverlapping(self.base.add(RING_HEAD + start), to.as_mut_ptr(), first);
            std::ptr::copy_nonoverlapping(self.base.add(RING_HEAD), to.as_mut_ptr().add(first), to.len() - first);
        }
    }

    /// Takes the next record out of the ring into `data`. Returns its tag, or [`None`] when
    /// the ring has no complete record.
    fn pop(&self, data: &mut Vec<u8>) -> Option<u32> {
        let read = self.counter(RING_READ).load(Ordering::Relaxed);
        let available = self.counter(RING_WRITTEN).load(Ordering::Acquire) - read;
        if available < 8 {
            return None;
        }
        let mut head = [0u8; 8];
        self.copy_out(read, &mut head);
        let tag = u32::from_le_bytes(head[0..4].try_into().unwrap());
        let length = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
        data.resize(length, 0);
        self.copy_out(read + 8, data);
        self.counter(RING_READ).store(read + 8 + length as u64, Ordering::SeqCst);
        // The game waits for a read: wake it. The store above and this load are SeqCst, as
        // the game's store of the word and its load of the count are, so that one of the
        // two sides sees the other's store.
        // SAFETY: `base` maps the ring's head of RING_HEAD bytes for the life of the Ring, the
        // word at RING_GAME_WAITING is 4-aligned inside it, and the game writes it only
        // through an atomic of the same size.
        let game_waiting = unsafe { &*(self.base.add(RING_GAME_WAITING) as *const std::sync::atomic::AtomicU32) };
        if self.read_event != 0 && game_waiting.load(Ordering::SeqCst) != 0 {
            // SAFETY: the event is a handle that OpenEventA gave and that is not closed while
            // the Ring lives.
            unsafe { SetEvent(self.read_event) };
        }
        Some(tag)
    }
}

/// The reply memory (its layout: `stream_format`, `REPLY_*`).
struct Reply {
    /// The name of the ring.
    name: String,
    mapping: isize,
    base: *mut u8,
    generation: u32,
}

impl Reply {
    fn open(name: &str) -> Option<Reply> {
        let (mapping, base) = Reply::map(name, 0)?;
        Some(Reply {
            name: name.to_string(),
            mapping,
            base,
            generation: 0,
        })
    }

    /// The memory of the generation `generation` (`stream_format::reply_memory_name`).
    fn map(name: &str, generation: u32) -> Option<(isize, *mut u8)> {
        let mut text = super::stream_format::reply_memory_name(name, generation).into_bytes();
        text.push(0);
        let mapping = unsafe { OpenFileMappingA(0xF001F, 0, text.as_ptr()) };
        if mapping == 0 {
            return None;
        }
        let base = unsafe { MapViewOfFile(mapping, 0xF001F, 0, 0, 0) };
        if base.is_null() {
            unsafe { CloseHandle(mapping) };
            return None;
        }
        Some((mapping, base))
    }

    /// Answers in the memory of the generation of the request. Pixels that do not fit get
    /// their width and height and no pixels: the plugin makes a larger memory and asks again.
    fn answer(&mut self, request: u32, generation: u32, width: u32, height: u32, pixels: &[u8]) {
        if generation != self.generation {
            let Some((mapping, base)) = Reply::map(&self.name, generation) else {
                println!("reply: no reply memory of the generation {generation}: the read {request} has no answer");
                return;
            };
            unsafe {
                UnmapViewOfFile(self.base);
                CloseHandle(self.mapping);
            }
            (self.mapping, self.base, self.generation) = (mapping, base, generation);
        }
        let capacity = unsafe { (self.base.add(REPLY_CAPACITY) as *const u32).read_volatile() } as usize;
        let pixels = if pixels.len() > capacity { &[][..] } else { pixels };
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.base.add(REPLY_HEAD), pixels.len());
            (self.base.add(REPLY_WIDTH) as *mut u32).write_volatile(width);
            (self.base.add(REPLY_HEIGHT) as *mut u32).write_volatile(height);
            (*(self.base.add(REPLY_REQUEST) as *const std::sync::atomic::AtomicU32)).store(request, Ordering::Release);
        }
    }
}

/// The live mode prints what the helper holds once in this many frames (about 5 minutes at
/// 60 frames a second).
const HELD_EVERY_FRAMES: u32 = 18_000;

/// The tile memory of a stream, which the plugin makes (its layout: `stream_format`,
/// `TILE_*`). The ticket picks the slot.
struct Tiles {
    base: *mut u8,
}

impl Tiles {
    fn open(name: &str) -> Option<Tiles> {
        let mut text = format!("{name}{TILES_MEMORY}").into_bytes();
        text.push(0);
        let mapping = unsafe { OpenFileMappingA(0xF001F, 0, text.as_ptr()) };
        if mapping == 0 {
            return None;
        }
        let base = unsafe { MapViewOfFile(mapping, 0xF001F, 0, 0, 0) };
        (!base.is_null()).then_some(Tiles { base })
    }

    fn answer(&self, ticket: u32, width: u32, height: u32, pixels: &[u8]) {
        let (width, height, pixels) = if pixels.len() > TILE_BYTES {
            (0, 0, &[][..])
        } else {
            (width, height, pixels)
        };
        unsafe {
            let slot = self.base.add((ticket as usize % TILE_SLOTS) * (TILE_HEAD + TILE_BYTES));
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), slot.add(TILE_HEAD), pixels.len());
            (slot.add(TILE_WIDTH) as *mut u32).write_volatile(width);
            (slot.add(TILE_HEIGHT) as *mut u32).write_volatile(height);
            (*(slot.add(TILE_TICKET) as *const std::sync::atomic::AtomicU32)).store(ticket, Ordering::Release);
        }
    }
}

/// The message memory of a stream, which the plugin makes (its layout: `stream_format`,
/// `MESSAGES_*`).
struct Messages {
    base: *mut u8,
    capacity: u64,
    /// A message did not fit: said one time.
    full: bool,
}

impl Messages {
    fn open(name: &str) -> Option<Messages> {
        let mut text = format!("{name}{MESSAGES_MEMORY}").into_bytes();
        text.push(0);
        let mapping = unsafe { OpenFileMappingA(0xF001F, 0, text.as_ptr()) };
        if mapping == 0 {
            return None;
        }
        let base = unsafe { MapViewOfFile(mapping, 0xF001F, 0, 0, 0) };
        if base.is_null() || unsafe { (base as *const u32).read_volatile() } != MESSAGES_MAGIC {
            return None;
        }
        let capacity = unsafe { (base.add(MESSAGES_CAPACITY) as *const u32).read_volatile() } as u64;
        Some(Messages {
            base,
            capacity,
            full: false,
        })
    }

    fn counter(&self, offset: usize) -> &std::sync::atomic::AtomicU64 {
        unsafe { &*(self.base.add(offset) as *const std::sync::atomic::AtomicU64) }
    }

    /// Puts one message into the memory, or drops it when the game has not read enough.
    fn put(&mut self, id: u32, bytes: &[u8]) {
        let total = 8 + bytes.len() as u64;
        let written = self.counter(MESSAGES_WRITTEN).load(Ordering::Relaxed);
        let read = self.counter(MESSAGES_READ).load(Ordering::Acquire);
        if total > self.capacity - (written - read) {
            if !self.full {
                self.full = true;
                println!(
                    "messages: no room for a message {id} of {} bytes: the game does not read; it is dropped",
                    bytes.len()
                );
            }
            return;
        }
        let mut at = written;
        for part in [&id.to_le_bytes()[..], &(bytes.len() as u32).to_le_bytes()[..], bytes] {
            for &byte in part {
                unsafe { self.base.add(MESSAGES_HEAD + (at % self.capacity) as usize).write(byte) };
                at += 1;
            }
        }
        self.counter(MESSAGES_WRITTEN).store(at, Ordering::Release);
    }
}

struct App {
    ring: Ring,
    reply: Option<Reply>,
    tiles: Option<Tiles>,
    messages: Option<Messages>,
    extension: Option<Box<dyn super::Extension>>,
    backends: wgpu::Backends,
    /// The size of the back buffer of the game, and its window when the host goes into it.
    size: (u32, u32),
    /// The head of the stream: the player takes it first, for the abilities of the stream.
    header: Vec<u8>,
    parent: Option<isize>,
    shot: Option<String>,
    shot_frame: u32,
    /// Frames to save a picture of, and the start of the names of the files.
    shots_at: Vec<u32>,
    shots_prefix: String,
    /// Each picture file also as the window shows it (`--window-shots`), for a test of the
    /// text on the window without a picture of the screen.
    window_shots: bool,
    /// A picture of a frame with a draw of the film player, or [`None`].
    shot_film: Option<String>,
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    configuration: Option<wgpu::SurfaceConfiguration>,
    player: Option<Player>,
    /// The debug overlay: a panel on the picture of the window, when the game asks.
    overlay: Option<super::overlay::Overlay>,
    /// The output pass (`output_pass.rs`): the back buffer into the window, through the gamma ramp of
    /// the device. Made with the player.
    gamma: Option<super::output_pass::Gamma>,
    /// The back buffer into the window: exact at the window's size, else scaled with its aspect.
    to_window: super::window_pass::ToWindow,
    depth: Option<Rc<wgpu::TextureView>>,
    /// The back buffer of the game: the frames go into it, and then into the window. It
    /// keeps the last frame for a pixel read of the game.
    back_buffer: Option<wgpu::Texture>,
    /// A frame of the game is in progress.
    in_frame: bool,
    /// The frames that the window did not take: its surface gave no picture.
    not_shown: u32,
    /// The status of the surface when the window last gave no picture, or an empty text.
    surface_status: &'static str,
    data: Vec<u8>,
    frames: u32,
    first_frame: Option<Instant>,
    /// When the memory report was written last (`MGE_XE_MEMORY_MINUTES`), or [`None`].
    memory_reported: Option<Instant>,
    /// All the time with no record to read: the time that this program waited for the game.
    idle: Duration,
    /// The time of the last record, and of the last picture with the sign that the game
    /// sends no frames, with the count of these pictures.
    last_record: Instant,
    sign_at: Instant,
    sign_step: u32,
    records: u64,
    bytes: u64,
    /// The records and the bytes of each tag (`tag.rs`); a tag over the end counts in the last.
    by_tag: [(u64, u64); TAG_SLOTS],
    /// `by_tag` at the last mark, for the line of each mark.
    by_tag_at_mark: [(u64, u64); TAG_SLOTS],
    /// The slow frames (a cell change): [`SlowFrames`].
    slow: SlowFrames,
    shot_done: bool,
    finished: bool,
    /// The sum of the timed parts at the last frame shown, and the busy time of a frame as a
    /// mean in microseconds: for the pacing of the game ([`Ring::shown`]).
    busy_before: u64,
    busy_mean_us: f64,
    /// The waits for a record that slept, by the phase of the game ([`GamePhase`]).
    blocks: [u64; 5],
    /// The waits and sleeps over the frames, for the lines of each mark.
    spread: WaitSpread,
}

/// The time of day in UTC as "HH:MM:SS.mmmZ", for the window's lines: the plugin's lines of
/// the game's window have the same clock (W730: the moves of the game's window against the
/// child window's creation and its first present).
fn utc_time() -> String {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    time_of_day(since_epoch)
}

/// "HH:MM:SS.mmmZ" of a time since the Unix epoch.
fn time_of_day(since_epoch: Duration) -> String {
    let seconds = since_epoch.as_secs() % 86_400;
    format!(
        "{:02}:{:02}:{:02}.{:03}Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        since_epoch.subsec_millis()
    )
}

/// The first present and the first size that the child window takes from the game's window
/// get one line each, with the time.
static FIRST_PRESENT_LOGGED: AtomicBool = AtomicBool::new(false);
static FIRST_RESIZE_LOGGED: AtomicBool = AtomicBool::new(false);

/// One line at the first present of the window.
fn note_first_present() {
    if !FIRST_PRESENT_LOGGED.swap(true, Ordering::Relaxed) {
        println!("window: the first present at {}", utc_time());
    }
}

/// The time without a record after which the window shows the sign that the game sends no
/// frames, and the time of one step of the sign.
const SIGN_AFTER: Duration = Duration::from_millis(500);
const SIGN_STEP: Duration = Duration::from_millis(125);
/// The slots of `App::by_tag`.
const TAG_SLOTS: usize = 64;

/// A frame whose frame end comes this long or longer after the frame end before it is slow: it
/// gets a line of where its time went ([`SlowFrames`]). `NIRENDER_SLOW_FRAME_MS` sets another.
/// 33 ms: at 20 ms a run of ordinary frames filled the lines of a session before its end.
const SLOW_FRAME_MS: f64 = 33.0;

/// The most lines of slow frames in one session.
const SLOW_FRAME_LINES: u32 = 4000;

/// The mean of the helper's busy time for a frame, in microseconds, after a frame of `frame_us`.
/// The game waits by this mean at the start of its frames (`pacing` of the plugin). One long
/// frame, such as the end of a load, counts as at most two usual frames and 1 ms: else it would
/// hold back the game's next frames. A cost that stays still raises the mean, by a tenth or more
/// in each frame.
fn busy_mean(mean: f64, frame_us: f64) -> f64 {
    if mean == 0.0 {
        return frame_us;
    }
    mean + (frame_us.min(mean * 2.0 + 1000.0) - mean) * 0.1
}

/// The time of each frame, for a line of each slow one (a cell change): the time between two
/// frame ends, the part of it in this program's timed parts ([`TIME_NAMES`](super::TIME_NAMES)),
/// the wait for the game (no record to read) and the rest, which nothing measured; the time of the records of each tag; the parts with the
/// most time; the GPU objects made, by the line of code that made them (`objects`). A frame's
/// span runs from the frame end before it to its own: the parts of the frame before it after
/// its frame end (the wait for a picture, the copy into the window, the objects of its
/// submit) fall in it.
struct SlowFrames {
    /// The time of the records of each tag, their feed with the work inside it, and their count.
    by_tag: [(u64, u32); TAG_SLOTS],
    /// The timed parts and the counter at the last frame end; 0 before the first.
    times_at: [u64; super::TIME_COUNT],
    at: u64,
    /// The time with no record to read, up to the last frame end (`App::idle`).
    idle_at: Duration,
    limit_ms: f64,
    lines: u32,
}

impl SlowFrames {
    fn new() -> SlowFrames {
        let limit_ms = std::env::var("NIRENDER_SLOW_FRAME_MS")
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(SLOW_FRAME_MS);
        SlowFrames {
            by_tag: [(0, 0); TAG_SLOTS],
            times_at: [0; super::TIME_COUNT],
            at: 0,
            idle_at: Duration::ZERO,
            limit_ms,
            lines: 0,
        }
    }

    /// A record of the tag `tag` fed in `ticks`.
    fn record(&mut self, tag: u32, ticks: u64) {
        let slot = &mut self.by_tag[(tag as usize).min(TAG_SLOTS - 1)];
        slot.0 += ticks;
        slot.1 += 1;
    }

    /// The end of the frame `frame`: its line, when it is slow; the counts start again.
    /// `upload_seconds`: the time of the changed slots' records in the frame
    /// (`Counts::frame_write_seconds`, which the next frame's start sets to 0). `idle`: all the
    /// time so far with no record to read.
    fn frame_end(
        &mut self,
        frame: u32,
        times: &[u64; super::TIME_COUNT],
        idle: Duration,
        upload_seconds: f64,
    ) -> Option<String> {
        let now = super::ticks::now();
        let ms = |ticks: u64| super::ticks::duration(ticks).as_secs_f64() * 1000.0;
        let line = (self.at != 0 && self.lines < SLOW_FRAME_LINES)
            .then(|| ms(now.saturating_sub(self.at)))
            .filter(|&wall| wall >= self.limit_ms)
            .map(|wall| {
                self.lines += 1;
                let parts: Vec<(usize, u64)> = times
                    .iter()
                    .zip(self.times_at)
                    .map(|(now, then)| now.saturating_sub(then))
                    .enumerate()
                    .collect();
                let busy = ms(parts.iter().map(|part| part.1).sum());
                let waited = idle.saturating_sub(self.idle_at).as_secs_f64() * 1000.0;
                let mut tags: Vec<usize> = (0..TAG_SLOTS).filter(|&tag| self.by_tag[tag].1 > 0).collect();
                tags.sort_by_key(|&tag| std::cmp::Reverse(self.by_tag[tag].0));
                let tags: Vec<String> = tags
                    .iter()
                    .take(6)
                    .map(|&tag| {
                        let (ticks, count) = self.by_tag[tag];
                        let name = super::tag::name(tag as u32);
                        let name = if name == "unknown" { format!("tag {tag}") } else { name.to_string() };
                        format!("{name} {:.2} ms ({count})", ms(ticks))
                    })
                    .collect();
                let mut parts = parts;
                parts.sort_by_key(|part| std::cmp::Reverse(part.1));
                let parts: Vec<String> = parts
                    .iter()
                    .take(5)
                    .filter(|part| part.1 > 0)
                    .map(|&(i, ticks)| format!("{} {:.2} ms", super::TIME_NAMES[i], ms(ticks)))
                    .collect();
                let (made, sites) = crate::objects::frame_sites(6);
                format!(
                    "slow frame {frame} (ends {}): {wall:.1} ms from the frame end before, {busy:.1} ms in the measured parts of this program, {waited:.1} ms waiting for the game, {:.1} ms not measured; the changed slots' upload {:.2} ms; records: {}; parts: {}; gpu objects made: {made}: {sites}",
                    time_of_day(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()),
                    (wall - busy - waited).max(0.0),
                    upload_seconds * 1000.0,
                    tags.join(", "),
                    parts.join(", ")
                )
            });
        self.by_tag = [(0, 0); TAG_SLOTS];
        self.times_at = *times;
        self.idle_at = idle;
        self.at = now;
        line
    }
}

/// The tags with records, the most bytes first: the tag, the records, the MB and the share.
fn tag_line(counts: &[(u64, u64)]) -> String {
    let total: u64 = counts.iter().map(|count| count.1).sum();
    let mut tags: Vec<usize> = (0..counts.len()).filter(|&tag| counts[tag].0 > 0).collect();
    tags.sort_by_key(|&tag| std::cmp::Reverse(counts[tag].1));
    let parts: Vec<String> = tags
        .iter()
        .map(|&tag| {
            let (records, bytes) = counts[tag];
            format!(
                "{tag} {records} ({:.1} MB, {:.1} %)",
                bytes as f64 / 1e6,
                bytes as f64 * 100.0 / total.max(1) as f64
            )
        })
        .collect();
    parts.join("; ")
}

/// A record over this size is "large" for [`WaitSpread`]: where in the frame the large records
/// fall decides where a wake for a batch of bytes falls.
const LARGE_RECORD: usize = 16 * 1024;

/// The sleeps of one kind: their count, how many the game's event ended, and their lengths
/// in ticks.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Sleeps {
    count: u64,
    woken: u64,
    ticks: u64,
    shortest: u64,
    longest: u64,
}

impl Sleeps {
    fn add(&mut self, woken: bool, ticks: u64) {
        self.shortest = if self.count == 0 { ticks } else { self.shortest.min(ticks) };
        self.longest = self.longest.max(ticks);
        self.count += 1;
        self.woken += u64::from(woken);
        self.ticks += ticks;
    }

    /// "N a frame, P % ended by the game's event, length mean M ms (shortest S, longest L)".
    fn line(&self, frames: u64, ms: impl Fn(u64) -> f64) -> String {
        if self.count == 0 {
            return "none".to_string();
        }
        format!(
            "{:.2} a frame, {:.0} % ended by the game's event, length mean {:.3} ms (shortest {:.3}, longest {:.3})",
            self.count as f64 / frames.max(1) as f64,
            self.woken as f64 * 100.0 / self.count as f64,
            ms(self.ticks) / self.count as f64,
            ms(self.shortest),
            ms(self.longest)
        )
    }
}

/// The counts of [`WaitSpread`] since the last mark.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct SpreadCounts {
    /// The frames that ended (a FRAME_END record), and their records.
    frames: u64,
    records: u64,
    /// The waits for the next record inside a frame over 0.1 ms and over 1 ms, with their
    /// sum in ticks (a wait over 1 ms counts in both).
    short_waits: u64,
    short_ticks: u64,
    long_waits: u64,
    long_ticks: u64,
    /// The sum of all the waits inside a frame, of any length.
    wait_ticks: u64,
    /// The sum of the spans from a frame's first record to its FRAME_END record.
    span_ticks: u64,
    /// The sleeps between a frame's first record and its end, and the other sleeps.
    in_frame: Sleeps,
    outside: Sleeps,
    /// Where in the frame's span the sleeps in a frame ended, and where the large records
    /// came, by tenths of the span.
    sleep_tenths: [u64; 10],
    large_tenths: [u64; 10],
}

/// How the game's records reach this program over a frame, for the lines of each mark: the
/// waits between the records of a frame, the span of a frame's records, and the sleeps of
/// this program with their real length (the sleep of 1 ms is a tick of the timer of Windows).
/// A frame of records starts at the first record after a FRAME_END and ends at the next
/// FRAME_END; the retirements just after a FRAME_END belong to the frame before. A wait is
/// the time from the first look that found no record to the next record, so the time that
/// this program spends on a record is not in it. All times are ticks of [`super::ticks`].
#[derive(Default)]
struct WaitSpread {
    /// The ticks of 0.1 ms and of 1 ms.
    limits: (u64, u64),
    /// The time of the first look that found no record since the last record.
    idle_from: Option<u64>,
    /// The time of the first record of the frame, or [`None`] between two frames.
    frame_first: Option<u64>,
    /// The times in this frame of the ends of the sleeps and of the large records.
    sleep_ends: Vec<u64>,
    large_at: Vec<u64>,
    counts: SpreadCounts,
}

impl WaitSpread {
    /// A spread with the limits read now. The first read of the ticks' rate waits until 20
    /// ms after the clock's first read (`ticks::duration`), so it is made before the first
    /// record, not at it.
    fn new() -> WaitSpread {
        let ticks_per_ms = 1.0 / ms_per_tick();
        WaitSpread {
            limits: ((ticks_per_ms / 10.0) as u64, ticks_per_ms as u64),
            ..WaitSpread::default()
        }
    }

    /// A look found no record.
    fn empty_look(&mut self) {
        self.idle_from.get_or_insert_with(super::ticks::now);
    }

    /// A sleep from `start` to `end`.
    fn slept(&mut self, woken: bool, start: u64, end: u64) {
        let ticks = end.saturating_sub(start);
        if self.frame_first.is_some() {
            self.counts.in_frame.add(woken, ticks);
            self.sleep_ends.push(end);
        } else {
            self.counts.outside.add(woken, ticks);
        }
    }

    /// A record `tag` with `data`, read at `seen`.
    fn record(&mut self, seen: u64, tag: u32, data: &[u8]) {
        let (short, long) = self.limits;
        let wait = self.idle_from.take().map_or(0, |from| seen.saturating_sub(from));
        let retirement = tag == super::tag::FRAME_EVENT
            && data.len() >= 4
            && u32::from_le_bytes(data[0..4].try_into().unwrap()) == crate::data::EVENT_VIEW_RETIRE;
        let counts = &mut self.counts;
        let first = match self.frame_first {
            // The wait before a frame's first record is the time between two frames.
            None if retirement => return,
            None => *self.frame_first.insert(seen),
            Some(first) => {
                counts.wait_ticks += wait;
                if wait > short {
                    counts.short_waits += 1;
                    counts.short_ticks += wait;
                }
                if wait > long {
                    counts.long_waits += 1;
                    counts.long_ticks += wait;
                }
                first
            }
        };
        counts.records += 1;
        if data.len() > LARGE_RECORD {
            self.large_at.push(seen);
        }
        if tag == super::tag::FRAME_END {
            let span = seen.saturating_sub(first);
            counts.frames += 1;
            counts.span_ticks += span;
            let tenth = |at: u64| ((at.saturating_sub(first) * 10) / span.max(1)).min(9) as usize;
            for &end in &self.sleep_ends {
                counts.sleep_tenths[tenth(end)] += 1;
            }
            for &at in &self.large_at {
                counts.large_tenths[tenth(at)] += 1;
            }
            self.sleep_ends.clear();
            self.large_at.clear();
            self.frame_first = None;
        }
    }

    /// The lines since the last mark; the counts start again.
    fn take_lines(&mut self) -> [String; 4] {
        let counts = std::mem::take(&mut self.counts);
        let rate = ms_per_tick();
        spread_lines(&counts, |ticks| ticks as f64 * rate)
    }
}

/// The milliseconds of one tick of [`super::ticks`].
fn ms_per_tick() -> f64 {
    const TICKS: u64 = 1_000_000_000;
    super::ticks::duration(TICKS).as_secs_f64() * 1000.0 / TICKS as f64
}

/// The lines of [`WaitSpread`] for `counts`, with `ms` the milliseconds of a count of ticks.
fn spread_lines(counts: &SpreadCounts, ms: impl Fn(u64) -> f64 + Copy) -> [String; 4] {
    let frames = counts.frames.max(1) as f64;
    let tenths = |values: &[u64; 10]| values.iter().map(u64::to_string).collect::<Vec<_>>().join(" ");
    [
        format!(
            "records in a frame since the mark before: {} frames, {:.1} records a frame; waits for the next record {:.3} ms in all, over 0.1 ms {:.2} a frame ({:.3} ms), over 1 ms {:.2} a frame ({:.3} ms); span from the first record to the frame's end {:.3} ms, busy in it (the span without the waits) {:.3} ms",
            counts.frames,
            counts.records as f64 / frames,
            ms(counts.wait_ticks) / frames,
            counts.short_waits as f64 / frames,
            ms(counts.short_ticks) / frames,
            counts.long_waits as f64 / frames,
            ms(counts.long_ticks) / frames,
            ms(counts.span_ticks) / frames,
            ms(counts.span_ticks.saturating_sub(counts.wait_ticks)) / frames
        ),
        format!(
            "sleeps since the mark before: in a frame {}; outside a frame {}",
            counts.in_frame.line(counts.frames, ms),
            counts.outside.line(counts.frames, ms)
        ),
        format!("sleeps in a frame by the tenth of the frame where they ended: {}", tenths(&counts.sleep_tenths)),
        format!(
            "records over {} KiB by the tenth of the frame where they came: {}",
            LARGE_RECORD / 1024,
            tenths(&counts.large_tenths)
        ),
    ]
}

/// The present mode for the setting of the extension ([`crate::ExtensionSettings::vsync`]): with
/// vsync the window waits for the refresh of the screen (FIFO, the frame rate capped at the
/// refresh rate); without it the window shows a frame when the game gives one
/// (`AutoNoVsync`: immediate, mailbox or FIFO, the first that the surface has).
fn present_mode_of(vsync: bool) -> wgpu::PresentMode {
    if vsync {
        wgpu::PresentMode::Fifo
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}

/// The present mode that wgpu takes for `asked` with the modes of the surface: an automatic
/// mode is the first that the surface has of its list (`AutoNoVsync`: immediate, mailbox,
/// FIFO; `AutoVsync`: FIFO relaxed, FIFO).
fn chosen_present_mode(asked: wgpu::PresentMode, modes: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    use wgpu::PresentMode::*;
    let order: &[wgpu::PresentMode] = match asked {
        AutoNoVsync => &[Immediate, Mailbox, Fifo],
        AutoVsync => &[FifoRelaxed, Fifo],
        other => return other,
    };
    order.iter().copied().find(|mode| modes.contains(mode)).unwrap_or(Fifo)
}

/// Gets the picture of the window for a frame. A surface that is outdated or lost is
/// configured again, one time for each frame. The log has each change of the status of a
/// surface that gives no picture.
fn acquire(
    surface: &wgpu::Surface,
    device: &wgpu::Device,
    configuration: Option<&wgpu::SurfaceConfiguration>,
    status: &mut &'static str,
    frame: u32,
) -> Option<wgpu::SurfaceTexture> {
    // A lost device takes no picture: a picture of the window that is acquired and never
    // shown ends the program at its end (wgpu-hal: "Trying to destroy a
    // SwapchainAcquireSemaphore that is still in use", a test of 2026-10-21).
    if super::gpu::lost() {
        return None;
    }
    let mut configured_again = false;
    loop {
        let (name, stale) = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(picture) | wgpu::CurrentSurfaceTexture::Suboptimal(picture) => {
                if !status.is_empty() {
                    println!("window: the surface gives a picture again at frame {frame}");
                    *status = "";
                }
                return Some(picture);
            }
            wgpu::CurrentSurfaceTexture::Outdated => ("outdated", true),
            wgpu::CurrentSurfaceTexture::Lost => ("lost", true),
            wgpu::CurrentSurfaceTexture::Timeout => ("not ready in time", false),
            wgpu::CurrentSurfaceTexture::Occluded => ("hidden", false),
            wgpu::CurrentSurfaceTexture::Validation => ("not valid", false),
        };
        if let (true, false, Some(configuration)) = (
            stale,
            configured_again,
            configuration.filter(|c| c.width != 0 && c.height != 0),
        ) {
            surface.configure(device, configuration);
            configured_again = true;
            continue;
        }
        if *status != name {
            println!(
                "window: no picture at frame {frame}: the surface is {name}{}",
                if configured_again {
                    ", also after it was configured again"
                } else {
                    ""
                }
            );
            *status = name;
        }
        return None;
    }
}

/// Writes the game's new ramp into the table of the output pass: the ramp, or the identity when
/// the game's ramp is the identity.
fn take_gamma_ramp(gamma: &mut Option<super::output_pass::Gamma>, player: &Player) {
    if let Some(gamma) = gamma.as_ref() {
        gamma.set(&player.renderer.queue, player.gamma_ramp.as_deref());
    }
}

impl App {
    /// Sets the size of the picture in the window, and makes the depth buffer for it.
    fn configure(&mut self, width: u32, height: u32) {
        let (Some(surface), Some(configuration), Some(player)) =
            (self.surface.as_ref(), self.configuration.as_mut(), self.player.as_ref())
        else {
            return;
        };
        if width == 0
            || height == 0
            || (configuration.width, configuration.height) == (width, height) && self.depth.is_some()
        {
            return;
        }
        configuration.width = width;
        configuration.height = height;
        surface.configure(&player.renderer.device, configuration);
        // The back buffer has the size of the picture of the game.
        let (width, height) = self.size;
        // With multisampling, the back buffer is the resolve target of the frame, and the
        // player reads it back into the multisampled colour target after a write outside
        // the pass (`Player::load_color`).
        let usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
        self.back_buffer = Some(target_texture(
            &player.renderer.device,
            width,
            height,
            player.renderer.scene_format,
            usage,
        ));
        // An extension can read the depth in a pass that does not have it as a target.
        let depth = target_texture(
            &player.renderer.device,
            width,
            height,
            player.renderer.depth_format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        self.depth = Some(Rc::new(depth.counted_view(&Default::default())));
    }

    /// Shows the last picture of the game again, with the sign that the game sends no
    /// frames. The game does this at its start and when it loads: the window then has a
    /// part that moves. The frame in progress stays as it is.
    fn show_sign(&mut self) {
        self.sign_at = Instant::now();
        self.sign_step += 1;
        if let Some(player) = self.player.as_mut().filter(|player| player.gamma_new) {
            player.gamma_new = false;
            take_gamma_ramp(&mut self.gamma, player);
        }
        let (Some(surface), Some(player), Some(overlay), Some(output)) = (
            self.surface.as_ref(),
            self.player.as_ref(),
            self.overlay.as_mut(),
            self.gamma.as_ref(),
        ) else {
            return;
        };
        let Some(back_buffer) = player.shown_picture() else { return };
        let Some(frame) = acquire(
            surface,
            &player.renderer.device,
            self.configuration.as_ref(),
            &mut self.surface_status,
            self.frames,
        ) else {
            return;
        };
        let (device, queue) = (&player.renderer.device, &player.renderer.queue);
        let size = (frame.texture.width(), frame.texture.height());
        // The one view of the surface's picture (D310), for the window draw and the overlay. It
        // counts in no frame of the game: a frame of the game can be in progress.
        let window_view = frame.sign_view();
        let mut encoder = device.create_command_encoder(&Default::default());
        self.to_window
            .draw(device, &mut encoder, output, back_buffer, &frame.texture, &window_view);
        overlay.draw(
            device,
            queue,
            &mut encoder,
            &window_view,
            size,
            Some(self.sign_step),
            &[],
            &Status::default(),
        );
        crate::gpu::submit(queue, [encoder.finish()]);
        queue.present(frame);
        note_first_present();
    }

    fn finish(&mut self, event_loop: &ActiveEventLoop, why: &str) {
        self.finished = true;
        // The picture of the window that is in progress goes away before the surface.
        if let Some(player) = self.player.as_mut().filter(|_| !super::gpu::lost()) {
            player.end_frame(|_| {});
        }
        self.in_frame = false;
        let seconds = self.first_frame.map_or(0.0, |start| start.elapsed().as_secs_f64());
        println!("end: {why}");
        println!(
            "frames {}, {:.1} frames in a second, {:.2} ms for each frame; the host waited for the game {:.0} % of the time",
            self.frames,
            self.frames as f64 / seconds.max(0.001),
            seconds * 1000.0 / self.frames.max(1) as f64,
            self.idle.as_secs_f64() * 100.0 / seconds.max(0.001)
        );
        println!("frames that the window did not take: {}", self.not_shown);
        let b = self.blocks;
        println!(
            "waits for a record that slept: {} with the game between two frames, {} before the start of its frame, {} in a frame longer than 50 ms, {} without the pacing",
            b[GamePhase::BetweenFrames as usize],
            b[GamePhase::Waiting as usize],
            b[GamePhase::Long as usize],
            b[GamePhase::NoPacing as usize]
        );
        if let Some(line) = self.overlay.as_mut().and_then(|overlay| overlay.age_line()) {
            println!("{line}");
        }
        if let Some(player) = self.player.as_ref() {
            println!("time for each frame, in ms:");
            for (name, time) in super::TIME_NAMES.iter().zip(player.renderer.counts.times) {
                println!(
                    "  {:6.3}  {name}",
                    super::ticks::duration(time).as_secs_f64() * 1000.0 / self.frames.max(1) as f64
                );
            }
        }
        println!(
            "records {}, {:.1} MB, {:.2} MB for each frame",
            self.records,
            self.bytes as f64 / 1e6,
            self.bytes as f64 / 1e6 / self.frames.max(1) as f64
        );
        println!("records by tag, the most bytes first: {}", tag_line(&self.by_tag));
        if let Some(player) = self.player.as_ref() {
            player.print_counts();
        }
        event_loop.exit();
    }

    /// The end after the loss of the device (W849): the code for the plugin first, then the lines
    /// of [`App::finish`], then the end with the code (`gpu::end_lost`).
    fn end_lost(&mut self, event_loop: &ActiveEventLoop) -> ! {
        announce_exit(super::stream_format::EXIT_DEVICE_LOST);
        self.finish(event_loop, "the device is lost");
        super::gpu::end_lost(crate::log_pipe::ExitLines::new())
    }
}

impl App {
    /// Makes the renderer and the surface of the window, and the player.
    fn start(&mut self, target: super::WindowTarget) {
        let own = match &target {
            super::WindowTarget::Own(window) => Some(window.clone()),
            super::WindowTarget::Game(_) => None,
        };
        // The extension's settings, taken one time: the device, the window and the player's.
        let settings = self
            .extension
            .as_ref()
            .map_or_else(crate::ExtensionSettings::default, |extension| extension.settings());
        let made = Renderer::new(
            self.backends,
            Some(target),
            wgpu::TextureFormat::Bgra8Unorm,
            crate::extension_shaders(self.extension.as_deref()),
            settings.texture_slots,
            switches().samples.unwrap_or(settings.samples),
        );
        let (mut renderer, surface) = match made {
            Ok(made) => made,
            // No backend serves: the reason in the log and the box, then the exit code the
            // plugin knows (the failure-path page, the code 20).
            Err(refusals) => crate::request::refuse_live(&refusals),
        };
        // A live session makes the stage pipelines on a thread, from the list of the last one.
        renderer.start_stage_shaders();
        let surface = surface.expect("a surface");
        let present_mode = switches().present.unwrap_or_else(|| present_mode_of(settings.vsync));
        let frame_latency = switches().frame_latency.unwrap_or_else(|| settings.frame_latency.clamp(1, 3));
        println!(
            "window: present mode {:?} ({present_mode:?} asked), {frame_latency} frames may wait for the GPU",
            chosen_present_mode(present_mode, &renderer.present_modes)
        );
        self.configuration = Some(wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: renderer.output_format,
            width: 0,
            height: 0,
            present_mode,
            desired_maximum_frame_latency: frame_latency,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            color_space: Default::default(),
        });
        // The request refused a window without RENDER_ATTACHMENT (`request::window_lacks`).
        self.overlay = Some(super::overlay::Overlay::new(&renderer.device, renderer.output_format));
        self.gamma = Some(super::output_pass::Gamma::new(&renderer.device, renderer.output_format, true));
        let mut player = Player::new(renderer);
        // The abilities of the stream are in its head: the player reads them as a replay does.
        player.feed(super::tag::HEADER, &self.header);
        player.extension = self.extension.take();
        player.take_settings(settings);
        player.film_shot = self.shot_film.take();
        player.reply = self.reply.take().map(|mut reply| {
            Box::new(move |request, generation, width, height, pixels: &[u8]| {
                reply.answer(request, generation, width, height, pixels)
            }) as _
        });
        player.tile_out = self.tiles.take().map(|tiles| {
            Box::new(move |ticket, width, height, pixels: &[u8]| tiles.answer(ticket, width, height, pixels)) as _
        });
        self.player = Some(player);
        self.surface = Some(surface);
        self.window = own;
        let (width, height) = self.window_size();
        self.configure(width, height);
        // The frames start: from now the plugin gives a step the allowance and 5 s (before,
        // the device and the shaders are made, and it gives 60 s).
        super::watchdog::frames_start();
    }

    /// This program's window takes the size of the inside of the game's window: a fullscreen
    /// game's window covers its monitor, and the player can resize a windowed game. The game's
    /// window sends no event of its size to a window of another process, so its size is read at
    /// each frame (one call). The surface follows through `Resized`.
    fn follow_parent(&self) {
        let (Some(window), Some(parent)) = (self.window.as_ref(), self.parent) else {
            return;
        };
        let mut rect = [0i32; 4];
        unsafe { GetClientRect(parent, &mut rect) };
        let parent_size = ((rect[2] - rect[0]).max(0) as u32, (rect[3] - rect[1]).max(0) as u32);
        let own = window.inner_size();
        if parent_size.0 != 0 && parent_size.1 != 0 && (own.width, own.height) != parent_size {
            let _ = window.request_inner_size(PhysicalSize::new(parent_size.0, parent_size.1));
            if !FIRST_RESIZE_LOGGED.swap(true, Ordering::Relaxed) {
                println!(
                    "window: the first resize to the game's window, {} x {} at {}",
                    parent_size.0,
                    parent_size.1,
                    utc_time()
                );
            }
        }
    }

    /// The size of the picture of the game's last SIZE record, when it differs from the back
    /// buffer's: the back buffer and the depth are made again at it (`configure`); the window
    /// keeps its size, and the picture is scaled into it as before.
    fn take_new_size(&mut self) {
        let Some(new) = self
            .player
            .as_ref()
            .map(|player| player.size)
            .filter(|&(width, height)| width != 0 && height != 0)
        else {
            return;
        };
        let new = (new.0.max(64), new.1.max(64));
        if new == self.size {
            return;
        }
        println!(
            "picture {} x {} (the game made its renderer again; it was {} x {})",
            new.0, new.1, self.size.0, self.size.1
        );
        self.size = new;
        self.depth = None;
        let (width, height) = self.window_size();
        self.configure(width, height);
    }

    /// The size of the inside of the window: of this program's window, else of the game's.
    fn window_size(&self) -> (u32, u32) {
        if let Some(window) = self.window.as_ref() {
            let size = window.inner_size();
            return (size.width, size.height);
        }
        let mut rect = [0i32; 4];
        unsafe { GetClientRect(self.parent.unwrap_or(0), &mut rect) };
        ((rect[2] - rect[0]).max(0) as u32, (rect[3] - rect[1]).max(0) as u32)
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.surface.is_some() {
            return;
        }
        // The surface on the window of the game itself: no window of this program.
        let game_window = self
            .parent
            .and_then(std::num::NonZeroIsize::new)
            .filter(|_| switches().game_window);
        if let Some(handle) = game_window {
            println!("window: the surface goes on the window of the game at {}", utc_time());
            return self.start(super::WindowTarget::Game(handle));
        }
        let mut attributes = Window::default_attributes()
            .with_title("Numidium")
            .with_inner_size(PhysicalSize::new(self.size.0, self.size.1))
            .with_resizable(false)
            .with_active(false);
        if let Some(parent) = self.parent.and_then(std::num::NonZeroIsize::new) {
            // A child window of the window of the game, over all of it. winit gives each new
            // window a tab of the taskbar (`ITaskbarList::AddTab`) unless it skips the taskbar;
            // a child window needs none.
            let handle = RawWindowHandle::Win32(Win32WindowHandle::new(parent));
            attributes = unsafe { attributes.with_parent_window(Some(handle)) }
                .with_decorations(false)
                .with_position(PhysicalPosition::new(0, 0))
                .with_skip_taskbar(true);
        }
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => crate::request::refuse_window(&error.to_string()),
        };
        if self.parent.is_some() {
            // A window that is not enabled takes no mouse and no keys: they go to the game.
            window.set_enable(false);
            println!(
                "window: the child window of the game's window made at {}, with no taskbar tab",
                utc_time()
            );
        }
        self.start(super::WindowTarget::Own(window));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _window: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested if !self.finished => self.finish(event_loop, "the window closed"),
            WindowEvent::Resized(size) => self.configure(size.width, size.height),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Poll);
        if self.player.is_none() || self.finished {
            return;
        }
        // The window of the game went away: the game ended, and the window of the host
        // with it.
        if self.parent.is_some_and(|parent| unsafe { IsWindow(parent) } == 0) {
            return self.finish(event_loop, "the window of the game is gone");
        }
        let size = self.size;
        self.follow_parent();
        let (width, height) = self.window_size();
        self.configure(width, height);
        let waiting = Instant::now();
        let mut idle_since: Option<Instant> = None;
        // The clock is read once in 256 spins: a read in each spin is too costly. The
        // first looks for a record yield (256, or `MGE_XE_WAIT_YIELDS`); after them this
        // program blocks on the event, so that the game wakes it only at a real gap
        // (between the frames), not after every record.
        let mut spins: u32 = 0;
        let mut looks: u32 = 0;
        let today_yields = switches().wait_yields.unwrap_or(256);
        let wake_batch = switches().wake_batch.is_some();
        loop {
            // The device is lost: nothing draws any more, and this program ends with the code of
            // the loss (W849). The game process runs the failure path on the code (the plugin's
            // `failure.rs`): the autosave, then its box. This program shows none.
            if super::gpu::lost() {
                self.end_lost(event_loop);
            }
            // No frame before the size of the game is known: the records before that
            // make the resources only.
            // The frame goes into the back buffer of this program. The window is not a
            // part of it: this program reads the stream also when the window is hidden,
            // because the game waits for it.
            // The game made its renderer again at another size (a SIZE record): the back
            // buffer and the depth are made again between two frames.
            if !self.in_frame {
                self.take_new_size();
            }
            if !self.in_frame && self.depth.is_some() && size.0 != 0 {
                self.player.as_mut().unwrap().begin_frame(
                    self.back_buffer.as_ref().unwrap(),
                    self.depth.clone().unwrap(),
                    true,
                );
                self.in_frame = true;
            }
            let clock = super::ticks::Clock::now();
            let popped = self.ring.pop(&mut self.data);
            if popped.is_some() {
                self.player.as_mut().unwrap().renderer.counts.times[super::TIME_READ] += clock.elapsed();
            }
            let Some(tag) = popped else {
                if self.ring.closed() {
                    return self.finish(event_loop, "the game closed the stream");
                }
                self.spread.empty_look();
                // The tile reads that the GPU finished go to the game between the records.
                self.player.as_mut().unwrap().deliver_tiles();
                let since = *idle_since.get_or_insert_with(|| {
                    // The last record came just before this idle time.
                    self.last_record = Instant::now();
                    self.last_record
                });
                spins = spins.wrapping_add(1);
                // With the wake for a batch a look can sleep for a tick of the timer of
                // Windows, so the way back to the window goes by the time alone.
                if (wake_batch || spins % 256 == 0) && waiting.elapsed() > Duration::from_millis(20) {
                    // Back to the events of the window.
                    self.idle += since.elapsed();
                    if self.last_record.elapsed() > SIGN_AFTER && self.sign_at.elapsed() > SIGN_STEP {
                        self.show_sign();
                    }
                    return;
                }
                looks += 1;
                // While the game writes the frame, the next record comes soon: the wait
                // stays awake and looks at the phase again after the same yields.
                let tile_reads_open = self.player.as_ref().unwrap().tile_reads_open();
                let yields = look_yields(today_yields, wake_batch, tile_reads_open);
                let game_writes = || self.ring.game_phase() == GamePhase::Writes;
                match look_action(looks, yields, game_writes) {
                    LookAction::Yield => std::thread::yield_now(),
                    LookAction::Again => looks = 0,
                    LookAction::Block => {
                        let phase = self.ring.game_phase();
                        self.blocks[phase as usize] += 1;
                        let start = super::ticks::now();
                        if let Some(woken) = self.ring.wait_for_record() {
                            self.spread.slept(woken, start, super::ticks::now());
                        }
                    }
                }
                continue;
            };
            looks = 0;
            self.spread.record(super::ticks::now(), tag, &self.data);
            if let Some(since) = idle_since.take() {
                self.idle += since.elapsed();
            }
            self.records += 1;
            self.bytes += 8 + self.data.len() as u64;
            let slot = &mut self.by_tag[(tag as usize).min(TAG_SLOTS - 1)];
            slot.0 += 1;
            slot.1 += 8 + self.data.len() as u64;
            // The feed of the record, with the work of the frame's end, is one step of the
            // watchdog: it ends at the end of this loop's body, before the next wait.
            let _step = super::watchdog::Step::begin();
            let player = self.player.as_mut().unwrap();
            let clock = super::ticks::Clock::now();
            // The times of the frame in the game, and the time of this read: for the age
            // of the picture in the debug overlay.
            let stamps = (tag == super::tag::FRAME_END && self.data.len() >= 16).then(|| {
                let wide = |at: usize| i64::from_le_bytes(self.data[at..at + 8].try_into().unwrap());
                (wide(0), wide(8), super::overlay::ticks())
            });
            let inside_before = super::sum_except(&player.renderer.counts.times, super::TIME_RECORDS);
            let frame_end = player.feed(tag, &self.data);
            self.ring.set_takes(
                player.takes,
                player.shadow_reach,
                player.shadow_sweep,
                player.actor_shadow_distance,
            );
            let inside_after = super::sum_except(&player.renderer.counts.times, super::TIME_RECORDS);
            // The time of a record without the parts that are measured on their own.
            let spent = clock.elapsed();
            player.renderer.counts.times[super::TIME_RECORDS] += spent.saturating_sub(inside_after - inside_before);
            self.slow.record(tag, spent);
            if frame_end {
                let counts = &player.renderer.counts;
                if let Some(line) = self
                    .slow
                    .frame_end(counts.frames, &counts.times, self.idle, counts.frame_write_seconds)
                {
                    println!("{line}");
                }
            }
            if let (Some(overlay), Some(record)) = (self.overlay.as_mut(), player.overlay_record.take()) {
                overlay.record(&record);
            }
            // The age of the pictures of a step of a scenario, after the lines of its mark.
            if tag == super::tag::MARK {
                if let Some(line) = self.overlay.as_mut().and_then(|overlay| overlay.age_line()) {
                    println!("  {line}");
                }
                let since: Vec<(u64, u64)> = self
                    .by_tag
                    .iter()
                    .zip(&self.by_tag_at_mark)
                    .map(|(now, then)| (now.0 - then.0, now.1 - then.1))
                    .collect();
                println!("  records by tag since the mark before: {}", tag_line(&since));
                self.by_tag_at_mark = self.by_tag;
                for line in self.spread.take_lines() {
                    println!("  {line}");
                }
            }
            if !frame_end {
                continue;
            }
            // The frame is complete. It goes into the window when the window takes one.
            if !std::mem::take(&mut self.in_frame) {
                return;
            }
            let clock = super::ticks::Clock::now();
            let frame = acquire(
                self.surface.as_ref().unwrap(),
                &player.renderer.device,
                self.configuration.as_ref(),
                &mut self.surface_status,
                self.frames,
            );
            player.renderer.counts.times[super::TIME_ACQUIRE] += clock.elapsed();
            self.not_shown += frame.is_none() as u32;
            let in_window = frame.is_some();
            // The shots read the back buffer through the 8-bit point.
            let point = std::rc::Rc::clone(&player.point);
            let blue_first = super::picture::blue_first(point.format());
            let take_shot = self.shot.is_some() && !self.shot_done && self.frames + 1 >= self.shot_frame;
            let back_buffer = self.back_buffer.as_ref().unwrap();
            let (width, height) = (back_buffer.width(), back_buffer.height());
            let device = player.renderer.device.clone();
            let queue = player.renderer.queue.clone();
            // The lines of the extension for the debug overlay, when it shows.
            let mut lines = match (self.overlay.as_ref(), player.extension.as_ref()) {
                (Some(overlay), Some(extension)) if overlay.is_on() => extension.overlay_lines(),
                _ => Vec::new(),
            };
            // The room of the texture arrays (`runtime.renderer_texture_slots`).
            if self.overlay.as_ref().is_some_and(|overlay| overlay.is_on()) {
                let r = &player.renderer;
                lines.insert(
                    0,
                    format!(
                        "textures    {} slots in the frame of a room of {}, {} kept ({} free); {} found no slot",
                        r.frame_texture_views.len(),
                        r.array_cap,
                        r.pinned_textures.len() - r.pinned_free.len(),
                        r.pinned_free.len(),
                        r.counts.over_array_cap
                    ),
                );
                // The line pass of the debug views, while a line source is on.
                if !r.line_list.is_empty() {
                    let sources = player.parameters.as_ref().map(|p| p.debug_lines).unwrap_or_default();
                    lines.insert(
                        1,
                        crate::debug_lines::overlay_line(sources, r.line_list.len(), r.light_lines, r.bound_lines),
                    );
                }
            }
            let status = player
                .extension
                .as_ref()
                .map(|extension| extension.status())
                .unwrap_or_default();
            if player.gamma_new {
                player.gamma_new = false;
                take_gamma_ramp(&mut self.gamma, player);
            }
            let output = self.gamma.as_ref();
            let overlay = self.overlay.as_mut();
            let window_draw = &mut self.to_window;
            let mut read = None;
            player.end_frame(|encoder| {
                // The picture goes into the window, through the output pass: exact at the
                // window's size, else scaled with its aspect kept.
                if let (Some(frame), Some(output)) = (frame.as_ref(), output) {
                    // The one view of the surface's picture (D310), for the window draw and
                    // the overlay.
                    let window_view = frame.surface_view();
                    window_draw.draw(&device, encoder, output, back_buffer, &frame.texture, &window_view);
                    // The debug overlay goes on the picture of the window, not into the
                    // back buffer: a picture file and a pixel read do not have it.
                    if let Some(overlay) = overlay {
                        overlay.draw(
                            &device,
                            &queue,
                            encoder,
                            &window_view,
                            (frame.texture.width(), frame.texture.height()),
                            None,
                            &lines,
                            &status,
                        );
                    }
                }
                if take_shot {
                    let picture = point.through(&device, encoder, back_buffer);
                    read = Some(copy_picture(&device, encoder, &picture, width, height));
                }
            });
            super::watchdog::phase(super::watchdog::Phase::Pictures);
            let clock = super::ticks::Clock::now();
            let inside_before = super::sum_except(&player.renderer.counts.times, super::TIME_PICTURES);
            if let Some((buffer, row)) = read {
                save_picture(&device, &buffer, row, width, height, blue_first, self.shot.as_ref().unwrap());
                self.shot_done = true;
            }
            // The picture files that the game asked for in this frame, and the one that
            // the command line asked for.
            let mut shots = std::mem::take(&mut player.shots);
            if self.shots_at.contains(&(self.frames + 1)) {
                shots.push(format!("{}-{:05}.png", self.shots_prefix, self.frames + 1));
            }
            if !shots.is_empty() {
                let mut encoder = device.create_command_encoder(&Default::default());
                let picture = point.through(&device, &mut encoder, back_buffer);
                let (buffer, row) = copy_picture(&device, &mut encoder, &picture, width, height);
                player.renderer.upload_indirect(&player.frame_args);
                crate::gpu::submit(
                    &player.renderer.queue,
                    player.renderer.commands.take().into_iter().chain([encoder.finish()]),
                );
                for path in &shots {
                    save_picture(&device, &buffer, row, width, height, blue_first, path);
                    buffer.unmap();
                }
                // The same pictures as the window shows them: the output pass and the overlay
                // are on a copy of the back buffer, as on the picture of the window.
                if let (true, Some(overlay), Some(output)) = (self.window_shots, self.overlay.as_mut(), output) {
                    let copy = device.counted_texture(&wgpu::TextureDescriptor {
                        label: Some("window picture"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: player.renderer.output_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    });
                    let copy_view = copy.counted_view(&Default::default());
                    let mut encoder = device.create_command_encoder(&Default::default());
                    super::window_pass::exact(&device, &mut encoder, output, back_buffer, &copy, &copy_view);
                    overlay.draw(
                        &device,
                        &queue,
                        &mut encoder,
                        &copy_view,
                        (width, height),
                        None,
                        &lines,
                        &status,
                    );
                    let (buffer, row) = copy_picture(&device, &mut encoder, &copy, width, height);
                    crate::gpu::submit(&queue, [encoder.finish()]);
                    for path in &shots {
                        let window = match path.strip_suffix(".png") {
                            Some(stem) => format!("{stem}-window.png"),
                            None => format!("{path}-window.png"),
                        };
                        let blue_first = super::picture::blue_first(copy.format());
                        save_picture(&device, &buffer, row, width, height, blue_first, &window);
                        buffer.unmap();
                    }
                }
            }
            let inside_after = super::sum_except(&player.renderer.counts.times, super::TIME_PICTURES);
            player.renderer.counts.times[super::TIME_PICTURES] +=
                clock.elapsed().saturating_sub(inside_after - inside_before);
            let clock = super::ticks::Clock::now();
            let inside_before = super::sum_except(&player.renderer.counts.times, super::TIME_EXT_DONE);
            // The facts of the last world draw stand for a frame with no world.
            super::watchdog::phase(super::watchdog::Phase::AfterFrame);
            if player.extension.is_some() {
                let facts = player.world_facts(false);
                let commands = player.renderer.commands.clone();
                let scene = facts.view(&device, &queue, &commands);
                let readiness = player.renderer.stage_shaders.readiness();
                if let Some(extension) = player.extension.as_mut() {
                    extension.host_readiness(&readiness);
                    extension.after_frame(&scene);
                    super::watchdog::loading(extension.loading());
                    super::watchdog::publish();
                }
            }
            // The messages of the extension for its part in the game process.
            if let (Some(messages), Some(extension)) = (self.messages.as_mut(), player.extension.as_mut()) {
                for (id, bytes) in extension.messages() {
                    messages.put(id, &bytes);
                }
            }
            let inside_after = super::sum_except(&player.renderer.counts.times, super::TIME_EXT_DONE);
            player.renderer.counts.times[super::TIME_EXT_DONE] +=
                clock.elapsed().saturating_sub(inside_after - inside_before);
            let clock = super::ticks::Clock::now();
            super::watchdog::phase(super::watchdog::Phase::Present);
            if let Some(frame) = frame {
                player.renderer.queue.present(frame);
                note_first_present();
            }
            player.renderer.counts.times[super::TIME_PRESENT] += clock.elapsed();
            // The frame is shown: its busy time (all the timed parts but the picture files, the
            // waits for the GPU with them, not the waits for the game), as a mean, for the pacing
            // of the game.
            let busy = super::sum_except(&player.renderer.counts.times, super::TIME_PICTURES);
            let frame_us = super::ticks::duration(busy - self.busy_before).as_secs_f64() * 1e6;
            self.busy_before = busy;
            self.busy_mean_us = busy_mean(self.busy_mean_us, frame_us);
            self.ring.shown(super::overlay::ticks(), self.busy_mean_us as u32);
            if let Some(overlay) = self.overlay.as_mut() {
                if let (Some((start, end, read)), true) = (stamps, in_window) {
                    overlay.age(start, end, read, super::overlay::ticks());
                }
                overlay.frame(
                    &device,
                    self.idle,
                    super::ticks::duration(player.renderer.counts.times[super::TIME_ACQUIRE]),
                    player.renderer.counts.draws as u64,
                );
            }
            self.frames += 1;
            self.first_frame.get_or_insert_with(Instant::now);
            // What the helper holds, for a long run (D8 rule 6: flat over the hour).
            if self.frames % HELD_EVERY_FRAMES == 0 {
                println!("frame {}: {}", self.frames, player.renderer.held_line());
            }
            // wgpu's memory, at the first frame and every n minutes (risk 43).
            let every = Duration::from_secs(u64::from(switches().memory_minutes) * 60);
            if !every.is_zero() && self.memory_reported.is_none_or(|last| last.elapsed() >= every) {
                self.memory_reported = Some(Instant::now());
                let minutes = self.first_frame.map_or(0.0, |start| start.elapsed().as_secs_f64() / 60.0);
                println!("memory: frame {}, minute {minutes:.1}", self.frames);
                for line in super::gpu::memory_lines(&device) {
                    println!("{line}");
                }
                println!("{}", player.renderer.grow_only_line());
                println!("{}", player.renderer.texture_sizes_line());
            }
            return;
        }
    }
}

/// The file name of this program, for a message to the player: numidium.exe as the helper
/// of MGE XE, nirender-host.exe on its own.
pub(crate) fn program_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "the host program".to_string())
}

/// The builds that read the stream: this crate's, and the program's that has it as a part.
pub(crate) fn reader_build(extension: Option<&dyn super::Extension>) -> String {
    match extension.map(|extension| extension.name()).filter(|name| !name.is_empty()) {
        Some(name) => format!("{}, {name}", super::BUILD_ID),
        None => super::BUILD_ID.to_string(),
    }
}

pub fn run(name: &str, backends: wgpu::Backends, args: &[String], extension: Option<Box<dyn super::Extension>>) {
    println!("{}", super::cores::prefer_performance_cores());
    let ring = Ring::open(name);
    println!("ring: {} MB", ring.capacity >> 20);
    println!("the wait for a record: {}", ring.record.kind());
    println!(
        "the wake for a batch (NIRENDER_WAKE_BATCH): {}",
        crate::stream_format::wake_batch_state(switches().wake_batch)
    );
    // The first record has the size of the picture and the window of the game.
    let mut data = Vec::new();
    let start = Instant::now();
    let tag = loop {
        if let Some(tag) = ring.pop(&mut data) {
            break tag;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60) && !ring.closed(),
            "no record in the ring"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(tag, super::tag::HEADER, "the first record is not the head of the stream");
    // The window of the game gets WM_CLOSE after the box of a refusal, a refused stream too.
    let game_window = super::word(&data, HEADER_WINDOW_AT) as isize;
    super::gpu::set_game_window(game_window);
    // The stream format of the plugin against this build's, before any record is read. A
    // difference ends this program: the plugin reads the exit code and shows no second box.
    let reader = format!("{} ({})", program_name(), reader_build(extension.as_deref()));
    match super::stream_format::accept_header(&data, &reader) {
        Ok(writer) => println!("stream format {}, akulakhan.dll {}", writer.format, writer.build_id),
        Err(message) => super::gpu::refuse(
            super::stream_format::EXIT_STREAM_FORMAT,
            &message,
            &format!("{message}\n\nClose this box: the game closes. nirender-host.log has the details."),
        ),
    }
    let size = (
        super::word(&data, HEADER_WIDTH_AT).max(64),
        super::word(&data, HEADER_HEIGHT_AT).max(64),
    );
    let embed = args.iter().any(|a| a == "--embed");
    println!(
        "picture {} x {}, window of the game {game_window:#x}{}",
        size.0,
        size.1,
        if embed { ", the host goes into it" } else { "" }
    );
    // This thread is the frame thread: the watchdog ends the program when a step of it stalls.
    if switches().watchdog {
        super::watchdog::start();
    } else {
        println!("watchdog: off (MGE_XE_WATCHDOG=0)");
    }
    // The memories beside the ring. One that does not open leaves its answers out (W501, parked):
    // the log says so at the start.
    let (reply, tiles, messages) = (Reply::open(name), Tiles::open(name), Messages::open(name));
    if reply.is_none() {
        println!("no reply memory: the pixel reads of the game get no answer");
    }
    if tiles.is_none() {
        println!("no tile memory: the tile reads of the game get no answer");
    }
    if messages.is_none() {
        println!("no message memory: the messages of the extension do not reach the game");
    }
    let mut app = App {
        ring,
        reply,
        tiles,
        messages,
        extension,
        back_buffer: None,
        backends,
        size,
        header: data.clone(),
        parent: embed.then_some(game_window),
        shot: option(args, "--shot"),
        shot_frame: option(args, "--shot-frame").and_then(|text| text.parse().ok()).unwrap_or(60),
        shots_at: option(args, "--shots-at")
            .map(|text| text.split(',').filter_map(|n| n.parse().ok()).collect())
            .unwrap_or_default(),
        shots_prefix: option(args, "--shots-prefix").unwrap_or_else(|| "frame".into()),
        window_shots: args.iter().any(|argument| argument == "--window-shots"),
        shot_film: option(args, "--shot-film"),
        window: None,
        surface: None,
        configuration: None,
        player: None,
        overlay: None,
        gamma: None,
        to_window: Default::default(),
        depth: None,
        in_frame: false,
        not_shown: 0,
        surface_status: "",
        data: Vec::new(),
        frames: 0,
        first_frame: None,
        memory_reported: None,
        idle: Duration::ZERO,
        last_record: Instant::now(),
        sign_at: Instant::now(),
        sign_step: 0,
        records: 0,
        bytes: 0,
        by_tag: [(0, 0); TAG_SLOTS],
        by_tag_at_mark: [(0, 0); TAG_SLOTS],
        slow: SlowFrames::new(),
        shot_done: false,
        finished: false,
        busy_before: 0,
        busy_mean_us: 0.0,
        blocks: [0; 5],
        spread: WaitSpread::new(),
    };
    EventLoop::new()
        .expect("an event loop")
        .run_app(&mut app)
        .expect("the event loop");
}

#[cfg(test)]
mod tests {
    use super::{busy_mean, look_action, time_of_day, Duration, LookAction, SlowFrames};

    #[test]
    fn one_long_frame_moves_the_busy_mean_a_little_and_a_lasting_cost_moves_it_all_the_way() {
        assert_eq!(busy_mean(0.0, 4000.0), 4000.0);
        // A usual frame: a tenth of the difference.
        assert!((busy_mean(4000.0, 5000.0) - 4100.0).abs() < 1e-6);
        // One second in one frame: 0.5 ms, not 100 ms.
        assert!((busy_mean(4000.0, 1_000_000.0) - 4500.0).abs() < 1e-6);
        // A lasting cost is reached.
        let mean = (0..100).fold(4000.0, |mean, _| busy_mean(mean, 20_000.0));
        assert!((mean - 20_000.0).abs() < 100.0, "{mean}");
    }

    #[test]
    fn a_slow_frame_tells_the_wait_for_the_game_from_the_time_that_nothing_measured() {
        let mut slow = SlowFrames::new();
        let times = [0u64; crate::TIME_COUNT];
        slow.limit_ms = 0.0;
        assert_eq!(slow.frame_end(0, &times, Duration::from_millis(100), 0.0), None);
        // Nothing waited: all the time of the frame is time that nothing measured.
        std::thread::sleep(Duration::from_millis(20));
        let line = slow.frame_end(1, &times, Duration::from_millis(100), 0.0).expect("a line");
        assert!(
            line.contains(", 0.0 ms waiting for the game, ") && !line.contains(", 0.0 ms not measured"),
            "{line}"
        );
        // Only the wait since the last frame end counts.
        let line = slow.frame_end(2, &times, Duration::from_millis(107), 0.0).expect("a line");
        assert!(line.contains(", 7.0 ms waiting for the game, 0.0 ms not measured"), "{line}");
    }

    #[test]
    fn a_slow_frame_has_a_line_of_its_records_and_parts_and_the_counts_start_again() {
        let mut slow = SlowFrames::new();
        let mut times = [0u64; crate::TIME_COUNT];
        // The first frame end has no frame end before it.
        assert_eq!(slow.frame_end(0, &times, Duration::ZERO, 0.0), None);
        slow.limit_ms = 0.0;
        slow.record(crate::tag::TEXTURE, 1000);
        slow.record(crate::tag::TEXTURE, 500);
        slow.record(crate::tag::FRAME_END, 10);
        times[0] = 7;
        let line = slow.frame_end(1, &times, Duration::ZERO, 0.002).expect("a line");
        assert!(line.starts_with("slow frame 1 (ends ") && line.contains("Z): "), "{line}");
        assert!(line.contains("the changed slots' upload 2.00 ms"), "{line}");
        assert!(line.contains("texture ") && line.contains("(2)"), "{line}");
        assert!(line.contains(crate::TIME_NAMES[0]), "{line}");
        assert!(line.contains("; gpu objects made: "), "{line}");
        // The next frame has only its own records, and the parts since this frame end.
        let line = slow.frame_end(2, &times, Duration::ZERO, 0.0).expect("a line");
        assert!(!line.contains("texture") && !line.contains(crate::TIME_NAMES[0]), "{line}");
        // Over the limit: no line.
        slow.limit_ms = f64::MAX;
        assert_eq!(slow.frame_end(3, &times, Duration::ZERO, 0.0), None);
    }

    #[test]
    fn the_time_of_day_is_utc_hours_minutes_seconds_and_milliseconds() {
        // 2026-12-08 08:19:00.936 UTC.
        let since_epoch = Duration::from_millis(1_796_717_940_936);
        assert_eq!(time_of_day(since_epoch), "08:19:00.936Z");
        assert_eq!(time_of_day(Duration::from_millis(86_399_999)), "23:59:59.999Z");
        assert_eq!(time_of_day(Duration::ZERO), "00:00:00.000Z");
    }

    /// The actions of the looks 1, 2, ... until the first that is not a yield.
    fn looks_until_not_yield(yields: u32, game_writes: bool) -> (u32, LookAction) {
        let mut looks = 0;
        loop {
            looks += 1;
            let action = look_action(looks, yields, || game_writes);
            if action != LookAction::Yield {
                return (looks - 1, action);
            }
        }
    }

    #[test]
    fn n_wait_yields_are_n_yields_then_a_block_or_the_yields_again() {
        for yields in [1, 2, 32, 256] {
            assert_eq!(
                looks_until_not_yield(yields, false),
                (yields, LookAction::Block),
                "yields {yields}"
            );
            // While the game writes: the same yields again, never a look with no yield.
            assert_eq!(
                looks_until_not_yield(yields, true),
                (yields, LookAction::Again),
                "yields {yields}"
            );
        }
        // 0 blocks at once, also while the game writes, without a look at the phase.
        assert_eq!(look_action(1, 0, || panic!("the phase is not read")), LookAction::Block);
    }

    #[test]
    fn an_announced_exit_goes_into_the_ring_word_when_a_ring_is_open() {
        // No ring: nothing is written, and nothing fails.
        super::announce_exit(30);
        // A ring head of the plugin, as Ring::open maps it.
        let head: &'static mut [u32; 32] = Box::leak(Box::new([0u32; 32]));
        let base = head.as_mut_ptr().cast::<u8>();
        // SAFETY: the offset of the word is inside the 128 bytes of the head.
        super::ENDING_WORD.store(
            unsafe { base.add(super::super::stream_format::RING_ENDING) }.cast(),
            std::sync::atomic::Ordering::Release,
        );
        super::announce_exit(super::super::stream_format::EXIT_PANIC);
        super::ENDING_WORD.store(std::ptr::null_mut(), std::sync::atomic::Ordering::Release);
        assert_eq!(head[super::super::stream_format::RING_ENDING / 4], 0xC000_0409);
        assert!(head.iter().enumerate().all(|(i, word)| i == 20 || *word == 0));
    }

    use super::*;

    #[test]
    fn vsync_waits_for_the_screen() {
        assert_eq!(present_mode_of(true), wgpu::PresentMode::Fifo);
        assert_eq!(present_mode_of(false), wgpu::PresentMode::AutoNoVsync);
        // A surface without an immediate mode shows a frame at the next refresh in both.
        assert_eq!(
            chosen_present_mode(present_mode_of(false), &[wgpu::PresentMode::Fifo]),
            wgpu::PresentMode::Fifo
        );
        assert_eq!(
            chosen_present_mode(
                present_mode_of(false),
                &[wgpu::PresentMode::Fifo, wgpu::PresentMode::Immediate]
            ),
            wgpu::PresentMode::Immediate
        );
    }

    /// A reply memory of 16 pixel bytes and 16 bytes after it that must stay 0xAA.
    fn memory() -> Vec<u8> {
        let mut memory = vec![0u8; REPLY_HEAD + 16];
        memory[REPLY_CAPACITY..REPLY_CAPACITY + 4].copy_from_slice(&16u32.to_le_bytes());
        memory.extend_from_slice(&[0xAA; 16]);
        memory
    }

    fn word(memory: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(memory[at..at + 4].try_into().unwrap())
    }

    fn reply_on(memory: &mut [u8]) -> Reply {
        Reply {
            name: String::new(),
            mapping: 0,
            base: memory.as_mut_ptr(),
            generation: 0,
        }
    }

    #[test]
    fn pixels_that_fit_are_answered() {
        let mut memory = memory();
        let mut reply = reply_on(&mut memory);
        reply.answer(7, 0, 2, 2, &[0x11; 16]);
        assert_eq!((word(&memory, 0), word(&memory, 4), word(&memory, 8)), (7, 2, 2));
        assert!(memory[REPLY_HEAD..REPLY_HEAD + 16].iter().all(|&byte| byte == 0x11));
        assert!(memory[REPLY_HEAD + 16..].iter().all(|&byte| byte == 0xAA));
    }

    #[test]
    fn pixels_that_do_not_fit_get_their_size_and_nothing_is_written_past_the_memory() {
        let mut memory = memory();
        let mut reply = reply_on(&mut memory);
        reply.answer(8, 0, 4, 2, &[0x22; 32]);
        assert_eq!((word(&memory, 0), word(&memory, 4), word(&memory, 8)), (8, 4, 2));
        assert!(memory[REPLY_HEAD..].iter().all(|&byte| byte == 0 || byte == 0xAA));
        assert!(memory[REPLY_HEAD + 16..].iter().all(|&byte| byte == 0xAA));
    }

    extern "system" {
        fn CreateFileMappingA(
            file: isize,
            attributes: *const u8,
            protect: u32,
            size_high: u32,
            size_low: u32,
            name: *const u8,
        ) -> isize;
    }

    #[test]
    fn a_request_of_the_next_generation_is_answered_in_its_memory() {
        // The memory that the plugin makes when it grows: 32 pixel bytes.
        let ring = format!("nirender-test-{}", std::process::id());
        let name = format!("{}\0", super::super::stream_format::reply_memory_name(&ring, 1));
        let mapping = unsafe { CreateFileMappingA(-1, std::ptr::null(), 4, 0, (REPLY_HEAD + 32) as u32, name.as_ptr()) };
        assert_ne!(mapping, 0);
        let larger = unsafe { MapViewOfFile(mapping, 0xF001F, 0, 0, 0) };
        assert!(!larger.is_null());
        unsafe { (larger.add(REPLY_CAPACITY) as *mut u32).write(32) };
        // The first memory: a second view of the same mapping, which the switch unmaps.
        let first = Reply::map(&ring, 1).unwrap();
        let mut reply = Reply {
            name: ring.clone(),
            mapping: first.0,
            base: first.1,
            generation: 0,
        };
        reply.answer(9, 1, 4, 2, &[0x33; 32]);
        assert_eq!(reply.generation, 1);
        let answered = unsafe { std::slice::from_raw_parts(larger, REPLY_HEAD + 32) };
        assert_eq!((word(answered, 0), word(answered, 4), word(answered, 8)), (9, 4, 2));
        assert!(answered[REPLY_HEAD..].iter().all(|&byte| byte == 0x33));
        unsafe {
            UnmapViewOfFile(reply.base);
            CloseHandle(reply.mapping);
            UnmapViewOfFile(larger);
            CloseHandle(mapping);
        }
    }

    #[test]
    fn the_wake_for_a_batch_blocks_at_once_except_while_a_tile_read_is_open() {
        use super::look_yields;
        // The wait of today, with or without a tile read.
        assert_eq!(look_yields(256, false, false), 256);
        assert_eq!(look_yields(256, false, true), 256);
        // The wake for a batch: the first look blocks, also while the game writes.
        assert_eq!(look_yields(256, true, false), 0);
        assert_eq!(look_action(1, look_yields(256, true, false), || true), LookAction::Block);
        // A tile read in progress keeps the wait of today.
        assert_eq!(look_yields(256, true, true), 256);
        assert_eq!(look_action(1, look_yields(256, true, true), || true), LookAction::Yield);
    }

    extern "system" {
        fn CreateEventA(security: *const u8, manual: i32, initial: i32, name: *const u8) -> isize;
    }

    /// A wait on a new event of its own (one that resets itself), with the timer of a ring.
    fn record_wait() -> super::RecordWait {
        // SAFETY: no name and no security attributes.
        let event = unsafe { CreateEventA(std::ptr::null(), 0, 0, std::ptr::null()) };
        assert_ne!(event, 0);
        let wait = super::RecordWait::new(event);
        assert_ne!(wait.timer, 0, "the system refused the high-resolution timer");
        wait
    }

    fn close(wait: super::RecordWait) {
        // SAFETY: both handles were made by the test and are not used after this.
        unsafe {
            CloseHandle(wait.event);
            CloseHandle(wait.timer);
        }
    }

    #[test]
    fn a_set_event_ends_the_wait_as_woken() {
        let wait = record_wait();
        // SAFETY: the event is a live handle of the test.
        unsafe { SetEvent(wait.event) };
        let start = Instant::now();
        assert!(wait.wait());
        // The bound is loose: the tests run beside each other. The result above is the check.
        assert!(start.elapsed() < Duration::from_millis(5));
        close(wait);
    }

    #[test]
    fn a_wait_with_no_set_ends_near_its_limit_not_at_the_next_tick() {
        // The plain 1 ms limit ends at the system's tick, 15.6 ms on a machine where no program
        // raised the timer resolution. The bound is loose: the tests run beside each other.
        let wait = record_wait();
        let mut longest = Duration::ZERO;
        let start = Instant::now();
        for _ in 0..20 {
            let one = Instant::now();
            assert!(!wait.wait());
            longest = longest.max(one.elapsed());
        }
        let mean = start.elapsed() / 20;
        assert!(mean < Duration::from_millis(5), "mean {mean:?}, longest {longest:?}");
        close(wait);
    }

    #[test]
    fn a_timer_that_fired_with_no_wait_does_not_end_the_next_wait_at_once() {
        // The event wins a wait; the timer fires later with no one waiting, and stays signalled
        // until a wait takes it. The next wait must still last its limit.
        let wait = record_wait();
        let due = -super::RECORD_WAIT_LIMIT;
        // SAFETY: the timer is a live handle of the test.
        unsafe { SetWaitableTimer(wait.timer, &due, 0, 0, 0, 0) };
        std::thread::sleep(Duration::from_millis(20));
        let start = Instant::now();
        assert!(!wait.wait());
        let waited = start.elapsed();
        assert!(waited >= Duration::from_micros(500), "the wait ended after {waited:?}");
        close(wait);
    }

    #[test]
    fn without_a_timer_the_wait_is_the_plain_one() {
        // SAFETY: no name and no security attributes.
        let event = unsafe { CreateEventA(std::ptr::null(), 0, 0, std::ptr::null()) };
        let wait = super::RecordWait { event, timer: 0 };
        assert_eq!(wait.kind(), "the plain wait (the system refused the high-resolution timer)");
        assert!(!wait.wait());
        // SAFETY: the event is a live handle of the test.
        unsafe { SetEvent(event) };
        assert!(wait.wait());
        // SAFETY: the test made the event and does not use it after this.
        unsafe { CloseHandle(event) };
        assert_eq!(super::RecordWait::new(0).kind(), "a yield (the plugin has no event)");
    }

    /// A spread with 0.1 ms as 10 ticks and 1 ms as 100 ticks.
    fn spread() -> super::WaitSpread {
        super::WaitSpread {
            limits: (10, 100),
            ..Default::default()
        }
    }

    fn retirement() -> Vec<u8> {
        [crate::data::EVENT_VIEW_RETIRE, 3, 0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }

    #[test]
    fn the_spread_counts_the_waits_inside_a_frame_only() {
        use crate::tag::{FRAME_END, FRAME_EVENT, MARK};
        let mut spread = spread();
        // The frame's first record after a wait between two frames: not a wait in a frame.
        spread.idle_from = Some(0);
        spread.record(500, MARK, &[]);
        // A record at once, a wait of 20 ticks (over 0.1 ms), a wait of 150 (over 1 ms too).
        spread.record(510, MARK, &[]);
        spread.idle_from = Some(510);
        spread.record(530, MARK, &[]);
        spread.idle_from = Some(530);
        spread.record(680, FRAME_END, &[]);
        // The retirement after the frame's end belongs to that frame and starts no frame.
        spread.idle_from = Some(680);
        spread.record(690, FRAME_EVENT, &retirement());
        assert_eq!(spread.frame_first, None);
        let counts = spread.counts;
        assert_eq!((counts.frames, counts.records), (1, 4));
        assert_eq!((counts.short_waits, counts.short_ticks), (2, 170));
        assert_eq!((counts.long_waits, counts.long_ticks), (1, 150));
        assert_eq!(counts.span_ticks, 180);
        // All the waits in the frame (0, 20 and 150), and the busy time is the span without them.
        assert_eq!(counts.wait_ticks, 170);
        let line = &super::spread_lines(&counts, |ticks| ticks as f64)[0];
        assert!(
            line.ends_with("waits for the next record 170.000 ms in all, over 0.1 ms 2.00 a frame (170.000 ms), over 1 ms 1.00 a frame (150.000 ms); span from the first record to the frame's end 180.000 ms, busy in it (the span without the waits) 10.000 ms"),
            "{line}"
        );
        // Another frame event starts a frame, and a frame of its end alone ends at once.
        spread.record(900, FRAME_EVENT, &[0; 12]);
        assert_eq!(spread.frame_first, Some(900));
        spread.record(950, FRAME_END, &[]);
        spread.record(1000, FRAME_END, &[]);
        assert_eq!((spread.counts.frames, spread.frame_first), (3, None));
    }

    #[test]
    fn the_spread_puts_the_sleeps_and_the_large_records_into_tenths_of_the_frame() {
        use crate::tag::{FRAME_END, GEOMETRY, MARK};
        let mut spread = spread();
        // A sleep outside a frame, then a frame from 1000 to 2000.
        spread.slept(false, 0, 40);
        spread.record(1000, MARK, &[]);
        spread.slept(true, 1100, 1150);
        spread.slept(false, 1800, 1990);
        spread.record(1250, GEOMETRY, &[0; super::LARGE_RECORD + 1]);
        spread.record(1300, GEOMETRY, &[0; super::LARGE_RECORD]);
        spread.record(2000, FRAME_END, &[]);
        let counts = spread.counts;
        let mut sleeps = [0; 10];
        sleeps[1] = 1;
        sleeps[9] = 1;
        assert_eq!(counts.sleep_tenths, sleeps);
        let mut large = [0; 10];
        large[2] = 1;
        assert_eq!(counts.large_tenths, large);
        assert_eq!(
            counts.in_frame,
            super::Sleeps {
                count: 2,
                woken: 1,
                ticks: 240,
                shortest: 50,
                longest: 190
            }
        );
        assert_eq!(
            counts.outside,
            super::Sleeps {
                count: 1,
                woken: 0,
                ticks: 40,
                shortest: 40,
                longest: 40
            }
        );
        let lines = super::spread_lines(&counts, |ticks| ticks as f64);
        assert_eq!(
            lines[1],
            "sleeps since the mark before: in a frame 2.00 a frame, 50 % ended by the game's event, length mean 120.000 ms (shortest 50.000, longest 190.000); outside a frame 1.00 a frame, 0 % ended by the game's event, length mean 40.000 ms (shortest 40.000, longest 40.000)"
        );
        assert_eq!(
            lines[2],
            "sleeps in a frame by the tenth of the frame where they ended: 0 1 0 0 0 0 0 0 0 1"
        );
        assert_eq!(
            lines[3],
            "records over 16 KiB by the tenth of the frame where they came: 0 0 1 0 0 0 0 0 0 0"
        );
    }

    #[test]
    fn the_spread_lines_say_none_without_sleeps() {
        let lines = super::spread_lines(&super::SpreadCounts::default(), |ticks| ticks as f64);
        assert_eq!(
            lines[1],
            "sleeps since the mark before: in a frame none; outside a frame none"
        );
        assert!(
            lines[0].starts_with("records in a frame since the mark before: 0 frames, 0.0 records a frame"),
            "{}",
            lines[0]
        );
    }
}
