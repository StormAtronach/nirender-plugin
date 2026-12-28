//! Soft particles: a quad of a particle system fades where it comes near the solid surface behind
//! it, so that no straight edge shows where the quad cuts the ground or a wall.
//!
//! The draws that fade are the blended particles of the world in the queue of the engine's sorted
//! draws ([`fade_of`], [`crate::SOFT_BIT`]). The depth that they read is a copy of the frame's depth
//! before the sorted draws ([`crate::player::Player::draw_retained_sorted`]): the solid things of the
//! game, with no particle and no glass in it. With several samples, the copy has the nearest one.
//!
//! The fade is in `soft_particle` of `shader.wgsl`. Its distance is a part of the half size of each
//! particle, so that a spark and a cloud of smoke both keep their shape. The size comes from the
//! quad itself: its texture coordinates go from 0 to 1 (`particle_quads.rs`).

/// What the fade changes in the colour of a pixel, by the blend of the draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
pub(crate) enum Fade {
    /// The alpha: the blend takes the colour times the alpha.
    Alpha = 1,
    /// The colour and the alpha: the blend adds the colour as it is.
    Colour = 2,
    /// The colour goes to white: the blend multiplies the picture by it.
    ToWhite = 3,
}

/// The fade of a blend of a pipeline key (on, the source factor, the destination factor, as
/// Direct3D's values), or [`None`] for a blend that no fade fits: such a particle draws as before.
pub(crate) fn fade_of(blend: [u32; 3]) -> Option<Fade> {
    const ZERO: u32 = 1;
    const ONE: u32 = 2;
    const SRC_COLOR: u32 = 3;
    const INV_SRC_COLOR: u32 = 4;
    const SRC_ALPHA: u32 = 5;
    const INV_SRC_ALPHA: u32 = 6;
    const DST_COLOR: u32 = 9;
    if blend[0] == 0 {
        return None;
    }
    match (blend[1], blend[2]) {
        (SRC_ALPHA, ONE | INV_SRC_ALPHA) => Some(Fade::Alpha),
        (ONE, ONE | INV_SRC_ALPHA | INV_SRC_COLOR) | (DST_COLOR, ONE) => Some(Fade::Colour),
        (ZERO, SRC_COLOR) | (DST_COLOR, ZERO) => Some(Fade::ToWhite),
        _ => None,
    }
}

/// The `land` words of the record of a soft particle, the first three as the bits of an f32: the two
/// depth terms of the draw's projection as the GPU has it, the distance of the fade for a particle
/// at the distance 1 whose coordinate goes one step for each pixel, and the fade. `part` is the part
/// of the half size; `width_part` is 1 / the width of the viewport.
pub(crate) fn record_words(part: f32, fade: Fade, projection: &[f32; 16], width_part: f32) -> [i32; 4] {
    // Half of the size: a pixel is 2 / (width * projection[0]) wide at the distance 1.
    let reach = part * width_part / projection[0].abs().max(1e-9);
    let [a, b, reach] = [projection[10], projection[14], reach].map(|value| value.to_bits() as i32);
    [a, b, reach, fade as i32]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each blend that Morrowind's particles use has the fade that leaves the picture as it is at 0:
    /// source times its factor plus picture times its factor gives the picture.
    #[test]
    fn a_full_fade_leaves_the_picture() {
        let factor = |value: u32, source: [f32; 4], picture: f32| match value {
            1 => 0.0,
            2 => 1.0,
            3 => source[0],
            4 => 1.0 - source[0],
            5 => source[3],
            6 => 1.0 - source[3],
            7 => 1.0,
            8 => 0.0,
            9 => picture,
            10 => 1.0 - picture,
            _ => panic!("no factor {value}"),
        };
        let mut faded = 0;
        for source_factor in 1..=10 {
            for picture_factor in 1..=10 {
                let Some(fade) = fade_of([1, source_factor, picture_factor]) else {
                    continue;
                };
                faded += 1;
                let source = match fade {
                    Fade::Alpha => [0.7, 0.7, 0.7, 0.0],
                    Fade::Colour => [0.0; 4],
                    Fade::ToWhite => [1.0; 4],
                };
                let picture = 0.4;
                let result =
                    source[0] * factor(source_factor, source, picture) + picture * factor(picture_factor, source, picture);
                assert!(
                    (result - picture).abs() < 1e-6,
                    "blend {source_factor} {picture_factor}: {result}"
                );
            }
        }
        assert_eq!(faded, 8);
        assert_eq!(fade_of([0, 5, 6]), None);
    }

    /// The reach that the shader makes from the words is the part of the half size: a particle of the
    /// size 40 at the distance 500, in a view 1920 wide, has a coordinate that goes 1 / (its pixels
    /// across) for one pixel.
    #[test]
    fn the_words_give_the_part_of_the_half_size() {
        let mut projection = [0.0; 16];
        (projection[0], projection[10], projection[14]) = (1.3, 0.25, -7.0);
        let [a, b, reach, fade] = record_words(0.7, Fade::Colour, &projection, 1.0 / 1920.0);
        assert_eq!((f32::from_bits(a as u32), f32::from_bits(b as u32), fade), (0.25, -7.0, 2));
        let (size, own) = (40.0, 500.0);
        let pixels_across = size / own * 1.3 * 1920.0 / 2.0;
        let step = 1.0 / pixels_across;
        let reach = f32::from_bits(reach as u32) * own / step;
        assert!((reach - 0.7 * size / 2.0).abs() < 1e-3, "{reach}");
    }

    /// The fade of `shader.wgsl` as it is, with the plain and the reversed depth: 0 at the contact,
    /// one half at half the distance, 1 from the distance on, 1 with nothing behind the particle and
    /// with a surface in front of it; and what each fade does to a colour. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored soft_particle_gpu --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn soft_particle_gpu_the_fade_has_its_values_in_both_depth_conventions() {
        use crate::objects::Create;
        let shader = include_str!("shader.wgsl");
        let (begin, end) = ("// SOFT PARTICLE BEGIN", "// SOFT PARTICLE END");
        let functions = &shader[shader.find(begin).unwrap()..shader.find(end).unwrap()];
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        // The projection of a view from 1 to 10000 units; the particle is at 500, the fade is 20 long.
        let a = 10000.0f32 / 9999.0;
        let text_of = |reversed: bool| {
            let constant = |on: bool| format!("const DEPTH_REVERSED: bool = {on};");
            let depth = crate::depth::wgsl()
                .replace(&constant(false), &constant(reversed))
                .replace(&constant(true), &constant(reversed));
            assert_eq!(depth.matches(&constant(reversed)).count(), 1);
            let (terms, empty) = if reversed { ([1.0 - a, a], 0.0) } else { ([a, -a], 1.0) };
            format!(
                "{depth}{functions}
@group(0) @binding(0) var<storage, read_write> out: array<vec4f, 9>;
@compute @workgroup_size(1) fn cs() {{
    let terms = vec2f({:?}, {:?});
    let surfaces = array<f32, 5>(500.0, 510.0, 520.0, 900.0, 490.0);
    for (var i = 0u; i < 5u; i++) {{
        out[i] = vec4f(soft_part(depth_at_distance(surfaces[i], terms), terms, 500.0, 20.0));
    }}
    out[5] = vec4f(soft_part({empty:?}, terms, 500.0, 20.0));
    for (var fade = 1; fade < 4; fade++) {{
        out[5 + fade] = soft_color(vec4f(0.5, 0.25, 0.0, 0.5), 0.5, fade);
    }}
}}
",
                terms[0], terms[1]
            )
        };
        for reversed in [false, true] {
            let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("soft particle test"),
                source: wgpu::ShaderSource::Wgsl(text_of(reversed).into()),
            });
            let pipeline = device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("soft particle test"),
                layout: None,
                module: &module,
                entry_point: Some("cs"),
                compilation_options: Default::default(),
                cache: None,
            });
            let buffer = |usage| {
                device.counted_buffer(&wgpu::BufferDescriptor {
                    label: Some("soft particle test"),
                    size: 9 * 16,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
            let read = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
            let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("soft particle test"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: out.as_entire_binding(),
                }],
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&out, 0, &read, 0, 9 * 16);
            queue.submit([encoder.finish()]);
            read.slice(..)
                .map_async(wgpu::MapMode::Read, |mapped| mapped.expect("the map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the poll");
            let bytes = read.slice(..).get_mapped_range().expect("the range").to_vec();
            let values: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
            // The contact, half of the distance, the distance, far behind, in front, nothing there.
            for (at, wanted) in [0.0, 0.5, 1.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
                let got = values[at][0];
                assert!(
                    (got - wanted).abs() < 0.01,
                    "reversed {reversed}, case {at}: {got}, not {wanted}"
                );
            }
            assert_eq!(values[6], [0.5, 0.25, 0.0, 0.25]);
            assert_eq!(values[7], [0.25, 0.125, 0.0, 0.25]);
            assert_eq!(values[8], [0.75, 0.625, 0.5, 0.75]);
        }
    }
}
