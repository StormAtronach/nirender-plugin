//! The [`Extension`] trait: a program that draws more than the game does (the helper of MGE XE),
//! and the types it sees: the parameters, the lights, the facts and the held draws of a frame.

use super::*;

/// The command buffers that an extension makes for a frame (a compute pass, a pass into a
/// texture of its own). They go to the GPU with the next submit of the program, before its
/// own command buffers, in the order that they came: one submit for each frame, as the best
/// practices of wgpu have it. A `queue.write_buffer` goes to the GPU before all the command
/// buffers of that submit: a buffer that two of them read must not get two values in a frame.
/// It also carries the frame's named GPU stamps ([`FrameCommands::stamps`]).
pub struct FrameCommands(
    pub(crate) core::cell::RefCell<Vec<wgpu::CommandBuffer>>,
    pub(crate) Rc<crate::stamps::Stamps>,
);

impl Default for FrameCommands {
    fn default() -> FrameCommands {
        FrameCommands(Default::default(), Rc::new(crate::stamps::Stamps::off()))
    }
}

impl FrameCommands {
    /// The command list of a frame with these stamps.
    pub(crate) fn with_stamps(stamps: Rc<crate::stamps::Stamps>) -> FrameCommands {
        FrameCommands(Default::default(), stamps)
    }

    /// The named GPU stamps of the frame, for the GPU time of the extension's parts with
    /// `MGE_XE_GPU_TIME=1`: a post shader, a pass of its own. Off without it.
    pub fn stamps(&self) -> &crate::stamps::Stamps {
        &self.1
    }

    /// Adds a command buffer for the next submit.
    pub fn defer(&self, buffer: wgpu::CommandBuffer) {
        self.0.borrow_mut().push(buffer);
    }

    /// Sends the command buffers that wait, then `buffer`, to the GPU at once: for work whose
    /// results the caller waits for (time stamps).
    pub fn submit_now(&self, queue: &crate::queue::Queue, buffer: wgpu::CommandBuffer) {
        crate::gpu::submit(queue, self.take().into_iter().chain([buffer]));
    }

    /// The command buffers that wait, in their order. The list is then empty.
    pub(crate) fn take(&self) -> Vec<wgpu::CommandBuffer> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// What a program that draws more than the game does gets at the start of the world of a
/// frame. The matrices have the layout of Direct3D: 16 numbers, row after row, for a
/// position as a row vector (`position * view * projection`).
pub struct SceneView<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a crate::queue::Queue,
    /// For the command buffers of the extension: [`FrameCommands::defer`].
    pub commands: &'a FrameCommands,
    /// The format of the colour target of the pass: the scene format, or for a view into a
    /// texture of the game, the 8-bit format of the game's textures.
    pub target_format: wgpu::TextureFormat,
    pub depth_format: wgpu::TextureFormat,
    pub target_size: (u32, u32),
    /// The number of the frame, as the renderer counts it (the number in its log lines, "a
    /// buffer grew at frame N"): for an extension's log line of an event.
    pub frame: u64,
    /// The view of the call: the slot of its scene, its kind ([`ViewKind`]) and the place of the
    /// full tier that it holds ([`ViewKey::place`]). The calls of the main view's scenes have the
    /// key [`ViewKey::MAIN`]; an extension that draws a view of its own reads the key (what the
    /// view needs for its own draws is keyed to the place, which a mirror keeps while it holds
    /// it), and one that does not ignores it.
    pub view_key: ViewKey,
    /// The samples for each pixel of the targets of the frame ([`ExtensionSettings::samples`], cut to
    /// what the adapter has): a pipeline that draws into the pass of the game takes
    /// `multisample`. A pass on a texture of the extension has 1.
    pub samples: u32,
    /// The tone mode of the frame (W766 commit 6), the same in every view:
    /// [`ExtensionSettings::tone_at_end`], then that of the last text of
    /// [`Extension::world_shader_changed`]. A
    /// pipeline whose store keeps its values above 1 in a global tone mode sets the override
    /// constant `mge_xe_keeps_above_1` of [`crate::request::store_keeping_wgsl`] from it when it
    /// is made.
    pub tone_at_end: bool,
    /// From the world space of the game to the camera, and the projection of the game.
    pub view: [f32; 16],
    pub projection: [f32; 16],
    /// The position of the camera in the world space of the game: the exact origin of the
    /// world camera that the plugin's scene record carries (64-bit), else the position that
    /// `view` gives (the plugin has no hook for the origin, or the world controller does not
    /// own the camera). One source of the eye for an extension: a position made again from the
    /// 32-bit `view` loses precision far from the origin of the world.
    pub eye: [f64; 3],
    /// The player is in an interior cell.
    pub interior: bool,
    /// The player's cell is like an exterior: an exterior, an interior cell with the game's
    /// flag "behaves like an exterior", or no cell (the main menu). From the plugin's scene
    /// record, the one source of this fact.
    pub like_exterior: bool,
    /// The game draws the world in wireframe: its shared wireframe property is on (the console
    /// command ToggleWireframe), as the plugin's scene record says. An extension then draws
    /// lines too, as MGE XE on Direct3D 9 does.
    pub wireframe: bool,
    /// The game's own fog property is on, as the plugin's scene record says. A mod can turn it
    /// off; `fog_color` then stays the colour of the property, as a mix with the distant land's
    /// fog needs it, and the distances are 0. Before the first record, true: the menus before
    /// the first world, and the mode off without MWSE's override.
    pub fog_on: bool,
    /// The fog of the game: its colour, and the distances of its start and its end.
    pub fog_color: [f32; 4],
    pub fog_start: f32,
    pub fog_end: f32,
    /// The direction that the light of the sun goes in (length 1), and its colour, when the draw of
    /// the game that starts the world has such a light.
    pub sun_direction: Option<[f32; 3]>,
    pub sun_color: [f32; 3],
    /// The ambient colour of that light.
    pub sun_ambient: [f32; 3],
    /// The ambient light of the scene.
    pub ambient: [f32; 3],
    /// For the calls of [`ReadingCall`]: the picture of the frame as it is before the call (a
    /// copy), and the depth of the draws of the game so far (in `blend`, the depth comes as
    /// an argument), when [`Extension::reads`] says that the call reads them. [`None`] in the
    /// other calls.
    pub picture: Option<&'a wgpu::TextureView>,
    pub depth: Option<&'a wgpu::TextureView>,
    /// For [`Extension::post`], [`Extension::draw_water_plane`] and [`Extension::draw_world_end`]: the depth
    /// of what [`Extension::before_world`] drew, when it gave true in this frame (the renderer
    /// then clears the depth for the game). It has the projection of the extension, not that
    /// of the game.
    pub before_depth: Option<&'a wgpu::TextureView>,
    /// For [`Extension::post`] of the main view, when the extension asked for them
    /// ([`FrameParameters::normals`]): the normals of the solid draws of the table, in the space of
    /// the world and of length 1, and in w the distance along the view axis. A reader takes a pixel
    /// whose distance is that of the picture; else a thing that is not in the pass is in front. The
    /// normal is 0 where nothing drew, and for a model without normals.
    pub normals: Option<&'a wgpu::TextureView>,
    /// For [`Extension::draw_world_end`], [`Extension::draw_held_in_order`] and [`Extension::post`]:
    /// the lights of the frame, when the extension asked for them ([`FrameParameters::lights`])
    /// and the frame has a view of the world with lights.
    pub lights: Option<FrameLights<'a>>,
}

impl SceneView<'_> {
    /// The multisample state of a pipeline that draws into the pass of the game. With
    /// `alpha_to_coverage`, the alpha that the fragment shader writes becomes the coverage of
    /// the pixel's samples (for a draw with an alpha test, as the transparency antialiasing
    /// of Direct3D 9 does); it needs more than one sample.
    pub fn multisample(&self, alpha_to_coverage: bool) -> wgpu::MultisampleState {
        wgpu::MultisampleState {
            count: self.samples,
            mask: !0,
            alpha_to_coverage_enabled: alpha_to_coverage && self.samples > 1,
        }
    }
}

/// A picture file that an extension wants of a frame. See [`Extension::pictures`].
pub struct PictureRequest {
    /// The file. Its extension gives the format: `.png`, `.bmp`, `.tga`, `.dds`, `.jpg`;
    /// PNG for another one.
    pub path: String,
    /// With the interface of the game (the picture at the end of the frame), or without it
    /// (the picture after [`Extension::post`]).
    pub with_ui: bool,
}

/// The text that an extension shows in the upper left corner of the window. See
/// [`Extension::status`].
#[derive(Default)]
pub struct Status {
    /// A message, and true when it is a warning or an error (red).
    pub message: Option<(String, bool)>,
    /// True to show the number of frames in a second that go to the window.
    pub frame_rate: bool,
}

/// The layers of the extension's shadow map: one for each cascade ([`FrameParameters::shadow_map`]).
pub const SHADOW_MAP_LAYERS: u32 = 4;

/// The answers of an extension for a frame. See [`Extension::frame`].
#[derive(Clone, Default)]
pub struct FrameParameters {
    /// The values of the extension for the frame, for its shader functions: `frame.values`
    /// in WGSL (bind group 0, binding 0).
    pub values: [[f32; 4]; 32],
    /// A texture of the extension for its shader functions: `extension_texture` with
    /// `extension_sampler` (linear, clamp) in WGSL. White without one. The view must stay
    /// valid for the frame; the extension draws into the texture before the draws of the
    /// game read it (in `before_world`, in a pass of its own).
    pub texture: Option<Rc<wgpu::TextureView>>,
    /// The extension's shadow map for its shader functions: `extension_shadow_map` with
    /// `extension_shadow_sampler` in WGSL, a view of a depth texture with
    /// [`crate::SHADOW_MAP_LAYERS`] array layers, read through a comparison sampler (linear,
    /// clamp, `LessEqual`). Depth 1 (no shadow) without one. As with `texture`, the view stays
    /// valid for the frame, and the extension writes the map before the draws of the game.
    pub shadow_map: Option<Rc<wgpu::TextureView>>,
    /// The shadow maps of the point lights for its shader functions: `extension_point_light_shadows`, an
    /// array of depths with one layer for each lamp, read with `extension_shadow_sampler`. [`None`]: depth 1 everywhere, no
    /// shadow. The extension must not write it in the passes that draw the table.
    pub point_light_shadows: Option<Rc<wgpu::TextureView>>,
    /// The distances of the start and of the end of the fog for the draws of the world of
    /// the game, in place of those of the game: so that they go into the fog as what the
    /// extension draws does. [`None`]: the fog of the game.
    pub fog_range: Option<(f32, f32)>,
    /// True when the extension shades the draws of the world: the renderer calls
    /// [`Extension::shade`] for each of them, and its shader uses the functions of
    /// [`Extension::draw_shader`] for a draw that the call marks.
    pub shade: bool,
    /// The values for the sky functions of [`Extension::sky_shader`], or [`None`] for the sky
    /// of the game as it is. With values, the sky dome of the game (a sky draw without a
    /// texture) gets its shape and its colour from the functions, and the shadow of a moon
    /// gets its colour from them and keeps its alpha.
    pub sky: Option<[[f32; 4]; 8]>,
    /// True when the sky text of the extension ([`Extension::sky_shader`]) has
    /// `extension_clouds_color` for the clouds of this frame. With [`FrameParameters::sky`]
    /// values too, a draw of the clouds gets [`crate::CLOUDS_HOOK_BIT`] and its colour from
    /// that function. False: the clouds go through the texture stages and the shade as any draw.
    pub clouds: bool,
    /// True when the draw text of the extension ([`Extension::draw_shader`]) has
    /// `extension_particle_color` for the particles of this frame: each draw of the quads of a
    /// particle system gets [`crate::PARTICLE_HOOK_BIT`], in every scene and into every target.
    /// A draw before this frame's answers (a save's picture at the head of a frame) takes the
    /// value of the last frame. False: the particles go through the texture stages as any draw,
    /// with no call.
    pub particles: bool,
    /// The part of a particle's half size over which a particle of the world fades before the
    /// solid surface behind it ([`crate::SOFT_BIT`]); 0: no particle fades, and no draw has the
    /// code of the fade.
    pub soft_particles: f32,
    /// The rain, the snow and the storms count as light of their own in the glow of the picture (the
    /// alpha of [`SceneView::picture`]) and in the glow view. False: they give none.
    pub weather_glows: bool,
    /// True when the extension wants the call [`Extension::blend`] in this frame.
    pub blend: bool,
    /// The extension draws its water in place of the water plane of the game
    /// (`CLASS_WATER_PLANE`): see [`Extension::draw_water_plane`]. [`None`]: the game's plane
    /// draws.
    pub water_plane: Option<WaterPlane>,
    /// The draws of the glare of the sun (`CLASS_SUN_GLARE`) into the back buffer are left out,
    /// with nothing in their place: MGE XE's post shader draws a sun of its own.
    pub hide_sun_glare: bool,
    /// True when the extension wants the call [`Extension::post`] in this frame.
    pub post: bool,
    /// True when the extension wants the calls [`Extension::make_before_blends`] and
    /// [`Extension::draw_before_blends`] in this frame.
    pub before_blends: bool,
    /// True when the extension takes draws of the world: the renderer calls [`Extension::hold`]
    /// for each shape of the world, and gives the shapes it took to
    /// [`Extension::draw_world_end`], or to [`Extension::draw_held_in_order`].
    pub hold: bool,
    /// True when the extension uses the lights of the frame: [`SceneView::lights`] in
    /// [`Extension::draw_world_end`], [`Extension::draw_held_in_order`] and [`Extension::post`].
    pub lights: bool,
    /// True when [`Extension::post`] reads [`SceneView::normals`] in this frame: the solid draws of
    /// the table draw one more time for them.
    pub normals: bool,
    /// True when a pixel of a draw that the extension shades takes its lights from the
    /// clusters of the frame (`cluster_lights` in the shader), with the mask of the lights
    /// of the draw: the same picture as the lights of the draw. `MGE_XE_CLUSTERS` (0 or 1)
    /// overrides it.
    pub clustered_lights: bool,
    /// True when a lit draw of the world takes the point lights of the world that reach it
    /// (`world_lights_here` in the shader), not only the lights the engine chose for it: a light
    /// with an end from the cluster of its pixel, a light with no end from its own list (the
    /// engine's lights, then the world's lights whose sphere meets its bound,
    /// `lights::world_bin_reach`). The mode `world` of `MGE_XE_LIGHTS`, the default since W554
    /// (the owner's D498), makes it true for every frame; `MGE_XE_LIGHTS=engine` leaves it to
    /// this field.
    pub world_lights: bool,
    /// The reach of the extension's shadow map in units of the world, 0 without shadows:
    /// the plugin sends the moves and the cast state of what the map reaches, so that a shadow
    /// moves while its caster is out of view.
    pub shadow_reach: f32,
    /// The way of the sun's light in the world times the length of the shadows that the
    /// extension's culls keep; zero without shadows. The plugin animates an actor out of the view
    /// when its bound, moved along this, meets the view. With zero and a `shadow_reach`, it
    /// animates all within the reach.
    pub shadow_sweep: [f32; 3],
    /// How far from the camera the actors cast ([`crate::TableCast::actor_distance`]), 0 when
    /// none casts: no actor out of the view animates past it.
    pub actor_shadow_distance: f32,
    /// The number of views of a frame that get the parts a mod asks for (the player's
    /// `views.full_tier_max`, up to 32, the view slots): see `engine::full_tier`. [`None`] keeps the number the
    /// player has (1 at the start).
    pub full_tier_max: Option<usize>,
    /// The id of the debug view that is on in this frame ([`crate::debug_lines::view_id`];
    /// 0 none). A shader key that removes work must keep it while a view of that work's value
    /// is on: [`FrameParameters::lights_view`].
    pub debug_view: u32,
    /// The line sources that are on in this frame ([`crate::debug_lines::LineSources`]). With
    /// none, the renderer makes no list and draws no line pass: no cost. With some, it draws
    /// the line pass after the post chain ([`Extension::debug_lines`]).
    pub debug_lines: crate::debug_lines::LineSources,
}

impl FrameParameters {
    /// The lights view is on in this frame: a draw shows the light it takes.
    pub fn lights_view(&self) -> bool {
        self.debug_view == crate::debug_lines::view_id::LIGHTS
    }
}

/// The lights of the world of a frame, for an extension that lights what it draws as the
/// draws of the game are lit ([`FrameParameters::lights`]), binned into clusters of their own:
/// tiles of the picture by slices of the view depth of the game. One copy of each light, with
/// the values after the extension's shade:
///
/// - the point and spot lights of the set of the world's lights (`WORLD_LIGHTS`: the lights that
///   are on in the active cells) whose sphere meets the view: the near plane and the side
///   planes, no far plane (the post chain draws over the distant land). The nearest to the eye
///   first, at most 64 (`EXTENSION_WORLD_CAP` of the crate's module `lights`; W788);
/// - the directional lights of the draws;
/// - in a frame with no set of the world's lights (no light events of MWSE): the lights of the
///   draws.
///
/// - `lights`: an array of [`LightData`] (storage). A position is relative to `origin`.
/// - `clusters` (uniform, 64 bytes): `grid: vec4u` (tiles across, tiles down, slices; w 2),
///   `screen: vec4f` (x and y: tiles for each pixel), `depth: vec4f` (the slice of a view
///   depth z is `log(max(z, depth.z)) * depth.x + depth.y`, clamped to the slices), then 16
///   bytes the extension's clusters do not use.
/// - `table` (storage, `array<vec2u>`): for the cluster `(slice * grid.y + y) * grid.x + x`,
///   the first entry in `indexes` and the number of entries.
/// - `indexes` (storage, `array<u32>`): the index of a light in `lights`.
///
/// A light is in each cluster that its reach touches: the cut-off of `shade` when
/// `cone.w` is more than 0 (`cone.w` is 1 over it), else the radius of the light of the game
/// (`cone.z`), else its range (`direction.w`), at most [`LIGHT_REACH_MAX`]. A directional light
/// is in each cluster.
pub struct FrameLights<'a> {
    pub lights: &'a wgpu::Buffer,
    pub clusters: &'a wgpu::Buffer,
    pub table: &'a wgpu::Buffer,
    pub indexes: &'a wgpu::Buffer,
    /// The point of the world that the positions of the lights are relative to.
    pub origin: [f64; 3],
    /// The number of lights in `lights` (the buffer can be larger).
    pub count: u32,
}

/// The water that an extension draws in place of the game's plane ([`FrameParameters::water_plane`]).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WaterPlane {
    /// The plane of the surface, `[a, b, c, d]` in the space of the world of the game, with the
    /// camera on the side where `a * x + b * y + c * z + d >= 0`. The world draws that blend and
    /// write no depth (particles, glows, smoke) go into the picture on the other side of the
    /// plane before the call (so that the picture of the call has them, for a refraction), and
    /// on the side of the camera after the call, over what the call drew: each of them, whether
    /// the game sends it before or after the call. [`None`]: the draws that blend come in their
    /// place in the order of the game.
    pub split: Option<[f64; 4]>,
}

/// A call of the extension that can read the picture of the frame and the depth of the game
/// ([`SceneView::picture`], [`SceneView::depth`]). See [`Extension::reads`].
#[derive(Clone, Copy)]
pub enum ReadingCall<'a> {
    /// `Extension::blend`: only the picture counts (its depth is an argument).
    Blend,
    /// [`Extension::draw_water_plane`].
    WaterPlane,
    /// [`Extension::draw_held_in_order`] with these shapes.
    HeldInOrder(&'a [HeldDraw]),
    /// [`Extension::post`].
    Post,
}

/// What a call of the extension reads. A pass cannot read its own targets, so the renderer
/// gives a copy of each; it makes only the copies that the call reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reads {
    pub picture: bool,
    pub depth: bool,
}

impl Reads {
    pub const ALL: Reads = Reads {
        picture: true,
        depth: true,
    };
    pub const NONE: Reads = Reads {
        picture: false,
        depth: false,
    };
    pub const DEPTH: Reads = Reads {
        picture: false,
        depth: true,
    };

    /// What the two read together: one set of copies serves both.
    pub fn and(self, other: Reads) -> Reads {
        Reads {
            picture: self.picture || other.picture,
            depth: self.depth || other.depth,
        }
    }
}

/// A stage of the extension at the end of the world scene ([`Extension::world_end`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WorldEndStage {
    /// The extension's number of the stage.
    pub id: u32,
    /// Its name, for the debug group of its draws.
    pub name: &'static str,
    pub reads: Reads,
}

/// The most reach of a light in the clusters: one cell of the game.
pub const LIGHT_REACH_MAX: f32 = 8192.0;

/// The light that a pixel shows at the least: one level of 8 bits.
const LIGHT_VISIBLE: f32 = 1.0 / 256.0;

/// The reach of a point or spot light in the clusters: see [`FrameLights`].
pub fn light_reach(light: &LightData) -> f32 {
    let reach = if light.cone[3] > 0.0 {
        1.0 / light.cone[3]
    } else if light.cone[2] > 0.0 {
        light.cone[2]
    } else {
        light.direction[3]
    };
    reach.min(LIGHT_REACH_MAX).max(0.0)
}

/// The reach of a point or spot light in the clusters of the game's draws. With a cut-off
/// (the extension's fade: `cone[3]` is 1 over it), the cut-off. Without one (a light with no
/// radius, as a mod's light made in Lua; or the fade off), the distance where its own
/// attenuation brings its brightest colour under one level: the engine's light has no end.
/// In the clusters with masks a draw takes a light only when the light is one of its own, so
/// there the reach only bins it. The world's clusters have no masks, and take no light without
/// a cut-off (`lights::world_bin_reach`, W587).
pub(crate) fn cluster_reach(light: &LightData) -> f32 {
    let reach = if light.cone[3] > 0.0 {
        1.0 / light.cone[3]
    } else {
        attenuation_reach(light)
    };
    reach.min(LIGHT_REACH_MAX).max(0.0)
}

/// The distance where `colour / (a0 + a1 d + a2 d^2)` falls under [`LIGHT_VISIBLE`], within
/// the range of Direct3D (`direction[3]`) when the light has one.
fn attenuation_reach(light: &LightData) -> f32 {
    let brightest = light.diffuse[0].max(light.diffuse[1]).max(light.diffuse[2]).abs();
    let [a0, a1, a2, _] = light.attenuation;
    // Where the attenuation is `brightest / LIGHT_VISIBLE`.
    let limit = brightest / LIGHT_VISIBLE;
    let reach = if a2 > 0.0 {
        ((a1 * a1 - 4.0 * a2 * (a0 - limit)).max(0.0).sqrt() - a1) / (2.0 * a2)
    } else if a1 > 0.0 {
        (limit - a0) / a1
    } else {
        LIGHT_REACH_MAX
    };
    let range = light.direction[3];
    if range > 0.0 {
        reach.min(range)
    } else {
        reach
    }
}

/// The facts of a draw that are not in its uniform, for [`Extension::shade`] and
/// [`Extension::hold`].
#[derive(Clone, Copy, Debug)]
pub struct DrawFacts {
    /// The class of the object of the draw: MGE_LINK_CLASS_*.
    pub class: u32,
    /// The alpha blend of the draw: on, and the two factors as Direct3D 8 numbers them
    /// (D3DBLEND_ONE is 2).
    pub blend_enable: bool,
    pub source_blend: u32,
    pub destination_blend: u32,
    /// The draw writes depth.
    pub depth_write: bool,
    /// The specular power of the material (`D3DMATERIAL8::Power`). A mod marks a surface of
    /// water with it.
    pub specular_power: f32,
    /// The emissive colour of the material, with its alpha.
    pub emissive: [f32; 4],
    /// The draw is the quads of a particle system. Only [`Extension::shade`] gets the fact of
    /// its draw. It is false for [`Extension::hold`], [`Extension::claims`] and [`TABLE_KINDS`].
    pub particles: bool,
}

/// The lights of a draw after [`Extension::shade`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawLights {
    /// The draw can take the lights of the world ([`FrameParameters::world_lights`]).
    #[default]
    WithWorld,
    /// The draw takes only its own list, as the game gave it: none of the world's lights, in
    /// its list or in the clusters.
    OwnOnly,
}

impl DrawLights {
    pub(crate) fn takes_world(self) -> bool {
        self == DrawLights::WithWorld
    }
}

impl DrawFacts {
    /// The facts of a draw: its class, the blend of its pass (on, and the two factors), its depth
    /// write, and its `D3DMATERIAL8` as 17 floats. Not a particle system.
    pub(crate) fn of(class: u32, blend: &[u32], depth_write: bool, material: &[f32]) -> DrawFacts {
        DrawFacts {
            class,
            blend_enable: blend[0] != 0,
            source_blend: blend[1],
            destination_blend: blend[2],
            depth_write,
            specular_power: material[16],
            emissive: core::array::from_fn(|i| material[12 + i]),
            particles: false,
        }
    }

    /// The draw adds to the picture ([`crate::adds_to_picture`]): the fog makes it darker and
    /// adds no fog colour.
    pub fn adds_to_picture(&self) -> bool {
        crate::adds_to_picture([self.blend_enable as u32, self.source_blend, self.destination_blend])
    }
}

/// The kinds of a draw of the retained table for [`Extension::shade_table`]: the four blend
/// forms (opaque, alpha, alpha that adds, colour that adds), each without and with a depth
/// write. A slot of the table takes the shade of its kind (`retained::slot_kind`).
pub const TABLE_KINDS: [DrawFacts; 8] = {
    const FORMS: [(bool, u32, u32); 4] = [(false, 0, 0), (true, 5, 6), (true, 2, 6), (true, 5, 2)];
    let mut kinds = [DrawFacts {
        class: 12,
        blend_enable: false,
        source_blend: 0,
        destination_blend: 0,
        depth_write: false,
        specular_power: 0.0,
        emissive: [0.0; 4],
        particles: false,
    }; 8];
    let mut k = 0;
    while k < 8 {
        let (blend, source, destination) = FORMS[k / 2];
        kinds[k].blend_enable = blend;
        kinds[k].source_blend = source;
        kinds[k].destination_blend = destination;
        kinds[k].depth_write = k % 2 == 1;
        k += 1;
    }
    kinds
};

/// Which lights of the table are the point lights of the world, for [`Extension::shade_table`].
#[derive(Clone, Debug, Default)]
pub struct WorldLightSlots {
    /// The place in the world of the origin of the lights' positions.
    pub origin: [f64; 3],
    pub slots: Vec<WorldLightSlot>,
}

/// A point light of the world in the lights of the table.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldLightSlot {
    /// Its index in the lights. A light of the game keeps it while it lives.
    pub slot: u32,
    /// The object that holds the light ([`crate::Lamp::owner`]).
    pub owner: u32,
    /// What that object covers of the light.
    pub shade: LampShade,
}

/// What the object of a lamp covers of its light: a shade above it, a bowl below it, the two caps of
/// a lantern. The default covers nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LampShade {
    /// The whole degrees from straight up, and from straight down, that are covered.
    pub top: u8,
    pub bottom: u8,
    /// How far the covering parts are from the light, in world units.
    pub size: u8,
}

impl LampShade {
    /// From its word of the stream (`WORLD_LIGHTS`).
    pub(crate) fn of_word(word: u32) -> Self {
        let [top, bottom, size, _] = word.to_le_bytes();
        Self { top, bottom, size }
    }
}

/// What the extension's shade does to the retained draws of a frame, one time for the
/// frame ([`Extension::shade_table`]). The extension states it from its own state; the table
/// does not infer it from stand-in draws.
#[derive(Clone, Copy, Debug)]
pub struct TableShade {
    /// The factor for each ambient light of the table (the scene's, and the one of each
    /// instance's lights record): what `shade` does to [`DrawData::scene_ambient`] of a draw
    /// of the world.
    pub ambient_scale: [f32; 3],
    /// [`DrawData::extension`] 5 and 7 of a draw of the world that writes depth and does not
    /// blend: the sun of the shadow.
    pub extension5: [f32; 4],
    pub extension7: [f32; 4],
    /// The fog is on the distance from the camera ([`DrawData::fog`] w).
    pub radial_fog: bool,
    /// The bits of `counts.w` for a draw of each kind of [`TABLE_KINDS`].
    pub flags: [u32; 8],
}

impl Default for TableShade {
    fn default() -> TableShade {
        TableShade {
            ambient_scale: [1.0; 3],
            extension5: [0.0; 4],
            extension7: [0.0; 4],
            radial_fog: false,
            flags: [0; 8],
        }
    }
}

/// Where the parts of a vertex of a draw of the game are: offsets in bytes from the start of
/// the vertex, as the renderer reads the flexible vertex format of Direct3D 8.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VertexLayout {
    /// The bytes from one vertex to the next.
    pub stride: u64,
    /// Three floats.
    pub position: u64,
    /// Three floats, or [`None`].
    pub normal: Option<u64>,
    /// A D3DCOLOR (`Unorm8x4`: blue, green, red, alpha), or [`None`].
    pub color: Option<u64>,
    /// Two floats for each set of texture coordinates (four at most).
    pub coordinates: Vec<u64>,
}

impl VertexLayout {
    /// The layout of a format with no blend weights. [`None`] for one that the renderer does not
    /// draw, or that has blend weights. The tangent of a geometry with tangents is after the
    /// parts here, inside `stride` (W767): the layout leaves it out.
    pub(crate) fn of(fvf: u32, stride: u32) -> Option<VertexLayout> {
        let attributes = attributes(fvf, stride)?;
        if attributes
            .iter()
            .any(|a| a.location >= 7 && a.location != crate::tangents::TANGENT_LOCATION)
        {
            return None;
        }
        let at = |location: u32| attributes.iter().find(|a| a.location == location).map(|a| a.offset);
        Some(VertexLayout {
            stride: stride as u64,
            position: at(0)?,
            normal: at(1),
            color: at(2),
            coordinates: (3..7).map_while(at).collect(),
        })
    }
}

/// A map of the material of a held draw, with the texture of the game.
#[derive(Clone)]
pub struct HeldMap {
    /// The map in the texturing property: [`material::BASE`] to `material::DECAL0 + 1`.
    pub map: usize,
    pub texture: Rc<wgpu::TextureView>,
    /// The set of texture coordinates of the map, in [`VertexLayout::coordinates`].
    pub set: u32,
    /// The sampler states: address U, address V, the magnify, minify and mip filters, as
    /// Direct3D 8 has them.
    pub sampler: [u32; 5],
}

/// A shape of the world of the game that the extension took ([`Extension::hold`]): in the main
/// view, the renderer draws none of its passes, and the extension draws it in its own way in
/// [`Extension::draw_world_end`] or [`Extension::draw_held_in_order`]. It is never an instance of another draw.
#[derive(Clone)]
pub struct HeldDraw {
    pub facts: DrawFacts,
    /// The buffer that holds the vertices of the shape (a pool of the renderer: other shapes
    /// are in it too), and the first vertex of the shape in it, for `draw_indexed`.
    pub vertices: Rc<wgpu::Buffer>,
    pub base_vertex: i32,
    /// The indexes, 16 bits each, in a buffer that holds other shapes too.
    pub indexes: Rc<wgpu::Buffer>,
    pub layout: VertexLayout,
    pub topology: wgpu::PrimitiveTopology,
    /// The parts of the shape: the first index in `indexes` and the number of indexes of
    /// each. A strip topology has one part for each strip.
    pub parts: Vec<(u32, u32)>,
    /// The uniform that the renderer made for the first pass of the shape: the world matrix,
    /// the view and the projection of the draw (see `origin`), the material, the fog and the
    /// texture stages. Its `light_range` counts in `lights`.
    pub data: DrawData,
    /// The origin that the world matrix is relative to, or [`None`]. With an origin, the view
    /// of `data` has the camera at 0.
    pub origin: Option<[f64; 3]>,
    /// The lights that the game lit the shape with, relative to `origin` when there is one.
    pub lights: Vec<LightData>,
    /// The maps of the material that have a texture.
    pub maps: Vec<HeldMap>,
    /// The depth test of the shape: on, write, function (D3DCMPFUNC).
    pub depth: [u32; 3],
    /// D3DCULL: 1 none, 2 clockwise, 3 counter-clockwise.
    pub cull: u32,
    /// The stencil of the shape: on, function, reference, mask, fail, depth fail, pass
    /// (Direct3D values).
    pub stencil: [u32; 7],
}

/// What the renderer still makes for the frames to come, at the end of a live frame
/// ([`Extension::host_readiness`]), so that the extension can hold the game's loading screen until
/// it is made (W640 part 3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostReadiness {
    /// The stage pipelines of the list that a draw used in one of the last sessions and that are not
    /// made yet: those not sent to the thread, and
    /// those sent that it has not given back. The keys of the uber set of a start with no list are
    /// not in it. 0 when the stage shaders are off and when the list is made.
    pub list_jobs: usize,
}

/// The settings of an extension that the helper takes one time, at the start of a session
/// ([`Extension::settings`]): the window and the device of the live mode and of a replay are
/// made with them, and `Player::take_settings` gives the rest to the renderer. Each mode keeps
/// its own overrides: the switches of a test (`MGE_XE_SAMPLES`, `MGE_XE_PRESENT`, ...), the
/// replay's `--anisotropy`; only the live window has a frame latency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtensionSettings {
    /// The anisotropic filter for the textures that the game filters: 1 is no such filter.
    pub anisotropy: u16,
    /// How the draws of the sky read their BILERP maps (W632: the moons' faces and shadow
    /// shapes, the sun's glare), from `graphics.sky_map_filter`: [`crate::SkyMapFilter::Engine`]
    /// or [`crate::SkyMapFilter::Area`].
    pub sky_map_filter: crate::SkyMapFilter,
    /// The frames that may wait for the GPU before the window shows them (1 to 3; the window
    /// clamps it). Fewer frames is less lag of the mouse when the GPU is behind; more frames keep
    /// a slow GPU busier. The live window only.
    pub frame_latency: u32,
    /// The ground blend of W811 (`distant_land.land_blend` of MGE XE, with its test switches:
    /// [`crate::LandBlendMode::of`]). [`crate::LandBlendMode::Off`] for an extension without
    /// the setting: the land draws as the engine's. One value for the session.
    pub land_blend: crate::LandBlendMode,
    /// The order of the table's unsorted draws (`render.table_order`): the groups of the draws
    /// whose order cannot show, or the engine's order with no group; [`None`] for an extension
    /// without such a setting (the default order). `MGE_XE_TABLE_ORDER` overrides it for a test.
    pub table_order: Option<crate::TableOrder>,
    /// The GPU time in ms of a frame's made mip levels (W770): where the fill of a frame stops
    /// (`made_levels::Limit::Time`); 0 for the fixed budget of blocks in each frame. [`None`]
    /// for an extension without such a setting (the default time). `MGE_XE_MADE_LEVELS_MS`
    /// overrides it for a test. The live mode only: a replay keeps the default time.
    pub made_levels_ms: Option<f64>,
    /// Whether the window waits for the refresh of the screen before it shows a frame: the
    /// frame rate is then capped at the refresh rate. Without it, the window shows a frame when
    /// the game gives one. `MGE_XE_PRESENT` overrides it for a test.
    pub vsync: bool,
    /// The room of the texture arrays: 0 is automatic (the adapter's room, at most
    /// `AUTO_TEXTURE_SLOTS`), another number the most slots (at least `MIN_TEXTURE_SLOTS`, at
    /// most the adapter's room). Taken when the device is made.
    pub texture_slots: u32,
    /// The samples for each pixel of the targets of the frame: 1, 2, 4 or 8. The renderer
    /// takes the largest count that the adapter has for its formats, up to this one, when it
    /// makes the device. With more than 1, the draws of the game and of the extension into the
    /// pass of the game go into multisampled targets; the picture and the depth that the
    /// extension reads are resolved (the colour as the average of the samples, the depth as
    /// the nearest sample).
    pub samples: u32,
    /// True when the extension tones the scene at the end of the frame (a global tone mode of
    /// W766): the draws lit for each pixel, the sky and the clouds keep their values above 1 in
    /// the scene (their store keeps only the lower bound 0), and no clamp of the scene runs
    /// before a draw that reads it. False ("mge"): every draw stores 0..1. The world shader's
    /// text ([`ShaderText::tone_at_end`]) and the clamp of the scene take it.
    pub tone_at_end: bool,
    /// The PBR maps of the textures light them (`render.pbr_materials`, W755).
    /// `MGE_XE_PBR` overrides it for a test.
    pub pbr_materials: bool,
    /// The green of the spec maps is the smoothness, and their blue is not the ambient occlusion
    /// (`render.pbr_green`); false: the roughness and the ambient occlusion.
    pub pbr_smoothness: bool,
}

impl Default for ExtensionSettings {
    fn default() -> Self {
        ExtensionSettings {
            anisotropy: 1,
            sky_map_filter: crate::SkyMapFilter::Engine,
            frame_latency: 2,
            land_blend: crate::LandBlendMode::Off,
            table_order: None,
            made_levels_ms: None,
            vsync: false,
            texture_slots: 0,
            samples: 1,
            tone_at_end: false,
            pbr_materials: false,
            pbr_smoothness: false,
        }
    }
}

/// A program that draws more than the game does: for example the distant land of MGE XE.
pub trait Extension {
    /// The name and the version of the extension, for the first line of the log.
    fn name(&self) -> String {
        String::new()
    }

    /// The settings of the extension that the renderer and the window take one time, when they
    /// are made ([`ExtensionSettings`]). The default is those of an extension without settings.
    fn settings(&self) -> ExtensionSettings {
        ExtensionSettings::default()
    }

    /// Data that the part of this program in the game process put into the stream, with the
    /// number that names its kind.
    fn data(&mut self, _id: u32, _bytes: &[u8]) {}

    /// The cell of the map tile that the next tile record (`COPY_TILE`) is for, when the extension
    /// draws that tile itself; its part in the game process said so in the stream. The renderer
    /// asks once for each tile record, in the order of the stream, and the answer is used up.
    /// [`None`] by default: the game drew the tile.
    fn take_map_tile(&mut self) -> Option<[i32; 2]> {
        None
    }

    /// Draws the map tile of the exterior cell `cell` ([`Extension::take_map_tile`]) with passes
    /// of its own in `encoder`: the cell from above, north at the top, `size` pixels. The renderer
    /// copies the returned picture into the texture of the tile, in the same encoder and before
    /// the next call. `scene` has the facts of the last world draw. [`None`]: not drawn, and the
    /// tile gets what the game drew.
    fn draw_map_tile(
        &mut self,
        _scene: &SceneView,
        _cell: [i32; 2],
        _size: (u32, u32),
        _encoder: &mut wgpu::CommandEncoder,
    ) -> Option<wgpu::TextureView> {
        None
    }

    /// Lines of text for the debug overlay, under the numbers of the renderer: for example
    /// the parameters that a person can change while the game runs. The overlay asks in
    /// each frame in which it shows.
    fn overlay_lines(&self) -> Vec<String> {
        Vec::new()
    }

    /// The text for the upper left corner of the window: a message and the frame rate. It
    /// goes on the picture of the window only, as the debug overlay: the back buffer, the
    /// picture files and the capture files do not have it. The renderer asks at the end of
    /// each frame that goes to the window.
    fn status(&self) -> Status {
        Status::default()
    }

    /// Messages for the part of the extension in the game process: (a number that the two
    /// parts agree on, the data). The renderer asks at the end of each live frame and puts
    /// them into the message memory of the stream; the plugin reads it at the end of a frame
    /// of the game and gives each message to `MGE_StreamMessage` of the `d3d8.dll` of MGE XE.
    /// A replay of a capture drops them.
    fn messages(&mut self) -> Vec<(u32, Vec<u8>)> {
        Vec::new()
    }

    /// The renderer calls this at the end of each live frame, also of a frame with no world,
    /// before `after_frame` and `messages`: what it still makes for the frames to come. A replay
    /// does not call it. Nothing by default.
    fn host_readiness(&mut self, _ready: &HostReadiness) {}

    /// The renderer calls this at the end of each live frame, also of a frame with no world
    /// (a loading screen), before `messages`: for work that must go on while the game shows
    /// no world, such as the loads and the uploads for a place where the camera will be. The
    /// scene has the facts of the last world draw. Its writes to the queue and its deferred
    /// commands go with the next frame.
    fn after_frame(&mut self, _scene: &SceneView) {}

    /// The first change of the extension in the frame that ends, by its name: it loaded data,
    /// changed a setting or a shader, or made what it draws again. That frame is not steady
    /// for the count of the GPU objects ([`crate::objects`]), and may make objects. The
    /// renderer calls this once at the end of each frame that it draws. [`None`] by default.
    fn frame_changed(&mut self) -> Option<&'static str> {
        None
    }

    /// The renderer draws a capture file and not a live stream: the frames must be the
    /// same each time. The extension completes each load before a frame, with no limit on
    /// the work of a frame. The renderer calls this one time, before the first record.
    fn offline(&mut self) {}

    /// Whether the extension loads data now (the distant land after a game load): a frame
    /// may then take long, and the watchdog of the frame thread gives a step 30 s in place
    /// of 5. The renderer asks at the end of each live frame.
    fn loading(&self) -> bool {
        false
    }

    /// WGSL source with the sky functions of the extension, or [`None`]. The renderer
    /// asks one time, before it makes its shader, and puts the source at the end of it (a text
    /// that fails on the device gives way to [`Extension::shader_fallback`]'s):
    ///
    /// - `fn extension_sky_position(position: vec3f) -> vec3f`: the position of a vertex of
    ///   the sky dome in its model, for a dome of another shape.
    /// - `fn extension_sky_color(direction: vec3f, pixel: vec2f) -> vec3f`: the colour of
    ///   the sky in a direction from the camera (length 1, in the space of the world), for
    ///   the pixel at these coordinates.
    ///
    /// - Optional: `fn extension_clouds_color(p: CloudPixel) -> vec4f`: the colour and the alpha
    ///   of a pixel of the clouds, for a frame with [`FrameParameters::clouds`]. The draw keeps
    ///   its blend, depth and stencil state and its alpha test; nothing changes the result after
    ///   the test. `CloudPixel` (in the shader) has `texcoords` (the coordinate of the first
    ///   texture stage), `color` (the colour of the vertex), `direction` (from the camera,
    ///   length 1, in the space of the world) and `pixel` (the screen pixel). The shader's
    ///   `fn cloud_texture(uv: vec2f) -> vec4f` reads the draw's first texture with its sampler
    ///   at level 0, so it may be called in a branch. Without the function, the clouds' colour
    ///   is the vertex colour times `cloud_texture(texcoords)`.
    ///
    /// The source reads the values of [`FrameParameters::sky`] as `draw.extension[0]` to
    /// `draw.extension[7]`.
    fn sky_shader(&self) -> Option<String> {
        None
    }

    /// WGSL source with the two draw functions of the extension, or [`None`]. The renderer
    /// puts the source at the end of its shader, after the sky functions. For a draw with
    /// [`crate::draw_bits::SHADED_BIT`] of `counts.w` set (see `shade`):
    ///
    /// - `fn extension_shade(in: VertexOut) -> vec4f`: the colour of the pixel before the
    ///   texture stages, in place of the colour that the vertex stage made. `in` has the
    ///   position and the normal in the space of the lights (`world_position`,
    ///   `world_normal`) and the colour of the vertex.
    /// - `fn extension_finish(color: vec3f, alpha: f32, clear: f32) -> vec4f`: the pixel
    ///   after the stages and the alpha test; `clear` is 1 with no fog and 0 in full fog.
    ///   The shader's `fn fogged(color: vec3f, clear: f32) -> vec3f` gives the fog of the
    ///   draw: toward the fog colour, or darker with no fog colour for a draw that adds to
    ///   the picture ([`DrawFacts::adds_to_picture`]).
    /// - Optional: `fn extension_shade_alpha(in: VertexOut) -> f32`, with the line
    ///   `const MGE_XE_SHADE_KEEPS_ALPHA: bool = true;`: the alpha that `extension_shade` gives the
    ///   pixel, made without the light. The alpha test then comes before `extension_shade`.
    /// - Optional: `fn extension_no_lights_shade(vertex_color: vec4f, color: vec4f) -> vec4f`:
    ///   in the vertex stage, the colour of a draw with [`crate::NO_LIGHTS_BIT`] that is not
    ///   flat-shaded, which `extension_shade` then takes. Without it the vertex stage's colour
    ///   stays.
    /// - Optional: `fn extension_particle_color(p: ParticlePixel) -> vec4f`: for any draw with
    ///   [`crate::PARTICLE_HOOK_BIT`] (a frame with [`FrameParameters::particles`]), shaded or not,
    ///   the colour and the alpha of a pixel of a particle after the texture stages. The result
    ///   takes the limit of the stages (between 0 and 1 for a draw with a stage and without the
    ///   light for each pixel); then come, as for any draw, the alpha test, the fog and
    ///   `extension_finish`. `ParticlePixel` (in the shader) has `color` (the result of the
    ///   stages), `vertex_color` (the particle's colour and alpha from the game), `texcoords`
    ///   (the coordinate of the first texture stage), `pixel` (the screen pixel) and `distance`
    ///   (the depth along the view, in units of the world). The shader's
    ///   `fn particle_texture(uv: vec2f) -> vec4f` reads the draw's first texture with its
    ///   sampler at the level of the stages' own read, also in a branch; `fn particle_adds() ->
    ///   bool` is true for a draw that adds to the picture. Without the function the colour of
    ///   the stages stays.
    ///
    /// The functions read the uniform of the draw as `draw` (see [`DrawData`]); the colour of
    /// such a draw is not kept between 0 and 1 after the stages.
    fn draw_shader(&self) -> Option<String> {
        None
    }

    /// The next text to try for the world shader after its text failed on the device, or
    /// [`None`] when the extension has no other (W317). The text of [`Extension::sky_shader`]
    /// and [`Extension::draw_shader`] failed: a core mod's function that passes naga can still
    /// fail in the back end or the driver. `attempt` counts from 1 since that text; `error` is
    /// the device's. The renderer makes the world shader of the text between two frames and tries
    /// it as it tried the first. An extension that holds no code of others has no other text.
    fn shader_fallback(&mut self, _attempt: u32, _error: &str) -> Option<ShaderText> {
        None
    }

    /// The world shader of a text holds on the device: its module and a first pipeline were made
    /// with no error. `attempt` is 0 for the text of the start (or of the last
    /// [`Extension::world_shader_changed`]), else the attempt of [`Extension::shader_fallback`]
    /// that gave it. Called once for each text that holds.
    fn world_shader_held(&mut self, _attempt: u32) {}

    /// The state of the pass that the extension casts the table into
    /// ([`crate::Replay::cast_table`]), for the pipelines that a live session makes before the first
    /// cast; [`None`] for an extension that does not cast the table.
    fn table_cast_state(&self, _device: &wgpu::Device) -> Option<crate::TableCastState> {
        None
    }

    /// The renderer is about to build the first pipelines of the world shader's text of
    /// `attempt` (as in [`Extension::world_shader_held`]): the build that a fault of the driver can
    /// end. [`Extension::world_shader_held`], [`Extension::shader_fallback`] or
    /// [`Extension::world_shader_kept`] follows when the helper is still there.
    fn world_shader_building(&mut self, _attempt: u32) {}

    /// The world shader's text with none of the code of others (the built-in text), or [`None`]
    /// when the extension's text holds no such code. The renderer builds the key that failed with
    /// it one time, without a switch, before it asks [`Extension::shader_fallback`]: a key that
    /// fails with it too is no fault of the code of others.
    fn built_in_text(&mut self) -> Option<ShaderText> {
        None
    }

    /// The key that failed fails with [`Extension::built_in_text`] too: the renderer keeps the
    /// text and the failed key as they are, and asks for no other text. `error` is the device's
    /// error of the probe.
    fn world_shader_kept(&mut self, _error: &str) {}

    /// A new text for the world shader that the extension wants from the next frame on, or
    /// [`None`]: a core mod that failed in one of the extension's own shaders is dropped from the
    /// world shader too. Asked at the start of each frame; the renderer tries the text as the
    /// first one ([`Extension::world_shader_held`] with `attempt` 0 when it holds). The frame has
    /// the text's tone mode ([`ShaderText::tone_at_end`]): an extension that changes it makes its
    /// own pipelines with [`crate::keeps_above_1_constant`] again in [`Extension::frame`].
    fn world_shader_changed(&mut self) -> Option<ShaderText> {
        None
    }

    /// Changes the uniform of a world draw and its lights before the renderer puts the draw
    /// into the pass: the lights, the ambient light, the fog. Called for each draw of the
    /// world of the game into the back buffer with a perspective projection, when
    /// [`FrameParameters::shade`] is true. The extension sets [`crate::draw_bits::SHADED_BIT`] of
    /// `counts[3]` for a draw that its shader functions shade. It sets only the bits of
    /// [`crate::draw_bits::EXTENSION_OWN`]; `draw_bits` names each bit of the word with its owner.
    /// The others are the renderer's and the extension leaves them: the sky's, a draw of the
    /// clouds or a particle with the extension's colour, the PBR maps, the area read of a sky
    /// map, the land variant, and a draw lit for each pixel with no lights (its shader may leave
    /// its light loop out). Its shader reads the names as WGSL constants.
    ///
    /// The answer says whether the draw can take the lights of the world. The renderer
    /// cannot read it from the bits: a draw that the vertex stage lights can have either answer.
    fn shade(&mut self, _draw: &mut DrawData, _lights: &mut [LightData], _facts: &DrawFacts) -> DrawLights {
        DrawLights::default()
    }

    /// The shade of the retained table for a frame, one time at the start of its world, when
    /// [`FrameParameters::shade`] is true: as `shade` does to a draw of the world with this
    /// view, for each kind of [`TABLE_KINDS`]. The extension changes the lights of the table
    /// as `shade` changes the lights of such a draw.
    fn shade_table(
        &mut self,
        _view: &[f32; 16],
        _lights: &mut [LightData],
        _kinds: &[DrawFacts; 8],
        _world: &WorldLightSlots,
    ) -> TableShade {
        TableShade::default()
    }

    /// The answers of the extension for a frame. The renderer asks at the first draw of the
    /// world scene of the game into the back buffer: before the sky, so the matrices of the
    /// scene are those of that draw and the sun is not known yet. The answers are for each
    /// draw of the frame after that.
    fn frame(&mut self, _scene: &SceneView) -> FrameParameters {
        FrameParameters::default()
    }

    /// The renderer calls this one time in a frame, at the start of the world of the game:
    /// after the sky and before the first draw of the world. The pass draws into the
    /// picture of the frame with the depth of the game; the matrices are those of the first
    /// draw of the world. `replay` draws the world draws of the frame again, for a picture
    /// from another view: the renderer has all of them at this moment, and a draw of the
    /// extension into the pass goes before them in the picture. Returns true when the depth
    /// target must be cleared after the call: the draws of the extension then do not hide
    /// the draws of the game.
    fn before_world(&mut self, scene: &SceneView, pass: &mut wgpu::RenderPass<'static>, replay: &mut dyn Replay) -> bool;

    /// The renderer calls this one time in a scene of a view of its own that has parts of the
    /// full tier (`parts`, a subset of the parts that the renderer offers: the distant land and
    /// the distant statics, D82 section 3.4f), after the sky of that scene and before its first
    /// draw of the world. `scene` is the view's own: its matrices, eye, target size, fog and
    /// sun, and [`SceneView::view_key`] with the slot, the kind and the place of the view. The pass draws
    /// into the target of the view with the sample count in `scene.samples` (1 in a rendered
    /// texture). The frame's data that [`Extension::before_world`] made are reused; this call
    /// does not redo the work of the frame. Returns true when the depth target must be cleared
    /// after the call, as [`Extension::before_world`] does. The default draws nothing.
    fn view_before_world(
        &mut self,
        _scene: &SceneView,
        _parts: Additions,
        _pass: &mut wgpu::RenderPass<'static>,
        _replay: &mut dyn Replay,
    ) -> bool {
        false
    }

    /// The renderer calls this one time in a scene of a view of its own that has the grass in
    /// its options ([`Additions::TIER_AFTER`]), at the end of the world of that scene: at the
    /// flush of its sorted queue, or at its end. The scene, the pass and `parts` are as in
    /// [`Extension::view_before_world`]; the matrices are those of the game's projection in the
    /// view. The default draws nothing.
    fn view_after_world(
        &mut self,
        _scene: &SceneView,
        _parts: Additions,
        _pass: &mut wgpu::RenderPass<'static>,
        _replay: &mut dyn Replay,
    ) {
    }

    /// The renderer calls this one time in a scene of a picture that has the post chain in its
    /// options ([`Additions::TIER_POST`]), at the end of the scene, after
    /// [`Extension::view_after_world`]. No pass is open. `scene.picture` is a copy of the
    /// picture of the scene and `scene.depth` a copy of its depth (what [`Extension::reads`]
    /// with [`ReadingCall::Post`] asks for); `target` is the picture itself, with one sample, and
    /// the call writes its result there. The scene, `parts` and the key are as in
    /// [`Extension::view_before_world`]. The call reads and writes nothing of the main view's
    /// picture or post state. The default draws nothing.
    fn view_post(
        &mut self,
        _scene: &SceneView,
        _parts: Additions,
        _encoder: &mut wgpu::CommandEncoder,
        _target: &wgpu::TextureView,
    ) {
    }

    /// The renderer calls this one time in a frame, at the end of the world scene of the
    /// game: its draws without a sort are in the picture and in the depth target, and the
    /// draws with a sort, the first-person view and the user interface are not. The pass and
    /// the matrices are those of the game. MGE XE draws its grass here.
    fn after_world(&mut self, _scene: &SceneView, _pass: &mut wgpu::RenderPass<'static>, _replay: &mut dyn Replay) {}

    /// The renderer calls this at the first draw of the game's water plane into the back buffer,
    /// when [`FrameParameters::water_plane`] is given, in place of the draws of the plane: none
    /// of them is drawn. The pass and the matrices are those of that draw. A frame with no such
    /// draw gets the call too, before the sorted blends or at the world's end, with the matrices
    /// of the world (the engine culls a plane out of the view). `scene.picture` is the picture
    /// of the frame before the call and `scene.depth` is the depth of the game so far: for a
    /// refraction. `scene.before_depth` is the depth of what `before_world` drew, when it gave
    /// true.
    fn draw_water_plane(&mut self, _scene: &SceneView, _pass: &mut wgpu::RenderPass<'static>, _replay: &mut dyn Replay) {}

    /// Takes a shape of the world of the game away from the renderer, when
    /// [`FrameParameters::hold`] is true: the main view draws none of its passes, and the
    /// extension gets it in `draw_world_end` or `draw_held_in_order`. For a shape of the retained table, see
    /// [`Extension::claims`]. Called one time for each shape record into the back buffer in the
    /// scenes of the world (with a perspective projection), but not for the sky, the water
    /// plane of the game, a skinned shape, a particle system or lines. `facts` are those of
    /// the first pass.
    fn hold(&mut self, _facts: &DrawFacts) -> bool {
        false
    }

    /// True when the extension draws every shape with these facts itself whenever it can
    /// (`hold`): whose the shape is, not whether the extension is ready this frame. The
    /// retained table asks this once for each instance it takes in, and offers a claimed
    /// instance to `hold` in each frame it is in the main view: the extension draws a held
    /// instance there (`draw_world_end` or `draw_held_in_order`), and not the table. The table draws
    /// it with the mesh's own look in a view into a texture and in another camera's view on
    /// the screen. Not asked for the sky, the water plane of the game or a skinned shape.
    fn claims(&self, _facts: &DrawFacts) -> bool {
        false
    }

    /// The stages of the extension at the end of the world scene of the game, in the order that
    /// they draw in, for the shapes `held` that `hold` took in the frame and that have no place
    /// of their own ([`Extension::held_in_order`]). Asked one time in a frame, after
    /// `after_world` and `blend`, before the draws of the game that blend (they come after the
    /// world scene) and its water plane. No stage: no call and no copy.
    fn world_end(&mut self, _held: &[HeldDraw]) -> Vec<WorldEndStage> {
        Vec::new()
    }

    /// Draws `stage` of [`Extension::world_end`]. All stages of a frame draw in one pass, with
    /// the pass and the matrices of the game, and share one copy of what they read together:
    /// `scene.picture` is the picture of the frame before the first of them, so no stage sees
    /// another there, and `scene.depth` the depth of the game so far. `scene.before_depth` is
    /// the depth of what `before_world` drew, when it gave true.
    fn draw_world_end(
        &mut self,
        _stage: &WorldEndStage,
        _scene: &SceneView,
        _pass: &mut wgpu::RenderPass<'static>,
        _held: &[HeldDraw],
        _replay: &mut dyn Replay,
    ) {
    }

    /// True when the extension draws this held shape at its place in the order of the game, in
    /// `draw_held_in_order`; false: at the end of the world scene, in `draw_world_end`. Asked
    /// one time for each held shape in a frame.
    ///
    /// `queued`: the engine put the shape into its sorted queue in this frame, and its place is
    /// there. A shape that blends then draws among the engine's blends, far to near, as the game
    /// draws it. True means that it draws at that place, after the water plane of the
    /// frame: an extension that needs to know of the shape before them notes it here.
    ///
    /// A shape not queued has its place among the draws of the scene, for a look that depends on
    /// the draws around it, as one with a stencil test of its own. The engine sets the stencil
    /// state of each shape as it draws it (`NiD3DRenderState::ApplyStencil`), so a mask is the
    /// shapes before it in the order of the scene graph, and a shape after it can draw over it
    /// through the same mask (a well: the mask of the opening, the water, then the shaft through
    /// the opening).
    fn held_in_order(&mut self, _held: &HeldDraw, _queued: bool) -> bool {
        false
    }

    /// The renderer calls this for the held shapes that `held_in_order` named, at their place in
    /// the order of the game: after the draws of the game before it, before those after it.
    /// Shapes that follow each other in the sorted queue, with no other draw between them, come
    /// in one call: `scene.picture` does not have them. The pass, `scene.picture` (a copy of the
    /// picture there), `scene.depth` and `scene.lights` are as for `draw_world_end`.
    fn draw_held_in_order(
        &mut self,
        _scene: &SceneView,
        _pass: &mut wgpu::RenderPass<'static>,
        _held: &[HeldDraw],
        _replay: &mut dyn Replay,
    ) {
    }

    /// The renderer calls this one time in a picture, when [`FrameParameters::before_blends`] is
    /// true: the solid surfaces of the world are in the picture, and the draws that blend over them
    /// (the water, the engine's sorted blends) are not. `scene.depth` is a copy of the depth there
    /// and `scene.picture` is [`None`]. The extension records its passes into `encoder`, into
    /// targets of its own. True: [`Extension::draw_before_blends`] comes next. The arms of the
    /// first person draw later.
    fn make_before_blends(&mut self, _scene: &SceneView, _encoder: &mut wgpu::CommandEncoder) -> bool {
        false
    }

    /// Draws what [`Extension::make_before_blends`] made over the solid world, in the pass of the
    /// game.
    fn draw_before_blends(&mut self, _scene: &SceneView, _pass: &mut wgpu::RenderPass<'static>, _replay: &mut dyn Replay) {}

    /// The renderer calls this after the world views of the game (at the start of its user
    /// interface scene, or at the end of the frame without one), when [`FrameParameters::post`]
    /// was true. `scene.picture` is a copy of the picture of the frame and `scene.depth` a
    /// copy of the depth of the game. The extension records its passes into `encoder` and
    /// writes its result into `target`, the picture of the frame; the user interface of the
    /// game draws over it after. MGE XE runs its shader chain here.
    fn post(&mut self, _scene: &SceneView, _encoder: &mut wgpu::CommandEncoder, _target: &wgpu::TextureView) {}

    /// The renderer calls this one time in a frame whose [`FrameParameters::debug_lines`] has a
    /// source, after [`Extension::post`]: the extension adds the segments of the sources in
    /// `sources` that it owns (the shadow boxes, its own bits from 16) to `list`. The renderer
    /// adds its own sources and draws the list. The default adds nothing.
    fn debug_lines(
        &mut self,
        _scene: &SceneView,
        _sources: crate::debug_lines::LineSources,
        _list: &mut crate::debug_lines::LineList,
    ) {
    }

    /// The depth terms ([`crate::depth::terms`]) of the projection that drew
    /// `scene.before_depth`, the depth of what [`Extension::before_world`] drew (MGE XE's
    /// distant land), when that depth has a projection of its own. A reader of the frame's
    /// depth then takes a pixel where the game's depth is empty from that depth, as the post
    /// chain does. The default: [`None`], no such depth.
    fn before_depth_terms(&self, _scene: &SceneView) -> Option<[f32; 2]> {
        None
    }

    /// The picture files that the extension wants of this frame. The renderer calls this
    /// after `post` and at the end of the frame, and writes each file one time: a request
    /// gives its file in one call only. A picture without the interface of the game that
    /// comes at the end of the frame (a frame without `post`) has the interface.
    fn pictures(&mut self) -> Vec<PictureRequest> {
        Vec::new()
    }

    /// The renderer calls this after `after_world`, when [`FrameParameters::blend`] was true
    /// and `before_world` gave true. The pass draws into the picture of the frame and has
    /// no depth target. `before` is the picture as it was after `before_world`, `depth`
    /// is the depth of the draws of the game (1 where the game drew nothing), and
    /// `scene.picture` is a copy of the picture as it is now. MGE XE lets the draws of the
    /// game near the end of their view range go into its distant land here.
    fn blend(
        &mut self,
        _scene: &SceneView,
        _pass: &mut wgpu::RenderPass<'static>,
        _before: &wgpu::TextureView,
        _depth: &wgpu::TextureView,
    ) {
    }

    /// What `call` reads of the picture and of the depth, asked just before the call: the
    /// renderer copies only these, and gives [`None`] in [`SceneView`] for the others. A picture
    /// that a draw only modulates needs no copy: a blend state reads the target.
    fn reads(&self, _call: ReadingCall) -> Reads {
        Reads::ALL
    }
}

/// A text of the extension for the world shader, in the form of [`Extension::sky_shader`] and
/// [`Extension::draw_shader`], with a name for the log (W317).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShaderText {
    pub sky: Option<String>,
    pub draw: Option<String>,
    /// Names the text in the log, for example "without XE Mod Sky.wgsl".
    pub label: String,
    /// [`ExtensionSettings::tone_at_end`] of the extension: the world shader's `MGE_XE_TONE_AT_END`.
    pub tone_at_end: bool,
}

impl ShaderText {
    /// The WGSL at the end of the world shader: the constant of [`ShaderText::tone_at_end`], then
    /// the sky functions and the draw functions of this text. The world shader gives each hook
    /// that the text does not define its default (`world_hooks::HOOKS`).
    pub(crate) fn extension_text(&self) -> String {
        let sky = self.sky.as_deref().unwrap_or("");
        let draw = self.draw.as_deref().unwrap_or("");
        format!("{}{sky}\n{draw}\n", tone_at_end_wgsl(self.tone_at_end))
    }
}

/// The line of the world shader's `MGE_XE_TONE_AT_END` (W766 commit 6): see
/// [`ExtensionSettings::tone_at_end`].
pub(crate) fn tone_at_end_wgsl(tone_at_end: bool) -> String {
    format!("{TONE_AT_END_CONST}{tone_at_end};\n")
}

/// The start of the line of [`tone_at_end_wgsl`]; a text without it gets the line of "mge".
pub(crate) const TONE_AT_END_CONST: &str = "const MGE_XE_TONE_AT_END: bool = ";

/// The start of the line of an extension's text that says whether `extension_shade_alpha` gives the
/// alpha of `extension_shade`; a text without it gets the line with false. With true, a pixel that the
/// alpha test throws away gets no light, and the draws with an alpha test join the depth pass
/// ([`crate::table_order::DepthRole`]).
pub(crate) const SHADE_KEEPS_ALPHA_CONST: &str = "const MGE_XE_SHADE_KEEPS_ALPHA: bool = ";

/// The WGSL of the extension at the end of the shader: its sky functions and its draw
/// functions ([`ShaderText::extension_text`]).
pub(crate) fn extension_shaders(extension: Option<&dyn Extension>) -> String {
    ShaderText {
        sky: extension.and_then(|extension| extension.sky_shader()),
        draw: extension.and_then(|extension| extension.draw_shader()),
        label: String::new(),
        tone_at_end: extension.is_some_and(|extension| extension.settings().tone_at_end),
    }
    .extension_text()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;

    fn point(diffuse: f32, attenuation: [f32; 3], cut: f32) -> LightData {
        let mut light = LightData::zeroed();
        light.diffuse = [diffuse, diffuse * 0.5, 0.0, 0.0];
        light.position[3] = 1.0;
        light.attenuation = [attenuation[0], attenuation[1], attenuation[2], 0.0];
        light.cone[3] = cut;
        light
    }

    #[test]
    fn a_clustered_light_with_a_cut_off_reaches_to_it() {
        assert_eq!(cluster_reach(&point(1.0, [0.0, 0.0, 1e-5], 1.0 / 512.0)), 512.0);
    }

    #[test]
    fn a_clustered_light_without_a_cut_off_reaches_where_its_attenuation_ends() {
        // 1 / (1e-5 d^2) = 1/256 at d = sqrt(256 / 1e-5) = 5059.6.
        let reach = cluster_reach(&point(1.0, [0.0, 0.0, 1e-5], 0.0));
        assert!((reach - 5059.6).abs() < 1.0, "{reach}");
        // Linear: 1 / (0.01 d) = 1/256 at d = 25600, past one cell.
        assert_eq!(cluster_reach(&point(1.0, [0.0, 0.01, 0.0], 0.0)), LIGHT_REACH_MAX);
        // A constant attenuation has no end: one cell.
        assert_eq!(cluster_reach(&point(1.0, [1.0, 0.0, 0.0], 0.0)), LIGHT_REACH_MAX);
        // A black light reaches nothing.
        assert_eq!(cluster_reach(&point(0.0, [0.0, 0.0, 1e-5], 0.0)), 0.0);
    }

    #[test]
    fn the_table_kinds_that_add_to_the_picture() {
        // The forms alpha that adds (source ONE) and colour that adds (destination ONE), each
        // without and with a depth write: the kinds 4 to 7 of `retained::slot_kind`.
        assert!(TABLE_KINDS.iter().all(|kind| !kind.particles));
        let adds: Vec<bool> = TABLE_KINDS.iter().map(DrawFacts::adds_to_picture).collect();
        assert_eq!(adds, [false, false, false, false, true, true, true, true]);
    }

    #[test]
    fn the_default_finish_takes_the_fog_of_the_draw() {
        let text = crate::world_hooks::missing_defaults(&extension_shaders(None));
        assert!(text.contains("fogged(color, clear)"), "{text}");
    }

    #[test]
    fn the_range_of_direct3d_bounds_the_reach_of_a_clustered_light() {
        let mut light = point(1.0, [0.0, 0.0, 1e-5], 0.0);
        light.direction[3] = 300.0;
        assert_eq!(cluster_reach(&light), 300.0);
    }
}
