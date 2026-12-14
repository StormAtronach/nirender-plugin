//! The count of T4 (W766, the brief's section 3, step 3; design page 3.1a and 6): for each draw
//! whose blend reads the destination, the pixels of the scene above 1 inside the draw's screen
//! box, before the draw. An 8-bit target gave such a draw a destination of at most 1; the float
//! scene gives it the stored value, so a draw with a count above 0 can differ from the old
//! build by much more than one level.
//!
//! A test switch of a replay only (`MGE_XE_T4_COUNTS=<file>`, [`crate::switches`]); commit 10 of
//! W766 removes it with this file. Before each such draw the player closes the pass, so the back
//! buffer holds the scene (with more than one sample, the resolve of the pass is the back
//! buffer); a compute pass counts the pixels with a red, green or blue above 1 in the box, into
//! one slot of a storage buffer for each counted draw; the pass opens again with the scene kept.
//! At the end of a frame the slots are read, and the file gets one line for each draw with a
//! count above 0.

use crate::bound::Sphere;
use crate::objects::{Create, CreateView};

/// The blend of a pipeline key (`PipelineKey::blend`: on, the source factor, the destination
/// factor, as Direct3D's values) reads the destination: a destination factor other than Zero
/// (the common alpha blend too), or a source factor of DestAlpha, InvDestAlpha, DestColor,
/// InvDestColor or SrcAlphaSat, which takes the destination's alpha (the brief's T4 (a); the
/// Reviewer's N1 of verdict 1118). Colour and alpha share the factors.
pub(crate) fn reads_destination(blend: [u32; 3]) -> bool {
    const ZERO: u32 = 1;
    const READS: std::ops::RangeInclusive<u32> = 7..=11;
    blend[0] != 0 && (crate::d3d::blend_factor(blend[2]) != crate::d3d::blend_factor(ZERO) || READS.contains(&blend[1]))
}

/// The pixels of a target of `size` that `sphere` can cover, seen through `view` and
/// `projection` (Direct3D's layout, a place times the matrix): the box of the eight corners of
/// the sphere's cube, one pixel wider on each side, as `[left, top, right, bottom]` with the
/// right and the bottom outside, and the source of the box for the counts file. The whole target
/// when a corner is not in front of the camera. [`None`] when the box misses the target.
pub(crate) fn pixel_box(
    sphere: &Sphere,
    view: &[f32; 16],
    projection: &[f32; 16],
    size: (u32, u32),
) -> Option<([u32; 4], &'static str)> {
    let times = |m: &[f32; 16], p: [f32; 4]| -> [f32; 4] {
        core::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r] * p[3])
    };
    let (width, height) = (size.0 as f32, size.1 as f32);
    let mut least = [f32::INFINITY; 2];
    let mut most = [f32::NEG_INFINITY; 2];
    for corner in 0..8 {
        let sign = |bit: u32| if corner & bit != 0 { 1.0 } else { -1.0 };
        let [x, y, z] = sphere.centre;
        let r = sphere.radius;
        let place = [x + sign(1) * r, y + sign(2) * r, z + sign(4) * r, 1.0];
        let clip = times(projection, times(view, place));
        if clip[3] <= 1e-4 {
            return Some(([0, 0, size.0, size.1], "sphere behind the camera: the whole target"));
        }
        let pixel = [
            (clip[0] / clip[3] * 0.5 + 0.5) * width,
            (0.5 - clip[1] / clip[3] * 0.5) * height,
        ];
        for axis in 0..2 {
            least[axis] = least[axis].min(pixel[axis]);
            most[axis] = most[axis].max(pixel[axis]);
        }
    }
    let left = (least[0] - 1.0).floor().max(0.0);
    let top = (least[1] - 1.0).floor().max(0.0);
    let right = (most[0] + 1.0).ceil().min(width);
    let bottom = (most[1] + 1.0).ceil().min(height);
    (left < right && top < bottom).then_some(([left as u32, top as u32, right as u32, bottom as u32], "sphere"))
}

/// What the counts file says of a counted draw, besides its count.
#[derive(Clone, Debug)]
pub(crate) struct Counted {
    /// The frame of the replay.
    pub(crate) frame: u32,
    /// The draws before it in the replay (`counts.draws`).
    pub(crate) draw: u64,
    /// "engine" (a draw of the engine's path) or "retained" (a bucket of the retained table).
    pub(crate) kind: &'static str,
    /// The blend of its pipeline key: on, the source factor, the destination factor.
    pub(crate) blend: [u32; 3],
    /// The handle of the texture of its first stage (0: none). The size and the format come from
    /// the capture's texture records by the handle.
    pub(crate) texture: u32,
    /// The shape's name (a retained bucket), else the geometry's handle.
    pub(crate) name: String,
    /// The box of the count.
    pub(crate) pixels: [u32; 4],
    /// Where the box comes from: the draw's sphere, the union of a bucket's spheres, or the whole
    /// target (the Architect's ruling: each line names it).
    pub(crate) source: &'static str,
}

/// The most draws that one frame counts. A draw after them is not counted, and the file says
/// how many were not.
const SLOTS: u32 = 4096;

/// The size of one box in the buffer of the boxes: a dynamic offset steps by 256 bytes.
const BOX_STRIDE: u64 = 256;

const SHADER: &str = "
struct Box { least: vec2u, most: vec2u, slot: u32 }
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var<uniform> box: Box;
@group(0) @binding(2) var<storage, read_write> counts: array<atomic<u32>>;
@compute @workgroup_size(8, 8)
fn count(@builtin(global_invocation_id) id: vec3u) {
    let pixel = box.least + id.xy;
    if any(pixel >= box.most) {
        return;
    }
    let colour = textureLoad(scene, pixel, 0);
    if any(colour.rgb > vec3f(1.0)) {
        atomicAdd(&counts[box.slot], 1u);
    }
}
";

/// The count of T4 for a replay: its pipeline, its buffers, the draws counted in the frame, and
/// the file.
pub(crate) struct T4Counter {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    boxes: wgpu::Buffer,
    counts: wgpu::Buffer,
    read: wgpu::Buffer,
    /// The draws counted in the frame, in the order of their slots.
    counted: Vec<Counted>,
    /// The draws of the frame that found no slot.
    over: u32,
    /// The draws of the frame for each blend (on, source, destination), counted or not: the
    /// price of each choice of the fix's selector (the Architect's ruling).
    frame_blends: std::collections::BTreeMap<[u32; 3], u64>,
    /// The file and the totals for each blend pair: draws counted, draws above 0, pixels.
    file: std::fs::File,
    totals: std::collections::BTreeMap<[u32; 2], (u64, u64, u64)>,
    /// The view and the projection of the main view's retained draws in this frame (the facts of
    /// the frame), for the boxes of the buckets.
    pub(crate) view: Option<([f32; 16], [f32; 16])>,
}

impl T4Counter {
    /// The counter that writes `path`, or the reason it cannot.
    /// The first line names `samples`, the samples for each pixel of the scene: with more than
    /// one, the count reads the resolved value (an average), and a sample above 1 under a
    /// resolved value of 1 or less is missed.
    pub(crate) fn new(device: &wgpu::Device, path: &str, samples: u32) -> std::io::Result<T4Counter> {
        use std::io::Write;
        let mut file = std::fs::File::create(path)?;
        let resolve = if samples > 1 {
            ": the count reads the resolved value, and misses a sample above 1 under a resolved value of 1 or less"
        } else {
            ""
        };
        writeln!(file, "t4 counts: {samples} samples for each pixel{resolve}")?;
        let layout = device.counted_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("t4 count"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(32),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("t4 count"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.counted_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("t4 count"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.counted_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("t4 count"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("count"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |label, size, usage| {
            device.counted_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as U;
        Ok(T4Counter {
            layout,
            pipeline,
            boxes: buffer("t4 boxes", u64::from(SLOTS) * BOX_STRIDE, U::UNIFORM | U::COPY_DST),
            counts: buffer("t4 counts", u64::from(SLOTS) * 4, U::STORAGE | U::COPY_DST | U::COPY_SRC),
            read: buffer("t4 read", u64::from(SLOTS) * 4, U::COPY_DST | U::MAP_READ),
            counted: Vec::new(),
            over: 0,
            frame_blends: Default::default(),
            file,
            totals: Default::default(),
            view: None,
        })
    }

    /// Notes `draws` draws of the frame with `blend` (a pipeline key's), counted or not.
    pub(crate) fn note_draws(&mut self, blend: [u32; 3], draws: u64) {
        let key = if blend[0] == 0 { [0, 0, 0] } else { blend };
        *self.frame_blends.entry(key).or_default() += draws;
    }

    /// Adds the count of `draw` over `scene` (the back buffer, with the pass closed) to
    /// `encoder`. The box goes to its buffer at once: a part of the frame can go to the GPU
    /// before the frame's end, and each slot has its own box.
    pub(crate) fn count(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::Texture,
        draw: Counted,
    ) {
        let slot = self.counted.len() as u32;
        if slot >= SLOTS {
            self.over += 1;
            return;
        }
        if slot == 0 {
            encoder.clear_buffer(&self.counts, 0, None);
        }
        let [left, top, right, bottom] = draw.pixels;
        let mut entry = [0u8; 32];
        for (at, value) in [left, top, right, bottom, slot].into_iter().enumerate() {
            entry[at * 4..at * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        queue.write_buffer(&self.boxes, u64::from(slot) * BOX_STRIDE, &entry);
        let view = scene.counted_view(&Default::default());
        let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("t4 count"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.boxes,
                        offset: 0,
                        size: wgpu::BufferSize::new(32),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.counts.as_entire_binding(),
                },
            ],
        });
        crate::gpu::note_other_pass("t4 count");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("t4 count"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[(u64::from(slot) * BOX_STRIDE) as u32]);
        pass.dispatch_workgroups((right - left).div_ceil(8), (bottom - top).div_ceil(8), 1);
        drop(pass);
        self.counted.push(draw);
    }

    /// Before the submit of the frame's last commands in `encoder`: the copy of the counts to
    /// read.
    pub(crate) fn before_submit(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.counted.is_empty() {
            return;
        }
        encoder.copy_buffer_to_buffer(&self.counts, 0, &self.read, 0, self.counted.len() as u64 * 4);
    }

    /// After the submit: reads the counts, writes a line for each draw above 0 and the frame's
    /// line, and makes ready for the next frame.
    pub(crate) fn after_submit(&mut self, device: &wgpu::Device, frame: u32) {
        use std::io::Write;
        let counted = std::mem::take(&mut self.counted);
        self.view = None;
        let over = std::mem::take(&mut self.over);
        let mut counts = vec![0u32; counted.len()];
        if !counted.is_empty() {
            let slice = self.read.slice(..counted.len() as u64 * 4);
            slice.map_async(wgpu::MapMode::Read, |result| result.expect("the counts map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            for (at, word) in slice
                .get_mapped_range()
                .expect("the counts")
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
            {
                counts[at] = u32::from_le_bytes(*word);
            }
            self.read.unmap();
        }
        let mut above = 0;
        for (draw, &count) in counted.iter().zip(&counts) {
            let total = self.totals.entry([draw.blend[1], draw.blend[2]]).or_default();
            total.0 += 1;
            if count == 0 {
                continue;
            }
            above += 1;
            total.1 += 1;
            total.2 += u64::from(count);
            let _ = writeln!(
                self.file,
                "frame {} draw {} {} blend src {} dst {} texture {} name {} box {:?} from {} above 1: {count}",
                draw.frame,
                draw.draw,
                draw.kind,
                draw.blend[1],
                draw.blend[2],
                draw.texture,
                draw.name,
                draw.pixels,
                draw.source
            );
        }
        let blends: Vec<String> = std::mem::take(&mut self.frame_blends)
            .into_iter()
            .map(|(blend, draws)| match blend {
                [0, ..] => format!("no blend {draws}"),
                [_, src, dst] => format!("src {src} dst {dst} {draws}"),
            })
            .collect();
        let _ = writeln!(
            self.file,
            "frame {frame}: {} draws counted, {above} above 0, {over} not counted (no slot); draws by blend: {}",
            counted.len(),
            blends.join(", ")
        );
    }

    /// The totals for each blend pair, at the end of the replay.
    pub(crate) fn finish(&mut self) {
        use std::io::Write;
        for ([src, dst], (draws, above, pixels)) in &self.totals {
            let _ = writeln!(
                self.file,
                "total blend src {src} dst {dst}: {draws} draws counted, {above} above 0, {pixels} pixels above 1"
            );
        }
        let _ = self.file.flush();
    }
}

/// The source of a bucket's box in the counts file.
fn bucket_source(source: &'static str) -> &'static str {
    match source {
        "sphere" => "the union of the bucket's spheres",
        other => other,
    }
}

impl crate::Player {
    /// Before a draw of the engine's path into the scene: notes its blend, and when the blend
    /// reads the destination, closes the pass, counts, and asks for a pass on the same targets.
    pub(crate) fn t4_before_draw(&mut self, draw: &crate::replay::Draw, key: crate::PipelineKey) {
        if self.pass_target.is_some() {
            return;
        }
        let Some(counter) = self.t4.as_mut() else { return };
        counter.note_draws(key.blend, 1);
        if !reads_destination(key.blend) {
            return;
        }
        let Some(scene) = self.back_buffer.clone() else { return };
        let size = (scene.width(), scene.height());
        let (pixels, source) = match draw.t4_sphere.as_ref() {
            Some(sphere) => match pixel_box(sphere, &draw.data.view, &draw.data.projection, size) {
                Some(found) => found,
                // The box misses the target: the draw covers no pixel of the scene.
                None => return,
            },
            None => ([0, 0, size.0, size.1], "no sphere: the whole target"),
        };
        self.close_pass();
        let Some(encoder) = self.encoder.as_mut() else { return };
        let counted = Counted {
            frame: self.renderer.counts.frames,
            draw: self.renderer.counts.draws as u64,
            kind: "engine",
            blend: key.blend,
            texture: draw.texture_handles[0],
            name: format!("geometry {:#x}", draw.t4_geometry),
            pixels,
            source,
        };
        let counter = self.t4.as_mut().expect("the counter");
        counter.count(&self.renderer.device, &self.renderer.queue, encoder, &scene, counted);
        self.open_pass(crate::gpu::PassReason::AfterCopy, None, None, None);
    }

    /// Draws the table's instances of `view` into the pass on the game's targets, in the debug
    /// group `group`. With the count of T4, the buckets of the scene go through its hook, and
    /// the pass has no debug group (the hook ends the pass in the middle of the table).
    pub(crate) fn draw_retained_view(&mut self, view: &crate::retained::RetainedView, group: &str) {
        self.begin_pass();
        if self.pass.is_none() {
            return;
        }
        if self.t4.is_none() || view.target.is_some() {
            let pass = self.pass.as_mut().expect("the pass");
            pass.push_debug_group(group);
            crate::retained::draw_retained(
                &mut self.pass,
                &mut self.renderer,
                &mut self.retained,
                &mut self.frame_args,
                view,
                None,
            );
            if let Some(pass) = self.pass.as_mut() {
                pass.pop_debug_group();
            }
            return;
        }
        // The run of the engine's path that is open draws before the hook can end the pass.
        self.end_run();
        let Some(parts) = self.t4_parts() else { return };
        let encoder = &mut self.encoder;
        let counter = self.t4.as_mut().expect("the counter");
        let mut hook = |slot: &mut Option<wgpu::RenderPass<'static>>,
                        renderer: &mut crate::Renderer,
                        bucket: crate::retained::T4Bucket| {
            counter.note_draws(bucket.key.blend, bucket.draws);
            if !bucket.reads {
                return;
            }
            let scene = &parts.scene;
            let size = (scene.width(), scene.height());
            let (pixels, source) = match (bucket.sphere.as_ref(), counter.view.as_ref()) {
                (Some(sphere), Some((view, projection))) => match pixel_box(sphere, view, projection, size) {
                    Some((pixels, source)) => (pixels, bucket_source(source)),
                    None => return,
                },
                (None, _) => ([0, 0, size.0, size.1], "no sphere: the whole target"),
                (_, None) => ([0, 0, size.0, size.1], "no view of the frame: the whole target"),
            };
            let Some(encoder) = encoder.as_mut() else { return };
            drop(slot.take());
            let counted = Counted {
                frame: renderer.counts.frames,
                draw: renderer.counts.draws as u64,
                kind: "retained",
                blend: bucket.key.blend,
                texture: bucket.texture,
                name: bucket.name,
                pixels,
                source,
            };
            counter.count(&renderer.device, &renderer.queue, encoder, scene, counted);
            *slot = Some(parts.load_pass(encoder));
        };
        crate::retained::draw_retained(
            &mut self.pass,
            &mut self.renderer,
            &mut self.retained,
            &mut self.frame_args,
            view,
            Some(&mut hook),
        );
    }

    /// Before a pass of the extension `name` with `blend` (a pipeline key's) that the player
    /// begins itself, with the pass on the game's targets closed: notes the blend, and counts
    /// over the whole viewport when it reads the destination.
    pub(crate) fn t4_before_closed_pass(&mut self, name: &'static str, blend: [u32; 3]) {
        let Some(parts) = self.t4_parts() else { return };
        let (Some(counter), Some(encoder)) = (self.t4.as_mut(), self.encoder.as_mut()) else {
            return;
        };
        counter.note_draws(blend, 1);
        if !reads_destination(blend) {
            return;
        }
        let size = (parts.scene.width(), parts.scene.height());
        let counted = Counted {
            frame: self.renderer.counts.frames,
            draw: self.renderer.counts.draws as u64,
            kind: "extension",
            blend,
            texture: 0,
            name: name.to_string(),
            pixels: parts
                .viewport
                .map_or([0, 0, size.0, size.1], |viewport| viewport.pixels(size)),
            source: "pass",
        };
        counter.count(&self.renderer.device, &self.renderer.queue, encoder, &parts.scene, counted);
    }

    /// The targets for a count of T4 in a pass on the game's targets: [`None`] without the
    /// counter, in a pass into a texture of the game, or without the targets of the frame.
    pub(crate) fn t4_parts(&self) -> Option<T4Parts> {
        if self.t4.is_none() || self.pass_target.is_some() {
            return None;
        }
        Some(T4Parts {
            scene: self.back_buffer.clone()?,
            color: self.color.clone()?,
            depth: self.depth.clone()?,
            resolve: self.back_view.clone().filter(|_| self.pass_samples > 1),
            viewport: self.viewport_now(),
        })
    }
}

/// The targets of the pass on the game's targets, for a count of T4 and the pass after it.
pub(crate) struct T4Parts {
    /// The back buffer: the scene, which the pass resolves into with more than one sample.
    scene: wgpu::Texture,
    color: std::rc::Rc<wgpu::TextureView>,
    depth: std::rc::Rc<wgpu::TextureView>,
    resolve: Option<std::rc::Rc<wgpu::TextureView>>,
    viewport: Option<crate::player::Viewport>,
}

impl T4Parts {
    /// A pass on the targets that keeps what they hold, with the viewport of the stream. It has
    /// no time stamps.
    fn load_pass(&self, encoder: &mut wgpu::CommandEncoder) -> wgpu::RenderPass<'static> {
        let keep = wgpu::Operations {
            load: wgpu::LoadOp::Load,
            store: wgpu::StoreOp::Store,
        };
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("game pass after a t4 count"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color,
                    depth_slice: None,
                    resolve_target: self.resolve.as_deref(),
                    ops: keep,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        if let Some(viewport) = self.viewport {
            viewport.apply(&mut pass);
        }
        pass
    }
}

/// The count of T4 inside an extension's call: the counter, the frame's encoder and the
/// targets ([`crate::Player::t4_split`]).
pub(crate) struct T4Split<'a> {
    counter: &'a mut T4Counter,
    encoder: &'a mut Option<wgpu::CommandEncoder>,
    parts: T4Parts,
}

impl<'a> T4Split<'a> {
    /// The part of a [`crate::replay::Replayer`] for the count of T4 before an extension's
    /// pass that reads the destination ([`crate::Replay::t4_count`]), with `parts` from
    /// [`crate::Player::t4_parts`], taken before the pass is borrowed.
    pub(crate) fn new(
        counter: &'a mut T4Counter,
        encoder: &'a mut Option<wgpu::CommandEncoder>,
        parts: T4Parts,
    ) -> T4Split<'a> {
        T4Split { counter, encoder, parts }
    }

    /// Before an extension's pass `name` with `blend` (a pipeline key's) that draws into the
    /// open `pass`: notes the blend; when it reads the destination, ends `pass`, counts over
    /// the whole viewport, and puts a new pass on the same targets in its place. The pass is
    /// owned by the player and only borrowed here: a pass of a scratch encoder holds its place
    /// while the encoder of the frame ends it and begins the next.
    pub(crate) fn count(
        &mut self,
        renderer: &crate::Renderer,
        pass: &mut wgpu::RenderPass<'static>,
        name: &'static str,
        blend: [u32; 3],
    ) {
        self.counter.note_draws(blend, 1);
        if !reads_destination(blend) {
            return;
        }
        let Some(encoder) = self.encoder.as_mut() else { return };
        let device = &renderer.device;
        let size = (self.parts.scene.width(), self.parts.scene.height());
        let pixels = match self.parts.viewport {
            Some(viewport) => viewport.pixels(size),
            None => [0, 0, size.0, size.1],
        };
        let place = device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("t4 placeholder"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let place_view = place.counted_view(&Default::default());
        let mut scratch = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("t4 placeholder"),
        });
        let placeholder = scratch
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("t4 placeholder"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &place_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        drop(std::mem::replace(pass, placeholder));
        let counted = Counted {
            frame: renderer.counts.frames,
            draw: renderer.counts.draws as u64,
            kind: "extension",
            blend,
            texture: 0,
            name: name.to_string(),
            pixels,
            source: "pass",
        };
        self.counter
            .count(device, &renderer.queue, encoder, &self.parts.scene, counted);
        drop(std::mem::replace(pass, self.parts.load_pass(encoder)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_shader_is_valid_wgsl() {
        crate::assert_wgsl("t4 count", SHADER);
    }

    /// The count on the GPU (the Reviewer's C1 of verdict 1118): an Rgba16Float scene of 64 x 48
    /// with known values, three counts in one frame. Box a (17 x 12, not a multiple of 8) and box
    /// b (at the right and bottom edges) have different numbers of pixels above 1; box c has
    /// only an alpha above 1, which is not counted. The file must give each draw's number, in
    /// its slot's order, and the frame's line. A pixel is above 1 when r is 2 (every third
    /// pixel), or g is 1.5 (x times y a multiple of 5); in the corner of box c, rgb is 0.5 and
    /// alpha 4.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_count_gives_the_pixels_above_1_in_each_box() {
        use crate::objects::Create;
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a device");
        let (width, height) = (64u32, 48u32);
        let value = |x: u32, y: u32| -> [f32; 4] {
            if x < 8 && y >= 40 {
                return [0.5, 0.5, 0.5, 4.0];
            }
            let r = if (x + y) % 3 == 0 { 2.0 } else { 0.25 };
            let g = if (x * y) % 5 == 0 { 1.5 } else { 1.0 };
            [r, g, 0.75, 1.0]
        };
        let above = |pixels: [u32; 4]| -> u32 {
            let [left, top, right, bottom] = pixels;
            (top..bottom)
                .flat_map(|y| (left..right).map(move |x| (x, y)))
                .filter(|&(x, y)| value(x, y)[..3].iter().any(|&v| v > 1.0))
                .count() as u32
        };
        let scene = device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("t4 test scene"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let texels: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| value(x, y))
            .flat_map(|v| half::f16::from_f32(v).to_le_bytes())
            .collect();
        queue.write_texture(
            scene.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 8),
                rows_per_image: Some(height),
            },
            scene.size(),
        );
        let path = std::env::temp_dir().join(format!("t4-count-test-{}.txt", std::process::id()));
        let mut counter = T4Counter::new(&device, path.to_str().unwrap(), 1).expect("the counts file");
        let boxes = [("a", [3, 5, 20, 17]), ("b", [40, 30, 64, 48]), ("c", [0, 40, 8, 48])];
        let expected: Vec<u32> = boxes.iter().map(|&(_, pixels)| above(pixels)).collect();
        // The null part: the two boxes with counts differ, and the third has none.
        assert!(
            expected[0] > 0 && expected[1] > 0 && expected[0] != expected[1],
            "{expected:?}"
        );
        assert_eq!(expected[2], 0);
        let mut encoder = device.create_command_encoder(&Default::default());
        for (draw, &(name, pixels)) in boxes.iter().enumerate() {
            let counted = Counted {
                frame: 7,
                draw: draw as u64,
                kind: "engine",
                blend: [1, 5, 6],
                texture: 0,
                name: name.to_string(),
                pixels,
                source: "test",
            };
            counter.count(&device, &queue, &mut encoder, &scene, counted);
        }
        counter.before_submit(&mut encoder);
        queue.submit([encoder.finish()]);
        counter.after_submit(&device, 7);
        counter.finish();
        drop(counter);
        let text = std::fs::read_to_string(&path).expect("the counts file");
        let _ = std::fs::remove_file(&path);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "t4 counts: 1 samples for each pixel", "{text}");
        for (at, (name, pixels)) in [boxes[0], boxes[1]].into_iter().enumerate() {
            let want = format!(
                "frame 7 draw {at} engine blend src 5 dst 6 texture 0 name {name} box {pixels:?} from test above 1: {}",
                expected[at]
            );
            assert_eq!(lines[1 + at], want, "{text}");
        }
        assert!(
            lines[3].starts_with("frame 7: 3 draws counted, 2 above 0, 0 not counted (no slot)"),
            "{text}"
        );
        let pixels = expected[0] + expected[1];
        assert_eq!(
            lines[4],
            format!("total blend src 5 dst 6: 3 draws counted, 2 above 0, {pixels} pixels above 1"),
            "{text}"
        );
    }

    /// The blends that read the destination (the brief's T4 (a)): every destination factor but
    /// Zero, and the source factors of the destination.
    #[test]
    fn a_blend_reads_the_destination_by_its_factors() {
        // Off: no read, whatever the factors.
        assert!(!reads_destination([0, 5, 6]));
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
            assert!(reads_destination(blend), "{blend:?}");
        }
        // A destination of Zero with a source that does not read it: a replace.
        for blend in [[1, 2, 1], [1, 5, 1], [1, 1, 1]] {
            assert!(!reads_destination(blend), "{blend:?}");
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
        let (pixels, source) = pixel_box(&sphere, &identity, &projection, (100, 100)).unwrap();
        // NDC from -1/3 to 1/3: pixels 33.3 to 66.7, one wider on each side.
        assert_eq!((pixels, source), ([32, 32, 68, 68], "sphere"));
        // Behind the camera: the whole target.
        let behind = Sphere {
            centre: [0.0, 0.0, 0.2],
            radius: 0.5,
        };
        assert_eq!(
            pixel_box(&behind, &identity, &projection, (100, 100)).unwrap().0,
            [0, 0, 100, 100]
        );
        // Off to the side: no box.
        let aside = Sphere {
            centre: [10.0, 0.0, 2.0],
            radius: 0.5,
        };
        assert_eq!(pixel_box(&aside, &identity, &projection, (100, 100)), None);
    }
}
