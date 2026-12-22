//! The failure of the helper after the game has its Direct3D 8 (the failure-path design,
//! sections 3 to 6): the helper died (a crash, its own watchdog, the plugin's end of it after
//! 10 s without a read), it lost its graphics device, or the plugin could not start it (the
//! start-without-probe design, section 3.2). No Direct3D 9 device exists then,
//! so the game runs on without a picture: the game is saved first, then one message box says
//! what happened, and the player quits.
//!
//! The path: `found` keeps the cause (at the end of the frame that found it, under the
//! device lock). The Lua side of the plugin's mod (failure.lua) asks `host_state` at each
//! frame, saves the game (`tes3.saveGame`, tried again for 10 s when the engine refuses) and
//! calls `handled` with the name of the save: the box goes up then, on the main thread,
//! outside the lock. When no Lua call came `LUA_WAIT_SECONDS` after the cause was found
//! (the mod is missing), or the Lua side asked and did not answer in
//! `LUA_ANSWER_SECONDS` (an error in its handler at each frame), `after_present` shows the
//! box itself, with "No save was possible".
//!
//! The box runs on a thread of its own (`show`), and it is a stop box: when it closes (one OK,
//! one Alt+F4 on it, or the time of `MGE_XE_BOX_SECONDS=<n>` in a test) its thread posts
//! `WM_CLOSE` to the game's window, and the game closes as from its own close button (the
//! failure-path design, section 5 "The close rule"). The save is made before the box.
//!
//! A new helper can take over in place of the box (W849, the restart design, sections 4 and 5):
//! after a crash, a stall, an end for no answer or a lost device ([`Cause::restarts`]), at most
//! `MOST_RESTARTS` times in a row, with one restart forgiven for each
//! `FORGIVE_SECONDS` of play since the last failure (`Restarts`). The game is saved at the
//! first failure of a series only. `handled` then starts the new helper on a new stream
//! (`own_device::restart`) and gives the Lua side a text for the player in place of the box.
//! A failure of the new helper before it read its first record counts in the same series
//! (verdict 1216 D2); its first read ends the failure (`at_frame_end`). The fourth failure
//! takes the box, which names the save of the first one.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::capture::{ticks, ticks_per_second};
use crate::stream_format::{
    EXIT_DEVICE_LOST, EXIT_HELPER_TOO_OLD, EXIT_NOT_ANSWERING, EXIT_STALLED, EXIT_STALLED_DISK, STALL_SECONDS,
};

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(window: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn PostMessageW(window: isize, message: u32, w: usize, l: isize) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

/// `MessageBoxTimeoutW` of user32: a box that closes itself after the milliseconds. Exported
/// since Windows XP, not in the documented API: taken by `GetProcAddress` (the failure-path
/// design, section 5.1). Its answer on the time limit is not trusted: the elapsed time says
/// what closed the box (`closed_line`).
type MessageBoxTimeout = unsafe extern "system" fn(isize, *const u16, *const u16, u32, u16, u32) -> i32;

/// The caption of the box, and the name of its window for the switch that closes it.
const CAPTION: &str = "Numidium";
/// The seconds that the Lua side has after `found` to ask for the state, before the box goes
/// up without a save (the mod of the plugin is missing).
const LUA_WAIT_SECONDS: i64 = 3;
/// The seconds that the Lua side has after its first ask to call `handled`: the 10 s that
/// failure.lua tries the save again (`RETRY_SECONDS` there), and 5 s more. After them the box
/// goes up without a save: the handler of the mod fails at each frame, or it hangs.
const LUA_ANSWER_SECONDS: i64 = 15;
/// The most restarts in a row: the next failure takes the box (the restart design, 5.2).
const MOST_RESTARTS: u32 = 3;
/// One restart is forgiven for each full period of play since the last failure.
/// `NIRENDER_RESTART_FORGIVE_SECONDS` changes it for a test (verdict 1273 Q4).
const FORGIVE_SECONDS: u64 = 5 * 60;
/// The exit code of an end by a person (Ctrl+C, a console close): not a crash (verdict 1273 Q3).
const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;

/// What stopped the helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The process ended with an exit code that is not one of its own: the fast-fail code of
    /// a panic (0xc0000409), or the exception code of a fault.
    Crashed(u32),
    /// The watchdog of the helper ended it (`EXIT_STALLED`) after a step of that many seconds:
    /// its limit of the moment, which it writes as its allowance word (5 s, 30 s while its
    /// extension loads).
    Stalled(u64),
    /// As [`Cause::Stalled`], while the disk held a write of the helper's log or of a picture
    /// file (`EXIT_STALLED_DISK`).
    StalledOnDisk(u64),
    /// The plugin ended it (`EXIT_NOT_ANSWERING`) after that many seconds without a read of the
    /// ring while records waited (`capture.rs`, the limit from the helper's allowance).
    NotAnswering(u64),
    /// The plugin ended it (`EXIT_HELPER_TOO_OLD`): an older build than the plugin, too old to
    /// refuse a stream of another format (`stream_format::helper_too_old`).
    TooOld,
    /// The helper lost its graphics device and ended with `EXIT_DEVICE_LOST` (W849).
    LostDevice,
    /// The plugin could not start the helper (`own_device::start_stream`): the game would run
    /// with no picture and no box (W412, D386).
    NotStarted(NotStarted),
}

/// Why the plugin could not start the helper: one of the three ends of
/// `own_device::start_stream`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotStarted {
    /// Windows gave no shared memory for the ring of the stream.
    NoRing,
    /// No helper program: no file that `NIRENDER_HOST_EXE` names, and no nirender-host.exe
    /// beside the plugin.
    NoProgram,
    /// `CreateProcessA` failed with this error number of Windows.
    NotCreated(u32),
}

impl NotStarted {
    /// The WHY line of the box: the reason, then what can cause it. `windows_text` gives the
    /// text of an error number of Windows.
    fn why(self, windows_text: impl Fn(u32) -> String) -> String {
        match self {
            NotStarted::NoRing => {
                "Windows gave no shared memory for its stream. Other programs can use too much memory.".to_string()
            }
            NotStarted::NoProgram => {
                "The program is not there. Another program can take the file away, a virus scanner for example."
                    .to_string()
            }
            NotStarted::NotCreated(error) => format!(
                "Windows could not start it: {} (error {error}). Another program can hold the file, a virus scanner for example.",
                windows_text(error)
            ),
        }
    }
}

/// The text that Windows gives for an error number (`FormatMessageW`), without its end of
/// line and its full stop; "no text" when Windows has none. The insert `%1` of a text (the
/// file, as in error 193, "%1 is not a valid Win32 application") becomes "the file".
fn windows_error_text(error: u32) -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn FormatMessageW(
            flags: u32,
            source: *const u8,
            id: u32,
            language: u32,
            buffer: *mut u16,
            size: u32,
            arguments: *const u8,
        ) -> u32;
    }
    const FORMAT_MESSAGE_IGNORE_INSERTS: u32 = 0x200;
    const FORMAT_MESSAGE_FROM_SYSTEM: u32 = 0x1000;
    let mut buffer = [0u16; 512];
    // SAFETY: the buffer has 512 wide characters, and the call writes at most that many.
    let length = unsafe {
        FormatMessageW(
            FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
            core::ptr::null(),
            error,
            0,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            core::ptr::null(),
        )
    } as usize;
    let text = String::from_utf16_lossy(&buffer[..length.min(buffer.len())]).replace("%1", "the file");
    let text = text.trim_end().trim_end_matches('.');
    if text.is_empty() {
        "no text".to_string()
    } else {
        text.to_string()
    }
}

impl Cause {
    /// The cause behind an exit code of the helper that is not a refusal of its own;
    /// `allowance` is the helper's allowance word (`stream_format::RING_ALLOWANCE`), 0 before
    /// its frames start, when its watchdog has its first limit.
    pub fn of_exit_code(code: u32, allowance: u32) -> Cause {
        let step_seconds = if allowance == 0 { STALL_SECONDS } else { u64::from(allowance) };
        match code {
            EXIT_STALLED => Cause::Stalled(step_seconds),
            EXIT_STALLED_DISK => Cause::StalledOnDisk(step_seconds),
            EXIT_NOT_ANSWERING => Cause::NotAnswering(NOT_ANSWERING_AFTER.load(Ordering::Relaxed)),
            EXIT_HELPER_TOO_OLD => Cause::TooOld,
            EXIT_DEVICE_LOST => Cause::LostDevice,
            other => Cause::Crashed(other),
        }
    }

    /// The exit code for the Lua side: 0 for a helper that never ran.
    pub fn code(self) -> u32 {
        match self {
            Cause::Crashed(code) => code,
            Cause::Stalled(_) => EXIT_STALLED,
            Cause::StalledOnDisk(_) => EXIT_STALLED_DISK,
            Cause::NotAnswering(_) => EXIT_NOT_ANSWERING,
            Cause::TooOld => EXIT_HELPER_TOO_OLD,
            Cause::LostDevice => EXIT_DEVICE_LOST,
            Cause::NotStarted(_) => 0,
        }
    }

    /// The words of the WHY line of the box, after "It".
    pub fn word(self) -> String {
        match self {
            // The process ended without a reason of its own while the game ran: a kill
            // (`taskkill`, the task manager) or an exit that no code of the helper names.
            Cause::Crashed(0) => "ended without a reason (exit code 0)".to_string(),
            Cause::Crashed(code) => format!("crashed (exit code {code:#x})"),
            Cause::Stalled(seconds) => format!("stalled for {seconds} s (exit code {EXIT_STALLED})"),
            Cause::StalledOnDisk(seconds) => format!("stalled for {seconds} s while the disk held its writes; another program can keep the disk busy (exit code {EXIT_STALLED_DISK})"),
            Cause::NotAnswering(seconds) => format!("did not answer for {seconds} s (exit code {EXIT_NOT_ANSWERING})"),
            Cause::TooOld => format!("is an older build than akulakhan.dll: install akulakhan.dll, numidium.exe and d3d8.dll from one archive (exit code {EXIT_HELPER_TOO_OLD})"),
            Cause::LostDevice => format!("lost its graphics device (exit code {EXIT_DEVICE_LOST})"),
            Cause::NotStarted(kind) => format!("did not start: {}", kind.why(windows_error_text)),
        }
    }

    /// True when a new helper can take over after this end (the restart design, 5.1). A refusal
    /// of the helper's own (10 to 29) never comes to `found`. An older helper, a helper that did
    /// not start and any other code take the box: 0, 1 (`taskkill /F`) and the end by a person
    /// among them (verdict 1216 D1, verdict 1273 Q3).
    pub fn restarts(self) -> bool {
        match self {
            Cause::LostDevice | Cause::Stalled(_) | Cause::StalledOnDisk(_) | Cause::NotAnswering(_) => true,
            // An NTSTATUS error code: the fast fail of a panic (0xC0000409), an access violation,
            // a stack overflow.
            Cause::Crashed(code) => code >= 0xC000_0000 && code != STATUS_CONTROL_C_EXIT,
            Cause::TooOld | Cause::NotStarted(_) => false,
        }
    }

    /// True when the next helper starts with Direct3D 12 (W884): this one lost its device before
    /// it showed a frame, so the same start would lose it again. The helper's own way to the other
    /// backend is over by then: it ends when the driver gives the device. With Direct3D 12 in use
    /// already, this changes nothing.
    pub fn asks_for_dx12(self, showed_a_frame: bool) -> bool {
        self == Cause::LostDevice && !showed_a_frame
    }
}

/// What the plugin does at a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// A new helper takes over. With `save`, the Lua side saves the game first: at the first
    /// failure since the last forgiveness only (verdict 1216 N1).
    Restart { save: bool },
    /// The box, after the save when `save`.
    Stop { save: bool },
}

impl Decision {
    fn save(self) -> bool {
        match self {
            Decision::Restart { save } | Decision::Stop { save } => save,
        }
    }
}

/// The failures of a series, by the clock of Windows in ms (`GetTickCount64`, verdict 1216 N2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Restarts {
    /// The restarts that are not forgiven.
    count: u32,
    last_failure_ms: u64,
}

impl Restarts {
    /// The decision at a failure of `cause` at `now_ms`; `forgive_ms` is the period of one
    /// forgiveness. The forgiveness comes first: one restart for each full period since the
    /// last failure.
    fn on_failure(&mut self, cause: Cause, now_ms: u64, forgive_ms: u64) -> Decision {
        if self.count > 0 && forgive_ms > 0 {
            let periods = now_ms.saturating_sub(self.last_failure_ms) / forgive_ms;
            self.count = self.count.saturating_sub(u32::try_from(periods).unwrap_or(u32::MAX));
        }
        let save = self.count == 0;
        self.last_failure_ms = now_ms;
        if cause.restarts() && self.count < MOST_RESTARTS {
            self.count += 1;
            Decision::Restart { save }
        } else {
            Decision::Stop { save }
        }
    }
}

/// The failure that was found, and where its path stands.
struct Failure {
    cause: Cause,
    decision: Decision,
    /// The number of the helper that failed: 0 for the first one of the session, n for the one
    /// of the n-th restart (its log and its minidump have `-restart<n>` in their names).
    helper: u32,
    /// The ticks of the performance counter when the cause was found.
    found_at: i64,
    /// The ticks of the first ask of the Lua side for the state, or 0 before it: it is there,
    /// and it calls `handled`.
    asked_at: i64,
    /// The Lua side or `after_present` handled it: the box is up, or a new helper started.
    answered: bool,
}

static FAILURE: Mutex<Option<Failure>> = Mutex::new(None);

/// The restarts of the session, and the name of the save of the first failure of the series.
struct Series {
    restarts: Restarts,
    first_save: Option<String>,
}

impl Series {
    /// The decision at a failure of `cause` (`Restarts::on_failure`). A failure of the helper that
    /// took over (`restarting`) has no save of its own: the series has its save. A series that
    /// starts again forgets the save of the one before.
    fn decide(&mut self, cause: Cause, now_ms: u64, forgive_ms: u64, restarting: bool) -> Decision {
        let decision = match self.restarts.on_failure(cause, now_ms, forgive_ms) {
            Decision::Restart { .. } if restarting => Decision::Restart { save: false },
            Decision::Stop { .. } if restarting => Decision::Stop { save: false },
            decision => decision,
        };
        if decision.save() {
            self.first_save = None;
        }
        decision
    }
}

static SERIES: Mutex<Series> = Mutex::new(Series {
    restarts: Restarts {
        count: 0,
        last_failure_ms: 0,
    },
    first_save: None,
});

/// The number of the helper that runs now: 0, then 1 after the first restart of the session,
/// and so on. The ring of the stream and the log of the helper take it in their names.
static HELPER: AtomicU32 = AtomicU32::new(0);

/// A restart runs: the new helper has not read its first record, or has not shown its first
/// frame. `at_frame_end` looks at the new ring only while this is true.
static WATCHED: AtomicBool = AtomicBool::new(false);

/// The restart that `at_frame_end` follows.
struct Watch {
    helper: u32,
    /// The ticks of the performance counter when the end of the helper before was found.
    old_end: i64,
    read: bool,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// The period of one forgiveness, in ms: [`FORGIVE_SECONDS`], or the value of
/// `NIRENDER_RESTART_FORGIVE_SECONDS` for a test, which one log line names.
fn forgive_ms() -> u64 {
    static PERIOD: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *PERIOD.get_or_init(|| {
        let seconds = crate::switches::number_from_to("NIRENDER_RESTART_FORGIVE_SECONDS", FORGIVE_SECONDS, 1, 86_400);
        if seconds != FORGIVE_SECONDS {
            crate::log!("failure: one restart is forgiven for each {seconds} s of play (NIRENDER_RESTART_FORGIVE_SECONDS)");
        }
        seconds * 1000
    })
}

/// The seconds without a read after which the plugin ended the helper, for the word of
/// [`Cause::NotAnswering`]: set by `capture.rs` before `end_host`.
static NOT_ANSWERING_AFTER: AtomicU64 = AtomicU64::new(0);

/// The plugin ends the helper after `seconds` without a read: the word of the box names them.
pub fn not_answering_after(seconds: u64) {
    NOT_ANSWERING_AFTER.store(seconds, Ordering::Relaxed);
}

/// Keeps the cause and decides: a new helper, or the box. While a restart runs, a failure of
/// the new helper counts in the same series and takes the place of the one before, with no
/// save (verdict 1216 D2). Else the first cause stays. The log names the cause and the decision.
pub fn found(cause: Cause) {
    let mut failure = FAILURE.lock().unwrap();
    let restarting = failure.as_ref().is_some_and(Failure::restart_runs);
    if failure.is_some() && !restarting {
        return;
    }
    // SAFETY: a call of kernel32 with no arguments.
    let now_ms = unsafe { GetTickCount64() };
    let decision = SERIES.lock().unwrap().decide(cause, now_ms, forgive_ms(), restarting);
    let helper = HELPER.load(Ordering::Relaxed);
    let restart = if helper == 0 {
        String::new()
    } else {
        format!(" (restart {helper})")
    };
    crate::log!(
        "failure: {}{restart} {}; {}",
        crate::own_device::host_program(),
        cause.word(),
        decision_text(decision)
    );
    *failure = Some(Failure {
        cause,
        decision,
        helper,
        found_at: ticks(),
        asked_at: 0,
        answered: false,
    });
}

impl Failure {
    /// A new helper took over after this failure: its failure before its first read counts in
    /// the same series.
    fn restart_runs(&self) -> bool {
        self.answered && matches!(self.decision, Decision::Restart { .. })
    }
}

/// The words of the log line of `found` after the cause.
fn decision_text(decision: Decision) -> &'static str {
    match decision {
        Decision::Restart { save: true } => "the game is saved, then a new helper takes over",
        Decision::Restart { save: false } => "a new helper takes over, with no save (the series has its save)",
        Decision::Stop { save: true } => "the game is saved, then the message box",
        Decision::Stop { save: false } => "the message box, with no save (the series has its save)",
    }
}

/// The part of a name of a helper after its program's stem: nothing for the first helper of the
/// session, `-restart<n>` for the helper of the n-th restart.
pub fn helper_suffix(helper: u32) -> String {
    if helper == 0 {
        String::new()
    } else {
        format!("-restart{helper}")
    }
}

/// The failure for the Lua side (`nirender.hostState()`).
pub struct HostState {
    /// The exit code of the helper, 0 for a helper that never ran.
    pub code: u32,
    /// The words of the cause, after "It".
    pub word: String,
    /// The Lua side saves the game first.
    pub save: bool,
    /// A new helper takes over after `handled`; else the box goes up.
    pub restart: bool,
}

/// For `nirender.hostState()`: the failure that was found and not handled yet; `None` while the
/// helper is well, after the box, and while a new helper takes over.
pub fn host_state() -> Option<HostState> {
    let mut failure = FAILURE.lock().unwrap();
    let failure = failure.as_mut().filter(|failure| !failure.answered)?;
    if failure.asked_at == 0 {
        failure.asked_at = ticks();
    }
    Some(HostState {
        code: failure.cause.code(),
        word: failure.cause.word(),
        save: failure.decision.save(),
        restart: matches!(failure.decision, Decision::Restart { .. }),
    })
}

/// For `nirender.failureHandled(saveName, why)`: the Lua side saved the game as `save`, could
/// not (`why`, for example "in this state"), or did not try (`host_state` said no save). With a
/// restart the new helper starts, and the text for the player comes back. Else the box goes up
/// and names the save of the first failure of the series, from Lua's frame on the main thread,
/// outside the device lock. A call that is not on the main thread gives the box too: the restart
/// gives the new helper the state of the stream with the main thread's proof only.
pub fn handled(save: Option<String>, why: Option<String>) -> Option<String> {
    let main_thread = crate::main_thread::MainThread::here();
    let restart = {
        let mut failure = FAILURE.lock().unwrap();
        let failure = failure.as_mut().filter(|failure| !failure.answered)?;
        if let Some(save) = &save {
            SERIES.lock().unwrap().first_save = Some(save.clone());
        }
        match failure.decision {
            Decision::Restart { .. } if main_thread.is_some() => {
                failure.answered = true;
                Some((failure.cause, failure.found_at))
            }
            Decision::Restart { .. } => {
                crate::log!("failure: the call of the Lua side is not on the main thread: no restart, the message box");
                None
            }
            Decision::Stop { .. } => None,
        }
    };
    let Some(((cause, old_end), t)) = restart.zip(main_thread) else {
        let first_save = SERIES.lock().unwrap().first_save.clone();
        if let Some(text) = take_box(&now_line(save.as_deref().or(first_save.as_deref()), why.as_deref())) {
            show(&text);
        }
        return None;
    };
    let helper = HELPER.fetch_add(1, Ordering::Relaxed) + 1;
    *WATCH.lock().unwrap() = Some(Watch {
        helper,
        old_end,
        read: false,
    });
    WATCHED.store(true, Ordering::Release);
    // SAFETY: from Lua on the main thread (`t`), outside the device lock. `check_host` found the
    // end of the helper before, so no process of the old stream runs (the restart design, 4.2).
    unsafe { crate::own_device::restart(helper, &t) };
    Some(restart_text(cause))
}

/// The text for the player after a restart (the restart design, 5.3 item 5).
fn restart_text(cause: Cause) -> String {
    format!("Numidium, the renderer, {} and starts again.", cause.word())
}

/// True while a restart runs: the frame end gives [`at_frame_end`] the words of the new ring.
pub fn restart_watched() -> bool {
    WATCHED.load(Ordering::Acquire)
}

/// At the end of a frame of the new stream while a restart runs: `read` is the bytes that the
/// new helper read, `done_time` the ticks when it showed its last frame (the ring words
/// `RING_READ` and `RING_DONE_TIME`, 0 before). The first read ends the failure (verdict 1216
/// D2); a log line gives each of the two pauses from the end of the helper before (N4).
pub fn at_frame_end(read: u64, done_time: u64) {
    let mut watch = WATCH.lock().unwrap();
    let Some(restart) = watch.as_mut() else {
        WATCHED.store(false, Ordering::Release);
        return;
    };
    let program = crate::own_device::host_program();
    let ms = |since: i64| since as f64 * 1000.0 / ticks_per_second() as f64;
    if !restart.read && read > 0 {
        restart.read = true;
        let mut failure = FAILURE.lock().unwrap();
        // A failure of the new helper found at this frame end stays for its own path.
        if failure.as_ref().is_some_and(Failure::restart_runs) {
            *failure = None;
        }
        crate::log!(
            "failure: the new {program} (restart {}) read its first record {:.0} ms after the end of the one before; the failure is over",
            restart.helper,
            ms(ticks() - restart.old_end)
        );
    }
    if restart.read && done_time != 0 {
        crate::log!(
            "failure: the new {program} (restart {}) showed its first frame {:.0} ms after the end of the one before",
            restart.helper,
            ms(done_time as i64 - restart.old_end)
        );
        *watch = None;
        WATCHED.store(false, Ordering::Release);
    }
}

/// After a Present, outside the device lock: the box without a save, when the Lua side did
/// not ask in time (the mod of the plugin is missing), or asked and did not answer in time.
pub fn after_present() {
    let now = ticks();
    let second = ticks_per_second();
    let late = {
        let failure = FAILURE.lock().unwrap();
        failure
            .as_ref()
            .filter(|failure| !failure.answered)
            .and_then(|failure| lua_late(failure.found_at, failure.asked_at, now, second))
    };
    let Some(why) = late else { return };
    crate::log!("failure: {why}: the box without a save");
    if let Some(text) = take_box(&now_line(None, Some(why))) {
        show(&text);
    }
}

/// The reason for the box without a save, when the Lua side is late at `now`: no ask in
/// [`LUA_WAIT_SECONDS`] after the cause was found, or no answer in [`LUA_ANSWER_SECONDS`]
/// after its first ask; else `None`.
fn lua_late(found_at: i64, asked_at: i64, now: i64, second: i64) -> Option<&'static str> {
    if asked_at == 0 {
        (now - found_at >= LUA_WAIT_SECONDS * second).then_some("without the Lua mod of Numidium (MWSE\\mods\\nirender)")
    } else {
        (now - asked_at >= LUA_ANSWER_SECONDS * second)
            .then_some("because the Lua mod of Numidium (MWSE\\mods\\nirender) did not answer")
    }
}

/// Marks the box as shown, one time, and gives its text; `None` when it was shown. The
/// state's lock is free again before the modal box goes up.
fn take_box(now: &str) -> Option<String> {
    // Before the lock: a look at a file.
    let dump = crate::own_device::helper_dump();
    let mut failure = FAILURE.lock().unwrap();
    let failure = failure.as_mut().filter(|failure| !failure.answered)?;
    failure.answered = true;
    Some(box_text(
        failure.cause,
        now,
        &crate::own_device::host_program(),
        failure.helper,
        dump.as_deref(),
    ))
}

/// Shows the box (the failure-path design, section 5.1): each line of its text goes into the
/// log first, prefixed `box: `, on the caller's thread; with `MGE_XE_BOX_SECONDS=<n>` the box
/// closes itself after n seconds, and the log says whether a click or the time closed it.
///
/// The box runs on a thread of its own, with no owner window, and nobody waits for it (the
/// failure-path design, section 5 "The thread rule"): a modal box on the game's main thread
/// pumps messages into the game's window procedure (a crash in `restartRenderer` at start-up,
/// Hob's run 1c) and holds a close of the game until it is closed (the run
/// 20261027-122536-triage-crash3). On its own thread the box leaves the game's thread to pump
/// its messages: Alt+F4 closes the game at once, with the box up or not.
fn show(text: &str) {
    for line in text.lines().filter(|line| !line.is_empty()) {
        crate::log!("box: {line}");
    }
    // 0 to an hour, as the helper's boxes take the switch (`box_seconds` in host/src/switches.rs).
    // At most an hour: the timeout of the box is in ms, and a larger value overflows it.
    let seconds = crate::switches::parsed("MGE_XE_BOX_SECONDS", "a number of seconds", |value| {
        value.trim().parse::<u32>().ok()
    })
    .map_or(0, |n| n.min(3600));
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide(CAPTION));
    std::thread::spawn(move || {
        const MB_ICONERROR: u32 = 0x10;
        const MB_SETFOREGROUND: u32 = 0x1_0000;
        const MB_TOPMOST: u32 = 0x4_0000;
        let kind = MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST;
        let shown = Instant::now();
        // SAFETY: both strings are zero-ended UTF-16 that the thread owns until the call
        // returns; the function of user32 has the signature of `MessageBoxTimeout` when it is
        // there.
        unsafe {
            match (seconds, message_box_timeout()) {
                (0, _) => MessageBoxW(0, text.as_ptr(), caption.as_ptr(), kind),
                (_, Some(with_timeout)) => with_timeout(0, text.as_ptr(), caption.as_ptr(), kind, 0, seconds * 1000),
                (_, None) => {
                    crate::log!("box: not shown: this Windows has no MessageBoxTimeoutW");
                    0
                }
            }
        };
        crate::log!("{}", closed_line(shown.elapsed(), seconds));
        close_the_game();
    });
}

/// The stop box closed: the game closes, as from its own close button. The game is blind
/// after the failure, and the save is made before the box.
fn close_the_game() {
    const WM_CLOSE: u32 = 0x10;
    let window = crate::own_device::game_window();
    if window == 0 {
        crate::log!("box: the game has no window to close");
        return;
    }
    // SAFETY: a post of a message to a window of this process; a window that is gone takes none.
    let posted = unsafe { PostMessageW(window as isize, WM_CLOSE, 0, 0) } != 0;
    crate::log!(
        "box: the game is closed ({})",
        if posted { "WM_CLOSE to its window" } else { "the post failed" }
    );
}

/// The log line after the box: a box with a time limit that stayed up for the limit was
/// closed by the time, whatever its answer (`MessageBoxTimeoutW` gave the OK answer on the
/// time limit in the run 20261027-130530-c1-stall).
fn closed_line(waited: Duration, limit_seconds: u32) -> String {
    let limit = Duration::from_secs(u64::from(limit_seconds));
    if limit_seconds > 0 && waited + Duration::from_millis(500) >= limit {
        format!("box: closed after {limit_seconds} s, no click (the time limit)")
    } else {
        format!("box: closed by a click after {:.1} s", waited.as_secs_f64())
    }
}

/// `MessageBoxTimeoutW`, when user32 has it.
unsafe fn message_box_timeout() -> Option<MessageBoxTimeout> {
    let user32: Vec<u16> = "user32.dll".encode_utf16().chain([0]).collect();
    let module = crate::win::GetModuleHandleW(user32.as_ptr());
    let function = crate::win::GetProcAddress(module, c"MessageBoxTimeoutW".as_ptr().cast());
    (!function.is_null()).then(|| core::mem::transmute::<*mut core::ffi::c_void, MessageBoxTimeout>(function))
}

/// The NOW line of the box: what the player does. The game has no picture any more: the box
/// closes the game when it closes.
fn now_line(save: Option<&str>, why: Option<&str>) -> String {
    match (save, why) {
        (Some(save), _) => {
            format!("The game was saved as \"{save}\". Close this box: the game closes. Start it again and load the save.")
        }
        (None, Some(why)) => format!("No save was possible {why}. Close this box: the game closes. Start it again."),
        (None, None) => "No save was possible. Close this box: the game closes. Start it again.".to_string(),
    }
}

/// The text of the box: WHAT, WHY, NOW, WHERE (the failure-path design, section 5). `program`
/// is the file name of the host program (`own_device::host_program`), `helper` the number of
/// the helper that failed (its log has [`helper_suffix`] in its name), `dump` the file name of
/// the minidump that this helper wrote (`own_device::helper_dump`), or `None` when it wrote
/// none (W869).
fn box_text(cause: Cause, now: &str, program: &str, helper: u32, dump: Option<&str>) -> String {
    if let Cause::NotStarted(kind) = cause {
        return not_started_box_text(kind, now, program, windows_error_text);
    }
    let suffix = helper_suffix(helper);
    let dump = dump.map_or_else(String::new, |dump| format!(", and the minidump {dump}"));
    format!(
        "Numidium ({program}) has stopped.\n\
         It {}.\n\n\
         {now}\n\n\
         The folder of the game has the details: the logs nirender-host{suffix}.log and mgeXE.log (its lines \
         that start with \"akulakhan.dll: \"){dump}.",
        cause.word()
    )
}

/// The box of a helper that did not start (the start-without-probe design, section 3.2): no
/// helper ran, so its logs and its minidump do not exist; the plugin's lines are in mgeXE.log.
fn not_started_box_text(kind: NotStarted, now: &str, program: &str, windows_text: impl Fn(u32) -> String) -> String {
    format!(
        "Numidium ({program}) did not start.\n\
         {}\n\n\
         {now}\n\n\
         mgeXE.log in the folder of the game has the details (its lines that start with \"akulakhan.dll: \").",
        kind.why(windows_text)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of the three ends of the start, with a made-up text of Windows; and the text of
    /// a real error number, without its end of line.
    #[test]
    fn a_helper_that_did_not_start_has_its_reason_in_the_box() {
        let windows = |error: u32| format!("text of {error}");
        let now = now_line(None, Some("with no game loaded"));
        assert_eq!(
            not_started_box_text(NotStarted::NotCreated(32), &now, "numidium.exe", windows),
            "Numidium (numidium.exe) did not start.\n\
             Windows could not start it: text of 32 (error 32). Another program can hold the file, a virus scanner for example.\n\n\
             No save was possible with no game loaded. Close this box: the game closes. Start it again.\n\n\
             mgeXE.log in the folder of the game has the details (its lines that start with \"akulakhan.dll: \")."
        );
        assert!(NotStarted::NoProgram.why(windows).starts_with("The program is not there."));
        assert!(NotStarted::NoRing.why(windows).starts_with("Windows gave no shared memory"));
        assert_eq!(Cause::NotStarted(NotStarted::NoProgram).code(), 0);
        assert!(Cause::NotStarted(NotStarted::NoRing)
            .word()
            .starts_with("did not start: Windows gave no shared memory"));

        // ERROR_FILE_NOT_FOUND: a text in the language of Windows, one line, no full stop at the end.
        let text = windows_error_text(2);
        assert!(text != "no text" && !text.ends_with('.') && !text.contains('\n'), "{text:?}");
        assert_eq!(windows_error_text(0xFFFF_FFF0), "no text");
        // ERROR_BAD_EXE_FORMAT, the case of a numidium.exe that is no program: its insert goes.
        assert!(!windows_error_text(193).contains("%1"), "{}", windows_error_text(193));
    }

    #[test]
    fn the_words_name_the_cause_and_the_code() {
        assert_eq!(Cause::of_exit_code(0xc000_0409, 5).word(), "crashed (exit code 0xc0000409)");
        assert_eq!(Cause::of_exit_code(30, 5), Cause::Stalled(5));
        assert_eq!(Cause::of_exit_code(30, 0), Cause::Stalled(5));
        assert_eq!(Cause::Stalled(5).word(), "stalled for 5 s (exit code 30)");
        // A stall while the extension loads: the box names the watchdog's 30 s.
        assert_eq!(Cause::of_exit_code(30, 30).word(), "stalled for 30 s (exit code 30)");
        // A stall while the disk held a write of the helper: the box names the disk.
        assert_eq!(Cause::of_exit_code(33, 5), Cause::StalledOnDisk(5));
        assert_eq!(Cause::of_exit_code(33, 0), Cause::StalledOnDisk(5));
        assert_eq!(Cause::StalledOnDisk(5).code(), 33);
        assert_eq!(
            Cause::StalledOnDisk(5).word(),
            "stalled for 5 s while the disk held its writes; another program can keep the disk busy (exit code 33)"
        );
        not_answering_after(10);
        assert_eq!(Cause::of_exit_code(31, 5).word(), "did not answer for 10 s (exit code 31)");
        assert_eq!(Cause::NotAnswering(35).word(), "did not answer for 35 s (exit code 31)");
        assert_eq!(Cause::of_exit_code(0, 5).word(), "ended without a reason (exit code 0)");
        assert_eq!(Cause::of_exit_code(34, 5), Cause::LostDevice);
        assert_eq!(Cause::LostDevice.word(), "lost its graphics device (exit code 34)");
        assert_eq!(Cause::LostDevice.code(), 34);
        assert_eq!(Cause::of_exit_code(32, 0), Cause::TooOld);
        assert_eq!(Cause::TooOld.code(), 32);
        assert!(Cause::TooOld.word().contains("from one archive"), "{}", Cause::TooOld.word());
        assert_eq!(Cause::Crashed(0xc000_0005).code(), 0xc000_0005);
    }

    #[test]
    fn the_box_has_the_four_parts() {
        let text = box_text(
            Cause::Stalled(5),
            &now_line(Some("Numidium autosave 2026-10-27 12:00"), None),
            "numidium.exe",
            0,
            Some("numidium.dmp"),
        );
        assert!(text.starts_with("Numidium (numidium.exe) has stopped.\nIt stalled for 5 s (exit code 30).\n\n"));
        assert!(text.contains("The game was saved as \"Numidium autosave 2026-10-27 12:00\". Close this box: the game closes. Start it again and load the save."));
        assert!(text.ends_with("(its lines that start with \"akulakhan.dll: \"), and the minidump numidium.dmp."));
        // The harness starts nirender-host.exe: the box names that program.
        let harness = box_text(Cause::Stalled(5), "", "nirender-host.exe", 0, Some("nirender-host.dmp"));
        assert!(harness.starts_with("Numidium (nirender-host.exe) has stopped."));
        assert!(harness.ends_with("and the minidump nirender-host.dmp."));
        // The helper of the second restart: its own log and minidump.
        let second = box_text(
            Cause::Crashed(0xc000_0409),
            "",
            "numidium.exe",
            2,
            Some("numidium-restart2.dmp"),
        );
        assert!(
            second.contains("the logs nirender-host-restart2.log and mgeXE.log"),
            "{second}"
        );
        assert!(second.ends_with("and the minidump numidium-restart2.dmp."), "{second}");
        // A helper that wrote no minidump (a kill, exit code 1; a lost device): the box names
        // none (W869).
        let killed = box_text(Cause::Crashed(1), "", "numidium.exe", 0, None);
        assert!(
            killed.ends_with("mgeXE.log (its lines that start with \"akulakhan.dll: \")."),
            "{killed}"
        );
        assert!(!killed.contains("minidump"), "{killed}");
        assert_eq!(
            now_line(None, Some("in this state")),
            "No save was possible in this state. Close this box: the game closes. Start it again."
        );
        assert_eq!(
            now_line(None, None),
            "No save was possible. Close this box: the game closes. Start it again."
        );
    }

    #[test]
    fn the_time_limit_closes_the_box_whatever_its_answer() {
        assert_eq!(
            closed_line(Duration::from_millis(15_200), 15),
            "box: closed after 15 s, no click (the time limit)"
        );
        assert_eq!(
            closed_line(Duration::from_millis(14_600), 15),
            "box: closed after 15 s, no click (the time limit)"
        );
        assert_eq!(
            closed_line(Duration::from_millis(3_200), 15),
            "box: closed by a click after 3.2 s"
        );
        assert_eq!(
            closed_line(Duration::from_millis(20_000), 0),
            "box: closed by a click after 20.0 s"
        );
    }

    #[test]
    fn the_state_goes_from_found_to_the_lua_side_once() {
        // The tests of this module share the one state: this is the only one that sets it.
        assert!(host_state().is_none());
        found(Cause::Crashed(0xc000_0409));
        found(Cause::LostDevice);
        let state = host_state().expect("the cause");
        assert_eq!(
            (state.code, state.word.as_str()),
            (0xc000_0409, "crashed (exit code 0xc0000409)")
        );
        // The first failure of the session: a restart, after a save.
        assert!(state.save && state.restart);
        // The Lua side is there: the plugin waits for its call and shows no box of its own.
        after_present();
        assert!(FAILURE
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|failure| failure.asked_at != 0 && !failure.answered));
    }

    #[test]
    fn a_lua_side_that_does_not_ask_or_does_not_answer_is_late() {
        let second = 1000;
        // No ask: late after 3 s from the cause.
        assert_eq!(lua_late(0, 0, 2_900, second), None);
        assert_eq!(
            lua_late(0, 0, 3_000, second),
            Some("without the Lua mod of Numidium (MWSE\\mods\\nirender)")
        );
        // An ask at 1 s: late 15 s after it, whatever the time of the cause.
        assert_eq!(lua_late(0, 1_000, 15_900, second), None);
        assert_eq!(
            lua_late(0, 1_000, 16_000, second),
            Some("because the Lua mod of Numidium (MWSE\\mods\\nirender) did not answer")
        );
    }

    const MINUTE: u64 = 60_000;
    const FORGIVE: u64 = 5 * MINUTE;

    #[test]
    fn each_end_of_the_table_restarts_or_stops() {
        for (cause, restarts) in [
            (Cause::LostDevice, true),
            (Cause::Stalled(5), true),
            (Cause::StalledOnDisk(5), true),
            (Cause::NotAnswering(10), true),
            (Cause::Crashed(0xC000_0409), true),
            (Cause::Crashed(0xC000_0005), true),
            (Cause::Crashed(0xC000_00FD), true),
            (Cause::Crashed(STATUS_CONTROL_C_EXIT), false),
            (Cause::Crashed(0), false),
            (Cause::Crashed(1), false),
            (Cause::Crashed(41), false),
            (Cause::Crashed(0x8000_0003), false),
            (Cause::TooOld, false),
            (Cause::NotStarted(NotStarted::NoProgram), false),
        ] {
            assert_eq!(cause.restarts(), restarts, "{cause:?}");
        }
        // The exit codes of the table come to these causes.
        for code in [30, 31, 33, 34] {
            assert!(Cause::of_exit_code(code, 5).restarts(), "{code}");
        }
        assert!(!Cause::of_exit_code(32, 5).restarts());
    }

    #[test]
    fn only_a_device_lost_before_the_first_frame_asks_for_direct3d_12() {
        assert!(Cause::of_exit_code(34, 0).asks_for_dx12(false));
        // A loss in play (a driver update, a hang) can come with each backend.
        assert!(!Cause::of_exit_code(34, 5).asks_for_dx12(true));
        for code in [0, 30, 31, 32, 33, 0xc000_0409] {
            assert!(!Cause::of_exit_code(code, 0).asks_for_dx12(false), "{code}");
        }
    }

    #[test]
    fn three_restarts_then_the_box_with_one_save() {
        let mut restarts = Restarts::default();
        let cause = Cause::LostDevice;
        assert_eq!(restarts.on_failure(cause, 1_000, FORGIVE), Decision::Restart { save: true });
        assert_eq!(restarts.on_failure(cause, 2_000, FORGIVE), Decision::Restart { save: false });
        assert_eq!(restarts.on_failure(cause, 3_000, FORGIVE), Decision::Restart { save: false });
        assert_eq!(restarts.on_failure(cause, 4_000, FORGIVE), Decision::Stop { save: false });
    }

    #[test]
    fn one_restart_is_forgiven_for_each_full_period() {
        let mut restarts = Restarts::default();
        let cause = Cause::Crashed(0xC000_0409);
        restarts.on_failure(cause, 0, FORGIVE);
        restarts.on_failure(cause, MINUTE, FORGIVE);
        assert_eq!(restarts.count, 2);
        // Just under one period since the last failure: nothing is forgiven.
        assert_eq!(
            restarts.on_failure(cause, MINUTE + FORGIVE - 1, FORGIVE),
            Decision::Restart { save: false }
        );
        assert_eq!(restarts.count, 3);
        // Two full periods: two are forgiven, then this one counts.
        let later = MINUTE + FORGIVE - 1 + 2 * FORGIVE;
        assert_eq!(restarts.on_failure(cause, later, FORGIVE), Decision::Restart { save: false });
        assert_eq!(restarts.count, 2);
        // All forgiven: the series starts again, with its save.
        let much_later = later + 10 * FORGIVE;
        assert_eq!(
            restarts.on_failure(cause, much_later, FORGIVE),
            Decision::Restart { save: true }
        );
        assert_eq!(restarts.count, 1);
    }

    #[test]
    fn an_end_that_does_not_restart_takes_the_box_and_saves_first_in_a_series() {
        let mut restarts = Restarts::default();
        assert_eq!(
            restarts.on_failure(Cause::Crashed(1), 0, FORGIVE),
            Decision::Stop { save: true }
        );
        let mut restarts = Restarts::default();
        restarts.on_failure(Cause::LostDevice, 0, FORGIVE);
        assert_eq!(
            restarts.on_failure(Cause::Crashed(1), 1_000, FORGIVE),
            Decision::Stop { save: false }
        );
    }

    #[test]
    fn a_failure_of_the_helper_that_took_over_counts_with_no_save() {
        let mut series = Series {
            restarts: Restarts::default(),
            first_save: None,
        };
        assert_eq!(
            series.decide(Cause::LostDevice, 0, FORGIVE, false),
            Decision::Restart { save: true }
        );
        series.first_save = Some("Numidium autosave".to_string());
        // The new helper fails before its first read, even after a full period: no second save,
        // and the save of the series stays for the box.
        assert_eq!(
            series.decide(Cause::Crashed(0xC000_0409), 2 * FORGIVE, FORGIVE, true),
            Decision::Restart { save: false }
        );
        assert_eq!(series.first_save.as_deref(), Some("Numidium autosave"));
        assert_eq!(
            series.decide(Cause::Crashed(1), 2 * FORGIVE + 1, FORGIVE, true),
            Decision::Stop { save: false }
        );
        // A new series after its forgiveness forgets the save of the one before.
        assert_eq!(
            series.decide(Cause::LostDevice, 20 * FORGIVE, FORGIVE, false),
            Decision::Restart { save: true }
        );
        assert_eq!(series.first_save, None);
    }

    #[test]
    fn the_names_and_the_text_of_a_restart() {
        assert_eq!(helper_suffix(0), "");
        assert_eq!(helper_suffix(3), "-restart3");
        assert_eq!(
            restart_text(Cause::LostDevice),
            "Numidium, the renderer, lost its graphics device (exit code 34) and starts again."
        );
    }
}
