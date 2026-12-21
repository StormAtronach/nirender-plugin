//! The clamp of the float scene under the draws that read it (W766, the Architect's T4 ruling in
//! the brief's section 6). An 8-bit target stored each blend's result clamped to 0..1, so a draw
//! that read the destination got at most 1 there. The float scene stores more than 1 where an
//! additive blend sums over 1, and a later blend that reads the destination then gives another
//! colour than the old build.
//!
//! The rule: the scene holds no value above 1 where a draw reads it. The form is a lazy clamp:
//! - a producer (a blend that can store more than 1 from inputs in 0..1, [`produces_above_1`])
//!   adds its screen box to the frame's dirty rectangle (one rectangle, the union);
//! - before a reader whose box meets the dirty rectangle ([`needs_clamp`]), one quad over the whole
//!   rectangle clamps the scene in the open pass, and the rectangle becomes empty.
//!
//! The clamp is the blend operation Min with a source of 1 on all four channels: it needs no copy
//! of the scene, no pass break and no read of the scene in a shader. With more than one sample, it
//! clamps each sample, as the 8-bit store did. The resolve of such a pass averages the samples, so
//! the rectangle clamps also before the pass ends ([`SceneClamp::before_resolve`]): else an edge
//! that a producer covers in part gets an average of samples above 1 (the tour pair 2-09).
//!
//! In a global tone mode (the Architect's ruling of section 3, step 7) a value above 1 is light,
//! and most readers keep it. Only a reader whose factors give a wrong value over a destination
//! above 1 ([`global_clamp_channels`]) gets the clamp, and only over its own box: every draw can
//! store more than 1 there, the draws with no blend too, so the whole scene counts as dirty and
//! no rectangle is kept. A reader of the destination's alpha only gets a clamp of the alpha only.
//! The test switch `MGE_XE_GLOBAL_CLAMP=0` turns that clamp off, for the pictures of T5.

use crate::bound::Sphere;
use crate::objects::Create;

/// The blend of a draw into the scene: [`None`] when the draw does not blend (the store is the
/// source). A pipeline key's blend gives it through [`crate::d3d::blend_state`].
pub(crate) type Blend = Option<wgpu::BlendState>;

/// A blend reads the destination: in a component, a destination factor other than Zero (the
/// common alpha blend too), or a source factor of DestAlpha, InvDestAlpha, DestColor,
/// InvDestColor or SrcAlphaSat, which takes the destination's alpha (the brief's T4 (a); the
/// Reviewer's N1 of verdict 1118). A blend that [`known_components`] cannot judge reads it.
pub(crate) fn reads_destination(blend: Blend) -> bool {
    let Some(state) = blend else { return false };
    match known_components(state) {
        Some(components) => components
            .iter()
            .any(|&(src, dst)| FACTORS[dst] != wgpu::BlendFactor::Zero || source_reads(src)),
        None => true,
    }
}

/// The blend can store more than 1 in a channel when its source, its destination and both alphas
/// are in 0..1 (the store of "mge" keeps the source there): a table for each component, made on
/// a grid. A blend that [`known_components`] cannot judge is a producer (the Architect's
/// addition of 2026-12-14 to the T4 ruling: the safe side).
pub(crate) fn produces_above_1(blend: Blend) -> bool {
    static TABLE: std::sync::OnceLock<[[[bool; FACTOR_COUNT]; FACTOR_COUNT]; 2]> = std::sync::OnceLock::new();
    let Some(state) = blend else { return false };
    let Some(components) = known_components(state) else {
        return true;
    };
    let table = TABLE.get_or_init(|| {
        core::array::from_fn(|channel| {
            core::array::from_fn(|src| {
                core::array::from_fn(|dst| most_stored(FACTORS[src], FACTORS[dst], channel == 0, 4) > 1.0 + 1e-6)
            })
        })
    });
    components
        .iter()
        .enumerate()
        .any(|(channel, &(src, dst))| table[channel][src][dst])
}

/// A reader of the destination that must see no value above 1 under it: every reader but those
/// whose components each have the destination factor One and a source factor that reads no
/// destination, or read no destination at all. For those, saturate(F * S + min(D, 1)) =
/// saturate(F * S + D), because F * S >= 0: the clamp changes nothing of their result. They are
/// producers. A blend that [`known_components`] cannot judge needs the clamp.
pub(crate) fn needs_clamp(blend: Blend) -> bool {
    let Some(state) = blend else { return false };
    let Some(components) = known_components(state) else {
        return true;
    };
    components.iter().any(|&(src, dst)| {
        let reads = FACTORS[dst] != wgpu::BlendFactor::Zero || source_reads(src);
        let adds_destination = FACTORS[dst] == wgpu::BlendFactor::One && !source_reads(src);
        reads && !adds_destination
    })
}

/// In a global tone mode, the channels to clamp before a reader: [`None`] for a reader that keeps
/// the light. A factor that reads the destination gives a wrong value over a destination above 1:
/// - InvDestColor as either factor (1 - d is negative) and DestColor as the destination factor
///   (d x d): all four channels;
/// - else DestAlpha, InvDestAlpha and SrcAlphaSat as either factor (the alpha is coverage, not
///   light): the alpha only, so the colour above 1 under the draw stays.
///
/// DestColor as the source factor is s x d, linear in d: the caustics keep their light. A blend
/// that [`known_components`] cannot judge gets all four channels.
pub(crate) fn global_clamp_channels(blend: Blend) -> Option<wgpu::ColorWrites> {
    use wgpu::BlendFactor::*;
    let state = blend?;
    let Some(components) = known_components(state) else {
        return Some(wgpu::ColorWrites::ALL);
    };
    let colour = |(src, dst): (usize, usize)| FACTORS[src] == OneMinusDst || matches!(FACTORS[dst], OneMinusDst | Dst);
    let alpha = |index: usize| matches!(FACTORS[index], DstAlpha | OneMinusDstAlpha | SrcAlphaSaturated);
    if components.iter().any(|&pair| colour(pair)) {
        Some(wgpu::ColorWrites::ALL)
    } else if components.iter().any(|&(src, dst)| alpha(src) || alpha(dst)) {
        Some(wgpu::ColorWrites::ALPHA)
    } else {
        None
    }
}

/// The factors of Direct3D 8's blend, in the order of its values 1 to 11 (Zero to SrcAlphaSat).
const FACTOR_COUNT: usize = 11;
const FACTORS: [wgpu::BlendFactor; FACTOR_COUNT] = {
    use wgpu::BlendFactor::*;
    [
        Zero,
        One,
        Src,
        OneMinusSrc,
        SrcAlpha,
        OneMinusSrcAlpha,
        DstAlpha,
        OneMinusDstAlpha,
        Dst,
        OneMinusDst,
        SrcAlphaSaturated,
    ]
};

/// The source factor at `index` of [`FACTORS`] reads the destination: DestAlpha, InvDestAlpha,
/// DestColor, InvDestColor and SrcAlphaSat.
fn source_reads(index: usize) -> bool {
    (6..=10).contains(&index)
}

/// The factors of the colour and of the alpha of `state`, as indices of [`FACTORS`]: [`None`]
/// when a component's operation is not Add or a factor is not one of Direct3D 8's (a constant, a
/// second source). The analysis judges those as a producer and as a reader that needs the clamp.
fn known_components(state: wgpu::BlendState) -> Option<[(usize, usize); 2]> {
    let index = |factor: wgpu::BlendFactor| FACTORS.iter().position(|&known| known == factor);
    let component = |c: wgpu::BlendComponent| {
        (c.operation == wgpu::BlendOperation::Add).then_some(())?;
        Some((index(c.src_factor)?, index(c.dst_factor)?))
    };
    Some([component(state.color)?, component(state.alpha)?])
}

/// The factor of Direct3D's value `value` in wgpu's terms.
#[cfg(test)]
fn factor_of(value: u32) -> wgpu::BlendFactor {
    crate::d3d::blend_factor(value)
}

/// The value of `factor` in a channel: `colour` for red, green and blue, else the alpha; `s` and
/// `d` are the colour of the source and of the destination, `sa` and `da` their alphas.
fn factor_value(factor: wgpu::BlendFactor, colour: bool, s: f32, sa: f32, d: f32, da: f32) -> f32 {
    use wgpu::BlendFactor::*;
    // On the alpha channel, the colour of the source and of the destination is their alpha.
    let (s, d) = if colour { (s, d) } else { (sa, da) };
    match factor {
        Zero => 0.0,
        Src => s,
        OneMinusSrc => 1.0 - s,
        SrcAlpha => sa,
        OneMinusSrcAlpha => 1.0 - sa,
        Dst => d,
        OneMinusDst => 1.0 - d,
        DstAlpha => da,
        OneMinusDstAlpha => 1.0 - da,
        // Direct3D's SrcAlphaSat: min(As, 1 - Ad) on red, green and blue, 1 on the alpha.
        SrcAlphaSaturated if colour => sa.min(1.0 - da),
        _ => 1.0,
    }
}

/// The most that a component with the factors `src` and `dst` stores in its channel (`colour`:
/// red, green and blue, else the alpha), over a grid of `steps` + 1 values from 0 to 1 for the
/// source, the destination and their alphas.
fn most_stored(src: wgpu::BlendFactor, dst: wgpu::BlendFactor, colour: bool, steps: u32) -> f32 {
    let value = |at: u32| at as f32 / steps as f32;
    let mut most = 0.0f32;
    for s in (0..=steps).map(value) {
        for sa in (0..=steps).map(value) {
            for d in (0..=steps).map(value) {
                for da in (0..=steps).map(value) {
                    let (x, y) = if colour { (s, d) } else { (sa, da) };
                    let stored = x * factor_value(src, colour, s, sa, d, da) + y * factor_value(dst, colour, s, sa, d, da);
                    most = most.max(stored);
                }
            }
        }
    }
    most
}

/// The pixels of a target of `size` that `sphere` can cover, seen through `view` and
/// `projection` (Direct3D's layout, a place times the matrix) into the viewport `area` (x, y,
/// width and height in pixels; the verdict 1126 C1): the box of the eight corners of the
/// sphere's cube, one pixel wider on each side, cut to the viewport and the target, as
/// `[left, top, right, bottom]` with the right and the bottom outside. The whole viewport when a
/// corner is not in front of the camera. [`None`] when the box misses the viewport.
pub(crate) fn pixel_box(
    sphere: &Sphere,
    view: &[f32; 16],
    projection: &[f32; 16],
    area: [f32; 4],
    size: (u32, u32),
) -> Option<[u32; 4]> {
    let times = |m: &[f32; 16], p: [f32; 4]| -> [f32; 4] {
        core::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r] * p[3])
    };
    let [x0, y0, width, height] = area;
    let limit = [
        x0.floor().max(0.0),
        y0.floor().max(0.0),
        (x0 + width).ceil().min(size.0 as f32),
        (y0 + height).ceil().min(size.1 as f32),
    ];
    let pixels = |b: [f32; 4]| [b[0] as u32, b[1] as u32, b[2] as u32, b[3] as u32];
    if limit[0] >= limit[2] || limit[1] >= limit[3] {
        return None;
    }
    let mut least = [f32::INFINITY; 2];
    let mut most = [f32::NEG_INFINITY; 2];
    for corner in 0..8 {
        let sign = |bit: u32| if corner & bit != 0 { 1.0 } else { -1.0 };
        let [x, y, z] = sphere.centre;
        let r = sphere.radius;
        let place = [x + sign(1) * r, y + sign(2) * r, z + sign(4) * r, 1.0];
        let clip = times(projection, times(view, place));
        if clip[3] <= 1e-4 {
            return Some(pixels(limit));
        }
        let pixel = [
            x0 + (clip[0] / clip[3] * 0.5 + 0.5) * width,
            y0 + (0.5 - clip[1] / clip[3] * 0.5) * height,
        ];
        for axis in 0..2 {
            least[axis] = least[axis].min(pixel[axis]);
            most[axis] = most[axis].max(pixel[axis]);
        }
    }
    let left = (least[0] - 1.0).floor().max(limit[0]);
    let top = (least[1] - 1.0).floor().max(limit[1]);
    let right = (most[0] + 1.0).ceil().min(limit[2]);
    let bottom = (most[1] + 1.0).ceil().min(limit[3]);
    (left < right && top < bottom).then_some(pixels([left, top, right, bottom]))
}

/// The area of `viewport` (x, y, width and height in pixels) for [`pixel_box`]: the whole target
/// of `size` without a viewport.
pub(crate) fn area_of(viewport: Option<crate::player::Viewport>, size: (u32, u32)) -> [f32; 4] {
    viewport.map_or([0.0, 0.0, size.0 as f32, size.1 as f32], |viewport| viewport.area())
}

/// The union of two boxes `[left, top, right, bottom]`.
fn union(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Two boxes share a pixel.
fn meet(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

const SHADER: &str = "
@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}
@fragment
fn fs() -> @location(0) vec4f {
    return mge_xe_store(vec4f(1.0));
}
";

/// A clamp to draw: its pixels `[left, top, right, bottom]` (the right and the bottom outside)
/// and the channels that it clamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clamp {
    pub(crate) rectangle: [u32; 4],
    pub(crate) channels: wgpu::ColorWrites,
}

/// The lazy clamp of the scene for a player: the frame's dirty rectangle, the pipelines of the
/// clamp, the facts of the frame for the boxes of the table, and the frame's counts.
pub(crate) struct SceneClamp {
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    /// The pipelines of the clamp, made at their first use: one for each number of samples and
    /// set of channels.
    pipelines: Vec<((u32, wgpu::ColorWrites), wgpu::RenderPipeline)>,
    scene_format: wgpu::TextureFormat,
    depth_format: wgpu::TextureFormat,
    dirty: Dirty,
    /// The view and the projection of the main view's table draws in this frame (the facts of the
    /// frame), for the boxes of the table's buckets.
    pub(crate) view: Option<([f32; 16], [f32; 16])>,
    /// The extension tones the scene at the end of the frame ([`crate::ExtensionSettings::tone_at_end`]):
    /// the scene keeps its values above 1, and only the readers of [`global_clamp_channels`] get
    /// the clamp, over their own box.
    pub(crate) global: bool,
    /// The clamp runs: false only with the test switch `MGE_XE_GLOBAL_CLAMP=0` in a global mode.
    pub(crate) on: bool,
}

/// The dirty rectangle of a frame and the frame's clamps.
#[derive(Default)]
struct Dirty {
    /// The union of the producers' boxes since the last clamp.
    rectangle: Option<[u32; 4]>,
    /// The clamps of the frame and their pixels.
    clamps: u32,
    clamped_pixels: u64,
    /// Of those, the clamps before a resolve ([`Dirty::before_resolve`]) and their pixels.
    resolve_clamps: u32,
    resolve_pixels: u64,
}

/// The clamps of a frame ([`SceneClamp::end_frame`]) or of a run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ClampCounts {
    /// All clamps and their pixels.
    pub(crate) clamps: u64,
    pub(crate) pixels: u64,
    /// Of those, the clamps before a resolve and their pixels.
    pub(crate) at_resolve: u64,
    pub(crate) at_resolve_pixels: u64,
}

impl std::ops::AddAssign for ClampCounts {
    fn add_assign(&mut self, other: ClampCounts) {
        self.clamps += other.clamps;
        self.pixels += other.pixels;
        self.at_resolve += other.at_resolve;
        self.at_resolve_pixels += other.at_resolve_pixels;
    }
}

impl Dirty {
    /// See [`SceneClamp::before`].
    fn before(&mut self, blend: Blend, pixels: [u32; 4]) -> Option<Clamp> {
        let clamp = self.rectangle.filter(|&dirty| needs_clamp(blend) && meet(dirty, pixels));
        if let Some(rectangle) = clamp {
            self.rectangle = None;
            self.count(rectangle);
        }
        if produces_above_1(blend) {
            self.rectangle = Some(self.rectangle.map_or(pixels, |dirty| union(dirty, pixels)));
        }
        clamp.map(|rectangle| Clamp {
            rectangle,
            channels: wgpu::ColorWrites::ALL,
        })
    }

    /// See [`SceneClamp::before`], in a global tone mode: the reader's own box and the channels of
    /// [`global_clamp_channels`]. No rectangle is kept.
    fn before_global(&mut self, blend: Blend, pixels: [u32; 4]) -> Option<Clamp> {
        let channels = global_clamp_channels(blend)?;
        self.count(pixels);
        Some(Clamp {
            rectangle: pixels,
            channels,
        })
    }

    /// See [`SceneClamp::before_resolve`].
    fn before_resolve(&mut self) -> Option<Clamp> {
        let rectangle = self.rectangle.take()?;
        self.resolve_clamps += 1;
        self.resolve_pixels += self.count(rectangle);
        Some(Clamp {
            rectangle,
            channels: wgpu::ColorWrites::ALL,
        })
    }

    /// Counts a clamp of `rectangle`; returns its pixels.
    fn count(&mut self, rectangle: [u32; 4]) -> u64 {
        let pixels = u64::from(rectangle[2] - rectangle[0]) * u64::from(rectangle[3] - rectangle[1]);
        self.clamps += 1;
        self.clamped_pixels += pixels;
        pixels
    }
}

impl SceneClamp {
    /// The clamp of a scene of `scene_format` with depth of `depth_format`.
    pub(crate) fn new(
        device: &wgpu::Device,
        scene_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> SceneClamp {
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene clamp"),
            source: wgpu::ShaderSource::Wgsl(format!("{}{SHADER}", crate::request::store_wgsl()).into()),
        });
        let layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene clamp"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        SceneClamp {
            module,
            layout,
            pipelines: Vec::new(),
            scene_format,
            depth_format,
            dirty: Dirty::default(),
            view: None,
            global: false,
            on: true,
        }
    }

    /// Before a draw into the scene with `blend` over `pixels`: the clamp of the rectangle, on all
    /// four channels, when the draw reads the destination there and the rectangle holds a
    /// producer's box. The draw's box joins the rectangle when the draw is a producer.
    /// In a global tone mode ([`SceneClamp::global`]): the clamp of `pixels` on the channels of
    /// [`global_clamp_channels`]. [`None`] at all times when the clamp is off
    /// ([`SceneClamp::on`]).
    pub(crate) fn before(&mut self, blend: Blend, pixels: [u32; 4]) -> Option<Clamp> {
        if !self.on {
            return None;
        }
        if self.global {
            return self.dirty.before_global(blend, pixels);
        }
        self.dirty.before(blend, pixels)
    }

    /// Before a pass with more than one sample ends: the clamp of the rectangle, on all four
    /// channels, when it holds a producer's box. The pass resolves its samples into the scene, and
    /// the resolve averages them: the 8-bit store clamped each sample before the average. Only
    /// "mge" keeps a rectangle, so a global tone mode gets no clamp here.
    pub(crate) fn before_resolve(&mut self) -> Option<Clamp> {
        self.dirty.before_resolve()
    }

    /// Draws `clamp` into `pass` on the scene of `size` with `samples` samples. It sets its own
    /// pipeline, the whole target as the viewport and the clamp's rectangle as the scissor, and
    /// puts the scissor back to the whole target. The caller gives the pass its viewport again and
    /// forgets its bound state.
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        pass: &mut wgpu::RenderPass<'_>,
        clamp: Clamp,
        size: (u32, u32),
        samples: u32,
    ) {
        let rectangle = clamp.rectangle;
        let right = rectangle[2].min(size.0);
        let bottom = rectangle[3].min(size.1);
        if rectangle[0] >= right || rectangle[1] >= bottom {
            return;
        }
        let pipeline = self.pipeline(device, samples, clamp.channels);
        pass.set_pipeline(pipeline);
        pass.set_viewport(0.0, 0.0, size.0 as f32, size.1 as f32, 0.0, 1.0);
        pass.set_scissor_rect(rectangle[0], rectangle[1], right - rectangle[0], bottom - rectangle[1]);
        pass.draw(0..3, 0..1);
        pass.set_scissor_rect(0, 0, size.0, size.1);
    }

    /// The pipeline of the clamp for `samples` samples that writes `channels`.
    fn pipeline(&mut self, device: &wgpu::Device, samples: u32, channels: wgpu::ColorWrites) -> &wgpu::RenderPipeline {
        if let Some(at) = self
            .pipelines
            .iter()
            .position(|(made_for, _)| *made_for == (samples, channels))
        {
            return &self.pipelines[at].1;
        }
        let _long = crate::LongStep::begin();
        let keep = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Keep,
        };
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene clamp"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: self.depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState {
                    front: keep,
                    back: keep,
                    read_mask: 0,
                    write_mask: 0,
                },
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.scene_format,
                    // Min takes the factors One (WebGPU's rule): min(1, destination).
                    blend: Some(wgpu::BlendState { color: MIN, alpha: MIN }),
                    write_mask: channels,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.push(((samples, channels), pipeline));
        &self.pipelines.last().expect("the pipeline").1
    }

    /// The end of a frame: the rectangle and the facts go; returns the frame's clamps.
    pub(crate) fn end_frame(&mut self) -> ClampCounts {
        self.view = None;
        let dirty = std::mem::take(&mut self.dirty);
        ClampCounts {
            clamps: u64::from(dirty.clamps),
            pixels: dirty.clamped_pixels,
            at_resolve: u64::from(dirty.resolve_clamps),
            at_resolve_pixels: dirty.resolve_pixels,
        }
    }
}

impl crate::Player {
    /// Before a draw of the engine's path into the scene with the key `key`: its box joins the
    /// dirty rectangle or clamps it ([`SceneClamp::before`]). A clamp draws after the run that is
    /// open, in the same pass.
    pub(crate) fn clamp_before_draw(&mut self, draw: &crate::replay::Draw, key: crate::PipelineKey) {
        let Some(scene) = self.back_buffer.as_ref() else { return };
        let size = (scene.width(), scene.height());
        let pixels = match draw.blend_sphere.as_ref() {
            Some(sphere) => match pixel_box(
                sphere,
                &draw.data.view,
                &draw.data.projection,
                area_of(self.viewport_now(), size),
                size,
            ) {
                Some(pixels) => pixels,
                // The box misses the target: the draw covers no pixel of the scene.
                None => return,
            },
            None => [0, 0, size.0, size.1],
        };
        if let Some(clamp) = self.scene_clamp.before(crate::d3d::blend_state(key.blend), pixels) {
            self.clamp_scene(clamp, size);
        }
    }

    /// Draws the table's instances of `view` into the pass on the game's targets, in the debug
    /// group `group`: `entries`, else the main view's ([`crate::retained::draw_retained`]). In the
    /// scene, each bucket goes through the hook of the scene: the clamp.
    pub(crate) fn draw_retained_view(
        &mut self,
        view: &crate::retained::RetainedView,
        entries: Option<&[(u64, u32, u32, u32)]>,
        group: &str,
    ) {
        self.begin_pass();
        if self.pass.is_none() {
            return;
        }
        let size = self.back_buffer.as_ref().map(|scene| (scene.width(), scene.height()));
        let (Some(size), None, None) = (size, view.target, self.pass_target) else {
            let pass = self.pass.as_mut().expect("the pass");
            pass.push_debug_group(group);
            crate::retained::draw_retained(
                &mut self.pass,
                &mut self.renderer,
                &mut self.retained,
                &mut self.frame_args,
                view,
                entries,
                None,
            );
            if let Some(pass) = self.pass.as_mut() {
                pass.pop_debug_group();
            }
            return;
        };
        // The run of the engine's path that is open draws before the hook can draw.
        self.end_run();
        let samples = self.pass_samples;
        let viewport = self.viewport_now();
        let area = area_of(viewport, size);
        let clamp = &mut self.scene_clamp;
        let mut hook = |pass: &mut wgpu::RenderPass<'static>,
                        renderer: &mut crate::Renderer,
                        bucket: crate::retained::SceneBucket,
                        flush: &mut dyn FnMut(&mut wgpu::RenderPass<'static>, &mut crate::Renderer)|
         -> bool {
            let pixels = match (bucket.sphere.as_ref(), clamp.view.as_ref()) {
                (Some(sphere), Some((view, projection))) => pixel_box(sphere, view, projection, area, size),
                _ => Some([0, 0, size.0, size.1]),
            };
            let Some(this_clamp) = pixels.and_then(|pixels| clamp.before(crate::d3d::blend_state(bucket.key.blend), pixels))
            else {
                return false;
            };
            flush(pass, renderer);
            clamp.draw(&renderer.device, pass, this_clamp, size, samples);
            if let Some(viewport) = viewport {
                viewport.apply(pass);
            }
            true
        };
        self.pass.as_mut().expect("the pass").push_debug_group(group);
        crate::retained::draw_retained(
            &mut self.pass,
            &mut self.renderer,
            &mut self.retained,
            &mut self.frame_args,
            view,
            entries,
            Some(&mut hook),
        );
        if let Some(pass) = self.pass.as_mut() {
            pass.pop_debug_group();
        }
    }

    /// Before the blend pass of the extension, with `blend`, over the viewport: clamps the scene
    /// in the pass that is open when the blend pass reads values above 1.
    pub(crate) fn clamp_before_blend_pass(&mut self, blend: Blend) {
        let Some(parts) = self.clamp_parts() else { return };
        if let Some(clamp) = self.scene_clamp.before(blend, parts.pixels(None)) {
            self.clamp_scene(clamp, parts.size);
        }
    }

    /// Before the open pass ends, when it has more than one sample (only the game's targets do):
    /// clamps the rectangle ([`SceneClamp::before_resolve`]), so that the pass's resolve
    /// averages samples in 0..1. The pass ends after it, so its bound state does not matter.
    pub(crate) fn clamp_before_resolve(&mut self) {
        if self.pass_samples <= 1 {
            return;
        }
        let (Some(scene), Some(pass)) = (self.back_buffer.as_ref(), self.pass.as_mut()) else {
            return;
        };
        let Some(clamp) = self.scene_clamp.before_resolve() else {
            return;
        };
        let size = (scene.width(), scene.height());
        self.scene_clamp
            .draw(&self.renderer.device, pass, clamp, size, self.pass_samples);
    }

    /// The parts of the clamp for a call of the extension in a pass on the game's targets:
    /// [`None`] in a pass into a texture of the game, or without the back buffer.
    pub(crate) fn clamp_parts(&self) -> Option<ClampParts> {
        if self.pass_target.is_some() {
            return None;
        }
        let scene = self.back_buffer.as_ref()?;
        Some(ClampParts {
            size: (scene.width(), scene.height()),
            samples: self.pass_samples,
            viewport: self.viewport_now(),
        })
    }

    /// Draws `clamp` on the scene of `size` in the pass on the game's targets, after the run that
    /// is open; a pass on them begins when none is open. The pass then has its viewport again and
    /// no known bound state.
    pub(crate) fn clamp_scene(&mut self, clamp: Clamp, size: (u32, u32)) {
        if !self.pass_wanted() {
            self.open_pass(None, None, None);
        }
        self.begin_pass();
        self.end_run();
        let samples = self.pass_samples;
        let Some(pass) = self.pass.as_mut() else { return };
        self.scene_clamp.draw(&self.renderer.device, pass, clamp, size, samples);
        self.forget_bound();
        self.apply_viewport();
    }
}

/// The facts of the pass on the game's targets for the clamp in a call of the extension: the
/// size of the scene, the samples of the pass, and the stream's viewport.
#[derive(Clone, Copy)]
pub(crate) struct ClampParts {
    size: (u32, u32),
    samples: u32,
    viewport: Option<crate::player::Viewport>,
}

impl ClampParts {
    /// `pixels`, or the viewport, or the whole scene.
    fn pixels(&self, pixels: Option<[u32; 4]>) -> [u32; 4] {
        pixels.unwrap_or_else(|| match self.viewport {
            Some(viewport) => viewport.pixels(self.size),
            None => [0, 0, self.size.0, self.size.1],
        })
    }
}

/// The clamp inside an extension's call ([`crate::Replay::scene_blend`]): the player's clamp and
/// the facts of the pass, taken before the pass is borrowed.
pub(crate) struct ClampSplit<'a> {
    clamp: &'a mut SceneClamp,
    parts: ClampParts,
}

impl<'a> ClampSplit<'a> {
    pub(crate) fn new(clamp: &'a mut SceneClamp, parts: ClampParts) -> ClampSplit<'a> {
        ClampSplit { clamp, parts }
    }

    /// Before an extension's draw with `blend` over `pixels` ([`None`]: the viewport) in the open
    /// `pass`: the clamp when the draw reads values above 1, then the stream's viewport again.
    pub(crate) fn before(
        &mut self,
        renderer: &crate::Renderer,
        pass: &mut wgpu::RenderPass<'static>,
        blend: Blend,
        pixels: Option<[u32; 4]>,
    ) {
        let Some(clamp) = self.clamp.before(blend, self.parts.pixels(pixels)) else {
            return;
        };
        self.clamp
            .draw(&renderer.device, pass, clamp, self.parts.size, self.parts.samples);
        if let Some(viewport) = self.parts.viewport {
            viewport.apply(pass);
        }
    }
}

/// The blend of the clamp: min(source, destination), with the factors One.
const MIN: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::One,
    dst_factor: wgpu::BlendFactor::One,
    operation: wgpu::BlendOperation::Min,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::CreateView;

    /// The blend of a pipeline key.
    fn key(blend: [u32; 3]) -> Blend {
        crate::d3d::blend_state(blend)
    }

    #[test]
    fn the_clamp_shader_is_valid_wgsl() {
        crate::assert_wgsl("scene clamp", &format!("{}{SHADER}", crate::request::store_wgsl()));
    }

    /// The producers of the Architect's grid check, and the pairs that cannot store more than 1
    /// (the brief's section 6). The table of the function, made on a grid of 5 values, is the
    /// table on a grid of 21 values, for each of the 11 x 11 pairs.
    #[test]
    fn the_producers_are_those_of_the_grid_check() {
        for src in 1..=11 {
            for dst in 1..=11 {
                let fine = [true, false]
                    .iter()
                    .any(|&colour| most_stored(factor_of(src), factor_of(dst), colour, 20) > 1.0 + 1e-6);
                assert_eq!(produces_above_1(key([1, src, dst])), fine, "src {src} dst {dst}");
                // Destination One adds the destination: a producer, unless the source term is 0
                // (Zero) or at most 1 - D (InvDestColor).
                if dst == 2 {
                    assert_eq!(fine, src != 1 && src != 10, "destination One: src {src}");
                }
            }
        }
        for [src, dst] in [
            [9, 3],
            [2, 6],
            [3, 6],
            [3, 7],
            [4, 6],
            [6, 6],
            [6, 9],
            [7, 6],
            [8, 10],
            [9, 5],
            [9, 6],
            [9, 7],
        ] {
            assert!(produces_above_1(key([1, src, dst])), "a producer: src {src} dst {dst}");
        }
        for [src, dst] in [
            [1, 3],
            [1, 4],
            [1, 6],
            [5, 6],
            [3, 4],
            [2, 4],
            [5, 4],
            [4, 4],
            [8, 4],
            [10, 1],
            [10, 4],
            [10, 6],
            [10, 10],
            [11, 6],
        ] {
            assert!(!produces_above_1(key([1, src, dst])), "not a producer: src {src} dst {dst}");
        }
        // No blend stores the source clamped.
        assert!(!produces_above_1(key([0, 2, 2])));
    }

    /// The readers that need no clamp: destination One with a source factor that reads no
    /// destination. Their result is the same with a clamped destination, for destinations up to
    /// 2; they are producers, but for Zero with One.
    #[test]
    fn a_reader_with_destination_one_needs_no_clamp() {
        let steps = 20;
        let value = |at: u32| at as f32 / steps as f32;
        for src in 1..=6 {
            let blend = [1, src, 2];
            assert!(reads_destination(key(blend)) && !needs_clamp(key(blend)), "src {src}");
            assert_eq!(produces_above_1(key(blend)), src != 1, "src {src}");
            let factor = factor_of(src);
            for s in (0..=steps).map(value) {
                for sa in (0..=steps).map(value) {
                    for d in (0..=2 * steps).map(value) {
                        let f = factor_value(factor, true, s, sa, d, 1.0);
                        let clamped = (f * s + d.min(1.0)).clamp(0.0, 1.0);
                        let stored = (f * s + d).clamp(0.0, 1.0);
                        assert_eq!(clamped, stored, "src {src}: s {s} sa {sa} d {d}");
                    }
                }
            }
        }
        // The readers of the destination through the source factor, and the alpha blend.
        for blend in [[1, 7, 2], [1, 9, 3], [1, 11, 2], [1, 5, 6], [1, 2, 6]] {
            assert!(needs_clamp(key(blend)), "{blend:?}");
        }
        // A replace reads nothing.
        assert!(!needs_clamp(key([1, 5, 1])));
    }

    /// The blends of the extension's draws, which no key gives (the Architect's addition of
    /// 2026-12-14 to the T4 ruling): an operation other than Add, or a factor that Direct3D 8 does
    /// not have, is a producer and a reader that needs the clamp; a component's own factors decide
    /// when the alpha differs from the colour.
    #[test]
    fn a_blend_of_another_form_is_judged_by_its_components() {
        use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O, BlendState as S};
        let component = |src_factor, dst_factor, operation| C {
            src_factor,
            dst_factor,
            operation,
        };
        let judge = |state: S| {
            (
                reads_destination(Some(state)),
                needs_clamp(Some(state)),
                produces_above_1(Some(state)),
            )
        };
        // Unknown forms: the safe side.
        for operation in [O::Subtract, O::ReverseSubtract, O::Min, O::Max] {
            let c = component(F::SrcAlpha, F::OneMinusSrcAlpha, operation);
            assert_eq!(judge(S { color: c, alpha: c }), (true, true, true), "{operation:?}");
        }
        let constant = component(F::Constant, F::Zero, O::Add);
        assert_eq!(
            judge(S {
                color: constant,
                alpha: constant
            }),
            (true, true, true),
            "a constant"
        );
        let alpha_subtract = S {
            color: component(F::One, F::Zero, O::Add),
            alpha: component(F::One, F::One, O::Subtract),
        };
        assert_eq!(judge(alpha_subtract), (true, true, true), "an alpha of another operation");
        // The smoke of the distant lights (wgpu's alpha blend: the alpha One with
        // OneMinusSrcAlpha): it reads, needs the clamp, and stores at most 1.
        assert_eq!(judge(S::ALPHA_BLENDING), (true, true, false), "the alpha blend");
        // The sea caustics: DestColor with SrcColor, the alpha a replace.
        let caustics = S {
            color: component(F::Dst, F::Src, O::Add),
            alpha: C::REPLACE,
        };
        assert_eq!(judge(caustics), (true, true, true), "the caustics");
        // An alpha that adds under a colour that blends: the alpha produces.
        let adds_alpha = S {
            color: component(F::SrcAlpha, F::OneMinusSrcAlpha, O::Add),
            alpha: component(F::One, F::One, O::Add),
        };
        assert_eq!(judge(adds_alpha), (true, true, true), "an alpha that adds");
        // A colour that adds, the alpha a replace: a producer that needs no clamp.
        let adds_colour = S {
            color: component(F::One, F::One, O::Add),
            alpha: C::REPLACE,
        };
        assert_eq!(judge(adds_colour), (true, false, true), "a colour that adds");
        // The colour in the exception (SrcAlpha with One), the alpha a reader outside it (One
        // with OneMinusSrcAlpha): the alpha decides, the clamp is needed (the Architect, brief
        // f6f01325).
        let reads_alpha = S {
            color: component(F::SrcAlpha, F::One, O::Add),
            alpha: component(F::One, F::OneMinusSrcAlpha, O::Add),
        };
        assert_eq!(judge(reads_alpha), (true, true, true), "an alpha that reads");
        // The key's blend: its two components are the same.
        assert_eq!(
            key([1, 2, 2]),
            Some(S {
                color: component(F::One, F::One, O::Add),
                alpha: component(F::One, F::One, O::Add)
            })
        );
        assert_eq!(key([0, 2, 2]), None);
    }

    /// The clamp on the GPU (the brief's section 6, the tests): a scene of 0.8 gets One with One of
    /// 0.5 (a stored 1.3), then SrcAlpha with OneMinusSrcAlpha of (0, alpha 0.5). With the clamp
    /// the result is 0.5; the null, the same draws without the clamp, gives 0.65, and so does a
    /// global tone mode, where the alpha blend keeps the light. Two One with One draws in a row
    /// get no clamp between them: 1.8 is stored, and the SDR function gives 1. A reader of the
    /// global list gets the clamp in both modes (the values in the test's comments).
    #[test]
    #[ignore = "needs a GPU"]
    fn the_clamp_gives_a_reader_a_destination_of_1() {
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        let depth_format = crate::data::DEPTH_FORMAT;
        let scene_format = wgpu::TextureFormat::Rgba16Float;
        // One draw over the whole target: a colour and a blend of Direct3D's factors.
        let draw_pipeline = |colour: [f32; 4], src: u32, dst: u32| {
            let source = format!(
                "@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {{
                    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
                    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
                }}
                @fragment fn fs() -> @location(0) vec4f {{ return vec4f({:?}, {:?}, {:?}, {:?}); }}",
                colour[0], colour[1], colour[2], colour[3]
            );
            let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("clamp test draw"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let component = wgpu::BlendComponent {
                src_factor: factor_of(src),
                dst_factor: factor_of(dst),
                operation: wgpu::BlendOperation::Add,
            };
            device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("clamp test draw"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: scene_format,
                        blend: Some(wgpu::BlendState {
                            color: component,
                            alpha: component,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let size = (4u32, 4u32);
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let texture = |format, usage| {
            device.counted_texture(&wgpu::TextureDescriptor {
                label: Some("clamp test target"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        // Runs the draws (`with_clamp`: through the clamp's rectangle; `global`: a global tone
        // mode; `on`: the clamp's switch, false with MGE_XE_GLOBAL_CLAMP=0) and returns the red of
        // a pixel, and the clamps.
        let run = |draws: &[([f32; 4], u32, u32)], with_clamp: bool, global: bool, on: bool| -> (f32, u64) {
            use wgpu::TextureUsages as U;
            let scene = texture(scene_format, U::RENDER_ATTACHMENT | U::COPY_SRC);
            let depth = texture(depth_format, U::RENDER_ATTACHMENT);
            let (scene_view, depth_view) = (
                scene.counted_view(&Default::default()),
                depth.counted_view(&Default::default()),
            );
            let mut clamp = SceneClamp::new(&device, scene_format, depth_format);
            clamp.global = global;
            clamp.on = on;
            let pipelines: Vec<_> = draws
                .iter()
                .map(|&(colour, src, dst)| draw_pipeline(colour, src, dst))
                .collect();
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clamp test"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &scene_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.8,
                                g: 0.8,
                                b: 0.8,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                for (&(_, src, dst), pipeline) in draws.iter().zip(&pipelines) {
                    if let Some(this_clamp) = clamp.before(key([1, src, dst]), [0, 0, size.0, size.1]) {
                        if with_clamp {
                            clamp.draw(&device, &mut pass, this_clamp, size, 1);
                        }
                    }
                    pass.set_pipeline(pipeline);
                    pass.draw(0..3, 0..1);
                }
            }
            let read = device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("clamp test read"),
                size: 256 * u64::from(size.1),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                scene.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(size.1),
                    },
                },
                extent,
            );
            queue.submit([encoder.finish()]);
            let slice = read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |result| result.expect("the map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            let bytes = slice.get_mapped_range().expect("the pixels");
            let red = half::f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
            drop(bytes);
            (red, clamp.end_frame().clamps)
        };
        let add = ([0.5, 0.5, 0.5, 0.0], 2, 2);
        let blend = ([0.0, 0.0, 0.0, 0.5], 5, 6);
        let near = |value: f32, want: f32| (value - want).abs() < 0.002;
        let (fixed, clamps) = run(&[add, blend], true, false, true);
        assert!(near(fixed, 0.5) && clamps == 1, "with the clamp: {fixed}, {clamps} clamps");
        let (null, _) = run(&[add, blend], false, false, true);
        assert!(near(null, 0.65), "the null, without the clamp: {null}");
        // A global tone mode: the alpha blend keeps the light, the reader sees 1.3.
        let (global, clamps) = run(&[add, blend], true, true, true);
        assert!(
            near(global, 0.65) && clamps == 0,
            "a global tone mode, the alpha blend: {global}, {clamps} clamps"
        );
        let (twice, clamps) = run(&[add, add], true, false, true);
        assert!(
            near(twice, 1.8) && clamps == 0,
            "two additive draws: {twice}, {clamps} clamps"
        );
        assert_eq!(twice.min(1.0), 1.0, "the SDR function's clamp");
        // A reader of the list in a global tone mode (the Architect's ruling of section 3, step
        // 7): InvDestColor with InvSrcColor of 0.25 over a stored 1.5 gives 0.25 x (1 - 1) + 1 x
        // 0.75 = 0.75 with the clamp. The null, without the clamp: 0.25 x (1 - 1.5) + 1.5 x 0.75
        // = 1.0; the switch MGE_XE_GLOBAL_CLAMP=0 gives the null too.
        let bright = ([0.7, 0.7, 0.7, 0.0], 2, 2);
        let inverse = ([0.25, 0.25, 0.25, 0.25], 10, 4);
        let (fixed, clamps) = run(&[bright, inverse], true, true, true);
        assert!(
            near(fixed, 0.75) && clamps == 1,
            "a global reader with the clamp: {fixed}, {clamps} clamps"
        );
        let (null, _) = run(&[bright, inverse], false, true, true);
        assert!(near(null, 1.0), "the null, a global reader without the clamp: {null}");
        let (off, clamps) = run(&[bright, inverse], true, true, false);
        assert!(near(off, 1.0) && clamps == 0, "the switch off: {off}, {clamps} clamps");
        // "mge" clamps the same reader too.
        let (mge, clamps) = run(&[bright, inverse], true, false, true);
        assert!(near(mge, 0.75) && clamps == 1, "\"mge\": {mge}, {clamps} clamps");
        // A reader of the destination's alpha only (Zero with DestAlpha: d x da) over a colour of
        // 1.5 and an alpha of 1.7 (verdict 1167 N2): a global tone mode clamps the alpha only and
        // gives 1.5 x 1 = 1.5; without the clamp 1.5 x 1.7 = 2.55; "mge" clamps all four channels
        // and gives 1 x 1 = 1.
        let bright_alpha = ([0.7, 0.7, 0.7, 0.7], 2, 2);
        let alpha_reader = ([0.0; 4], 1, 7);
        let (fixed, clamps) = run(&[bright_alpha, alpha_reader], true, true, true);
        assert!(
            near(fixed, 1.5) && clamps == 1,
            "a global reader of the alpha with the clamp: {fixed}, {clamps} clamps"
        );
        let (null, _) = run(&[bright_alpha, alpha_reader], false, true, true);
        assert!((null - 2.55).abs() < 0.01, "the null, a global reader of the alpha: {null}");
        let (mge, clamps) = run(&[bright_alpha, alpha_reader], true, false, true);
        assert!(
            near(mge, 1.0) && clamps == 1,
            "\"mge\", the reader of the alpha: {mge}, {clamps} clamps"
        );
    }

    /// The resolve of a pass with 4 samples (the tour pair 2-09): a scene of 0.8 gets One with One
    /// of 0.5 over the left half of its one pixel, 2 of the 4 samples (Direct3D's standard
    /// positions). The 8-bit store gave (1 + 1 + 0.8 + 0.8) / 4 = 0.9; the clamp before the
    /// resolve gives 0.9 too. The null, without it, averages 1.3 and 0.8: 1.05.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_resolve_averages_clamped_samples() {
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        let depth_format = crate::data::DEPTH_FORMAT;
        let scene_format = wgpu::TextureFormat::Rgba16Float;
        let samples = 4;
        let size = (1u32, 1u32);
        // One draw of 0.5 with One and One over the left half of the target: x < 0 in clip space.
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("resolve test draw"),
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
                    var corners = array(vec2f(-3.0, -1.0), vec2f(0.0, -1.0), vec2f(0.0, 3.0));
                    return vec4f(corners[index], 0.0, 1.0);
                }
                @fragment fn fs() -> @location(0) vec4f { return vec4f(0.5); }"
                    .into(),
            ),
        });
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let draw = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("resolve test draw"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: scene_format,
                    blend: Some(wgpu::BlendState { color: add, alpha: add }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let texture = |format, usage, sample_count| {
            device.counted_texture(&wgpu::TextureDescriptor {
                label: Some("resolve test target"),
                size: extent,
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        // Runs the draw (`with_clamp`: the clamp before the resolve) and returns the red of the
        // resolved pixel and the clamps.
        let run = |with_clamp: bool| -> (f32, u64) {
            use wgpu::TextureUsages as U;
            let scene = texture(scene_format, U::RENDER_ATTACHMENT, samples);
            let depth = texture(depth_format, U::RENDER_ATTACHMENT, samples);
            let resolved = texture(scene_format, U::RENDER_ATTACHMENT | U::COPY_SRC, 1);
            let (scene_view, depth_view, resolved_view) = (
                scene.counted_view(&Default::default()),
                depth.counted_view(&Default::default()),
                resolved.counted_view(&Default::default()),
            );
            let mut clamp = SceneClamp::new(&device, scene_format, depth_format);
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("resolve test"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &scene_view,
                        depth_slice: None,
                        resolve_target: Some(&resolved_view),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.8,
                                g: 0.8,
                                b: 0.8,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                assert_eq!(clamp.before(key([1, 2, 2]), [0, 0, size.0, size.1]), None);
                pass.set_pipeline(&draw);
                pass.draw(0..3, 0..1);
                if let Some(this_clamp) = clamp.before_resolve() {
                    if with_clamp {
                        clamp.draw(&device, &mut pass, this_clamp, size, samples);
                    }
                }
            }
            let read = device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("resolve test read"),
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                resolved.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(size.1),
                    },
                },
                extent,
            );
            queue.submit([encoder.finish()]);
            let slice = read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |result| result.expect("the map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            let bytes = slice.get_mapped_range().expect("the pixels");
            let red = half::f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
            drop(bytes);
            (red, clamp.end_frame().clamps)
        };
        let near = |value: f32, want: f32| (value - want).abs() < 0.002;
        let (fixed, clamps) = run(true);
        assert!(near(fixed, 0.9) && clamps == 1, "with the clamp: {fixed}, {clamps} clamps");
        let (null, _) = run(false);
        assert!(near(null, 1.05), "the null, without the clamp: {null}");
    }

    /// The readers of a global tone mode that need the clamp, and its channels, for all 11 x 11
    /// pairs of Direct3D 8's factors (the Architect's ruling of section 3, step 7; verdict 1167 N1
    /// and N2): a pair is on the list when a factor is InvDestColor (10), DestAlpha (7),
    /// InvDestAlpha (8) or SrcAlphaSat (11), or the destination factor is DestColor (9). The clamp
    /// writes all four channels when a factor is InvDestColor or the destination factor is
    /// DestColor, else the alpha only.
    #[test]
    fn the_readers_of_a_global_mode_are_those_of_the_ruling() {
        use wgpu::ColorWrites as W;
        let either = [7, 8, 10, 11];
        for src in 1..=11 {
            for dst in 1..=11 {
                let colour = src == 10 || dst == 10 || dst == 9;
                let alpha = either.contains(&src) || either.contains(&dst);
                let want = match (colour, alpha) {
                    (true, _) => Some(W::ALL),
                    (false, true) => Some(W::ALPHA),
                    (false, false) => None,
                };
                assert_eq!(global_clamp_channels(key([1, src, dst])), want, "src {src} dst {dst}");
            }
        }
        // The pairs of the count of T4 in "khronos_pbr_neutral": the list with its channels, and
        // those that keep their light (a weighted sum of the destination, DestColor as the source
        // factor).
        for [src, dst] in [[3, 7], [7, 6], [9, 7], [11, 6], [8, 4]] {
            assert_eq!(
                global_clamp_channels(key([1, src, dst])),
                Some(W::ALPHA),
                "alpha: src {src} dst {dst}"
            );
        }
        for [src, dst] in [[6, 9], [8, 10], [10, 1], [10, 4], [10, 6], [10, 10]] {
            assert_eq!(
                global_clamp_channels(key([1, src, dst])),
                Some(W::ALL),
                "all: src {src} dst {dst}"
            );
        }
        for [src, dst] in [[5, 6], [5, 2], [2, 2], [1, 3], [9, 2], [9, 3], [9, 5], [9, 6]] {
            assert_eq!(global_clamp_channels(key([1, src, dst])), None, "kept: src {src} dst {dst}");
        }
        // No blend, and a blend of another form (the safe side: all four channels).
        assert_eq!(global_clamp_channels(key([0, 10, 4])), None);
        let subtract = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Subtract,
        };
        assert_eq!(
            global_clamp_channels(Some(wgpu::BlendState {
                color: subtract,
                alpha: subtract
            })),
            Some(W::ALL)
        );
        // The caustics: DestColor with SrcColor, the alpha a replace. They keep their light.
        let caustics = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::Src,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        assert_eq!(global_clamp_channels(Some(caustics)), None);
    }

    /// In a global tone mode a reader of the list clamps its own box, every time; other blends
    /// clamp nothing and no rectangle is kept.
    #[test]
    fn a_global_reader_clamps_its_own_box() {
        let mut dirty = Dirty::default();
        // An additive draw and an alpha blend over it: no clamp, no rectangle.
        assert_eq!(dirty.before_global(key([1, 2, 2]), [0, 0, 10, 10]), None);
        assert_eq!(dirty.before_global(key([1, 5, 6]), [0, 0, 10, 10]), None);
        assert_eq!(dirty.rectangle, None);
        // A reader of the list: its own box, also with no producer before it.
        let own = |channels| {
            Some(Clamp {
                rectangle: [2, 3, 6, 8],
                channels,
            })
        };
        assert_eq!(
            dirty.before_global(key([1, 10, 4]), [2, 3, 6, 8]),
            own(wgpu::ColorWrites::ALL)
        );
        assert_eq!(
            dirty.before_global(key([1, 7, 6]), [2, 3, 6, 8]),
            own(wgpu::ColorWrites::ALPHA)
        );
        assert_eq!((dirty.clamps, dirty.clamped_pixels), (2, 40));
        assert_eq!(dirty.rectangle, None);
        // The end of a pass with samples clamps nothing: the resolve keeps the light.
        assert_eq!(dirty.before_resolve(), None);
    }

    /// The lazy rectangle: producers join it, a reader that meets it clamps it whole and empties
    /// it, a reader elsewhere and a reader of the exception clamp nothing.
    #[test]
    fn the_rectangle_clamps_once_before_a_reader_that_meets_it() {
        let mut dirty = Dirty::default();
        // Two additive draws: no clamp between them; the rectangle is their union.
        assert_eq!(dirty.before(key([1, 2, 2]), [0, 0, 10, 10]), None);
        assert_eq!(dirty.before(key([1, 5, 2]), [20, 20, 30, 30]), None);
        // An alpha blend elsewhere: no clamp.
        assert_eq!(dirty.before(key([1, 5, 6]), [40, 40, 50, 50]), None);
        // An alpha blend inside the union, not inside either box: the whole union.
        let all = |rectangle| {
            Some(Clamp {
                rectangle,
                channels: wgpu::ColorWrites::ALL,
            })
        };
        assert_eq!(dirty.before(key([1, 5, 6]), [12, 12, 14, 14]), all([0, 0, 30, 30]));
        assert_eq!((dirty.clamps, dirty.clamped_pixels), (1, 900));
        // The rectangle is empty now.
        assert_eq!(dirty.before(key([1, 5, 6]), [0, 0, 30, 30]), None);
        // A reader that is a producer too: the clamp first, then its own box.
        assert_eq!(dirty.before(key([1, 2, 2]), [0, 0, 4, 4]), None);
        assert_eq!(dirty.before(key([1, 2, 6]), [2, 2, 8, 8]), all([0, 0, 4, 4]));
        assert_eq!(dirty.rectangle, Some([2, 2, 8, 8]));
        // The end of a pass with samples: the rectangle clamps whole, once.
        assert_eq!(dirty.before_resolve(), all([2, 2, 8, 8]));
        assert_eq!((dirty.clamps, dirty.clamped_pixels), (3, 952));
        assert_eq!((dirty.resolve_clamps, dirty.resolve_pixels), (1, 36));
        assert_eq!(dirty.before_resolve(), None);
    }

    /// The blends that read the destination (the brief's T4 (a)): every destination factor but
    /// Zero, and the source factors of the destination.
    #[test]
    fn a_blend_reads_the_destination_by_its_factors() {
        // Off: no read, whatever the factors.
        assert!(!reads_destination(key([0, 5, 6])));
        // The alpha blend, the additive blends and the source factors of the destination.
        for blend in [
            [1, 5, 6],
            [1, 2, 2],
            [1, 5, 2],
            [1, 9, 1],
            [1, 10, 1],
            [1, 7, 1],
            [1, 8, 1],
            [1, 9, 3],
            [1, 11, 1],
        ] {
            assert!(reads_destination(key(blend)), "{blend:?}");
        }
        // A destination of Zero with a source that does not read it: a replace.
        for blend in [[1, 2, 1], [1, 5, 1], [1, 1, 1]] {
            assert!(!reads_destination(key(blend)), "{blend:?}");
        }
    }

    /// The identity view and a projection that keeps x and y and puts w = z: a sphere at z = 2
    /// of radius 0.5 covers x and y from -0.5/2.5 to 0.5/1.5 of the half target.
    #[test]
    fn the_pixel_box_holds_the_projected_sphere() {
        let identity: [f32; 16] = core::array::from_fn(|at| if at % 5 == 0 { 1.0 } else { 0.0 });
        let mut projection = [0.0f32; 16];
        projection[0] = 1.0;
        projection[5] = 1.0;
        projection[10] = 1.0;
        projection[11] = 1.0;
        let sphere = Sphere {
            centre: [0.0, 0.0, 2.0],
            radius: 0.5,
        };
        let whole = [0.0, 0.0, 100.0, 100.0];
        // NDC from -1/3 to 1/3: pixels 33.3 to 66.7, one wider on each side.
        assert_eq!(
            pixel_box(&sphere, &identity, &projection, whole, (100, 100)),
            Some([32, 32, 68, 68])
        );
        // Behind the camera: the whole target.
        let behind = Sphere {
            centre: [0.0, 0.0, 0.2],
            radius: 0.5,
        };
        assert_eq!(
            pixel_box(&behind, &identity, &projection, whole, (100, 100)),
            Some([0, 0, 100, 100])
        );
        // Off to the side: no box.
        let aside = Sphere {
            centre: [10.0, 0.0, 2.0],
            radius: 0.5,
        };
        assert_eq!(pixel_box(&aside, &identity, &projection, whole, (100, 100)), None);
        // A viewport of the right half of the target (the verdict 1126 C1): x from 50 + 50/3 to
        // 50 + 100/3, y as before.
        let right_half = [50.0, 0.0, 50.0, 100.0];
        assert_eq!(
            pixel_box(&sphere, &identity, &projection, right_half, (100, 100)),
            Some([65, 32, 85, 68])
        );
        assert_eq!(
            pixel_box(&behind, &identity, &projection, right_half, (100, 100)),
            Some([50, 0, 100, 100])
        );
    }
}
