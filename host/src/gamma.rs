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
    /// ramp that is not.
    table: wgpu::Buffer,
    /// The view of the back buffer and the group of the draw, kept while the back buffer stays
    /// the same. A cell: the callers hold the gamma pass as shared.
    kept: std::cell::RefCell<(gpu::KeptView, gpu::KeptGroup)>,
    /// The pipeline has the dither on ([`SDR_WGSL`]).
    dither: bool,
}

/// The dither of the SDR function: off until the scene is a float scene (W766 commit 5, the
/// brief's section 2a), so that the gate of the 8-bit scene stays exactly equal. Without the
/// rounding of [`sdr_levels`], the store moved exact 8-bit values with the dither by one level on
/// a few pixels (W660's GPU test: 174 of 4096; T3 (b): 27924 of 1048576).
pub(crate) fn dither_on() -> bool {
    false
}

/// The SDR function of the output pass and of the scaled draw (`window_pass`), as WGSL, with the
/// ramp at binding 1 of group 0 (W766, the brief's section 2a). The order: the scene value, the
/// ramp of the device as a continuous function, the dither (the override constant `dither_on`),
/// then the rounding to the levels of the target ([`sdr_levels`]) and the store.
/// - The ramp is linear between its 256 entries. A value within 1/16 of a level of an entry takes
///   the entry: an f16 scene keeps v/255 within 0.0623 of a level of v (half of its step of 2^-11
///   near 1, times 255), so each 8-bit value gives its own entry, as the look-up of Direct3D does.
/// - The dither is W660's (moved from render-link's post chain): interleaved gradient noise of the
///   pixel (Jimenez 2014), less than half a level of the target each way ([`dither_step`]), the
///   same in every frame, so that a replay of a capture stays exact. Alpha keeps its value.
pub(crate) const SDR_WGSL: &str = "
@group(0) @binding(1) var<uniform> ramp: array<vec4f, 192>;
override dither_on: bool = false;
override levels: f32 = 0.0;
override dither_step: f32 = 0.0;
fn ramp_entry(channel: u32, at: u32) -> f32 {
    let index = channel * 256u + at;
    return ramp[index / 4u][index % 4u];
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
    let noise = fract(52.9829189 * fract(dot(floor(position.xy), vec2f(0.06711056, 0.00583715))));
    return vec4f(color.rgb + (noise - 0.5) * 0.99 * dither_step, color.a);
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

/// The step of a level that the dither moves a value by for a target of `format`, before its
/// factor of 0.99 (the brief's section 2a: less than half a level each way): one level of the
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

/// The pipeline constants of a module with [`SDR_WGSL`], for a target of `format`.
pub(crate) fn sdr_constants(dither: bool, format: wgpu::TextureFormat) -> [(&'static str, f64); 3] {
    [
        ("dither_on", f64::from(u8::from(dither))),
        ("levels", sdr_levels(format)),
        ("dither_step", dither_step(format)),
    ]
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
            contents: &floats_of(&identity_ramp()),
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
            [("dither_on", 1.0), ("levels", 255.0), ("dither_step", 1.0 / 255.0)]
        );
    }

    #[test]
    fn the_dither_moves_less_than_half_a_level_of_the_target_and_not_a_float_target() {
        use wgpu::TextureFormat::*;
        assert_eq!(dither_step(Rgba8Unorm), 1.0 / 255.0);
        assert_eq!(dither_step(Rgb10a2Unorm), 1.0 / 1023.0);
        assert_eq!(dither_step(Bgra8UnormSrgb), 1.0 / 255.0);
        assert_eq!(dither_step(Rgba16Float), 0.0);
        for format in [Rgba8Unorm, Bgra8Unorm, Rgb10a2Unorm] {
            assert!(0.99 * dither_step(format) * sdr_levels(format) / 2.0 < 0.5, "{format:?}");
        }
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
        let texture = |label, format, usage| {
            device.counted_texture(&wgpu::TextureDescriptor {
                label: Some(label),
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
        let scene = texture(
            "scene",
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let output = texture(
            "output",
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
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
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.counted_buffer(&wgpu::BufferDescriptor {
            label: Some("output read"),
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let pass = Gamma::new(device, format, dither);
        pass.set(queue, ramp);
        let output_view = output.counted_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        pass.draw(device, &mut encoder, &scene, &output, &output_view);
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
        let bytes = readback.slice(..).get_mapped_range().expect("the readback").to_vec();
        let ten_bits = format == wgpu::TextureFormat::Rgb10a2Unorm;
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
    /// each pixel comes out as one of the two levels next to the value after the ramp (an exact
    /// level as that level), the mean of its 64 x 64 block is that value within 0.05 of a level,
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
                let mut sums = vec![0u64; 256];
                let mut moved = 0usize;
                let mut wrong = Vec::new();
                for (at, pixel) in pixels.iter().enumerate() {
                    let (x, y) = (at as u32 % side, at as u32 / side);
                    let wanted = wanted_of(x, y);
                    let far = |c: u32| (f64::from(c) - wanted).abs() >= 1.0 - 1e-6;
                    if pixel[..3].iter().any(|&c| far(c)) || pixel[3] != opaque {
                        wrong.push(format!("({x}, {y}) of {wanted:.3}: {pixel:?}"));
                    }
                    moved += usize::from(f64::from(pixel[0]) != wanted.round());
                    sums[block_value(x, y) as usize] += u64::from(pixel[0]);
                }
                let what = format!("{format:?}, offset {offset}");
                assert!(
                    wrong.is_empty(),
                    "{what}: {} pixels a level or more away: {:?}",
                    wrong.len(),
                    &wrong[..wrong.len().min(8)]
                );
                let count = f64::from(BLOCK * BLOCK);
                let far: Vec<String> = (0..256u32)
                    .map(|v| {
                        let wanted = wanted_of(v % BLOCKS_A_ROW * BLOCK, v / BLOCKS_A_ROW * BLOCK);
                        (v, sums[v as usize] as f64 / count - wanted)
                    })
                    .filter(|(_, off)| off.abs() > 0.05)
                    .map(|(v, off)| format!("{v}: {off:+.3}"))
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
}
