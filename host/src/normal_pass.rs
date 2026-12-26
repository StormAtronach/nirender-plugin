//! The normals of the world for the post shaders of an extension ([`crate::FrameParameters::normals`]):
//! the solid draws of the table's main view again, before the post chain, into a texture and a depth
//! of their own. A frame that does not ask for them has no such pass and makes no texture.
//!
//! A pixel has the normal of the model at that place, as the vertices give it (smooth over the faces),
//! and the distance along the view axis of that place. The reader compares the distance with the depth
//! of the picture: the pass has no blends, no grass, no first-person draws, and nothing that the
//! extension draws (the distant land, the water), so there another surface can be in front.

use super::*;
use crate::objects::CreateView;
use crate::picture::{target_texture, DepthTarget};
use crate::stamps::StampKind;

/// The name of the pass, for its GPU time and the pass report.
pub(crate) const NAME: &str = "the normals of the world";

/// The normal in xyz and the distance in w.
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The targets of the pass, kept between the frames.
pub(crate) struct NormalTargets {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    depth: DepthTarget,
}

impl NormalTargets {
    fn new(device: &wgpu::Device, (width, height): (u32, u32), depth_format: wgpu::TextureFormat) -> NormalTargets {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let texture = target_texture(device, width, height, FORMAT, usage);
        NormalTargets {
            view: texture.counted_view(&Default::default()),
            texture,
            depth: DepthTarget::new(target_texture(device, width, height, depth_format, usage)),
        }
    }
}

impl Player {
    /// Draws the normals of the main view of the picture, when the extension asked for them. The pass of
    /// the game must be closed.
    pub(crate) fn draw_normals(&mut self, size: (u32, u32)) -> Option<wgpu::TextureView> {
        if !self.parameters.as_ref().is_some_and(|p| p.normals) {
            self.normal_targets = None;
            return None;
        }
        pass_report::on_request(&[NAME]);
        let drawn = self.draw_normals_or_skip(size);
        pass_report::note_result(NAME, drawn)
    }

    fn draw_normals_or_skip(&mut self, size: (u32, u32)) -> Result<wgpu::TextureView, pass_report::Skip> {
        let main_view = self.main_view.ok_or("no main view of the table in this picture")?;
        if !self.renderer.has_part_pipelines() {
            return Err("the stage shaders are off");
        }
        let encoder = self.encoder.as_mut().ok_or("no encoder (no frame in progress)")?;
        let targets = match self.normal_targets.take() {
            Some(kept) if (kept.texture.width(), kept.texture.height()) == size => kept,
            _ => NormalTargets::new(&self.renderer.device, size, self.renderer.depth_format),
        };
        let at = self.renderer.stamps.begin(encoder, NAME, StampKind::Part);
        let mut pass = Some(
            encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(NAME),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &targets.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &targets.depth.whole,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(depth::clear(1.0)),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0),
                            store: wgpu::StoreOp::Discard,
                        }),
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime(),
        );
        let view = crate::retained::RetainedView {
            target: None,
            samples: 1,
            split: None,
            ..main_view
        };
        crate::retained::draw_retained_normals(
            &mut pass,
            &mut self.renderer,
            &mut self.retained,
            &mut self.frame_args,
            &view,
        );
        drop(pass);
        self.renderer.stamps.end(encoder, at);
        let normals = targets.view.clone();
        self.normal_targets = Some(targets);
        Ok(normals)
    }
}
