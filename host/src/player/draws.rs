//! A draw of the game into the pass: its pipeline, its groups and its data (`draw`), and
//! the issue of a draw that the items hold (`issue`).

use crate::*;

impl Player {
    /// Puts a draw into the pass.
    pub(crate) fn issue(&mut self, draw: &Draw) {
        let view_range = draw.fog_view.and_then(|group| self.view_fog_range(group));
        let renderer = &mut self.renderer;
        let clock = ticks::Clock::now();
        // A world draw that blends and writes no depth (not the sky), with the call of a
        // class with a plane in the frame: on the far side before the call, on the side of
        // the camera after it. The call draws the other side again. A draw that writes depth
        // needs no split: the depth test of the call keeps it in front where it is.
        let side = match (self.split, self.plane_ahead) {
            (Some(plane), _) => Some(plane),
            (None, Some(plane)) => Some(plane.map(|v| -v)),
            (None, None) => None,
        };
        let split = draw.world && draw.translucent() && ReplayView::WORLD & (1 << draw.class.min(31)) != 0;
        // The instances of the frame come after the segment of the retained instances.
        let mut instances = (renderer.retained_instances as u32 + draw.instances.0, draw.instances.1);
        // A draw before the world or after the post chain into the back buffer takes the small
        // group of the arrays and the copy of its record with its slots in that group, made
        // before the upload of the frame (`mark_small_draws`).
        let mut small = self
            .small_arrays
            .as_ref()
            .filter(|_| self.small_copy.is_some() && self.pass_target.is_none());
        let mut copy = None;
        let mut copy_origin = 0;
        let mut key = draw.key;
        if let Some(plane) = side.filter(|_| split) {
            // A copy of the record with the plane, and instances that name it, now. The plane is
            // a fact of the stage key: the copy takes the key of its own record.
            let mut data = draw.data;
            data.clip_plane = plane_of_draw(plane, draw.origin);
            key.stages = renderer.stage_shaders.id_with_plane(&data, false);
            if let Some((_, remap)) = small {
                for stage in data.stages_mut() {
                    stage.slots[0] = remap.get(&stage.slots[0]).copied().unwrap_or(0);
                }
            }
            copy = Some(data);
        } else if let (Some(_), Some(first)) = (small, self.small_copy) {
            instances = (renderer.retained_instances as u32 + first, draw.instances.1);
        } else if let Some(data) = crate::replay::record_with_range(&draw.data, view_range) {
            // The fog is in no stage key, so the copy keeps the draw's. The two cases above do
            // not meet this one: the draw is not of the world, and it goes into a texture.
            copy = Some(data);
            copy_origin = 2;
        }
        if let Some(data) = copy {
            let (start, n) = (draw.instances.0 as usize, draw.instances.1 as usize);
            match renderer.copy_of_draw(&data, &self.frame_instances[start..start + n]) {
                Some(first) => {
                    renderer.counts.draw_copies[copy_origin] += 1;
                    renderer.counts.draw_copy_instances += n as u64;
                    instances = (first, draw.instances.1)
                }
                None => {
                    renderer.counts.no_record += 1;
                    // The record of the draw has the slots of the whole arrays.
                    small = None;
                }
            }
        }
        let arrays = match small {
            Some((group, _)) => group.clone(),
            None if renderer.tier == crate::request::TextureTier::C => {
                renderer.stage_group(draw.texture_handles, draw.sampler_values, self.pass_target)
            }
            None => renderer.array_group_for(self.pass_target),
        };
        let small = small.is_some();
        renderer.counts.times[TIME_DRAW_UPLOAD] += clock.elapsed();
        let clock = ticks::Clock::now();
        let Some(pipeline) = renderer.pipeline(key) else {
            renderer.counts.no_layout += 1;
            return;
        };
        renderer.counts.times[TIME_DRAW_GROUPS] += clock.elapsed();
        if self.pass_target.is_none() && key.blend[0] != 0 {
            self.clamp_before_draw(draw, key);
        }
        if self.t4.is_some() {
            self.t4_before_draw(draw, key);
        }
        self.begin_pass();
        let renderer = &mut self.renderer;
        let clock = ticks::Clock::now();
        let Some(pass) = self.pass.as_mut() else { return };
        // A change of the state ends the run that is open.
        let same = self.pass_pipeline.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, &pipeline))
            && self.pass_stencil == Some(draw.stencil_reference)
            && self
                .pass_vertices
                .as_ref()
                .is_some_and(|bound| Rc::ptr_eq(bound, &draw.vertices))
            && self
                .pass_indexes
                .as_ref()
                .is_some_and(|bound| Rc::ptr_eq(bound, &draw.indexes))
            && self.bound.is(0, Some(&renderer.frame_group))
            && self.pass_arrays.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, &arrays));
        if !same {
            flush_run(pass, renderer, &mut self.run_args, &mut self.frame_args);
        }
        let mut new_run = false;
        if !self.pass_pipeline.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, &pipeline)) {
            pass.set_pipeline(&pipeline);
            self.pass_pipeline = Some(pipeline.clone());
            new_run = true;
        }
        if self.pass_stencil != Some(draw.stencil_reference) {
            pass.set_stencil_reference(draw.stencil_reference);
            self.pass_stencil = Some(draw.stencil_reference);
            new_run = true;
        }
        renderer.counts.pipeline_runs += new_run as u32;
        // `MGE_XE_RUNS_DUMP=1`: a line for each draw, for a study of the runs offline.
        if renderer.runs_dump {
            println!(
                "run frame {} pipeline {:?} stencil {} world {} class {} scene {} blend {:?} depth {:?} textures {:?} samplers {:?} vertices {:?} indexes {:?} range {:?} instances {:?}",
                renderer.counts.frames,
                Rc::as_ptr(&pipeline),
                draw.stencil_reference,
                draw.world as u8,
                draw.class,
                if self.target.is_some() { self.target_plan.scene_kind } else { self.plan.scene_kind },
                draw.key.blend,
                draw.key.depth,
                draw.texture_handles,
                (0..STAGES).map(|stage| draw.data.stage(stage).slots[1]).collect::<Vec<_>>(),
                Rc::as_ptr(&draw.vertices),
                Rc::as_ptr(&draw.indexes),
                draw.range,
                instances
            );
        }
        self.bound.set(pass, 0, &renderer.frame_group);
        if !self.pass_arrays.as_ref().is_some_and(|bound| Rc::ptr_eq(bound, &arrays)) {
            pass.set_bind_group(1, &*arrays, &[]);
            crate::gpu::note_array_bind(if small {
                crate::gpu::BindOrigin::Small
            } else {
                crate::gpu::BindOrigin::Game
            });
            self.pass_arrays = Some(arrays);
        }
        if !self
            .pass_vertices
            .as_ref()
            .is_some_and(|bound| Rc::ptr_eq(bound, &draw.vertices))
        {
            pass.set_vertex_buffer(0, draw.vertices.slice(..));
            self.pass_vertices = Some(draw.vertices.clone());
        }
        if !self.pass_shared {
            // The defaults and the instances of the frame: the same buffers for every draw
            // of the pass. A draw takes its instances by the first instance of the draw.
            pass.set_vertex_buffer(1, renderer.defaults.slice(..));
            pass.set_vertex_buffer(2, renderer.instance_buffer.slice(..));
            self.pass_shared = true;
        }
        let (first, count) = draw.range;
        if !self
            .pass_indexes
            .as_ref()
            .is_some_and(|bound| Rc::ptr_eq(bound, &draw.indexes))
        {
            pass.set_index_buffer(draw.indexes.slice(..), wgpu::IndexFormat::Uint16);
            self.pass_indexes = Some(draw.indexes.clone());
        }
        if renderer.indirect && self.frame_args.len() + self.run_args.len() < renderer.indirect_capacity {
            // The draw joins the run; the run becomes one indirect call at its end.
            self.run_args.push(IndirectArgs {
                index_count: count,
                instance_count: instances.1,
                first_index: first,
                base_vertex: draw.base_vertex,
                first_instance: instances.0,
            });
        } else {
            if renderer.indirect {
                renderer.counts.indirect_over += 1;
            }
            flush_run(pass, renderer, &mut self.run_args, &mut self.frame_args);
            pass.draw_indexed(first..first + count, draw.base_vertex, instances.0..instances.0 + instances.1);
        }
        renderer.counts.times[TIME_DRAW_PASS] += clock.elapsed();
        renderer.counts.draws += 1;
    }

    /// The end of the sky's walk in the world camera's Click ([`EVENT_WORLD_WALK`]): the world
    /// of the frame starts here, from the engine's walk, not from a draw.
    pub(crate) fn world_walk(&mut self) {
        let (extension, in_back_buffer) = (self.extension.is_some(), self.stream.back_buffer && self.target.is_none());
        for step in self.plan_now().world_walk(extension, in_back_buffer) {
            self.plan_step(step);
        }
        // The world of a view of its own begins here too, in a texture as in the back buffer.
        self.begin_view_world();
        self.view_world_items();
    }

    /// The world of the scene in progress begins ([`Player::view_world_begun`]): at the walk
    /// event, at its first draw after the sky (or with the sky hidden), at its first place of
    /// the world, or at the scene's end.
    pub(crate) fn begin_view_world(&mut self) {
        self.view_world_begun = true;
    }

    /// A draw of the game in the scene in progress is a draw of its world that reaches the target
    /// before the world of the scene begins ([`crate::retained::world_draw_is_early`]). Only
    /// in a view of its own or in the world scene of the back buffer, where the full tier or the
    /// main view's parts start the world.
    fn is_early_world_draw(&self, sky: bool, sky_hidden: bool, walk_marked: bool, held: bool) -> bool {
        let world_scene =
            self.views.open().is_some() || (self.target.is_none() && self.plan.scene_kind == scene::SCENE_WORLD);
        let extension_world = self.extension.is_some() && world_scene;
        crate::retained::world_draw_is_early(
            extension_world,
            held,
            sky,
            sky_hidden,
            walk_marked,
            self.view_sky_seen,
            self.view_world_begun,
        )
    }

    /// The scene in progress starts its world for the extension (`at`): the draws of its world
    /// that reached the target before are counted, and the first cases go to the log. Each is
    /// a fault of the order: the extension's parts then draw over or under them. The depth
    /// clear at the tier's start stays.
    pub(crate) fn note_early_world_draws(&mut self, at: &'static str) {
        let early = self.view_early_draws;
        let counts = &mut self.renderer.counts;
        counts.early_checks += 1;
        if early == 0 {
            return;
        }
        counts.early_scenes += 1;
        counts.early_draws += u64::from(early);
        if counts.early_scenes <= EARLY_DRAW_LINES {
            let [draws, sky] = self.view_scene_draws;
            let into = self
                .target
                .map_or_else(|| String::from("the back buffer"), |handle| format!("texture {handle}"));
            println!("early world draws: frame {}, into {into}, at {at}: {early} draws of the world in the target before ({draws} draws in the scene so far, {sky} of the sky)", self.renderer.counts.frames);
        }
    }

    /// The end of the flush of the engine's main sorted queue ([`EVENT_QUEUE_FLUSHED`]): the
    /// sorted blends of the frame go here, and those of a view of its own in its scene.
    pub(crate) fn queue_flushed(&mut self) {
        let in_back_buffer = self.stream.back_buffer && self.target.is_none();
        for step in self.plan_now().queue_flushed(in_back_buffer) {
            self.plan_step(step);
        }
        if let Some(group) = self.views.queue_flushed().filter(|_| self.drawing()) {
            self.items.push(Item::ViewSorted(group));
        }
        // The grass of a view of its own goes after the sorted blends of the flush, as the main
        // view's grass goes after its blends.
        if let Some(group) = self.views.open() {
            self.view_tier_end_items(group, engine::views::TierPoint::Flush);
        }
    }

    /// The plan state of the scene in progress: the target group's while the game draws into a
    /// rendered texture, else the frame's.
    pub(crate) fn plan_now(&mut self) -> &mut plan::Plan {
        if self.target.is_some() {
            &mut self.target_plan
        } else {
            &mut self.plan
        }
    }

    /// The target of a scene from its record ([`SCENE_BACK_BUFFER`]): the renderer's target at
    /// `BeginPaint`. The back buffer ends a texture target of the calls; a texture that this
    /// program did not make takes the draws nowhere. A change of the calls' target is counted.
    pub(crate) fn scene_target(&mut self, back_buffer: bool) {
        self.renderer.counts.scene_targets += 1;
        let from_calls = self.stream.back_buffer && self.target.is_none();
        if from_calls != back_buffer {
            self.renderer.counts.scene_target_changed += 1;
        }
        if back_buffer {
            self.stream.back_buffer = true;
            if self.target.take().is_some() {
                self.target_plan.frame_start();
                if self.drawing() {
                    self.items.push(Item::Target(None));
                }
            }
        } else if self.target.is_none() {
            self.stream.back_buffer = false;
        }
    }

    /// Collects one draw of a pass of the shape in progress: `topology` is the primitive
    /// type of Direct3D (2 a line list, 4 a triangle list, 5 a triangle strip), over
    /// `indexes` entries of the index list of the geometry from `first_index`.
    /// Engine-rules R21 (the skill wgpu-renderer-dev).
    pub(crate) fn draw(&mut self, derived: &material::Derived, pass: &Pass, topology: u32, first_index: u32, indexes: u32) {
        if self.segment_growth_at != 0
            && self
                .target
                .and_then(|handle| self.renderer.targets.get(&handle))
                .is_some_and(|texture| texture.size.0 <= 64)
        {
            self.segment_growth_at -= 1;
            if self.segment_growth_at == 0 {
                self.renderer.force_segment_growth = true;
                println!(
                    "buffers: the segment of the table grows on purpose, at frame {}",
                    self.renderer.counts.frames
                );
            }
        }
        if !self.stream.back_buffer {
            self.renderer.counts.other_target += 1;
            return;
        }
        let in_back_buffer = self.target.is_none();
        if in_back_buffer && self.plan.scene_kind == scene::SCENE_FIRST_PERSON {
            self.first_person_drawn = true;
        }
        if in_back_buffer && self.plan.scene_kind == scene::SCENE_SHADOW_CASTERS {
            self.shadow_casters_drawn = true;
        }
        // The first draw of the world scene (kind 1) into the back buffer: the answers of
        // the extension for the frame.
        if self.extension.is_some()
            && self.parameters.is_none()
            && in_back_buffer
            && self.plan.scene_kind == scene::SCENE_WORLD
        {
            self.ask_frame();
        }
        // The world of the game starts with the first draw of its world scene into the
        // back buffer that is not a part of the sky and comes after the sky: the classes 1
        // to 7 are the sky and 8 is the glare of the sun. The world scene is one
        // `NiCamera::Click`: the engine draws a geometry without alpha blending as it comes
        // to it in the scene graph (`NiAlphaAccumulator::RegisterObject` 0x429B90 keeps
        // the blended ones for the end), so a draw can come before the sky (the lines of
        // the cell borders); it is not the world. With the sky hidden (the scene packet:
        // a plain interior cell, or ToggleSky) there is no sky draw: the world starts at
        // the first draw.
        let sky = scene::sky_class(self.stream.object_class);
        // The stream marks the walk, and the scene's record says that the plugin walks its root.
        let (extension, sky_hidden, walk_marked) = (
            self.extension.is_some(),
            self.stream.sky_hidden,
            self.stream.world_walk && self.views.scene_walk_due(),
        );
        let (steps, hold) = self
            .plan_now()
            .world_draw(extension, in_back_buffer, sky, sky_hidden, walk_marked);
        // The world of a view of its own, by the main view's rule: the first draw after the
        // sky, or the first draw with the sky hidden; a stream that marks the walk starts it at
        // the event (`world_walk`), in a scene whose record says the plugin walks its root. A
        // scene with no event (the clone of a mirror's camera) begins at its first draw after
        // the sky.
        self.view_scene_draws[0] += 1;
        self.view_scene_draws[1] += u32::from(sky);
        if crate::retained::view_world_begins(sky, sky_hidden, walk_marked, self.view_sky_seen) {
            self.begin_view_world();
        } else if self.is_early_world_draw(sky, sky_hidden, walk_marked, hold) {
            self.view_early_draws += 1;
        }
        self.view_sky_seen |= sky;
        for step in steps {
            self.plan_step(step);
        }
        // A draw of a class that the extension takes: the extension draws at the first one.
        let class = self.stream.object_class;
        let (watched, shade, fog_range, sky, clouds) = self.parameters.as_ref().map_or((0, false, None, None, false), |p| {
            (p.watched, p.shade, p.fog_range, p.sky, p.clouds)
        });
        if in_back_buffer && class < 32 && watched & (1 << class) != 0 {
            if self.replaced & (1 << class) == 0 {
                self.replaced |= 1 << class;
                self.renderer.counts.class_calls += 1;
                let facts = self.world_facts(false);
                self.items.push(Item::Replace(class, Box::new(facts), self.world_draws.len()));
            }
            return;
        }
        let renderer = &mut self.renderer;
        let shape = &self.stream.shape;
        let stencil = derived.stencil;
        let key = PipelineKey {
            fvf: shape.fvf,
            stride: shape.stride,
            topology,
            blend: pass.blend,
            depth: [
                (derived.depth[0] != 0) as u32,
                (derived.depth[1] != 0) as u32,
                derived.depth[2],
            ],
            cull: derived.cull,
            fill: derived.fill,
            // The back buffer of the game has no alpha (X8R8G8B8): a draw into it writes
            // none, and the alpha there stays 1, as a read of such a target gives.
            color_write: if in_back_buffer {
                pass.color_write & 7
            } else {
                pass.color_write
            },
            // On, fail, depth fail, pass, function, mask, write mask.
            stencil: if stencil[0] == 0 {
                [0; 7]
            } else {
                [1, stencil[4], stencil[5], stencil[6], stencil[1], stencil[3], !0]
            },
            // The samples of the targets that the draw goes into, known now: the pass that
            // draws it opens later, when the items run.
            samples: if in_back_buffer { renderer.samples } else { 1 },
            target: crate::pass_target(!in_back_buffer),
            stages: 0,
            debug: 0,
        };
        let stencil_reference = stencil[2];
        if self.stream.shape.geometry == crate::dump_wanted() {
            println!("key dump record path: fvf {} stride {} topology {} blend {:?} depth {:?} cull {} fill {} color_write {} stencil {:?} reference {} textures {:?} samplers {:?} stages {} passes {} range {}+{} base {}", key.fvf, key.stride, key.topology, key.blend, key.depth, key.cull, key.fill, key.color_write, key.stencil, stencil_reference, pass.stages.iter().map(|s| s.texture).collect::<Vec<_>>(), pass.stages.iter().map(|s| s.sampler).collect::<Vec<_>>(), pass.stages.len(), derived.passes.len(), first_index, indexes, self.stream.shape.geometry);
        }
        // The buffers of the geometry record of the shape.
        let frame = renderer.geometry_frame;
        let Some((vertex_buffer, index_buffer, base_vertex, geometry_first, particles, model_bound)) = renderer
            .geometries
            .get_mut(&shape.geometry)
            .filter(|g| first_index + indexes <= g.entries)
            .map(|g| {
                g.drawn_in = frame;
                (
                    g.vertex.clone(),
                    g.index.clone(),
                    g.base_vertex,
                    g.first_index,
                    g.particles,
                    g.model_bound(),
                )
            })
        else {
            renderer.counts.geometry_short += 1;
            return;
        };
        renderer.counts.geometry_draws += 1;
        let clock = ticks::Clock::now();
        // The answers of the extension: the light for each pixel and the fog distances for
        // the world in the back buffer (not for the sky, which is before the world, and not
        // for a texture that the game draws into: there, only a draw with `Draw::fog_view`
        // takes the fog distances, later, in `issue`), the sky for a sky draw in the back
        // buffer (MGE_LINK_CLASS_SKY_DOME is 1 and MGE_LINK_CLASS_SKY_OTHER is 7).
        // The views of the world: the world camera's scenes and the first-person scene, by the
        // kind that the plugin gives, not by the projection. The matrices of the post chain
        // come from the world camera only.
        let kind = self.plan.scene_kind;
        let world =
            self.plan.world_begun && in_back_buffer && (scene::world_camera(kind) || kind == scene::SCENE_FIRST_PERSON);
        // The draws lit as the world: these views and the shadow casters. They take the
        // extension's shade, its fog and the world's lights. The count of orthographic draws
        // and the post chain's matrices stay with `world`.
        let lit = self.plan.world_begun && in_back_buffer && scene::lit_as_world(kind);
        let caster = lit && kind == scene::SCENE_SHADOW_CASTERS;
        if world && self.stream.projection[11] != 1.0 {
            renderer.counts.orthographic_world_draws += 1;
        }
        if world && scene::world_camera(kind) {
            self.world_matrices = Some((self.stream.view, self.stream.projection));
        }
        self.stream.fog_range = fog_range.filter(|_| lit);
        self.stream.sky = sky.filter(|_| in_back_buffer && (1..=7).contains(&self.stream.object_class));
        self.stream.clouds = clouds;
        // A draw that cannot change the picture (`material::draw_keeps_picture`) is not drawn,
        // after the frame's plan took its steps above and the extension's class took the draw:
        // not a sky draw that the extension draws its own sky over (alpha 1, the shader).
        if self.stream.shape_keeps && self.stream.sky.is_none() {
            renderer.counts.shape_keeping += 1;
            return;
        }
        let mut draw_data = self
            .stream
            .draw_data(derived, pass, &mut renderer.counts, &mut self.frame_lights);
        if let Some(uv) = renderer.geometries.get(&self.stream.shape.geometry).and_then(|g| g.uv) {
            crate::uv_animation::compose(&mut draw_data, &uv);
        }
        crate::draw_dump("record path", self.stream.shape.geometry, &draw_data);
        if self.stream.shape.geometry == crate::dump_wanted() {
            let (first, count) = (draw_data.light_range[0] as usize, draw_data.light_range[1] as usize);
            crate::light_dump("record path", &self.frame_lights[first..first + count]);
        }
        let mut shaded = false;
        let mut shade_facts = None;
        let mut draw_lights = DrawLights::default();
        if shade && lit {
            if let Some(extension) = self.extension.as_mut() {
                let (first, count) = (draw_data.light_range[0] as usize, draw_data.light_range[1] as usize);
                let facts = DrawFacts {
                    class,
                    blend_enable: key.blend[0] != 0,
                    source_blend: key.blend[1],
                    destination_blend: key.blend[2],
                    depth_write: key.depth[1] != 0,
                    specular_power: shape.material[16],
                    emissive: shape.material[12..16].try_into().unwrap(),
                    particles,
                };
                draw_lights = extension.shade(&mut draw_data, &mut self.frame_lights[first..first + count], &facts);
                crate::draw_dump("record path, shaded", self.stream.shape.geometry, &draw_data);
                shaded = true;
                shade_facts = Some(facts);
                renderer.counts.caster_shaded += u32::from(caster);
                renderer.counts.engine_light_particles += u32::from(particles && !draw_lights.takes_world());
            }
        }
        // The exact keys of the light (`light_keys`), from this frame's record. A draw whose
        // colour cannot take light drops its lights: none in the clusters' masks, none of the
        // world. The extension still gets them as lights of the frame. A view that shows the
        // light of each draw keeps them (`FrameParameters::debug_view`).
        let light_view = self.parameters.as_ref().is_some_and(FrameParameters::lights_view);
        let blind = shaded
            && !light_view
            && crate::switches::switches().blind_light_key
            && crate::light_keys::colour_takes_no_light(&draw_data);
        if blind {
            draw_data.light_range[1] = 0;
            renderer.counts.blind_light_draws += 1;
        }
        // The lights of a draw have keys: they are candidates for the clusters of the frame,
        // for the extension (`FrameLights`), and the draw that the extension shades can take
        // its light from them.
        let light_sources = LightSources {
            answer: draw_lights,
            lit,
            shaded,
            lighting: derived.lighting,
            no_lights: derived.no_lights,
            blind,
            clusters: renderer.clusters.on,
            world: renderer.clusters.world,
        };
        let masked = light_sources.masked();
        let extension_lights = self.parameters.as_ref().is_some_and(|p| p.lights) && lit;
        let first = draw_data.light_range[0] as usize;
        // An emissive-only draw has no light (`Derived::no_lights`): none in its mask.
        let noted = if derived.no_lights {
            0
        } else {
            shape.lights.len() / STATE_LIGHT_SIZE
        };
        let relative = shape.relative && self.stream.origin.is_some();
        // The space of a lit draw for the world's lights: relative to the camera, or the world's
        // own space where the scene's pixels find the main view's clusters (found once for each
        // scene). Without one the draw keeps its own lights.
        let space = if !lit {
            None
        } else if relative {
            self.stream.origin.map(crate::lights::DrawSpace::Camera)
        } else {
            if self.world_space_scene.is_none() {
                let verdict = scene::world_space_lights(
                    kind,
                    &self.stream.view,
                    &self.stream.projection,
                    self.world_start_view.as_ref(),
                );
                if let Err(refusal) = verdict {
                    renderer.counts.world_space_refused[refusal as usize] += 1;
                }
                self.world_space_scene = Some(verdict);
            }
            self.world_space_scene
                .and_then(Result::ok)
                .map(|()| crate::lights::DrawSpace::World)
        };
        for (i, light) in shape.lights.chunks_exact(STATE_LIGHT_SIZE).take(noted).enumerate() {
            if masked {
                if let Some(slot) = renderer
                    .clusters
                    .note(word(light, 0), (first + i) as u32, relative, self.stream.origin)
                {
                    draw_data.light_mask[slot as usize / 128][slot as usize / 32 % 4] |= 1 << (slot % 32);
                }
            }
        }
        if extension_lights {
            let lights = shape.lights.as_chunks::<STATE_LIGHT_SIZE>().0;
            let keys = lights.iter().take(noted).map(|light| word(light, 0));
            // The facts of the copy are not those of a particle system: its lights are shaded
            // for each pixel.
            let shade = |copy: &mut DrawData, lights: &mut [LightData]| {
                if let (Some(extension), Some(facts)) = (self.extension.as_mut(), shade_facts) {
                    let facts = DrawFacts {
                        particles: false,
                        ..facts
                    };
                    extension.shade(copy, lights, &facts);
                }
            };
            let origin = self.stream.origin;
            let note = |key, index| renderer.extension_lights.note(key, index, relative, origin);
            note_extension_lights(&mut self.frame_lights, &draw_data, keys, draw_lights, shade, note);
        }
        if takes_clusters(masked, noted) {
            draw_data.light_range[3] |= 1;
        }
        // The lights of the world in the draw's own list: its own lights stay, and the world's
        // point lights that reach its bound and are not its own follow them. A draw lit for each
        // vertex (the extension left `PER_PIXEL_BIT` clear) takes them all (W554 addendum 17). A
        // draw lit for each pixel takes them when the last frame's world had point lights with
        // no end (W587): the shader takes only those from the list, and the lights with an end
        // from the clusters. A draw with no bound, or in no space of the world's lights, keeps
        // the engine's lights and is counted. A draw with only its own lights
        // (`DrawLights::OwnOnly`) takes none of the world's, here or in the clusters.
        let world_list = light_sources.world_list();
        let per_pixel = draw_data.counts[3] & crate::PER_PIXEL_BIT != 0;
        let per_vertex = world_list && !per_pixel;
        let pixel_list = world_list && per_pixel && renderer.clusters.world_no_end != 0;
        if world_list && per_pixel && !pixel_list {
            renderer.counts.pixel_world_skipped += 1;
        }
        let mut listed = false;
        if per_vertex || pixel_list {
            let palette = self
                .stream
                .shape_bones
                .and_then(|(first, count)| self.frame_bones.get(first as usize..(first + count) as usize));
            // The sphere in the space where the shader sums the vertices: the draw's space.
            let sphere = model_bound
                .and_then(|model| crate::bound::draw_sphere(&model, draw_data.flags[3], &draw_data.world, palette));
            match (sphere, space) {
                (_, None) if per_pixel => renderer.counts.pixel_world_no_space += 1,
                (_, None) => renderer.counts.vertex_world_no_space += 1,
                (None, Some(_)) if per_pixel => renderer.counts.pixel_world_no_bound += 1,
                (None, Some(_)) => renderer.counts.vertex_world_no_bound += 1,
                (Some(sphere), Some(space)) => {
                    let world = &mut self.vertex_world;
                    let frame = renderer.counts.frames as u64 + 1;
                    if world.made_in != frame {
                        self.retained.world_placed(&renderer.lights_known, &mut world.lights);
                        world.index_lights();
                        world.made_in = frame;
                    }
                    // The lights' places are absolute: the bound's centre too.
                    let centre = space.to_world(sphere.centre);
                    let (own_first, own_count) = (draw_data.light_range[0] as usize, draw_data.light_range[1] as usize);
                    // The engine's own point lights: the keys of the shape record's lights, in
                    // the order of the draw's own lights.
                    let own = &self.frame_lights[own_first..own_first + own_count];
                    world.own_keys.clear();
                    world.own_keys.extend(
                        shape
                            .lights
                            .as_chunks::<STATE_LIGHT_SIZE>()
                            .0
                            .iter()
                            .zip(own)
                            .filter(|(_, light)| light.position[3] != 3.0)
                            .map(|(record, _)| word(record, 0)),
                    );
                    if !per_pixel {
                        world.tally_own(
                            world.own_keys.iter().copied(),
                            centre,
                            sphere.radius,
                            &mut renderer.counts.vertex_world_own,
                        );
                    }
                    let dropped = crate::lights::world_lights_in_reach(
                        &world.lights,
                        |light| world.own_keys.contains(&light.key),
                        crate::lights::world_room(world.own_keys.len()),
                        centre,
                        sphere.radius,
                        &mut world.in_reach,
                    );
                    // The own lights first, as the engine gave them, then the world's.
                    let first = self.frame_lights.len();
                    self.frame_lights.extend_from_within(own_first..own_first + own_count);
                    let world_first = self.frame_lights.len();
                    for &i in &world.in_reach {
                        if let Some(record) = renderer.lights_known.get(&world.lights[i].key) {
                            // In the draw's space, as the draw's own lights.
                            self.frame_lights.push(crate::retained::light_data(record, space.camera()));
                        }
                    }
                    let count = (self.frame_lights.len() - first) as u32;
                    draw_data.light_range[0] = first as u32;
                    draw_data.light_range[1] = count;
                    draw_data.counts[0] = count;
                    let added = world.in_reach.len() as u64;
                    if per_pixel {
                        // The world's lights as the extension shades the draw's own: on a copy of
                        // the record, so that the draw is not shaded twice.
                        if let (Some(extension), Some(facts)) = (self.extension.as_mut(), shade_facts.as_ref()) {
                            let mut copy = draw_data;
                            extension.shade(&mut copy, &mut self.frame_lights[world_first..], facts);
                        }
                        renderer.counts.pixel_world_dropped += dropped;
                        renderer.counts.pixel_world_lists += 1;
                        renderer.counts.pixel_world_lights += added;
                        renderer.counts.pixel_world_most = renderer.counts.pixel_world_most.max(count);
                    } else {
                        renderer.counts.vertex_world_dropped += dropped;
                        renderer.counts.vertex_world_lists += 1;
                        renderer.counts.vertex_world_lights += added;
                    }
                    listed = !per_pixel;
                }
            }
        }
        // The lights of the world (`MGE_XE_LIGHTS=world`): a lit draw of the world with a space
        // for them takes the point lights with an end of its pixel's cluster in place of its own
        // lights with an end. A draw lit for each vertex with the world's lights in its list
        // does not take them twice. A draw lit for each pixel takes the clusters' lights also
        // with a list: the list gives it only the lights with no end.
        let world_bits = light_sources.world_bits(space, listed);
        if world_bits != 0 {
            // The draws are counted only in a frame with a set of the world's lights: in a frame
            // without one, the clusters are not built for the world (`run_items_inner`), and the
            // draw keeps its own lights.
            let world_set = self.retained.has_world_lights();
            draw_data.light_range[3] |= world_bits;
            if world_bits & crate::WORLD_SPACE_LIGHTS_BIT != 0 {
                renderer.counts.world_space_lights += u32::from(world_set);
            }
            let counted = caster && world_set;
            renderer.counts.caster_world_lights += u32::from(counted);
            if counted {
                // The own point lights that the world's lights do not hold: lost to this draw.
                let (own_first, own_count) = (draw_data.light_range[0] as usize, draw_data.light_range[1] as usize);
                let own = &self.frame_lights[own_first..own_first + own_count];
                renderer.counts.caster_own_not_world += shape
                    .lights
                    .as_chunks::<STATE_LIGHT_SIZE>()
                    .0
                    .iter()
                    .zip(own)
                    .filter(|(record, light)| {
                        light.position[3] != 3.0 && !self.retained.is_world_point_light(word(record.as_slice(), 0))
                    })
                    .count() as u32;
            }
        }
        // A draw lit for each pixel with no lights of any source: its shader has no light loop.
        if crate::switches::switches().zero_light_key && crate::light_keys::has_no_lights(&draw_data) {
            draw_data.counts[3] |= crate::NO_LIGHTS_BIT;
            renderer.counts.zero_light_draws += 1;
        }
        // A draw before the answers of this frame (a save's picture at the head of a frame)
        // takes the particle answers of the last frame.
        let answers = ParticleAnswers::for_draw(self.parameters.as_ref(), self.particle_answers_last);
        // A particle takes the extension's colour function when the frame has one: in every
        // scene and into every target, shaded or not.
        if particles && answers.hook {
            draw_data.counts[3] |= crate::PARTICLE_HOOK_BIT;
            renderer.counts.particle_hook_draws += 1;
        }
        renderer.counts.times[TIME_DRAW_DATA] += clock.elapsed();
        let clock = ticks::Clock::now();
        let mut handles = [0u32; STAGES];
        let mut sampler_values = [[0u32; 5]; STAGES];
        // The stages that the draw uses: its shader reads no stage after them.
        let count = (draw_data.counts[1] as usize).min(STAGES);
        for stage in 0..count {
            let handle = pass.stages[stage].texture;
            if handle != 0 && !renderer.textures.contains_key(&handle) {
                renderer.counts.missing_textures += 1;
            } else if handle != 0 {
                handles[stage] = handle;
                sampler_values[stage] = pass.stages[stage].sampler;
            }
        }
        // The textures and the samplers of the draw in the arrays of the frame: the record
        // names their slots. A stage that the draw does not use names slot 0.
        for stage in 0..count {
            let texture = renderer.frame_texture_slot(handles[stage]);
            let sampler = renderer.frame_sampler_slot(sampler_values[stage]);
            draw_data.stage_mut(stage).slots = [texture, sampler, 0, 0];
        }
        for stage in count..STAGES {
            draw_data.stage_mut(stage).slots = [0; 4];
        }
        // The PBR maps of stage 0's texture (W755): the table of the maps is empty without the
        // switch `MGE_XE_PBR`.
        draw_data.pbr = [0; 4];
        if !renderer.companions.is_empty() {
            if let Some([normal, spec, flags]) = renderer.pbr_maps(&draw_data, handles[0]) {
                let spec = renderer.frame_texture_slot(spec);
                let normal = renderer.frame_texture_slot(normal);
                // A full room gives slot 0, the white texture: no PBR light from it.
                if spec != 0 {
                    let flags = if normal == 0 { flags & !crate::PBR_NORMAL } else { flags };
                    draw_data.pbr = [normal, spec, flags, 0];
                    draw_data.counts[3] |= crate::PBR_BIT;
                    renderer.counts.pbr_draws += 1;
                }
            }
        }
        renderer.counts.times[TIME_DRAW_GROUPS] += clock.elapsed();
        if self.target.is_some() {
            renderer.counts.target_draws += 1;
        }
        // The stage key of the finished record: the fragment shader made for its stages.
        let key = PipelineKey {
            stages: renderer.stage_shaders.id_of(&draw_data),
            ..key
        };
        // The record of the draw, and the instance that names it.
        let Some(record) = renderer.record(&draw_data) else { return };
        let instance = self.frame_instances.len() as u32;
        self.frame_instances.push(Instance {
            world: IDENTITY,
            record: [record, 0, 0, 0],
        });
        // The draw's sphere for its box: for the clamp of the scene when its blend reads the
        // destination or can store more than 1, and for each draw with the count of T4.
        let blend = crate::d3d::blend_state(key.blend);
        let wants_box = self.t4.is_some() || scene_clamp::produces_above_1(blend) || scene_clamp::needs_clamp(blend);
        let blend_sphere = model_bound.filter(|_| wants_box).and_then(|model| {
            let palette = self
                .stream
                .shape_bones
                .and_then(|(first, count)| self.frame_bones.get(first as usize..(first + count) as usize));
            crate::bound::draw_sphere(&model, draw_data.flags[3], &draw_data.world, palette)
        });
        let draw = Rc::new(Draw {
            class,
            // The world scene of the game is 1, with the sky at its start; its sorted draws
            // come in a scene of their own (2), or with the water plane in the scene of the
            // water (3). The water plane of the game (MGE_LINK_CLASS_WATER_PLANE, 10) is not
            // a thing of the world.
            world: in_back_buffer && scene::world_camera(self.plan.scene_kind) && class != scene::CLASS_WATER_PLANE,
            key,
            stencil_reference,
            data: draw_data,
            origin: self.stream.origin.filter(|_| shape.relative),
            vertices: vertex_buffer,
            indexes: index_buffer,
            texture_handles: handles,
            sampler_values,
            blend_sphere,
            t4_geometry: self.stream.shape.geometry,
            range: (geometry_first + first_index, indexes),
            base_vertex,
            instances: (instance, 1),
            fog_view: crate::replay::fog_view(&self.views, self.target.is_some(), class, derived, self.stream.shape_fog),
        });
        if draw.world {
            self.world_draws.push(draw.clone());
        }
        if hold {
            self.held_draws.push(Item::Draw(draw));
        } else if draw.world && self.plan.world_begun && self.target.is_none() && self.stream.shape_queued {
            // A draw of the flush of the engine's main sorted queue (the plugin marks it): it
            // waits for the sorted blends of the table, and the table's blends go between the
            // engine's draws by depth (`draw_retained_sorted`). A blend that the engine draws
            // during the walk (no sorter, a sort adjust node in the modes off and sub-sort)
            // stays in place.
            self.wait_for_sorted(crate::Waiting::Draw(draw));
        } else {
            self.view_world_items();
            self.items.push(Item::Draw(draw));
        }
    }

    /// Puts an entry in the queue of the sorted blends, after those that came before it.
    pub(crate) fn wait_for_sorted(&mut self, waiting: crate::Waiting) {
        self.frame_sorted.push((waiting, self.plan.defer()));
    }
}

/// Whether a draw takes the lights of its pixel's cluster (bit 1 of `light_range[3]`): a shaded
/// draw with the clusters on and at least one light noted in its mask. A draw with no light
/// (an emissive-only draw, `Derived::no_lights`) has an empty mask: in the clusters its pixel
/// walks every entry and takes none. Without the bit it walks its own list, which is empty.
fn takes_clusters(masked: bool, noted: usize) -> bool {
    masked && noted > 0
}

/// What decides where a draw takes its lights from, besides its own list. A draw with only its
/// own lights ([`DrawLights::OwnOnly`]) takes none from elsewhere.
#[derive(Clone, Copy)]
struct LightSources {
    /// The answer of [`Extension::shade`] for the draw.
    answer: DrawLights,
    /// The draw is lit as the world (`scene::lit_as_world`), also in the shadow casters' scene.
    lit: bool,
    /// The extension shaded the draw.
    shaded: bool,
    /// `Derived::lighting` and `Derived::no_lights`.
    lighting: bool,
    no_lights: bool,
    /// The draw's colour cannot take light (`light_keys::colour_takes_no_light`).
    blind: bool,
    /// The clusters of the frame are on, and they have the lights of the world.
    clusters: bool,
    world: bool,
}

impl LightSources {
    /// The draw's lights are candidates for the clusters of the frame, with the draw's mask.
    fn masked(self) -> bool {
        self.shaded && self.answer.takes_world() && self.clusters && !self.world && !self.blind
    }

    /// The draw can take the lights of the world in its own list.
    fn world_list(self) -> bool {
        self.lit && self.lighting && self.takes_world()
    }

    /// The bits of `light_range.w` of a draw that takes the lights of the world from the
    /// clusters, 0 for another draw. `listed` says that its own list has them.
    fn world_bits(self, space: Option<crate::lights::DrawSpace>, listed: bool) -> u32 {
        match space {
            Some(space) if self.shaded && !listed && self.takes_world() => match space {
                crate::lights::DrawSpace::Camera(_) => crate::WORLD_LIGHTS_BIT,
                crate::lights::DrawSpace::World => crate::WORLD_LIGHTS_BIT | crate::WORLD_SPACE_LIGHTS_BIT,
            },
            _ => 0,
        }
    }

    fn takes_world(self) -> bool {
        self.world && self.answer.takes_world() && !self.no_lights && !self.blind
    }
}

/// Notes the lights of a draw for the extension: `note` gets the key of each light and its
/// index in the lights of the frame. The first noted copy of a light gives its values to all
/// uses of the extension, which takes them as shaded. A draw with only its own lights
/// ([`DrawLights::OwnOnly`]) keeps them as the game gave them, so it notes a copy that `shade`
/// changes, with a copy of the record: the draw is not shaded twice. The copy comes before the
/// lights of the next draw: the order of the extension's lights stays. The number of the
/// lights is that of the keys: the count of `light_range` can be 0 by now
/// ([`LightSources::blind`]).
fn note_extension_lights(
    frame_lights: &mut Vec<LightData>,
    record: &DrawData,
    keys: impl ExactSizeIterator<Item = u32>,
    answer: DrawLights,
    shade: impl FnOnce(&mut DrawData, &mut [LightData]),
    mut note: impl FnMut(u32, u32),
) {
    let first = record.light_range[0] as usize;
    let mut noted_first = first;
    if !answer.takes_world() {
        noted_first = frame_lights.len();
        frame_lights.extend_from_within(first..first + keys.len());
        let mut copy = *record;
        shade(&mut copy, &mut frame_lights[noted_first..]);
    }
    for (i, key) in keys.enumerate() {
        note(key, (noted_first + i) as u32);
    }
}

/// The answer of the extension that a particle's draw takes: the colour function
/// ([`FrameParameters::particles`], [`crate::PARTICLE_HOOK_BIT`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParticleAnswers {
    pub(crate) hook: bool,
}

impl ParticleAnswers {
    pub(crate) fn of(parameters: &FrameParameters) -> ParticleAnswers {
        ParticleAnswers {
            hook: parameters.particles,
        }
    }

    /// The answers for a draw: this frame's, or the last frame's before this frame has its
    /// answers (a save's picture at the head of a frame).
    pub(crate) fn for_draw(this_frame: Option<&FrameParameters>, last_frame: ParticleAnswers) -> ParticleAnswers {
        this_frame.map_or(last_frame, ParticleAnswers::of)
    }
}

#[cfg(test)]
mod tests {
    use super::{note_extension_lights, takes_clusters, FrameParameters, LightSources, ParticleAnswers};
    use crate::lights::{self, DrawSpace};
    use crate::{DrawData, DrawLights, LightData, WORLD_LIGHTS_BIT, WORLD_SPACE_LIGHTS_BIT};
    use bytemuck::Zeroable;
    use std::collections::HashMap;

    /// The lights that the extension gets for `draws`, in their order: the key and the end
    /// (`cone[3]`, which the shade sets). A draw is (a particle, the keys of its lights);
    /// `particles` is the answer of the shade for a particle, and with `blind` the count of its
    /// `light_range` is 0 before its lights are noted.
    fn extension_lights(draws: &[(bool, &[u32])], particles: DrawLights, blind: bool) -> Vec<(u32, f32)> {
        fn shade(lights: &mut [LightData]) {
            for light in lights {
                light.cone[3] = 0.5;
            }
        }
        let mut frame_lights = Vec::new();
        let mut noted = HashMap::new();
        for &(particle, keys) in draws {
            let first = frame_lights.len();
            frame_lights.extend(keys.iter().map(|&key| LightData {
                diffuse: [key as f32; 4],
                ..LightData::zeroed()
            }));
            let own = first..frame_lights.len();
            let answer = if particle { particles } else { DrawLights::WithWorld };
            let own_end = if answer == DrawLights::OwnOnly { 0.0 } else { 0.5 };
            if answer == DrawLights::WithWorld {
                shade(&mut frame_lights[own.clone()]);
            }
            let count = if particle && blind { 0 } else { keys.len() as u32 };
            let record = DrawData {
                light_range: [first as u32, count, 0, 0],
                ..DrawData::zeroed()
            };
            let shade_copy = |_: &mut DrawData, lights: &mut [LightData]| shade(lights);
            let note = |key, index| lights::note_first(&mut noted, key, index, true);
            note_extension_lights(&mut frame_lights, &record, keys.iter().copied(), answer, shade_copy, note);
            assert!(
                frame_lights[own].iter().all(|light| light.cone[3] == own_end),
                "the draw's own lights: {answer:?}"
            );
        }
        lights::noted_in_order(noted)
            .into_iter()
            .map(|(index, _)| &frame_lights[index as usize])
            .map(|light| (light.diffuse[0] as u32, light.cone[3]))
            .collect()
    }

    /// The extension gets the same lights in the same order when the particles keep only their
    /// own lights: when a particle is the first draw with a light (1 and 2), when it comes after
    /// another draw with it (4), and for a light that only a particle has (1 and 5). That stays
    /// when the particle's own range is empty (`LightSources::blind`): a copy of an empty range
    /// would give the lights of the next draw, or none.
    #[test]
    fn the_extension_gets_the_same_lights_with_own_only_particles() {
        let draws: [(bool, &[u32]); 5] = [(true, &[2, 1]), (false, &[2, 4]), (true, &[]), (true, &[4, 5]), (false, &[3])];
        for blind in [false, true] {
            let with_world = extension_lights(&draws, DrawLights::WithWorld, blind);
            assert_eq!(
                with_world,
                [(2, 0.5), (1, 0.5), (4, 0.5), (5, 0.5), (3, 0.5)],
                "blind {blind}"
            );
            assert_eq!(
                extension_lights(&draws, DrawLights::OwnOnly, blind),
                with_world,
                "blind {blind}"
            );
        }
    }

    /// A draw with only its own lights takes no lights of the world and is in no mask, for each
    /// space of a draw (the casters' scene has the world's own). Each other draw takes what it
    /// took before this answer was there.
    #[test]
    fn a_draw_with_only_its_own_lights_takes_none_of_the_worlds() {
        assert_eq!(DrawLights::default(), DrawLights::WithWorld);
        let spaces = [None, Some(DrawSpace::Camera([1.0, 2.0, 3.0])), Some(DrawSpace::World)];
        let mut taken = [0; 4];
        for facts in 0..128u32 {
            let fact = |bit: u32| facts & (1 << bit) != 0;
            let with_world = LightSources {
                answer: DrawLights::WithWorld,
                lit: fact(0),
                shaded: fact(1),
                lighting: fact(2),
                no_lights: fact(3),
                blind: fact(4),
                clusters: fact(5),
                world: fact(6),
            };
            let LightSources {
                lit,
                shaded,
                lighting,
                no_lights,
                blind,
                clusters,
                world,
                ..
            } = with_world;
            let own_only = LightSources {
                answer: DrawLights::OwnOnly,
                ..with_world
            };

            assert!(!own_only.masked() && !own_only.world_list(), "facts {facts:#b}");
            let masked = shaded && clusters && !world && !blind;
            let list = lit && world && lighting && !no_lights && !blind;
            assert_eq!(with_world.masked(), masked, "facts {facts:#b}");
            assert_eq!(with_world.world_list(), list, "facts {facts:#b}");
            taken[0] += u32::from(masked);
            taken[1] += u32::from(list);

            for space in spaces {
                for listed in [false, true] {
                    let case = format!("facts {facts:#b}, {space:?}, listed {listed}");
                    assert_eq!(own_only.world_bits(space, listed), 0, "{case}");
                    let bits = match space {
                        Some(space) if shaded && world && !no_lights && !blind && !listed => {
                            if space == DrawSpace::World {
                                WORLD_LIGHTS_BIT | WORLD_SPACE_LIGHTS_BIT
                            } else {
                                WORLD_LIGHTS_BIT
                            }
                        }
                        _ => 0,
                    };
                    assert_eq!(with_world.world_bits(space, listed), bits, "{case}");
                    taken[2] += u32::from(bits == WORLD_LIGHTS_BIT);
                    taken[3] += u32::from(bits & WORLD_SPACE_LIGHTS_BIT != 0);
                }
            }
        }
        assert!(taken.iter().all(|&count| count > 0), "each way is in the cases: {taken:?}");
    }

    /// A save's picture draws before the frame asks the extension: its particles take the last
    /// frame's answer, the colour function (W571). With the answer of this frame, that one wins.
    #[test]
    fn a_particle_before_the_frames_answers_takes_the_last_frames() {
        let last = ParticleAnswers { hook: true };
        assert_eq!(ParticleAnswers::for_draw(None, last), last);
        assert_eq!(
            ParticleAnswers::for_draw(None, ParticleAnswers::default()),
            ParticleAnswers::default()
        );
        let this_frame = FrameParameters {
            particles: false,
            ..FrameParameters::default()
        };
        assert_eq!(ParticleAnswers::for_draw(Some(&this_frame), last), ParticleAnswers::default());
        let this_frame = FrameParameters {
            particles: true,
            ..FrameParameters::default()
        };
        assert_eq!(ParticleAnswers::for_draw(Some(&this_frame), ParticleAnswers::default()), last);
    }

    #[test]
    fn a_draw_without_a_light_does_not_take_the_clusters() {
        assert!(!takes_clusters(true, 0));
        assert!(takes_clusters(true, 3));
        assert!(!takes_clusters(false, 3));
    }
}
