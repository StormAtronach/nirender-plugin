// The text of a texture tier puts its `enable` directive before this text, and its textures,
// samplers and reads of them after it (`request::world_shader_source`).

// The work of the fixed-function pipeline of Direct3D 8 for one draw of the game: transform,
// lighting for each vertex, the texture stages, the alpha test and the fog. One shader does
// all draws: each choice of a draw is a value in `Draw`.
//
// A matrix has the 16 floats of Direct3D in their order. Direct3D multiplies a row vector
// with the matrix. Here the same floats are the columns, so `matrix * vector` is that product.

// The debug view of this module: 0 in normal play. The module of a view with code in the world
// shader is made from this text with the view's id on this line (`world_variant_source` in
// request.rs), so the code of the view is not in the pipelines of normal play.
const DEBUG_VIEW: u32 = 0u;
// The ids of the views with code in the world shader (`debug_lines::view_id`).
const VIEW_LIGHTS: u32 = 1u;
const VIEW_SHADOW_LAYERS: u32 = 2u;
const VIEW_FOG: u32 = 6u;
const VIEW_GLOW: u32 = 7u;
// The colour of the sky and the clouds in the fog view: they take no fog of the draws.
const FOG_VIEW_SKY = vec3f(0.1, 0.2, 0.6);

struct Light {
    diffuse: vec4f,
    ambient: vec4f,
    // w: the type of Direct3D. 1 point, 2 spot, 3 directional.
    position: vec4f,
    // w: the range.
    direction: vec4f,
    // The three attenuation values. w: the falloff of a spot light.
    attenuation: vec4f,
    // A spot light: the cosine of half of the inner angle and of half of the outer angle.
    // z: the radius of the light of the game. w: 1 over the cut-off of the extension's fade.
    cone: vec4f,
}

struct Stage {
    // Colour: operation, argument 1, argument 2, argument 0.
    color: vec4u,
    // Alpha: operation, argument 1, argument 2.
    alpha: vec4u,
    // The texture coordinate: how Direct3D makes it (0 from the vertex, 1 the normal, 2 the
    // position, 3 the reflection vector, each in camera space), the coordinate set of the
    // vertex, the number of parts that the texture transform gives (0 for no transform), and
    // 1 when the last of them divides the others.
    coordinate: vec4u,
    // A bump stage: the matrix that turns its texel into a move of the coordinate of the
    // next stage (m00, m01, m10, m11).
    bump: vec4f,
    // A bump stage with luminance: the scale and the offset of the luminance.
    luminance: vec4f,
    // The texture and the sampler of the stage among the arrays of the frame (with the
    // arrays on: see `array_shader`), and the entry of its texture effect (0 for none). The w
    // of stage 0 of a record: the distance to the draw's overflow record (`stage_record`).
    slots: vec4u,
}

struct Draw {
    world: array<mat4x4f, 4>,
    view: mat4x4f,
    projection: mat4x4f,
    material_diffuse: vec4f,
    material_ambient: vec4f,
    material_emissive: vec4f,
    scene_ambient: vec4f,
    fog_color: vec4f,
    // start, end, 1 when fog is on, 1 when the fog is on the distance from the eye and not
    // on the depth.
    fog: vec4f,
    texture_factor: vec4f,
    // lighting on, the vertex has a normal, the vertex has a colour, the number of weights.
    flags: vec4u,
    // diffuse source, emissive source, alpha test function (0 is off), alpha reference.
    more: vec4u,
    // The number of lights, the number of stages, the ambient source. w: the flag bits of
    // `draw_bits.rs` (SHADED_BIT and the others), each with its owner: this crate or the extension.
    counts: vec4u,
    // The lights of the draw in `lights`: the first and the number. w: the flag bits of
    // `draw_bits.rs` (CLUSTER_LIGHTS_BIT and the others), all this crate's.
    light_range: vec4u,
    // The lights of the draw among the clustered lights of the frame, a bit for each slot:
    // an entry of `cluster_indexes` is the slot in its high half and the index in `lights`
    // in its low half, and a pixel takes the light only when the draw has its bit.
    light_mask: array<vec4u, 2>,
    // The first RECORD_STAGES stages; the later stages are in the overflow record
    // (`stage_record`).
    stages: array<Stage, RECORD_STAGES>,
    // The texture transform of each of these stages.
    texture_transforms: array<mat4x4f, RECORD_STAGES>,
    // 1 / width and -1 / height of the viewport.
    pixel: vec4f,
    // The values of the extension for its sky functions.
    extension: array<vec4f, 8>,
    // A plane in the space of the world of the draw: a pixel on its negative side is not
    // drawn. All 0: no plane. For a draw that the renderer makes again in a reflection.
    clip_plane: vec4f,
    // The PBR maps of a draw with PBR_BIT (W755, `lib.rs`): the slot of the normal map, the slot
    // of the spec map, the flags (4 the draw has a normal map, 1 the normal map has a height, 2
    // the spec map is a PBR map), and the stage of the base map. All 0 for another draw.
    pbr: vec4u,
    // The land variant of a land shape (LAND_BIT, W811, `lib.rs`): the shape's own square of 512
    // units in the world (x and y), then 0 and 0. A soft particle (SOFT_BIT): the values of its fade
    // (`record_words` in `soft_particles.rs`). All 0 for another draw.
    land: vec4i,
}

// The values of the extension for the frame, and its texture: see `FrameParameters`.
struct Frame {
    values: array<vec4f, 32>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var extension_texture: texture_2d<f32>;
@group(0) @binding(2) var extension_sampler: sampler;
// The extension's shadow map, a depth texture with one layer for each cascade, and its
// comparison sampler (linear, clamp, `LessEqual`): see `FrameParameters::shadow_map`. A map at
// depth 1 everywhere without one.
@group(0) @binding(16) var extension_shadow_map: texture_depth_2d_array;
@group(0) @binding(17) var extension_shadow_sampler: sampler_comparison;
// The depth of what the extension drew before the world (the distant land), with its own
// projection: only `fs_past_far` reads it.
@group(0) @binding(18) var far_land_depth: texture_depth_2d;
// The depth of the frame before the sorted draws: only a draw with SOFT_BIT reads it.
@group(0) @binding(19) var soft_depth: texture_depth_2d;
// The shadow maps of the point lights, one layer of depths for each: see `FrameParameters::point_light_shadows`.
@group(0) @binding(20) var extension_point_light_shadows: texture_depth_2d_array;

// The clusters of the lights of the frame: a grid of tiles of the screen by slices of
// depth, each with the lights whose sphere touches it, as indexes into `lights`.
struct Clusters {
    // Tiles across, tiles down, slices; w is 1 when the clusters are on.
    grid: vec4u,
    // The tiles for each pixel, across and down.
    screen: vec4f,
    // The slice of a depth z is scale * log(z) + bias; z is at least the third value.
    depth: vec4f,
    // The lights of the world (w of `grid` 3): the translation from the space of the retained
    // set to the space of a draw of the stream.
    offset: vec4f,
    // The lights of the world: the origin of the retained set, the translation to the space of
    // a draw in the world's own space (WORLD_SPACE_LIGHTS_BIT of `light_range.w`).
    origin: vec4f,
}
@group(0) @binding(3) var<uniform> clusters: Clusters;
@group(0) @binding(4) var<storage, read> cluster_table: array<vec2u>;
@group(0) @binding(5) var<storage, read> cluster_indexes: array<u32>;
// The lights of all draws of the frame.
@group(0) @binding(6) var<storage, read> lights: array<Light>;
// The bones of all skinned draws of the frame.
@group(0) @binding(7) var<storage, read> palette: array<mat4x4f>;
// The bones of the skinned instances of the table (`retained.rs`), in the space of the set:
// a retained skinned draw reads them from the first bone of its instance.
@group(0) @binding(12) var<storage, read> retained_palette: array<mat4x4f>;
// The bone influences of the shapes that a packed vertex cannot hold (`influences.rs`): a vertex
// of such a shape names its entries.
struct Influence {
    bone: u32,
    weight: f32,
}
@group(0) @binding(13) var<storage, read> influences: array<Influence>;
// The retained instances (`retained.rs`): the lights of a draw with RETAINED_LIGHTS_BIT of
// `light_range.w` are `lights_retained[light_indexes[i]]`; a draw with FROM_SCENE_BIT takes the
// values of its view from `scene` (bound with a dynamic offset: one scene for each view).
@group(0) @binding(9) var<storage, read> light_indexes: array<u32>;
struct Scene {
    view: mat4x4f,
    projection: mat4x4f,
    fog_color: vec4f,
    fog: vec4f,
    scene_ambient: vec4f,
    pixel: vec4f,
    clip_plane: vec4f,
    // The sun of the view for the extension's shade (`extension[5]` and `[7]` of a draw the
    // extension shaded), and the bits of `counts.w` that the extension set for the frame
    // for each kind of draw (`slot_kind`: the blend form times 2, plus 1 with a depth write).
    extension5: vec4f,
    extension7: vec4f,
    counts: array<vec4u, 2>,
    // The origin of the retained set in the world: the positions of its draws are relative
    // to it.
    origin: vec4f,
    // The factor the extension's shade applies to an ambient light: a retained draw's own
    // ambient (its instance's lights record) times this is the scaled value.
    ambient_scale: vec4f,
    // x: 1 when the view takes the point lights of the world (`world_lights_here`).
    world_lights: vec4u,
    // The distant land for `fs_past_far`: the depth terms of its projection, the far plane of
    // the game, and 1 with a plain depth or 2 with a reversed one. w 0: no land to test.
    far_land: vec4f,
}
@group(0) @binding(10) var<uniform> scene: Scene;
// The texture matrix of each texture effect of the table, one for each effect, whatever number
// of shapes it lights: a stage with `slots.z` takes the entry `slots.z - 1` (`retained.rs`).
@group(0) @binding(14) var<storage, read> effect_entries: array<mat4x4f>;
@group(0) @binding(11) var<storage, read> lights_retained: array<Light>;

// The facts of a stage key (W530). This text declares them as `const`, with FIXED false: each
// function below reads the fact from the draw's record. It is the general shader and the vertex
// module of every pipeline. The fragment module of a stage pipeline is made from this text with
// each `const` of the block as an `override` (`stage_shaders::stage_facts_as_overrides`), and the
// pipeline gives FIXED true and its key's facts and stage codes (`stage_shaders::StageKey::constants`).
// No other part of the text changes, so every stage key has the same module. The compiler drops the
// branch that FIXED cannot take only after it inlines the callees. So on Direct3D 12 each stage
// pipeline costs about 10 ms more to make in DXC than with a text written for its key (W584,
// option 3).
// STAGE FACTS BEGIN: one declaration on each line between the marks.
const FIXED: bool = false;
// The bits of SHADE_BITS of the record's `counts.w`.
const FIXED_SHADE: u32 = 0u;
// `flags.x` (the lighting) and `flags.y` (the vertex has a normal).
const FIXED_LIT: u32 = 0u;
const FIXED_NORMAL: u32 = 0u;
// FROM_SCENE_BIT (the scene's values), FLAT_BIT and ADDS_BIT (adds to the picture) of `light_range.w`.
const FIXED_SCENE: bool = false;
const FIXED_FLAT: bool = false;
const FIXED_ADDS: bool = false;
// The draw has a plane of its own.
const FIXED_PLANE: bool = false;
// The alpha test's function, 0 for none (`more.z`).
const FIXED_ALPHA_TEST: u32 = 0u;
// The number of texture stages (`counts.y`), and the codes of each stage (W530 step 2): in the
// bytes of FIXED_COLOR_<i> from the lowest, the colour operation and its arguments 1, 2 and 0
// (`stage.color`); in the bytes of FIXED_ALPHA_<i>, the alpha operation and its arguments 1 and
// 2 (`stage.alpha`).
const FIXED_COUNT: u32 = 0u;
const FIXED_COLOR_0: u32 = 0u;
const FIXED_COLOR_1: u32 = 0u;
const FIXED_COLOR_2: u32 = 0u;
const FIXED_COLOR_3: u32 = 0u;
const FIXED_COLOR_4: u32 = 0u;
const FIXED_COLOR_5: u32 = 0u;
const FIXED_COLOR_6: u32 = 0u;
const FIXED_COLOR_7: u32 = 0u;
const FIXED_ALPHA_0: u32 = 0u;
const FIXED_ALPHA_1: u32 = 0u;
const FIXED_ALPHA_2: u32 = 0u;
const FIXED_ALPHA_3: u32 = 0u;
const FIXED_ALPHA_4: u32 = 0u;
const FIXED_ALPHA_5: u32 = 0u;
const FIXED_ALPHA_6: u32 = 0u;
const FIXED_ALPHA_7: u32 = 0u;
// STAGE FACTS END
// The bits of `counts.w` and `light_range.w` and their masks (SHADE_BITS, the bits of `counts.w`
// that a stage key holds; SKY_BITS, the sky's among them, which the scene's part never has;
// LIGHT_FACT_BITS, the bits of `light_range.w` that a stage key holds) are constants of
// `draw_bits.rs`, which the world shader's text joins to this one (`request::world_shader_source`).

fn from_scene() -> bool {
    if FIXED { return FIXED_SCENE; }
    return (draws[record].light_range.w & FROM_SCENE_BIT) != 0u;
}
fn draw_flat() -> bool {
    if FIXED { return FIXED_FLAT; }
    return (draws[record].light_range.w & FLAT_BIT) != 0u;
}
fn draw_adds() -> bool {
    if FIXED { return FIXED_ADDS; }
    return (draws[record].light_range.w & ADDS_BIT) != 0u;
}
fn draw_lit() -> u32 {
    if FIXED { return FIXED_LIT; }
    return draws[record].flags.x;
}
fn draw_normal() -> u32 {
    if FIXED { return FIXED_NORMAL; }
    return draws[record].flags.y;
}
fn draw_alpha_test() -> u32 {
    if FIXED { return FIXED_ALPHA_TEST; }
    return draws[record].more.z;
}
fn stage_count() -> u32 {
    if FIXED { return FIXED_COUNT; }
    return draws[record].counts.y;
}
// The four bytes of a word of the stage codes, from the lowest.
fn stage_codes(word: u32) -> vec4u {
    return vec4u(word & 255u, (word >> 8u) & 255u, (word >> 16u) & 255u, word >> 24u);
}
// The stages of a draw in its record. A draw of more stages has an overflow record with the
// later stages from its stage 0, at the distance in `slots.w` of the record's stage 0 from the
// record (0 when the draw has none).
const RECORD_STAGES: u32 = 6u;

// The record that holds stage `index` of the draw.
fn stage_record(index: u32) -> u32 {
    if index < RECORD_STAGES {
        return record;
    }
    return record + draws[record].stages[0].slots.w;
}

// The place of stage `index` in the stages of its record (`stage_record`).
fn stage_place(index: u32) -> u32 {
    if index < RECORD_STAGES {
        return index;
    }
    return index - RECORD_STAGES;
}

// The colour operation and its arguments 1, 2 and 0 of stage `index` (`stage.color`).
fn stage_color(index: u32) -> vec4u {
    if FIXED {
        switch index {
            case 0u: { return stage_codes(FIXED_COLOR_0); }
            case 1u: { return stage_codes(FIXED_COLOR_1); }
            case 2u: { return stage_codes(FIXED_COLOR_2); }
            case 3u: { return stage_codes(FIXED_COLOR_3); }
            case 4u: { return stage_codes(FIXED_COLOR_4); }
            case 5u: { return stage_codes(FIXED_COLOR_5); }
            case 6u: { return stage_codes(FIXED_COLOR_6); }
            default: { return stage_codes(FIXED_COLOR_7); }
        }
    }
    return draws[stage_record(index)].stages[stage_place(index)].color;
}
// The alpha operation and its arguments 1 and 2 of stage `index` (`stage.alpha`).
fn stage_alpha(index: u32) -> vec3u {
    if FIXED {
        switch index {
            case 0u: { return stage_codes(FIXED_ALPHA_0).xyz; }
            case 1u: { return stage_codes(FIXED_ALPHA_1).xyz; }
            case 2u: { return stage_codes(FIXED_ALPHA_2).xyz; }
            case 3u: { return stage_codes(FIXED_ALPHA_3).xyz; }
            case 4u: { return stage_codes(FIXED_ALPHA_4).xyz; }
            case 5u: { return stage_codes(FIXED_ALPHA_5).xyz; }
            case 6u: { return stage_codes(FIXED_ALPHA_6).xyz; }
            default: { return stage_codes(FIXED_ALPHA_7).xyz; }
        }
    }
    return draws[stage_record(index)].stages[stage_place(index)].alpha.xyz;
}
// Whether the plane `plane` of the draw can clip: a key without a plane has none.
fn draw_has_plane(plane: vec4f) -> bool {
    if FIXED && !FIXED_PLANE { return false; }
    return any(plane != vec4f(0.0));
}
// The record's `light_range.w` with the key's facts in their bits, for the extension's
// `draw.light_range.w` (`retained::rewrite_extension_text`).
fn draw_light_range_w() -> u32 {
    let word = draws[record].light_range.w;
    if FIXED {
        return (word & ~LIGHT_FACT_BITS) | select(0u, FROM_SCENE_BIT, FIXED_SCENE) | select(0u, FLAT_BIT, FIXED_FLAT) | select(0u, ADDS_BIT, FIXED_ADDS);
    }
    return word;
}
fn draw_view() -> mat4x4f {
    if from_scene() { return scene.view; }
    return draws[record].view;
}
fn draw_projection() -> mat4x4f {
    if from_scene() { return scene.projection; }
    return draws[record].projection;
}
fn draw_pixel() -> vec4f {
    if from_scene() { return scene.pixel; }
    return draws[record].pixel;
}
fn draw_scene_ambient() -> vec4f {
    // A retained draw lights with the ambient of its own instance, scaled as the extension
    // scaled the scene's. The engine sums the ambient lights of the shape's own effect state
    // only when `useAmbientDiffuse` is set (`updateLights` 0x6BB6C0); `setState` (0x6BB200)
    // can turn the lighting off or give a black ambient. The plugin's sum
    // (`ambient_of_state`) skips a light that is disabled or has a dimmer below 0.01. The
    // helper's material applies the two other cases: an emissive-only draw gets a black
    // ambient (`Derived::no_lights`), and a draw with the lighting off takes no light.
    if from_scene() { return draws[record].scene_ambient * scene.ambient_scale; }
    return draws[record].scene_ambient;
}
fn draw_fog_color() -> vec4f {
    if from_scene() && draws[record].fog.z != 2.0 { return scene.fog_color; }
    return draws[record].fog_color;
}
// The fog of the scene applies to a retained draw only when its material has fog (z); the
// fog is by the distance (w) when the scene's is, or the material's (RANGE_SQ).
// A retained shape with a fog property of its own (z 2) keeps its colour and range.
fn draw_fog() -> vec4f {
    if from_scene() {
        let own = draws[record].fog;
        if own.z == 2.0 { return vec4f(own.xy, 1.0, own.w); }
        return vec4f(scene.fog.xy, own.z, max(scene.fog.w, own.w));
    }
    return draws[record].fog;
}
// The colour of a pixel in the fog (`clear` 1 is no fog). A draw that adds to the picture
// (ADDS_BIT of `light_range.w`, `adds_to_picture`) gets darker and takes no fog colour, as
// MGE XE's Direct3D 9 FFE does; any other draw goes toward the fog colour.
fn fogged(color: vec3f, clear: f32) -> vec3f {
    if draw_adds() { return color * clear; }
    return mix(draw_fog_color().rgb, color, clear);
}
// The fog view (VIEW_FOG): the part of the fog that the draw applied, 1 - `clear`, as grey, with
// the draw's own alpha. A draw that adds to the picture writes black, so it adds nothing.
fn fog_view(clear: f32, alpha: f32) -> vec4f {
    if draw_adds() { return vec4f(0.0, 0.0, 0.0, alpha); }
    return vec4f(vec3f(1.0 - clear), alpha);
}
// A draw of the sky in the fog view (SKY_DRAW_BIT of `light_range.w`): the sky's colour
// with the draw's own alpha. A sky draw that adds (the sun glare) writes black, so it adds nothing.
fn fog_view_sky(alpha: f32) -> vec4f {
    if draw_adds() { return vec4f(0.0, 0.0, 0.0, alpha); }
    return vec4f(FOG_VIEW_SKY, alpha);
}
// The glow view (VIEW_GLOW): the light that a draw gives of itself, in the place of the light it
// takes. A lit draw has its emissive colour, and its texture stages act on it: a glow map adds its
// own light. A draw without lighting has none. A draw that adds to the picture (flames, magic, the
// sun) does not come here: it is light as a whole.
fn glow_light(inp: VertexOut) -> vec3f {
    if draw_lit() == 0u { return vec3f(0.0); }
    if draws[record].more.y == 1u { return inp.vertex_color.rgb; }
    return draws[record].material_emissive.rgb;
}
fn draw_clip_plane() -> vec4f {
    if from_scene() { return scene.clip_plane; }
    return draws[record].clip_plane;
}
// The bits of the extension's shade for the kind of draw (`light_range.z`, the index of
// `slot_kind`), as the extension sets them for a draw of the stream.
fn draw_counts_w() -> u32 {
    var own = draws[record].counts.w;
    if FIXED {
        own = (own & ~SHADE_BITS) | FIXED_SHADE;
    }
    if from_scene() {
        let k = draws[record].light_range.z;
        var kind = scene.counts[k >> 2u][k & 3u];
        if FIXED {
            kind = kind & ~SKY_BITS;
        }
        return own | kind;
    }
    return own;
}
fn draw_extension(i: u32) -> vec4f {
    if from_scene() {
        if i == 5u { return scene.extension5; }
        if i == 7u { return scene.extension7; }
        return vec4f(0.0);
    }
    return draws[record].extension[i];
}
fn light_at(at: u32) -> Light {
    if (draws[record].light_range.w & RETAINED_LIGHTS_BIT) != 0u { return lights_retained[light_indexes[at]]; }
    return lights[at];
}
fn light_of(i: u32) -> Light {
    return light_at(draws[record].light_range.x + i);
}

// The lights of the cluster of a pixel: the first entry in `cluster_indexes` and the
// number, for a pixel of the picture at a depth of the view. None when the clusters are
// off or the draw cannot use them (`draws[record].light_range.w`).
fn cluster_lights(pixel: vec2f, view_z: f32) -> vec2u {
    if clusters.grid.w == 0u || (draws[record].light_range.w & CLUSTER_LIGHTS_BIT) == 0u {
        return vec2u(0u, 0u);
    }
    return cluster_at(pixel, view_z);
}
fn cluster_at(pixel: vec2f, view_z: f32) -> vec2u {
    let tile = vec2u(clamp(vec2i(pixel * clusters.screen.xy), vec2i(0), vec2i(clusters.grid.xy) - 1));
    let slice = u32(clamp(log(max(view_z, clusters.depth.z)) * clusters.depth.x + clusters.depth.y, 0.0, f32(clusters.grid.z) - 1.0));
    return cluster_table[(slice * clusters.grid.y + tile.y) * clusters.grid.x + tile.x];
}

// The lights of the world (`MGE_XE_LIGHTS=world`, `clusters.grid.w` 3): a lit draw of the world
// (WORLD_LIGHTS_BIT of `light_range.w`) takes the point lights of the world in the cluster of its pixel
// in place of its own point lights. A retained draw takes them only in a view whose scene says
// so (the main view): a reflection or a shadow map keeps the lights of the draw.
fn world_lights_here() -> bool {
    let bits = draws[record].light_range.w;
    if clusters.grid.w != 3u || (bits & WORLD_LIGHTS_BIT) == 0u {
        return false;
    }
    return (bits & RETAINED_LIGHTS_BIT) == 0u || scene.world_lights.x != 0u;
}
// The entries of the cluster of a pixel among the lights of the world.
fn world_cluster(pixel: vec2f, view_z: f32) -> vec2u {
    return cluster_at(pixel, view_z);
}
// A light of the world, an entry of `cluster_indexes`, in the space of the draw: the positions
// are those of the retained set; a draw of the stream is relative to the camera, or in the
// world's own space with WORLD_SPACE_LIGHTS_BIT (the shadow casters' scene).
fn world_light(at: u32) -> Light {
    var light = lights_retained[cluster_indexes[at]];
    let bits = draws[record].light_range.w;
    if (bits & RETAINED_LIGHTS_BIT) == 0u {
        let to_draw = select(clusters.offset.xyz, clusters.origin.xyz, (bits & WORLD_SPACE_LIGHTS_BIT) != 0u);
        light.position = vec4f(light.position.xyz + to_draw, light.position.w);
    }
    return light;
}

// The records of the draws of the frame, and the index of the record of this draw: each
// stage takes it first from the instance of the draw, and reads the fields of the record
// where it needs them (`draws[record].field`). A copy of the whole record into a private
// variable made the GPU three times slower (2026-10-16).
@group(0) @binding(8) var<storage, read> draws: array<Draw>;
var<private> record: u32;
// What the entry of the pixel gives as its alpha (`glow.rs`), and the brightness of the light that a
// solid draw gives of itself.
const GLOW_PLAIN: u32 = 0u;
const GLOW_SOLID: u32 = 1u;
const GLOW_ADDS: u32 = 2u;
const GLOW_ADDS_BY_ALPHA: u32 = 3u;
var<private> glow_store: u32;
var<private> own_light: f32;
// The two gradients of the first stage's coordinate on the screen, made in `fs` before any
// branch: `particle_texture` reads at the level of the stage's own read with them.
var<private> first_stage_dx: vec2f;
var<private> first_stage_dy: vec2f;
// The first stage's coordinate and the two gradients of the world position on the screen, made
// in `fs` before any branch in a pipeline that can have PBR_BIT: the PBR reads take them
// (`pbr_normal`, W755).
var<private> first_stage_uv: vec2f;
var<private> world_dx: vec3f;
var<private> world_dy: vec3f;
// The tangent of the pixel (W767): the vertices' tangents in the world and the sign of the
// bitangent, made in `fs` with the gradients above. Zero for a draw with no tangents.
var<private> pixel_tangent: vec4f;
// The textures and the samplers of the frame (group 1) are in the text of the device's texture
// tier, with the reads of them (`request::texture_access_wgsl`): `stage_read_0` to
// `stage_read_7`, the `first_map_*` reads of the first stage's texture, and `slot_map_grad`.

struct VertexIn {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    // A D3DCOLOR: the bytes are blue, green, red, alpha.
    @location(2) color: vec4f,
    @location(3) uv0: vec2f,
    @location(4) uv1: vec2f,
    @location(5) uv2: vec2f,
    @location(6) uv3: vec2f,
    // The weights of the vertex blend. A vertex has 0 to 3 of them; the shader reads only
    // the ones that the draw has.
    @location(7) weights: vec3f,
    // A skinned draw: the four bones of the vertex, indexes into its part of the palette.
    @location(8) bones: vec4u,
    // The world matrix of the instance, by columns, for a draw with instances.
    @location(9) instance0: vec4f,
    @location(10) instance1: vec4f,
    @location(11) instance2: vec4f,
    @location(12) instance3: vec4f,
    // The record of the draw in `draws`, and for a retained skinned instance the first of its
    // bones in `retained_palette`.
    @location(13) record: vec2u,
    // The tangent in the model and the sign of the bitangent (W767, `tangents.rs`): the last
    // word of a vertex of a geometry with tangents, else zero from the buffer of defaults.
    @location(14) tangent: vec4f,
}

// The values of a vertex and of a pixel, as the stages of the shader and the extensions
// (`extension_shade`) read them. The shader sends them from the vertex stage to the fragment
// stage packed, in a `StageOut`.
struct VertexOut {
    // The position in the clip space; in the fragment stage, the position of the pixel.
    clip: vec4f,
    color: vec4f,
    // The texture coordinate of each stage, before the divide of a projected one.
    coordinate0: vec4f,
    coordinate1: vec4f,
    coordinate2: vec4f,
    coordinate3: vec4f,
    coordinate4: vec4f,
    coordinate5: vec4f,
    coordinate6: vec4f,
    coordinate7: vec4f,
    fog: f32,
    // For the light of a pixel: the position and the normal in the space of the lights, and
    // the colour of the vertex.
    world_position: vec3f,
    world_normal: vec3f,
    vertex_color: vec4f,
    record: u32,
    // Flat shading (FLAT_BIT of `light_range.w`, a material with NiShadeProperty off): the
    // lit colour and the normal of the first vertex of the triangle, as Direct3D 8 drew it
    // (D3DSHADE_FLAT). The same values as `color` and `world_normal`, not blended.
    color_flat: vec4f,
    world_normal_flat: vec3f,
    // The tangent in the space of the lights and the sign of the bitangent (W767), for the
    // normal map of a PBR draw. Zero for a draw with no tangents.
    world_tangent: vec4f,
}

// A `VertexOut` between the stages. Two pairs of values share a location, so that the
// coordinates of all the stages fit in the locations of the downlevel profile (15):
// - the fog depth is the w of the world position (both interpolated with the perspective);
// - the record is the w of the flat normal (both flat, of the first vertex). It is a float:
//   a float holds each whole number below 2^24 exactly, and the records of one binding are
//   fewer (`RECORD_SIZE` in data.rs). A record cast bit for bit would be a subnormal float,
//   which a driver can make 0.
// The two colours (the lit colour and the vertex colour) are read at the centroid of the pixel's
// covered samples. At the pixel centre, an edge pixel of a multisampled target can lie outside its
// triangle, and the colour there is extrapolated past the vertices' range (above 1 for a vertex
// colour of 1; W755 C2, W761). The centroid keeps each colour in the range of its vertices and
// clamps nothing, so a lit colour above 1 at a vertex stays as it is.
struct StageOut {
    @invariant @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective, centroid) color: vec4f,
    @location(1) coordinate0: vec4f,
    @location(2) coordinate1: vec4f,
    @location(3) coordinate2: vec4f,
    @location(4) coordinate3: vec4f,
    @location(5) coordinate4: vec4f,
    @location(6) coordinate5: vec4f,
    @location(7) world_position_fog: vec4f,
    @location(8) world_normal: vec3f,
    @location(9) @interpolate(perspective, centroid) vertex_color: vec4f,
    @location(10) @interpolate(flat, first) color_flat: vec4f,
    @location(11) @interpolate(flat, first) world_normal_flat_record: vec4f,
    @location(12) coordinate6: vec4f,
    @location(13) coordinate7: vec4f,
    // The 15th location, the last of the downlevel profile (W767, verdict 1022 N1).
    @location(14) world_tangent: vec4f,
}

fn stage_out(v: VertexOut) -> StageOut {
    var s: StageOut;
    s.clip = v.clip;
    s.color = v.color;
    s.coordinate0 = v.coordinate0;
    s.coordinate1 = v.coordinate1;
    s.coordinate2 = v.coordinate2;
    s.coordinate3 = v.coordinate3;
    s.coordinate4 = v.coordinate4;
    s.coordinate5 = v.coordinate5;
    s.coordinate6 = v.coordinate6;
    s.coordinate7 = v.coordinate7;
    s.world_position_fog = vec4f(v.world_position, v.fog);
    s.world_normal = v.world_normal;
    s.vertex_color = v.vertex_color;
    s.color_flat = v.color_flat;
    s.world_normal_flat_record = vec4f(v.world_normal_flat, f32(v.record));
    s.world_tangent = v.world_tangent;
    return s;
}

fn vertex_out(s: StageOut) -> VertexOut {
    var v: VertexOut;
    v.clip = s.clip;
    v.color = s.color;
    v.coordinate0 = s.coordinate0;
    v.coordinate1 = s.coordinate1;
    v.coordinate2 = s.coordinate2;
    v.coordinate3 = s.coordinate3;
    v.coordinate4 = s.coordinate4;
    v.coordinate5 = s.coordinate5;
    v.coordinate6 = s.coordinate6;
    v.coordinate7 = s.coordinate7;
    v.fog = s.world_position_fog.w;
    v.world_position = s.world_position_fog.xyz;
    v.world_normal = s.world_normal;
    v.vertex_color = s.vertex_color;
    v.record = u32(s.world_normal_flat_record.w);
    v.color_flat = s.color_flat;
    v.world_normal_flat = s.world_normal_flat_record.xyz;
    v.world_tangent = s.world_tangent;
    return v;
}

// A pixel of the clouds for `extension_clouds_color` (CLOUDS_HOOK_BIT, 1024): the coordinate
// of the first texture stage, the colour of the vertex, the direction from the camera (length
// 1, in the space of the world) and the screen pixel.
struct CloudPixel {
    texcoords: vec2f,
    color: vec4f,
    direction: vec3f,
    pixel: vec2f,
}

// A pixel of a particle for `extension_particle_color` (PARTICLE_HOOK_BIT, 2048): the colour
// after the texture stages, the particle's own colour and alpha from the game, the coordinate
// of the first texture stage, the screen pixel, and the depth along the view in units of the
// world.
struct ParticlePixel {
    color: vec4f,
    vertex_color: vec4f,
    texcoords: vec2f,
    pixel: vec2f,
    distance: f32,
}

// A normal or the direction of a light for the vertex stage: length 1, or zero for a vector with
// no length. `normalize` has no defined result for that one, so the light depended on the graphics
// card. With a zero here the light gives its ambient light and no diffuse light, as for a draw
// without normals.
fn unit_or_zero(v: vec3f) -> vec3f {
    if dot(v, v) > 0.0 {
        return normalize(v);
    }
    return vec3f(0.0);
}

// The texture coordinate of a stage, as the fixed-function pipeline makes it.
fn stage_coordinate(index: u32, uvs: array<vec2f, 4>, view_position: vec3f, view_normal: vec3f, world_position: vec3f, world_normal: vec3f) -> vec4f {
    let holder = stage_record(index);
    let place = stage_place(index);
    let how = draws[holder].stages[place].coordinate;
    var sets = uvs;
    var value: vec4f;
    switch how.x {
        case 1u: { value = vec4f(view_normal, 1.0); }
        case 2u: { value = vec4f(view_position, 1.0); }
        case 3u: {
            let from_eye = normalize(view_position);
            value = vec4f(from_eye - 2.0 * dot(view_normal, from_eye) * view_normal, 1.0);
        }
        // The same vectors in the world, for the texture effects of the retained table: the
        // engine's callbacks turn the vector of camera space into one of the world before
        // the effect's matrix, and the table keeps only the matrix. The view matrix has no
        // scale: its transpose turns a vector of the view into one of the world. The position
        // is relative to the origin of the table, and so is the translation of its entry.
        case 5u: { value = vec4f(normalize(world_normal), 1.0); }
        case 6u: { value = vec4f(world_position, 1.0); }
        case 7u: {
            let from_eye = normalize(view_position);
            let reflected = from_eye - 2.0 * dot(view_normal, from_eye) * view_normal;
            let v = draw_view();
            value = vec4f(transpose(mat3x3f(v[0].xyz, v[1].xyz, v[2].xyz)) * reflected, 1.0);
        }
        // A coordinate set with two parts: Direct3D puts 1 into the third part, so that the
        // third row of a texture transform moves the coordinate.
        default: { value = vec4f(sets[how.y & 3u], 1.0, 0.0); }
    }
    if how.z != 0u {
        let entry = draws[holder].stages[place].slots.z;
        if entry != 0u {
            value = effect_entries[entry - 1u] * value;
        } else {
            value = draws[holder].texture_transforms[place] * value;
        }
    }
    return value;
}

// A bone of a skinned draw: of the table's palette for a retained draw, else of the frame's.
fn skin_bone(index: u32) -> mat4x4f {
    if from_scene() {
        return retained_palette[index];
    }
    return palette[index];
}

// The vertex's tangent (W767) for a PBR draw with a normal map; zero for another draw.
fn vertex_tangent(tangent: vec4f) -> vec4f {
    let maps = PBR_BIT | PER_PIXEL_BIT;
    let pbr_shade = !FIXED || (FIXED_SHADE & PBR_BIT) != 0u;
    if !pbr_shade || (draw_counts_w() & maps) != maps || (draws[record].pbr.z & PBR_NORMAL) == 0u {
        return vec4f(0.0);
    }
    return tangent;
}

@vertex
fn vs(in: VertexIn) -> StageOut {
    record = in.record.x;
    // The tangent turns with the normal in each blend below. It is zero for most draws: a
    // draw with no tangents skips the turns.
    let local_tangent = vertex_tangent(in.tangent);
    let has_tangent = local_tangent.w != 0.0;
    var world_tangent = vec3f(0.0);
    var local = vec4f(in.position, 1.0);
    if (draw_counts_w() & SKY_DOME_BIT) != 0u {
        local = vec4f(extension_sky_position(in.position), 1.0);
    }
    var world_position: vec4f;
    var world_normal: vec3f;
    let weights = draws[record].flags.w;
    if weights == 0u {
        var world0 = draws[record].world[0];
        if (draws[record].light_range.w & INSTANCE_WORLD_BIT) != 0u {
            world0 = mat4x4f(in.instance0, in.instance1, in.instance2, in.instance3);
        }
        world_position = world0 * local;
        world_normal = (world0 * vec4f(in.normal, 0.0)).xyz;
        world_tangent = (world0 * vec4f(local_tangent.xyz, 0.0)).xyz;
    } else if weights == 4u && !from_scene() {
        // A skinned draw: four bones of the palette of the frame, the fourth weight 1 less
        // the sum of the three, as the vertex blend of Direct3D.
        let first = draws[record].light_range.z;
        var last = 1.0;
        world_position = vec4f(0.0);
        world_normal = vec3f(0.0);
        for (var i = 0u; i < 3u; i++) {
            let weight = in.weights[i];
            last -= weight;
            let bone = palette[first + in.bones[i]];
            world_position += weight * (bone * local);
            world_normal += weight * (bone * vec4f(in.normal, 0.0)).xyz;
            if has_tangent {
                world_tangent += weight * (bone * vec4f(local_tangent.xyz, 0.0)).xyz;
            }
        }
        let bone = palette[first + in.bones[3]];
        world_position += last * (bone * local);
        world_normal += last * (bone * vec4f(in.normal, 0.0)).xyz;
        if has_tangent {
            world_tangent += last * (bone * vec4f(local_tangent.xyz, 0.0)).xyz;
        }
    } else if weights == 5u {
        // A shape with a list: a shape that the game skins in software, or one with a vertex of
        // more than 4 influences. Each influence of the vertex with its weight, as
        // `NiSkinInstance::Deform` sums them. The first two weights of the vertex are its first
        // entry and its count. A normal takes the rotation of a bone without its scale, as
        // there. For a shape in software, the plugin's last bone has no rotation: it only gives
        // the place of the shape to the part of the weights that the sum lacks of 1.
        let first = select(draws[record].light_range.z, in.record.y, from_scene());
        let at = u32(in.weights.x);
        world_position = vec4f(0.0);
        world_normal = vec3f(0.0);
        for (var i = at; i < at + u32(in.weights.y); i++) {
            let bone = skin_bone(first + influences[i].bone);
            let weight = influences[i].weight;
            world_position += weight * (bone * local);
            let scale = length(bone[0].xyz);
            if scale > 0.0 {
                world_normal += weight * (bone * vec4f(in.normal, 0.0)).xyz / scale;
                if has_tangent {
                    world_tangent += weight * (bone * vec4f(local_tangent.xyz, 0.0)).xyz / scale;
                }
            }
        }
    } else if weights == 4u {
        // A retained skinned draw: the same blend with the bones of its instance in the
        // table's palette, from the first bone its instance carries.
        let first = in.record.y;
        var last = 1.0;
        world_position = vec4f(0.0);
        world_normal = vec3f(0.0);
        for (var i = 0u; i < 3u; i++) {
            let weight = in.weights[i];
            last -= weight;
            let bone = retained_palette[first + in.bones[i]];
            world_position += weight * (bone * local);
            world_normal += weight * (bone * vec4f(in.normal, 0.0)).xyz;
            if has_tangent {
                world_tangent += weight * (bone * vec4f(local_tangent.xyz, 0.0)).xyz;
            }
        }
        let bone = retained_palette[first + in.bones[3]];
        world_position += last * (bone * local);
        world_normal += last * (bone * vec4f(in.normal, 0.0)).xyz;
        if has_tangent {
            world_tangent += last * (bone * vec4f(local_tangent.xyz, 0.0)).xyz;
        }
    } else {
        // The vertex blend of Direct3D: the last weight is 1 less the sum of the others.
        var last = 1.0;
        world_position = vec4f(0.0);
        world_normal = vec3f(0.0);
        for (var i = 0u; i < weights; i++) {
            let weight = in.weights[i];
            last -= weight;
            world_position += weight * (draws[record].world[i] * local);
            world_normal += weight * (draws[record].world[i] * vec4f(in.normal, 0.0)).xyz;
            if has_tangent {
                world_tangent += weight * (draws[record].world[i] * vec4f(local_tangent.xyz, 0.0)).xyz;
            }
        }
        world_position += last * (draws[record].world[weights] * local);
        world_normal += last * (draws[record].world[weights] * vec4f(in.normal, 0.0)).xyz;
        if has_tangent {
            world_tangent += last * (draws[record].world[weights] * vec4f(local_tangent.xyz, 0.0)).xyz;
        }
    }
    let view_position = draw_view() * vec4f(world_position.xyz, 1.0);

    var out: VertexOut;
    out.record = in.record.x;
    out.clip = draw_projection() * view_position;
    // Direct3D 8 has the centre of a pixel at a whole number: the picture is half a pixel to
    // the right and down from where newer APIs put it.
    out.clip = vec4f(out.clip.xy + draw_pixel().xy * out.clip.w, out.clip.zw);
    let uvs = array<vec2f, 4>(in.uv0, in.uv1, in.uv2, in.uv3);
    let view_normal = normalize((draw_view() * vec4f(world_normal, 0.0)).xyz + vec3f(0.0, 0.0, 1e-20));
    out.coordinate0 = stage_coordinate(0u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate1 = stage_coordinate(1u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate2 = stage_coordinate(2u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate3 = stage_coordinate(3u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate4 = stage_coordinate(4u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate5 = stage_coordinate(5u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate6 = stage_coordinate(6u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);
    out.coordinate7 = stage_coordinate(7u, uvs, view_position.xyz, view_normal, world_position.xyz, world_normal);

    var vertex_color = vec4f(1.0);
    if draws[record].flags.z != 0u {
        vertex_color = in.color.bgra;
    }
    out.world_position = world_position.xyz;
    out.world_normal = world_normal;
    out.vertex_color = vertex_color;
    out.world_normal_flat = world_normal;
    out.world_tangent = vec4f(world_tangent, local_tangent.w);
    if (draw_counts_w() & SOFT_BIT) != 0u {
        // The values of the fade, the same for each vertex of the draw. A particle has no tangent,
        // and a read of the record in each pixel would cost more than the fade.
        let values = draws[record].land;
        out.world_tangent = vec4f(bitcast<vec3f>(values.xyz), f32(values.w));
    }
    if (draw_counts_w() & (CLOUDS_HOOK_BIT | SKY_BITS)) != 0u {
        // For the sky (the dome, the moon's shadow, the clouds with the extension's colour): the
        // direction from the camera, in the space of the world.
        let v = draw_view();
        out.world_position = transpose(mat3x3f(v[0].xyz, v[1].xyz, v[2].xyz)) * view_position.xyz;
    }
    if (draw_counts_w() & SKY_DOME_BIT) != 0u {
        // The dome is behind all other things: just in front of the far plane (0 when the
        // depth is reversed).
        out.clip.z = select(0.999999, 0.000001, DEPTH_REVERSED) * out.clip.w;
    }
    // With PER_PIXEL_BIT the extension makes the light for each pixel, and this stage makes none.
    // A draw that the extension only finishes (SHADED_BIT alone: its fog, its shadow) keeps the
    // light of this stage.
    if draw_lit() == 0u || (draw_counts_w() & PER_PIXEL_BIT) != 0u {
        out.color = vertex_color;
    } else {
        var diffuse = draws[record].material_diffuse;
        if draws[record].more.x == 1u {
            diffuse = vertex_color;
        }
        var emissive = draws[record].material_emissive.rgb;
        if draws[record].more.y == 1u {
            emissive = vertex_color.rgb;
        }
        var ambient = draws[record].material_ambient.rgb;
        if draws[record].counts.z == 1u {
            ambient = vertex_color.rgb;
        }
        // A lit draw without normals: the fixed function takes a zero normal, so the lights
        // give it their ambient light and no diffuse light.
        var normal = vec3f(0.0);
        if draw_normal() != 0u {
            normal = unit_or_zero(world_normal);
        }
        var sum = emissive + ambient * draw_scene_ambient().rgb;
        for (var i = 0u; i < draws[record].light_range.y; i++) {
            let light = light_of(i);
            var direction: vec3f;
            var strength = 1.0;
            if light.position.w == 3.0 {
                direction = -unit_or_zero(light.direction.xyz);
            } else {
                let to_light = light.position.xyz - world_position.xyz;
                let distance = length(to_light);
                direction = to_light / max(distance, 0.0001);
                if distance > light.direction.w {
                    strength = 0.0;
                } else {
                    let a = light.attenuation;
                    strength = 1.0 / max(a.x + a.y * distance + a.z * distance * distance, 0.0001);
                }
                // The cone of a spot light (`spot_cone` of spot.rs).
                strength *= spot_cone(light, direction);
            }
            sum += strength * (ambient * light.ambient.rgb + diffuse.rgb * light.diffuse.rgb * max(dot(normal, direction), 0.0));
        }
        out.color = vec4f(clamp(sum, vec3f(0.0), vec3f(1.0)), diffuse.a);
    }
    // A draw lit for each pixel with no lights (NO_LIGHTS_BIT) that is not flat-shaded: its
    // light has no part that changes over a triangle, so the extension makes its colour here
    // (`extension_no_lights_shade`), and the fragment stage takes it. Both bits are facts of
    // the stage key. A flat-shaded one is lit in the fragment stage.
    if (draw_counts_w() & NO_LIGHTS_BIT) != 0u && !draw_flat() {
        out.color = extension_no_lights_shade(vertex_color, out.color);
    }

    out.color_flat = out.color;
    // The fog of the game is table fog: linear on the depth, for each pixel. The fragment
    // shader makes the fog from this depth, so that a large triangle is right.
    out.fog = abs(view_position.z);
    if draw_fog().w != 0.0 {
        out.fog = length(view_position.xyz);
    }
    return stage_out(out);
}

// An argument of a stage: D3DTA_*.
fn argument(code: u32, diffuse: vec4f, current: vec4f, texel: vec4f) -> vec4f {
    var value: vec4f;
    switch code & 15u {
        case 0u: { value = diffuse; }
        case 1u: { value = current; }
        case 2u: { value = texel; }
        case 3u: { value = draws[record].texture_factor; }
        default: { value = vec4f(1.0); }
    }
    if (code & 16u) != 0u {
        value = vec4f(1.0) - value;
    }
    if (code & 32u) != 0u {
        value = value.aaaa;
    }
    return value;
}

// An operation of a stage: D3DTOP_*.
fn operation(op: u32, a1: vec4f, a2: vec4f, a0: vec4f, diffuse: vec4f, current: vec4f, texel: vec4f) -> vec4f {
    switch op {
        case 2u: { return a1; }
        case 3u: { return a2; }
        case 4u: { return a1 * a2; }
        case 5u: { return a1 * a2 * 2.0; }
        case 6u: { return a1 * a2 * 4.0; }
        case 7u: { return a1 + a2; }
        case 8u: { return a1 + a2 - 0.5; }
        case 9u: { return (a1 + a2 - 0.5) * 2.0; }
        case 10u: { return a1 - a2; }
        case 11u: { return a1 + a2 - a1 * a2; }
        case 12u: { return mix(a2, a1, diffuse.a); }
        case 13u: { return mix(a2, a1, texel.a); }
        case 14u: { return mix(a2, a1, draws[record].texture_factor.a); }
        case 16u: { return mix(a2, a1, current.a); }
        // A bump stage gives what the stage before it gave.
        case 22u, 23u: { return current; }
        case 24u: {
            let d = dot(a1.rgb - 0.5, a2.rgb - 0.5) * 4.0;
            return vec4f(d);
        }
        case 25u: { return a0 + a1 * a2; }
        case 26u: { return mix(a2, a1, a0); }
        default: { return a1; }
    }
}

fn compare(function: u32, value: f32, reference: f32) -> bool {
    switch function {
        case 1u: { return false; }
        case 2u: { return value < reference; }
        case 3u: { return value == reference; }
        case 4u: { return value <= reference; }
        case 5u: { return value > reference; }
        case 6u: { return value != reference; }
        case 7u: { return value >= reference; }
        default: { return true; }
    }
}

// The two parts of a texture coordinate that the texture read uses. A projected coordinate
// is divided by the last part that its texture transform gives.
fn final_coordinate(index: u32, value: vec4f) -> vec2f {
    let how = draws[stage_record(index)].stages[stage_place(index)].coordinate;
    var divisor = 1.0;
    if how.w != 0u && how.z >= 2u {
        divisor = value[min(how.z, 4u) - 1u];
    }
    return value.xy / divisor;
}

// The first texture of the draw with its sampler, at level 0: for `extension_clouds_color`,
// which may read it in a branch and at moved coordinates.
fn cloud_texture(uv: vec2f) -> vec4f {
    return first_map_level(uv, 0.0);
}

// The first texture of the draw with its sampler, at the level of the first stage's own read:
// for `extension_particle_color`, which may read it in a branch and at moved coordinates.
fn particle_texture(uv: vec2f) -> vec4f {
    return first_map_grad(uv, first_stage_dx, first_stage_dy);
}

// The draw takes the PBR light (W755): stage 0 has PBR maps (PBR_BIT) and the extension lights
// the draw for each pixel (PER_PIXEL_BIT). The PBR reads below are for such a draw only; each one reads with
// stage 0's sampler at the level of stage 0's own read, so the extension may call them in a branch.
fn draw_pbr() -> bool {
    let bits = PBR_BIT | PER_PIXEL_BIT;
    return (draw_counts_w() & bits) == bits;
}
// A map of the draw's PBR maps at stage 0's coordinate.
fn pbr_map(slot: u32) -> vec4f {
    return slot_map_grad(slot, first_stage_uv, first_stage_dx, first_stage_dy);
}
// The base texel of a PBR draw: the texel that stage 0 reads.
fn pbr_base() -> vec4f {
    return pbr_map(draws[record].stages[0].slots.x);
}
// The texel of the spec map of a PBR draw: r the metal part, g the roughness before its square,
// b the ambient occlusion, a 1 - the subsurface part, for a map of each layout.
fn pbr_spec() -> vec4f {
    return pbr_layout(pbr_map(draws[record].pbr.y), draws[record].pbr.z);
}
// The maps of a PBR draw are of a set with a smoothness, made for zesterer's shaders.
fn pbr_smoothness() -> bool {
    return (draws[record].pbr.z & PBR_SMOOTHNESS) != 0u;
}
// PBR LAYOUT BEGIN
// A texel of a spec map in the layout of `pbr_spec`. `how`: the flags of the draw (`pbr.z`).
// The sets with a smoothness are made for a highlight whose GGX alpha goes from 0.9 (green 0) to
// 0.025 (green 1) in a straight line. The light squares the roughness to get alpha, so the root
// gives the highlight that width.
fn pbr_layout(texel: vec4f, how: u32) -> vec4f {
    if (how & PBR_SMOOTHNESS) != 0u {
        return vec4f(texel.r, sqrt(mix(0.9, 0.025, texel.g)), 1.0, texel.a);
    }
    return texel;
}
// PBR LAYOUT END
// The normal of a PBR draw at the pixel: `normal` (of length 1, in the space of the world
// position) turned by the normal map. The frame of the map comes from the tangents of the
// vertices (W767) when the geometry has them and stage 0 reads coordinate set 0 as it is: the
// tangents follow that set. Else it comes from the gradients of the world position and of stage
// 0's coordinate. A draw without a normal map, or a pixel whose gradients give no frame, keeps
// `normal`.
fn pbr_normal(normal: vec3f) -> vec3f {
    let pbr = draws[record].pbr;
    if (pbr.z & PBR_NORMAL) == 0u {
        return normal;
    }
    let turned = pbr_map(pbr.x).xyz * 2.0 - 1.0;
    let how = draws[record].stages[0].coordinate;
    let set_zero = how.x == 0u && (how.y & 3u) == 0u && how.z == 0u;
    if set_zero && has_tangent_frame(normal, pixel_tangent) {
        return tangent_frame_normal(turned, normal, pixel_tangent);
    }
    return gradient_frame_normal(turned, normal, world_dx, world_dy, first_stage_dx, first_stage_dy);
}

// NORMAL FRAMES BEGIN
// The two frames of a normal map (W767). `turned` is the texel of the map in [-1, 1], with x
// along u, y along v and z along the normal; `normal` has a length of 1. The tests of
// `tangents.rs` draw these functions as they are.

// A tangent gives a frame when it keeps a part at a right angle to the normal.
fn has_tangent_frame(normal: vec3f, tangent: vec4f) -> bool {
    let along = tangent.xyz - normal * dot(normal, tangent.xyz);
    return dot(along, along) > 1e-12;
}

// The frame of the vertices' tangents: the tangent made at a right angle to the normal of the
// pixel, and the bitangent from the sign in `tangent.w`, the direction in which v grows as in
// the frame of the gradients.
fn tangent_frame_normal(turned: vec3f, normal: vec3f, tangent: vec4f) -> vec3f {
    let t = normalize(tangent.xyz - normal * dot(normal, tangent.xyz));
    let bitangent = cross(normal, t) * select(-1.0, 1.0, tangent.w >= 0.0);
    let turned_normal = t * turned.x + bitangent * turned.y + normal * turned.z;
    let length_now = length(turned_normal);
    if length_now <= 1e-6 {
        return normal;
    }
    return turned_normal / length_now;
}

// The frame of the gradients on the screen: of the position (`position_dx`, `position_dy`) and
// of the coordinate (`uv_dx`, `uv_dy`). It is constant in each 2 x 2 block of pixels. The two
// directions on the surface in which u and v grow, the longer of length 1; zeros where the
// gradients give none. The sums have the sign of `turn`: below 0 for a face that the camera sees
// in a right-handed space, as the world of the game is (the sign of MGE XES, `pbrTangentFrame`).
fn gradient_frame(normal: vec3f, position_dx: vec3f, position_dy: vec3f, uv_dx: vec2f, uv_dy: vec2f) -> mat2x3f {
    let across_y = cross(position_dy, normal);
    let across_x = cross(normal, position_dx);
    let u_way = across_y * uv_dx.x + across_x * uv_dy.x;
    let v_way = across_y * uv_dx.y + across_x * uv_dy.y;
    let longest = max(dot(u_way, u_way), dot(v_way, v_way));
    if longest <= 1e-30 {
        return mat2x3f();
    }
    let turn = dot(position_dx, across_y);
    let scale = select(1.0, -1.0, turn < 0.0) * inverseSqrt(longest);
    return mat2x3f(u_way * scale, v_way * scale);
}

fn gradient_frame_normal(turned: vec3f, normal: vec3f, position_dx: vec3f, position_dy: vec3f, uv_dx: vec2f, uv_dy: vec2f) -> vec3f {
    let turned_normal = gradient_frame(normal, position_dx, position_dy, uv_dx, uv_dy) * turned.xy + normal * turned.z;
    let length_now = length(turned_normal);
    if length_now <= 1e-6 {
        return normal;
    }
    return turned_normal / length_now;
}
// NORMAL FRAMES END

// SKY MAP READ BEGIN: the GPU test of `sky_read.rs` takes the text between the marks.
// The read of stage 0 for a BILERP map of the sky with W632's `sky_map_filter` (AREA_READ_BIT of
// `counts.w`; `sky_read::SkyMapFilter`). The engine reads level 0 of such a map: sharp, but a large
// map drawn small changes at each sub-pixel move. The area read is the mean of an n x n grid of reads
// across the pixel's footprint, from a level still sharper than the pixel. `dx` and `dy` are the
// gradients of the coordinate; `normal` is the stage's own read, which a footprint of at most one
// texel of level 0 (a magnified map, as the sun's glare) keeps.
fn sky_map_read(uv: vec2f, dx: vec2f, dy: vec2f, normal: vec4f) -> vec4f {
    let size = first_map_size();
    // The footprint: the longer side of the pixel, in texels of level 0.
    let f = max(length(dx * size), length(dy * size));
    if f <= 1.0 {
        return normal;
    }
    // The level s: the footprint is at most 4 of its texels while the map has the levels.
    let s = clamp(ceil(log2(f / 4.0)), 0.0, f32(first_map_levels() - 1u));
    let n = clamp(u32(ceil(f / exp2(s))), 2u, 8u);
    // The box of the grid covers one pixel.
    var sum = vec4f(0.0);
    for (var j = 0u; j < n; j++) {
        let y = (f32(j) + 0.5) / f32(n) - 0.5;
        for (var i = 0u; i < n; i++) {
            let x = (f32(i) + 0.5) / f32(n) - 0.5;
            sum += first_map_level(uv + x * dx + y * dy, s);
        }
    }
    return sum / f32(n * n);
}
// SKY MAP READ END

// LAND READ BEGIN: the GPU test of `land_grid.rs` takes the text between the marks.
// The land grid of W811 (`land_grid.rs`): the origin of its 48 x 48 squares of 512 units, 1 when
// the blend is in linear light, then the frame slot of each square's texture, row by row from the
// origin. Slot 0 is "no land".
struct LandGrid {
    origin: vec2i,
    linear: u32,
    unused: u32,
    slots: array<u32, 2304>,
}
@group(0) @binding(15) var<storage, read> land_grid: LandGrid;

// The frame slot of the texture of `square`: 0 for no land and for a square outside the grid.
fn land_slot(square: vec2i) -> u32 {
    let at = square - land_grid.origin;
    if any(at < vec2i(0)) || any(at >= vec2i(48)) {
        return 0u;
    }
    return land_grid.slots[u32(at.y) * 48u + u32(at.x)];
}

// The texel of stage 0 of a land variant (LAND_BIT): the blend of 4 land textures (`land_blend`)
// at `uv`, the coordinate of the pixel in the shape's own square (0 to 1 on each axis). `own` is
// stage 0's own read: the sample of the own square, and of each neighbour with no land or outside
// the grid. The neighbours read with stage 0's sampler and the gradients of its coordinate, so the
// reads are valid in a branch. The neighbours with stage 0's own texture share one read of it: that
// read is not `own`, whose gradients are implicit and can give another sample at some pixels
// (W811 step 5b). Where it equals `own`, `land_blend_mix` makes no sum.
fn land_texel(uv: vec2f, own: vec4f) -> vec4f {
    let blend = land_blend(uv);
    let square = draws[record].land.xy;
    let own_slot = draws[record].stages[0].slots.x;
    var samples = array<vec4f, 4>(own, own, own, own);
    var own_texture_read = own;
    var own_texture_read_made = false;
    for (var at = 1; at < 4; at++) {
        let slot = land_slot(square + blend.squares[at]);
        if slot == 0u {
            continue;
        }
        // The shared read of the own texture is this call for its first neighbour (texture,
        // sampler, uv and gradients), so it is equal to each neighbour read that it replaces.
        if slot == own_slot && own_texture_read_made {
            samples[at] = own_texture_read;
            continue;
        }
        samples[at] = slot_map_grad(slot, uv, first_stage_dx, first_stage_dy);
        if slot == own_slot {
            own_texture_read = samples[at];
            own_texture_read_made = true;
        }
    }
    return land_blend_mix(samples, blend.weights, land_grid.linear != 0u);
}
// LAND READ END

// The texel of stage 0: its own read (`texel`), or for a BILERP map of the sky with W632's read
// (AREA_READ_BIT) `sky_map_read`. A stage pipeline without the bit drops the branch. For the land variant of a land
// shape (LAND_BIT, W811), the blend of 4 land textures (`land_texel`); a stage pipeline without
// LAND_BIT drops that branch too.
fn first_stage_texel(uv: vec2f, texel: vec4f) -> vec4f {
    if (draw_counts_w() & LAND_BIT) != 0u {
        return land_texel(uv, texel);
    }
    if (draw_counts_w() & AREA_READ_BIT) == 0u {
        return texel;
    }
    return sky_map_read(uv, first_stage_dx, first_stage_dy, texel);
}

// The particle's draw adds to the picture: its fade goes to black, not to alpha 0.
fn particle_adds() -> bool {
    return draw_adds();
}

// D3DTOP_BUMPENVMAP is 22 and D3DTOP_BUMPENVMAPLUMINANCE is 23. The move that the bump stage
// `index` gives to the coordinate of the next stage, from its texel.
fn bump_move(index: u32, texel: vec4f) -> vec2f {
    let op = stage_color(index).x;
    if index >= stage_count() || (op != 22u && op != 23u) {
        return vec2f(0.0);
    }
    let stage = draws[stage_record(index)].stages[stage_place(index)];
    return vec2f(texel.r * stage.bump.x + texel.g * stage.bump.z, texel.r * stage.bump.y + texel.g * stage.bump.w);
}

// With luminance (23), a bump stage also scales the colour of the texel of the next stage: the
// blue channel of the bump map, by the scale and the offset of the material, kept between 0
// and 1, as `bumpmapLumiStage` of MGE XE's `XE FixedFuncEmu.fx`. The running engine looks the
// same in the case seen: a DXT5 map on the water of the test level. In a format without the
// channel, the blue channel reads 1 (`d3d::gpu_pixels`), so the scale and the offset still apply.
fn bump_light(index: u32, bump_texel: vec4f, texel: vec4f) -> vec4f {
    if index >= stage_count() || stage_color(index).x != 23u {
        return texel;
    }
    let stage = draws[stage_record(index)].stages[stage_place(index)];
    let light = clamp(bump_texel.b * stage.luminance.x + stage.luminance.y, 0.0, 1.0);
    return vec4f(texel.rgb * light, texel.a);
}

// The texel of stage `index` (1 to 7) for a stage pipeline: white at and past the key's count,
// where no stage reads it, so that the compiler drops the read. The general shader keeps the
// read.
fn stage_texel(index: u32, texel: vec4f) -> vec4f {
    if FIXED && index >= FIXED_COUNT {
        return vec4f(1.0);
    }
    return texel;
}

// One texture stage: its colour and alpha operations (`color`, `alpha`: the codes of
// `stage_color` and `stage_alpha`) on its texel, the diffuse colour and the current colour; the
// result is the new current colour. Both paths of `fs` call it: the loop of the general shader
// and the written steps of a stage pipeline.
fn stage_step(color: vec4u, alpha: vec3u, texel: vec4f, diffuse: vec4f, current: vec4f) -> vec4f {
    let rgb = operation(color.x, argument(color.y, diffuse, current, texel),
        argument(color.z, diffuse, current, texel), argument(color.w, diffuse, current, texel), diffuse, current, texel);
    var a = current;
    // A bump stage (22 and 23) moves the coordinate of the next stage, and its output is the
    // current colour and alpha. The engine's table has SELECTARG1 for its alpha, and plain
    // DXVK follows the table. The per-pixel path of MGE XE keeps the shape's alpha
    // (`ffeshader.cpp`), and so does the running engine on Direct3D 8 in the cases seen: the
    // particles of the test level and the quads of a mod. Not read in a driver.
    if alpha.x != 1u && color.x != 22u && color.x != 23u {
        a = operation(alpha.x, argument(alpha.y, diffuse, current, texel),
            argument(alpha.z, diffuse, current, texel), vec4f(0.0), diffuse, current, texel);
    }
    var next = vec4f(rgb.rgb, a.a);
    // The fixed-function pipeline keeps a colour between 0 and 1. A draw with the light
    // for each pixel has no such limit.
    if (draw_counts_w() & PER_PIXEL_BIT) == 0u {
        next = clamp(next, vec4f(0.0), vec4f(1.0));
    }
    return next;
}

// The entry of every draw of the world: the colour of `fs_body` through the store
// (`mge_xe_store`, W766), after every hook of an extension or a mod. In a global tone mode
// (`MGE_XE_TONE_AT_END`, W766 commit 6) the store of the world shader keeps the values above 1 of
// the draws of the list of the design's 3.2 (`KEEPS_ABOVE_1_BITS`; `request::world_store_wgsl`).
// A blend that goes past the far plane of the game (`depth::draws_past_far`). The frame's depth
// has no distant land, so its part past the plane tests the land's own depth here.
@fragment
fn fs_past_far(stage_in: StageOut) -> @location(0) vec4f {
    if behind_far_land(vertex_out(stage_in)) {
        discard;
    }
    return mge_xe_store(fs_body(stage_in));
}

fn behind_far_land(in: VertexOut) -> bool {
    let land = scene.far_land;
    if land.w == 0.0 {
        return false;
    }
    record = in.record;
    // The distance along the view. A fog on the distance from the eye gives that one.
    var distance = in.fog;
    if draw_fog().w != 0.0 {
        let screen = (in.clip.xy * abs(scene.pixel.xy) * 2.0 - 1.0) / vec2f(scene.projection[0][0], scene.projection[1][1]);
        distance /= length(vec3f(screen, 1.0));
    }
    // Nearer than the plane the land has no part: the statics of the band before it draw there too.
    if distance <= land.z {
        return false;
    }
    let depth = textureLoad(far_land_depth, vec2i(in.clip.xy), 0);
    let empty = select(depth >= 1.0, depth <= 0.0, land.w == 2.0);
    return !empty && land.y / (depth - land.x) < distance;
}

@fragment
fn fs(stage_in: StageOut) -> @location(0) vec4f {
    return mge_xe_store(fs_body(stage_in));
}

// The entries of the draws into the scene picture whose alpha holds the glow (`glow.rs`).
@fragment
fn fs_solid(stage_in: StageOut) -> @location(0) vec4f {
    glow_store = GLOW_SOLID;
    return mge_xe_store(with_glow(fs_body(stage_in)));
}

@fragment
fn fs_adds(stage_in: StageOut) -> @location(0) vec4f {
    glow_store = GLOW_ADDS;
    return mge_xe_store(with_glow(fs_body(stage_in)));
}

@fragment
fn fs_adds_past_far(stage_in: StageOut) -> @location(0) vec4f {
    if behind_far_land(vertex_out(stage_in)) {
        discard;
    }
    glow_store = GLOW_ADDS;
    return mge_xe_store(with_glow(fs_body(stage_in)));
}

@fragment
fn fs_adds_by_alpha(stage_in: StageOut) -> @location(0) vec4f {
    glow_store = GLOW_ADDS_BY_ALPHA;
    return mge_xe_store(with_glow(fs_body(stage_in)));
}

@fragment
fn fs_adds_by_alpha_past_far(stage_in: StageOut) -> @location(0) vec4f {
    if behind_far_land(vertex_out(stage_in)) {
        discard;
    }
    glow_store = GLOW_ADDS_BY_ALPHA;
    return mge_xe_store(with_glow(fs_body(stage_in)));
}

fn brightest(colour: vec3f) -> f32 {
    return max(colour.r, max(colour.g, colour.b));
}

// The colour of a pixel with the glow as its alpha: 1 less the part of the colour that is light of
// the draw for a solid draw, the brightness of what it adds for a draw that adds.
fn with_glow(colour: vec4f) -> vec4f {
    let stored = mge_xe_store(colour);
    if glow_store == GLOW_SOLID {
        return vec4f(stored.rgb, 1.0 - clamp(own_light / max(brightest(stored.rgb), 1e-3), 0.0, 1.0));
    }
    var added = stored.rgb;
    if glow_store == GLOW_ADDS_BY_ALPHA {
        added *= stored.a;
    }
    if (draw_light_range_w() & WEATHER_DRAW_BIT) != 0u {
        return vec4f(added, 0.0);
    }
    return vec4f(added, clamp(brightest(added), 0.0, 1.0));
}

// The alpha after the texture stages, from the alpha of the diffuse colour: no stage takes its
// alpha from a colour.
fn alpha_of_stages(diffuse_alpha: f32, texels: array<vec4f, 8>) -> f32 {
    return stages_of(vec4f(1.0, 1.0, 1.0, diffuse_alpha), texels).a;
}

// The input of a pixel: a flat-shaded draw has the colour and the normal of its first vertex.
fn pixel_in(stage_in: StageOut) -> VertexOut {
    var inp = vertex_out(stage_in);
    record = inp.record;
    if draw_flat() {
        inp.color = inp.color_flat;
        inp.world_normal = inp.world_normal_flat;
    }
    return inp;
}

// The texels of the draw's stages.
fn stage_texels(inp: VertexOut) -> array<vec4f, 8> {
    // A texture read must not be in a branch, so each stage reads its texture first. The
    // gradients of the first stage's coordinate are made here for the same reason.
    first_stage_dx = dpdx(final_coordinate(0u, inp.coordinate0));
    first_stage_dy = dpdy(final_coordinate(0u, inp.coordinate0));
    if !FIXED || (FIXED_SHADE & PBR_BIT) != 0u {
        first_stage_uv = final_coordinate(0u, inp.coordinate0);
        world_dx = dpdx(inp.world_position);
        world_dy = dpdy(inp.world_position);
        if (draw_counts_w() & SOFT_BIT) == 0u {
            pixel_tangent = inp.world_tangent;
        }
    }
    var texels: array<vec4f, 8>;
    // A bump stage moves the coordinate of the stage after it.
    texels[0] = first_stage_texel(final_coordinate(0u, inp.coordinate0), stage_read_0(final_coordinate(0u, inp.coordinate0)));
    texels[1] = stage_texel(1u, bump_light(0u, texels[0], stage_read_1(final_coordinate(1u, inp.coordinate1) + bump_move(0u, texels[0]))));
    texels[2] = stage_texel(2u, bump_light(1u, texels[1], stage_read_2(final_coordinate(2u, inp.coordinate2) + bump_move(1u, texels[1]))));
    texels[3] = stage_texel(3u, bump_light(2u, texels[2], stage_read_3(final_coordinate(3u, inp.coordinate3) + bump_move(2u, texels[2]))));
    texels[4] = stage_texel(4u, bump_light(3u, texels[3], stage_read_4(final_coordinate(4u, inp.coordinate4) + bump_move(3u, texels[3]))));
    texels[5] = stage_texel(5u, bump_light(4u, texels[4], stage_read_5(final_coordinate(5u, inp.coordinate5) + bump_move(4u, texels[4]))));
    // Stages 6 and 7 are the first two of the overflow record. A draw without one reads its own
    // stage 0 there, and no stage uses that texel.
    texels[6] = stage_texel(6u, bump_light(5u, texels[5], stage_read_6(final_coordinate(6u, inp.coordinate6) + bump_move(5u, texels[5]))));
    texels[7] = stage_texel(7u, bump_light(6u, texels[6], stage_read_7(final_coordinate(7u, inp.coordinate7) + bump_move(6u, texels[6]))));
    return texels;
}

// The alpha test of a draw, on the alpha before the light: the test passes, or it is not known yet.
// The light of the extension changes the colour only (MGE_XE_SHADE_KEEPS_ALPHA), so a pixel that
// the test throws away needs no light and no shadow.
fn passes_early_alpha_test(inp: VertexOut, texels: array<vec4f, 8>) -> bool {
    if draw_alpha_test() == 0u || !alpha_known_early() {
        return true;
    }
    var alpha = inp.color.a;
    if (draw_counts_w() & SHADED_BIT) != 0u {
        alpha = extension_shade_alpha(inp);
    }
    return compare(draw_alpha_test(), floor(alpha_of_stages(alpha, texels) * 255.0 + 0.5), f32(draws[record].more.w));
}

// Whether the alpha of the draw is known before its light. A particle, the clouds and the sky
// take their alpha from the extension.
fn alpha_known_early() -> bool {
    if (draw_counts_w() & (PARTICLE_HOOK_BIT | CLOUDS_HOOK_BIT | SKY_BITS)) != 0u {
        return false;
    }
    return (draw_counts_w() & SHADED_BIT) == 0u || MGE_XE_SHADE_KEEPS_ALPHA;
}

// The depth pass before the main view (`table_order::DepthRole`): a solid draw writes its depth.
@fragment
fn fs_depth_solid() {}

// The depth pass: a draw with an alpha test writes the depth of the pixels that `fs` keeps. A pixel
// that this stage cannot judge writes none: the main view then draws it as without the pass.
@fragment
fn fs_depth_tested(stage_in: StageOut) {
    if !shows_before_light(pixel_in(stage_in)) {
        discard;
    }
}

// The pixel passes the alpha test and the clip plane of its draw, as far as this is known before the
// light.
fn shows_before_light(inp: VertexOut) -> bool {
    let texels = stage_texels(inp);
    return alpha_known_early() && passes_early_alpha_test(inp, texels) && !behind_clip_plane(inp);
}

// The normals of the world for the post chain (`normal_pass.rs`): the normal of the model, 0 without
// one, and the distance along the view axis.
fn normal_and_distance(inp: VertexOut) -> vec4f {
    let size = length(inp.world_normal);
    return vec4f(select(vec3f(0.0), inp.world_normal / max(size, 1e-20), size > 1e-6), 1.0 / inp.clip.w);
}

@fragment
fn fs_normal_solid(stage_in: StageOut) -> @location(0) vec4f {
    let inp = pixel_in(stage_in);
    if behind_clip_plane(inp) {
        discard;
    }
    return normal_and_distance(inp);
}

@fragment
fn fs_normal_tested(stage_in: StageOut) -> @location(0) vec4f {
    let inp = pixel_in(stage_in);
    if !shows_before_light(inp) {
        discard;
    }
    return normal_and_distance(inp);
}

// The pixel is behind the clip plane of its draw. A sky draw has a direction in `world_position`,
// and is above the water in any case.
fn behind_clip_plane(inp: VertexOut) -> bool {
    let clip_plane = draw_clip_plane();
    return (draw_counts_w() & SKY_BITS) == 0u && draw_has_plane(clip_plane) && dot(inp.world_position, clip_plane.xyz) + clip_plane.w < 0.0;
}

// SOFT PARTICLE BEGIN
// How much of a particle's pixel stays: 0 where the particle touches the solid surface behind it, 1
// from the distance `reach` on. `depth` is that of the surface, `terms` are the depth terms of the
// projection, and `own` is the distance of the particle along the view.
fn soft_part(depth: f32, terms: vec2f, own: f32, reach: f32) -> f32 {
    if depth_empty(depth) {
        return 1.0;
    }
    let room = (view_distance(depth, terms) - own) / max(reach, 1e-3);
    // Nearer than the particle: an edge pixel of a solid thing in front of it, whose nearest sample
    // is not the one that shows the particle.
    if room < -0.1 {
        return 1.0;
    }
    return smoothstep(0.0, 1.0, room);
}

// The colour of a particle of which `part` stays: `fade` is the value of `Fade` in
// `soft_particles.rs` for the blend of the draw.
fn soft_color(color: vec4f, part: f32, fade: i32) -> vec4f {
    switch fade {
        case 1: { return vec4f(color.rgb, color.a * part); }
        case 2: { return color * part; }
        case 3: { return mix(vec4f(1.0), color, part); }
        default: { return color; }
    }
}
// SOFT PARTICLE END

// The colour of a pixel of a soft particle (SOFT_BIT). The first coordinate of its quad goes from 0 to
// 1 along the screen, and the quad faces the camera: the width of a pixel in the world for its step
// in that coordinate is the size of the particle. It takes one derivative of one number: with the
// four of `first_stage_dx` and `first_stage_dy` the fade cost six times as much. The values of the draw (`record_words` in `soft_particles.rs`) come from
// the vertices, in the place of the tangent: steam near the camera covers each pixel many times.
fn soft_particle(inp: VertexOut, color: vec4f) -> vec4f {
    let values = inp.world_tangent;
    let own = 1.0 / inp.clip.w;
    let reach = values.z * own / max(abs(dpdx(inp.coordinate0.x)), 1e-9);
    let depth = textureLoad(soft_depth, vec2i(inp.clip.xy), 0);
    let part = soft_part(depth, values.xy, own, reach);
    return soft_color(color, part, i32(round(values.w)));
}

// The colour after the texture stages of the draw, from the diffuse colour.
fn stages_of(diffuse: vec4f, texels: array<vec4f, 8>) -> vec4f {
    var read = texels;
    var current = diffuse;
    if FIXED {
        // A stage pipeline: one step for each stage of its key, with the key's codes (W530 step 2).
        // The general shader keeps its loop: written steps there were slower (W279).
        if FIXED_COUNT > 0u { current = stage_step(stage_color(0u), stage_alpha(0u), read[0], diffuse, current); }
        if FIXED_COUNT > 1u { current = stage_step(stage_color(1u), stage_alpha(1u), read[1], diffuse, current); }
        if FIXED_COUNT > 2u { current = stage_step(stage_color(2u), stage_alpha(2u), read[2], diffuse, current); }
        if FIXED_COUNT > 3u { current = stage_step(stage_color(3u), stage_alpha(3u), read[3], diffuse, current); }
        if FIXED_COUNT > 4u { current = stage_step(stage_color(4u), stage_alpha(4u), read[4], diffuse, current); }
        if FIXED_COUNT > 5u { current = stage_step(stage_color(5u), stage_alpha(5u), read[5], diffuse, current); }
        if FIXED_COUNT > 6u { current = stage_step(stage_color(6u), stage_alpha(6u), read[6], diffuse, current); }
        if FIXED_COUNT > 7u { current = stage_step(stage_color(7u), stage_alpha(7u), read[7], diffuse, current); }
    } else {
        for (var i = 0u; i < stage_count(); i++) {
            current = stage_step(stage_color(i), stage_alpha(i), read[i], diffuse, current);
        }
    }
    return current;
}

fn fs_body(stage_in: StageOut) -> vec4f {
    let inp = pixel_in(stage_in);
    let texels = stage_texels(inp);

    if (draw_counts_w() & SKY_DOME_BIT) != 0u {
        if DEBUG_VIEW == VIEW_FOG {
            return vec4f(FOG_VIEW_SKY, 1.0);
        }
        if DEBUG_VIEW == VIEW_GLOW {
            return vec4f(0.0, 0.0, 0.0, 1.0);
        }
        return vec4f(extension_sky_color(normalize(inp.world_position), inp.clip.xy), 1.0);
    }
    if (draw_counts_w() & CLOUDS_HOOK_BIT) != 0u {
        // The clouds with the extension's colour (CLOUDS_HOOK_BIT): its colour and alpha are
        // final, as a pixel shader's on the fixed-function state; the alpha test of the draw
        // still acts on them.
        let cloud = extension_clouds_color(CloudPixel(final_coordinate(0u, inp.coordinate0), inp.vertex_color, normalize(inp.world_position), inp.clip.xy));
        if draw_alpha_test() != 0u && !compare(draw_alpha_test(), floor(cloud.a * 255.0 + 0.5), f32(draws[record].more.w)) {
            discard;
        }
        if DEBUG_VIEW == VIEW_FOG {
            return fog_view_sky(cloud.a);
        }
        if DEBUG_VIEW == VIEW_GLOW {
            return vec4f(0.0, 0.0, 0.0, cloud.a);
        }
        return cloud;
    }
    let shaded = (draw_counts_w() & SHADED_BIT) != 0u;
    if behind_clip_plane(inp) || (shaded && !passes_early_alpha_test(inp, texels)) {
        discard;
    }
    var diffuse = inp.color;
    if shaded {
        diffuse = extension_shade(inp);
    }
    if DEBUG_VIEW == VIEW_GLOW && !draw_adds() {
        diffuse = vec4f(glow_light(inp), diffuse.a);
    }
    var current = stages_of(diffuse, texels);

    if (draw_counts_w() & PARTICLE_HOOK_BIT) != 0u {
        // A particle with the extension's colour (PARTICLE_HOOK_BIT): the function takes the
        // result of the stages, and its result takes the stages' limit under their condition.
        let distance = abs((draw_view() * vec4f(inp.world_position, 1.0)).z);
        current = extension_particle_color(ParticlePixel(current, inp.vertex_color, final_coordinate(0u, inp.coordinate0), inp.clip.xy, distance));
        if stage_count() != 0u && (draw_counts_w() & PER_PIXEL_BIT) == 0u {
            current = clamp(current, vec4f(0.0), vec4f(1.0));
        }
    }
    if draw_alpha_test() != 0u && !compare(draw_alpha_test(), floor(current.a * 255.0 + 0.5), f32(draws[record].more.w)) {
        discard;
    }
    var clear = 1.0;
    let fog = draw_fog();
    if fog.z != 0.0 {
        clear = clamp((fog.y - inp.fog) / max(fog.y - fog.x, 0.0001), 0.0, 1.0);
    }
    if DEBUG_VIEW == VIEW_FOG {
        // A draw of the sky (SKY_DRAW_BIT) has the sky's colour. A draw with a stencil test
        // that can fail (STENCIL_TEST_BIT: the dark overlay of the stencil shadows) only
        // darkens what is under it: it writes nothing, so the fog of that pixel stays.
        if (draw_light_range_w() & SKY_DRAW_BIT) != 0u {
            return fog_view_sky(current.a);
        }
        if (draw_light_range_w() & STENCIL_TEST_BIT) != 0u {
            discard;
        }
        return fog_view(clear, current.a);
    }
    if DEBUG_VIEW == VIEW_GLOW {
        // The fog takes the glow away and adds nothing. A draw with no glow writes black with its
        // own alpha, so it covers what glows behind it, as in the picture.
        if (draw_light_range_w() & STENCIL_TEST_BIT) != 0u {
            discard;
        }
        // The meshes of the rain and the snow are emissive, but they are no light.
        if (draw_light_range_w() & WEATHER_DRAW_BIT) != 0u {
            current = vec4f(0.0, 0.0, 0.0, current.a);
        }
        let glow = vec4f(current.rgb * clear, current.a);
        if (draw_counts_w() & SOFT_BIT) != 0u {
            return soft_particle(inp, glow);
        }
        return glow;
    }
    if glow_store == GLOW_SOLID && (stage_count() > 1u || any(glow_light(inp) > vec3f(0.0))) {
        own_light = brightest(stages_of(vec4f(glow_light(inp), diffuse.a), texels).rgb) * clear;
    }
    if (draw_counts_w() & SOFT_BIT) != 0u {
        var color = vec4f(fogged(current.rgb, clear), current.a);
        if shaded {
            color = extension_finish(current.rgb, current.a, clear);
        }
        return soft_particle(inp, color);
    }
    if shaded {
        return extension_finish(current.rgb, current.a, clear);
    }
    if (draw_counts_w() & MOON_SHADOW_BIT) != 0u {
        return vec4f(extension_sky_color(normalize(inp.world_position), inp.clip.xy), current.a);
    }
    return vec4f(fogged(current.rgb, clear), current.a);
}

// The cast of a table draw into a cascade of the extension's sun shadow map (W437,
// `retained::cast`). The value is that of the extension's own casters: the depth from the sun,
// at least 0, times the scale in `scene.pixel.z`. The scene slot of the cast has the cascade's
// matrix as its view and the identity as its projection.

// The least alpha of a cast pixel of a draw that blends with no alpha test: the extension's own
// casters keep a texel from 180 / 255 (`XE Shadowmap.wgsl` of MGE XE).
const CAST_ALPHA_LEAST: f32 = 180.0 / 255.0;

// The fragments write the depth of `clip` (`@builtin(position)`), the value of the depth test: the
// cast has no depth bias. With an interpolated copy, two coplanar casters could pass the test
// with values that differ in their last bits, and the texel would depend on the order of the
// draws (W866 4.0).
struct CastOut {
    @builtin(position) clip: vec4f,
    // The coordinate of the first stage, and the divisor of a projected one (`divided` is 1).
    @location(1) coordinate: vec3f,
    // The alpha of the diffuse colour, as `vs` gives it to the stages.
    @location(2) diffuse_alpha: f32,
    @location(3) @interpolate(flat) record: u32,
    // How a pixel gets its alpha: CAST_ALPHA_*.
    @location(4) @interpolate(flat) alpha_kind: u32,
    // The function of the alpha test (0: none) and its reference.
    @location(5) @interpolate(flat) alpha_test: vec2u,
    // The texture and the sampler of the first stage.
    @location(6) @interpolate(flat) slots: vec2u,
    @location(7) @interpolate(flat) divided: u32,
}

// The alpha of a cast pixel: the result of the whole first stage, the texel's alpha, or the
// texel's alpha times the diffuse colour's.
const CAST_ALPHA_STAGE: u32 = 0u;
const CAST_ALPHA_TEXEL: u32 = 1u;
const CAST_ALPHA_PRODUCT: u32 = 2u;

// The shortest way to the alpha of the first stage of the draw in `record`: `stage_step` gives
// the same value. The codes are D3DTOP_* and D3DTA_*, as in `operation` and `argument`.
fn cast_alpha_kind() -> u32 {
    if stage_count() == 0u {
        return CAST_ALPHA_STAGE;
    }
    let color = stage_color(0u).x;
    if color == 22u || color == 23u {
        // A bump stage gives the alpha of the stage before it.
        return CAST_ALPHA_STAGE;
    }
    let alpha = stage_alpha(0u);
    let texel_first = alpha.y == 2u;
    let texel_second = alpha.z == 2u;
    if (alpha.x == 2u && texel_first) || (alpha.x == 3u && texel_second) {
        return CAST_ALPHA_TEXEL;
    }
    // The current colour of the first stage (code 1) is the diffuse one (code 0).
    if alpha.x == 4u && ((texel_first && alpha.z <= 1u) || (texel_second && alpha.y <= 1u)) {
        return CAST_ALPHA_PRODUCT;
    }
    return CAST_ALPHA_STAGE;
}

// The place of a vertex in the space of the table, as `vs` makes it for a table draw: the
// instance's world, the table's palette for a skinned draw, the list of influences, or the
// vertex blend. Keep it in step with `vs`.
fn cast_world_position(in: VertexIn) -> vec4f {
    let local = vec4f(in.position, 1.0);
    let weights = draws[record].flags.w;
    if weights == 0u {
        var world0 = draws[record].world[0];
        if (draws[record].light_range.w & INSTANCE_WORLD_BIT) != 0u {
            world0 = mat4x4f(in.instance0, in.instance1, in.instance2, in.instance3);
        }
        return world0 * local;
    }
    if weights == 4u {
        let first = in.record.y;
        var last = 1.0;
        var position = vec4f(0.0);
        for (var i = 0u; i < 3u; i++) {
            last -= in.weights[i];
            position += in.weights[i] * (retained_palette[first + in.bones[i]] * local);
        }
        return position + last * (retained_palette[first + in.bones[3]] * local);
    }
    if weights == 5u {
        let first = in.record.y;
        let at = u32(in.weights.x);
        var position = vec4f(0.0);
        for (var i = at; i < at + u32(in.weights.y); i++) {
            position += influences[i].weight * (retained_palette[first + influences[i].bone] * local);
        }
        return position;
    }
    var last = 1.0;
    var position = vec4f(0.0);
    for (var i = 0u; i < weights; i++) {
        last -= in.weights[i];
        position += in.weights[i] * (draws[record].world[i] * local);
    }
    return position + last * (draws[record].world[weights] * local);
}

// From the space of the table to the clip space of the view of a cast: the box of a cascade, or a
// face of a lamp. The renderer sets it for each view. A bind group cannot hold it: at each change
// of group 0, wgpu goes through the texture arrays of group 1 again (`retained/cast.rs`).
var<immediate> cast_view: mat4x4f;

@vertex
fn vs_cast(in: VertexIn) -> CastOut {
    record = in.record.x;
    let world_position = cast_world_position(in);
    let view_position = cast_view * vec4f(world_position.xyz, 1.0);
    // What is nearer to the sun than the near plane: with `TableCast::unclipped_depth` the
    // depth of each of its pixels is clamped to 0; else the extension's range reaches far
    // enough toward the sun.
    let clip = view_position;

    var out: CastOut;
    out.clip = clip;
    out.record = record;
    // Stage 0 only: an alpha-tested draw takes its alpha from its first stage. The stage's
    // coordinate needs no normal for the coordinates of the model.
    let uvs = array<vec2f, 4>(in.uv0, in.uv1, in.uv2, in.uv3);
    let coordinate = stage_coordinate(0u, uvs, view_position.xyz, vec3f(0.0, 0.0, 1.0), world_position.xyz, vec3f(0.0, 0.0, 1.0));
    out.coordinate = vec3f(coordinate.xy, 1.0);
    // A projected coordinate: the pixel divides it, as `final_coordinate` does.
    let how = draws[record].stages[0].coordinate;
    if how.w != 0u && how.z >= 2u {
        out.coordinate.z = coordinate[min(how.z, 4u) - 1u];
        out.divided = 1u;
    }
    out.alpha_kind = cast_alpha_kind();
    out.alpha_test = vec2u(draw_alpha_test(), draws[record].more.w);
    out.slots = draws[record].stages[0].slots.xy;
    // The alpha of the colour that `vs` gives the stages: the vertex colour's without light,
    // else the diffuse source's.
    var vertex_alpha = 1.0;
    if draws[record].flags.z != 0u {
        vertex_alpha = in.color.a;
    }
    out.diffuse_alpha = vertex_alpha;
    if draw_lit() != 0u && (draw_counts_w() & PER_PIXEL_BIT) == 0u && draws[record].more.x != 1u {
        out.diffuse_alpha = draws[record].material_diffuse.a;
    }
    return out;
}

// A cast with the draw's alpha test, on the result of its first stage: a pixel that fails it
// is discarded. A cast writes the depth only (a cast with no alpha test has no fragment stage).
// The crowns of trees put many layers of these pixels on a texel when the sun is low, so the
// usual pixel reads its texture and nothing else: what it needs of the record comes from
// `vs_cast`. The records of the draws are read for CAST_ALPHA_STAGE only.
@fragment
fn fs_cast_alpha(in: CastOut) {
    let uv = select(in.coordinate.xy, in.coordinate.xy / in.coordinate.z, in.divided != 0u);
    let texel = cast_map(in.slots, uv);
    var alpha = texel.a;
    if in.alpha_kind == CAST_ALPHA_PRODUCT {
        alpha = clamp(alpha * in.diffuse_alpha, 0.0, 1.0);
    } else if in.alpha_kind == CAST_ALPHA_STAGE {
        record = in.record;
        let diffuse = vec4f(1.0, 1.0, 1.0, in.diffuse_alpha);
        alpha = in.diffuse_alpha;
        if stage_count() > 0u {
            alpha = stage_step(stage_color(0u), stage_alpha(0u), texel, diffuse, diffuse).a;
        }
    }
    if in.alpha_test.x != 0u {
        if !compare(in.alpha_test.x, floor(alpha * 255.0 + 0.5), f32(in.alpha_test.y)) {
            discard;
        }
    } else if alpha < CAST_ALPHA_LEAST {
        // A draw that blends with no alpha test: the rule of the extension's own casters.
        discard;
    }
}
