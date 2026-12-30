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

/// The name of the pass of the things that move: the same values, for those draws only
/// ([`crate::FrameParameters::moving`]).
pub(crate) const MOVING_NAME: &str = "the things that move";

/// The draws of a pass of normals.
#[derive(Clone, Copy, PartialEq)]
enum Draws {
    All,
    Moving,
}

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
        // A test reads the picture back.
        let read = if cfg!(test) {
            wgpu::TextureUsages::COPY_SRC
        } else {
            wgpu::TextureUsages::empty()
        };
        let texture = target_texture(device, width, height, FORMAT, usage | read);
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
        let kept = self.normal_targets.take();
        let (view, targets) = pass_report::note_result(NAME, self.draw_normals_or_skip(size, kept, Draws::All))?;
        self.normal_targets = Some(targets);
        Some(view)
    }

    /// Draws the things of the main view that move, when the extension asked for them. The pass of the
    /// game must be closed.
    pub(crate) fn draw_moving(&mut self, size: (u32, u32)) -> Option<wgpu::TextureView> {
        let wanted = self.parameters.as_ref().is_some_and(|p| p.moving);
        let kept = self.moving_targets.take();
        let drawn = wanted.then(|| {
            pass_report::on_request(&[MOVING_NAME]);
            pass_report::note_result(MOVING_NAME, self.draw_normals_or_skip(size, kept, Draws::Moving))
        });
        self.retained.end_moving(wanted);
        let (view, targets) = drawn.flatten()?;
        self.moving_targets = Some(targets);
        Some(view)
    }

    fn draw_normals_or_skip(
        &mut self,
        size: (u32, u32),
        kept: Option<NormalTargets>,
        draws: Draws,
    ) -> Result<(wgpu::TextureView, NormalTargets), pass_report::Skip> {
        let name = match draws {
            Draws::All => NAME,
            Draws::Moving => MOVING_NAME,
        };
        let main_view = self.main_view.ok_or("no main view of the table in this picture")?;
        if !self.renderer.has_part_pipelines() {
            return Err("the stage shaders are off");
        }
        let encoder = self.encoder.as_mut().ok_or("no encoder (no frame in progress)")?;
        let targets = match kept {
            Some(kept) if (kept.texture.width(), kept.texture.height()) == size => kept,
            _ => NormalTargets::new(&self.renderer.device, size, self.renderer.depth_format),
        };
        let at = self.renderer.stamps.begin(encoder, name, StampKind::Part);
        let mut pass = Some(
            encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(name),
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
        let draw = match draws {
            Draws::All => crate::retained::draw_retained_normals,
            Draws::Moving => crate::retained::draw_retained_moving,
        };
        draw(&mut pass, &mut self.renderer, &mut self.retained, &mut self.frame_args, &view);
        drop(pass);
        self.renderer.stamps.end(encoder, at);
        Ok((targets.view.clone(), targets))
    }
}
