//! The map tiles of the game (tag `COPY_TILE`, `src/map_tiles.rs` of the plugin). The game
//! draws a tile of its local map into a rendered texture. This program puts a copy of that
//! texture with alpha 1 into the texture of the tile, and reads the copy without a wait: the
//! pixels go into the tile memory of the game when the GPU has them (`deliver_tiles`).
//!
//! The copy is a draw, not a texture copy: the texture of the tile has the format of its D3D8
//! format, which can differ from the format of the rendered texture, and alpha must be 1, as
//! the game makes it in its read (`WorldControllerRenderTarget::renderMap` 0x42F6F0).

use crate::objects::{Create, CreateView};
use crate::*;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// The copy's name in the pass report.
const TILE_COPY: &str = "map tile copy";

/// A read of the pixels of a tile that waits for the GPU.
pub(crate) struct TileRead {
    ticket: u32,
    buffer: wgpu::Buffer,
    /// The length of a row in the buffer.
    row: usize,
    width: u32,
    height: u32,
    blue_first: bool,
    /// 0 while the buffer is not mapped, 1 when it is, 2 when the mapping failed.
    state: Arc<AtomicU8>,
}

/// The copy of a tile that waits among the items of its frame ([`Item::TileCopy`]).
pub(crate) struct TileCopy {
    /// The ticket of the read of the pixels, 0 for none.
    ticket: u32,
    /// The rendered texture that the game drew the tile into, and the texture of the tile.
    pub(crate) target: u32,
    pub(crate) texture: u32,
    /// The cell of a tile that the extension draws ([`crate::Extension::take_map_tile`]).
    cell: Option<[i32; 2]>,
    source: wgpu::Texture,
    tile: wgpu::Texture,
    view: Rc<wgpu::TextureView>,
    pipeline: wgpu::RenderPipeline,
}

/// Why a map tile was not copied. Its read gets the answer "no pixels".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TileLoss {
    /// This program has no rendered texture for the target of the record.
    NoTarget,
    /// This program has no texture object for the texture of the tile.
    NoTexture,
    /// The texture of the tile has this D3D8 format, which is not 4 bytes of BGRA or RGBA.
    Format(u32),
    /// The frame of the tile did not run its work.
    NoFrame,
}

impl TileLoss {
    /// The skip note of the pass report.
    fn note(self) -> crate::pass_report::Skip {
        match self {
            TileLoss::NoTarget => "no target",
            TileLoss::NoTexture => "no texture of the tile",
            TileLoss::Format(_) => "a tile texture of another format",
            TileLoss::NoFrame => "the frame of the tile did not run",
        }
    }

    /// The log line at the first loss of this kind.
    fn line(self) -> String {
        let why = match self {
            TileLoss::NoTarget => "no rendered texture for its target".to_string(),
            TileLoss::NoTexture => "no texture object for the texture of the tile".to_string(),
            TileLoss::Format(format) => {
                format!("the texture of the tile has the D3D8 format {format:#x}, not 4 bytes of BGRA or RGBA")
            }
            TileLoss::NoFrame => "its frame did not run its work".to_string(),
        };
        format!("map tile: not copied, {why}; the game gets no pixels for it (said once for this kind)")
    }
}

const TILE_SHADER: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the target.
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureLoad(source, vec2<i32>(position.xy), 0).rgb, 1.0);
}
"#;

impl Player {
    /// The pipeline that copies a tile into a texture of `format`.
    fn tile_pipeline(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some(pipeline) = self.tile_pipelines.get(&format) {
            return pipeline.clone();
        }
        let device = &self.renderer.device;
        let module = device.counted_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("map tile copy"),
            source: wgpu::ShaderSource::Wgsl(TILE_SHADER.into()),
        });
        let _long = crate::LongStep::begin();
        let pipeline = device.counted_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("map tile copy"),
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
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.tile_pipelines.insert(format, pipeline.clone());
        pipeline
    }

    /// The record `COPY_TILE`: the texture `texture` of a tile gets a copy of the rendered
    /// texture `target` with alpha 1, with the frame's items and in their order. With a ticket
    /// other than 0 and a game to answer, the pixels of the copy go to the game later.
    pub(crate) fn copy_tile(&mut self, ticket: u32, target: u32, texture: u32) {
        let cell = self.extension.as_mut().and_then(|extension| extension.take_map_tile());
        let source = self.renderer.targets.get(&target).map(|target| target.texture.clone());
        let d3d_format = self.renderer.texture_objects.get(&texture).map(|(_, format)| *format);
        let format = d3d_format.and_then(d3d::texture_format).filter(|&(format, block, bytes)| {
            block == 0 && bytes == 4 && matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm)
        });
        crate::pass_report::on_request(&[TILE_COPY]);
        let Some(source) = source else {
            return self.lose_tile(ticket, TileLoss::NoTarget);
        };
        let Some(d3d_format) = d3d_format else {
            return self.lose_tile(ticket, TileLoss::NoTexture);
        };
        let Some((format, _, _)) = format else {
            return self.lose_tile(ticket, TileLoss::Format(d3d_format));
        };
        let (width, height) = (source.width(), source.height());
        let pipeline = self.tile_pipeline(format);
        let device = &self.renderer.device;
        let tile = device.counted_texture(&wgpu::TextureDescriptor {
            label: Some("map tile"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = Rc::new(tile.counted_view(&Default::default()));
        self.renderer.set_texture(texture, view.clone());
        self.renderer.texture_objects.insert(texture, (tile.clone(), d3d_format));
        self.renderer.counts.tile_copies += 1;
        let copy = TileCopy {
            ticket: if self.tile_out.is_some() { ticket } else { 0 },
            target,
            texture,
            cell,
            source,
            tile,
            view,
            pipeline,
        };
        if self.drawing() {
            // After the draws of the tile, which are among the items.
            self.items.push(Item::TileCopy(Box::new(copy)));
            self.tiles_queued.push(texture);
            if !self.stream.tiles_in_frame {
                // The copy itself may not stay queued.
                let touch = super::split::Touch {
                    reads: vec![texture],
                    ..Default::default()
                };
                self.flush_split(Some(touch), |_| ());
            }
        } else {
            let mut encoder = self.renderer.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("map tile copy"),
            });
            self.record_tile_copy(&mut encoder, &copy);
            crate::gpu::submit(&self.renderer.queue, [encoder.finish()]);
        }
    }

    /// The item of a tile's copy: the pass of the tile's draws ends, and a new one goes on in the
    /// same target.
    pub(crate) fn run_tile_copy(&mut self, copy: &TileCopy) {
        self.close_pass();
        if let Some(mut encoder) = self.encoder.take() {
            self.record_tile_copy(&mut encoder, copy);
            self.encoder = Some(encoder);
        }
        self.open_pass(None, None, None);
    }

    /// The picture of a tile that the extension draws, or [`None`].
    fn tile_of_extension(&mut self, encoder: &mut wgpu::CommandEncoder, copy: &TileCopy) -> Option<wgpu::TextureView> {
        let cell = copy.cell?;
        let mut extension = self.extension.take()?;
        let facts = self.world_facts(false);
        let (device, queue) = (self.renderer.device.clone(), self.renderer.queue.clone());
        let commands = self.renderer.commands.clone();
        let scene = facts.view(&device, &queue, &commands);
        let picture = extension.draw_map_tile(&scene, cell, (copy.source.width(), copy.source.height()), encoder);
        self.extension = Some(extension);
        match picture {
            Some(_) => self.renderer.counts.tiles_of_extension += 1,
            None => self.renderer.counts.tiles_not_drawn += 1,
        }
        picture
    }

    /// The commands of a tile's copy, and of the read of its pixels when the game asked for one.
    fn record_tile_copy(&mut self, encoder: &mut wgpu::CommandEncoder, copy: &TileCopy) {
        let source = self
            .tile_of_extension(encoder, copy)
            .unwrap_or_else(|| copy.source.counted_view(&Default::default()));
        let device = &self.renderer.device;
        let group = device.counted_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("map tile copy"),
            layout: &copy.pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&source),
            }],
        });
        crate::gpu::note_other_pass(TILE_COPY);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("map tile copy"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &copy.view,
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
            pass.set_pipeline(&copy.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        if copy.ticket == 0 {
            return;
        }
        let (width, height) = (copy.tile.width(), copy.tile.height());
        let (buffer, row) = copy_picture(device, encoder, &copy.tile, width, height);
        let state = Arc::new(AtomicU8::new(0));
        let mapped = state.clone();
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
            mapped.store(if result.is_ok() { 1 } else { 2 }, Ordering::Release)
        });
        self.tile_reads.push(TileRead {
            ticket: copy.ticket,
            buffer,
            row,
            width,
            height,
            blue_first: copy.tile.format() == wgpu::TextureFormat::Bgra8Unorm,
            state,
        });
    }

    /// A frame starts, or its items do not run: each tile copy among them gets the answer "no
    /// pixels".
    pub(crate) fn lose_waiting_tiles(&mut self) {
        let lost: Vec<u32> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::TileCopy(copy) => Some(copy.ticket),
                _ => None,
            })
            .collect();
        for ticket in lost {
            self.lose_tile(ticket, TileLoss::NoFrame);
        }
    }

    /// A tile that is not copied: its skip note, one log line at the first loss of each kind,
    /// and the answer "no pixels" for its ticket. Every record with a ticket gets one answer,
    /// or the game keeps the tile open and later waits for it (W419).
    fn lose_tile(&mut self, ticket: u32, loss: TileLoss) {
        crate::pass_report::note_skipped(TILE_COPY, loss.note());
        self.renderer.counts.tiles_lost += 1;
        if !self.tile_losses_told.contains(&loss) {
            self.tile_losses_told.push(loss);
            println!("{}", loss.line());
        }
        if ticket != 0 {
            if let Some(out) = self.tile_out.as_mut() {
                out(ticket, 0, 0, &[]);
            }
        }
    }

    /// The device is lost: each tile read in progress gets the answer "no pixels" (a width of
    /// 0), because its mapping can never finish, and the game must not wait for it.
    pub(crate) fn fail_tile_reads(&mut self) {
        for read in std::mem::take(&mut self.tile_reads) {
            if let Some(out) = self.tile_out.as_mut() {
                out(read.ticket, 0, 0, &[]);
            }
        }
    }

    /// A tile read is in progress: the game may wait for its pixels, which
    /// [`Player::deliver_tiles`] gives between the records.
    pub(crate) fn tile_reads_open(&self) -> bool {
        !self.tile_reads.is_empty()
    }

    /// Gives the game the pixels of the tile reads that the GPU finished, in their order.
    /// It does not wait.
    pub(crate) fn deliver_tiles(&mut self) {
        if self.tile_reads.is_empty() {
            return;
        }
        if !crate::gpu::poll(&self.renderer.device, wgpu::PollType::Poll) {
            self.fail_tile_reads();
            return;
        }
        while let Some(read) = self.tile_reads.first() {
            let state = read.state.load(Ordering::Acquire);
            if state == 0 {
                break;
            }
            let read = self.tile_reads.remove(0);
            let Some(out) = self.tile_out.as_mut() else { continue };
            if state != 1 {
                out(read.ticket, 0, 0, &[]);
                continue;
            }
            let mapped = read.buffer.slice(..).get_mapped_range().expect("the bytes of a tile");
            let mut pixels = Vec::with_capacity(read.width as usize * read.height as usize * 4);
            for y in 0..read.height as usize {
                pixels.extend_from_slice(&mapped[y * read.row..y * read.row + read.width as usize * 4]);
            }
            drop(mapped);
            read.buffer.unmap();
            if !read.blue_first {
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            }
            out(read.ticket, read.width, read.height, &pixels);
            self.renderer.counts.tile_reads += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tile_shader_is_valid_wgsl() {
        crate::assert_wgsl("map tile copy", &TILE_SHADER);
    }

    #[test]
    fn each_tile_loss_has_its_note_and_its_line() {
        let losses = [TileLoss::NoTarget, TileLoss::NoTexture, TileLoss::Format(0x15)];
        let notes: Vec<_> = losses.iter().map(|loss| loss.note()).collect();
        assert_eq!(
            notes,
            ["no target", "no texture of the tile", "a tile texture of another format"]
        );
        assert!(
            losses[2].line().contains("the D3D8 format 0x15, not 4 bytes"),
            "{}",
            losses[2].line()
        );
        assert!(losses.iter().all(|loss| loss.line().starts_with("map tile: not copied, ")));
    }

    /// A `COPY_TILE` whose target this program does not know gets one answer, "no pixels", for
    /// its ticket, and a record with the ticket 0 (no read asked) gets none. Without the answer
    /// the game kept the tile open and waited 5 s for it at the next purge or `make_room`
    /// (W419). Needs a GPU: `cargo test -- --ignored tile_that_is_not_copied` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_tile_that_is_not_copied_gets_the_answer_no_pixels() {
        let (renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        let mut player = Player::new(renderer);
        let answers = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = answers.clone();
        player.tile_out = Some(Box::new(move |ticket, width, height, pixels: &[u8]| {
            seen.borrow_mut().push((ticket, width, height, pixels.len()))
        }));
        let (unknown_target, unknown_texture) = (0x7910_4000, 0x7910_5000);

        player.copy_tile(7, unknown_target, unknown_texture);
        assert_eq!(*answers.borrow(), [(7, 0, 0, 0)]);

        player.copy_tile(0, unknown_target, unknown_texture);
        assert_eq!(answers.borrow().len(), 1, "a record without a ticket asked for no read");
        assert_eq!(player.renderer.counts.tiles_lost, 2);
        assert_eq!(player.tile_losses_told, [TileLoss::NoTarget], "one log line for the kind");
    }

    /// The answers of a player's tile reads: the ticket and the first pixel, blue first.
    type Answers = Rc<std::cell::RefCell<Vec<(u32, Option<[u8; 4]>)>>>;

    const TARGET: u32 = 0x100;

    /// A player in a frame, with the rendered texture [`TARGET`] of 64 x 64.
    fn player_with_a_target(tiles_in_frame: bool) -> (Player, Answers) {
        let mut player = crate::player::frame::tests::player_in_a_frame();
        player.stream.tiles_in_frame = tiles_in_frame;
        player.renderer.render_texture(TARGET, 64, 64);
        let answers = Answers::default();
        let seen = answers.clone();
        player.tile_out = Some(Box::new(move |ticket, _, _, pixels: &[u8]| {
            seen.borrow_mut().push((ticket, pixels.first_chunk().copied()))
        }));
        (player, answers)
    }

    /// The game draws a tile of one colour into [`TARGET`] and asks for its copy.
    fn tile(player: &mut Player, ticket: u32, [r, g, b]: [f64; 3]) {
        const FORMAT_A8R8G8B8: u32 = 21;
        let texture = 0x200 + ticket;
        // The texture of the tile as the plugin makes it, before the copy.
        let size = wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        };
        let object = player.renderer.device.counted_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        player.renderer.texture_objects.insert(texture, (object, FORMAT_A8R8G8B8));
        player.items.push(Item::Target(Some(TARGET)));
        // The alpha of the target is not 1: the copy makes it 1.
        player
            .items
            .push(Item::Clear(Some(wgpu::Color { r, g, b, a: 0.0 }), None, None));
        player.copy_tile(ticket, TARGET, texture);
    }

    fn wait_and_deliver(player: &mut Player) {
        player
            .renderer
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device waits");
        player.deliver_tiles();
    }

    const RED: [f64; 3] = [1.0, 0.0, 0.0];
    const GREEN: [f64; 3] = [0.0, 1.0, 0.0];
    const BLUE: [f64; 3] = [0.0, 0.0, 1.0];

    /// Three tiles that the game draws into one rendered texture in one frame: no copy goes to
    /// the GPU before the frame's end, and each tile has its own picture. A stream without the
    /// header bit gets a flush at each copy. Needs a GPU:
    /// `cargo test -- --ignored tiles_of_a_frame` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_tiles_of_a_frame_keep_their_own_pictures_with_one_submit() {
        for tiles_in_frame in [true, false] {
            let (mut player, answers) = player_with_a_target(tiles_in_frame);
            tile(&mut player, 1, RED);
            tile(&mut player, 2, GREEN);
            tile(&mut player, 3, BLUE);
            assert_eq!(player.tile_reads.len(), if tiles_in_frame { 0 } else { 3 });
            assert_eq!(player.renderer.counts.flush_splits, if tiles_in_frame { 0 } else { 3 });
            player.end_frame(|_| ());
            wait_and_deliver(&mut player);
            assert_eq!(
                *answers.borrow(),
                [
                    (1, Some([0, 0, 255, 255])),
                    (2, Some([0, 255, 0, 255])),
                    (3, Some([255, 0, 0, 255]))
                ]
            );
        }
    }

    /// An extension that draws the tile of one cell in blue, and no other.
    struct Tiles {
        /// The cell of the next tile record, as the stream gave it.
        cell: Option<[i32; 2]>,
    }

    const DRAWN: [i32; 2] = [3, -4];

    impl Extension for Tiles {
        fn before_world(&mut self, _: &SceneView, _: &mut wgpu::RenderPass<'static>, _: &mut dyn Replay) -> bool {
            false
        }

        fn data(&mut self, _id: u32, bytes: &[u8]) {
            self.cell = Some([bytes[0] as i8 as i32, bytes[1] as i8 as i32]);
        }

        fn take_map_tile(&mut self) -> Option<[i32; 2]> {
            self.cell.take()
        }

        fn draw_map_tile(
            &mut self,
            scene: &SceneView,
            cell: [i32; 2],
            size: (u32, u32),
            encoder: &mut wgpu::CommandEncoder,
        ) -> Option<wgpu::TextureView> {
            assert_eq!(size, (64, 64));
            if cell != DRAWN {
                return None;
            }
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let texture = crate::target_texture(scene.device, 64, 64, wgpu::TextureFormat::Rgba8Unorm, usage);
            let view = texture.counted_view(&Default::default());
            let [r, g, b] = BLUE;
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 0.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            Some(view)
        }
    }

    /// Of three tiles in a frame the extension draws one; the one that it does not draw and the
    /// one that it was not asked for have the picture of the game. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_tiles_of_a_frame_can_be_of_the_extension() {
        let (mut player, answers) = player_with_a_target(true);
        player.extension = Some(Box::new(Tiles { cell: None }));
        let record = |player: &mut Player, cell: [i32; 2]| {
            let bytes = cell.map(|c| c as i8 as u8);
            player.extension.as_mut().expect("the extension").data(0, &bytes);
        };
        record(&mut player, DRAWN);
        tile(&mut player, 1, RED);
        record(&mut player, [0, 0]);
        tile(&mut player, 2, GREEN);
        tile(&mut player, 3, RED);
        player.end_frame(|_| ());
        wait_and_deliver(&mut player);
        assert_eq!(
            *answers.borrow(),
            [
                (1, Some([255, 0, 0, 255])),
                (2, Some([0, 255, 0, 255])),
                (3, Some([0, 0, 255, 255]))
            ]
        );
        assert_eq!(player.renderer.counts.tiles_of_extension, 1);
        assert_eq!(player.renderer.counts.tiles_not_drawn, 1);
    }

    /// The game waits for a tile before the frame's end: after the plugin's flush the pixels come.
    /// Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_tiles_of_a_frame_come_after_a_flush() {
        let (mut player, answers) = player_with_a_target(true);
        tile(&mut player, 1, RED);
        wait_and_deliver(&mut player);
        assert!(answers.borrow().is_empty(), "the copy waits for the frame");
        player.flush_split(Some(super::super::split::Touch::default()), |_| ());
        wait_and_deliver(&mut player);
        assert_eq!(*answers.borrow(), [(1, Some([0, 0, 255, 255]))]);
        tile(&mut player, 2, GREEN);
        player.end_frame(|_| ());
        wait_and_deliver(&mut player);
        assert_eq!(answers.borrow()[1..], [(2, Some([0, 255, 0, 255]))]);
    }

    /// A copy whose frame does not run gets the answer "no pixels", so the game does not wait for
    /// it. Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_tiles_of_a_frame_that_does_not_run_get_no_pixels() {
        let (mut player, answers) = player_with_a_target(true);
        tile(&mut player, 1, RED);
        player.encoder = None;
        player.run_items();
        assert_eq!(*answers.borrow(), [(1, None)]);
        assert!(player.tile_reads.is_empty());
    }
}
