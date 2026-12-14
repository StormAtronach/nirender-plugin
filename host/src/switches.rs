//! The diagnostic and test switches of the helper, read from the environment once: none of
//! them is a setting. The log gets one line with each switch that is set and its value at the
//! start (`log_set`), so that a leftover variable of a test leaves a trace, and one line for
//! each value that a read cannot take, which names the switch, the value and what is taken
//! instead. DEVELOPERS.md and the player docs of the plugin name every switch, and
//! `tools/check_readme.py` checks it.

use core::fmt::Display;
use core::str::FromStr;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::wgpu;

/// The prefixes of the switches of the plugin and of the helper.
const PREFIXES: [&str; 3] = ["NIRENDER_", "MGE_XE_", "WGPU_"];

/// The switches, as the environment of the process had them at the first read.
#[derive(Clone, Debug)]
pub(crate) struct Switches {
    /// `MGE_XE_REPLAY_DEBUG=1`: a line for each draw a replay issues, and the values of the
    /// world's start.
    pub(crate) replay_debug: bool,
    /// `MGE_XE_CORES=0`: the threads are left to the scheduler.
    pub(crate) cores_to_scheduler: bool,
    /// `MGE_XE_CLUSTERS=1` or `0`: the clusters of the lights on or off, over the setting.
    pub(crate) clusters: Option<bool>,
    /// `MGE_XE_LIGHTS=world` (the default, the owner's D612): a lit draw of the world takes the
    /// point lights of the world that reach it. A draw lit for each pixel takes them for each
    /// pixel, through the clusters of `WORLD_LIGHTS`. A draw lit for each vertex
    /// (`per_pixel_lighting = false`) takes them as its own list, by its bound. A frame with
    /// no set of the world's lights (no light events of MWSE) keeps the draws' own lights.
    /// `engine`: the lights the engine chose for the draw's node, for the A/B.
    pub(crate) world_lights: bool,
    /// `NIRENDER_BLIND_LIGHT_KEY=0`: a lit draw whose colour cannot take light keeps its lights
    /// ([`crate::light_keys`]). On by default; the switch is for a diagnostic.
    pub(crate) blind_light_key: bool,
    /// `NIRENDER_ZERO_LIGHT_KEY=0`: a lit draw with no lights does not take
    /// [`crate::NO_LIGHTS_BIT`], and its shader keeps the light loop. On by default; the switch
    /// is for a diagnostic.
    pub(crate) zero_light_key: bool,
    /// `MGE_XE_PBR=1`: the PBR maps of a texture (`tag::TEXTURE_COMPANIONS`, W755) go into the
    /// draws whose base map has them, and those draws take [`crate::PBR_BIT`]. Off by default:
    /// the helper then ignores the record, and no draw has the bit.
    pub(crate) pbr: bool,
    /// `MGE_XE_PBR_GREEN_FLIP=1`: the green of each normal map points the other way
    /// ([`crate::PBR_GREEN_FLIP`]), for the test of the sign (W755 T5).
    pub(crate) pbr_green_flip: bool,
    /// `MGE_XE_NO_MADE_LEVELS=1`: a texture with one level keeps it (`made_levels`, W755), for
    /// the replay test of the levels that the helper makes. A test switch only.
    pub(crate) no_made_levels: bool,
    /// `MGE_XE_MADE_LEVELS=budget|all` (W762): `budget` keeps the block budget of each frame
    /// also in a replay, `all` makes all the queued levels in each frame also in the live game
    /// (`made_levels::MadeLevels::drain`, the arm "all at once" of the design's 4.6). Unset,
    /// [`None`]: the live game keeps the budget and a replay makes all, the owner's default after
    /// W762 M2 and M3.
    pub(crate) made_levels_all: Option<bool>,
    /// `MGE_XE_MADE_LEVELS_MS=<ms>` (W770): the GPU time of the made levels of a frame where the
    /// fill stops (`made_levels::Limit::Time`). Unset: [`crate::made_levels::TARGET_MS`].
    pub(crate) made_levels_ms: Option<f64>,
    /// `MGE_XE_MADE_LEVELS_FRAMES=1` (W770 M4): a log line for each reading of the GPU time of
    /// the made levels: the frame, its levels and tails, the predicted and the measured ms, the
    /// delay, the time of each part and the limit of the frame. Off by default.
    pub(crate) made_levels_frames: bool,
    /// `MGE_XE_MIP_NEAREST=1`: each sampler reads the nearest mip level, with no anisotropy
    /// (wgpu wants all filters linear for it), for the softness test of the made levels (W755
    /// test 8). A test switch only.
    pub(crate) mip_nearest: bool,
    /// `MGE_XE_ROUND_DRAWS=1`: each draw into the scene rounds its rgb (not its alpha) to 1/255
    /// after its store clamp (`request::store_wgsl`), for T1 of W766. The shader rounds before
    /// the blend; the store of an 8-bit scene rounds after it, so a blended draw can still
    /// differ. A test switch only; W766's commit 9 removes it.
    pub(crate) round_draws: bool,
    /// `MGE_XE_NO_DITHER=1`: the SDR function of the output pass and of the 8-bit point has no
    /// dither (`crate::gamma::dither_on`), for T1, T3 and T8 of W766. A test switch only; W766's
    /// commit 9 removes it.
    pub(crate) no_dither: bool,
    /// `MGE_XE_DITHER=A0|A1|A2|A3|A4|A5`: the form of the dither of the SDR function, as its index
    /// in [`crate::gamma::DITHER_FORMS`], for the dither study of W766 (stage 2); unset: A4 (R2,
    /// the study's winner, the brief's entry of 19:25). A test switch only; W766's commit 9
    /// removes it.
    pub(crate) dither_form: u32,
    /// `MGE_XE_DITHER_SHIFT=<sx>,<sy>`: whole numbers added to the pixel coordinates of the
    /// dither's noise (the blue noise: its tile; the Bayer cell: its phase), for the dither
    /// study of W766 (stage 2); unset: 0,0. A test switch only; W766's commit 9 removes it.
    pub(crate) dither_shift: [u32; 2],
    /// `MGE_XE_T4_COUNTS=<file>`: a replay counts, before each draw whose blend reads the
    /// destination, the pixels of the scene above 1 in the draw's box, into that file
    /// ([`crate::t4_count`], T4 of W766). A test switch only; W766's commit 10 removes it.
    pub(crate) t4_counts: Option<String>,
    /// `MGE_XE_DRAW_DUMP=<geometry handle, hex>`: the words of each draw of that geometry.
    pub(crate) draw_dump: u32,
    /// `MGE_XE_GPU_TIME=1`: time stamps of the parts of the frame (they cost time).
    pub(crate) gpu_time: bool,
    /// `MGE_XE_LOAD_WATCH=1`: a log line for each frame around a load ([`crate::load_watch`]),
    /// for the measurement of the first seconds after a load (W640). Off by default.
    pub(crate) load_watch: bool,
    /// `MGE_XE_STAGE_SHADERS=0`: no fragment shader for each stage state of the draws
    /// (`crate::stage_shaders`); the world shader's own `fs` draws every draw. On by default.
    pub(crate) stage_shaders: bool,
    /// `MGE_XE_RUNS_DUMP=1`: the runs of the table of each frame.
    pub(crate) runs_dump: bool,
    /// `MGE_XE_HELD_DUMP=<folder>`: a mark whose text starts with `held dump ` writes the
    /// held geometries to a file in that folder (`Player::write_held_dump`, W723 step B).
    pub(crate) held_dump: Option<PathBuf>,
    /// `MGE_XE_INDIRECT=0`: one draw call for each retained draw, no indirect runs: it rules
    /// the indirect runs out when a picture is wrong, and goes around a driver's fault in them.
    pub(crate) indirect: bool,
    /// `MGE_XE_ARRAY_CAP=<n>`: the room of the texture arrays at most n, for the test of a
    /// full room; below 256 the adapter goes to texture tier C, or is refused with
    /// `MGE_XE_TEXTURE_TIER=a`, for the test of the live start with a GPU the renderer cannot
    /// use.
    pub(crate) array_cap: Option<u32>,
    /// `MGE_XE_RECORD_LIMIT=<n>`: at most n draw records (at least 1024), for the test of the
    /// guard of the device's limit.
    pub(crate) record_limit: Option<usize>,
    /// `MGE_XE_SAMPLES=<n>`: the samples for each pixel of the targets of the frame (1, 2, 4
    /// or 8), over the setting of the extension: for an A/B of the multisampling.
    pub(crate) samples: Option<u32>,
    /// `MGE_XE_DEPTH_FORMAT=24`: the depth of the frame in `Depth24PlusStencil8` even when the
    /// adapter has `Depth32FloatStencil8`: for an A/B of the format and the test of its fallback.
    pub(crate) depth24: bool,
    /// `MGE_XE_TABLE_ORDER=grouped|engine`: the order of the table's unsorted draws
    /// ([`crate::table_order::TableOrder`]), over the setting of the extension
    /// ([`crate::Extension::table_order`]); unset, or with a value that is not known, [`None`].
    /// The player prints the route line when it takes the order (`Player::take_table_order`).
    pub(crate) table_order: Option<crate::table_order::TableOrder>,
    /// `MGE_XE_FRAME_LATENCY=<n>` (1 to 3): the frames that may wait for the GPU, over the
    /// setting of the extension ([`crate::Extension::frame_latency`]): for an A/B of the
    /// mouse's lag.
    pub(crate) frame_latency: Option<u32>,
    /// `MGE_XE_WAIT_YIELDS=<n>`: the looks with a yield before this program blocks on the
    /// ring's event when no record waits (256 without it); 0 blocks at once, also while the
    /// game writes its frame. For the A/B of the helper's CPU in the wait.
    pub(crate) wait_yields: Option<u32>,
    /// `NIRENDER_WAKE_BATCH=<bytes>` ([`crate::stream_format::WAKE_BATCH_BYTES`]): the wake
    /// for a batch, on by default with [`crate::stream_format::WAKE_BATCH_DEFAULT`] (W467).
    /// The game wakes this program at a batch of records, and this program sleeps as soon as
    /// it has no record, except while a tile read is in progress. [`None`] when the switch is
    /// [`crate::stream_format::WAKE_BATCH_OFF`]: the wait of before W467.
    pub(crate) wake_batch: Option<u64>,
    /// `MGE_XE_PRESENT=immediate|mailbox|fifo|auto`: the present mode of the window, over
    /// the setting of the extension ([`crate::Extension::vsync`]), for a test.
    pub(crate) present: Option<wgpu::PresentMode>,
    /// `MGE_XE_WINDOW=game`: the surface goes on the window of the game itself, not on a
    /// child window of it: for an A/B of the mouse's lag.
    pub(crate) game_window: bool,
    /// `MGE_XE_WATCHDOG=0`: no watchdog of the frame thread and no limit of the request of the
    /// device ([`crate::watchdog`]): for a test of the plugin's own limit on a stalled helper.
    pub(crate) watchdog: bool,
    /// `MGE_XE_REQUEST_STALL=instance|surface|adapter|device`: the request of the device sleeps
    /// [`crate::request::STALL_SECONDS_FOR_TEST`] at the start of that step of its first
    /// backend, for the test of the limit of a hang at the start ([`crate::watchdog::RequestWatch`]).
    pub(crate) request_stall: Option<crate::request::RequestStep>,
    /// `NIRENDER_FORCE_GROWTH=<n>`: every n frames the retained table grows on purpose, for
    /// the test of its growth; 0 is never.
    pub(crate) force_growth: u32,
    /// `NIRENDER_GROWTH_SHOTS=<prefix>`: a picture after each forced growth, at that prefix.
    pub(crate) growth_shots: Option<String>,
    /// `NIRENDER_FORCE_SEGMENT_GROWTH=<n>`: the segment of the table doubles in the frame of the
    /// n-th draw into a small rendered texture (a fog texture of the map), for the test of a
    /// growth in the middle of a frame; 0 is never.
    pub(crate) force_segment_growth: u32,
    /// `MGE_XE_BOX_SECONDS=<n>`: a message box of this program closes itself after n seconds
    /// (the harness mode of the boxes, [`crate::gpu::refuse`]); 0 or unset: the box waits
    /// for the click. The plugin and MGE XE's d3d8.dll read the same variable for their boxes.
    pub(crate) box_seconds: u32,
    /// `MGE_XE_TEXTURE_TIER=a|c`: the texture binding tier for an A/B on one machine
    /// ([`crate::request::TextureTier`]); unset, tier A when the adapter has the binding arrays,
    /// else tier C.
    pub(crate) texture_tier: Option<crate::request::TextureTier>,
    /// `MGE_XE_OLD_GPU=least|downlevel`: the adapter taken as an old graphics card in the
    /// request ([`crate::request::OldGpu`]); unset, the adapter as it is.
    pub(crate) old_gpu: Option<crate::request::OldGpu>,
    /// `MGE_XE_MEMORY_MINUTES=<n>`: in the live mode the log gets the memory report
    /// ([`crate::gpu::memory_lines`]) at the first frame and then every n minutes; 0 or unset:
    /// none. For a long run (risk 43).
    pub(crate) memory_minutes: u32,
    /// `MGE_XE_GPU_BUDGET_MB=<n>`: the budget of GPU memory is n MiB in place of the driver's,
    /// for the check of a small card on a large one (W719); the use stays the driver's
    /// ([`crate::gpu::apply_budget_switch`]). Without a Vulkan budget it does nothing.
    pub(crate) gpu_budget_mib: Option<u64>,
    /// `MGE_XE_MEMORY_HINTS=memory`: the device asks for [`wgpu::MemoryHints::MemoryUsage`],
    /// smaller blocks of the allocator, for the measurement W1 of W719; unset or `performance`:
    /// [`wgpu::MemoryHints::Performance`].
    pub(crate) memory_usage_hints: bool,
    /// `NIRENDER_OBJECTS_WARN_ALL=1`: each steady frame that makes GPU objects gives its
    /// warning line ([`crate::objects`]). Unset: the first 10 such frames and then each 600th.
    pub(crate) objects_warn_all: bool,
}

impl Switches {
    fn read() -> Switches {
        use wgpu::PresentMode::{AutoNoVsync, Fifo, Immediate, Mailbox};
        let mut read = Read::default();
        let switches = Switches {
            replay_debug: read.on("MGE_XE_REPLAY_DEBUG") == Some(true),
            cores_to_scheduler: read.on("MGE_XE_CORES") == Some(false),
            clusters: read.on("MGE_XE_CLUSTERS"),
            world_lights: read.choice("MGE_XE_LIGHTS", &["world", "engine"]) != Some("engine"),
            blind_light_key: read.on("NIRENDER_BLIND_LIGHT_KEY") != Some(false),
            zero_light_key: read.on("NIRENDER_ZERO_LIGHT_KEY") != Some(false),
            pbr: read.on("MGE_XE_PBR") == Some(true),
            pbr_green_flip: read.on("MGE_XE_PBR_GREEN_FLIP") == Some(true),
            no_made_levels: read.on("MGE_XE_NO_MADE_LEVELS") == Some(true),
            made_levels_all: read.choice("MGE_XE_MADE_LEVELS", &["budget", "all"]).map(|arm| arm == "all"),
            made_levels_ms: read.parsed("MGE_XE_MADE_LEVELS_MS", "a number of ms above 0", |value| {
                value.parse::<f64>().ok().filter(|ms| ms.is_finite() && *ms > 0.0)
            }),
            made_levels_frames: read.on("MGE_XE_MADE_LEVELS_FRAMES") == Some(true),
            mip_nearest: read.on("MGE_XE_MIP_NEAREST") == Some(true),
            round_draws: read.on("MGE_XE_ROUND_DRAWS") == Some(true),
            no_dither: read.on("MGE_XE_NO_DITHER") == Some(true),
            dither_form: read
                .choice("MGE_XE_DITHER", &crate::gamma::DITHER_FORMS)
                .and_then(|form| crate::gamma::DITHER_FORMS.iter().position(|&name| name == form))
                .map_or(crate::gamma::DITHER_DEFAULT, |index| index as u32),
            dither_shift: read
                .parsed("MGE_XE_DITHER_SHIFT", "two whole numbers <sx>,<sy>", dither_shift_of)
                .unwrap_or([0, 0]),
            t4_counts: read.text("MGE_XE_T4_COUNTS"),
            draw_dump: read
                .parsed("MGE_XE_DRAW_DUMP", "a geometry handle in hex", |v| {
                    u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()
                })
                .unwrap_or(0),
            gpu_time: read.on("MGE_XE_GPU_TIME") == Some(true),
            load_watch: read.on("MGE_XE_LOAD_WATCH") == Some(true),
            stage_shaders: read.on("MGE_XE_STAGE_SHADERS") != Some(false),
            runs_dump: read.on("MGE_XE_RUNS_DUMP") == Some(true),
            // An empty value is off: it would name the working folder.
            held_dump: path("MGE_XE_HELD_DUMP").filter(|folder| !folder.as_os_str().is_empty()),
            indirect: read.on("MGE_XE_INDIRECT") != Some(false),
            array_cap: read.number::<u32>("MGE_XE_ARRAY_CAP"),
            record_limit: read.number::<usize>("MGE_XE_RECORD_LIMIT").map(|n| n.max(1024)),
            samples: read.number::<u32>("MGE_XE_SAMPLES").map(|n| n.clamp(1, 8)),
            depth24: read.choice("MGE_XE_DEPTH_FORMAT", &["24", "32"]) == Some("24"),
            table_order: read
                .choice("MGE_XE_TABLE_ORDER", &crate::table_order::TableOrder::NAMES)
                .map(|name| crate::table_order::TableOrder::of(Some(name))),
            frame_latency: read.number::<u32>("MGE_XE_FRAME_LATENCY").map(|n| n.clamp(1, 3)),
            wait_yields: read.number::<u32>("MGE_XE_WAIT_YIELDS"),
            wake_batch: crate::stream_format::wake_batch_of(read.parsed_or(
                "NIRENDER_WAKE_BATCH",
                &crate::stream_format::wake_batch_expected(),
                &crate::stream_format::wake_batch_taken(),
                crate::stream_format::wake_batch,
            )),
            present: read
                .choice("MGE_XE_PRESENT", &["immediate", "mailbox", "fifo", "auto"])
                .map(|mode| match mode {
                    "immediate" => Immediate,
                    "mailbox" => Mailbox,
                    "fifo" => Fifo,
                    _ => AutoNoVsync,
                }),
            game_window: read.choice("MGE_XE_WINDOW", &["game", "child"]) == Some("game"),
            watchdog: read.on("MGE_XE_WATCHDOG") != Some(false),
            request_stall: read
                .choice("MGE_XE_REQUEST_STALL", &["instance", "surface", "adapter", "device"])
                .and_then(crate::request::RequestStep::from_switch),
            force_growth: read.number("NIRENDER_FORCE_GROWTH").unwrap_or(0),
            growth_shots: read.text("NIRENDER_GROWTH_SHOTS"),
            force_segment_growth: read.number("NIRENDER_FORCE_SEGMENT_GROWTH").unwrap_or(0),
            // At most an hour: the timeout of the box is in ms, and a larger value overflows it.
            box_seconds: read
                .parsed("MGE_XE_BOX_SECONDS", "a number of seconds", |v| v.trim().parse::<u32>().ok())
                .map_or(0, |n| n.min(3600)),
            texture_tier: read.choice("MGE_XE_TEXTURE_TIER", &["a", "c"]).map(|tier| {
                if tier == "a" {
                    crate::request::TextureTier::A
                } else {
                    crate::request::TextureTier::C
                }
            }),
            old_gpu: read.choice("MGE_XE_OLD_GPU", &["least", "downlevel"]).map(|old| {
                if old == "least" {
                    crate::request::OldGpu::Least
                } else {
                    crate::request::OldGpu::Downlevel
                }
            }),
            memory_minutes: read.number("MGE_XE_MEMORY_MINUTES").unwrap_or(0),
            gpu_budget_mib: read.parsed("MGE_XE_GPU_BUDGET_MB", "a number of MiB above 0", |v| {
                v.trim().parse::<u64>().ok().filter(|mib| *mib > 0)
            }),
            memory_usage_hints: read.choice("MGE_XE_MEMORY_HINTS", &["performance", "memory"]) == Some("memory"),
            objects_warn_all: read.on("NIRENDER_OBJECTS_WARN_ALL") == Some(true),
        };
        read.report();
        switches
    }
}

/// The reads of the switches. A value that a read cannot take gives a line, printed after
/// all the reads ([`Read::report`]), so that the log has them together.
#[derive(Default)]
struct Read {
    problems: Vec<String>,
}

impl Read {
    /// The value of a switch, when it is set.
    fn text(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    /// A switch that is on (`1`) or off (`0`): `None` when it is not set, or when it has
    /// another value.
    fn on(&mut self, name: &str) -> Option<bool> {
        self.parsed(name, "1 or 0", parse_on)
    }

    /// A number: `None` when the switch is not set, or when it is not a number.
    fn number<T: FromStr>(&mut self, name: &str) -> Option<T> {
        self.parsed(name, "a number", |value| value.parse().ok())
    }

    /// One of the values in `allowed`: `None` when the switch is not set, or has another value.
    fn choice<'a>(&mut self, name: &str, allowed: &[&'a str]) -> Option<&'a str> {
        let expected = allowed.join(", ");
        self.parsed(name, &expected, |value| {
            allowed.iter().copied().find(|allowed| *allowed == value)
        })
    }

    /// The value of a switch through `parse`; a value that `parse` refuses gives a line that
    /// names `expected`, the values that it takes, and "not set" as what is taken.
    fn parsed<T>(&mut self, name: &str, expected: &str, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
        self.parsed_or(name, expected, "not set", parse)
    }

    /// `parsed`, with `taken` as what the line names in place of the bad value.
    fn parsed_or<T>(&mut self, name: &str, expected: &str, taken: &str, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
        let value = self.text(name)?;
        let parsed = parse(&value);
        if parsed.is_none() {
            self.problems.push(bad_value_line(name, &value, expected, taken));
        }
        parsed
    }

    fn report(&self) {
        for line in &self.problems {
            println!("{line}");
        }
    }
}

/// The value of a switch, when it is set: for a program that has this crate as a part and
/// reads switches of its own.
pub fn text(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// A switch that is on (`1`) or off (`0`): `None` when it is not set, or when it has another
/// value, which the log names at once.
pub fn on(name: &str) -> Option<bool> {
    read_now(|read| read.on(name))
}

/// A number; a value that is not one is named in the log at once, and `default` is taken.
pub fn number<T: FromStr + Display>(name: &str, default: T) -> T {
    read_now(|read| read.parsed_or(name, "a number", &default.to_string(), |value| value.parse().ok())).unwrap_or(default)
}

/// The path that a switch names, when it is set: a path is read as it is, not as Unicode.
pub fn path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// The time stamps of the parts of the frame are on (`MGE_XE_GPU_TIME=1`): one read for
/// the renderer and the extension.
pub fn gpu_time() -> bool {
    switches().gpu_time
}

/// One of the values in `allowed`: `None` when the switch is not set, or when it has another
/// value, which the log names at once with the values allowed.
pub fn choice<'a>(name: &str, allowed: &[&'a str]) -> Option<&'a str> {
    read_now(|read| read.choice(name, allowed))
}

/// The value of a switch through `parse`; a value that `parse` refuses is named in the log
/// at once with `expected`, the values that it takes.
pub fn parsed<T>(name: &str, expected: &str, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    read_now(|read| read.parsed(name, expected, parse))
}

/// One read, with its line about a bad value printed at once.
fn read_now<T>(read: impl FnOnce(&mut Read) -> T) -> T {
    let mut reader = Read::default();
    let value = read(&mut reader);
    reader.report();
    value
}

/// `1` is on and `0` is off.
fn parse_on(value: &str) -> Option<bool> {
    match value {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// The shift of `MGE_XE_DITHER_SHIFT`: two whole numbers, `<sx>,<sy>`, each at most 65535.
fn dither_shift_of(value: &str) -> Option<[u32; 2]> {
    let (x, y) = value.split_once(',')?;
    let part = |text: &str| text.trim().parse::<u32>().ok().filter(|&n| n <= 65535);
    Some([part(x)?, part(y)?])
}

fn bad_value_line(name: &str, value: &str, expected: &str, taken: &str) -> String {
    format!("switch {name}={value}: not {expected}; {taken}")
}

/// The switches of the process, read at the first call.
pub(crate) fn switches() -> &'static Switches {
    static SWITCHES: OnceLock<Switches> = OnceLock::new();
    SWITCHES.get_or_init(Switches::read)
}

/// One log line with every switch that is set, for the start of the log, then the lines
/// about the values that the reads cannot take. A name or a value that is not Unicode is
/// shown lossily (`vars` would panic on it).
pub(crate) fn log_set() {
    let variables =
        std::env::vars_os().map(|(name, value)| (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned()));
    println!("{}", set_line(variables));
    let _ = switches();
}

/// The switches among `variables`, in the order of their names.
fn set_line(variables: impl Iterator<Item = (String, String)>) -> String {
    let mut set: Vec<String> = variables
        .filter(|(name, _)| PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    set.sort();
    if set.is_empty() {
        "switches: none set".to_string()
    } else {
        format!("switches set: {}", set.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_takes_1_and_0_only() {
        assert_eq!(parse_on("1"), Some(true));
        assert_eq!(parse_on("0"), Some(false));
        assert_eq!(parse_on("yes"), None);
    }

    #[test]
    fn the_dither_shift_takes_two_whole_numbers() {
        assert_eq!(dither_shift_of("3554,1049"), Some([3554, 1049]));
        assert_eq!(dither_shift_of(" 0 , 7 "), Some([0, 7]));
        for bad in ["3554", "1,2,3", "-1,2", "1.5,2", "70000,1", ""] {
            assert_eq!(dither_shift_of(bad), None, "{bad:?}");
        }
    }

    /// A name of a test switch, from the prefix: a name in quotes would look like a read of
    /// the code to `tools/check_readme.py`, which wants every read in the docs.
    fn test_switch(suffix: &str) -> String {
        format!("{}TEST_SWITCH_{suffix}", PREFIXES[1])
    }

    #[test]
    fn a_read_takes_good_values_and_names_bad_ones() {
        let (on_name, number_name, choice_name, bad) = (
            test_switch("ON"),
            test_switch("NUMBER"),
            test_switch("CHOICE"),
            test_switch("BAD"),
        );
        std::env::set_var(&on_name, "1");
        std::env::set_var(&number_name, "12");
        std::env::set_var(&choice_name, "fifo");
        std::env::set_var(&bad, "many");
        let mut read = Read::default();
        assert_eq!(read.on(&on_name), Some(true));
        assert_eq!(read.on(&test_switch("NOT_SET")), None);
        assert_eq!(read.number::<u32>(&number_name), Some(12));
        assert_eq!(read.choice(&choice_name, &["fifo", "auto"]), Some("fifo"));
        assert!(read.problems.is_empty());

        assert_eq!(read.on(&bad), None);
        assert_eq!(read.number::<u32>(&bad), None);
        assert_eq!(read.choice(&bad, &["fifo", "auto"]), None);
        assert_eq!(
            read.problems,
            [
                format!("switch {bad}=many: not 1 or 0; not set"),
                format!("switch {bad}=many: not a number; not set"),
                format!("switch {bad}=many: not fifo, auto; not set"),
            ]
        );
    }

    #[test]
    fn a_read_of_a_program_gives_the_default_for_a_bad_value() {
        let (debug, words) = (test_switch("DEBUG"), test_switch("WORDS"));
        std::env::set_var(&debug, "0.5");
        std::env::set_var(&words, "many");
        assert_eq!(number(&debug, 0.0), 0.5);
        assert_eq!(number(&words, 0.0), 0.0);
        assert_eq!(number(&test_switch("NOT_SET"), 0.0), 0.0);
        assert_eq!(on(&words), None);
        assert_eq!(choice(&words, &["cpu", "gpu"]), None);
        assert_eq!(text(&words).as_deref(), Some("many"));
        assert_eq!(path(&words).as_deref(), Some(std::path::Path::new("many")));
        assert_eq!(
            bad_value_line(&words, "many", "a number", "0"),
            format!("switch {words}=many: not a number; 0")
        );
    }

    #[test]
    fn the_set_line_names_the_switches_in_order() {
        let (b, a) = (format!("{}B", PREFIXES[0]), format!("{}A", PREFIXES[1]));
        let variables = [("PATH", "x"), (b.as_str(), "2"), (a.as_str(), "1"), ("HOME", "y")];
        let line = set_line(variables.iter().map(|(name, value)| (name.to_string(), value.to_string())));
        assert_eq!(line, format!("switches set: {a}=1, {b}=2"));
        assert_eq!(set_line(std::iter::empty()), "switches: none set");
    }
}
