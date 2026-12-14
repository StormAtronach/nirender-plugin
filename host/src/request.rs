//! The request of the graphics adapter and the device, with its reason when it fails; and
//! what a check of a shader without a GPU takes from the request.
//!
//! The live start and a replay call one function, [`request`]. The needs are what the
//! renderer cannot do without: an adapter, the binding arrays of textures with their room,
//! the BC compression and the sampled textures of a stage ([`required_features`],
//! [`ARRAY_TEXTURES`], [`ARRAY_SAMPLERS`], [`SAMPLED_TEXTURES`]). The rest of the request
//! takes what the adapter has, with a fallback (the float depth, the samples, the line mode,
//! the indirect draws). A refusal names the backend, the adapter and the lack with its
//! number. The backends are tried in an order: with `auto`, Vulkan then Direct3D 12; a named
//! backend first, then the other, with a line. The exit code of a refusal in the live mode
//! is `EXIT_GPU` of `stream_format.rs` (the failure-path page of the project, section 4).

use crate::data::{AUTO_TEXTURE_SLOTS, DEPTH_FORMAT, MIN_TEXTURE_SLOTS, RECORD_STAGES, SAMPLER_CAP, STAGES};
use crate::switches::switches;
use crate::{depth, gpu, retained, WindowTarget};

/// The sampled textures of one stage the renderer requires: a post shader of MGE XE reads up
/// to 22 (10 of its own, the picture, the depth, the waves, the outputs of its passes), and a
/// shader of a mod may read more. One fixed number, not the adapter's: an adapter with
/// fewer fails in the game whatever a check says.
pub const SAMPLED_TEXTURES: u32 = 32;
/// The room for textures in the binding arrays of a frame that the renderer requires.
pub const ARRAY_TEXTURES: u32 = MIN_TEXTURE_SLOTS;
/// The room for samplers in the binding arrays of a frame that the renderer requires.
pub const ARRAY_SAMPLERS: u32 = 8;

/// The features the request requires of every adapter: those of tier C, which has no
/// binding arrays. The optional ones of the request (the line mode, the timestamps, the
/// indirect draws, the float depth) are taken when the adapter has them; they map to no
/// capability of a shader.
pub fn required_features() -> wgpu::Features {
    required_features_of(TextureTier::C)
}

/// The features that the request requires for a tier: the arrays only for tier A.
pub fn required_features_of(tier: TextureTier) -> wgpu::Features {
    match tier {
        TextureTier::A => wgpu::Features::TEXTURE_COMPRESSION_BC | array_features(),
        TextureTier::C => wgpu::Features::TEXTURE_COMPRESSION_BC,
    }
}

/// The limits of the request that do not depend on the adapter: what a check of a shader
/// without a GPU compares. The request takes the sizes (the largest texture, the buffers,
/// the room of the arrays) from the adapter.
pub fn fixed_limits() -> wgpu::Limits {
    wgpu::Limits {
        max_sampled_textures_per_shader_stage: SAMPLED_TEXTURES,
        ..wgpu::Limits::default()
    }
}

/// `MGE_XE_OLD_GPU=least|downlevel`: the adapter taken as an old graphics card, for a test of
/// the path of old hardware on any machine. The request sees the features and the limits of
/// the profile in the place of the adapter's (each limit at most the adapter's), and
/// the device gets them, so that wgpu's validation refuses anything above them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OldGpu {
    /// `least`: the limits that the request asks for ([`fixed_limits`]: wgpu's defaults with
    /// 32 sampled textures in a stage; buffers of 256 MiB and storage bindings of 128 MiB),
    /// with textures of 16384, as every Direct3D 12 adapter of wgpu has (the atlas of MGE XE's
    /// distant statics is 16384 wide). A real adapter of tier C (on Direct3D 12, resource
    /// binding tier 2, NVIDIA Kepler; wgpu 30 offers no tier 1 adapter) is above it in each
    /// limit.
    Least,
    /// `downlevel`: wgpu's downlevel limits (textures of 2048, 4 storage buffers in a stage),
    /// a class of adapter below the backends of the renderer: the request names the lacks.
    Downlevel,
}

impl OldGpu {
    pub fn name(self) -> &'static str {
        match self {
            OldGpu::Least => "least",
            OldGpu::Downlevel => "downlevel",
        }
    }

    /// The limits of the profile, at most the adapter's.
    fn limits(self, adapter: &wgpu::Limits) -> wgpu::Limits {
        let profile = match self {
            OldGpu::Least => wgpu::Limits {
                max_texture_dimension_2d: 16384,
                ..fixed_limits()
            },
            OldGpu::Downlevel => wgpu::Limits::downlevel_defaults(),
        };
        profile.or_worse_values_from(adapter)
    }

    /// The features of the profile: the BC compression and the line mode, which every Direct3D
    /// 12 adapter of wgpu has, and a Vulkan adapter with `fillModeNonSolid`. No binding arrays
    /// (texture tier C), no float depth, no time stamps, no first instance or count of indirect
    /// draws.
    fn features(self) -> wgpu::Features {
        wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::POLYGON_MODE_LINE
    }
}

/// How the world shader takes the textures of a draw (milestone 12, the texture binding tiers:
/// the design `notes/designs-2026-10/texture-tiers-design.md` of the Numidium project).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureTier {
    /// The binding arrays of the frame: one group for the draws of a pass; a draw's record names
    /// the slot of each stage's texture and sampler. The adapter needs `array_features` and
    /// the room of [`ARRAY_TEXTURES`] and [`ARRAY_SAMPLERS`].
    A,
    /// No binding arrays: a group of the 8 textures and the 8 samplers of the stages for each
    /// set (`Renderer::stage_group`), bound before each draw or call of the table that takes
    /// another set. For an adapter without the arrays.
    C,
}

impl TextureTier {
    pub fn name(self) -> &'static str {
        match self {
            TextureTier::A => "a",
            TextureTier::C => "c",
        }
    }
}

/// The world shader of tier C: the source of tier A with the two binding arrays of group 1
/// replaced by 8 textures (`t0` to `t7`, bindings 0 to 7) and 8 samplers (`s0` to `s7`,
/// bindings 8 to 15), and each stage sampling its own pair. Every stage of a draw samples
/// its pair: an unused stage has the white texture and a plain sampler in its group. A
/// stage's pair may be read in more than one place (`cloud_texture` reads the first), and its
/// texture may be queried alone (`first_map_size` reads the first's size).
pub fn tier_c_shader_source(source: &str) -> String {
    let mut out = source.replacen("enable wgpu_binding_array;\n", "", 1);
    let arrays = "@group(1) @binding(0) var textures: binding_array<texture_2d<f32>>;\n@group(1) @binding(1) var samplers: binding_array<sampler>;\n";
    assert!(
        out.contains(arrays),
        "the binding arrays of group 1 are not in the world shader"
    );
    let mut fixed = String::new();
    for stage in 0..STAGES {
        fixed += &format!("@group(1) @binding({stage}) var t{stage}: texture_2d<f32>;\n");
    }
    for stage in 0..STAGES {
        fixed += &format!("@group(1) @binding({}) var s{stage}: sampler;\n", STAGES + stage);
    }
    out = out.replacen(arrays, &fixed, 1);
    for stage in 0..STAGES {
        let indexed = array_pair_text(stage);
        assert!(out.contains(&indexed), "stage {stage} does not sample the arrays");
        out = out.replace(&indexed, &format!("t{stage}, s{stage}"));
        // A query of the texture alone (its size and levels: `first_map_size`, `first_map_levels`).
        out = out.replace(
            &format!("textures[draws[record].stages[{stage}].slots.x]"),
            &format!("t{stage}"),
        );
    }
    // The PBR maps (W755, `pbr_map`): tier C has no draw with PBR_BIT (`Renderer::pbr_maps`), so the
    // read takes stage 0's pair and nothing calls it.
    assert!(out.contains(PBR_MAP_PAIR), "the world shader does not read the PBR maps");
    out = out.replace(PBR_MAP_PAIR, "t0, s0");
    assert!(
        !out.contains("textures[") && !out.contains("samplers["),
        "the world shader reads the arrays in another place"
    );
    out
}

/// The texture and the sampler of the read of a PBR map in the world shader (`pbr_map`).
const PBR_MAP_PAIR: &str = "textures[slot], samplers[draws[record].stages[0].slots.y]";

/// The text of the world shader that reads the texture and the sampler of stage `stage` from the
/// binding arrays: a stage of the record by its index, a later stage from the overflow record
/// (`stage_record` of the shader).
fn array_pair_text(stage: usize) -> String {
    let (holder, place) = if stage < RECORD_STAGES {
        ("record".to_string(), stage)
    } else {
        (format!("stage_record({stage}u)"), stage - RECORD_STAGES)
    };
    format!("textures[draws[{holder}].stages[{place}].slots.x], samplers[draws[{holder}].stages[{place}].slots.y]")
}

/// The source of the world shader with the text of an extension (its sky and draw parts):
/// `shader.wgsl`, the depth functions after its `enable` directives, the cone of a spot light
/// ([`crate::spot::WGSL`], for the shader and the extension), then the extension's text with
/// the record of the draw read as `draws[record]` and sent through the functions of the shader.
/// A text without the line of `MGE_XE_TONE_AT_END` ([`crate::extension::tone_at_end_wgsl`]) gets
/// the line of "mge" (false).
pub fn world_shader_source(extension_text: &str) -> String {
    let extension = retained::rewrite_extension_text(&extension_text.replace("draw.", "draws[record]."));
    let extension = if extension.contains(crate::extension::TONE_AT_END_CONST) {
        extension
    } else {
        format!("{}{extension}", crate::extension::tone_at_end_wgsl(false))
    };
    let clouds = if extension.contains("fn extension_clouds_color(") {
        ""
    } else {
        PLAIN_CLOUDS_COLOR
    };
    let no_lights = if extension.contains("fn extension_no_lights_shade(") {
        ""
    } else {
        NO_LIGHTS_SHADE
    };
    let particles = if extension.contains("fn extension_particle_color(") {
        ""
    } else {
        PLAIN_PARTICLE_COLOR
    };
    format!(
        "{}\n{}\n{}\n{}\n{EXTENSION_BEGIN}{extension}\n{EXTENSION_END}{clouds}{no_lights}{particles}",
        include_str!("shader.wgsl"),
        world_store_wgsl(),
        depth::wgsl(),
        crate::spot::WGSL
    )
}

/// The store of "mge" as WGSL (W766, the brief's item 4): `mge_xe_store(colour)` clamps a draw's
/// colour to 0..1. Each host entry of a draw into the scene returns its colour through it, after
/// the hooks of an extension or a mod, so that their text cannot drop it.
/// - An 8-bit target clamps the colour of the shader to 0..1 before its blend. With the clamp in
///   the shader, a float scene gets the same colour into the blend.
/// - `MGE_XE_ROUND_DRAWS=1` (a test switch of T1, `crate::switches`) also rounds the rgb to
///   1/255. It rounds before the blend; the store of an 8-bit target rounds after it. The alpha
///   stays unrounded: an 8-bit target uses the source alpha unrounded as the blend factor.
pub fn store_wgsl() -> String {
    store_wgsl_keeping("", None)
}

/// The name of the override constant of [`store_keeping_wgsl`].
pub const KEEPS_ABOVE_1: &str = "mge_xe_keeps_above_1";

/// The store of a draw that keeps its values above 1 in a global tone mode (W766 commit 6, the
/// design's 3.2 list), for the pipelines of an extension. The override constant
/// `mge_xe_keeps_above_1` (default false, the store of [`store_wgsl`]) is set when the pipeline
/// is made ([`keeps_above_1_constant`]): true, and `mge_xe_store(colour)` takes only the lower
/// bound, max(colour, 0); a negative value has no meaning in the scene. The text is the same in
/// both modes, and the function keeps its name, so the check that each entry returns through it
/// holds in both.
pub fn store_keeping_wgsl() -> String {
    store_wgsl_keeping(&format!("override {KEEPS_ABOVE_1}: bool = false;\n"), Some(KEEPS_ABOVE_1))
}

/// The pipeline constant of [`store_keeping_wgsl`] for a pipeline of `scene`'s session: its tone
/// mode ([`crate::SceneView::tone_at_end`]). Only for a module with that store: wgpu refuses a
/// constant that a module does not declare.
pub fn keeps_above_1_constant(scene: &crate::SceneView) -> (&'static str, f64) {
    (KEEPS_ABOVE_1, f64::from(u8::from(scene.tone_at_end)))
}

/// The store of the world shader: a draw of `KEEPS_ABOVE_1_BITS` (shader.wgsl) keeps its values
/// above 1 when `MGE_XE_TONE_AT_END` ([`crate::extension::tone_at_end_wgsl`]) is true.
fn world_store_wgsl() -> String {
    store_wgsl_keeping("", Some("MGE_XE_TONE_AT_END && (draw_counts_w() & KEEPS_ABOVE_1_BITS) != 0u"))
}

/// The store's text: `declaration` before it, and with `keeps`, the WGSL condition for the lower
/// bound alone. Without it, the store of "mge" as commit 5 has it.
fn store_wgsl_keeping(declaration: &str, keeps: Option<&str>) -> String {
    let round = crate::switches::switches().round_draws;
    let keeping = keeps.map_or(String::new(), |keeps| {
        // The alpha stays in 0..1: a blend with OneMinusSrcAlpha of an alpha above 1 would give
        // the destination a factor below 0.
        format!("    if {keeps} {{\n        return vec4f(max(colour.rgb, vec3f(0.0)), clamp(colour.a, 0.0, 1.0));\n    }}\n")
    });
    format!(
        "
{declaration}const MGE_XE_ROUND_DRAWS: bool = {round};
fn mge_xe_store(colour: vec4f) -> vec4f {{
{keeping}    let stored = clamp(colour, vec4f(0.0), vec4f(1.0));
    if MGE_XE_ROUND_DRAWS {{
        return vec4f(floor(stored.rgb * 255.0 + 0.5) / 255.0, stored.a);
    }}
    return stored;
}}
"
    )
}

/// The line before the extension's text in the world shader's text ([`world_shader_source`]). The
/// text before it is the crate's own. The rewrite of a stage key
/// ([`crate::stage_shaders`]) searches the parts that it needs one time there only: the text of
/// an extension or of a mod's file is not ours, and a second copy of such a part in it must not
/// make a rewrite fail.
pub(crate) const EXTENSION_BEGIN: &str = "// EXTENSION TEXT BEGIN: the crate's own text ends here.\n";
/// The line after the extension's text; the crate's default functions follow it.
pub(crate) const EXTENSION_END: &str = "// EXTENSION TEXT END\n";

/// The line of the world shader that names its debug view (shader.wgsl).
const DEBUG_VIEW_LINE: &str = "const DEBUG_VIEW: u32 = 0u;";

/// The text of the world shader's variant ([`crate::debug_lines::world_variant`]): the text
/// with the variant's id on its one `DEBUG_VIEW` line. None when the text does not have that
/// line exactly once: a missed line would give a variant equal to normal play, with no error.
pub fn world_variant_source(source: &str, variant: u32) -> Option<String> {
    if source.matches(DEBUG_VIEW_LINE).count() != 1 {
        return None;
    }
    Some(source.replacen(DEBUG_VIEW_LINE, &format!("const DEBUG_VIEW: u32 = {variant}u;"), 1))
}

/// `extension_no_lights_shade` of an extension that makes no colour in the vertex stage for a
/// draw with no lights: the vertex stage's colour stays ([`crate::NO_LIGHTS_BIT`]).
const NO_LIGHTS_SHADE: &str = "fn extension_no_lights_shade(vertex_color: vec4f, color: vec4f) -> vec4f { return color; }\n";

/// `extension_clouds_color` of an extension that has none: the colour of the vertex times the
/// first texture ([`crate::CLOUDS_HOOK_BIT`]).
const PLAIN_CLOUDS_COLOR: &str =
    "fn extension_clouds_color(p: CloudPixel) -> vec4f { return p.color * cloud_texture(p.texcoords); }\n";

/// `extension_particle_color` of an extension that has none: the colour of the stages stays
/// ([`crate::PARTICLE_HOOK_BIT`]).
const PLAIN_PARTICLE_COLOR: &str = "fn extension_particle_color(p: ParticlePixel) -> vec4f { return p.color; }\n";

fn array_features() -> wgpu::Features {
    wgpu::Features::TEXTURE_BINDING_ARRAY
        | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
}

/// A backend, an adapter and a device that have what the renderer needs, with the choices
/// made from what the adapter has.
pub(crate) struct Request {
    pub info: wgpu::AdapterInfo,
    pub surface: Option<wgpu::Surface<'static>>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The format of the output: the wanted one, or a format of the surface without sRGB. The
    /// window's picture has it, and so do the replay's pictures.
    pub output_format: wgpu::TextureFormat,
    /// The format of the scene: the back buffer and every pipeline that draws into it
    /// ([`scene_format_of`]).
    pub scene_format: wgpu::TextureFormat,
    pub present_modes: Vec<wgpu::PresentMode>,
    pub depth_format: wgpu::TextureFormat,
    /// The samples of each pixel of the frame: the largest count up to the wanted one that
    /// the adapter has for the colour and the depth format.
    pub samples: u32,
    /// The room of the texture array and of the sampler array of a frame.
    pub array_cap: u32,
    pub sampler_cap: u32,
    /// How the world shader takes the textures ([`TextureTier`]).
    pub tier: TextureTier,
    /// The features and the limits of the adapter as the request took them: with
    /// `MGE_XE_OLD_GPU`, those of the profile ([`OldGpu`]).
    pub features: wgpu::Features,
    pub limits: wgpu::Limits,
}

impl Request {
    /// The lines of the log about the request, as the live start prints them.
    pub(crate) fn report(&self) {
        println!("adapter: {}", adapter_line(&self.info));
        if self.surface.is_some() {
            println!("window: the present modes of the surface are {:?}", self.present_modes);
        }
        println!(
            "depth: {:?}, {} (the adapter {} Depth32FloatStencil8{})",
            self.depth_format,
            if depth::reversed() { "reversed" } else { "plain" },
            if self.features.contains(wgpu::Features::DEPTH32FLOAT_STENCIL8) {
                "has"
            } else {
                "lacks"
            },
            if switches().depth24 { "; MGE_XE_DEPTH_FORMAT=24" } else { "" }
        );
        println!("multisampling: {} samples for each pixel of the frame", self.samples);
        println!("formats: scene {:?}, output {:?}", self.scene_format, self.output_format);
        if let Some(old) = switches().old_gpu {
            println!(
                "old graphics card: MGE_XE_OLD_GPU={}: the features the BC compression and the line mode; textures up to {}, {} sampled textures in a stage, {} storage buffers in a stage, storage bindings of {} MiB",
                old.name(),
                self.limits.max_texture_dimension_2d,
                self.limits.max_sampled_textures_per_shader_stage,
                self.limits.max_storage_buffers_per_shader_stage,
                self.limits.max_storage_buffer_binding_size >> 20
            );
        }
        match self.tier {
            TextureTier::A => println!(
                "texture tier: a (binding arrays: room for {} textures and {} samplers)",
                self.array_cap, self.sampler_cap
            ),
            TextureTier::C => println!(
                "texture tier: c (a group of {STAGES} textures and {STAGES} samplers for each set; no binding arrays)"
            ),
        }
    }
}

/// Why a backend cannot serve: the adapter when there is one, and the lack with its number.
/// Without an adapter, `reason` follows the name of the backend in the box ("Vulkan did not
/// load: ...").
#[derive(Debug, Clone)]
pub struct Refusal {
    pub backend: wgpu::Backends,
    pub adapter: Option<String>,
    pub reason: String,
    /// The backend did not load or names no card: the box ends with the advice to update the
    /// graphics driver.
    pub update_driver: bool,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "{}: {}: {}",
            backend_name(self.backend),
            self.adapter.as_deref().unwrap_or("no adapter"),
            self.reason
        )
    }
}

/// The steps of the request of one backend: each has a log line at its start and its time at
/// its end, and the box of a hang names the step in progress ([`refuse_hang`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestStep {
    /// Each try makes a new instance; for Vulkan it loads the loader and the layers that other
    /// programs installed.
    Instance = 1,
    Surface = 2,
    Adapter = 3,
    Device = 4,
}

impl RequestStep {
    const ALL: [RequestStep; 4] = [Self::Instance, Self::Surface, Self::Adapter, Self::Device];

    fn name(self) -> &'static str {
        match self {
            Self::Instance => "the instance",
            Self::Surface => "the surface",
            Self::Adapter => "the adapter",
            Self::Device => "the device",
        }
    }

    fn from_code(code: u8) -> Option<RequestStep> {
        Self::ALL.into_iter().find(|step| *step as u8 == code)
    }

    /// The step of `MGE_XE_REQUEST_STALL` (its name without "the ").
    pub(crate) fn from_switch(word: &str) -> Option<RequestStep> {
        Self::ALL
            .into_iter()
            .find(|step| step.name().strip_prefix("the ") == Some(word))
    }
}

/// The sleep of `MGE_XE_REQUEST_STALL`: longer than the limit of the request and the plugin's
/// limit of 60 s, so that the null test (`MGE_XE_WATCHDOG=0`) ends by the plugin's limit.
pub(crate) const STALL_SECONDS_FOR_TEST: u64 = 120;

/// A step of the request in progress ([`step_begins`]).
struct StepInProgress {
    backend: wgpu::Backends,
    step: RequestStep,
    started: std::time::Instant,
}

/// The start of a step of the request: the check for a refusal in progress
/// ([`gpu::after_request_step`]), its log line, its name for the watchdog, and the sleep of
/// `MGE_XE_REQUEST_STALL` (once, so on the first backend).
fn step_begins(backend: wgpu::Backends, step: RequestStep) -> StepInProgress {
    // The limit counts the whole request: the watchdog can refuse between the end of one step and
    // the start of the next. No new call of the driver after that.
    gpu::after_request_step();
    println!("gpu: {}: {}", backend_name(backend), step.name());
    crate::watchdog::request_step(backend, step as u8);
    static STALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if switches().request_stall == Some(step) && !STALLED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        println!("gpu: MGE_XE_REQUEST_STALL: {} sleeps {STALL_SECONDS_FOR_TEST} s", step.name());
        std::thread::sleep(std::time::Duration::from_secs(STALL_SECONDS_FOR_TEST));
    }
    StepInProgress {
        backend,
        step,
        started: std::time::Instant::now(),
    }
}

impl StepInProgress {
    /// The end of the step: its time in the log, then the check for a refusal that came while
    /// it ran ([`gpu::after_request_step`]), before its result is used.
    fn end(self) {
        println!(
            "gpu: {}: {}: {} ms",
            backend_name(self.backend),
            self.step.name(),
            self.started.elapsed().as_millis()
        );
        gpu::after_request_step();
    }
}

/// The backends in the order they are tried: a named one first, then the other; `auto`
/// (the primary backends) is Vulkan, then Direct3D 12.
fn order(backends: wgpu::Backends) -> Vec<wgpu::Backends> {
    if backends == wgpu::Backends::DX12 {
        vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN]
    } else if backends == wgpu::Backends::VULKAN || backends.contains(wgpu::Backends::VULKAN | wgpu::Backends::DX12) {
        vec![wgpu::Backends::VULKAN, wgpu::Backends::DX12]
    } else {
        vec![backends]
    }
}

fn backend_name(backend: wgpu::Backends) -> &'static str {
    match backend {
        wgpu::Backends::VULKAN => "vulkan",
        wgpu::Backends::DX12 => "dx12",
        _ => "other",
    }
}

/// The name of a backend in the words of a box.
fn backend_title(backend: wgpu::Backends) -> &'static str {
    match backend {
        wgpu::Backends::VULKAN => "Vulkan",
        wgpu::Backends::DX12 => "Direct3D 12",
        _ => "The backend",
    }
}

/// Why `backend` gave no adapter, in the words of a box, from the fields of wgpu's error; and
/// whether a new graphics driver can help. The fields follow the order of wgpu's own text
/// (wgpu-types `RequestAdapterError`). They are not a stable interface of wgpu: a value that is
/// not known keeps wgpu's sentence.
fn no_adapter_words(backend: wgpu::Backends, error: &wgpu::RequestAdapterError) -> (String, bool) {
    let wgpu_words = (format!("gave no adapter: {error}"), false);
    let wgpu::RequestAdapterError::NotFound {
        active_backends,
        supported_backends,
        no_adapter_backends,
        incompatible_surface_backends,
        ..
    } = error
    else {
        return wgpu_words;
    };
    if !supported_backends.contains(backend) {
        wgpu_words
    } else if no_adapter_backends.contains(backend) {
        let needs = if backend == wgpu::Backends::DX12 {
            " (it needs shader model 6 and a current driver)"
        } else {
            ""
        };
        (format!("names no graphics card that the renderer can use{needs}"), true)
    } else if incompatible_surface_backends.contains(backend) {
        (
            "has no graphics card that can draw into the window of the game".to_string(),
            false,
        )
    } else if !active_backends.contains(backend) {
        (did_not_load_words(backend), true)
    } else {
        wgpu_words
    }
}

/// The words of a backend that did not load.
fn did_not_load_words(backend: wgpu::Backends) -> String {
    let what = if backend == wgpu::Backends::VULKAN {
        ": no Vulkan driver is installed, or it is broken"
    } else {
        ""
    };
    format!("did not load{what}")
}

/// The words of a surface that the backend did not make (`what`), and whether a new graphics
/// driver can help. A backend that did not load makes no surface either, and that comes first
/// (the request makes the surface before it asks for the adapter): wgpu's words for the load
/// say why, `failure` ([`crate::wgpu_log::take_backend_failure`]).
fn no_surface_words(backend: wgpu::Backends, what: String, failure: Option<&str>) -> (String, bool) {
    match failure {
        Some(failure) => (with_wgpu_words(did_not_load_words(backend), Some(failure)), true),
        None => (what, false),
    }
}

fn adapter_line(info: &wgpu::AdapterInfo) -> String {
    format!(
        "{} ({:?}, driver {} {})",
        info.name, info.backend, info.driver, info.driver_info
    )
}

/// Asks the backends in their order for an adapter and a device with what the renderer
/// needs; the first that serves is the answer. With a window, the surface is made on it in
/// the same try, since a surface belongs to the instance of its backend. When no backend
/// serves, every refusal comes back in the order of the tries.
pub(crate) fn request(
    backends: wgpu::Backends,
    window: Option<WindowTarget>,
    wanted_format: wgpu::TextureFormat,
    texture_slots: u32,
    samples: u32,
) -> Result<Request, Vec<Refusal>> {
    let _log = crate::wgpu_log::RequestLog::begin();
    let _watch = crate::watchdog::RequestWatch::begin();
    let mut refusals = Vec::new();
    for backend in order(backends) {
        match try_backend(backend, window.as_ref(), wanted_format, texture_slots, samples) {
            Ok(request) => {
                for refusal in &refusals {
                    println!("gpu: {refusal}; {} serves instead", backend_name(backend));
                }
                return Ok(request);
            }
            Err(refusal) => refusals.push(refusal),
        }
    }
    Err(refusals)
}

/// One backend: the instance, the surface of the window, the adapter, the needs, the device.
fn try_backend(
    backend: wgpu::Backends,
    window: Option<&WindowTarget>,
    wanted_format: wgpu::TextureFormat,
    texture_slots: u32,
    samples: u32,
) -> Result<Request, Refusal> {
    let refuse = |adapter: Option<String>, reason: String| Refusal {
        backend,
        adapter,
        reason,
        update_driver: false,
    };
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = backend;
    // The WGPU_* variables of the environment can change the flags, for a test (for
    // example WGPU_VALIDATION_INDIRECT_CALL=0).
    // The arguments of the indirect draws are this program's own: no validation of them
    // by a compute pass (`WGPU_VALIDATION_INDIRECT_CALL=1` puts it back).
    descriptor.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    descriptor.flags = descriptor.flags.with_env();
    descriptor.backend_options = backend_options();
    let step = step_begins(backend, RequestStep::Instance);
    let instance = wgpu::Instance::new(descriptor);
    step.end();
    // wgpu's own words when the backend did not load: only its debug line has them.
    let load_failure = crate::wgpu_log::take_backend_failure();

    let no_surface = |what: String| {
        let (words, update_driver) = no_surface_words(backend, what, load_failure.as_deref());
        Refusal {
            update_driver,
            ..refuse(None, words)
        }
    };
    let step = step_begins(backend, RequestStep::Surface);
    let surface = match window {
        None => Ok(None),
        Some(WindowTarget::Own(window)) => instance
            .create_surface(window.clone())
            .map(Some)
            .map_err(|error| no_surface(format!("made no surface on the window: {error}"))),
        // The game's window lives until the game ends, and this program ends with it.
        Some(WindowTarget::Game(handle)) => {
            use winit::raw_window_handle::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
            extern "system" {
                fn GetWindowLongPtrW(window: isize, index: i32) -> isize;
            }
            // Vulkan wants the module of the window (GWLP_HINSTANCE).
            let mut window = Win32WindowHandle::new(*handle);
            // SAFETY: the handle is the game's window, which outlives this program; the
            // display handle of Windows needs no object.
            let surface = unsafe {
                window.hinstance = std::num::NonZeroIsize::new(GetWindowLongPtrW(handle.get(), -6));
                instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
                    raw_window_handle: RawWindowHandle::Win32(window),
                })
            };
            surface
                .map(Some)
                .map_err(|error| no_surface(format!("made no surface on the window of the game: {error}")))
        }
    };
    step.end();
    let surface = surface?;

    let step = step_begins(backend, RequestStep::Adapter);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface.as_ref(),
        force_fallback_adapter: false,
        ..Default::default()
    }));
    step.end();
    let adapter = adapter.map_err(|error| {
        let (mut words, update_driver) = no_adapter_words(backend, &error);
        // Direct3D 12 names no card: its reason for each card, from wgpu-hal.
        let no_card = matches!(&error, wgpu::RequestAdapterError::NotFound { no_adapter_backends, .. }
            if no_adapter_backends.contains(backend));
        if backend == wgpu::Backends::DX12 && no_card {
            for line in dx12_card_lines() {
                words.push('\n');
                words.push_str(&line);
            }
        }
        Refusal {
            update_driver,
            ..refuse(None, with_wgpu_words(words, load_failure.as_deref()))
        }
    })?;
    let info = adapter.get_info();
    let name = Some(adapter_line(&info));

    // The needs, each with its number. `MGE_XE_OLD_GPU` takes the adapter as an old card.
    let (features, limits) = match switches().old_gpu {
        Some(old) => (adapter.features() & old.features(), old.limits(&adapter.limits())),
        None => (adapter.features(), adapter.limits()),
    };
    let mut lacks = Vec::new();
    // The arrays' lacks: a refusal for tier A forced; else they give tier C.
    let mut array_lacks = Vec::new();
    if !features.contains(array_features()) {
        let missing: Vec<&str> = [
            (wgpu::Features::TEXTURE_BINDING_ARRAY, "TEXTURE_BINDING_ARRAY"),
            (
                wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
                "SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING",
            ),
            (wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY, "PARTIALLY_BOUND_BINDING_ARRAY"),
        ]
        .iter()
        .filter(|(feature, _)| !features.contains(*feature))
        .map(|(_, name)| *name)
        .collect();
        array_lacks.push(format!("the binding arrays of textures ({})", missing.join(", ")));
    }
    // The room of the texture arrays: the setting of the extension (0 automatic), the test
    // switch MGE_XE_ARRAY_CAP over it, at most the adapter's room. The samplers of the
    // array count in the elements of the arrays too.
    let wanted = switches().array_cap.unwrap_or(if texture_slots == 0 {
        AUTO_TEXTURE_SLOTS
    } else {
        texture_slots.max(MIN_TEXTURE_SLOTS)
    });
    let array_cap = limits
        .max_binding_array_elements_per_shader_stage
        .saturating_sub(SAMPLER_CAP)
        .min(wanted);
    let sampler_cap = limits.max_binding_array_sampler_elements_per_shader_stage.min(SAMPLER_CAP);
    if array_cap < ARRAY_TEXTURES || sampler_cap < ARRAY_SAMPLERS {
        array_lacks.push(format!("room in the binding arrays: has {array_cap} textures and {sampler_cap} samplers, needs {ARRAY_TEXTURES} and {ARRAY_SAMPLERS}"));
    }
    // `MGE_XE_TEXTURE_TIER=a|c` forces a tier; else tier A when the adapter has the arrays.
    let tier = match switches().texture_tier {
        Some(TextureTier::A) => {
            lacks.append(&mut array_lacks);
            TextureTier::A
        }
        Some(TextureTier::C) => TextureTier::C,
        None if array_lacks.is_empty() => TextureTier::A,
        None => TextureTier::C,
    };
    let (array_cap, sampler_cap) = if tier == TextureTier::A {
        (array_cap, sampler_cap)
    } else {
        (0, 0)
    };
    if !features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
        lacks.push("the BC texture compression (TEXTURE_COMPRESSION_BC)".to_string());
    }
    if limits.max_sampled_textures_per_shader_stage < SAMPLED_TEXTURES {
        lacks.push(format!(
            "sampled textures in one stage: has {}, needs {SAMPLED_TEXTURES}",
            limits.max_sampled_textures_per_shader_stage
        ));
    }
    // The other limits that the request asks for whatever the adapter (a device without them
    // is refused at its request).
    fixed_limits().check_limits_with_fail_fn(&limits, false, |name, needs, has| {
        if name != "max_sampled_textures_per_shader_stage" {
            lacks.push(format!("{name}: has {has}, needs {needs}"));
        }
    });
    // The needs of the window. Its lacks join the adapter's, so that the other backend is tried.
    let mut output_format = wanted_format;
    let mut present_modes = Vec::new();
    if let Some(surface) = surface.as_ref() {
        let capabilities = surface.get_capabilities(&adapter);
        let format = window_format(wanted_format, &capabilities.formats);
        lacks.extend(window_lacks(format, capabilities.usages));
        output_format = format.unwrap_or(wanted_format);
        present_modes = capabilities.present_modes;
    }
    let scene_format = scene_format_of(output_format);
    if !lacks.is_empty() {
        return Err(refuse(name, lacks_text(backend, &lacks)));
    }
    // The format of the depth: a float depth with a stencil when the adapter has it. A
    // float depth is reversed: near 1, far 0 (`depth`). A fixed-point depth gains nothing
    // from it.
    let float_depth = features.contains(wgpu::Features::DEPTH32FLOAT_STENCIL8) && !switches().depth24;
    let depth_format = if float_depth {
        wgpu::TextureFormat::Depth32FloatStencil8
    } else {
        DEPTH_FORMAT
    };
    depth::set_reversed(float_depth);
    // The samples. The adapter's flags for a format hold only on a device that has
    // TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES (the request asks for it below when the adapter
    // has it); any other device takes the counts that the WebGPU spec guarantees.
    let adapter_formats = features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    let asked = samples;
    let samples = choose_samples(asked, |count| {
        if !adapter_formats {
            return GUARANTEED_SAMPLES.contains(&count);
        }
        let color = adapter.get_texture_format_features(scene_format).flags;
        let depth = adapter.get_texture_format_features(depth_format).flags;
        color.sample_count_supported(count)
            && color.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
            && depth.sample_count_supported(count)
    });
    println!(
        "samples: asked {asked}, using {samples}{}",
        samples_reason(asked, samples, adapter_formats)
    );

    let step = step_begins(backend, RequestStep::Device);
    let made = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("nirender"),
        // The draws of an extension from the GPU (the distant statics of MGE XE) need the
        // first instance and the count of indirect draws, when the adapter has them.
        required_features: required_features_of(tier)
            | (features
                & (wgpu::Features::POLYGON_MODE_LINE
                    | wgpu::Features::TIMESTAMP_QUERY
                    | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
                    | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES
                    | wgpu::Features::INDIRECT_FIRST_INSTANCE
                    | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
                    | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES))
            | if float_depth {
                wgpu::Features::DEPTH32FLOAT_STENCIL8
            } else {
                wgpu::Features::empty()
            },
        // The largest texture that the adapter takes, up to 16384: an atlas of the distant
        // land of MGE XE has that size. One buffer for the geometry of many meshes of an
        // extension (the pool of the distant statics of MGE XE). The records of the draws
        // are one storage binding: the adapter's room, not the default of 128 MiB
        // (`record_limit` guards it).
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: limits.max_texture_dimension_2d.min(16384),
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            // Tier C asks for no room in binding arrays.
            max_binding_array_elements_per_shader_stage: array_cap + sampler_cap,
            max_binding_array_sampler_elements_per_shader_stage: sampler_cap,
            ..fixed_limits()
        },
        memory_hints: memory_hints(switches().memory_usage_hints),
        ..Default::default()
    }));
    step.end();
    let (device, queue) =
        made.map_err(|error| refuse(name.clone(), format!("the driver did not make the device ({error})")))?;
    println!("{}", memory_hints_line(switches().memory_usage_hints));
    println!(
        "{}",
        crate::gpu::budget_line(crate::gpu::driver_memory_budget(&device), switches().gpu_budget_mib)
    );

    Ok(Request {
        info,
        surface,
        device,
        queue,
        output_format,
        scene_format,
        present_modes,
        depth_format,
        samples,
        array_cap,
        sampler_cap,
        tier,
        features,
        limits,
    })
}

/// The memory hints of the device: [`wgpu::MemoryHints::MemoryUsage`] with
/// `MGE_XE_MEMORY_HINTS=memory` (`memory_usage`), else wgpu's default,
/// [`wgpu::MemoryHints::Performance`].
fn memory_hints(memory_usage: bool) -> wgpu::MemoryHints {
    if memory_usage {
        wgpu::MemoryHints::MemoryUsage
    } else {
        wgpu::MemoryHints::Performance
    }
}

/// The start line of the memory hints.
fn memory_hints_line(memory_usage: bool) -> &'static str {
    if memory_usage {
        "memory hints: MemoryUsage (MGE_XE_MEMORY_HINTS)"
    } else {
        "memory hints: Performance"
    }
}

/// The counts of samples that the WebGPU spec guarantees for the formats of the frame. A
/// device without TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES refuses any other count.
const GUARANTEED_SAMPLES: [u32; 2] = [1, 4];

/// The largest count of samples up to `asked` that `supported` accepts: `asked` is cut to 1 to
/// 8 and up to a power of two, then halved until `supported` says yes. 1 always stands.
fn choose_samples(asked: u32, supported: impl Fn(u32) -> bool) -> u32 {
    let mut samples = asked.clamp(1, 8).next_power_of_two();
    while samples > 1 && !supported(samples) {
        samples /= 2;
    }
    samples
}

/// The words that go after the chosen count in the log line: why it is lower than the count
/// that was asked for, or nothing when it is the count asked for.
fn samples_reason(asked: u32, chosen: u32, adapter_formats: bool) -> String {
    let wanted = asked.clamp(1, 8).next_power_of_two();
    if chosen == asked {
        String::new()
    } else if chosen == wanted {
        format!(" (asked counts are cut to a power of two from 1 to {MOST_SAMPLES})")
    } else if adapter_formats {
        format!(" ({wanted} is not in the adapter's flags for the colour and depth formats)")
    } else {
        format!(" ({wanted} is not guaranteed: the device has no adapter-specific format features, so only 1 and 4 stand)")
    }
}

/// The most samples for each pixel that the renderer takes.
const MOST_SAMPLES: u32 = 8;

/// The lacks that the refusal names: the first [`LACKS_NAMED`], then their count, so that the
/// box stays short; all the lacks go into a log line of their own.
fn lacks_text(backend: wgpu::Backends, lacks: &[String]) -> String {
    if lacks.len() <= LACKS_NAMED {
        return format!("lacks {}", lacks.join("; "));
    }
    println!("{}: all the lacks: {}", backend_name(backend), lacks.join("; "));
    format!(
        "lacks {}; and {} more",
        lacks[..LACKS_NAMED].join("; "),
        lacks.len() - LACKS_NAMED
    )
}

/// The lacks that a refusal names before their count ([`lacks_text`]).
const LACKS_NAMED: usize = 3;

/// The format of the scene: 16-bit floats in every mode, whatever the output format (W766 commit
/// 5). The scene is drawn in it, and the output pass (`crate::gamma`) writes the output format
/// from it.
pub(crate) fn scene_format_of(_output_format: wgpu::TextureFormat) -> wgpu::TextureFormat {
    wgpu::TextureFormat::Rgba16Float
}

/// The format of the window's picture: `wanted` when the surface offers it, else the first
/// offered format that is not sRGB (the game gives colours that are ready for the screen),
/// else the first offered. `None` when the surface offers no format.
fn window_format(wanted: wgpu::TextureFormat, offered: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    if offered.contains(&wanted) {
        return Some(wanted);
    }
    offered
        .iter()
        .copied()
        .find(|format| !format.has_srgb_suffix())
        .or_else(|| offered.first().copied())
}

/// What the window lacks: a format for its picture ([`window_format`]), and the draw into its
/// picture, which the output pass of the live frame needs (`RENDER_ATTACHMENT` in the
/// configuration of the surface).
fn window_lacks(format: Option<wgpu::TextureFormat>, usages: wgpu::TextureUsages) -> Vec<String> {
    let mut lacks = Vec::new();
    if format.is_none() {
        lacks.push("a format for the picture of the window (the surface offers none)".to_string());
    }
    if !usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
        lacks.push("a draw into the picture of the window (RENDER_ATTACHMENT)".to_string());
    }
    lacks
}

/// The options of the backends: the new shader compiler of Direct3D, a part of this program
/// (the old one is slow). The check of the shader model of a card depends on it.
fn backend_options() -> wgpu::BackendOptions {
    let mut options = wgpu::BackendOptions::default();
    options.dx12.shader_compiler = wgpu::Dx12Compiler::StaticDxc;
    options
}

/// Direct3D 12's reason for each card of the computer, one line each ([`card_line`]). The
/// reason comes only to the telemetry of a wgpu-hal instance, which the instance of the `wgpu`
/// crate does not set (wgpu-hal `Telemetry`): so a second instance of Direct3D 12, with the
/// options of the request, lists the cards again. For the box of a refusal only.
fn dx12_card_lines() -> Vec<String> {
    use wgpu::hal::Instance as _;
    // The telemetry is a function pointer: the lines go through a static.
    static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let telemetry = wgpu::hal::Telemetry {
        d3d12_expose_adapter: |description, driver, result| {
            let name = &description.Description;
            let length = name.iter().position(|&unit| unit == 0).unwrap_or(name.len());
            let line = card_line(&String::from_utf16_lossy(&name[..length]), driver.ok(), &result);
            if let Ok(mut lines) = LINES.lock() {
                lines.push(line);
            }
        },
    };
    let descriptor = wgpu::hal::InstanceDescriptor {
        name: "nirender: the reasons of Direct3D 12",
        flags: wgpu::InstanceFlags::empty(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: backend_options(),
        telemetry: Some(telemetry),
        display: None,
    };
    // SAFETY: a new instance with no display; the adapters it lists are dropped with it.
    match unsafe { wgpu::hal::dx12::Instance::init(&descriptor) } {
        Ok(instance) => drop(unsafe { instance.enumerate_adapters(None) }),
        Err(error) => println!("gpu: dx12: the reasons of the cards: no instance: {error}"),
    }
    LINES.lock().map(|mut lines| std::mem::take(&mut *lines)).unwrap_or_default()
}

/// The line of one card: its name, its driver and Direct3D 12's verdict.
fn card_line(name: &str, driver: Option<[u16; 4]>, result: &wgpu::hal::D3D12ExposeAdapterResult) -> String {
    use wgpu::hal::D3D12ExposeAdapterResult as Verdict;
    let driver = driver.map_or_else(|| "not known".to_string(), |[a, b, c, d]| format!("{a}.{b}.{c}.{d}"));
    let why = match result {
        Verdict::CreateDeviceError(error) => format!("Direct3D 12 cannot make a device on it ({error:?})"),
        Verdict::UnknownFeatureLevel(level) => format!("Direct3D 12 does not know its feature level ({level:#x})"),
        Verdict::ResourceBindingTier2Requirement => {
            "Direct3D 12 with resource binding tier 1 (the renderer needs tier 2)".to_string()
        }
        Verdict::ShaderModel6Requirement => "Direct3D 12 without shader model 6".to_string(),
        Verdict::Success(level, model) => format!("Direct3D 12 can use it ({level:?}, {model:?})"),
    };
    format!("{name} (driver {driver}): {why}")
}

/// `words` with wgpu's own words for a backend that did not load, when wgpu gave them.
fn with_wgpu_words(words: String, failure: Option<&str>) -> String {
    match failure {
        Some(failure) => format!("{words} (wgpu: {failure})"),
        None => words,
    }
}

/// The box of the live start when no backend serves (the failure-path page, section 5, the
/// code 20), and the log lines of the refusals; then the program ends with the code.
pub(crate) fn refuse_live(refusals: &[Refusal]) -> ! {
    let reasons: Vec<String> = refusals.iter().map(|refusal| format!("gpu: {refusal}")).collect();
    gpu::refuse(
        crate::stream_format::EXIT_GPU,
        &reasons.join("\n"),
        &live_refusal_text(refusals),
    )
}

/// The words of the box of [`refuse_live`]: a line for each backend, then what the player does.
fn live_refusal_text(refusals: &[Refusal]) -> String {
    let why: Vec<String> = refusals
        .iter()
        .map(|refusal| match &refusal.adapter {
            Some(adapter) => format!("{adapter} ({}) {}.", backend_name(refusal.backend), refusal.reason),
            None => format!("{} {}.", backend_title(refusal.backend), refusal.reason),
        })
        .collect();
    let advice = if refusals.iter().any(|refusal| refusal.update_driver) {
        "\nUpdate the graphics driver."
    } else {
        ""
    };
    format!(
        "The wgpu renderer of MGE XE cannot use this graphics device.\n{}{advice}\n{}",
        why.join("\n"),
        box_end()
    )
}

/// The box of a hang at the start (the start page of D386, section 4): the request of the device
/// was not done after `REQUEST_SECONDS`. From the watchdog thread, while the main thread is in
/// the driver; then the program ends with the code `EXIT_GPU_HANG`. `step` is the code of the
/// [`RequestStep`] in progress, 0 before the first.
pub(crate) fn refuse_hang(backend: wgpu::Backends, step: u8, seconds: u64) -> ! {
    let place = hang_place(backend, step);
    gpu::refuse(
        crate::stream_format::EXIT_GPU_HANG,
        &format!("gpu: {place}: no answer for {seconds} s"),
        &hang_refusal_text(&place),
    )
}

/// The backend and the step of a hang, as the box names them ("vulkan: the device").
fn hang_place(backend: wgpu::Backends, step: u8) -> String {
    match RequestStep::from_code(step) {
        Some(step) => format!("{}: {}", backend_name(backend), step.name()),
        None => "before the first step of the request".to_string(),
    }
}

fn hang_refusal_text(place: &str) -> String {
    format!(
        "The wgpu renderer of MGE XE cannot start on this graphics device.\n\
         The graphics driver gave no answer for {} s ({place}).\n\
         Close this box: the game closes. Update the graphics driver. {WITHOUT_MGE_XE}\n\
         nirender-host.log in the folder of the game has the details.",
        crate::stream_format::REQUEST_SECONDS
    )
}

/// How a player plays without MGE XE, the same in each box of a refusal at the start: the
/// checkbox of MGEXEgui, not a hand edit of `[runtime] disabled` (the owner's D1200, D1201).
/// MGEXEgui saves nothing while the game runs, so the text waits for the game to close.
const WITHOUT_MGE_XE: &str = "You can play without MGE XE, with no distant land and no MGE XE graphics. After the game closes, start MGEXEgui.exe. On the In-Game tab, tick \"Disable MGE in-game\", then close MGEXEgui.exe.";

/// The last lines of the boxes of a refusal at the start: what the player does.
fn box_end() -> String {
    format!(
        "Close this box: the game closes. {WITHOUT_MGE_XE}\nnirender-host.log in the folder of the game has the details."
    )
}

/// The box of the live start when the window of this program cannot be made (the code 20, as
/// for a device that cannot be used); then the program ends with the code.
pub(crate) fn refuse_window(error: &str) -> ! {
    gpu::refuse(
        crate::stream_format::EXIT_GPU,
        &format!("window: none: {error}"),
        &window_refusal_text(error),
    )
}

fn window_refusal_text(error: &str) -> String {
    format!("The wgpu renderer of MGE XE cannot open its window: {error}.\n{}", box_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{Create, CreateView};

    /// W761: the two colours between the stages (the lit colour and the vertex colour) are read
    /// at the centroid of the covered samples, so an edge pixel of a multisampled target reads no
    /// colour past the vertices' range. The other values between the stages keep their
    /// interpolation: the null, so the change is the colours' alone.
    #[test]
    fn the_colours_are_read_at_the_centroid() {
        use wgpu::naga::{Binding, Sampling, TypeInner};
        let source = world_shader_source(&crate::extension::extension_shaders(None));
        let module = crate::parse_wgsl("the world shader", &source);
        let stage_out = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("StageOut"))
            .map(|(_, ty)| ty)
            .expect("the world shader has the struct StageOut");
        let TypeInner::Struct { members, .. } = &stage_out.inner else {
            panic!("StageOut is a struct");
        };
        let mut centroids = Vec::new();
        for member in members {
            if let Some(Binding::Location { sampling, .. }) = &member.binding {
                if *sampling == Some(Sampling::Centroid) {
                    centroids.push(member.name.clone().unwrap_or_default());
                }
            }
        }
        assert_eq!(centroids, ["color", "vertex_color"]);
    }

    /// W766 commit 6: the world shader has the line of `MGE_XE_TONE_AT_END` once, with the
    /// extension's value, and is valid WGSL in both modes. A text without the line gets "mge".
    #[test]
    fn the_world_shader_has_the_tone_mode_of_the_extension() {
        let line = |on: bool| crate::extension::tone_at_end_wgsl(on);
        for on in [false, true] {
            let text = crate::extension::ShaderText {
                sky: None,
                draw: None,
                label: String::new(),
                tone_at_end: on,
            }
            .extension_text();
            let source = world_shader_source(&text);
            crate::assert_wgsl(&format!("the world shader, tone at end {on}"), &source);
            assert_eq!(source.matches(crate::extension::TONE_AT_END_CONST).count(), 1, "{on}");
            assert!(source.contains(&line(on)), "{on}");
        }
        let bare = world_shader_source(&format!(
            "{}\n{}\n",
            crate::extension::PLAIN_SKY,
            crate::extension::PLAIN_DRAW
        ));
        assert!(bare.contains(&line(false)), "a text without the line gets mge");
        assert_eq!(bare.matches(crate::extension::TONE_AT_END_CONST).count(), 1);
    }

    /// W766 commit 6, the lower bound: the store of [`store_keeping_wgsl`] with its constant
    /// `mge_xe_keeps_above_1` true at the pipeline's making stores max(colour, 0) with the alpha in
    /// 0..1: -0.5 gives 0, 2 gives 2, an alpha of 2 gives 1. The null: the constant false (and
    /// unset, its default) gives 0 and 1, the store of "mge".
    #[test]
    #[ignore = "needs a GPU"]
    fn the_store_that_keeps_values_above_1_keeps_the_lower_bound() {
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        let format = wgpu::TextureFormat::Rgba16Float;
        let extent = wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        };
        // The red and the alpha that one draw of (`red`, 0, 0, `alpha`) through the store stores;
        // `keeps_above_1` is the constant at the pipeline's making (None: not set).
        let stored = |red: f32, alpha: f32, keeps_above_1: Option<bool>| -> (f32, f32) {
            let source = format!(
                "@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {{
                    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
                    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
                }}
                @fragment fn fs() -> @location(0) vec4f {{ return mge_xe_store(vec4f({red:?}, 0.0, 0.0, {alpha:?})); }}
                {}",
                store_keeping_wgsl()
            );
            let constants: Vec<(&str, f64)> = keeps_above_1
                .map(|keeps| (KEEPS_ABOVE_1, f64::from(u8::from(keeps))))
                .into_iter()
                .collect();
            let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("store test"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("store test"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            let target = device.counted_texture(&wgpu::TextureDescriptor {
                label: Some("store test"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = target.counted_view(&Default::default());
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("store test"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&pipeline);
                pass.draw(0..3, 0..1);
            }
            let read = device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("store test read"),
                size: 256 * 4,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(4),
                    },
                },
                extent,
            );
            queue.submit([encoder.finish()]);
            let slice = read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |result| result.expect("the map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            let bytes = slice.get_mapped_range().expect("the pixels");
            let channel = |at: usize| half::f16::from_le_bytes([bytes[at], bytes[at + 1]]).to_f32();
            (channel(0), channel(6))
        };
        // The alpha stays in 0..1 in both modes (the Reviewer's C2, verdict 1154): an alpha of 2
        // with OneMinusSrcAlpha would give the destination a factor of -1.
        for (red, alpha, keeps, want) in [
            (-0.5, 1.0, Some(true), (0.0, 1.0)),
            (0.5, 1.0, Some(true), (0.5, 1.0)),
            (2.0, 1.0, Some(true), (2.0, 1.0)),
            (0.5, 2.0, Some(true), (0.5, 1.0)),
            (0.5, -0.5, Some(true), (0.5, 0.0)),
            (-0.5, 1.0, Some(false), (0.0, 1.0)),
            (0.5, 1.0, Some(false), (0.5, 1.0)),
            (2.0, 1.0, Some(false), (1.0, 1.0)),
            (0.5, 2.0, Some(false), (0.5, 1.0)),
            (2.0, 1.0, None, (1.0, 1.0)),
        ] {
            let got = stored(red, alpha, keeps);
            assert!(
                (got.0 - want.0).abs() < 0.002 && (got.1 - want.1).abs() < 0.002,
                "({red}, alpha {alpha}) through the store (keeps values above 1: {keeps:?}): {got:?}, want {want:?}"
            );
        }
    }

    /// W766 commit 6 (the Architect's condition 4): the store of "mge" is the text of commit 5,
    /// with no constant; the keeping store declares its constant once, with the default false
    /// and no `@id`.
    #[test]
    fn the_keeping_store_declares_its_constant_and_the_plain_store_does_not() {
        let plain = store_wgsl();
        assert!(!plain.contains(KEEPS_ABOVE_1) && !plain.contains("override") && !plain.contains("max("));
        let keeping = store_keeping_wgsl();
        assert_eq!(keeping.matches("override mge_xe_keeps_above_1: bool = false;").count(), 1);
        assert!(!keeping.contains("@id"));
        assert!(keeping.contains("if mge_xe_keeps_above_1 {"));
        crate::assert_wgsl("the keeping store", &keeping);
        crate::assert_wgsl("the plain store", &plain);
    }

    #[test]
    fn the_memory_hints_are_wgpus_default_unless_the_switch_asks_for_memory() {
        assert_eq!(memory_hints(false), wgpu::MemoryHints::default());
        assert_eq!(memory_hints(true), wgpu::MemoryHints::MemoryUsage);
        assert_eq!(memory_hints_line(false), "memory hints: Performance");
        assert_eq!(memory_hints_line(true), "memory hints: MemoryUsage (MGE_XE_MEMORY_HINTS)");
    }

    #[test]
    fn the_samples_are_the_largest_count_that_stands() {
        let all = |_: u32| true;
        let guaranteed = |count: u32| GUARANTEED_SAMPLES.contains(&count);
        // An adapter that has every count: the asked count, cut to a power of two from 1 to 8.
        assert_eq!(
            [0, 1, 2, 3, 4, 8, 16].map(|asked| choose_samples(asked, all)),
            [1, 1, 2, 4, 4, 8, 8]
        );
        // A device held to the guaranteed counts (no adapter-specific format features): 8 and 2 step down.
        assert_eq!(
            [1, 2, 4, 8, 16].map(|asked| choose_samples(asked, guaranteed)),
            [1, 1, 4, 4, 4]
        );
        // No count above 1 stands: 1 stands whatever is asked.
        assert_eq!(choose_samples(8, |_| false), 1);
    }

    #[test]
    fn the_reason_of_a_lower_count_names_its_cause() {
        assert_eq!(samples_reason(8, 8, true), "");
        assert_eq!(samples_reason(1, 1, false), "");
        assert!(samples_reason(8, 4, false).contains("not guaranteed"));
        assert!(samples_reason(8, 4, true).contains("adapter's flags"));
        assert!(samples_reason(3, 4, true).contains("power of two"));
    }

    #[test]
    fn the_backends_are_tried_in_their_order() {
        assert_eq!(order(wgpu::Backends::PRIMARY), [wgpu::Backends::VULKAN, wgpu::Backends::DX12]);
        assert_eq!(order(wgpu::Backends::VULKAN), [wgpu::Backends::VULKAN, wgpu::Backends::DX12]);
        assert_eq!(order(wgpu::Backends::DX12), [wgpu::Backends::DX12, wgpu::Backends::VULKAN]);
        assert_eq!(order(wgpu::Backends::GL), [wgpu::Backends::GL]);
    }

    #[test]
    fn a_refusal_names_the_backend_the_adapter_and_the_lack() {
        let refusal = Refusal {
            backend: wgpu::Backends::DX12,
            adapter: Some("A card (Dx12, driver x 1.0)".to_string()),
            reason: "lacks sampled textures in one stage: has 16, needs 32".to_string(),
            update_driver: false,
        };
        assert_eq!(
            refusal.to_string(),
            "dx12: A card (Dx12, driver x 1.0): lacks sampled textures in one stage: has 16, needs 32"
        );
        let none = Refusal {
            backend: wgpu::Backends::VULKAN,
            adapter: None,
            reason: "did not load".to_string(),
            update_driver: true,
        };
        assert_eq!(none.to_string(), "vulkan: no adapter: did not load");
    }

    /// wgpu's error for a request of one backend that gives no adapter, with `bit` in the field
    /// `field` (0 none, 1 no adapters, 2 an incompatible surface).
    fn not_found(backend: wgpu::Backends, active: bool, field: u8) -> wgpu::RequestAdapterError {
        let in_field = |n: u8| {
            if field == n {
                backend
            } else {
                wgpu::Backends::empty()
            }
        };
        wgpu::RequestAdapterError::NotFound {
            active_backends: if active { backend } else { wgpu::Backends::empty() },
            requested_backends: backend,
            supported_backends: wgpu::Backends::all(),
            no_fallback_backends: wgpu::Backends::empty(),
            no_adapter_backends: in_field(1),
            incompatible_surface_backends: in_field(2),
        }
    }

    #[test]
    fn no_adapter_has_the_helpers_words_for_each_fact_of_wgpu() {
        let vulkan = wgpu::Backends::VULKAN;
        let dx12 = wgpu::Backends::DX12;
        assert_eq!(
            no_adapter_words(vulkan, &not_found(vulkan, false, 0)),
            (
                "did not load: no Vulkan driver is installed, or it is broken".to_string(),
                true
            )
        );
        assert_eq!(
            no_adapter_words(dx12, &not_found(dx12, false, 0)),
            ("did not load".to_string(), true)
        );
        assert_eq!(
            no_adapter_words(vulkan, &not_found(vulkan, true, 1)),
            ("names no graphics card that the renderer can use".to_string(), true)
        );
        assert_eq!(
            no_adapter_words(dx12, &not_found(dx12, true, 1)),
            (
                "names no graphics card that the renderer can use (it needs shader model 6 and a current driver)"
                    .to_string(),
                true
            )
        );
        assert_eq!(
            no_adapter_words(dx12, &not_found(dx12, true, 2)),
            (
                "has no graphics card that can draw into the window of the game".to_string(),
                false
            )
        );
        // A fact that is not known (active, with no reason) and the other error keep wgpu's sentence.
        let (words, update) = no_adapter_words(vulkan, &not_found(vulkan, true, 0));
        assert!(
            words.starts_with("gave no adapter: No suitable graphics adapter found"),
            "{words}"
        );
        assert!(!update);
        let (words, _) = no_adapter_words(vulkan, &wgpu::RequestAdapterError::EnvNotSet);
        assert_eq!(words, "gave no adapter: WGPU_ADAPTER_NAME not set");
    }

    #[test]
    fn the_box_of_a_hang_names_the_backend_and_the_step() {
        assert_eq!(
            hang_place(wgpu::Backends::VULKAN, RequestStep::Device as u8),
            "vulkan: the device"
        );
        assert_eq!(
            hang_place(wgpu::Backends::DX12, RequestStep::Instance as u8),
            "dx12: the instance"
        );
        assert_eq!(hang_place(wgpu::Backends::VULKAN, 0), "before the first step of the request");
        let text = hang_refusal_text("vulkan: the device");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "The wgpu renderer of MGE XE cannot start on this graphics device.");
        assert_eq!(lines[1], "The graphics driver gave no answer for 30 s (vulkan: the device).");
        assert!(lines[2].starts_with("Close this box: the game closes. Update the graphics driver. "));
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn each_box_changes_the_disabled_key_and_names_no_direct3d_9() {
        let refusal = Refusal {
            backend: wgpu::Backends::VULKAN,
            adapter: None,
            reason: "did not load".to_string(),
            update_driver: true,
        };
        for text in [
            live_refusal_text(&[refusal]),
            hang_refusal_text("vulkan: the device"),
            window_refusal_text("the OS refused"),
        ] {
            // The words are here in full, not by the constant: the test fails when they change.
            assert!(
                text.contains(
                    "After the game closes, start MGEXEgui.exe. On the In-Game tab, tick \"Disable MGE in-game\", then close MGEXEgui.exe."
                ),
                "{text}"
            );
            assert!(!text.contains("disabled = "), "{text}");
            assert!(text.contains("with no distant land and no MGE XE graphics"), "{text}");
            assert!(!text.contains("renderer_wgpu"), "{text}");
            assert!(!text.contains("Direct3D 9"), "{text}");
            assert!(
                text.ends_with("\nnirender-host.log in the folder of the game has the details."),
                "{text}"
            );
        }
    }

    #[test]
    fn the_stall_switch_names_each_step() {
        for step in RequestStep::ALL {
            assert_eq!(RequestStep::from_code(step as u8), Some(step));
        }
        assert_eq!(RequestStep::from_switch("device"), Some(RequestStep::Device));
        assert_eq!(RequestStep::from_switch("instance"), Some(RequestStep::Instance));
        assert_eq!(RequestStep::from_switch("the device"), None);
        assert_eq!(RequestStep::from_code(0), None);
    }

    #[test]
    fn a_card_line_names_the_card_its_driver_and_the_verdict_of_direct3d_12() {
        use wgpu::hal::dx12::{CreateDeviceError, FeatureLevel, ShaderModel};
        use wgpu::hal::D3D12ExposeAdapterResult as Verdict;
        let line = |driver, result| card_line("A card", driver, &result);
        assert_eq!(
            line(Some([31, 0, 15, 1234]), Verdict::ShaderModel6Requirement),
            "A card (driver 31.0.15.1234): Direct3D 12 without shader model 6"
        );
        assert_eq!(
            line(None, Verdict::ResourceBindingTier2Requirement),
            "A card (driver not known): Direct3D 12 with resource binding tier 1 (the renderer needs tier 2)"
        );
        assert_eq!(
            line(None, Verdict::UnknownFeatureLevel(0xa000)),
            "A card (driver not known): Direct3D 12 does not know its feature level (0xa000)"
        );
        assert_eq!(
            line(None, Verdict::CreateDeviceError(CreateDeviceError::GetProcAddress)),
            "A card (driver not known): Direct3D 12 cannot make a device on it (GetProcAddress)"
        );
        assert_eq!(
            line(None, Verdict::CreateDeviceError(CreateDeviceError::RetDeviceIsNull)),
            "A card (driver not known): Direct3D 12 cannot make a device on it (RetDeviceIsNull)"
        );
        assert_eq!(
            line(None, Verdict::Success(FeatureLevel::V12_1, ShaderModel::V6_6)),
            "A card (driver not known): Direct3D 12 can use it (V12_1, V6_6)"
        );
    }

    #[test]
    #[ignore = "needs Direct3D 12: run by hand on a computer with a card"]
    fn the_cards_of_this_computer_have_a_line_each() {
        let lines = dx12_card_lines();
        println!("{lines:#?}");
        assert!(!lines.is_empty());
    }

    #[test]
    fn a_backend_that_did_not_load_says_so_at_the_surface_too() {
        // Run hob-d388-a (Vulkan's drivers off): the surface failed first, with wgpu's empty map.
        let what = "made no surface on the window: Failed to create surface for any enabled backend: {}".to_string();
        let failure = "failed to create Vulkan backend: InstanceError { source: Some(ERROR_INCOMPATIBLE_DRIVER) }";
        assert_eq!(
            no_surface_words(wgpu::Backends::VULKAN, what.clone(), Some(failure)),
            (
                format!("did not load: no Vulkan driver is installed, or it is broken (wgpu: {failure})"),
                true
            )
        );
        // A backend that loaded keeps the surface's own words.
        assert_eq!(no_surface_words(wgpu::Backends::VULKAN, what.clone(), None), (what, false));
    }

    #[test]
    fn the_box_names_each_backend_wgpus_reason_and_the_advice() {
        let refusals = [
            Refusal {
                backend: wgpu::Backends::VULKAN,
                adapter: None,
                reason: with_wgpu_words(
                    "did not load".to_string(),
                    Some("failed to create Vulkan backend: missing entry points"),
                ),
                update_driver: true,
            },
            Refusal {
                backend: wgpu::Backends::DX12,
                adapter: Some("A card (Dx12, driver 1)".to_string()),
                reason: "lacks the BC texture compression (TEXTURE_COMPRESSION_BC)".to_string(),
                update_driver: false,
            },
        ];
        let text = live_refusal_text(&refusals);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "The wgpu renderer of MGE XE cannot use this graphics device.");
        assert_eq!(
            lines[1],
            "Vulkan did not load (wgpu: failed to create Vulkan backend: missing entry points)."
        );
        assert_eq!(
            lines[2],
            "A card (Dx12, driver 1) (dx12) lacks the BC texture compression (TEXTURE_COMPRESSION_BC)."
        );
        assert_eq!(lines[3], "Update the graphics driver.");
        assert!(text.ends_with(&box_end()));
        // No backend that a driver can help: no advice.
        assert!(!live_refusal_text(&refusals[1..]).contains("Update the graphics driver."));
        assert_eq!(with_wgpu_words("x".to_string(), None), "x");
    }

    #[test]
    fn the_fixed_limits_carry_the_sampled_textures_and_the_features_the_arrays() {
        assert_eq!(fixed_limits().max_sampled_textures_per_shader_stage, SAMPLED_TEXTURES);
        assert_eq!(fixed_limits().max_bind_groups, wgpu::Limits::default().max_bind_groups);
        assert!(required_features_of(TextureTier::A)
            .contains(wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::TEXTURE_COMPRESSION_BC));
        // Every adapter: tier C, without the arrays.
        assert_eq!(required_features(), wgpu::Features::TEXTURE_COMPRESSION_BC);
        assert!(!required_features().contains(wgpu::Features::DEPTH32FLOAT_STENCIL8));
    }

    #[test]
    fn a_refusal_names_three_lacks_and_counts_the_rest() {
        let lacks: Vec<String> = (1..=5).map(|n| format!("lack {n}")).collect();
        assert_eq!(
            lacks_text(wgpu::Backends::VULKAN, &lacks),
            "lacks lack 1; lack 2; lack 3; and 2 more"
        );
        assert_eq!(
            lacks_text(wgpu::Backends::VULKAN, &lacks[..3]),
            "lacks lack 1; lack 2; lack 3"
        );
    }

    #[test]
    fn the_window_takes_the_wanted_format_else_one_without_srgb_else_the_first() {
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
        assert_eq!(window_format(Bgra8Unorm, &[Rgba8Unorm, Bgra8Unorm]), Some(Bgra8Unorm));
        assert_eq!(window_format(Bgra8Unorm, &[Rgba8UnormSrgb, Rgba8Unorm]), Some(Rgba8Unorm));
        assert_eq!(window_format(Bgra8Unorm, &[Bgra8UnormSrgb]), Some(Bgra8UnormSrgb));
        assert_eq!(window_format(Bgra8Unorm, &[]), None);
    }

    #[test]
    fn a_window_without_a_format_or_a_draw_is_a_lack_of_its_backend() {
        let draw = wgpu::TextureUsages::RENDER_ATTACHMENT;
        assert!(window_lacks(Some(wgpu::TextureFormat::Bgra8Unorm), draw).is_empty());
        let lacks = window_lacks(None, wgpu::TextureUsages::COPY_DST);
        assert_eq!(lacks.len(), 2);
        assert!(lacks[0].contains("the surface offers none"));
        assert!(lacks[1].contains("RENDER_ATTACHMENT"));
    }

    #[test]
    fn the_box_of_a_window_that_cannot_be_made_names_the_error_and_the_way_back() {
        let text = window_refusal_text("the OS refused");
        assert!(text.starts_with("The wgpu renderer of MGE XE cannot open its window: the OS refused.\n"));
        assert!(text.ends_with(&box_end()));
    }

    #[test]
    fn the_old_gpu_profiles_cut_the_adapter_and_the_least_one_passes() {
        let large = wgpu::Limits {
            max_texture_dimension_2d: 32768,
            max_storage_buffer_binding_size: 1 << 32,
            max_sampled_textures_per_shader_stage: 1 << 20,
            ..wgpu::Limits::default()
        };
        let least = OldGpu::Least.limits(&large);
        assert_eq!(least.max_texture_dimension_2d, 16384);
        assert_eq!(least.max_storage_buffer_binding_size, 128 << 20);
        assert_eq!(least.max_sampled_textures_per_shader_stage, SAMPLED_TEXTURES);
        assert!(
            fixed_limits().check_limits(&least),
            "the request does not take its least adapter"
        );
        // A profile is never above the adapter.
        let small = wgpu::Limits {
            max_texture_dimension_2d: 4096,
            ..fixed_limits()
        };
        assert_eq!(OldGpu::Least.limits(&small).max_texture_dimension_2d, 4096);
        // The downlevel profile lacks some of what the request asks for, by name.
        let mut lacks = Vec::new();
        fixed_limits().check_limits_with_fail_fn(&OldGpu::Downlevel.limits(&large), false, |name, _, _| lacks.push(name));
        assert!(
            lacks.contains(&"max_storage_buffers_per_shader_stage") && lacks.contains(&"max_texture_dimension_2d"),
            "{lacks:?}"
        );
        assert_eq!(
            OldGpu::Least.features(),
            wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::POLYGON_MODE_LINE
        );
    }

    #[test]
    fn the_world_shader_of_tier_c_is_valid_wgsl() {
        let source = tier_c_shader_source(&world_shader_source(&crate::extension::extension_shaders(None)));
        crate::assert_wgsl("tier C", &source);
        // The null test: the check fails on a broken line.
        let broken = source.replacen("var t0: texture_2d<f32>;", "var t0: texture_2d<f32>", 1);
        assert_ne!(broken, source);
        assert!(std::panic::catch_unwind(|| crate::assert_wgsl("tier C, broken", &broken)).is_err());
    }

    #[test]
    fn tier_c_samples_six_fixed_pairs_and_no_array() {
        let source = tier_c_shader_source(&world_shader_source(
            "fn extension_shade(in: VertexOut) -> vec4f { return draw.fog_color; }\n",
        ));
        assert!(!source.contains("binding_array") && !source.contains("textures[") && !source.contains("samplers["));
        for stage in 0..STAGES {
            assert!(source.contains(&format!("@group(1) @binding({stage}) var t{stage}: texture_2d<f32>;")));
            assert!(source.contains(&format!("@group(1) @binding({}) var s{stage}: sampler;", STAGES + stage)));
            assert!(
                source.contains(&format!("textureSample(t{stage}, s{stage}, ")),
                "stage {stage}"
            );
        }
    }

    /// The values that the world shader sends from the vertex stage to the fragment stage fit in
    /// the locations of the downlevel profile (15), so that a weak adapter makes the pipeline: a
    /// new value that does not fit fails here, not at the start of the game.
    #[test]
    fn the_world_shaders_stages_share_at_most_the_downlevel_locations() {
        use wgpu::naga::{Binding, ShaderStage, TypeInner};
        let source = world_shader_source(&crate::extension::extension_shaders(None));
        let module = crate::parse_wgsl("the world shader", &source);
        let vertex = module
            .entry_points
            .iter()
            .find(|entry| entry.stage == ShaderStage::Vertex && entry.name == "vs")
            .expect("the entry vs");
        let ty = vertex.function.result.as_ref().expect("vs has a result").ty;
        let TypeInner::Struct { members, .. } = &module.types[ty].inner else {
            panic!("vs gives a struct");
        };
        let locations = members
            .iter()
            .filter(|member| matches!(member.binding, Some(Binding::Location { .. })))
            .count() as u32;
        let most = wgpu::Limits::downlevel_defaults().max_inter_stage_shader_variables;
        assert!(locations > STAGES as u32, "{locations} locations counted");
        assert!(locations <= most, "{locations} locations, the downlevel profile has {most}");
        // Each stage has its coordinate between the stages.
        for stage in 0..STAGES {
            assert!(
                members
                    .iter()
                    .any(|member| member.name.as_deref() == Some(&format!("coordinate{stage}"))),
                "stage {stage}"
            );
        }
        // The tangents of W767 take the 15th location, the last (verdict 1022 N1).
        assert_eq!(
            locations, most,
            "the next value between the stages needs a decision of its own"
        );
    }

    /// Tier C binds a texture and a sampler for each stage beside the shader's own. The request
    /// asks every adapter for [`fixed_limits`] and refuses one with less, at the start and with
    /// the name of the limit: so the world shader of tier C must stay in those limits.
    #[test]
    fn tier_c_stays_in_the_samplers_and_textures_that_the_request_asks_for() {
        use wgpu::naga::{ImageClass, TypeInner};
        let source = tier_c_shader_source(&world_shader_source(&crate::extension::extension_shaders(None)));
        let module = crate::parse_wgsl("the world shader of tier C", &source);
        let (mut samplers, mut textures) = (0, 0);
        for (_, global) in module.global_variables.iter() {
            match module.types[global.ty].inner {
                TypeInner::Sampler { .. } => samplers += 1,
                TypeInner::Image {
                    class: ImageClass::Sampled { .. } | ImageClass::Depth { .. },
                    ..
                } => textures += 1,
                _ => {}
            }
        }
        let limits = fixed_limits();
        assert!(samplers >= STAGES as u32, "{samplers} samplers");
        assert!(
            samplers <= limits.max_samplers_per_shader_stage,
            "{samplers} samplers, the request asks for {}",
            limits.max_samplers_per_shader_stage
        );
        assert!(
            textures <= limits.max_sampled_textures_per_shader_stage,
            "{textures} textures, the request asks for {}",
            limits.max_sampled_textures_per_shader_stage
        );
    }

    /// The world shader of tier C on a device with only tier C's features (no binding arrays):
    /// the module is made without an error. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored tier_c_shader`.
    #[test]
    #[ignore = "needs a GPU"]
    fn tier_c_shader_validates_on_a_device_without_the_arrays() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let descriptor = wgpu::DeviceDescriptor {
            required_features: required_features_of(TextureTier::C),
            required_limits: fixed_limits(),
            ..Default::default()
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&descriptor)).expect("a device");
        let source = tier_c_shader_source(&world_shader_source(&crate::extension::extension_shaders(None)));
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tier c"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    /// The last record stage and the two stages after it read their textures through the
    /// shader's own `Stage`, `Draw`, `stage_record`, `stage_place` and the reads of tier A
    /// ([`array_pair_text`]), on the bytes that [`DrawData::frame_records`] writes (W20):
    /// - a draw of 8 stages reads stages 7 and 8 from its overflow record, the next record;
    /// - a draw of 6 stages has no overflow record, and its stage 6 is in its own record;
    /// - a draw of 8 stages whose overflow record is before it, as a retained slot can have it
    ///   (the distance wraps).
    ///
    /// Each texture has its own red, and each pixel holds the reds of the three stages. Needs a
    /// GPU with the binding arrays (an adapter without them has tier C, which binds the
    /// textures of each stage and reads no slot):
    /// `cargo test -p nirender-host -- --ignored overflow_record`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_later_stages_read_their_textures_from_the_overflow_record() {
        use crate::data::{DrawData, RECORD_SIZE};
        use crate::objects::CreateView;
        use bytemuck::Zeroable;

        let shader = include_str!("shader.wgsl");
        let item = |head: &str| {
            let item = &shader[shader.find(head).unwrap_or_else(|| panic!("{head}"))..];
            item[..item.find("\n}\n").unwrap() + 3].to_string()
        };
        let constant = {
            let line = &shader[shader.find("const RECORD_STAGES").expect("the constant")..];
            &line[..line.find('\n').unwrap() + 1]
        };
        let reads: Vec<String> = (RECORD_STAGES - 1..STAGES)
            .map(|stage| format!("textureSampleLevel({}, vec2f(0.5), 0.0).r", array_pair_text(stage)))
            .collect();
        let source = format!(
            "enable wgpu_binding_array;\n{constant}{stage}{draw}{holder}{place}\
             @group(0) @binding(0) var<storage, read> draws: array<Draw>;\n\
             @group(1) @binding(0) var textures: binding_array<texture_2d<f32>>;\n\
             @group(1) @binding(1) var samplers: binding_array<sampler>;\n\
             var<private> record: u32;\n\
             struct Out {{ @builtin(position) position: vec4f, @location(0) @interpolate(flat) record: u32 }}\n\
             @vertex fn vs(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> Out {{\n\
             \x20   let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;\n\
             \x20   return Out(vec4f(corner, 0.0, 1.0), instance);\n\
             }}\n\
             @fragment fn fs(in: Out) -> @location(0) vec4f {{\n\
             \x20   record = in.record;\n\
             \x20   return vec4f({}, {}, {}, 1.0);\n\
             }}\n",
            reads[0],
            reads[1],
            reads[2],
            stage = item("struct Stage {"),
            draw = item("struct Draw {"),
            holder = item("fn stage_record(index: u32) -> u32 {"),
            place = item("fn stage_place(index: u32) -> u32 {"),
        );

        // The records: draw A (records 0 and 1), stage s reads texture s; draw B (record 2), 6
        // stages, stage s reads texture 7 - s; draw C (its overflow record 3, its record 4), stage
        // s reads texture (s + 3) mod 8.
        let draw = |count: usize, texture: &dyn Fn(usize) -> u32| {
            let mut data = DrawData::zeroed();
            data.counts[1] = count as u32;
            for stage in 0..count {
                data.stage_mut(stage).slots = [texture(stage), 0, 0, 0];
            }
            data
        };
        let a = draw(STAGES, &|stage| stage as u32);
        let b = draw(RECORD_STAGES, &|stage| 7 - stage as u32);
        let c = draw(STAGES, &|stage| ((stage + 3) % 8) as u32);
        let mut bytes = Vec::new();
        a.frame_records(&mut bytes);
        b.frame_records(&mut bytes);
        bytes.extend_from_slice(c.overflow_record().record_bytes());
        bytes.extend_from_slice(c.with_overflow_at(3u32.wrapping_sub(4)).record_bytes());
        assert_eq!(bytes.len(), 5 * RECORD_SIZE);
        let records = [0u32, 2, 4];
        // Texture t has the red (t + 1) * 25.
        let red = |texture: u32| ((texture + 1) * 25) as u8;
        let expected = [[red(5), red(6), red(7)], [red(2), red(7), red(6)], [red(0), red(1), red(2)]];

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        if !adapter.features().contains(array_features()) {
            eprintln!("the adapter has no binding arrays: tier C reads no slot");
            return;
        }
        let descriptor = wgpu::DeviceDescriptor {
            required_features: array_features(),
            required_limits: wgpu::Limits {
                max_binding_array_elements_per_shader_stage: 9,
                max_binding_array_sampler_elements_per_shader_stage: 1,
                ..wgpu::Limits::default()
            },
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor)).expect("a device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("the overflow record"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let record_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("the records"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let array_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("the arrays"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: std::num::NonZeroU32::new(8),
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: std::num::NonZeroU32::new(1),
                },
            ],
        });
        let layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("the overflow record"),
            bind_group_layouts: &[Some(&record_layout), Some(&array_layout)],
            immediate_size: 0,
        });
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("the overflow record"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            multiview_mask: None,
            cache: None,
        });

        let record_buffer = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("the records"),
            contents: &bytes,
            usage: wgpu::BufferUsages::STORAGE,
        });
        let textures: Vec<wgpu::Texture> = (0..8)
            .map(|texture| {
                device.counted_texture_with_data(
                    &queue,
                    &wgpu::TextureDescriptor {
                        label: Some("a texture of one red"),
                        size: wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    &[red(texture), 0, 0, 255],
                )
            })
            .collect();
        let views: Vec<wgpu::TextureView> = textures
            .iter()
            .map(|texture| texture.counted_view(&Default::default()))
            .collect();
        let view_refs: Vec<&wgpu::TextureView> = views.iter().collect();
        let sampler = device.counted_sampler(&wgpu::SamplerDescriptor::default());
        let record_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("the records"),
            layout: &record_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: record_buffer.as_entire_binding(),
            }],
        });
        let array_group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("the arrays"),
            layout: &array_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(&view_refs),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::SamplerArray(&[&sampler]),
                },
            ],
        });

        // One pixel for each draw.
        let target = device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("a pixel for each draw"),
            size: wgpu::Extent3d {
                width: records.len() as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let read = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("the pixels"),
            size: wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let target_view = target.counted_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("the overflow record"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &record_group, &[]);
            pass.set_bind_group(1, &array_group, &[]);
            for (pixel, &record) in records.iter().enumerate() {
                pass.set_viewport(pixel as f32, 0.0, 1.0, 1.0, 0.0, 1.0);
                pass.draw(0..3, record..record + 1);
            }
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: records.len() as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        read.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mapped = read.slice(..).get_mapped_range().expect("the pixels");
        let (pixels, _) = mapped[..4 * records.len()].as_chunks::<4>();
        let pixels: Vec<[u8; 3]> = pixels.iter().map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect();
        drop(mapped);
        read.unmap();
        assert_eq!(pixels, expected, "the reds of stages 6, 7 and 8 of draws A, B and C");
    }

    #[test]
    fn the_world_shader_source_joins_the_extension_after_the_depth_functions() {
        let source = world_shader_source("fn extension_shade(in: VertexOut) -> vec4f { return draw.fog_color; }\n");
        assert!(source.starts_with("// The binding arrays"), "{}", &source[..40]);
        assert!(
            source.contains("return draw_fog_color();"),
            "the record read is not sent through the shader's function"
        );
        assert!(source.find("fn extension_shade").unwrap() > source.find("fn view_distance").unwrap_or(0));
    }

    #[test]
    fn the_world_shader_is_valid_wgsl() {
        crate::assert_wgsl(
            "shader.wgsl",
            &world_shader_source(&crate::extension::extension_shaders(None)),
        );
    }

    /// The fragment entry of every game draw, `fs`, returns its colour through the store of
    /// "mge" (W766): in the world shader, in its text of tier C, and in the fragment module of the
    /// stage keys, each with the extension's text.
    #[test]
    fn the_world_entry_returns_through_the_store() {
        let world = world_shader_source(&crate::extension::extension_shaders(None));
        let stages = crate::stage_shaders::fragment_source(&world).expect("the stage rewrite");
        for (label, source) in [
            ("world shader", world.clone()),
            ("world shader, tier C", tier_c_shader_source(&world)),
            ("world shader, the stage keys", stages),
        ] {
            crate::assert_entry_returns_through_the_store(label, &source, "fs");
        }
    }

    /// A variant's text is the world shader's text with the variant's id on the one
    /// `DEBUG_VIEW` line, and it validates; a text without the line, or with it twice, has no
    /// variant (a missed line would give a variant equal to normal play).
    #[test]
    fn a_world_variant_changes_the_one_debug_view_line() {
        use crate::debug_lines::view_id;
        let world = world_shader_source(&crate::extension::extension_shaders(None));
        assert_eq!(world.matches(DEBUG_VIEW_LINE).count(), 1);
        for variant in [view_id::LIGHTS, view_id::SHADOW_LAYERS, view_id::FOG] {
            let source = world_variant_source(&world, variant).expect("the line is there once");
            let line = format!("const DEBUG_VIEW: u32 = {variant}u;");
            assert_ne!(source, world);
            assert_eq!(source.matches(&line).count(), 1);
            assert_eq!(source.replacen(&line, DEBUG_VIEW_LINE, 1), world);
            crate::assert_wgsl(&format!("world variant {variant}"), &source);
        }
        // The text of tier C keeps the line.
        assert!(world_variant_source(&tier_c_shader_source(&world), view_id::LIGHTS).is_some());
        assert_eq!(world_variant_source(&world.replace(DEBUG_VIEW_LINE, ""), 1), None);
        assert_eq!(world_variant_source(&format!("{world}\n{DEBUG_VIEW_LINE}\n"), 1), None);
    }

    /// The cone of a spot light has one home: the world shader has the text of spot.rs once,
    /// before the extension's text, and `shader.wgsl` calls it and has no cone of its own.
    #[test]
    fn the_world_shader_takes_the_one_spot_cone() {
        let source = world_shader_source("fn extension_shade(in: VertexOut) -> vec4f { return draw.fog_color; }\n");
        assert_eq!(source.matches(crate::spot::WGSL).count(), 1);
        assert_eq!(source.matches("fn spot_cone").count(), 1);
        assert!(source.find(crate::spot::WGSL).unwrap() < source.find("fn extension_shade").unwrap());
        let own = include_str!("shader.wgsl");
        assert!(
            own.contains("spot_cone(light, direction)") && !own.contains("fn spot_cone") && !own.contains("light.cone.x")
        );
    }

    /// The vertex stage calls `extension_no_lights_shade` for a draw with no lights: the world
    /// shader has one, the extension's own or the one that keeps the vertex stage's colour.
    #[test]
    fn the_world_shader_has_one_no_lights_shade() {
        let defaults = crate::extension::extension_shaders(None);
        let plain = world_shader_source(&defaults);
        assert_eq!(plain.matches("fn extension_no_lights_shade(").count(), 1);
        assert!(plain.contains(NO_LIGHTS_SHADE));
        let own = "fn extension_no_lights_shade(vertex_color: vec4f, color: vec4f) -> vec4f { return vertex_color; }\n";
        let with_own = world_shader_source(&format!("{defaults}{own}"));
        assert_eq!(with_own.matches("fn extension_no_lights_shade(").count(), 1);
        assert!(!with_own.contains(NO_LIGHTS_SHADE));
        crate::assert_wgsl("shader.wgsl with a no-lights shade", &with_own);
    }

    /// The fragment stage calls `extension_clouds_color` for the clouds with CLOUDS_HOOK_BIT:
    /// the world shader has one, the extension's own or the plain one; both pass naga, in tier A
    /// and in tier C, where `cloud_texture` reads the first stage's own pair.
    #[test]
    fn the_world_shader_has_one_clouds_color() {
        let defaults = crate::extension::extension_shaders(None);
        let plain = world_shader_source(&defaults);
        assert_eq!(plain.matches("fn extension_clouds_color(").count(), 1);
        assert!(plain.contains(PLAIN_CLOUDS_COLOR));
        let own = "fn extension_clouds_color(p: CloudPixel) -> vec4f { return vec4f(p.direction, 1.0) * cloud_texture(p.texcoords + p.pixel * 0.001); }\n";
        let with_own = world_shader_source(&format!("{defaults}{own}"));
        assert_eq!(with_own.matches("fn extension_clouds_color(").count(), 1);
        assert!(!with_own.contains(PLAIN_CLOUDS_COLOR));
        crate::assert_wgsl("shader.wgsl with a clouds colour", &with_own);
        let tier_c = tier_c_shader_source(&with_own);
        assert!(tier_c.contains("return textureSampleLevel(t0, s0, uv, 0.0);"));
        crate::assert_wgsl("shader.wgsl of tier C with a clouds colour", &tier_c);
        // The bit has one value in the crate and in the shader.
        assert_eq!(crate::CLOUDS_HOOK_BIT, 1024);
        assert!(plain.contains("(draw_counts_w() & 1024u) != 0u") && plain.contains("(draw_counts_w() & 1036u) != 0u"));
    }

    /// The fragment stage calls `extension_particle_color` for a particle with PARTICLE_HOOK_BIT:
    /// the world shader has one, the extension's own or the plain one; both pass naga, in tier A
    /// and in tier C, where `particle_texture` reads the first stage's own pair.
    #[test]
    fn the_world_shader_has_one_particle_color() {
        let defaults = crate::extension::extension_shaders(None);
        let plain = world_shader_source(&defaults);
        assert_eq!(plain.matches("fn extension_particle_color(").count(), 1);
        assert!(plain.contains(PLAIN_PARTICLE_COLOR));
        let own = "fn extension_particle_color(p: ParticlePixel) -> vec4f { if particle_adds() { return p.color * p.vertex_color.a; } return p.color * particle_texture(p.texcoords + p.pixel * 0.001) * (1.0 - p.distance * 0.0001); }\n";
        let with_own = world_shader_source(&format!("{defaults}{own}"));
        assert_eq!(with_own.matches("fn extension_particle_color(").count(), 1);
        assert!(!with_own.contains(PLAIN_PARTICLE_COLOR));
        crate::assert_wgsl("shader.wgsl with a particle colour", &with_own);
        let tier_c = tier_c_shader_source(&with_own);
        assert!(tier_c.contains("return textureSampleGrad(t0, s0, uv, first_stage_dx, first_stage_dy);"));
        crate::assert_wgsl("shader.wgsl of tier C with a particle colour", &tier_c);
        // The bit has one value in the crate and in the shader.
        assert_eq!(crate::PARTICLE_HOOK_BIT, 2048);
        assert!(plain.contains("(draw_counts_w() & 2048u) != 0u"));
    }
}
