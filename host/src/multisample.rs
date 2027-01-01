//! The targets of the frame with more than one sample for each pixel ([`ExtensionSettings::samples`]).
//! The pass of the game draws into a multisampled colour target and a multisampled depth
//! target; the colour resolves into the back buffer at the end of each pass (the
//! `resolve_target` of the pass, the average of the samples). The readers of the depth get a copy
//! with one sample from `depth_copy.rs`. This file has the pass that wgpu does not do by itself:
//! the load of the back buffer into the multisampled colour target, after the extension wrote the
//! back buffer outside the pass (its post-processing): the draws after it (the interface of the
//! game) go into the multisampled target again.

use super::*;
use crate::objects::Create;

/// The load's name in the pass report.
pub(crate) const COLOUR_LOAD: &str = "colour load";

pub(crate) struct Multisample {
    color_layout: wgpu::BindGroupLayout,
    color_pipeline: wgpu::RenderPipeline,
    /// The group of the colour load: a load of the same back buffer takes it again.
    color_group: gpu::KeptGroup,
}

/// A triangle over the whole target, from the index of the vertex.
pub(crate) const VERTEX: &str = "
struct Quad { @builtin(position) position: vec4f }
@vertex fn vs(@builtin(vertex_index) index: u32) -> Quad {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return Quad(vec4f(x, y, 0.0, 1.0));
}
";

/// The load writes the scene, so its colour goes through the store of "mge" (W766).
const COLOR_SHADER: &str = "
@group(0) @binding(0) var picture: texture_2d<f32>;
@fragment fn fs(in: Quad) -> @location(0) vec4f {
    return mge_xe_store(textureLoad(picture, vec2i(in.position.xy), 0));
}
";

/// The full text of the colour load, with the store.
fn color_source() -> String {
    format!("{VERTEX}{COLOR_SHADER}{}", crate::request::store_wgsl())
}

impl Multisample {
    pub(crate) fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, samples: u32) -> Multisample {
        let _long = crate::LongStep::begin();
        let color_layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("colour load"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let color_module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("colour load"),
            source: wgpu::ShaderSource::Wgsl(color_source().into()),
        });
        let color_pipeline_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("colour load"),
            bind_group_layouts: &[Some(&color_layout)],
            immediate_size: 0,
        });
        let color_pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("colour load"),
            layout: Some(&color_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &color_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &color_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Multisample {
            color_layout,
            color_pipeline,
            color_group: gpu::KeptGroup::default(),
        }
    }

    /// Writes the picture of `source` (one sample) into every sample of `target` (the
    /// multisampled colour target).
    pub(crate) fn load_color(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) {
        let group = self.color_group.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("colour load"),
                layout: &self.color_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                }],
            },
        );
        crate::gpu::note_other_pass(COLOUR_LOAD);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("colour load"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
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
        pass.set_pipeline(&self.color_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colour_load_is_valid_wgsl() {
        crate::assert_wgsl("colour load", &color_source());
        crate::assert_entry_returns_through_the_store("colour load", &color_source(), "fs");
    }
}
