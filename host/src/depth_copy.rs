//! The copy of the depth of the frame into a texture with one sample, for the readers of the depth
//! (the post-processing, the water, the blend): a draw that writes the nearest sample of each
//! pixel, as the depth resolve of DXVK that the Direct3D 9 path of MGE XE calls
//! (`ResolveDepthMinV1`, `VK_RESOLVE_MODE_MIN_BIT`).
//!
//! It is a draw with one sample too, and not a texture copy: a copy of a `Depth32FloatStencil8`
//! of 1920 x 1080 took 0.7 ms on a GeForce RTX 4070 Laptop, the draw of four samples 0.1 ms, and
//! a frame makes five or six of them. The draw leaves the stencil of the copy cleared. No reader
//! takes the stencil.

use super::*;
use crate::objects::Create;

pub(crate) struct DepthCopy {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    /// The group of the copy: a copy of the same view takes it again.
    group: gpu::KeptGroup,
}

const ONE_SAMPLE: &str = "
@group(0) @binding(0) var source: texture_depth_2d;
@fragment fn fs(in: Quad) -> @builtin(frag_depth) f32 {
    return textureLoad(source, vec2i(in.position.xy), 0);
}
";

const MORE_SAMPLES: &str = "
@group(0) @binding(0) var samples: texture_depth_multisampled_2d;
@fragment fn fs(in: Quad) -> @builtin(frag_depth) f32 {
    let at = vec2i(in.position.xy);
    var nearest = textureLoad(samples, at, 0);
    let count = i32(textureNumSamples(samples));
    for (var s = 1; s < count; s++) {
        nearest = depth_nearer(nearest, textureLoad(samples, at, s));
    }
    return nearest;
}
";

/// The full text of the copy from a depth with `samples` samples.
fn source(samples: u32) -> String {
    let fragment = if samples > 1 { MORE_SAMPLES } else { ONE_SAMPLE };
    format!("{}{}{fragment}", multisample::VERTEX, depth::wgsl())
}

impl DepthCopy {
    /// The copy from a depth of `depth_format` with `samples` samples for each pixel.
    pub(crate) fn new(device: &wgpu::Device, depth_format: wgpu::TextureFormat, samples: u32) -> DepthCopy {
        let layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("depth copy"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: samples > 1,
                },
                count: None,
            }],
        });
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("depth copy"),
            source: wgpu::ShaderSource::Wgsl(source(samples).into()),
        });
        let pipeline_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("depth copy"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let _long = crate::LongStep::begin();
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("depth copy"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        DepthCopy {
            layout,
            pipeline,
            group: gpu::KeptGroup::default(),
        }
    }

    /// Writes the nearest sample of each pixel of `source` (a view of the depth of the frame, its
    /// depth aspect only) into `target` (a depth texture with one sample).
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) {
        let group = self.group.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("depth copy"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                }],
            },
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth copy"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: target,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(depth::clear(1.0)),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_are_valid_wgsl() {
        for samples in [1, 4] {
            crate::assert_wgsl("depth copy", &source(samples));
        }
    }

    /// The copy has the depth of each pixel, to the bit: the one sample, or the nearest of four.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_copy_has_the_nearest_sample_of_each_pixel() {
        const SIZE: u32 = 64;
        const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;
        let adapter =
            pollster::block_on(wgpu::Instance::default().request_adapter(&Default::default())).expect("an adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::DEPTH32FLOAT_STENCIL8,
            ..Default::default()
        }))
        .map(crate::queue::Queue::pair)
        .expect("a device");
        for samples in [1u32, 4] {
            // Each pixel and each sample has a depth of its own, in 1/32768, which f32 holds exactly.
            let text = format!(
                "{}@fragment fn fs(in: Quad, @builtin(sample_index) s: u32) -> @builtin(frag_depth) f32 {{
                    let at = vec2u(in.position.xy);
                    return f32((at.y * {SIZE}u + at.x) * 4u + s) / 32768.0;
                }}",
                multisample::VERTEX
            );
            let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("depth copy test"),
                source: wgpu::ShaderSource::Wgsl(text.into()),
            });
            let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("depth copy test"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: FORMAT,
                    depth_write_enabled: Some(true),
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
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            });
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let from = DepthTarget::new(multisampled_texture(&device, SIZE, SIZE, FORMAT, usage, samples));
            let usage = usage | wgpu::TextureUsages::COPY_SRC;
            let to = DepthTarget::new(target_texture(&device, SIZE, SIZE, FORMAT, usage));
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("depth copy test"),
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &from.whole,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.5),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0),
                            store: wgpu::StoreOp::Store,
                        }),
                    }),
                    ..Default::default()
                });
                pass.set_pipeline(&pipeline);
                pass.draw(0..3, 0..1);
            }
            DepthCopy::new(&device, FORMAT, samples).draw(&device, &mut encoder, &from.depth, &to.whole);
            let read = device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some("depth copy test"),
                size: u64::from(SIZE * SIZE * 4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    aspect: wgpu::TextureAspect::DepthOnly,
                    ..to.texture.as_image_copy()
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(SIZE * 4),
                        rows_per_image: Some(SIZE),
                    },
                },
                to.texture.size(),
            );
            queue.submit([encoder.finish()]);
            read.slice(..)
                .map_async(wgpu::MapMode::Read, |mapped| mapped.expect("the map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the poll");
            let bytes = read.slice(..).get_mapped_range().expect("the range").to_vec();
            let depths: &[f32] = bytemuck::cast_slice(&bytes);
            let nearest = if depth::reversed() { samples - 1 } else { 0 };
            for (at, &found) in (0u32..).zip(depths) {
                let wanted = (at * 4 + nearest) as f32 / 32768.0;
                assert_eq!(found, wanted, "{samples} samples, pixel {at}");
            }
        }
    }
}
