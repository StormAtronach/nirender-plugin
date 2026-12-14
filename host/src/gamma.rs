//! The output pass: the scene (the back buffer, in the scene format) into the window's picture
//! (in the output format), through the gamma ramp of the device
//! (`IDirect3DDevice8::SetGammaRamp`). The engine sets the ramp from its gamma setting
//! (`NiDX8Application::SetGamma` 0x429C60: one ramp for red, green and blue). A Direct3D 8
//! device applies the ramp to what it shows. It is not in the back buffer, so a picture file
//! and a pixel read do not have it. Here the ramp is a look-up table of the pass. With no ramp,
//! or an identity ramp (gamma 1), the table is the identity, and the pass only changes the
//! format: the two formats can differ, so a copy cannot take its place.

use super::*;
use crate::objects::Create;

/// The pass's name in the census and the pass report.
pub(crate) const NAME: &str = "output pass";

/// The values of a ramp: red, green and blue, 256 each (a `D3DGAMMARAMP`).
pub(crate) const RAMP_VALUES: usize = 768;

/// The ramp of a `GAMMA_RAMP` record (768 little-endian u16), or [`None`] for a short record.
pub(crate) fn read_ramp(data: &[u8]) -> Option<Vec<u16>> {
    (data.len() >= RAMP_VALUES * 2).then(|| {
        data[..RAMP_VALUES * 2]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect()
    })
}

/// True when the ramp gives each 8-bit value back: the table changes no pixel of the window.
/// The engine's ramp for gamma 1 truncates `i / 255 * 65535`, so a value can be `i * 257 - 1`.
pub(crate) fn is_identity(ramp: &[u16]) -> bool {
    ramp.len() == RAMP_VALUES
        && ramp
            .iter()
            .enumerate()
            .all(|(at, &value)| ((value as u32 * 255 + 32767) / 65535) as usize == at % 256)
}

/// The ramp that changes no value: 256 steps from 0 to 1 for red, green and blue.
pub(crate) fn identity_ramp() -> Vec<f32> {
    (0..RAMP_VALUES).map(|at| (at % 256) as f32 / 255.0).collect()
}

/// The output pass: the back buffer through the look-up table into the picture of the window.
pub(crate) struct Gamma {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    /// The ramp as 768 floats from 0 to 1 (192 vectors of 4): the identity until the game sets a
    /// ramp that is not. After it, the blue noise of the dither study ([`table_bytes`]).
    table: wgpu::Buffer,
    /// The view of the back buffer and the group of the draw, kept while the back buffer stays
    /// the same. A cell: the callers hold the gamma pass as shared.
    kept: std::cell::RefCell<(gpu::KeptView, gpu::KeptGroup)>,
    /// The pipeline has the dither on ([`SDR_WGSL`]).
    dither: bool,
}

/// The dither of the SDR function: on, since the scene is a float scene (W766 commit 5, the
/// brief's section 2a). `MGE_XE_NO_DITHER=1` turns it off, for the tests T1, T3 and T8.
pub(crate) fn dither_on() -> bool {
    !crate::switches::switches().no_dither
}

/// The SDR function of the output pass and of the scaled draw (`window_pass`), as WGSL, with the
/// ramp at binding 1 of group 0 (W766, the brief's section 2a). The order: the scene value, the
/// ramp of the device as a continuous function, the dither (the override constant `dither_on`),
/// then the rounding to the levels of the target ([`sdr_levels`]) and the store.
/// - The ramp is linear between its 256 entries. A value within 1/16 of a level of an entry takes
///   the entry: an f16 scene keeps v/255 within 0.0623 of a level of v (half of its step of 2^-11
///   near 1, times 255), so each 8-bit value gives its own entry, as the look-up of Direct3D does.
/// - The dither's noise is the R2 sequence of the pixel (Roberts 2018), fract(0.7548776662 x +
///   0.5698402910 y), the same in every frame, so that a replay of a capture stays exact. It
///   replaced W660's interleaved gradient noise (Jimenez 2014) after the W766 dither study: 2
///   band channels of 84 on the T8 (b) lines against 9 (the brief's entry of 19:25).
///   From 1 to L - 1 levels of the target (L = 1 / [`dither_step`]) the noise is remapped to a
///   triangular distribution (TPDF) on (-1, 1) levels (Gjoel, GDC 2016): it moves the pixels at
///   every value, so a gradient that crosses a level makes no flat run (W766 T8 (b), the
///   Architect's ruling in the brief f8ba15af). Below 1 level and above L - 1 it is uniform, less
///   than half a level each way: a TPDF there would move a black of 0 to level 1 on 12.5 % of
///   the pixels. Both have the mean 0 and keep the value in 0..1. Alpha keeps its value.
/// - The dither study of W766 (the Architect's plan md5 99d3c092) keeps its forms A0 to A5 behind
///   the test switch `MGE_XE_DITHER` (the override constant `dither_form`, [`DITHER_FORMS`]) and
///   moves the noise's pixel coordinates by `MGE_XE_DITHER_SHIFT` (`dither_shift_x` and `_y`).
///   With both unset the form is A4, the dither above ([`DITHER_DEFAULT`]); A0 is the dither of
///   9888e07. W766's commit 9 removes the switches and the other forms.
pub(crate) const SDR_WGSL: &str = "
struct SdrTable {
    ramp: array<vec4f, 192>,
    // Peters' 64 x 64 blue noise (CC0, third_party/blue_noise_peters): a texel in each u32,
    // r g b a from the low byte.
    blue: array<vec4u, 1024>,
}
@group(0) @binding(1) var<uniform> table: SdrTable;
override dither_on: bool = false;
override levels: f32 = 0.0;
override dither_step: f32 = 0.0;
override dither_form: u32 = 4u;
override dither_shift_x: f32 = 0.0;
override dither_shift_y: f32 = 0.0;
var<private> BAYER: array<u32, 16> = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
fn ramp_entry(channel: u32, at: u32) -> f32 {
    let index = channel * 256u + at;
    return table.ramp[index / 4u][index % 4u];
}
fn interleaved_gradient(p: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715))));
}
// The noise u in [0, 1) of the form at the pixel `p` (the shifted whole-number coordinates) for
// `channel`: A0 and A1 (with a step of 5.588238 for each channel) interleaved gradient noise;
// A2 and A3 (a texture channel for each channel) the blue noise, (texel + 0.5) / 256; A4 R2.
fn dither_noise(p: vec2f, channel: u32) -> f32 {
    switch dither_form {
        case 1u: {
            return interleaved_gradient(p + vec2f(5.588238 * f32(channel)));
        }
        case 2u, 3u: {
            let shift = select(0u, 8u * channel, dither_form == 3u);
            let at = (u32(p.y) % 64u) * 64u + u32(p.x) % 64u;
            let texel = (table.blue[at / 4u][at % 4u] >> shift) & 255u;
            return (f32(texel) + 0.5) / 256.0;
        }
        case 4u: {
            return fract(0.7548776662 * p.x + 0.5698402910 * p.y);
        }
        default: {
            return interleaved_gradient(p);
        }
    }
}
fn ramp_of(channel: u32, value: f32) -> f32 {
    let x = clamp(value, 0.0, 1.0) * 255.0;
    let nearest = round(x);
    if abs(x - nearest) <= 0.0625 {
        return ramp_entry(channel, u32(nearest));
    }
    let low = u32(floor(x));
    return mix(ramp_entry(channel, low), ramp_entry(channel, low + 1u), x - f32(low));
}
fn mge_xe_dither(color: vec4f, position: vec4f) -> vec4f {
    if dither_step <= 0.0 {
        return color;
    }
    let p = floor(position.xy) + vec2f(dither_shift_x, dither_shift_y);
    if dither_form == 5u {
        // A5: the ordered 4 x 4 Bayer cell, one level wide at every value.
        let cell = (u32(p.y) % 4u) * 4u + u32(p.x) % 4u;
        let ordered = (f32(BAYER[cell]) + 0.5) / 16.0 - 0.5;
        return vec4f(color.rgb + vec3f(ordered * dither_step), color.a);
    }
    let first = dither_noise(p, 0u);
    var noise = vec3f(first);
    if dither_form == 1u || dither_form == 3u {
        noise = vec3f(first, dither_noise(p, 1u), dither_noise(p, 2u));
    }
    let uniform = (noise - 0.5) * 0.99;
    let r = 2.0 * noise - 1.0;
    let triangular = sign(r) * (1.0 - sqrt(1.0 - abs(r)));
    let x = color.rgb / dither_step;
    let inner = (x >= vec3f(1.0)) & (x <= vec3f(1.0 / dither_step - 1.0));
    let offset = select(uniform, triangular, inner);
    return vec4f(color.rgb + offset * dither_step, color.a);
}
fn sdr_rounded(colour: vec4f) -> vec4f {
    if levels <= 0.0 {
        return colour;
    }
    let rounded = floor(clamp(colour.rgb, vec3f(0.0), vec3f(1.0)) * levels + 0.5) / levels;
    return vec4f(rounded, colour.a);
}
fn sdr(colour: vec4f, position: vec4f) -> vec4f {
    var toned = vec4f(ramp_of(0u, colour.r), ramp_of(1u, colour.g), ramp_of(2u, colour.b), colour.a);
    if dither_on {
        toned = mge_xe_dither(toned, position);
    }
    return sdr_rounded(toned);
}
";

/// The levels that the SDR function rounds to for a target of `format`: 255 for an 8-bit unorm
/// target, 1023 for a 10-bit one (the window can take Rgb10a2Unorm when the surface offers no
/// Bgra8Unorm, `request::window_format`), 0 (no rounding) for the others.
/// - The store of a float into a unorm target may miss the nearest level by up to 0.6 of
///   a level's step (the Direct3D 11 rule of the conversion). This GPU stored the values 0.502 to
///   0.545 above a level as that level (T3 (a), 24 of 256 values of the gamma 0.5 ramp), and
///   moved exact values with the dither down by one level on 2.7 % of the pixels (T3 (b)). A
///   value that the shader rounds to k/255 is exact, so the store keeps it.
/// - An sRGB target encodes the value after the shader, so the shader cannot round there.
pub(crate) fn sdr_levels(format: wgpu::TextureFormat) -> f64 {
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm => 255.0,
        wgpu::TextureFormat::Rgb10a2Unorm => 1023.0,
        _ => 0.0,
    }
}

/// The step of a level of the dither for a target of `format` (the triangular form moves a value
/// by less than one step, the uniform form at the ends by less than half a step): one level of the
/// rounding ([`sdr_levels`]), 1/255 for an 8-bit sRGB target, and 0 (no dither) for a float
/// target, which keeps the value as it is.
pub(crate) fn dither_step(format: wgpu::TextureFormat) -> f64 {
    let levels = sdr_levels(format);
    if levels > 0.0 {
        1.0 / levels
    } else if matches!(
        format,
        wgpu::TextureFormat::Rgba8UnormSrgb | wgpu::TextureFormat::Bgra8UnormSrgb
    ) {
        1.0 / 255.0
    } else {
        0.0
    }
}

/// The forms of the dither study (`MGE_XE_DITHER`), in the order of `dither_form` of
/// [`SDR_WGSL`]: A0 the dither of 9888e07, A1 A0 with a noise for each channel, A2 the blue
/// noise, A3 the blue noise with a channel for each channel, A4 R2, A5 the 4 x 4 Bayer cell.
pub(crate) const DITHER_FORMS: [&str; 6] = ["A0", "A1", "A2", "A3", "A4", "A5"];

/// The form of the dither with `MGE_XE_DITHER` unset: A4, R2, the winner of the W766 dither study
/// (the brief's entry of 19:25).
pub(crate) const DITHER_DEFAULT: u32 = 4;

/// The pipeline constants of a module with [`SDR_WGSL`], for a target of `format`: also the
/// form and the shift of the dither study (`MGE_XE_DITHER`, `MGE_XE_DITHER_SHIFT`).
pub(crate) fn sdr_constants(dither: bool, format: wgpu::TextureFormat) -> [(&'static str, f64); 6] {
    let switches = crate::switches::switches();
    [
        ("dither_on", f64::from(u8::from(dither))),
        ("levels", sdr_levels(format)),
        ("dither_step", dither_step(format)),
        ("dither_form", f64::from(switches.dither_form)),
        ("dither_shift_x", f64::from(switches.dither_shift[0])),
        ("dither_shift_y", f64::from(switches.dither_shift[1])),
    ]
}

/// Peters' 64 x 64 blue noise as raw bytes (third_party/blue_noise_peters/README.md): r g b a for
/// each texel. The table of the pass holds it after the ramp.
const BLUE_NOISE: &[u8; 16384] = include_bytes!("../../third_party/blue_noise_peters/LDR_RGBA_0.bin");

/// The bytes of the table of the pass: the identity ramp, then the blue noise.
fn table_bytes() -> Vec<u8> {
    let mut bytes = floats_of(&identity_ramp());
    bytes.extend_from_slice(BLUE_NOISE);
    bytes
}

/// The output pass: a triangle over the whole target, from the index of the vertex, and the SDR
/// function of each pixel of the scene.
fn shader() -> String {
    format!(
        "
struct Quad {{ @builtin(position) position: vec4f }}
@vertex fn vs(@builtin(vertex_index) index: u32) -> Quad {{
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return Quad(vec4f(x, y, 0.0, 1.0));
}}
@group(0) @binding(0) var picture: texture_2d<f32>;
{SDR_WGSL}
@fragment fn fs(in: Quad) -> @location(0) vec4f {{
    return sdr(textureLoad(picture, vec2i(in.position.xy), 0), in.position);
}}
"
    )
}

impl Gamma {
    /// The pass into targets of `output_format`, with the dither on or off ([`dither_on`]).
    pub(crate) fn new(device: &wgpu::Device, output_format: wgpu::TextureFormat, dither: bool) -> Gamma {
        let layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("output pass"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("output pass"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let pipeline_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("output pass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let _long = crate::LongStep::begin();
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("output pass"),
            layout: Some(&pipeline_layout),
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
                    constants: &sdr_constants(dither, output_format),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: output_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let table = device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("output pass"),
            contents: &table_bytes(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Gamma {
            layout,
            pipeline,
            table,
            kept: Default::default(),
            dither,
        }
    }

    /// The table of the ramp, for the scaled draw of `window_pass`.
    pub(crate) fn table(&self) -> &wgpu::Buffer {
        &self.table
    }

    /// The pass has the dither on: the scaled draw of `window_pass` takes the same.
    pub(crate) fn dither(&self) -> bool {
        self.dither
    }

    /// Writes the ramp into the table, or the identity for [`None`] (the game's ramp went back
    /// to the identity). The write lands before the command buffers of the next submit.
    pub(crate) fn set(&self, queue: &wgpu::Queue, ramp: Option<&[u16]>) {
        let values = match ramp {
            Some(ramp) => ramp.iter().take(RAMP_VALUES).map(|&value| value as f32 / 65535.0).collect(),
            None => identity_ramp(),
        };
        queue.write_buffer(&self.table, 0, &floats_of(&values));
    }

    /// Draws `source` (the back buffer) through the table into `target` (the picture of the
    /// window, with its view `target_view`): the part that the two have; black outside it.
    pub(crate) fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::Texture,
        target_view: &wgpu::TextureView,
    ) {
        let mut kept = self.kept.borrow_mut();
        let (source_view, kept_group) = &mut *kept;
        let source_view = source_view.get(source);
        let group = kept_group.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("output pass"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.table.as_entire_binding(),
                    },
                ],
            },
        );
        crate::gpu::note_other_pass(NAME);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("output pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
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
        pass.set_scissor_rect(0, 0, source.width().min(target.width()), source.height().min(target.height()));
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The 8-bit point (W766, the brief's section 2a): the scene through the SDR function with the
/// identity table, into a texture of the texture format. Every read of the scene's pixels (the
/// game's reads of the back buffer, the pictures of a replay, the shots) reads this texture, so
/// that it gets the bytes of the window without the game's ramp.
pub(crate) struct EightBitPoint {
    pass: Gamma,
    format: wgpu::TextureFormat,
    /// The texture of the last scene's size and its view.
    kept: std::cell::RefCell<Option<(wgpu::Texture, wgpu::TextureView)>>,
}

impl EightBitPoint {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> EightBitPoint {
        EightBitPoint {
            pass: Gamma::new(device, format, dither_on()),
            format,
            kept: Default::default(),
        }
    }

    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Draws `scene` into the point's texture in `encoder`, and gives that texture, of the
    /// scene's size, to copy from.
    pub(crate) fn through(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::Texture,
    ) -> wgpu::Texture {
        let mut kept = self.kept.borrow_mut();
        let size = (scene.width(), scene.height());
        if kept
            .as_ref()
            .is_none_or(|(texture, _)| (texture.width(), texture.height()) != size)
        {
            let texture = crate::picture::target_texture(
                device,
                size.0,
                size.1,
                self.format,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            );
            let view = crate::objects::CreateView::counted_view(&texture, &Default::default());
            *kept = Some((texture, view));
        }
        let (texture, view) = kept.as_ref().expect("a texture, kept or made above");
        self.pass.draw(device, encoder, scene, texture, view);
        texture.clone()
    }
}

/// The bytes of the table's floats.
fn floats_of(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::CreateView;

    #[test]
    fn the_gamma_shader_is_valid_wgsl() {
        crate::assert_wgsl("output pass", &shader());
    }

    /// The ramp of `NiDX8Application::SetGamma` for a gamma setting.
    fn engine_ramp(gamma: f32) -> Vec<u16> {
        let exponent = if gamma < 1.0 { gamma * 0.99 + 0.01 } else { gamma * 5.0 - 4.0 };
        let one: Vec<u16> = (0..256)
            .map(|i| ((i as f64 * 0.0039215689).powf(1.0 / exponent as f64) * 65535.0) as u16)
            .collect();
        one.iter().chain(&one).chain(&one).copied().collect()
    }

    #[test]
    fn the_engine_ramp_of_gamma_1_is_the_identity() {
        assert!(is_identity(&engine_ramp(1.0)));
        let exact: Vec<u16> = (0..RAMP_VALUES).map(|at| (at % 256) as u16 * 257).collect();
        assert!(is_identity(&exact));
    }

    #[test]
    fn other_gamma_settings_are_not_the_identity() {
        for gamma in [0.0, 0.5, 0.9, 1.1, 1.5, 2.0] {
            assert!(!is_identity(&engine_ramp(gamma)), "gamma {gamma}");
        }
        assert!(!is_identity(&[0; 10]));
    }

    #[test]
    fn the_identity_ramp_changes_no_value() {
        let ramp = identity_ramp();
        assert_eq!(ramp.len(), RAMP_VALUES);
        assert_eq!((ramp[0], ramp[255], ramp[256], ramp[767]), (0.0, 1.0, 0.0, 1.0));
    }

    #[test]
    fn the_sdr_function_rounds_to_the_levels_of_a_unorm_target_only() {
        use wgpu::TextureFormat::*;
        assert_eq!(sdr_levels(Rgba8Unorm), 255.0);
        assert_eq!(sdr_levels(Bgra8Unorm), 255.0);
        assert_eq!(sdr_levels(Rgb10a2Unorm), 1023.0);
        for format in [Rgba8UnormSrgb, Bgra8UnormSrgb, Rgba16Float] {
            assert_eq!(sdr_levels(format), 0.0, "{format:?}");
        }
        assert_eq!(
            sdr_constants(true, Bgra8Unorm),
            [
                ("dither_on", 1.0),
                ("levels", 255.0),
                ("dither_step", 1.0 / 255.0),
                ("dither_form", f64::from(DITHER_DEFAULT)),
                ("dither_shift_x", 0.0),
                ("dither_shift_y", 0.0)
            ]
        );
    }

    #[test]
    fn the_dither_moves_a_value_by_less_than_one_level_of_the_target_and_not_a_float_target() {
        use wgpu::TextureFormat::*;
        assert_eq!(dither_step(Rgba8Unorm), 1.0 / 255.0);
        assert_eq!(dither_step(Rgb10a2Unorm), 1.0 / 1023.0);
        assert_eq!(dither_step(Bgra8UnormSrgb), 1.0 / 255.0);
        assert_eq!(dither_step(Rgba16Float), 0.0);
        for format in [Rgba8Unorm, Bgra8Unorm, Rgb10a2Unorm] {
            assert_eq!(dither_step(format) * sdr_levels(format), 1.0, "{format:?}");
        }
        // The two forms of the shader on the noise values 0 to 1: the triangular one within
        // (-1, 1] levels, the uniform one within half a level; the means about 0. The shape of
        // the triangular one: P(|t| < a) = 1 - (1 - a)^2, so 0.75 below a half and 0.4375 below a
        // quarter (a uniform remap on (-1, 1) would give 0.5 and 0.25).
        let steps = 4096;
        let (mut triangular_sum, mut uniform_sum) = (0.0f64, 0.0f64);
        let (mut below_half, mut below_quarter) = (0u32, 0u32);
        for at in 0..steps {
            let noise = (f64::from(at) + 0.5) / f64::from(steps);
            let r = 2.0 * noise - 1.0;
            let triangular = r.signum() * (1.0 - (1.0 - r.abs()).sqrt());
            let uniform = (noise - 0.5) * 0.99;
            assert!(triangular.abs() < 1.0 && uniform.abs() < 0.5, "noise {noise}");
            triangular_sum += triangular;
            uniform_sum += uniform;
            below_half += u32::from(triangular.abs() < 0.5);
            below_quarter += u32::from(triangular.abs() < 0.25);
        }
        let share = |count: u32| f64::from(count) / f64::from(steps);
        assert!((share(below_half) - 0.75).abs() < 0.01, "|t| < 0.5: {}", share(below_half));
        assert!(
            (share(below_quarter) - 0.4375).abs() < 0.01,
            "|t| < 0.25: {}",
            share(below_quarter)
        );
        assert!((triangular_sum / f64::from(steps)).abs() < 1e-9 && (uniform_sum / f64::from(steps)).abs() < 1e-9);
        assert!(
            SDR_WGSL.contains("sign(r) * (1.0 - sqrt(1.0 - abs(r)))"),
            "the shader's remap"
        );
    }

    #[test]
    fn a_record_gives_the_768_values_in_order() {
        let bytes: Vec<u8> = (0..RAMP_VALUES as u16).flat_map(|value| (value * 3).to_le_bytes()).collect();
        let ramp = read_ramp(&bytes).unwrap();
        assert_eq!(ramp.len(), RAMP_VALUES);
        assert_eq!((ramp[0], ramp[1], ramp[767]), (0, 3, 767 * 3));
        assert!(read_ramp(&bytes[..1535]).is_none());
    }

    /// A GPU device for the tests of the pass.
    fn test_device() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device")
    }

    /// The f16 of `level / 255`: the value of an 8-bit level in the float scene.
    fn scene_value(level: u32) -> half::f16 {
        half::f16::from_f32(level as f32 / 255.0)
    }

    /// A texture of `size` and `format` for a test of the pass.
    fn test_texture(
        device: &wgpu::Device,
        label: &str,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        device.counted_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// Submits `encoder` with a copy of `texture` (Rgba8Unorm or Rgb10a2Unorm) at its end, and
    /// gives the levels of its pixels row by row.
    fn read_levels(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Vec<[u32; 4]> {
        let (width, height) = (texture.width(), texture.height());
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("output read"),
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            texture.size(),
        );
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
        let bytes = readback.slice(..).get_mapped_range().expect("the readback").to_vec();
        let ten_bits = texture.format() == wgpu::TextureFormat::Rgb10a2Unorm;
        bytes
            .chunks_exact(row as usize)
            .flat_map(|line| line[..(width * 4) as usize].as_chunks::<4>().0.iter().copied())
            .map(|pixel| {
                if ten_bits {
                    let word = u32::from_le_bytes(pixel);
                    [word & 0x3ff, (word >> 10) & 0x3ff, (word >> 20) & 0x3ff, word >> 30]
                } else {
                    pixel.map(u32::from)
                }
            })
            .collect()
    }

    /// Draws `scene` (Rgba16Float) through the pass with `ramp` (or the identity) and `dither`
    /// into a target of `format` (Rgba8Unorm or Rgb10a2Unorm), and gives the levels of its pixels
    /// row by row.
    fn through_pass(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &wgpu::Texture,
        ramp: Option<&[u16]>,
        dither: bool,
        format: wgpu::TextureFormat,
    ) -> Vec<[u32; 4]> {
        let output = test_texture(
            device,
            "output",
            (scene.width(), scene.height()),
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let pass = Gamma::new(device, format, dither);
        pass.set(queue, ramp);
        let output_view = output.counted_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        pass.draw(device, &mut encoder, scene, &output, &output_view);
        read_levels(device, queue, encoder, &output)
    }

    /// Draws a scene of `size` in Rgba16Float, with `texel` at each pixel (red, green, blue,
    /// alpha), through the pass with `ramp` (or the identity) and `dither`, into a target of
    /// `format` (Rgba8Unorm or Rgb10a2Unorm), and gives the levels of its pixels row by row.
    fn draw_scene(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        texel: impl Fn(u32, u32) -> [half::f16; 4],
        ramp: Option<&[u16]>,
        dither: bool,
        format: wgpu::TextureFormat,
    ) -> Vec<[u32; 4]> {
        let (width, height) = size;
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let scene = test_texture(
            device,
            "scene",
            size,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let texels: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| texel(x, y))
            .flat_map(half::f16::to_le_bytes)
            .collect();
        queue.write_texture(
            scene.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 8),
                rows_per_image: Some(height),
            },
            extent,
        );
        through_pass(device, queue, &scene, ramp, dither, format)
    }

    /// T3 (a) of W766, with the dither off: each value v/255 of an Rgba16Float scene comes out of
    /// the pass as the ramp's entry v, in each channel: the identity ramp gives v back, and the
    /// engine's ramps give their entries as an 8-bit look-up does. 131 of the 256 values are a
    /// little under v in f16 (v/255 * 255 < v), which the null part asserts first.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_output_pass_gives_each_8_bit_value_its_entry_from_a_float_scene() {
        let under = (0..256).filter(|&v| scene_value(v).to_f32() * 255.0 < v as f32).count();
        assert!(under > 0, "no value under v in f16: the test would not show the case");
        let (device, queue) = test_device();
        // Texel v: red and green v/255, blue (255 - v)/255, alpha 1.
        let levels = |v: u32| [v, v, 255 - v, 255];
        let texel = |x: u32, _| levels(x).map(scene_value);
        for (name, ramp) in [
            ("identity", None),
            ("gamma 0.5", Some(engine_ramp(0.5))),
            ("gamma 1.5", Some(engine_ramp(1.5))),
        ] {
            let pixels = draw_scene(
                &device,
                &queue,
                (256, 1),
                texel,
                ramp.as_deref(),
                false,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            let wanted = |v: u32| -> [u32; 4] {
                let entry = |channel: usize, level: u32| match ramp.as_deref() {
                    Some(ramp) => (f32::from(ramp[channel * 256 + level as usize]) / 65535.0 * 255.0).round() as u32,
                    None => level,
                };
                let [r, g, b, a] = levels(v);
                [entry(0, r), entry(1, g), entry(2, b), a]
            };
            let wrong: Vec<String> = (0..256u32)
                .filter(|&v| pixels[v as usize] != wanted(v))
                .map(|v| format!("{v}: {:?}, wanted {:?}", pixels[v as usize], wanted(v)))
                .collect();
            assert!(
                wrong.is_empty(),
                "{name}: {} of 256 values not given their entry: {wrong:?}",
                wrong.len()
            );
        }
    }

    /// The 256 values in blocks of 64 x 64 pixels, 16 blocks in a row: the block of value v
    /// starts at (v % 16 * 64, v / 16 * 64).
    const BLOCK: u32 = 64;
    const BLOCKS_A_ROW: u32 = 16;

    fn block_value(x: u32, y: u32) -> u32 {
        y / BLOCK * BLOCKS_A_ROW + x / BLOCK
    }

    /// T3 (b) of W766, with the dither on (the lasting test), into an 8-bit and a 10-bit target:
    /// each pixel of an exact level v after the ramp comes out as v - 1, v or v + 1, and each pixel
    /// of a value between levels as a level within 1.5 levels of it (the triangular dither, brief
    /// f8ba15af), the mean of its 64 x 64 block is that value within 0.05 of a level,
    /// and the pattern is the same at each run. The identity ramp. The first scene has the 256
    /// values v/255; the second puts each value 3/8 of a level of the target above v/255.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_dither_keeps_each_8_bit_value_within_a_level_and_its_mean() {
        let (device, queue) = test_device();
        let side = BLOCK * BLOCKS_A_ROW;
        for (format, levels) in [
            (wgpu::TextureFormat::Rgba8Unorm, 255.0f64),
            (wgpu::TextureFormat::Rgb10a2Unorm, 1023.0),
        ] {
            let opaque = if levels > 255.0 { 3 } else { 255 };
            for offset in [0.0f64, 0.375] {
                let value_of = |x: u32, y: u32| half::f16::from_f64(f64::from(block_value(x, y)) / 255.0 + offset / levels);
                // The value after the identity ramp, in levels of the target: an 8-bit entry
                // within 1/16 of its level, else the value itself.
                let wanted_of = |x: u32, y: u32| {
                    let level = (f64::from(value_of(x, y).to_f32()) * 255.0).min(255.0);
                    let toned = if (level - level.round()).abs() <= 0.0625 {
                        level.round()
                    } else {
                        level
                    };
                    toned / 255.0 * levels
                };
                let texel = |x: u32, y: u32| {
                    let v = value_of(x, y);
                    [v, v, v, half::f16::ONE]
                };
                let pixels = draw_scene(&device, &queue, (side, side), texel, None, true, format);
                // The sums of the blocks for red, green and blue: the forms A1 and A3 of the dither
                // study have a noise of their own in each channel.
                let mut sums = vec![[0u64; 3]; 256];
                let mut moved = 0usize;
                let mut wrong = Vec::new();
                for (at, pixel) in pixels.iter().enumerate() {
                    let (x, y) = (at as u32 % side, at as u32 / side);
                    let wanted = wanted_of(x, y);
                    let exact = (wanted - wanted.round()).abs() < 1e-6;
                    let far = |c: u32| {
                        let off = (f64::from(c) - wanted).abs();
                        if exact {
                            off > 1.0 + 1e-6
                        } else {
                            off >= 1.5 - 1e-6
                        }
                    };
                    if pixel[..3].iter().any(|&c| far(c)) || pixel[3] != opaque {
                        wrong.push(format!("({x}, {y}) of {wanted:.3}: {pixel:?}"));
                    }
                    moved += usize::from(f64::from(pixel[0]) != wanted.round());
                    for (sum, &c) in sums[block_value(x, y) as usize].iter_mut().zip(&pixel[..3]) {
                        *sum += u64::from(c);
                    }
                }
                let what = format!("{format:?}, offset {offset}");
                assert!(
                    wrong.is_empty(),
                    "{what}: {} pixels past the bound (1 level at an exact level, else 1.5): {:?}",
                    wrong.len(),
                    &wrong[..wrong.len().min(8)]
                );
                let count = f64::from(BLOCK * BLOCK);
                let sums = &sums;
                let far: Vec<String> = (0..256u32)
                    .flat_map(|v| {
                        let wanted = wanted_of(v % BLOCKS_A_ROW * BLOCK, v / BLOCKS_A_ROW * BLOCK);
                        (0..3).map(move |c| (v, c, sums[v as usize][c] as f64 / count - wanted))
                    })
                    .filter(|(_, _, off)| off.abs() > 0.05)
                    .map(|(v, c, off)| format!("{v} {}: {off:+.3}", ["r", "g", "b"][c]))
                    .collect();
                println!(
                    "{what}: the dither moved {moved} of {} pixels off the nearest level",
                    pixels.len()
                );
                assert!(far.is_empty(), "{what}: block means more than 0.05 of a level away: {far:?}");
                let again = draw_scene(&device, &queue, (side, side), texel, None, true, format);
                assert!(pixels == again, "{what}: the pattern differs between two runs");
            }
        }
    }

    /// The ramp of T8 (a): 1024 pixels in a row, 8 rows (the dither differs from row to row).
    const RAMP_SIZE: (u32, u32) = (1024, 8);

    /// The value of the ramp at the centre of pixel `x`: 0.10 to 0.14 over the row.
    fn ramp_value(x: u32) -> f64 {
        0.10 + 0.04 * (f64::from(x) + 0.5) / f64::from(RAMP_SIZE.0)
    }

    /// The draw of the ramp into the scene, through the store of "mge" as a scene draw:
    /// `layer_scale` and `layer_alpha` give the colour and the alpha of one layer.
    const RAMP_DRAW: &str = "
override layer_scale: f32 = 1.0;
override layer_alpha: f32 = 1.0;
struct Quad { @builtin(position) position: vec4f }
@vertex fn vs(@builtin(vertex_index) index: u32) -> Quad {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return Quad(vec4f(x, y, 0.0, 1.0));
}
@fragment fn fs(in: Quad) -> @location(0) vec4f {
    let value = 0.10 + 0.04 * in.position.x / 1024.0;
    return mge_xe_store(vec4f(vec3f(value * layer_scale), layer_alpha));
}
";

    /// Draws the ramp into `target` (cleared to black) in `layers` draws: 1 draw with alpha 1, or
    /// 8 draws with alpha 1/8 blended over each other (as fog layers), each with the colour
    /// v / (1 - (7/8)^8) so that the 8 layers give v. Gives the encoder of the draws.
    fn draw_ramp(device: &wgpu::Device, target: &wgpu::Texture, layers: u32) -> wgpu::CommandEncoder {
        let source = format!("{RAMP_DRAW}{}", crate::request::store_wgsl());
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ramp"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let (scale, alpha, blend) = if layers == 1 {
            (1.0, 1.0, None)
        } else {
            let alpha = 1.0 / f64::from(layers);
            let cover = 1.0 - (1.0 - alpha).powi(layers as i32);
            (1.0 / cover, alpha, Some(wgpu::BlendState::ALPHA_BLENDING))
        };
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ramp"),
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
                    constants: &[("layer_scale", scale), ("layer_alpha", alpha)],
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: target.format(),
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let view = target.counted_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ramp"),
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
            for _ in 0..layers {
                pass.draw(0..3, 0..1);
            }
        }
        encoder
    }

    /// The measures of banding of T8 along one row, in levels: the brief's (section 3, T8) and
    /// the longest band.
    #[derive(Clone, Copy, Debug, Default)]
    struct Banding {
        /// The count of distinct levels.
        distinct: usize,
        /// The longest flat run: pixels of one level in a row.
        longest_run: usize,
        /// The longest flat run under which the true ramp moves by more than half a level: a run
        /// that the eye can see as a band. A shorter run of a level near which the true value
        /// stays is the right picture of that value.
        longest_band: usize,
        /// After the average over 9 pixels: the largest step between two neighbours.
        average_step: f64,
        /// After the average over 9 pixels: the largest distance from the true ramp.
        average_distance: f64,
        /// The largest distance of a pixel from the true ramp.
        distance: f64,
    }

    impl Banding {
        /// The measures of `levels` against `truth` (the true ramp, in levels).
        fn of(levels: &[u32], truth: &[f64]) -> Banding {
            let mut banding = Banding {
                distinct: levels.iter().collect::<std::collections::BTreeSet<_>>().len(),
                ..Default::default()
            };
            let mut start = 0;
            for end in 1..=levels.len() {
                if end == levels.len() || levels[end] != levels[start] {
                    let length = end - start;
                    banding.longest_run = banding.longest_run.max(length);
                    if (truth[end - 1] - truth[start]).abs() > 0.5 {
                        banding.longest_band = banding.longest_band.max(length);
                    }
                    start = end;
                }
            }
            let averages: Vec<f64> = levels
                .windows(9)
                .map(|window| window.iter().map(|&level| f64::from(level)).sum::<f64>() / 9.0)
                .collect();
            banding.average_step = averages.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f64::max);
            banding.average_distance = averages
                .iter()
                .enumerate()
                .map(|(at, average)| (average - truth[at + 4]).abs())
                .fold(0.0, f64::max);
            banding.distance = levels
                .iter()
                .zip(truth)
                .map(|(&level, truth)| (f64::from(level) - truth).abs())
                .fold(0.0, f64::max);
            banding
        }

        /// The worst of each measure over the rows of `pixels` (red), against `truth`.
        fn worst(pixels: &[[u32; 4]], truth: &[f64]) -> Banding {
            let width = truth.len();
            pixels
                .chunks_exact(width)
                .map(|row| Banding::of(&row.iter().map(|pixel| pixel[0]).collect::<Vec<_>>(), truth))
                .fold(Banding::default(), |worst, row| Banding {
                    distinct: worst.distinct.max(row.distinct),
                    longest_run: worst.longest_run.max(row.longest_run),
                    longest_band: worst.longest_band.max(row.longest_band),
                    average_step: worst.average_step.max(row.average_step),
                    average_distance: worst.average_distance.max(row.average_distance),
                    distance: worst.distance.max(row.distance),
                })
        }
    }

    /// The ramp's value `value` through `ramp` as a continuous function (linear between its
    /// entries, with no snap), in 8-bit levels: the true ramp of T8 with a ramp of the game.
    fn smooth_ramp(ramp: &[u16], value: f64) -> f64 {
        let x = value.clamp(0.0, 1.0) * 255.0;
        let low = (x.floor() as usize).min(254);
        let entry = |at: usize| f64::from(ramp[at]) / 65535.0 * 255.0;
        entry(low) + (entry(low + 1) - entry(low)) * (x - low as f64)
    }

    /// T8 (a) of W766: banding of a dark ramp (0.10 to 0.14 over 1024 pixels, about 10 levels),
    /// drawn in 1 draw and in 8 draws of alpha 1/8. Arm A draws into an 8-bit target, as the old
    /// build stores the scene; arm B draws into Rgba16Float, then the SDR function with the dither
    /// off; arm C the same with the dither on. With the identity ramp, and once with the ramp of
    /// gamma 0.5 (the Architect's note 1: does the snap of 1/16 level leave steps; arm A then takes
    /// the ramp's entry of its 8-bit level, as the device's look-up does). The rules, identity
    /// ramp (the brief's section 6): C has no band and its 9-pixel average is within 0.6 level of
    /// the true ramp for R2 (A4) and the blue noise forms (A2, A3), 0.5 for the others; B's largest
    /// distance after the average is not more than A's in the 8-draw
    /// form. The null part: B has a band longer than 16 pixels, so the measure can show one.
    #[test]
    #[ignore = "needs a GPU"]
    fn t8_a_dark_ramp_has_no_band_through_the_float_scene_and_the_dither() {
        let (device, queue) = test_device();
        let (width, _) = RAMP_SIZE;
        let eight_bit = wgpu::TextureFormat::Rgba8Unorm;
        let gamma = engine_ramp(0.5);
        for (ramp_name, ramp) in [("identity", None), ("gamma 0.5", Some(gamma.as_slice()))] {
            let truth: Vec<f64> = (0..width)
                .map(|x| match ramp {
                    Some(ramp) => smooth_ramp(ramp, ramp_value(x)),
                    None => ramp_value(x) * 255.0,
                })
                .collect();
            for layers in [1, 8] {
                let target = test_texture(
                    &device,
                    "arm A",
                    RAMP_SIZE,
                    eight_bit,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                );
                let mut a = read_levels(&device, &queue, draw_ramp(&device, &target, layers), &target);
                if let Some(ramp) = ramp {
                    for pixel in &mut a {
                        pixel[0] = (f64::from(ramp[pixel[0] as usize]) / 65535.0 * 255.0).round() as u32;
                    }
                }
                let scene = test_texture(
                    &device,
                    "scene",
                    RAMP_SIZE,
                    wgpu::TextureFormat::Rgba16Float,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                queue.submit([draw_ramp(&device, &scene, layers).finish()]);
                let b = through_pass(&device, &queue, &scene, ramp, false, eight_bit);
                let c = through_pass(&device, &queue, &scene, ramp, true, eight_bit);
                let [a, b, c] = [&a, &b, &c].map(|pixels| Banding::worst(pixels, &truth));
                for (arm, banding) in [("A", a), ("B", b), ("C", c)] {
                    println!(
                        "T8 (a) {ramp_name}, {layers} draw(s), arm {arm}: {} levels, longest run {}, longest band {}, \
                         9-pixel average: step {:.3}, distance {:.3}; largest distance {:.3}",
                        banding.distinct,
                        banding.longest_run,
                        banding.longest_band,
                        banding.average_step,
                        banding.average_distance,
                        banding.distance
                    );
                }
                if ramp.is_some() {
                    continue;
                }
                let what = format!("{layers} draw(s)");
                assert!(b.longest_band > 16, "{what}: no band in B, the measure would not show one");
                assert!(c.longest_band == 0, "{what}: C has a band of {} pixels", c.longest_band);
                // R2 (A4) and the blue noise (A2, A3) have a bound of 0.6 level: a row of their
                // 2-D pattern moves a 1-D 9-pixel average more than interleaved gradient noise
                // (A4 0.494, A2 and A3 0.525 at 8 draws). The brief's section 6: 17:52 for A2
                // and A3, 19:26 for A4 (set after the study's numbers; a guard against
                // regressions, which move the average by far more than 0.1).
                let average_bound = if matches!(crate::switches::switches().dither_form, 2..=4) {
                    0.6
                } else {
                    0.5
                };
                assert!(
                    c.average_distance <= average_bound,
                    "{what}: C's 9-pixel average is {:.3} levels from the true ramp (bound {average_bound})",
                    c.average_distance
                );
                if layers == 8 {
                    assert!(
                        b.average_distance <= a.average_distance,
                        "{what}: B is {:.3} levels from the true ramp, A {:.3}",
                        b.average_distance,
                        a.average_distance
                    );
                }
            }
        }
    }
}
