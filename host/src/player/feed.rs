//! The records of the stream into the player: `feed` and what it calls for a draw of
//! the game (the shape, the instance and the held-shape records, the screen draws).

use crate::objects::Create;
use crate::stream_format::{
    HEADER_ABILITIES_AT, HEADER_ENVMAP_LIT, HEADER_HEIGHT_AT, HEADER_QUEUE_FLUSH, HEADER_WIDTH_AT, HEADER_WORLD_WALK,
};
use crate::stream_records::{retained_scene, shape, SCENE_INTERIOR};
use crate::*;

/// The draws of the calls' target go somewhere: the target is a texture that this program made
/// (`known_texture`), or the last `EVENT_SET_TARGET` asked for no texture (the back buffer). A
/// rendered texture that is not known here takes the draws nowhere.
fn calls_target_draws(known_texture: bool, wants_texture: bool) -> bool {
    known_texture || !wants_texture
}

/// The cell of a scene from the flags of its record: (interior, like an exterior). The flag
/// [`SCENE_LIKE_EXTERIOR`] is the one source of "like an exterior".
fn cell_of_scene(flags: u32) -> (bool, bool) {
    (flags & SCENE_INTERIOR != 0, flags & SCENE_LIKE_EXTERIOR != 0)
}

/// The generation of the reply memory that a `READ_PIXELS` record names.
pub(crate) fn reply_generation(data: &[u8]) -> u32 {
    word(data, 8)
}

/// The values of a `RETAINED_SCENE` record.
#[derive(Debug, PartialEq)]
struct SceneRecord {
    ambient: u32,
    fog: Option<[u32; 4]>,
    fog_off_color: Option<u32>,
    sun: Option<[u8; 104]>,
}

/// Reads a `RETAINED_SCENE` record of at least 8 bytes: the ambient light, the flags
/// (`stream_records::retained_scene`), and what the flags say follows. `FOG`: the fog, 4 words.
/// `FOG_COLOR`, with the fog off: the colour of the fog property, one word in the place of the
/// fog. `SUN`: the sun of the frame after those, the 26 words of the weather's sky light as the
/// engine gives them to the device.
fn scene_record(data: &[u8]) -> SceneRecord {
    let flags = word(data, 4);
    let fog =
        (flags & retained_scene::FOG != 0 && data.len() >= 24).then(|| core::array::from_fn(|i| word(data, 8 + i * 4)));
    let fog_off_color = (fog.is_none() && flags & retained_scene::FOG_COLOR != 0 && data.len() >= 12).then(|| word(data, 8));
    let at = if fog.is_some() {
        24
    } else if fog_off_color.is_some() {
        12
    } else {
        8
    };
    let sun = (flags & retained_scene::SUN != 0 && data.len() >= at + 104).then(|| data[at..at + 104].try_into().unwrap());
    SceneRecord {
        ambient: word(data, 0),
        fog,
        fog_off_color,
        sun,
    }
}

/// Reads an `INSTANCE_LIGHTS` record: the instance, the keys of its lights, and the ambient light
/// of the instance's own effect state, the word after the keys. [`None`] for a record shorter
/// than its count needs: 12 bytes and 4 for each key.
fn instance_lights(data: &[u8]) -> Option<(u32, Vec<u32>, u32)> {
    if data.len() < 12 {
        return None;
    }
    let (id, count) = (word(data, 0), word(data, 4) as usize);
    if data.len() < 12 + count * 4 {
        return None;
    }
    let keys = (0..count).map(|i| word(data, 8 + i * 4)).collect();
    Some((id, keys, word(data, 8 + count * 4)))
}

/// The lines of orphans in the log of a session; the report counts them all.
const MOST_ORPHAN_LINES: u32 = 256;

/// The draw of the film player whose frame the picture of `--shot-film` holds (the first is 1):
/// a film starts from black.
const FILM_SHOT_DRAW: u32 = 120;

/// The ids of `held` that `listed` lacks, each once and in order.
fn orphans_of(held: impl Iterator<Item = u32>, listed: &[u32]) -> Vec<u32> {
    let listed: FxHashSet<u32> = listed.iter().copied().collect();
    let mut orphans: Vec<u32> = held.filter(|id| !listed.contains(id)).collect();
    orphans.sort_unstable();
    orphans.dedup();
    orphans
}

/// The ids of `listed` that `held` lacks, each once: the plugin's instances of which no record
/// came here (never drawn, or a capture that lacks them; W863).
fn not_held_of(held: impl Iterator<Item = u32>, listed: &[u32]) -> usize {
    let held: FxHashSet<u32> = held.collect();
    let listed: FxHashSet<u32> = listed.iter().copied().collect();
    listed.iter().filter(|id| !held.contains(id)).count()
}

impl Player {
    /// Records new content in the frame in progress, by its name; the first one names the
    /// frame in the count of the GPU objects ([`crate::objects`]).
    fn changed(&mut self, change: &'static str) {
        self.frame_change.get_or_insert(change);
    }

    /// Does one record. Returns true for the record that ends a frame.
    /// Engine-rules R19, R22 (the skill wgpu-renderer-dev).
    pub(crate) fn feed(&mut self, tag: u32, data: &[u8]) -> bool {
        self.renderer.counts.records += 1;
        // A record shorter than its tag needs (the fixed part, and the variable parts that
        // its counts name) is refused: not read past its end, counted, the first of each tag
        // in the log. The reads below stay within `needed`; the checks of the readers on
        // their own counts stay as a second line.
        let needed = tag::needed(tag, data);
        if data.len() < needed {
            self.refuse(tag, data.len(), needed);
            return false;
        }
        let move_check = self.move_check.take();
        if tag::CONTENT.contains(&tag) {
            self.changed(tag::name(tag));
        }
        match tag {
            tag::HEADER => {
                self.size = (word(data, HEADER_WIDTH_AT), word(data, HEADER_HEIGHT_AT));
                let abilities = word(data, HEADER_ABILITIES_AT);
                self.stream.world_walk = abilities & HEADER_WORLD_WALK != 0;
                self.stream.queue_flush = abilities & HEADER_QUEUE_FLUSH != 0;
                self.stream.envmap_lit = abilities & HEADER_ENVMAP_LIT != 0;
            }
            // The game made its renderer again: the live loop makes the back buffer again at
            // the next frame's start; a replay keeps the size of its first record.
            tag::SIZE => self.size = (word(data, HEADER_WIDTH_AT), word(data, HEADER_HEIGHT_AT)),
            tag::TEXTURE => {
                let handle = word(data, 0);
                let made_before = self.renderer.made_level_kinds.contains_key(&handle);
                self.renderer.texture(data);
                let made_now = self.renderer.made_level_kinds.contains_key(&handle);
                if made_now && !made_before && self.renderer.is_pinned(handle) {
                    self.texture_made_late(handle);
                }
            }
            tag::TEXTURE_UPDATE => self.renderer.texture_update(data),
            tag::SHOT => self.shots.push(String::from_utf8_lossy(data).into_owned()),
            tag::MARK => self.mark(&String::from_utf8_lossy(data)),
            tag::OVERLAY => self.overlay_record = Some(data.to_vec()),
            tag::GAMMA_RAMP => {
                self.gamma_ramp = gamma::read_ramp(data).filter(|ramp| !gamma::is_identity(ramp));
                self.gamma_new = true;
                match self.gamma_ramp.as_ref() {
                    Some(ramp) => println!(
                        "gamma ramp: a look-up table for the window; red 64 -> {}, 128 -> {}, 192 -> {} (of 65535)",
                        ramp[64], ramp[128], ramp[192]
                    ),
                    None => println!("gamma ramp: the identity; the output pass has the identity table"),
                }
            }
            tag::EXTENSION if data.len() >= 4 => {
                if let Some(extension) = self.extension.as_mut() {
                    extension.data(word(data, 0), &data[4..]);
                }
            }
            tag::DRAW_UP if self.drawing() && data.len() >= 20 => self.draw_up(data),
            tag::READ_PIXELS => {
                // The game waits for the answer. Without the target, the answer has no size.
                let answer = self.read_pixels(word(data, 4));
                if let Some(reply) = self.reply.as_mut() {
                    let generation = reply_generation(data);
                    match answer {
                        Some((width, height, pixels)) => reply(word(data, 0), generation, width, height, &pixels),
                        None => reply(word(data, 0), generation, 0, 0, &[]),
                    }
                }
            }
            tag::COPY_TILE => self.copy_tile(word(data, 0), word(data, 4), word(data, 8)),
            tag::GEOMETRY if data.len() >= 32 => {
                let handle = word(data, 0);
                let known = self.renderer.geometries.contains_key(&handle);
                let had_uv = self.renderer.geometries.get(&handle).is_some_and(|g| g.uv.is_some());
                let in_place = self.renderer.geometry(data);
                // A new geometry, or one that did not fit its ranges, is new content.
                if !known {
                    self.changed("new geometry");
                } else if !in_place {
                    self.changed("geometry not in place");
                }
                // New vertices in place hold the engine's coordinates: no step on them, until
                // the `GEOMETRY_UV` record of their state.
                if in_place && had_uv {
                    self.geometry_uv(handle, None);
                }
                if known && !in_place {
                    self.geometry_changed(handle);
                }
            }
            tag::GEOMETRY_UV => self.geometry_uv_record(data),
            tag::EFFECT_CHAIN => {
                if self.retained.effect_chain_record(data) {
                    self.changed("new effect chain");
                }
            }
            tag::EFFECT_CHAIN_GONE => self.retained.effect_chain_gone(word(data, 0)),
            tag::EFFECT_TURN_CHECK => self.retained.effect_turn_check_record(data),
            tag::MORPH_TARGETS => self.renderer.morph_targets(data),
            tag::MORPH_WEIGHTS => self.renderer.morph_weights(data),
            tag::GEOMETRY_GONE => {
                let handle = word(data, 0);
                if self.renderer.geometry_gone(handle, word(data, 4)) {
                    self.gone_geometries.insert(handle);
                }
            }
            tag::TEXTURE_GONE => self.renderer.texture_gone(word(data, 0)),
            // `tag::needed` checked that the record holds its 4 words.
            tag::TEXTURE_COMPANIONS => {
                let base = word(data, 0);
                let pinned = self.renderer.is_pinned(base);
                self.renderer
                    .texture_companions(base, [word(data, 4), word(data, 8), word(data, 12)], pinned);
            }
            tag::MATERIAL_GONE => {
                self.gone_materials.push(word(data, 0));
                self.gone_materials_new = true;
            }
            tag::MATERIAL if data.len() >= 4 => {
                if let Some(parsed) = material::Material::parse(&data[4..]) {
                    let handle = word(data, 0);
                    if let Some(bump) = parsed.bump_texture() {
                        self.renderer.mark_bump(bump);
                    }
                    if !self.renderer.materials.contains_key(&handle) {
                        self.changed("new material");
                    }
                    // A record with a handle that is known has the same content: a hold of a
                    // capture file sends it again.
                    self.renderer.materials.entry(handle).or_insert(parsed);
                    // The plugin sent it again after a `MATERIAL_GONE`: it stays.
                    if !self.gone_materials.is_empty() {
                        self.gone_materials.retain(|&gone| gone != handle);
                    }
                    self.renderer.counts.material_records += 1;
                }
            }
            tag::SCENE_BEGIN => {
                // The camera's position is in the record for every camera; it is the origin of
                // the relative matrices only with the flag.
                self.stream.position = [double(data, 24), double(data, 32), double(data, 40)];
                self.stream.origin = (word(data, 20) & 1 != 0).then_some(self.stream.position);
                self.stream.frustum = core::array::from_fn(|i| f32::from_bits(word(data, SCENE_FRUSTUM_AT + i * 4)));
                (self.stream.interior, self.stream.like_exterior) = cell_of_scene(word(data, 20));
                self.stream.sky_hidden = word(data, 20) & 4 != 0;
                self.stream.wireframe = word(data, 20) & SCENE_WIREFRAME != 0;
                self.scene_target(word(data, 20) & SCENE_BACK_BUFFER != 0);
                let kind = word(data, 4);
                self.views.note_scene_record(data);
                let in_target = self.target.is_some();
                let camera_is_world = engine::views::Views::camera_is_world(kind, word(data, 20) & SCENE_WORLD_CAMERA != 0);
                self.views.scene_begin(kind, in_target, camera_is_world);
                self.view_world_begun = false;
                self.view_sky_seen = false;
                self.world_space_scene = None;
                self.view_scene_draws = [0; 2];
                self.view_early_draws = 0;
                let in_back_buffer = plan::Plan::scene_in_back_buffer(in_target, self.stream.back_buffer);
                for step in
                    self.plan_now()
                        .scene_begin_view(kind, ViewKind::classify(in_target, camera_is_world), in_back_buffer)
                {
                    self.plan_step(step);
                }
            }
            tag::SCENE_END => {
                // Flag 1: the engine's sorted queue stays open after the scene.
                let queue_open = word(data, 0) & 1 != 0;
                let (extension, in_back_buffer, drawing, queue_flush) = (
                    self.extension.is_some(),
                    self.target.is_none(),
                    self.drawing(),
                    self.stream.queue_flush,
                );
                let steps = self
                    .plan_now()
                    .scene_end(extension, in_back_buffer, drawing, queue_open, queue_flush);
                for step in steps {
                    self.plan_step(step);
                }
                // A scene of a view of its own whose world did not begin gets its world's items here.
                let open_group = self.views.open();
                if open_group.is_some() {
                    self.begin_view_world();
                    self.view_world_items();
                }
                if let Some(group) = self.views.scene_end().filter(|_| drawing) {
                    self.items.push(Item::ViewSorted(group));
                }
                // After the last sorted blends of the scene: the end of its world.
                if let Some(group) = open_group {
                    self.view_tier_end_items(group, engine::views::TierPoint::SceneEnd);
                }
            }
            tag::FRAME_EVENT => {
                if word(data, 0) == EVENT_SET_TARGET {
                    self.wants_texture = word(data, 4) != 0;
                    // The event comes after the device's call of the target (stream format
                    // 10), so that call had the wish of the event before.
                    self.stream.back_buffer = calls_target_draws(self.target.is_some(), self.wants_texture);
                }
                if word(data, 0) == EVENT_WORLD_WALK && self.stream.world_walk {
                    self.world_walk();
                }
                if word(data, 0) == EVENT_QUEUE_FLUSHED && self.stream.queue_flush {
                    self.queue_flushed();
                }
                if word(data, 0) == EVENT_VIEW_RETIRE {
                    self.views.retire(word(data, 4));
                }
                if word(data, 0) == EVENT_FLUSH {
                    self.views.note_forced_flush();
                    // The plugin reads and writes no texture at a forced flush.
                    self.flush_split(Some(super::split::Touch::default()), |_| ());
                }
                if word(data, 0) == EVENT_VIEW_OPTIONS {
                    self.views.tier.options(word(data, 4), word(data, 8));
                }
            }
            // The kind and the class of the object of the shape records that follow.
            tag::OBJECT if data.len() >= 12 => {
                self.stream.object_class = word(data, 4);
                self.stream.shape_fog = None;
                self.stream.shape_bones = None;
            }
            tag::SHAPE if data.len() >= 144 => self.shape(data),
            tag::INSTANCE if data.len() >= 176 => self.instance(data, move_check),
            tag::INSTANCE_MOVE => {
                self.renderer.counts.late_moves += u32::from(self.table_cast_ran);
                self.instance_move(data);
            }
            tag::INSTANCE_LIGHTS => {
                if let Some((id, keys, ambient)) = instance_lights(data) {
                    self.retained
                        .set_lights(id, &keys, Some(ambient), &self.renderer.lights_known);
                }
            }
            // `tag::needed` checked that the record holds its count's ids.
            tag::INSTANCE_SHOWN => self
                .retained
                .set_shown((0..word(data, 0) as usize).map(|i| word(data, 4 + i * 4))),
            tag::INSTANCE_BONES if data.len() >= 24 => {
                self.renderer.counts.late_bones += u32::from(self.table_cast_ran);
                let bound = core::array::from_fn(|i| float(data, 8 + i * 4));
                self.retained.set_bones(word(data, 0), word(data, 4), bound, &data[24..]);
            }
            tag::RETAINED_SCENE if data.len() >= 8 => {
                let scene = scene_record(data);
                self.retained_values = Some((scene.ambient, scene.fog));
                self.fog_off_color = scene.fog_off_color.unwrap_or(0);
                self.retained_sun = scene.sun;
            }
            tag::INSTANCE_DRAW if data.len() >= 12 => self.instance_draw(data),
            tag::INSTANCE_PARTICLES if data.len() >= 36 => {
                let count = word(data, 4) as usize;
                let particles = &data[36..(36 + count * 20).min(data.len())];
                let floats3 = |at: usize| -> [f32; 3] { core::array::from_fn(|i| f32::from_bits(word(data, at + i * 4))) };
                self.renderer.particles(
                    word(data, 0),
                    f32::from_bits(word(data, 8)),
                    floats3(12),
                    floats3(24),
                    particles,
                );
                self.renderer.counts.instance_particles += 1;
            }
            tag::INSTANCE_QUEUED if data.len() >= 4 => self.instance_queued(word(data, 0)),
            tag::INSTANCE_WALK if data.len() >= 4 => {
                if self.views.open().is_some() {
                    self.view_place(word(data, 0));
                } else {
                    // A blend of the main view: the table draws it at its place in the shown
                    // list, so the place is not used.
                }
            }
            tag::INSTANCE_DELETE if data.len() >= 4 => {
                self.instance_take(word(data, 0));
                self.retained_remove(word(data, 0));
            }
            tag::INSTANCE_CENSUS if data.len() >= 4 => self.instance_census(data),
            tag::LIGHT if data.len() >= 112 => {
                // The engine keeps the radius of a point light in its specular colour
                // (`game_dynamicLightTest` 0x4D3039). The device values carry that colour times
                // the dimmer, so a dim or flickering light's reach would follow its dimmer; the
                // word after them is the radius itself. It goes into the first specular word,
                // which `light_data` reads as the radius (no shading reads the specular of a
                // light).
                let mut light: [u8; 104] = data[4..108].try_into().unwrap();
                light[20..24].copy_from_slice(&data[108..112]);
                self.renderer.lights_known.insert(word(data, 0), light);
                self.renderer.counts.light_records += 1;
                self.retained.light_changed(word(data, 0), &light);
            }
            tag::LIGHT_GONE if data.len() >= 4 => {
                // The engine gives the key to the next light it makes: that light comes as a
                // new record.
                self.renderer.lights_known.remove(&word(data, 0));
                self.renderer.counts.lights_gone += 1;
                self.retained.light_gone(word(data, 0));
            }
            tag::LAND_GRID => {
                // A changed grid takes its slots at once: the record comes at the start of the
                // world scene, before the world's draws.
                if self.land_grid.record(data) {
                    let land_blend = self
                        .extension
                        .as_deref()
                        .map_or(LandBlendMode::Off, |extension| extension.land_blend());
                    self.land_grid.take_slots(&mut self.renderer, land_blend);
                }
            }
            tag::MAP_MARKS if data.len() >= 12 => {
                let origin = [word(data, 0) as i32, word(data, 4) as i32];
                self.retained.set_map_marks(origin, word(data, 8));
                self.renderer.counts.map_marks_records += 1;
            }
            tag::INSTANCE_CAST if data.len() >= 8 => {
                let off = word(data, 4) != 0;
                self.retained.set_cast(word(data, 0), !off);
                self.renderer.counts.cast_records[usize::from(!off)] += 1;
            }
            tag::WORLD_LIGHTS if data.len() >= 4 => {
                let count = (word(data, 0) as usize).min((data.len() - 4) / 4);
                let keys: Vec<u32> = (0..count).map(|i| word(data, 4 + i * 4)).collect();
                self.retained.set_world_lights(&keys, &self.renderer.lights_known);
            }
            tag::FRAME_END => {
                self.renderer.counts.frames += 1;
                return true;
            }
            tag::CALL => {
                let arguments = &data[16..];
                match word(data, 0) {
                    CALL_VIEWPORT => {
                        let viewport = &arguments[word(data, 12) as usize * 4..];
                        if viewport.len() >= 24 {
                            let rectangle = [
                                word(viewport, 0) as f32,
                                word(viewport, 4) as f32,
                                word(viewport, 8) as f32,
                                word(viewport, 12) as f32,
                            ];
                            let viewport = (rectangle, [float(viewport, 16), float(viewport, 20)]);
                            self.stream.viewport = Some(viewport);
                            if self.stream.back_buffer {
                                self.items.push(Item::Viewport(viewport));
                            }
                        }
                    }
                    CALL_CREATE_TEXTURE => {
                        // Width, height, levels, usage, format, pool. D3DUSAGE_RENDERTARGET is 1.
                        let handle = word(data, 8);
                        if handle != 0 && word(arguments, 12) & 1 != 0 {
                            self.renderer.render_texture(handle, word(arguments, 0), word(arguments, 4));
                        } else if handle != 0 {
                            self.renderer.empty_texture(
                                handle,
                                word(arguments, 0),
                                word(arguments, 4),
                                word(arguments, 8),
                                word(arguments, 16),
                            );
                        }
                    }
                    CALL_TEXTURE_LEVEL => {
                        // Texture, level; the handle that the call gave is the surface.
                        if word(data, 8) != 0 && word(arguments, 4) == 0 {
                            self.renderer.surfaces.insert(word(data, 8), word(arguments, 0));
                        }
                    }
                    CALL_RENDER_TARGET => {
                        // The colour surface and the depth surface. A surface of a texture
                        // that this program made is that texture; each other one is the
                        // back buffer.
                        let texture = self
                            .renderer
                            .surfaces
                            .get(&word(arguments, 0))
                            .copied()
                            .filter(|handle| self.renderer.targets.contains_key(handle));
                        self.stream.back_buffer = calls_target_draws(texture.is_some(), self.wants_texture);
                        if texture != self.target {
                            self.target = texture;
                            // Back in the back buffer: the next target group has a plan state
                            // of its own again.
                            if texture.is_none() {
                                self.target_plan.frame_start();
                            }
                            if self.drawing() {
                                self.items.push(Item::Target(texture));
                            }
                        }
                    }
                    CALL_COPY_PIXELS => {
                        // Source surface, rectangles, their number, destination surface,
                        // points. With pixels, the source is an image surface: the game read
                        // a rendered texture, changed the pixels, and now writes them back.
                        let pixels = &arguments[(word(data, 12) as usize * 4).min(arguments.len())..];
                        // The record names the texture, or the surface is one that a call
                        // of the stream gave.
                        let named = (pixels.len() >= 20 && word(pixels, 16) != 0).then(|| word(pixels, 16));
                        let texture = named.or_else(|| self.renderer.surfaces.get(&word(arguments, 12)).copied());
                        if let (Some(texture), true) = (texture, pixels.len() >= 20) {
                            // The draws into the texture come first: a write of a texture is
                            // done before the commands that are not sent yet.
                            let touch = super::split::Touch {
                                reads: Vec::new(),
                                writes: vec![texture],
                            };
                            self.flush_split(Some(touch), |player| {
                                player
                                    .renderer
                                    .target_pixels(texture, word(pixels, 0), word(pixels, 4), &pixels[20..])
                            });
                        }
                    }
                    CALL_CLEAR if self.drawing() && self.stream.back_buffer => {
                        // Rectangles, their address, flags, colour, depth, stencil.
                        let flags = word(arguments, 8);
                        let clear_color = (flags & 1 != 0).then(|| {
                            // The alpha of the back buffer is 1: see the colour write of a draw.
                            let c = color(word(arguments, 12));
                            wgpu::Color {
                                r: c[0] as f64,
                                g: c[1] as f64,
                                b: c[2] as f64,
                                a: 1.0,
                            }
                        });
                        // The game's value, in the convention of the depth (`depth::clear`).
                        let clear_depth = (flags & 2 != 0).then(|| depth::clear(float(arguments, 16)));
                        let clear_stencil = (flags & 4 != 0).then(|| word(arguments, 20));
                        if clear_depth.is_some() {
                            for step in self.plan_now().depth_clear() {
                                if matches!(step, plan::Step::SortedBlends(_)) {
                                    self.renderer.counts.blends_before_clear += 1;
                                }
                                self.plan_step(step);
                            }
                        }
                        self.items.push(Item::Clear(clear_color, clear_depth, clear_stencil));
                    }
                    _ => {}
                }
            }
            // The view and the projection of the camera (D3DTS_VIEW is 2 and
            // D3DTS_PROJECTION is 3). The draws of the game come as shape records and as
            // draws with their vertices, each with its own state; a command of another
            // kind does nothing.
            tag::COMMAND => match word(data, 0) {
                COMMAND_TRANSFORM if data.len() >= 16 + 64 => {
                    let state = word(data, 4);
                    match state {
                        2 => self.stream.view = floats(data, 16),
                        3 => self.stream.projection = floats(data, 16),
                        _ => {}
                    }
                    // A scene of a view of its own has its view once it set its camera.
                    if self.views.camera_set(state) {
                        self.note_view_facts();
                    }
                }
                _ => {}
            },
            _ if !tag::is_known(tag) => {
                let counts = &mut self.renderer.counts;
                if counts.unknown_records == 0 {
                    counts.unknown_tag = tag;
                    println!(
                        "record of the tag {tag}, which this build does not know: skipped (the plugin is another build)"
                    );
                }
                counts.unknown_records += 1;
            }
            _ => {}
        }
        false
    }

    /// Refuses a record shorter than its tag needs: counted, and the first of each tag in the
    /// log with the tag, the length and the length needed.
    fn refuse(&mut self, tag: u32, length: usize, needed: usize) {
        let counts = &mut self.renderer.counts;
        counts.short_records += 1;
        let bit = 1u64 << tag.min(63);
        if counts.refused_tags & bit == 0 {
            counts.refused_tags |= bit;
            println!("record of the tag {tag} ({}): {length} bytes, {needed} needed: refused (the first such record of this tag; the count is in the report)", tag::name(tag));
        }
    }

    /// A draw with its vertices in the record. This program does the vertex format of the
    /// films of the game: a position on the screen, a colour and one texture coordinate
    /// (D3DFVF_XYZRHW | D3DFVF_DIFFUSE | D3DFVF_TEX1, 28 bytes).
    pub(crate) fn draw_up(&mut self, data: &[u8]) {
        let (texture, vertex_format, stride, kind, primitives) = (
            word(data, 0),
            word(data, 4),
            word(data, 8) as usize,
            word(data, 12),
            word(data, 16) as usize,
        );
        let vertices = &data[20..];
        if vertex_format != 0x144 || stride != 28 || !self.stream.back_buffer || !(4..=6).contains(&kind) {
            return;
        }
        self.film_draws += 1;
        if self.film_draws >= FILM_SHOT_DRAW {
            if let Some(path) = self.film_shot.take() {
                self.shots.push(path);
            }
        }
        let count = vertices.len() / stride;
        let size = self.asked_size_of_target();
        let (width, height) = (size.0 as f32, size.1 as f32);
        // The centre of a pixel is at a whole number in Direct3D 8, and at a half here.
        let vertex = |i: usize| -> [f32; 10] {
            let v = &vertices[i * stride..];
            let c = color(word(v, 16));
            [
                (float(v, 0) + 0.5) / width * 2.0 - 1.0,
                1.0 - (float(v, 4) + 0.5) / height * 2.0,
                float(v, 8).clamp(0.0, 1.0),
                1.0,
                c[0],
                c[1],
                c[2],
                c[3],
                float(v, 20),
                float(v, 24),
            ]
        };
        // A triangle list from a list, a strip or a fan.
        let mut list: Vec<f32> = Vec::new();
        for n in 0..primitives {
            let corners = match kind {
                4 => [n * 3, n * 3 + 1, n * 3 + 2],
                5 if n % 2 == 0 => [n, n + 1, n + 2],
                5 => [n + 1, n, n + 2],
                _ => [0, n + 1, n + 2],
            };
            if corners.iter().all(|i| *i < count) {
                for i in corners {
                    list.extend_from_slice(&vertex(i));
                }
            }
        }
        if list.is_empty() {
            return;
        }
        let renderer = &mut self.renderer;
        // The samples of the targets of the draw: the pass that draws it opens later.
        let samples = if self.target.is_none() { renderer.samples } else { 1 };
        let pipeline = renderer.screen_pipeline(samples, crate::pass_target(self.target.is_some()));
        let clock = ticks::Clock::now();
        let buffer = renderer.device.counted_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("screen draw"),
            contents: bytemuck::cast_slice(&list),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let view = renderer.textures.get(&texture).unwrap_or(&renderer.white).clone();
        let group = crate::gpu::frame_group(
            &renderer.device,
            &wgpu::BindGroupDescriptor {
                label: Some("screen draw"),
                layout: renderer.screen_layout.as_ref().unwrap(),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(renderer.screen_sampler.as_ref().unwrap()),
                    },
                ],
            },
        );
        renderer.counts.times[TIME_BUFFERS] += clock.elapsed();
        self.view_world_items();
        self.items.push(Item::Screen(ScreenDraw {
            texture,
            pipeline,
            group,
            buffer,
            vertices: (list.len() / 10) as u32,
        }));
    }

    /// The size of the target that the game draws into.
    pub(crate) fn size_of_target(&self) -> (u32, u32) {
        self.target
            .and_then(|handle| self.renderer.targets.get(&handle))
            .map_or(self.frame_size, |texture| texture.size)
    }

    /// The size that the game asked for of the target that it draws into: the size of its
    /// screen coordinates. It differs from [`Player::size_of_target`] for a texture made smaller
    /// ([`target_size`]).
    pub(crate) fn asked_size_of_target(&self) -> (u32, u32) {
        self.target
            .and_then(|handle| self.renderer.targets.get(&handle))
            .map_or(self.frame_size, |texture| texture.asked)
    }

    /// A shape record: the draws of the object from its geometry and material records, one
    /// for each pass of the state derived from its material.
    pub(crate) fn shape(&mut self, data: &[u8]) {
        let (geometry, material, flags, light_count, ambient) = (
            word(data, 0),
            word(data, 4),
            word(data, 8),
            word(data, 12) as usize,
            word(data, 16),
        );
        self.renderer.counts.shape_records += 1;
        let colours: [f32; 14] = core::array::from_fn(|i| float(data, 84 + i * 4));
        let bone_count = word(data, 140) as usize;
        let lights_at = 20 + 64 + 56 + 4;
        // The stages of the texture effects: the environment map, the fog map.
        let effects_at = lights_at + light_count * 4;
        let has_effects = flags & shape::EFFECTS != 0;
        // The fog of the draw: colour, start, end, range fog.
        let fog_at = effects_at + if has_effects { 2 * EFFECT_STAGE_WORDS * 4 } else { 0 };
        let has_fog = flags & shape::FOG != 0;
        let bones_at = fog_at + if has_fog { 16 } else { 0 };
        if data.len() < bones_at + bone_count * 64 {
            self.renderer.counts.shape_missing += 1;
            return;
        }
        let effects: Option<[[u32; EFFECT_STAGE_WORDS]; 2]> = has_effects.then(|| {
            core::array::from_fn(|e| core::array::from_fn(|i| word(data, effects_at + (e * EFFECT_STAGE_WORDS + i) * 4)))
        });
        self.stream.shape_fog = has_fog.then(|| core::array::from_fn(|i| word(data, fog_at + i * 4)));
        if let Some(fog) = self.stream.shape_fog {
            self.stream.fog = fog;
        }
        // The lights of the draw from their records: the key, then the D3DLIGHT8.
        let lights = &mut self.stream.shape.lights;
        lights.clear();
        for i in 0..light_count {
            let key = word(data, lights_at + i * 4);
            match self.renderer.lights_known.get(&key) {
                Some(values) => {
                    lights.extend_from_slice(&key.to_le_bytes());
                    lights.extend_from_slice(values);
                }
                None => self.renderer.counts.light_missing += 1,
            }
        }
        self.stream.shape.ambient = ambient;
        // The bones of a skinned shape go to the palette of the frame.
        self.stream.shape_bones = (bone_count != 0).then(|| {
            let first = self.frame_bones.len() as u32;
            for b in 0..bone_count {
                self.frame_bones.push(floats(data, bones_at + b * 64));
            }
            self.renderer.counts.shape_skinned += 1;
            (first, bone_count as u32)
        });
        // A particle system: its geometry for the frame comes from the record itself.
        if flags & shape::PARTICLES != 0 {
            let tail = bones_at + bone_count * 64;
            let count = if data.len() >= tail + 32 {
                word(data, tail) as usize
            } else {
                0
            };
            let at = tail + 32;
            if count == 0 || data.len() < at + count * 20 {
                self.renderer.counts.shape_missing += 1;
                return;
            }
            let axes: [f32; 6] = core::array::from_fn(|i| float(data, tail + 8 + i * 4));
            self.renderer.particles(
                geometry,
                float(data, tail + 4),
                [axes[0], axes[1], axes[2]],
                [axes[3], axes[4], axes[5]],
                &data[at..at + count * 20],
            );
        }
        self.stream.shape_queued = flags & shape::QUEUED != 0;
        self.draw_shape(
            geometry,
            material,
            flags,
            core::array::from_fn(|i| float(data, 20 + i * 4)),
            &colours,
            effects.as_ref(),
        );
    }

    /// A geometry sent again under its handle (a morpher or a UV controller changed its
    /// vertices or its texture coordinates: a new revision of the same data object): the
    /// slots of the instances that draw it are made again, with the new ranges of the
    /// buffers. The instances come from a scan of the records: a frame changes few
    /// geometries.
    /// Engine-rules R6 (the skill wgpu-renderer-dev).
    pub(crate) fn geometry_changed(&mut self, handle: u32) {
        let changed = self.instances_of(handle);
        for (id, r) in changed {
            self.retained_insert(id, &r);
            self.retained.counts.refreshed += 1;
        }
    }

    /// The geometries that went in the last frame: an instance of the table that still names
    /// one leaves the table before the ranges of the geometry go back to the pools, because
    /// its slot holds those ranges. The plugin sends an instance's delete before the delete of
    /// its geometry, so this finds an instance only when a shape got other data while it lived
    /// (`counts.geometry_orphans`). A handle is the serial of one geometry data, so a later
    /// data never comes under it: the plugin sends the instance again with the handle of its
    /// new data (at its next check of the handles). One scan of the records for each frame
    /// with such deletes.
    pub(crate) fn orphans_of_gone_geometry(&mut self) {
        if self.gone_geometries.is_empty() {
            return;
        }
        let gone = std::mem::take(&mut self.gone_geometries);
        let orphans: Vec<u32> = gone
            .iter()
            .flat_map(|&handle| self.instances_of(handle).into_iter().map(|(id, _)| id))
            .collect();
        for id in orphans {
            self.retained_remove(id);
            self.renderer.counts.geometry_orphans += 1;
        }
    }

    /// The materials of `MATERIAL_GONE` records go, with their derived states, when no
    /// instance names them: the slots of the table read their material at each frame. One
    /// scan of the instances in a frame after a new record, and in every 64th frame while some
    /// wait (an instance gets its handles noted again within 64 frames).
    pub(crate) fn drop_gone_materials(&mut self) {
        if self.gone_materials.is_empty()
            || !(std::mem::take(&mut self.gone_materials_new) || self.renderer.counts.frames % 64 == 0)
        {
            return;
        }
        let named: FxHashSet<u32> = self.instances.values().map(|r| r.material).collect();
        let (waiting, going): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.gone_materials)
            .into_iter()
            .partition(|handle| named.contains(handle));
        self.gone_materials = waiting;
        if going.is_empty() {
            return;
        }
        let going: FxHashSet<u32> = going.into_iter().collect();
        for handle in &going {
            if self.renderer.materials.remove(handle).is_some() {
                self.renderer.counts.materials_gone += 1;
            }
        }
        self.renderer.derived.retain(|(material, _), _| !going.contains(material));
    }

    /// An instance into `instances` and its id under its geometry in `by_geometry`.
    fn instance_put(&mut self, id: u32, retained: Retained) {
        if let Some(old) = self.instances.insert(id, retained) {
            if old.geometry == retained.geometry {
                return;
            }
            self.by_geometry_remove(old.geometry, id);
        }
        self.by_geometry.entry(retained.geometry).or_default().push(id);
    }

    /// An instance out of `instances` and `by_geometry`.
    fn instance_take(&mut self, id: u32) {
        if let Some(old) = self.instances.remove(&id) {
            self.by_geometry_remove(old.geometry, id);
        }
        self.instance_made.remove(&id);
    }

    /// The plugin's list of its instances ([`tag::INSTANCE_CENSUS`]). An instance held here that
    /// the list lacks lost its delete: nothing would hide it or remove it any more, and it
    /// would stay drawn at its last place. It is logged, and removed. A line gives the counts:
    /// the ids listed, those of them not held here, and the orphans, with the frame (the check
    /// of a capture's prologue, W863, compares the live helper's and the replay's lines).
    pub(crate) fn instance_census(&mut self, data: &[u8]) {
        let count = (word(data, 0) as usize).min((data.len() - 4) / 4);
        let listed: Vec<u32> = (0..count).map(|i| word(data, 4 + i * 4)).collect();
        let held = || self.instances.keys().copied().chain(self.retained.ids());
        let not_held = not_held_of(held(), &listed);
        let orphans = orphans_of(held(), &listed);
        println!(
            "instance census: {} listed, {not_held} not held, {} orphans, frame {}",
            listed.len(),
            orphans.len(),
            self.renderer.counts.frames
        );
        self.renderer.counts.instance_censuses += 1;
        for id in orphans {
            self.renderer.counts.instance_orphans += 1;
            if self.renderer.counts.instance_orphans <= MOST_ORPHAN_LINES {
                self.log_orphan(id);
            }
            self.instance_take(id);
            self.retained_remove(id);
        }
    }

    fn log_orphan(&self, id: u32) {
        let now = self.renderer.counts.frames;
        let (first, last, name) = self
            .instance_made
            .get(&id)
            .map_or((now, now, ""), |made| (made.first_frame, made.last_frame, &made.name[..]));
        let bound = self.retained.first_slot_bound(id).unwrap_or([0.0; 4]);
        // In the main view's last list.
        let visible = self.retained.listed(id);
        match self.instances.get(&id) {
            Some(r) => println!(
                "instance census: orphan {id} '{name}': class {}, flags {:#x}, geometry {:#x}, material {:#x}, at {:.1} {:.1} {:.1}, bound {bound:?}, visible {visible}, records from frame {first} to {last}, now {now}; removed",
                r.class, r.flags, r.geometry, r.material, r.exact[0], r.exact[1], r.exact[2]
            ),
            None => println!("instance census: orphan {id} '{name}': in the table only, bound {bound:?}, visible {visible}, records from frame {first} to {last}, now {now}; removed"),
        }
    }

    fn by_geometry_remove(&mut self, geometry: u32, id: u32) {
        if let Some(ids) = self.by_geometry.get_mut(&geometry) {
            if let Some(at) = ids.iter().position(|&other| other == id) {
                ids.swap_remove(at);
            }
            if ids.is_empty() {
                self.by_geometry.remove(&geometry);
            }
        }
    }

    /// The instances of the table whose geometry is `handle`.
    fn instances_of(&self, handle: u32) -> Vec<(u32, Retained)> {
        let Some(ids) = self.by_geometry.get(&handle) else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| self.instances.get(id).map(|r| (*id, *r)))
            .filter(|(_, r)| r.flags & INSTANCE_BLOCK != 0)
            .collect()
    }

    /// A texture that got made levels after slots of the table pinned its handle: its record came
    /// after the instances that draw it (a capture that starts with a purge of the textures). The
    /// slots took their samplers without the rule of a point stage over made levels
    /// (`sky_read::level_filter`, verdict 1019), so the instances whose material names the
    /// texture go into the table again, as for a geometry sent again. A pass of a shape record is
    /// made at each draw, and needs nothing.
    fn texture_made_late(&mut self, handle: u32) {
        let materials = &self.renderer.materials;
        let names_texture = |material: u32| {
            materials.get(&material).is_some_and(|m| {
                m.maps
                    .iter()
                    .chain([&m.environment, &m.fog_map])
                    .any(|map| map.texture == handle)
            })
        };
        let late: Vec<(u32, Retained)> = self
            .instances
            .iter()
            .filter(|(_, r)| r.flags & INSTANCE_BLOCK != 0 && names_texture(r.material))
            .map(|(id, r)| (*id, *r))
            .collect();
        for (id, r) in late {
            self.retained_insert(id, &r);
            self.retained.counts.refreshed_for_texture += 1;
        }
    }

    /// An instance record: into the table, by its id.
    /// `move_check`: the id and the values of an `INSTANCE_MOVE` record just before.
    pub(crate) fn instance(&mut self, data: &[u8], move_check: Option<(u32, Retained)>) {
        let retained = Retained {
            class: word(data, 4),
            flags: word(data, 8),
            geometry: word(data, 12),
            material: word(data, 16),
            rotation: core::array::from_fn(|i| float(data, 20 + i * 4)),
            exact: core::array::from_fn(|i| double(data, 68 + i * 8)),
            stored: core::array::from_fn(|i| float(data, 92 + i * 4)),
            colours: core::array::from_fn(|i| float(data, 104 + i * 4)),
            bound: core::array::from_fn(|i| float(data, 160 + i * 4)),
        };
        let id = word(data, 0);
        let frame = self.renderer.counts.frames;
        // A new instance is new content; a known one that enters the table too (below).
        if !self.instance_made.contains_key(&id) {
            self.changed("new instance");
        }
        self.instance_made
            .entry(id)
            .or_insert_with(|| InstanceMade {
                first_frame: frame,
                last_frame: frame,
                name: String::from_utf8_lossy(data.get(176..).unwrap_or_default()).into(),
            })
            .last_frame = frame;
        if let Some((_, moved)) = move_check.filter(|(moved_id, _)| *moved_id == id) {
            self.renderer.counts.moves_checked += 1;
            if moved != retained {
                self.renderer.counts.moves_different += 1;
            }
        }
        self.instance_put(id, retained);
        self.renderer.counts.instance_records += 1;
        if retained.flags & INSTANCE_BLOCK != 0 {
            if !self.retained.update_place(id, &retained) {
                self.changed("instance into the table");
                self.retained_insert(id, &retained);
            }
            // The record sets the cast on (`tag::INSTANCE_CAST`): after a reset the plugin sends
            // the state again only at a change from on.
            self.retained.set_cast(id, true);
        } else {
            self.retained_remove(id);
        }
    }

    /// A move of a known instance ([`tag::INSTANCE_MOVE`]): the new rotation, exact and stored
    /// translations and bound over its last record, moved in place as a full record would be.
    pub(crate) fn instance_move(&mut self, data: &[u8]) {
        let id = word(data, 0);
        let Some(mut retained) = self.instances.get(&id).copied() else {
            self.renderer.counts.instance_missing += 1;
            return;
        };
        retained.rotation = core::array::from_fn(|i| float(data, 4 + i * 4));
        retained.exact = core::array::from_fn(|i| double(data, 52 + i * 8));
        retained.stored = core::array::from_fn(|i| float(data, 76 + i * 4));
        retained.bound = core::array::from_fn(|i| float(data, 88 + i * 4));
        self.instance_put(id, retained);
        self.renderer.counts.instance_moves += 1;
        if let Some(made) = self.instance_made.get_mut(&id) {
            made.last_frame = self.renderer.counts.frames;
        }
        self.move_check = Some((id, retained));
        if retained.flags & INSTANCE_BLOCK != 0 && !self.retained.update_place(id, &retained) {
            self.retained_insert(id, &retained);
        }
    }

    /// A state of the UV controller of a geometry ([`tag::GEOMETRY_UV`]).
    pub(crate) fn geometry_uv_record(&mut self, data: &[u8]) {
        let (handle, unique, set_flags) = (word(data, 0), word(data, 4), word(data, 8));
        let state: [f32; 4] = core::array::from_fn(|i| float(data, 12 + i * 4));
        let Some(geometry) = self.renderer.geometries.get(&handle).filter(|g| g.unique == Some(unique)) else {
            return;
        };
        let set = set_flags & 0xFFFF;
        let uv = if set_flags >> 16 & 1 != 0 {
            crate::uv_animation::UvAnimation {
                set,
                base: state,
                now: state,
            }
        } else if let Some(uv) = geometry.uv.filter(|uv| uv.set == set) {
            crate::uv_animation::UvAnimation { now: state, ..uv }
        } else {
            return;
        };
        self.geometry_uv(handle, Some(uv));
    }

    /// Sets the UV state of a geometry, and the texture transforms of the table's slots of
    /// its instances.
    pub(crate) fn geometry_uv(&mut self, handle: u32, uv: Option<crate::uv_animation::UvAnimation>) {
        if let Some(geometry) = self.renderer.geometries.get_mut(&handle) {
            geometry.uv = uv;
        }
        if let Some(ids) = self.by_geometry.get(&handle) {
            for &id in ids {
                self.retained.set_uv(id, uv.as_ref());
            }
        }
    }

    /// The place of a sorted blend of the table in the flush of the engine's queue: it waits
    /// with the engine's queued draws and keeps its place among them
    /// (`draw_retained_sorted`). Its key for the blends without a place is the centre of its
    /// bound. The place counts in a scene of the world camera in the back buffer, also
    /// before the world began: in a view where the table holds every shape of the world the
    /// engine draws nothing before its queue flushes, and the world begins at the scene's
    /// end (`Plan::scene_end`), before the sorted blends of the scene.
    pub(crate) fn instance_queued(&mut self, id: u32) {
        if self.retained.centre_of(id).is_none() {
            self.renderer.counts.queued_unknown += 1;
            return;
        }
        // A scene with a view of its own: its sorted blends draw in their order of arrival at
        // the flush in that view ([`engine::views`]).
        if self.views.open().is_some() {
            let place = self.saved_place(id);
            self.views.queued(place);
            return;
        }
        let kind = self.plan.scene_kind;
        let world_camera = kind == engine::scene::SCENE_WORLD || engine::scene::later_world_scene(kind);
        if !world_camera || self.target.is_some() {
            self.renderer.counts.queued_outside += 1;
            return;
        }
        let generation = self.plan.defer();
        if generation != 0 {
            // Risk 34: a place after the frame's first sorted blends: the kept list was taken.
            self.renderer.counts.queued_late_places += 1;
        }
        self.frame_sorted.push((crate::Waiting::Table(id), generation));
    }

    /// The view of the open scene of a view of its own, from the camera of its render
    /// ([`engine::views::Views::camera_set`]): the scene's origin and target come with its
    /// record, and its view and projection after it.
    fn note_view_facts(&mut self) {
        let (view, projection, origin, target_size, values) = (
            self.stream.view,
            self.stream.projection,
            self.stream.origin,
            self.size_of_target(),
            self.retained_values,
        );
        self.views.note_facts(|| engine::views::ViewFacts {
            view,
            projection,
            origin,
            target_size,
            values,
        });
    }

    /// A draw comes in the open scene of a view of its own: the items of its world's start go
    /// before it, once for the scene. Only after the world of the scene began
    /// ([`Player::view_world_begun`]): the sky of a view of the world camera draws first.
    pub(crate) fn view_world_items(&mut self) {
        let Some(group) = self.views.open().filter(|_| self.view_world_begun && self.drawing()) else {
            return;
        };
        self.view_tier_item(group);
    }

    /// The world of the open scene of a view of its own begins, and the view has parts of the
    /// full tier that the extension draws ([`Additions::TIER_DRAWN`]): the item with the view's facts
    /// goes before the scene's first draw of the world, once for the scene (D82 section 3.4f).
    /// The main view gets its parts from [`Item::WorldStart`], not from here.
    fn view_tier_item(&mut self, group: usize) {
        let Some(open) = self.views.group(group) else { return };
        let parts = view_kind::tier_parts(open.kind, open.additions);
        if parts.intersect(Additions::TIER_BEFORE).is_empty() || open.tier_begun {
            return;
        }
        let key = ViewKey::of_view(open.view_slot(), open.kind, open.place, open.repeat);
        if let Some(open) = self.views.group_mut(group) {
            open.tier_begun = true;
        }
        if self.extension.is_none() {
            self.renderer.counts.tier_unserved += 1;
            return;
        }
        self.note_early_world_draws("the tier start");
        let facts = self.tier_facts(key);
        self.items.push(Item::TierStart(facts, parts));
    }

    /// The calls at the end of the open scene of a view of its own, at `point`: the grass
    /// ([`Additions::TIER_AFTER`]) goes after the sorted blends of the flush of the scene's sorted
    /// queue, or after those of the scene's end, whichever comes first, and the post chain of a
    /// picture ([`Additions::TIER_POST`]) goes at the scene's end, after the grass. Each goes once
    /// for the scene ([`engine::views::end_calls_due`]). A scene whose world did not begin gets
    /// none.
    pub(crate) fn view_tier_end_items(&mut self, group: usize, point: engine::views::TierPoint) {
        let Some(open) = self.views.group(group) else { return };
        if !self.view_world_begun || !self.drawing() {
            return;
        }
        let parts = view_kind::tier_parts(open.kind, open.additions);
        let due = engine::views::end_calls_due(parts, (open.tier_ended, open.tier_posted), point);
        let key = ViewKey::of_view(open.view_slot(), open.kind, open.place, open.repeat);
        if let Some(open) = self.views.group_mut(group) {
            open.tier_ended |= due.grass;
            open.tier_posted |= due.post;
        }
        for (wanted, item) in [
            (due.grass, Item::TierEnd as fn(Box<WorldFacts>, Additions) -> Item),
            (due.post, Item::TierPost),
        ] {
            if !wanted {
                continue;
            }
            if self.extension.is_none() {
                self.renderer.counts.tier_unserved += 1;
                continue;
            }
            let facts = self.tier_facts(key);
            self.items.push(item(facts, parts));
        }
    }

    /// The facts of the open scene of a view of its own for a call of the extension: the
    /// stream's world facts, with the view's key and the samples of its pass.
    fn tier_facts(&mut self, key: ViewKey) -> Box<WorldFacts> {
        let mut facts = self.world_facts(true);
        facts.view_key = key;
        facts.samples = self.target_samples();
        facts.target = crate::pass_target(self.target.is_some());
        facts.target_format = self.renderer.pass_format(facts.target);
        Box::new(facts)
    }

    /// The samples for each pixel of the pass that the scene in progress draws into: a rendered
    /// texture has one, the back buffer the frame's count ([`Renderer::samples`]).
    pub(crate) fn target_samples(&self) -> u32 {
        view_kind::pass_samples(self.target.is_some(), self.renderer.samples)
    }

    /// A place of the instance with its transform and its pose as they are now: the plugin sends
    /// the records of a display before its place.
    fn saved_place(&self, id: u32) -> engine::views::SavedPlace {
        let shown = self.instances.get(&id).copied();
        let skinned = shown.is_some_and(|shown| crate::retained::skinned(&shown));
        engine::views::SavedPlace {
            id,
            shown,
            bones: if skinned {
                self.retained.bones_now(id).to_vec()
            } else {
                Vec::new()
            },
            ..Default::default()
        }
    }

    /// A place of a retained shape in a scene with a view of its own ([`engine::views`]): the
    /// place in its run.
    pub(crate) fn view_place(&mut self, id: u32) {
        // Without the walk marked, a place begins the world: the engine walks the sky root
        // first, and the sky's instances have places too, so a place of an instance that is not
        // of the sky is in the world.
        let walk_marked = self.stream.world_walk && self.views.scene_walk_due();
        if !walk_marked && crate::retained::place_begins_world(self.instances.get(&id).map(|r| r.class)) {
            self.begin_view_world();
        }
        self.view_world_items();
        let Some(open) = self.views.open() else { return };
        let adjacent = matches!(self.items.last(), Some(&Item::ViewPlaces(group, _)) if group == open);
        let known = self.retained.centre_of(id).is_some();
        let place = self.saved_place(id);
        match self.views.place(place, known, adjacent) {
            engine::views::Place::Outside | engine::views::Place::Joined => {}
            engine::views::Place::Unknown => self.renderer.counts.view_unknown += 1,
            engine::views::Place::New(group, run) => {
                // A main view with a root of its own (the world camera on a mod's subject)
                // starts the world of the frame at its first place.
                let (extension, in_back_buffer) =
                    (self.extension.is_some(), self.stream.back_buffer && self.target.is_none());
                for step in self.plan_now().view_first_place(extension, in_back_buffer, walk_marked) {
                    self.plan_step(step);
                }
                if self.drawing() {
                    self.items.push(Item::ViewPlaces(group, run));
                }
            }
        }
    }

    /// A draw of an instance: the draws of the shape from the instance, the ambient light
    /// and the lights of the record. The translation of the world matrix is the exact one
    /// of the instance relative to the origin of the scene, as the plugin makes it for a
    /// shape record.
    pub(crate) fn instance_draw(&mut self, data: &[u8]) {
        let (id, ambient, flags) = (word(data, 0), word(data, 4), word(data, 8));
        // The stages of the texture effects, as the shape record has them: the engine's, for
        // the camera of this draw.
        let has_effects = flags & shape::EFFECTS != 0;
        let fog_at = if has_effects { 12 + 2 * EFFECT_STAGE_WORDS * 4 } else { 12 };
        let has_fog = flags & shape::FOG != 0;
        let count_at = if has_fog { fog_at + 16 } else { fog_at };
        if data.len() < count_at + 4 {
            self.renderer.counts.shape_missing += 1;
            return;
        }
        let light_count = word(data, count_at) as usize;
        let lights_at = count_at + 4;
        if data.len() < lights_at + light_count * 4 {
            self.renderer.counts.shape_missing += 1;
            return;
        }
        let Some(retained) = self.instances.get(&id).copied() else {
            self.renderer.counts.instance_missing += 1;
            return;
        };
        self.renderer.counts.instance_draws += 1;
        self.stream.object_class = retained.class;
        // A draw of the flush of the engine's sorted queue, as the shape record has it.
        self.stream.shape_queued = flags & shape::QUEUED != 0;
        let mut effects: Option<[[u32; EFFECT_STAGE_WORDS]; 2]> = has_effects
            .then(|| core::array::from_fn(|e| core::array::from_fn(|i| word(data, 12 + (e * EFFECT_STAGE_WORDS + i) * 4))));
        // An effect that moves in the play takes its chain's value, as in the table.
        if let (Some(stages), Some(material)) = (effects.as_mut(), self.renderer.materials.get(&retained.material)) {
            self.retained
                .chain_stages(material, &self.stream.view, self.stream.position, stages);
        }
        self.stream.shape_fog = has_fog.then(|| core::array::from_fn(|i| word(data, fog_at + i * 4)));
        if let Some(fog) = self.stream.shape_fog {
            self.stream.fog = fog;
        }
        self.stream.shape_bones = None;
        let lights = &mut self.stream.shape.lights;
        lights.clear();
        for i in 0..light_count {
            let key = word(data, lights_at + i * 4);
            match self.renderer.lights_known.get(&key) {
                Some(values) => {
                    lights.extend_from_slice(&key.to_le_bytes());
                    lights.extend_from_slice(values);
                }
                None => self.renderer.counts.light_missing += 1,
            }
        }
        self.stream.shape.ambient = ambient;
        // A skinned instance: the palette of its bones follows the lights, and its world is the
        // identity, as the shape record of a skinned draw has it.
        let skinned = flags & shape::SKINNED != 0;
        if skinned {
            let bones_at = lights_at + light_count * 4;
            let bone_count = if data.len() >= bones_at + 4 {
                word(data, bones_at) as usize
            } else {
                0
            };
            if bone_count == 0 || data.len() < bones_at + 4 + bone_count * 64 {
                self.renderer.counts.shape_missing += 1;
                return;
            }
            let first = self.frame_bones.len() as u32;
            for b in 0..bone_count {
                self.frame_bones.push(floats(data, bones_at + 4 + b * 64));
            }
            self.renderer.counts.shape_skinned += 1;
            self.stream.shape_bones = Some((first, bone_count as u32));
        }
        let mut world = IDENTITY;
        if !skinned {
            world[..12].copy_from_slice(&retained.rotation);
            // The translation as the shape record of the draw would have it: the exact one
            // less the origin of the scene for a relative draw, the stored one of the engine
            // else.
            let relative = retained.flags & shape::RELATIVE != 0;
            for i in 0..3 {
                world[12 + i] = match (relative, self.stream.origin) {
                    (true, Some(origin)) => (retained.exact[i] - origin[i]) as f32,
                    (true, None) => retained.exact[i] as f32,
                    (false, _) => retained.stored[i],
                };
            }
            world[15] = 1.0;
        }
        self.draw_shape(
            retained.geometry,
            retained.material,
            retained.flags | (flags & shape::FOG),
            world,
            &retained.colours,
            effects.as_ref(),
        );
        self.stream.shape_bones = None;
    }

    /// The draws of a shape from its geometry and material records: one for each pass of
    /// the state derived from its material. `world` is the world matrix of the draw, with
    /// the flag `RELATIVE` when it is relative to the origin of the scene.
    pub(crate) fn draw_shape(
        &mut self,
        geometry: u32,
        material: u32,
        flags: u32,
        world: [f32; 16],
        colours: &[f32; 14],
        effects: Option<&[[u32; EFFECT_STAGE_WORDS]; 2]>,
    ) {
        let Some((fvf, stride, entries, strips)) = self
            .renderer
            .geometries
            .get(&geometry)
            .map(|g| (g.fvf, g.stride, g.entries, g.strips.clone()))
        else {
            self.renderer.counts.shape_missing += 1;
            return;
        };
        let sets = (fvf >> 8) & 0xF;
        let Some(m) = self.renderer.materials.get(&material).cloned() else {
            self.renderer.counts.shape_missing += 1;
            return;
        };
        let derived = match self.renderer.derived.get(&(material, sets)) {
            Some(d) => d.clone(),
            None => {
                let d = Rc::new(material::derive(&m, sets, self.stream.envmap_lit));
                self.renderer.derived.insert((material, sets), d.clone());
                d
            }
        };
        let shape = &mut self.stream.shape;
        shape.geometry = geometry;
        shape.fvf = fvf;
        shape.stride = stride;
        shape.world = world;
        shape.relative = flags & crate::stream_records::shape::RELATIVE != 0;
        shape.material = material::d3d_material(colours);
        if self.hold_shape(&m, &derived, flags, effects, entries, &strips) {
            self.stream.shape_bones = None;
            return;
        }
        // A draw that cannot change the picture (the faders at rest): `draw` leaves it out once
        // the frame's plan, the extension's classes and its sky have seen it.
        self.stream.shape_keeps = material::draw_keeps_picture(flags, &m, colours[13], derived.passes.len());
        let sky = self.renderer.sky_filter(self.stream.object_class);
        // A draw into the back buffer outside the UI scene is a use of the made levels that it
        // reads (the W762 design 4.8); `draw` drops a draw into another target.
        let scene_kind = if self.target.is_some() {
            self.target_plan.scene_kind
        } else {
            self.plan.scene_kind
        };
        let uses_levels = self.stream.back_buffer && scene_kind != scene::SCENE_UI;
        for pass in 0..derived.passes.len() {
            let state = Pass::new(
                &derived,
                pass,
                &m,
                &self.renderer.textures,
                &self.renderer.made_level_kinds,
                effects,
                sky,
            );
            if uses_levels {
                self.renderer.note_uses(&state);
            }
            // The draw goes into the picture of the character with the Code Patch, which draws
            // a pass that blends in a way of its own. The alpha of the material is the last of
            // its colours.
            let (state, second) = if flags & shape::CODE_PATCH_PICTURE != 0 {
                state.code_patch_picture(colours[13])
            } else {
                (state, None)
            };
            // The primitive type of Direct3D, the first index and the number of indexes.
            // Lines, as a line list of the index entries of the geometry.
            if flags & shape::LINES != 0 {
                for state in core::iter::once(&state).chain(&second) {
                    self.draw(&derived, state, 2, 0, entries / 2 * 2);
                }
            } else if strips.is_empty() {
                for state in core::iter::once(&state).chain(&second) {
                    self.draw(&derived, state, 4, 0, entries / 3 * 3);
                }
            } else {
                // The Code Patch makes its draws at each draw call: for each strip.
                let mut start = 0u32;
                for &length in &strips {
                    for state in core::iter::once(&state).chain(&second) {
                        self.draw(&derived, state, 5, start, (length as u32).max(2));
                    }
                    start += length as u32;
                }
            }
            self.renderer.counts.shape_draws += 1;
        }
        self.stream.shape_keeps = false;
        self.stream.shape_bones = None;
    }

    /// Gives the shape in progress to the extension when it takes it: see [`Extension::hold`].
    /// True when the extension took it; then none of its passes is drawn.
    pub(crate) fn hold_shape(
        &mut self,
        m: &material::Material,
        derived: &material::Derived,
        flags: u32,
        effects: Option<&[[u32; EFFECT_STAGE_WORDS]; 2]>,
        entries: u32,
        strips: &[u16],
    ) -> bool {
        let class = self.stream.object_class;
        // Flag 8 is a particle system, 64 lines, 128 a draw into the picture of the
        // character. Classes 1 to 8 are the sky and the glare of the sun, 10 the water plane.
        let world = self.extension.is_some()
            && self.stream.back_buffer
            && self.target.is_none()
            && scene::world_camera(self.plan.scene_kind)
            && !scene::sky_class(class)
            && class != scene::CLASS_WATER_PLANE
            && flags & (8 | 64 | 128) == 0
            && self.stream.shape_bones.is_none()
            && !derived.passes.is_empty();
        if !world {
            return false;
        }
        // The answers of the frame, as `draw` asks for them at the first draw of the world
        // scene.
        if self.parameters.is_none() && self.plan.scene_kind == scene::SCENE_WORLD {
            self.ask_frame();
        }
        let Some((true, fog_range)) = self.parameters.as_ref().map(|p| (p.hold, p.fog_range)) else {
            return false;
        };
        let shape = &self.stream.shape;
        let Some(layout) = VertexLayout::of(shape.fvf, shape.stride) else {
            return false;
        };
        let frame = self.renderer.geometry_frame;
        let Some((vertices, indexes, base_vertex, geometry_first)) = self
            .renderer
            .geometries
            .get_mut(&shape.geometry)
            .filter(|g| entries <= g.entries)
            .map(|g| {
                g.drawn_in = frame;
                (g.vertex.clone(), g.index.clone(), g.base_vertex, g.first_index)
            })
        else {
            return false;
        };
        let sky = self.renderer.sky_filter(class);
        let pass = Pass::new(
            derived,
            0,
            m,
            &self.renderer.textures,
            &self.renderer.made_level_kinds,
            effects,
            sky,
        );
        // A held shape is a draw of the world: a use of the made levels that it reads.
        self.renderer.note_uses(&pass);
        let facts = DrawFacts {
            class,
            blend_enable: pass.blend[0] != 0,
            source_blend: pass.blend[1],
            destination_blend: pass.blend[2],
            depth_write: derived.depth[1] != 0,
            specular_power: shape.material[16],
            emissive: shape.material[12..16].try_into().unwrap(),
            particles: false,
        };
        if !self.extension.as_mut().is_some_and(|extension| extension.hold(&facts)) {
            return false;
        }
        let (topology, parts) = if strips.is_empty() {
            (wgpu::PrimitiveTopology::TriangleList, vec![(geometry_first, entries / 3 * 3)])
        } else {
            let mut start = geometry_first;
            let parts = strips
                .iter()
                .map(|&length| {
                    let part = (start, (length as u32).max(2));
                    start += length as u32;
                    part
                })
                .collect();
            (wgpu::PrimitiveTopology::TriangleStrip, parts)
        };
        let maps = self.renderer.held_maps(m, layout.coordinates.len() as u32);
        self.stream.fog_range = fog_range;
        self.stream.sky = None;
        let mut lights = Vec::new();
        let mut data = self.stream.draw_data(derived, &pass, &mut self.renderer.counts, &mut lights);
        if let Some(uv) = self.renderer.geometries.get(&self.stream.shape.geometry).and_then(|g| g.uv) {
            crate::uv_animation::compose(&mut data, &uv);
        }
        let origin = self.stream.origin.filter(|_| self.stream.shape.relative);
        let held = HeldDraw {
            facts,
            vertices,
            base_vertex,
            indexes,
            layout,
            topology,
            parts,
            data,
            origin,
            lights,
            maps,
            depth: [
                (derived.depth[0] != 0) as u32,
                (derived.depth[1] != 0) as u32,
                derived.depth[2],
            ],
            cull: derived.cull,
            stencil: derived.stencil,
        };
        let in_place = self
            .extension
            .as_ref()
            .is_some_and(|extension| extension.held_in_place(&held));
        // The draws of the flush of the engine's queue wait for the sorted blends (`draw`). A held
        // shape of the flush waits with them, or it goes before them: before the mask whose
        // stencil it tests, when a sort adjust node in MWSE's ordered mode draws both.
        let of_flush = self.plan.world_begun && self.stream.shape_queued;
        let in_queue = of_flush && self.extension.as_mut().is_some_and(|extension| extension.held_sorted(&held));
        if in_queue || (of_flush && in_place) {
            let facts = self.world_facts(false);
            self.wait_for_sorted(crate::Waiting::Held(Box::new(held), Box::new(facts)));
        } else if in_place {
            let facts = self.world_facts(false);
            self.items.push(Item::HeldHere(Box::new(held), Box::new(facts)));
        } else {
            self.renderer.counts.held_sorted_fallback +=
                crate::engine::alpha::sorted_by_engine(held.facts.class, &derived.blends, derived.no_sorter) as u64;
            self.taken.push(held);
        }
        self.renderer.counts.held += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{calls_target_draws, cell_of_scene, instance_lights, not_held_of, orphans_of, scene_record};
    use crate::SCENE_LIKE_EXTERIOR;

    /// A return from a texture to the back buffer: the device's call comes first, with the wish
    /// of the texture's event, and the event of the back buffer after it gives the draws back.
    #[test]
    fn the_back_buffer_takes_its_draws_again_at_its_event() {
        // The texture's event, then its call: a rendered texture that is not known here.
        assert!(!calls_target_draws(false, true));
        // The call of the back buffer still has that wish; its event comes after it.
        let at_call = calls_target_draws(false, true);
        let at_event = calls_target_draws(false, false);
        assert_eq!((at_call, at_event), (false, true));
        // A known texture takes the draws whatever the wish.
        assert!(calls_target_draws(true, true) && calls_target_draws(true, false));
    }

    #[test]
    fn the_scene_flags_give_the_interior_and_like_an_exterior() {
        // An exterior or no cell, a plain interior, an interior that behaves like an exterior.
        assert_eq!(cell_of_scene(SCENE_LIKE_EXTERIOR), (false, true));
        assert_eq!(cell_of_scene(2), (true, false));
        assert_eq!(cell_of_scene(2 | SCENE_LIKE_EXTERIOR), (true, true));
        // The other flags do not change it.
        assert_eq!(cell_of_scene(0x1 | 0x4 | 0x8 | 0x10), (false, false));
    }

    /// The bytes of a record of words.
    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    /// The ambient light is the word after the keys, and a record without it gives nothing.
    #[test]
    fn the_ambient_light_of_an_instance_follows_its_keys() {
        // The instance 5, two keys, the ambient light.
        let data = words(&[5, 2, 11, 12, 0x00FF_8040]);
        assert_eq!(instance_lights(&data), Some((5, vec![11, 12], 0x00FF_8040)));
        assert_eq!(instance_lights(&data[..data.len() - 4]), None);
        // No keys: the ambient light is the third word.
        let no_keys = words(&[6, 0, 7]);
        assert_eq!(instance_lights(&no_keys), Some((6, vec![], 7)));
        assert_eq!(instance_lights(&no_keys[..8]), None);
    }

    /// A made-up record: the ambient light, the flags, then each group of words.
    fn record(flags: u32, words: &[u32], sun: bool) -> Vec<u8> {
        let mut data = Vec::new();
        for word in [&[9, flags][..], words] {
            for value in word {
                data.extend_from_slice(&value.to_le_bytes());
            }
        }
        if sun {
            data.extend((0..104).map(|i| i as u8));
        }
        data
    }

    fn sun() -> [u8; 104] {
        core::array::from_fn(|i| i as u8)
    }

    #[test]
    fn the_colour_of_a_fog_that_is_off_comes_before_the_sun() {
        let scene = scene_record(&record(128 | 64, &[7], true));
        assert_eq!(scene.ambient, 9);
        assert_eq!((scene.fog, scene.fog_off_color), (None, Some(7)));
        assert_eq!(scene.sun, Some(sun()));
    }

    #[test]
    fn the_sun_follows_a_fog_that_is_on() {
        let scene = scene_record(&record(32 | 64, &[1, 2, 3, 4], true));
        assert_eq!((scene.fog, scene.fog_off_color), (Some([1, 2, 3, 4]), None));
        assert_eq!(scene.sun, Some(sun()));
    }

    #[test]
    fn a_record_of_an_older_plugin_has_no_colour() {
        let scene = scene_record(&record(64, &[], true));
        assert_eq!((scene.fog, scene.fog_off_color), (None, None));
        assert_eq!(scene.sun, Some(sun()));
    }

    #[test]
    fn a_short_record_gives_no_values() {
        let mut short = record(128 | 64, &[7], true);
        short.pop();
        let scene = scene_record(&short);
        assert_eq!((scene.fog_off_color, scene.sun), (Some(7), None));
        assert_eq!(scene_record(&record(128, &[], false)).fog_off_color, None);
    }

    #[test]
    fn a_census_names_an_orphan_and_never_a_listed_instance() {
        // 5 and 9 are listed; 7 lost its delete, and it is held in both tables of the helper.
        let held = [5, 7, 9, 7].into_iter();
        assert_eq!(orphans_of(held, &[9, 5, 11]), [7]);
        // Listed but not held here (made and not sent yet): no orphan.
        assert!(orphans_of([5].into_iter(), &[5, 6]).is_empty());
    }

    /// W863, test 5 of the page: the listed ids that the helper does not hold, each once; an
    /// orphan is held and not listed, so it is not counted.
    #[test]
    fn a_census_counts_the_listed_ids_that_are_not_held() {
        assert_eq!(not_held_of([5, 7, 9, 7].into_iter(), &[9, 5, 11, 12, 11]), 2);
        assert_eq!(not_held_of([5].into_iter(), &[5]), 0);
        assert_eq!(not_held_of(core::iter::empty(), &[1, 2]), 2);
    }
}
