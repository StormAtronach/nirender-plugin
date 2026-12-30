//! The frame and the pass of [`Player`]: begin, the targets, the draws into the pass, the end
//! and the pictures. The struct is in lib.rs; the other concerns are beside this file.

use crate::objects::CreateView;
use crate::player::WaterPlaneState;
use crate::*;

impl Player {
    pub(crate) fn new(renderer: Renderer) -> Player {
        let point = Rc::new(output_pass::EightBitPoint::new(&renderer.device, renderer.texture_format));
        let stored_copy = picture::StoredCopy::new(&renderer.device);
        let scene_clamp = scene_clamp::SceneClamp::new(&renderer.device, renderer.scene_format, renderer.depth_format);
        Player {
            renderer,
            point,
            stored_copy,
            scene_clamp,
            instances: FxHashMap::default(),
            instance_made: FxHashMap::default(),
            by_geometry: FxHashMap::default(),
            move_check: None,
            retained: RetainedSet::new(),
            land_grid: land_grid::LandGrid::new(),
            retained_values: None,
            fog_off_color: 0,
            table_shaded: None,
            lights_drawn: None,
            shade_frame: None,
            shade_last: None,
            views: engine::views::Views::default(),
            target_plan: plan::Plan::default(),
            stream: Stream {
                view: [0.0; 16],
                projection: [0.0; 16],
                viewport: None,
                back_buffer: true,
                origin: None,
                position: [0.0; 3],
                frustum: [0.0; 6],
                interior: false,
                like_exterior: true,
                sky_hidden: false,
                fog_range: None,
                object_class: 0,
                sky: None,
                clouds: false,
                // D3DFILL_SOLID is 3.
                shape: ShapeFacts {
                    geometry: 0,
                    fvf: 0,
                    stride: 0,
                    world: [0.0; 16],
                    relative: false,
                    material: [0.0; 17],
                    ambient: 0,
                    lights: Vec::new(),
                },
                shape_fog: None,
                fog: [0; 4],
                shape_bones: None,
                shape_keeps: false,
                shape_queued: false,
                world_walk: false,
                queue_flush: false,
                tiles_in_frame: false,
                envmap_lit: false,
                wireframe: false,
            },
            encoder: None,
            pass: None,
            pending: None,
            color: None,
            depth: None,
            back_buffer: None,
            back_view: None,
            ms_color: None,
            ms_depth: None,
            back_kept: None,
            pass_samples: 1,
            sent_in_part: false,
            last_picture: None,
            reply: None,
            tile_out: None,
            tile_reads: Vec::new(),
            tiles_queued: Vec::new(),
            tile_pipelines: FxHashMap::default(),
            tile_losses_told: Vec::new(),
            shots: Vec::new(),
            early_pictures: Vec::new(),
            overlay_record: None,
            gamma_ramp: None,
            gamma_new: false,
            gone_geometries: Default::default(),
            gone_materials: Vec::new(),
            gone_materials_new: false,
            film_shot: None,
            film_draws: 0,
            extension: None,
            land_blend: LandBlendMode::Off,
            items: Vec::new(),
            world_draws: Vec::new(),
            held_draws: Vec::new(),
            taken: Vec::new(),
            held_sorted_wait: Vec::new(),
            frame_lights: Vec::new(),
            frame_bones: Vec::new(),
            vertex_world: crate::lights::VertexWorld::default(),
            world_space_scene: None,
            frame_instances: Vec::new(),
            parameters: None,
            particle_answers_last: Default::default(),
            plan: plan::Plan::default(),
            frame_sorted: Vec::new(),
            world_end_facts: None,
            table_cast_ran: false,
            takes: 0,
            shadow_reach: 0.0,
            shadow_sweep: [0.0; 3],
            actor_shadow_distance: 0.0,
            water_plane: Default::default(),
            world_prepared: false,
            view_world_begun: false,
            view_sky_seen: false,
            view_scene_draws: [0; 2],
            view_early_draws: 0,
            world_matrices: None,
            world_start_view: None,
            world_sun: None,
            retained_sun: None,
            world_sun_logged: 0,
            world_ambient: [0.0; 3],
            target: None,
            wants_texture: false,
            pass_target: None,
            target_size: (0, 0),
            target_scale: (1.0, 1.0),
            viewport: None,
            before: None,
            before_kept: false,
            picture_copy: None,
            depth_copy: None,
            post_copies: Vec::new(),
            world_depth: None,
            world_depth_kept: false,
            blend_depth: Default::default(),
            late_before: None,
            late_after: None,
            late_depth: None,
            world_depth_projection: None,
            first_person_drawn: false,
            shadow_casters_drawn: false,
            shadow_casters_before: false,
            before_blends_sent: false,
            before_depth: None,
            before_depth_kept: false,
            main_view: None,
            normal_targets: None,
            moving_targets: None,
            still_depth: None,
            still_depth_kept: false,
            mark_times: [0; TIME_COUNT],
            mark_frames: 0,
            mark_draws: 0,
            mark_runs: 0,
            mark_gpu: Default::default(),
            mark_errors: 0,
            bound: BoundGroups::default(),
            pass_pipeline: None,
            pass_stencil: None,
            pass_vertices: None,
            pass_indexes: None,
            pass_shared: false,
            pass_arrays: None,
            small_arrays: None,
            small_copy: None,
            frame_change: Some("the first frame"),
            phase_world: false,
            phase_posted: false,
            run_args: Vec::new(),
            frame_args: Vec::new(),
            size: (0, 0),
            frame_size: (0, 0),
        }
    }

    /// Asks for a pass on the targets of the frame: it draws on what is there, or it clears
    /// first. The pass begins at its first draw ([`Player::begin_pass`]). A pass asked for
    /// before on the same targets that has not begun gives its clears to this one.
    pub(crate) fn open_pass(
        &mut self,
        clear_color: Option<wgpu::Color>,
        clear_depth: Option<f32>,
        clear_stencil: Option<u32>,
    ) {
        let rendered = self.pass_target.and_then(|handle| self.renderer.targets.get(&handle));
        // A texture that the game draws into has one sample; the targets of the frame have
        // `Renderer::samples`, and the pass resolves its colour into the back buffer.
        let scale = rendered.map_or((1.0, 1.0), RenderTexture::scale);
        let views = match rendered {
            Some(texture) => Some((texture.view.clone(), texture.depth.clone(), texture.size, None, 1)),
            None => self
                .color
                .clone()
                .zip(self.depth.clone())
                .map(|(color, depth)| (color, depth, self.frame_size, self.back_view.clone(), self.renderer.samples)),
        };
        let carried = match (&views, self.pending.as_ref()) {
            (Some((color, depth, ..)), Some(pending))
                if Rc::ptr_eq(color, &pending.color) && Rc::ptr_eq(depth, &pending.depth) =>
            {
                self.pending.take()
            }
            _ => None,
        };
        self.close_pass();
        let (Some((color, depth, size, resolve, samples)), true) = (views, self.encoder.is_some()) else {
            return;
        };
        self.target_size = size;
        self.target_scale = scale;
        self.pass_samples = samples;
        self.pending = Some(PendingPass {
            color,
            depth,
            resolve,
            clear_color: clear_color.or(carried.as_ref().and_then(|c| c.clear_color)),
            clear_depth: clear_depth.or(carried.as_ref().and_then(|c| c.clear_depth)),
            clear_stencil: clear_stencil.or(carried.as_ref().and_then(|c| c.clear_stencil)),
        });
        self.forget_bound();
    }

    /// Begins the pass that was asked for ([`Player::open_pass`]), if it has not begun. Call
    /// it before a draw into `pass`.
    pub(crate) fn begin_pass(&mut self) {
        let Some(pending) = self.pending.take().filter(|_| self.encoder.is_some()) else {
            return;
        };
        let stamps = self.renderer.timing.as_mut().and_then(Timing::next_pass);
        let pass = self
            .encoder
            .as_mut()
            .unwrap()
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("game pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pending.color,
                    depth_slice: None,
                    resolve_target: pending.resolve.as_deref(),
                    ops: wgpu::Operations {
                        load: pending.clear_color.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &pending.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: pending.clear_depth.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: pending.clear_stencil.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    }),
                }),
                timestamp_writes: stamps.map(|index| wgpu::RenderPassTimestampWrites {
                    query_set: &self.renderer.timing.as_ref().unwrap().set,
                    beginning_of_pass_write_index: Some(2 * index),
                    end_of_pass_write_index: Some(2 * index + 1),
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        self.pass = Some(pass);
        self.forget_bound();
        self.apply_viewport();
    }

    /// Ends the pass on the game's targets, with the run of draws that is open. A pass that
    /// has not begun begins and ends here when it clears; else nothing of it remains. A pass with
    /// samples clamps the scene before its resolve ([`Player::clamp_before_resolve`]).
    pub(crate) fn close_pass(&mut self) {
        if self.pending.as_ref().is_some_and(PendingPass::clears) {
            self.begin_pass();
        }
        self.pending = None;
        if let Some(pass) = self.pass.as_mut() {
            flush_run(pass, &mut self.renderer, &mut self.run_args, &mut self.frame_args);
        }
        self.clamp_before_resolve();
        drop(self.pass.take());
    }

    /// A pass on the game's targets is open or asked for.
    pub(crate) fn pass_wanted(&self) -> bool {
        self.pass.is_some() || self.pending.is_some()
    }

    /// With more than one sample: writes the back buffer into the multisampled colour target,
    /// after a write of the back buffer outside the pass ([`Extension::post`]). The pass stays
    /// closed. Nothing with one sample.
    pub(crate) fn load_color(&mut self) {
        if self.back_view.is_none() {
            crate::pass_report::note_skipped(crate::multisample::COLOUR_LOAD, "no back buffer");
            return;
        }
        self.close_pass();
        let (Some(multisample), Some(source), Some(target), Some(encoder)) = (
            self.renderer.multisample.as_mut(),
            self.back_view.as_ref(),
            self.color.as_ref(),
            self.encoder.as_mut(),
        ) else {
            let reason = if self.renderer.multisample.is_none() {
                "one sample"
            } else {
                "no target or no frame in progress"
            };
            crate::pass_report::note_skipped(crate::multisample::COLOUR_LOAD, reason);
            return;
        };
        multisample.load_color(&self.renderer.device, encoder, source, target);
        self.renderer.counts.picture_copies += 1;
    }

    /// Ends the run of draws that is open in the pass, if any.
    pub(crate) fn end_run(&mut self) {
        if let Some(pass) = self.pass.as_mut() {
            flush_run(pass, &mut self.renderer, &mut self.run_args, &mut self.frame_args);
        }
    }

    /// The state of the pass is not known: a new pass, or one that the extension drew into.
    pub(crate) fn forget_bound(&mut self) {
        self.bound.forget();
        self.pass_pipeline = None;
        self.pass_stencil = None;
        self.pass_vertices = None;
        self.pass_indexes = None;
        self.pass_shared = false;
        self.pass_arrays = None;
    }

    /// Gives the viewport of the stream to the pass, cut to the size of the targets. The
    /// stream's viewport is in the size that the game asked for; a texture made smaller takes it
    /// scaled.
    pub(crate) fn apply_viewport(&mut self) {
        let viewport = self.viewport_now();
        if let (Some(pass), Some(viewport)) = (self.pass.as_mut(), viewport) {
            viewport.apply(pass);
        }
    }

    /// The viewport of the stream for the pass, cut to the size of the targets: x, y, width,
    /// height and the depth range. [`None`] without a viewport or when the cut leaves less than
    /// a pixel.
    pub(crate) fn viewport_now(&self) -> Option<Viewport> {
        let (rectangle, range) = self.viewport?;
        let (sx, sy) = self.target_scale;
        let rectangle = [rectangle[0] * sx, rectangle[1] * sy, rectangle[2] * sx, rectangle[3] * sy];
        let (width, height) = (self.target_size.0 as f32, self.target_size.1 as f32);
        let (x, y) = (
            rectangle[0].min(width - 1.0).max(0.0),
            rectangle[1].min(height - 1.0).max(0.0),
        );
        let (w, h) = (rectangle[2].min(width - x), rectangle[3].min(height - y));
        (w >= 1.0 && h >= 1.0).then_some(Viewport([x, y, w, h], range))
    }

    /// Starts a frame that draws into these targets. Until the next start, the records
    /// change only the state and the resources. With `keep`, the frame starts with the
    /// picture that is in the colour target: the game can read the last frame before it
    /// clears the target.
    pub(crate) fn begin_frame(&mut self, color: &wgpu::Texture, depth: Rc<wgpu::TextureView>, keep: bool) {
        let clock = ticks::Clock::now();
        let inside_before = sum_except(&self.renderer.counts.times, TIME_BEGIN);
        self.frame_size = (color.width(), color.height());
        // A text of the world shader that failed gives way to the extension's next one here,
        // between two frames (W317).
        self.renderer.settle_world_shader(self.extension.as_deref_mut());
        self.renderer.begin_frame_stage_shaders();
        self.lose_waiting_tiles();
        self.items.clear();
        self.tiles_queued.clear();
        self.frame_lights.clear();
        self.renderer.extension_lights.clear();
        self.frame_bones.clear();
        self.frame_instances.clear();
        self.frame_instances.push(Instance {
            world: IDENTITY,
            record: [0; 4],
        });
        let laid_out = self.renderer.begin_frame_arrays();
        self.renderer.begin_frame_particles();
        if laid_out {
            self.renderer.pin_into_frame();
        }
        // The land grid's slots before the first draw (W811).
        self.land_grid.take_slots(&mut self.renderer, self.land_blend);
        self.retained_settle_late();
        self.renderer.scene_slots_used = 1;
        // The table's casts write their arguments from the start of their buffer again: the
        // last frame's calls were submitted before this frame's writes.
        self.renderer.cast_args_used = 0;
        // The scene record of the last frame stays until the next one comes: the world's
        // facts are taken at the world's start, before the walk's record of the frame. Do not
        // clear it here. A stream without the record keeps None.
        self.run_args.clear();
        self.frame_args.clear();
        self.renderer.indirect_written = 0;
        self.parameters = None;
        self.plan.frame_start();
        self.target_plan.frame_start();
        self.views.frame_start();
        self.retained.clear_shown();
        self.retained.free_unused_buckets();
        self.renderer.counts.view_times.frame_start(self.renderer.counts.frames);
        self.renderer.counts.close_write_frame();
        // The shade of the last frame, for a view of another camera before any view of the
        // world camera in this one.
        if let Some(shade) = self.shade_frame.take() {
            self.shade_last = Some(shade);
        }
        self.picture_start();
        self.target = None;
        self.pass_target = None;
        self.stream.fog_range = None;
        self.stream.sky = None;
        self.stream.back_buffer = true;
        self.sent_in_part = false;
        let mut encoder = self.renderer.device.create_command_encoder(&Default::default());
        if let Some(timing) = self.renderer.timing.as_mut() {
            timing.begin(&mut encoder);
        }
        self.encoder = Some(encoder);
        // The ranges of the geometry replaced or gone in the frame before: the GPU is done with
        // it. No slot of the table may hold them after this.
        self.orphans_of_gone_geometry();
        // The textures freed in the frame before: its items, which ran at its end, are done.
        self.renderer.drop_gone_textures();
        // The levels of one-level block textures, within the budget of a frame (W755). The
        // copies go before the frame's draws in this encoder.
        if let Some(encoder) = self.encoder.as_mut() {
            self.renderer.run_made_levels(encoder);
        }
        self.drop_gone_materials();
        for range in std::mem::take(&mut self.renderer.retired) {
            self.renderer.vertex_pool.give(&range);
        }
        for range in std::mem::take(&mut self.renderer.retired_indexes) {
            self.renderer.index_pool.give(&range);
        }
        for range in std::mem::take(&mut self.renderer.retired_influences) {
            self.renderer.influences.give(range);
        }
        self.renderer.geometry_frame = self.renderer.geometry_frame.wrapping_add(1).max(1);
        self.renderer.record_staging.clear();
        self.renderer.record_count = 0;
        self.renderer.record_written = 0;
        self.renderer.record_extras = 0;
        self.renderer.instance_extras = 0;
        if self.back_kept.as_ref().is_none_or(|(kept, _)| kept != color) {
            self.back_kept = Some((color.clone(), Rc::new(color.counted_view(&Default::default()))));
        }
        let back_view = Rc::clone(&self.back_kept.as_ref().unwrap().1);
        self.back_buffer = Some(color.clone());
        if self.renderer.samples > 1 {
            // The draws go into the multisampled targets; the colour resolves into the back
            // buffer at the end of each pass. The multisampled colour keeps the last frame
            // between the frames, so a frame that keeps the picture starts from it.
            let (width, height) = (color.width(), color.height());
            if self
                .ms_color
                .as_ref()
                .is_none_or(|(ms, _)| (ms.width(), ms.height(), ms.format()) != (width, height, color.format()))
            {
                let ms_color = multisampled_texture(
                    &self.renderer.device,
                    width,
                    height,
                    color.format(),
                    wgpu::TextureUsages::RENDER_ATTACHMENT,
                    self.renderer.samples,
                );
                let view = Rc::new(ms_color.counted_view(&Default::default()));
                self.ms_color = Some((ms_color, view));
                self.ms_depth = Some(DepthTarget::new(multisampled_texture(
                    &self.renderer.device,
                    width,
                    height,
                    self.renderer.depth_format,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    self.renderer.samples,
                )));
            }
            self.color = Some(Rc::clone(&self.ms_color.as_ref().unwrap().1));
            self.depth = Some(Rc::new(self.ms_depth.as_ref().unwrap().whole.clone()));
            self.back_view = Some(back_view);
        } else {
            self.color = Some(back_view);
            self.depth = Some(depth);
            self.back_view = None;
        }
        if keep {
            self.open_pass(None, None, None);
        } else {
            self.open_pass(Some(wgpu::Color::BLACK), Some(depth::clear(1.0)), Some(0));
        }
        let inside_after = sum_except(&self.renderer.counts.times, TIME_BEGIN);
        self.renderer.counts.times[TIME_BEGIN] += clock.elapsed().saturating_sub(inside_after - inside_before);
    }

    /// Starts the state of one picture of the back buffer: at the frame's start, and at the
    /// first world scene after a read of the back buffer ([`plan::Step::NewPicture`]), where the
    /// game draws a second picture before its Present. The plan resets itself. The GPU frame
    /// stays: the encoder, the scene slots, the frame's arrays and the extension's answers.
    /// A field that this function resets also goes into `picture_state` of the tests below
    /// (and into `dirty` when a test can fill it): the test of W166 checks only that list.
    pub(crate) fn picture_start(&mut self) {
        self.world_draws.clear();
        self.world_prepared = false;
        self.held_draws.clear();
        self.taken.clear();
        // No flush of the picture came to its place: nothing drew it.
        let lost = sorted_lost(
            self.held_sorted_wait.len(),
            self.frame_sorted.iter().map(|entry| entry.0.kind()),
        );
        self.renderer.counts.held_sorted_lost += lost.held;
        self.renderer.counts.draws_sorted_lost += lost.draws;
        self.renderer.counts.places_sorted_lost += lost.tables;
        self.held_sorted_wait.clear();
        self.frame_sorted.clear();
        self.world_end_facts = None;
        self.table_cast_ran = false;
        self.water_plane = WaterPlaneState::default();
        self.phase_world = false;
        self.phase_posted = false;
        self.world_matrices = None;
        self.world_start_view = None;
        self.world_depth_kept = false;
        self.still_depth_kept = false;
        self.world_depth_projection = None;
        self.first_person_drawn = false;
        self.shadow_casters_before = std::mem::take(&mut self.shadow_casters_drawn);
        self.before_blends_sent = false;
        self.before_depth_kept = false;
        self.main_view = None;
        self.before_kept = false;
    }

    /// Sends the commands of the frame up to now to the GPU. The frame goes on after `between`.
    /// With `touch` in a drawn frame, the items of the back buffer stay queued, and the runs into
    /// textures go ahead where they may ([`super::split`]). `touch` names the rendered textures
    /// that `between` reads and writes; without it every item runs.
    pub(crate) fn flush_split<T>(
        &mut self,
        touch: Option<super::split::Touch>,
        between: impl FnOnce(&mut Player) -> T,
    ) -> T {
        let held = match split_touch(touch, self.drawing()) {
            Some(touch) => self.run_items_split(&touch),
            None => {
                self.run_items();
                Vec::new()
            }
        };
        let in_frame = self.drawing();
        self.close_pass();
        if let Some(mut encoder) = self.encoder.take() {
            // The end of this part of the frame for its GPU time (W635); the next part begins
            // in the new encoder below.
            if in_frame {
                if let Some(timing) = self.renderer.timing.as_mut() {
                    timing.part_end(&mut encoder);
                }
            }
            // The first part of a frame: the back buffer has the last complete picture
            // until these commands run. A copy of it stays for the window (see
            // `shown_picture`).
            let copy = (in_frame && !std::mem::replace(&mut self.sent_in_part, true))
                .then(|| self.keep_picture())
                .flatten();
            self.renderer.upload_indirect(&self.frame_args);
            crate::gpu::submit(
                &self.renderer.queue,
                self.renderer
                    .commands
                    .take()
                    .into_iter()
                    .chain(copy)
                    .chain([encoder.finish()]),
            );
        }
        let result = between(self);
        if in_frame {
            let mut encoder = self.renderer.device.create_command_encoder(&Default::default());
            if let Some(timing) = self.renderer.timing.as_mut() {
                timing.part_begin(&mut encoder);
            }
            self.encoder = Some(encoder);
            self.open_pass(None, None, None);
        }
        if !held.is_empty() {
            let after = std::mem::replace(&mut self.items, held);
            self.items.extend(after);
        }
        result
    }

    /// The commands that copy the back buffer into `last_picture`. Its reader, the gamma pass of
    /// the window, clamps each channel to 0..1 before the ramp (`output_pass::Gamma::draw`), so values
    /// above 1 of the float scene need no clamp before the copy (W766).
    pub(crate) fn keep_picture(&mut self) -> Option<wgpu::CommandBuffer> {
        let source = self.back_buffer.as_ref()?;
        let (width, height) = (source.width(), source.height());
        if self
            .last_picture
            .as_ref()
            .is_none_or(|kept| (kept.width(), kept.height()) != (width, height))
        {
            // The gamma pass of the window reads it as a texture (`output_pass::Gamma::draw`).
            let usage = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING;
            self.last_picture = Some(target_texture(&self.renderer.device, width, height, source.format(), usage));
        }
        let mut encoder = self.renderer.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(
            source.as_image_copy(),
            self.last_picture.as_ref()?.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Some(encoder.finish())
    }

    /// The last complete picture of the game: the back buffer, or the copy from before the
    /// frame in progress when a part of that frame is in the back buffer.
    pub(crate) fn shown_picture(&self) -> Option<&wgpu::Texture> {
        if self.sent_in_part {
            self.last_picture.as_ref()
        } else {
            self.back_buffer.as_ref()
        }
    }

    /// The pixels of a rendered texture, or of the back buffer through the 8-bit point
    /// ([`output_pass::EightBitPoint`]) with the handle 0: the width,
    /// the height and 4 bytes for each pixel, blue first. A rendered texture gives them at the
    /// size that the game asked for, also when the texture is smaller ([`target_size`]).
    pub(crate) fn read_pixels(&mut self, handle: u32) -> Option<(u32, u32, Vec<u8>)> {
        let (texture, asked) = match handle {
            0 => (self.back_buffer.clone()?, None),
            _ => {
                let target = self.renderer.targets.get(&handle)?;
                (
                    target.texture.clone(),
                    Some(target.asked).filter(|&asked| asked != target.size),
                )
            }
        };
        // The back buffer is read through the 8-bit point, which samples it; a rendered texture
        // has the texture format already and is copied.
        let through_point = handle == 0;
        let needs = if through_point {
            wgpu::TextureUsages::TEXTURE_BINDING
        } else {
            wgpu::TextureUsages::COPY_SRC
        };
        if !texture.usage().contains(needs) {
            return None;
        }
        let (width, height) = (texture.width(), texture.height());
        let point = Rc::clone(&self.point);
        let blue_first = crate::picture::blue_first(if through_point { point.format() } else { texture.format() });
        // A read of the back buffer runs every item, and ends the picture: the game can draw
        // another one before its Present (`plan::Step::NewPicture`). A read of a rendered
        // texture can leave the back buffer's items queued.
        if handle == 0 {
            self.plan.back_buffer_read();
        }
        let touch = (handle != 0).then(|| super::split::Touch {
            reads: vec![handle],
            writes: Vec::new(),
        });
        self.flush_split(touch, |player| {
            let device = player.renderer.device.clone();
            let mut encoder = device.create_command_encoder(&Default::default());
            let source = if through_point {
                point.through(&device, &mut encoder, &texture)
            } else {
                texture.clone()
            };
            let (buffer, row) = copy_picture(&device, &mut encoder, &source, width, height);
            player.renderer.upload_indirect(&player.frame_args);
            crate::gpu::submit(
                &player.renderer.queue,
                player.renderer.commands.take().into_iter().chain([encoder.finish()]),
            );
            // A device lost before or during the read: no pixels, and the game gets a width of 0.
            let mapped_ok = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = mapped_ok.clone();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
                flag.store(result.is_ok(), std::sync::atomic::Ordering::Release)
            });
            if !crate::gpu::poll(&device, wgpu::PollType::wait_indefinitely())
                || !mapped_ok.load(std::sync::atomic::Ordering::Acquire)
            {
                return None;
            }
            let Ok(mapped) = buffer.slice(..).get_mapped_range() else {
                return None;
            };
            let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
            for y in 0..height as usize {
                pixels.extend_from_slice(&mapped[y * row..y * row + width as usize * 4]);
            }
            if !blue_first {
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            }
            player.renderer.counts.pixel_reads += 1;
            match asked {
                Some(asked) => Some((asked.0, asked.1, resample_nearest(&pixels, (width, height), asked))),
                None => Some((width, height, pixels)),
            }
        })
    }

    pub(crate) fn drawing(&self) -> bool {
        self.encoder.is_some()
    }

    /// Ends the frame and sends its commands to the GPU. `before_submit` can add commands,
    /// for example a copy of the picture.
    pub(crate) fn end_frame(&mut self, before_submit: impl FnOnce(&mut wgpu::CommandEncoder)) {
        crate::watchdog::phase(crate::watchdog::Phase::Items);
        self.post_item();
        self.run_items();
        // The pictures that an extension wants and did not get after its post-processing.
        if let Some(extension) = self.extension.as_mut() {
            self.shots
                .extend(extension.pictures().into_iter().map(|request| request.path));
        }
        let clock = ticks::Clock::now();
        self.close_pass();
        self.color = None;
        self.depth = None;
        self.back_view = None;
        self.renderer.counts.scene_clamps += self.scene_clamp.end_frame();
        if let Some(mut encoder) = self.encoder.take() {
            before_submit(&mut encoder);
            let renderer = &mut self.renderer;
            let slot = renderer
                .timing
                .as_mut()
                .and_then(|timing| timing.end(&renderer.device, &mut encoder, &mut renderer.counts));
            renderer.upload_indirect(&self.frame_args);
            // The passes are encoded at `finish`, not when they end.
            crate::watchdog::phase(crate::watchdog::Phase::Finish);
            let frame_commands = encoder.finish();
            crate::watchdog::phase(crate::watchdog::Phase::Submit);
            crate::gpu::submit(&renderer.queue, renderer.commands.take().into_iter().chain([frame_commands]));
            if let (Some(timing), Some(slot)) = (renderer.timing.as_ref(), slot) {
                timing.map(slot);
            }
            renderer.made_levels.after_submit();
        }
        // The early pictures come from the 8-bit point.
        let blue_first = crate::picture::blue_first(self.point.format());
        for (buffer, row, width, height, path) in std::mem::take(&mut self.early_pictures) {
            save_picture(&self.renderer.device, &buffer, row, width, height, blue_first, &path);
        }
        // The GPU objects of the frame (`objects`): a steady frame has no new content of the
        // game and no change of the extension, and must make none. The groups of the arrays
        // that a change of this frame dropped are made in it.
        self.renderer.make_dropped_array_groups();
        let extension_change = self.extension.as_mut().and_then(|extension| extension.frame_changed());
        let change = self.frame_change.take().or(extension_change);
        if let Some(line) = crate::objects::end_frame(change) {
            println!("{line}");
        }
        crate::pass_report::end_frame();
        self.renderer.counts.times[TIME_END] += clock.elapsed();
    }
}

/// A viewport of a pass: x, y, width and height in pixels, and the depth range.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Viewport([f32; 4], [f32; 2]);

impl Viewport {
    pub(crate) fn apply(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Viewport([x, y, w, h], [near, far]) = *self;
        pass.set_viewport(x, y, w, h, near, far);
    }

    /// x, y, width and height in pixels.
    pub(crate) fn area(&self) -> [f32; 4] {
        self.0
    }

    /// The pixels that the viewport covers in a target of `size`, as `[left, top, right,
    /// bottom]` with the right and the bottom outside.
    pub(crate) fn pixels(&self, size: (u32, u32)) -> [u32; 4] {
        let Viewport([x, y, w, h], _) = *self;
        let (left, top) = (x.floor() as u32, y.floor() as u32);
        let right = ((x + w).ceil() as u32).min(size.0);
        let bottom = ((y + h).ceil() as u32).min(size.1);
        [left.min(right), top.min(bottom), right, bottom]
    }
}

/// The entries that waited for a flush of the sorted queue and found none in their picture: the
/// held shapes (those of the stream wait in `held_sorted_wait`, those of the engine's path in
/// the queue), the blended draws of the engine's path and the places of the table's blends.
#[derive(Default, PartialEq, Eq, Debug)]
struct SortedLost {
    held: u64,
    draws: u64,
    tables: u64,
}

/// Counts what a picture's start drops from the sorted queue: `held_waiting` entries of
/// `held_sorted_wait` and the entries of `queue` by kind.
fn sorted_lost(held_waiting: usize, queue: impl Iterator<Item = WaitingKind>) -> SortedLost {
    let mut lost = SortedLost {
        held: held_waiting as u64,
        ..SortedLost::default()
    };
    for kind in queue {
        match kind {
            WaitingKind::Held => lost.held += 1,
            WaitingKind::Draw => lost.draws += 1,
            WaitingKind::Table => lost.tables += 1,
        }
    }
    lost
}

/// The textures of a flush that may leave the back buffer's items queued: a flush that names
/// what it reads and writes (`touch`) in a drawn frame. The main view's table then waits for
/// its list, which the plugin sends at the swap or just before a read of the back buffer; a
/// read of the back buffer names no textures and runs every item.
fn split_touch(touch: Option<super::split::Touch>, drawing: bool) -> Option<super::split::Touch> {
    touch.filter(|_| drawing)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{sorted_lost, split_touch, SortedLost};
    use crate::objects::{Create, CreateView};
    use crate::player::split::Touch;
    use crate::WaitingKind;

    #[test]
    fn a_waiting_draw_left_at_the_next_pictures_start_is_counted() {
        let queue = [WaitingKind::Draw, WaitingKind::Held, WaitingKind::Draw, WaitingKind::Draw];
        // Two held shapes of the stream wait beside the queue: they count as held, not as draws.
        assert_eq!(
            sorted_lost(2, queue.into_iter()),
            SortedLost {
                held: 3,
                draws: 3,
                tables: 0
            }
        );
        assert_eq!(sorted_lost(0, std::iter::empty()), SortedLost::default());
    }

    #[test]
    fn a_waiting_table_place_left_at_the_next_pictures_start_is_counted() {
        let queue = [WaitingKind::Table, WaitingKind::Draw, WaitingKind::Table, WaitingKind::Held];
        // The places of the table's blends count apart from the draws of the engine's path.
        assert_eq!(
            sorted_lost(0, queue.into_iter()),
            SortedLost {
                held: 1,
                draws: 1,
                tables: 2
            }
        );
    }

    #[test]
    fn the_flush_split_holds_the_back_buffer_items_with_the_list() {
        let read_of_a_texture = || {
            Some(Touch {
                reads: vec![5],
                writes: Vec::new(),
            })
        };
        assert!(split_touch(read_of_a_texture(), true).is_some());
        // A read of the back buffer runs every item, and so does a frame that is not drawn.
        assert!(split_touch(None, true).is_none());
        assert!(split_touch(read_of_a_texture(), false).is_none());
    }

    /// A player on a device of this machine, in a frame of a 64 x 64 back buffer.
    pub(crate) fn player_in_a_frame() -> crate::Player {
        player_in_a_frame_of(wgpu::TextureFormat::Rgba8Unorm, false)
    }

    /// A player as [`player_in_a_frame`], with a back buffer of `format` that a test can write.
    /// `keep`: the frame keeps the back buffer (no clear at its start).
    fn player_in_a_frame_of(format: wgpu::TextureFormat, keep: bool) -> crate::Player {
        let (renderer, _) = crate::Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        let mut player = crate::Player::new(renderer);
        let device = player.renderer.device.clone();
        let texture = |format, usage| {
            device.counted_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 64,
                    height: 64,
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
        };
        let attachment =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let color = texture(format, attachment | wgpu::TextureUsages::COPY_DST);
        let depth = texture(player.renderer.depth_format, attachment);
        player.begin_frame(&color, std::rc::Rc::new(depth.counted_view(&Default::default())), keep);
        player
    }

    /// The copy of the picture that the post chain reads (`Player::copy_picture`, the path of
    /// `post_process`; the water's refraction and the other reading calls take it too) follows
    /// the tone mode (W766, the Architect's ruling of 2026-12-14): a value of 2.0 in the float
    /// scene reaches the copy in a global mode, where the tone step at the end reads it, and
    /// reads as 1.0 in "mge". The null: the copy of 0dcabf5, through the store of "mge" in every
    /// mode, fails the global case.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_copy_of_the_picture_keeps_2_in_a_global_mode_and_reads_1_in_mge() {
        let (width, height) = (64u32, 64u32);
        let pixel: Vec<u8> = [2.0f32, 0.5, 3.0, 1.0]
            .into_iter()
            .flat_map(|value| half::f16::from_f32(value).to_le_bytes())
            .collect();
        let texels = pixel.repeat((width * height) as usize);
        for (tone_at_end, wanted) in [(false, [1.0f32, 0.5, 1.0, 1.0]), (true, [2.0, 0.5, 3.0, 1.0])] {
            // The frame keeps the back buffer: a clear at its start would come after the write.
            let mut player = player_in_a_frame_of(wgpu::TextureFormat::Rgba16Float, true);
            player.renderer.tone_at_end = tone_at_end;
            let back_buffer = player.back_buffer.clone().expect("the back buffer of the frame");
            player.renderer.queue.write_texture(
                back_buffer.as_image_copy(),
                &texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 8),
                    rows_per_image: Some(height),
                },
                back_buffer.size(),
            );
            // The copy texture of the player's own usage and COPY_SRC, so that the test reads it
            // back: copy_picture keeps a copy of the back buffer's size and format.
            let readable = crate::picture::target_texture(
                &player.renderer.device,
                width,
                height,
                back_buffer.format(),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
            );
            let readable_view = readable.counted_view(&Default::default());
            player.picture_copy = Some((readable, readable_view));
            player.copy_picture("picture: the test").expect("a copy of the picture");
            let copy = player.picture_copy.as_ref().expect("the copy").0.clone();
            let device = player.renderer.device.clone();
            let mut encoder = player.encoder.take().expect("the encoder of the frame");
            // The back buffer (the precondition: it holds the written values) and the copy.
            let readbacks: Vec<wgpu::Buffer> = [&back_buffer, &copy]
                .into_iter()
                .map(|texture| {
                    let readback = device.counted_buffer(&wgpu::BufferDescriptor {
                        label: Some("picture copy read"),
                        size: u64::from(width * height * 8),
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    });
                    encoder.copy_texture_to_buffer(
                        texture.as_image_copy(),
                        wgpu::TexelCopyBufferInfo {
                            buffer: &readback,
                            layout: wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(width * 8),
                                rows_per_image: Some(height),
                            },
                        },
                        texture.size(),
                    );
                    readback
                })
                .collect();
            player.renderer.queue.submit([encoder.finish()]);
            for readback in &readbacks {
                readback
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, |result| result.expect("the readback maps"));
            }
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            let pixels_of = |readback: &wgpu::Buffer| -> Vec<Vec<f32>> {
                let bytes = readback.slice(..).get_mapped_range().expect("the readback").to_vec();
                bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|pixel| {
                        pixel
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|pair| half::f16::from_le_bytes(*pair).to_f32())
                            .collect()
                    })
                    .collect()
            };
            let (scene, copied) = (pixels_of(&readbacks[0]), pixels_of(&readbacks[1]));
            let written = [2.0f32, 0.5, 3.0, 1.0];
            assert!(
                scene.iter().all(|got| *got == written),
                "tone at the end {tone_at_end}: the back buffer does not hold the written values; the first {:?}",
                scene[0]
            );
            let wrong = copied.iter().filter(|got| **got != wanted).count();
            assert_eq!(
                wrong, 0,
                "tone at the end {tone_at_end}: pixels other than {wanted:?}; the first {:?}",
                copied[0]
            );
        }
    }

    /// The start of a scene of the world camera into the back buffer, as the plugin sends it.
    fn begin_world_scene(player: &mut crate::Player) {
        let mut data = vec![0u8; 512];
        data[4..8].copy_from_slice(&crate::scene::SCENE_WORLD.to_le_bytes());
        data[20..24].copy_from_slice(&(crate::SCENE_BACK_BUFFER | crate::SCENE_WORLD_CAMERA).to_le_bytes());
        player.feed(crate::tag::SCENE_BEGIN, &data);
    }

    /// The state of a picture that [`crate::Player::picture_start`] resets, field by field.
    fn picture_state(player: &crate::Player) -> Vec<(&'static str, String)> {
        vec![
            ("world_draws", player.world_draws.len().to_string()),
            ("world_prepared", player.world_prepared.to_string()),
            ("held_draws", player.held_draws.len().to_string()),
            ("taken", player.taken.len().to_string()),
            ("held_sorted_wait", player.held_sorted_wait.len().to_string()),
            ("frame_sorted", player.frame_sorted.len().to_string()),
            ("world_end_facts", player.world_end_facts.is_some().to_string()),
            ("table_cast_ran", player.table_cast_ran.to_string()),
            ("water_plane.sent", player.water_plane.sent.to_string()),
            ("water_plane.ahead", format!("{:?}", player.water_plane.ahead)),
            ("water_plane.drawn", format!("{:?}", player.water_plane.drawn)),
            ("water_plane.slots", format!("{:?}", player.water_plane.slots)),
            ("water_plane.kept", player.water_plane.kept.len().to_string()),
            ("phase_world", player.phase_world.to_string()),
            ("phase_posted", player.phase_posted.to_string()),
            ("world_matrices", format!("{:?}", player.world_matrices)),
            ("world_start_view", format!("{:?}", player.world_start_view)),
            ("world_depth_kept", player.world_depth_kept.to_string()),
            ("world_depth_projection", format!("{:?}", player.world_depth_projection)),
            ("first_person_drawn", player.first_person_drawn.to_string()),
            ("shadow_casters_drawn", player.shadow_casters_drawn.to_string()),
            ("before_blends_sent", player.before_blends_sent.to_string()),
            ("before_depth_kept", player.before_depth_kept.to_string()),
            ("main_view", player.main_view.is_some().to_string()),
            ("before_kept", player.before_kept.to_string()),
        ]
    }

    /// The fields of [`picture_state`] that [`dirty`] fills: all but `taken` and
    /// `held_sorted_wait`, which hold shapes of an extension.
    const FILLED: usize = 23;

    /// Gives each field of the picture's state that a test can fill a value that a new picture
    /// does not have.
    fn dirty(player: &mut crate::Player) {
        let device = player.renderer.device.clone();
        let buffer = || {
            std::rc::Rc::new(device.counted_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::INDEX,
                mapped_at_creation: false,
            }))
        };
        player.world_draws.push(std::rc::Rc::new(crate::Draw {
            class: 0,
            world: true,
            key: crate::PipelineKey {
                fvf: 0,
                stride: 0,
                topology: 0,
                blend: [0; 3],
                depth: [0; 3],
                cull: 0,
                fill: 0,
                stencil: [0; 7],
                color_write: 0,
                samples: 1,
                target: crate::TARGET_SCENE,
                stages: 0,
                debug: 0,
                past_far: false,
                part: crate::data::DrawPart::Picture,
                glows: false,
            },
            stencil_reference: 0,
            data: bytemuck::Zeroable::zeroed(),
            origin: None,
            vertices: buffer(),
            indexes: buffer(),
            texture_handles: [0; crate::STAGES],
            sampler_values: [[0; 5]; crate::STAGES],
            blend_sphere: None,
            range: (0, 0),
            base_vertex: 0,
            instances: (0, 0),
            fog_view: None,
        }));
        player.world_prepared = true;
        player.held_draws.push(crate::Item::SortedBlends(9));
        player.frame_sorted.push((crate::Waiting::Table(7), 0));
        player.water_plane.sent = true;
        player.world_end_facts = Some(player.world_facts(false));
        player.table_cast_ran = true;
        player.water_plane.ahead = Some([1.0, 2.0, 3.0, 4.0]);
        player.water_plane.drawn = Some([5.0, 6.0, 7.0, 8.0]);
        player.water_plane.slots = Some([2, 3]);
        let view = crate::retained::RetainedView {
            scene_slot: 0,
            classes: !0,
            planes: [[0.0; 4]; 6],
            flip_cull: false,
            force_depth_test: false,
            target: None,
            samples: 1,
            split: None,
            land: false,
        };
        player.water_plane.kept.push((view, vec![(0, 0, 0, 0)]));
        player.main_view = Some(view);
        player.phase_world = true;
        player.phase_posted = true;
        player.world_matrices = Some(([2.0; 16], [3.0; 16]));
        player.world_start_view = Some(([4.0; 16], [5.0; 16]));
        player.world_depth_kept = true;
        player.world_depth_projection = Some([6.0; 16]);
        player.first_person_drawn = true;
        player.shadow_casters_drawn = true;
        player.before_blends_sent = true;
        player.before_depth_kept = true;
        player.before_kept = true;
    }

    /// The calls before the blends come one time in a picture: at the end of the world, before the
    /// held draws; or, when the picture before had shadow casters (solid, after the world's end),
    /// before the first item that blends. Without the extension's wish, never. Needs a GPU for the
    /// player's device only.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_calls_before_the_blends_come_one_time_and_after_the_solid_draws() {
        use crate::{plan::Step, Item};
        let order = |wanted: bool, casters: bool, steps: &[Step]| -> Vec<&'static str> {
            let mut player = player_in_a_frame();
            player.items.clear();
            player.plan.world_begun = true;
            player.shadow_casters_drawn = casters;
            player.picture_start();
            player.parameters = Some(crate::FrameParameters {
                before_blends: wanted,
                ..Default::default()
            });
            for step in steps {
                player.plan_step(*step);
            }
            let names = player.items.iter().map(|item| match item {
                Item::WorldEnd(_, true) => "world end with the calls",
                Item::WorldEnd(_, false) => "world end",
                Item::BeforeBlends(_) => "the calls",
                Item::SortedBlends(_) => "blends",
                _ => "other",
            });
            let names = names.collect();
            player.items.clear();
            names
        };
        let late = [Step::EndWorld, Step::SortedBlends(0), Step::SortedBlends(1)];
        assert_eq!(order(true, false, &late), ["world end with the calls", "blends", "blends"]);
        assert_eq!(order(true, true, &late), ["world end", "the calls", "blends", "blends"]);
        assert_eq!(order(false, false, &late), ["world end", "blends", "blends"]);
        let in_world = [Step::SortedBlends(0), Step::EndWorld];
        assert_eq!(order(true, false, &in_world), ["the calls", "blends", "world end"]);
    }

    /// The fields whose values differ between two states.
    fn differing(a: &[(&'static str, String)], b: &[(&'static str, String)]) -> Vec<&'static str> {
        a.iter().zip(b).filter(|(x, y)| x.1 != y.1).map(|(x, _)| x.0).collect()
    }

    /// W166 (gap G1 of the planted faults of form D): at the player's level, a read of the back
    /// buffer ends the picture, and the next world scene starts a new one. The feed's scene record
    /// gives the plan's [`crate::plan::Step::NewPicture`], and the player's state of the picture is
    /// that of a new picture: each field equals the field of a player whose frame began with the
    /// same world scene. A blend place of the table that waited is counted as lost. The null: a
    /// second world scene without the read keeps every value. Needs a GPU:
    /// `cargo test -- --ignored world_scene_after_a_read` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_world_scene_after_a_read_of_the_back_buffer_starts_a_new_picture() {
        let mut fresh = player_in_a_frame();
        begin_world_scene(&mut fresh);
        let new_picture = picture_state(&fresh);

        let mut player = player_in_a_frame();
        begin_world_scene(&mut player);
        dirty(&mut player);
        let filled = picture_state(&player);
        let shown = differing(&filled, &new_picture);
        assert_eq!(shown.len(), FILLED, "each filled field differs from a new picture: {shown:?}");

        // The null: another world scene of the same picture keeps the state.
        begin_world_scene(&mut player);
        assert_eq!(
            differing(&picture_state(&player), &filled),
            Vec::<&str>::new(),
            "no read, no new picture"
        );

        let lost = player.renderer.counts.places_sorted_lost;
        assert!(player.read_pixels(0).is_some(), "the read of the back buffer");
        // The read runs every item, and each run of the items sets `water_plane.ahead` from the frame
        // (`run_items_inner`): fill it again, so that only the new picture can reset it.
        player.water_plane.ahead = Some([1.0, 2.0, 3.0, 4.0]);
        begin_world_scene(&mut player);
        assert_eq!(
            differing(&picture_state(&player), &new_picture),
            Vec::<&str>::new(),
            "the state of a new picture"
        );
        assert_eq!(
            player.renderer.counts.places_sorted_lost,
            lost + 1,
            "the waiting place of the table"
        );
    }

    /// W78 2a: after a loss of the device, a read of the back buffer gives no pixels and makes no
    /// poll, as wgpu 31 ends the program at a poll of a lost device. The loss is planted
    /// (`gpu::test_loss` destroys the device). That does not make Vulkan answer "lost", so the
    /// test shows the missing poll, not the panic. The null: `gpu::poll` without its check of the
    /// loss polls, and the count moves. The loss is for the whole process, so the test runs in a
    /// child. Needs a GPU: `cargo test -- --ignored read_after_a_lost_device` in `host`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_read_after_a_lost_device_gives_no_pixels_and_no_poll() {
        crate::crash::tests::in_child_of(
            module_path!(),
            "a_read_after_a_lost_device_gives_no_pixels_and_no_poll_in_this_process",
        );
    }

    #[test]
    #[ignore = "loses the device of its process: run alone by a_read_after_a_lost_device_gives_no_pixels_and_no_poll"]
    fn a_read_after_a_lost_device_gives_no_pixels_and_no_poll_in_this_process() {
        let mut player = player_in_a_frame();
        let polls = crate::gpu::polls();
        assert!(player.read_pixels(0).is_some(), "the read before the loss");
        assert!(crate::gpu::polls() > polls, "the read before the loss polls");

        crate::gpu::test_loss(&player.renderer.device);
        assert!(crate::gpu::lost(), "the planted loss");
        let polls = crate::gpu::polls();
        assert!(player.read_pixels(0).is_none(), "no pixels after the loss");
        assert_eq!(crate::gpu::polls(), polls, "no poll after the loss");
    }
}
