//! The material of a draw, from the `MATERIAL` record of the plugin: the facts of the properties of the shape, and the derivation of the state of
//! the draw from them, as the ports of the engine's pipeline make it, where a rule names its
//! function. The helper draws a shape with the derived state (`Pass` in lib.rs).
//!
//! Each rule names the engine function it comes from (read in IDA, 2026-10-23, guess audit
//! item 4): `NiDX8TexturePass::setCTPipelineState` 0x6B41B0 and `applyStageBlendOps`
//! 0x6B56B0 (the passes and the stages), `NiDX8ConfigurableTexturePipeline::
//! initAlphaStateTemplates` 0x6B90E0 (the stage tables and the pass templates),
//! `NiDX8RenderState::ctor` 0x6B7D70 (the tables of the blend, test, stencil and cull values),
//! `updateD3DState` 0x6B82A0, `setStencilStates` 0x6B8C10 and `updateFogStates` 0x6B8A00 (the
//! render states), `NiDX8LightManager::setState` 0x6BB200 (the lighting and the material
//! sources). One rule is not the engine's: the environment map's combiner of the Morrowind
//! Code Patch, which the plugin finds in the game (`derive`). One rule is \[I\]: the short
//! path's test (`derive`).

/// The words of a record. See `material_stream` of the plugin for the layout.
pub const WORDS: usize = 91;
/// The words of a record that has the static values of its texture effects after the 91
/// (13 for each: the environment map at 91, the fog map at 104). A shorter record has none.
pub const WORDS_WITH_EFFECTS: usize = 117;
/// The words of a map in a record. The maps past the 8 at word 8 (the third decal and on, as many
/// as the texturing property has) come after [`WORDS_WITH_EFFECTS`].
const MAP_WORDS: usize = 5;
/// The `source` of a stage of the first map past the 8. The sources 8, 9 and 10 are the environment
/// map, the fog map and the stage with no texture.
const SOURCE_PAST_THE_MAPS: u32 = 11;

pub const BLEND: u32 = 1;
pub const ALPHA_TEST: u32 = 2;
pub const DEPTH_TEST: u32 = 4;
pub const DEPTH_WRITE: u32 = 8;
pub const WIREFRAME: u32 = 16;
pub const SMOOTH: u32 = 32;
pub const SPECULAR: u32 = 128;
pub const FOG: u32 = 256;
pub const STENCIL: u32 = 512;
pub const ENVIRONMENT_MAP: u32 = 1024;
pub const FOG_MAP: u32 = 2048;
pub const PROJECTED_LIGHTS: u32 = 4096;
pub const PROJECTED_SHADOWS: u32 = 8192;
/// The shape has a fog property of its own (not the cell's): words 78 and 79 are its colour
/// and density, 54 and 55 its start and end.
/// Engine-rules R11 (the skill wgpu-renderer-dev).
pub const OWN_FOG: u32 = 16384;
/// The alpha property has the no-sorter bit: the blend draws at once in the order of the
/// scene, out of the engine's sort.
pub const NO_SORTER: u32 = 32768;

/// The maps of a texturing property, in the order of its array.
pub const BASE: usize = 0;
pub const DARK: usize = 1;
pub const DETAIL: usize = 2;
pub const GLOSS: usize = 3;
pub const GLOW: usize = 4;
pub const BUMP: usize = 5;
pub const DECAL0: usize = 6;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Map {
    pub texture: u32,
    pub clamp: u32,
    pub filter: u32,
    pub set: u32,
    pub present: bool,
}

/// A record, parsed.
#[derive(Clone, Debug)]
pub struct Material {
    pub flags: u32,
    pub source_blend: u32,
    pub destination_blend: u32,
    pub alpha_function: u32,
    pub alpha_reference: u32,
    pub apply_mode: u32,
    pub decals: u32,
    /// The 8 of the record's first part, then its maps past them.
    pub maps: Vec<Map>,
    pub bump: [f32; 6],
    /// Ambient, diffuse, specular, emissive (3 each), shininess, alpha.
    pub material: [f32; 14],
    pub source_mode: u32,
    pub lighting_mode: u32,
    pub depth_function: u32,
    pub stencil: [u32; 7],
    pub fog_mode: u32,
    /// The colour (a D3DCOLOR), the start and the end of the shape's own fog.
    pub own_fog: Option<(u32, f32, f32)>,
    pub environment: Map,
    pub environment_coordinates: u32,
    pub fog_map: Map,
    pub fog_map_coordinates: u32,
    pub projected_lights: u32,
    pub projected_shadows: u32,
    /// The values of the effects that do not change with the camera, when the record has
    /// them: the table makes the stage of a retained draw from them.
    pub environment_effect: Option<Effect>,
    pub fog_map_effect: Option<Effect>,
}

/// The values of a texture effect that do not change with the camera: the 3x3 matrix (row
/// by row) and the translation of its world projection, and the transform flags of its
/// stage. The stage for any camera is the matrix applied to a vector of the world (the
/// position, the reflection or the normal, by the coordinate mode) plus the translation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    pub matrix: [f32; 9],
    pub translation: [f32; 3],
    pub flags: u32,
    /// An effect under a billboard that turns: the id of its chain
    /// (`crate::tag::EFFECT_CHAIN`). The record has no projection then: the table makes it
    /// from the chain for the camera of each frame, and the camera makes no new material.
    pub turning: Option<u32>,
}

/// The bit of the flags word of an effect in a record: the effect turns, and the first word of
/// its matrix is the id of its chain.
pub const EFFECT_TURNS: u32 = 0x8000_0000;

impl Material {
    pub fn parse(data: &[u8]) -> Option<Material> {
        if data.len() < WORDS * 4 {
            return None;
        }
        let w = |i: usize| u32::from_le_bytes([data[i * 4], data[i * 4 + 1], data[i * 4 + 2], data[i * 4 + 3]]);
        let f = |i: usize| f32::from_bits(w(i));
        let map = |at: usize| Map {
            texture: w(at),
            clamp: w(at + 1),
            filter: w(at + 2),
            set: w(at + 3),
            present: w(at + 4) != 0,
        };
        let effect = |at: usize, present: bool| -> Option<Effect> {
            (present && data.len() >= WORDS_WITH_EFFECTS * 4).then(|| {
                let flags = w(at + 12);
                if flags & EFFECT_TURNS != 0 {
                    return Effect {
                        matrix: [0.0; 9],
                        translation: [0.0; 3],
                        flags: flags & !EFFECT_TURNS,
                        turning: Some(w(at)),
                    };
                }
                Effect {
                    matrix: core::array::from_fn(|k| f(at + k)),
                    translation: core::array::from_fn(|k| f(at + 9 + k)),
                    flags,
                    turning: None,
                }
            })
        };
        // Every word of a map past the 8 is in the record: `decals` counts them.
        let past_the_maps = (w(7) as usize).saturating_sub(2);
        let in_record = (data.len() / 4).saturating_sub(WORDS_WITH_EFFECTS) / MAP_WORDS;
        if past_the_maps > in_record {
            println!(
                "material: a record counts {} decals and has the words of {}: the rest are not drawn",
                w(7),
                2 + in_record
            );
        }
        let maps = (0..8)
            .map(|i| map(8 + i * MAP_WORDS))
            .chain((0..past_the_maps.min(in_record)).map(|i| map(WORDS_WITH_EFFECTS + i * MAP_WORDS)))
            .collect();
        Some(Material {
            flags: w(1),
            source_blend: w(2),
            destination_blend: w(3),
            alpha_function: w(4),
            alpha_reference: w(5),
            apply_mode: w(6),
            decals: w(7),
            maps,
            bump: core::array::from_fn(|k| f(48 + k)),
            material: core::array::from_fn(|k| f(54 + k)),
            source_mode: w(68),
            lighting_mode: w(69),
            depth_function: w(70),
            stencil: core::array::from_fn(|k| w(71 + k)),
            fog_mode: w(80),
            own_fog: (w(1) & OWN_FOG != 0).then(|| (w(78), f(54), f(55))),
            environment: Map {
                texture: w(81),
                clamp: w(82),
                filter: w(83),
                set: 1,
                present: w(1) & ENVIRONMENT_MAP != 0,
            },
            environment_coordinates: w(84),
            fog_map: Map {
                texture: w(85),
                clamp: w(86),
                filter: w(87),
                set: 1,
                present: w(1) & FOG_MAP != 0,
            },
            fog_map_coordinates: w(88),
            projected_lights: w(89),
            projected_shadows: w(90),
            environment_effect: effect(91, w(1) & ENVIRONMENT_MAP != 0),
            fog_map_effect: effect(104, w(1) & FOG_MAP != 0),
        })
    }

    /// The map of a stage's `source` that names one of [`Material::maps`].
    pub fn map_of_source(&self, source: u32) -> Map {
        let index = if source >= SOURCE_PAST_THE_MAPS {
            source - SOURCE_PAST_THE_MAPS + 8
        } else {
            source
        };
        self.maps[index as usize]
    }

    /// The texture in the bump slot, if the record has a bump map: its texels are data, and its
    /// made levels are `Rgba8Unorm` (`Renderer::mark_bump`, verdict 1017).
    pub fn bump_texture(&self) -> Option<u32> {
        let map = self.maps[BUMP];
        (map.present && map.texture != 0).then_some(map.texture)
    }

    /// The values of a bump stage for the shader: the four of the bump matrix, then the scale and
    /// the offset of the luminance, which the record has from the bump map.
    pub fn stage_bump(&self) -> [f32; 6] {
        [
            self.bump[2],
            self.bump[3],
            self.bump[4],
            self.bump[5],
            self.bump[0],
            self.bump[1],
        ]
    }
}

/// The `source` of a stage of the map at `index` of [`Material::maps`].
fn source_of_map(index: usize) -> u32 {
    if index < 8 {
        index as u32
    } else {
        SOURCE_PAST_THE_MAPS + (index - 8) as u32
    }
}

/// One stage of the derived state: the texture, the colour and alpha operations
/// (operation, argument 1, argument 2) and the texture coordinate set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    pub texture: u32,
    pub color: [u32; 3],
    pub alpha: [u32; 3],
    pub set: u32,
    /// The map the stage came from, for the report: 0 to 7 the maps, 8 the environment
    /// map, 9 the fog map, 10 the stage with no texture.
    pub source: u32,
    /// The clamp mode and the filter mode of the map (`NiTexturingProperty` values).
    pub clamp: u32,
    pub filter: u32,
}

/// The filter mode bilinear (NiTexturingProperty FILTER_BILERP): no filter between levels.
pub const FILTER_BILERP: u32 = 1;

/// The sampler states of a map: address U, address V, the magnify, minify and mip filters,
/// as Direct3D has them. The clamp modes are clamp-clamp, clamp-wrap, wrap-clamp, wrap-wrap
/// (`setStageAddressingMode` 0x6B9E20 reads the pairs at 0x7DDBC8 that
/// `initAlphaStateTemplates` writes); the filters nearest, bilinear, trilinear, nearest with
/// nearest mip, nearest with linear mip, bilinear with nearest mip (`setTextureFiltering`
/// 0x6C1FA0 reads the tables at 0x7DDB80 that `initFilteringAndAddressCaps` 0x6BA840 writes).
/// For a texture without mip levels the engine takes the filters without a mip filter; a
/// sampler of one level gives the same picture.
pub fn sampler_states(clamp: u32, filter: u32) -> [u32; 5] {
    let (u, v) = match clamp {
        0 => (3, 3),
        1 => (3, 1),
        2 => (1, 3),
        _ => (1, 1),
    };
    let f = match filter {
        0 => [1, 1, 0],
        1 => [2, 2, 0],
        2 => [2, 2, 2],
        3 => [1, 1, 1],
        4 => [1, 1, 2],
        _ => [2, 2, 1],
    };
    [u, v, f[0], f[1], f[2]]
}

/// The state of a draw as the pipeline would set it for a material.
#[derive(Clone, Debug, Default)]
pub struct Derived {
    /// The device passes, each with its stages.
    pub passes: Vec<Vec<Stage>>,
    /// For each pass: blend on, source, destination (Direct3D values).
    pub blends: Vec<[u32; 3]>,
    /// The alpha test of the first pass (on, function, reference); the passes after it have
    /// the test of their template (`template_alpha_test`), in `alpha_tests`.
    pub alpha_test: [u32; 3],
    pub alpha_tests: Vec<[u32; 3]>,
    /// Depth test on, depth write on, function.
    pub depth: [u32; 3],
    pub cull: u32,
    pub fill: u32,
    pub shade: u32,
    /// Enable, function, reference, mask, fail, z-fail, pass.
    pub stencil: [u32; 7],
    pub lighting: bool,
    /// The lighting is on with no light and a black ambient: the emissive-only mode with the
    /// sources "ignore" and "ambient and diffuse" (`useAmbientDiffuse` 0 of
    /// `NiDX8LightManager::setState` 0x6BB200; `updateLights` 0x6BB6C0 then enables no light
    /// and sets D3DRS_AMBIENT black). Only the emissive colour shows.
    pub no_lights: bool,
    /// Diffuse, emissive and ambient material sources; [`None`] when the engine leaves the
    /// state of the draw before.
    pub sources: [Option<u32>; 3],
    /// The `D3DMATERIAL8`: diffuse, ambient, specular, emissive with the alpha, then power.
    pub material: [f32; 17],
    pub fog: bool,
    /// The fog is by the distance from the eye (RANGE_SQ), not by the depth: the engine
    /// sets `D3DRS_RANGEFOGENABLE` for it.
    pub range_fog: bool,
    /// The blend draws at once in the order of the scene, out of the sort (the no-sorter
    /// bit of the alpha property): the table draws it with the opaque.
    /// Engine-rules R2 (the skill wgpu-renderer-dev).
    pub no_sorter: bool,
    /// The shape's own fog, when its fog property is not the cell's: the colour, the start
    /// and the end. The table keeps them in the slot; the scene's fog is for the others.
    pub own_fog: Option<(u32, f32, f32)>,
    /// The record has no effects that this model does not make (projected lights or
    /// shadows); a shape with them is drawn without them.
    pub modelled: bool,
}

impl Derived {
    /// Whether the passes are the engine's blend of the land (W811, verdict 1198 L1): pass 0 is
    /// one stage of the base map with no blend, and each later pass is one stage of a decal map
    /// with the blend of blend slot 1 (SRCALPHA, INVSRCALPHA) and no alpha test. Every land shape
    /// of the 5 captures of the gate has this form, with 0 or 1 later pass. Only a land shape of
    /// this form gets a land variant (`retained::LandRole`).
    pub fn land_layers(&self) -> bool {
        let Some((first, later)) = self.passes.split_first() else {
            return false;
        };
        // The first two decals are maps 6 and 7; the decals after them come past the 8 maps.
        let is_decal = |source: u32| {
            source == source_of_map(DECAL0) || source == source_of_map(DECAL0 + 1) || source >= SOURCE_PAST_THE_MAPS
        };
        let base = matches!(first.as_slice(), [stage] if stage.source == source_of_map(BASE))
            && self.blends.first().is_some_and(|blend| blend[0] == 0);
        let layers = later.iter().enumerate().all(|(index, stages)| {
            matches!(stages.as_slice(), [stage] if is_decal(stage.source))
                && self.blends.get(index + 1) == Some(&template_blend(1))
                && self.alpha_tests.get(index + 1).is_some_and(|test| test[0] == 0)
        });
        base && layers
    }

    /// The diffuse, emissive and ambient sources of a draw: 1 is the vertex colour, and 0 the
    /// material, as in `D3DMATERIALCOLORSOURCE`. A draw without vertex colours has only the
    /// material. Where the engine leaves the state of the draw before ([`Derived::sources`]),
    /// this is a fixed choice, so that a picture does not depend on the order of the draws:
    /// the values of the source mode "ambient and diffuse". That these are the usual
    /// values left by the engine is \[I\]: their count was not read.
    pub fn vertex_sources(&self, has_color: bool) -> [u32; 3] {
        if !has_color {
            return [0, 0, 0];
        }
        [
            self.sources[0].unwrap_or(1),
            self.sources[1].unwrap_or(0),
            self.sources[2].unwrap_or(1),
        ]
    }
}

// The first-stage table (pipeline + 0x108) and the later-stage table (+ 0x1F8) of the blend
// slots, as `initAlphaStateTemplates` 0x6B90E0 writes them and `applyStageBlendOps` 0x6B56B0
// reads them: colour operation, argument 1, argument 2, alpha operation, argument 1, argument
// 2. `SIGNED` is the bump operation of the device: BUMPENVMAPLUMINANCE (0x17) when the device
// has it, else BUMPENVMAP (0x16), else 0; here 0x17. Slots 3, 5 and 7 of the first table are
// not written by the engine (zeros).
const SIGNED: u32 = 0x17;
const FIRST: [[u32; 6]; 9] = [
    [2, 2, 0, 2, 2, 0],
    [4, 2, 0, 4, 2, 0],
    [4, 2, 0, 4, 2, 0],
    [0, 0, 0, 0, 0, 0],
    [4, 2, 0, 4, 2, 0],
    [0, 0, 0, 0, 0, 0],
    [4, 2, 0, 2, 2, 0],
    [0, 0, 0, 0, 0, 0],
    [SIGNED, 2, 1, 1, 2, 1],
];
const LATER: [[u32; 6]; 10] = [
    [7, 2, 1, 1, 2, 1],
    [0xD, 2, 1, 1, 2, 1],
    [4, 2, 1, 4, 2, 1],
    [5, 2, 1, 1, 2, 1],
    [2, 2, 1, 2, 2, 1],
    [2, 2, 1, 3, 2, 1],
    [4, 2, 1, 2, 2, 1],
    [4, 2, 1, 3, 2, 1],
    [SIGNED, 2, 1, 2, 2, 1],
    [4, 2, 1, 4, 2, 1],
];

/// The blend of a pass whose first stage has the slot: the alpha template of the slot
/// (pipeline + 0x2E8, the ten `NiAlphaProperty` of `initAlphaStateTemplates` 0x6B90E0).
/// Slots 0 and 8 add (ONE, ONE); 1 and 6 blend by the alpha (SRCALPHA, INVSRCALPHA); 2 and 4
/// multiply (ZERO, SRCCOLOR); the others do not blend.
fn template_blend(slot: u32) -> [u32; 3] {
    match slot {
        0 | 8 => [1, 2, 2],
        1 | 6 => [1, 5, 6],
        2 | 4 => [1, 1, 3],
        _ => [0, 0, 0],
    }
}

/// The alpha test of a pass after the first, whose first stage has the slot: the pass takes
/// the alpha state of its template (`NiDX8TexturePass::setBlendingState` gives the template
/// to `updateAlphaStates` for each pass after the first), not that of the material. Only
/// template 4 tests: "greater than" 128 (`initAlphaStateTemplates` 0x6B90E0).
fn template_alpha_test(slot: u32) -> [u32; 3] {
    match slot {
        4 => [1, compare_function(4), 0x80],
        _ => [0, 0, 0],
    }
}

/// `NiAlphaProperty` blend modes to `D3DBLEND`, as `NiDX8RenderState::updateAlphaStates`
/// 0x6B8480 reads them: the mode is a field of 4 bits that indexes the table of 11 blend values
/// without a bound, and the table of the alpha test functions follows it in the render
/// state (`alphaMapping` at 0xE4, `alphaTestMapping` at 0x110; `NiDX8RenderState::ctor`
/// 0x6B7D70 writes both). A mode of 11 to 15 thus gives an alpha test function as the blend
/// value.
pub fn blend_mode(value: u32) -> u32 {
    [2, 1, 3, 4, 9, 10, 5, 6, 7, 8, 11, 8, 2, 3, 4, 5][(value & 0xF) as usize]
}

/// The test functions of the alpha and z-buffer properties to `D3DCMP`: `alphaTestMapping`
/// (0x110) and `zFuncMapping` (0x1D4) of `NiDX8RenderState::ctor` 0x6B7D70, the same values.
pub fn compare_function(value: u32) -> u32 {
    [8, 2, 3, 4, 5, 6, 7, 1].get(value as usize).copied().unwrap_or(8)
}

/// `NiStencilProperty` actions to `D3DSTENCILOP`: `stencilActionMapping` (0x178) of
/// `NiDX8RenderState::ctor` 0x6B7D70, which `setStencilStates` 0x6B8C10 reads.
fn stencil_action(value: u32) -> u32 {
    [1, 2, 3, 4, 5, 6].get(value as usize).copied().unwrap_or(1)
}

/// The texture coordinate set of a map: its set when the geometry has it, else the last
/// (`setCTPipelineState` 0x6B41B0, for the base map through MWSE's patch at 0x6B42AC).
fn coordinate_set(set: u32, sets: u32) -> u32 {
    let last = sets.saturating_sub(1);
    if set < sets {
        set
    } else {
        last
    }
}

/// The ops of a stage, as `applyStageBlendOps` 0x6B56B0 sets them: the first-stage table for
/// the first stage of a pass, else the later-stage table. `apply` is 1 when the apply mode is
/// not "replace": a first stage with 0 takes the texture only. `has_texture` false gives the
/// vertex colour only.
fn ops(slot: u32, first: bool, apply: bool, has_texture: bool) -> ([u32; 3], [u32; 3]) {
    if first {
        let t = FIRST.get(slot as usize).copied().unwrap_or([4, 2, 0, 4, 2, 0]);
        if !apply {
            return ([2, 2, t[2]], [2, 2, t[5]]);
        }
        if !has_texture {
            return ([3, t[1], t[2]], [3, t[4], t[5]]);
        }
        ([t[0], t[1], t[2]], [t[3], t[4], t[5]])
    } else {
        let t = LATER.get(slot as usize).copied().unwrap_or([4, 2, 1, 4, 2, 1]);
        ([t[0], t[1], t[2]], [t[3], t[4], t[5]])
    }
}

/// Derives the state of a draw for a material with a geometry of `sets` texture sets.
/// `envmap_lit`: the game's environment map stages of the reflection vector take the lit
/// colour (the stream header's `HEADER_ENVMAP_LIT`).
pub fn derive(m: &Material, sets: u32, envmap_lit: bool) -> Derived {
    let mut d = Derived {
        modelled: m.flags & (PROJECTED_LIGHTS | PROJECTED_SHADOWS) == 0,
        ..Default::default()
    };
    let apply = m.apply_mode != 0;

    // The render states (`NiDX8RenderState::updateD3DState` 0x6B82A0): the depth write is
    // flag 2 of the z-buffer property, its function ALWAYS without the test flag; the fill is
    // WIREFRAME (2) with the wireframe flag, else SOLID (3); the shade GOURAUD (2) with the
    // shade flag, else FLAT (1).
    d.alpha_test = if m.flags & ALPHA_TEST != 0 {
        [1, compare_function(m.alpha_function), m.alpha_reference]
    } else {
        [0, 0, 0]
    };
    d.depth = [
        1,
        (m.flags & DEPTH_WRITE != 0) as u32,
        if m.flags & DEPTH_TEST != 0 {
            compare_function(m.depth_function)
        } else {
            8
        },
    ];
    // The cull mode from the draw mode of the stencil property, with the stencil test on or
    // off (`setStencilStates` 0x6B8C10: `cullModeMapping` at 0x190, indexed by twice the mode
    // plus `bLeftRightSwap`, which the engine leaves 0): both or CCW draw with the CW faces
    // culled (2), CW with CCW culled (3), both sides none (1).
    d.cull = [2, 2, 3, 1][(m.stencil[6] & 3) as usize];
    d.fill = if m.flags & WIREFRAME != 0 { 2 } else { 3 };
    d.shade = if m.flags & SMOOTH != 0 { 2 } else { 1 };
    // The test function of the stencil property counts from NEVER to ALWAYS, as `D3DCMP`
    // does (`stencilFuncMapping` at 0x158); the alpha and z-buffer properties count the
    // other way.
    d.stencil = if m.flags & STENCIL != 0 {
        [
            1,
            (m.stencil[0] + 1).min(8),
            m.stencil[1],
            m.stencil[2],
            stencil_action(m.stencil[3]),
            stencil_action(m.stencil[4]),
            stencil_action(m.stencil[5]),
        ]
    } else {
        [0; 7]
    };
    // As `NiDX8RenderState::updateFogStates` (0x6B8A00): the fog function 0 is linear fog,
    // 1 is range fog, any other value has no fog.
    d.fog = m.flags & FOG != 0 && m.fog_mode < 2;
    d.range_fog = d.fog && m.fog_mode == 1;
    d.no_sorter = m.flags & NO_SORTER != 0;
    d.own_fog = m.own_fog;
    // The colours come with each draw (the shape record): `d3d_material`.

    // The lighting and the material sources (`NiDX8LightManager::setState` 0x6BB200). A base
    // texture with the apply mode "replace" turns the lighting off. The full lighting mode
    // sets the three sources by the source mode. The emissive-only mode with the source
    // modes "ignore" and "ambient and diffuse" leaves the sources as the draw before left
    // them (`None`), keeps the lighting on and clears `useAmbientDiffuse`: `updateLights`
    // (0x6BB6C0) enables no light and sets a black ambient, so only the emissive colour
    // shows (`no_lights`). With "emissive" it turns the lighting off.
    let base = m.maps[BASE];
    if base.present && base.texture != 0 && m.apply_mode == 0 {
        d.lighting = false;
    } else if m.lighting_mode == 0 {
        if m.source_mode != 0 && m.source_mode != 2 {
            d.lighting = false;
        } else {
            d.lighting = true;
            d.no_lights = true;
            d.sources = [None, Some(0), None];
        }
    } else {
        d.lighting = true;
        d.sources = match m.source_mode {
            0 => [Some(0), Some(0), Some(0)],
            1 => [Some(0), Some(1), Some(0)],
            2 => [Some(1), Some(0), Some(1)],
            _ => [None, None, None],
        };
    }

    // The stages. The engine allows 8 stages in a pass, and the helper binds 8 (`STAGES`). A
    // draw with more would lose the rest, counted in `more_stages`.
    let stage = |map: usize, slot: u32, first: bool| -> Stage {
        let mp = m.maps[map];
        let (color, alpha) = ops(slot, first, apply, mp.texture != 0);
        let set = coordinate_set(mp.set, sets);
        Stage {
            texture: mp.texture,
            color,
            alpha,
            set,
            source: source_of_map(map),
            clamp: mp.clamp,
            filter: mp.filter,
        }
    };
    let mut pass: Vec<Stage> = Vec::new();
    let mut pass_slot = 2u32;
    let textured = |i: usize| m.maps[i].present && m.maps[i].texture != 0;
    // A geometry with no texture set gets no stage from the dark, detail, glow, gloss and decal
    // maps: `setCTPipelineState` 0x6B41B0 reads them only under `if (textureSetCount)`, and the
    // count of its decal loop starts at 0 [V IDA 0x6B41B0]. The bump map, the environment map and
    // the fog map are not behind that test.
    let has = |i: usize| textured(i) && (sets != 0 || i == BASE || i == BUMP);
    // [I] The engine takes the short path when the shape has no texture effect and no map
    // after the base (`NiTexturingProperty::IsMultiTexture` 0x6E1D40 counts a map without a
    // texture too). This test takes it also for the maps that give no stage here (a map
    // without a texture; a gloss or bump map without an environment map), taken to give the
    // same stages; the long path is not read for them.
    let multi = textured(DARK)
        || textured(DETAIL)
        || textured(GLOW)
        || m.decals != 0
        || (m.environment.present && (textured(GLOSS) || textured(BUMP)));
    let effects = m.environment.present || m.fog_map.present;
    if !multi && !effects {
        // The short path: the base stage, or the stage with no texture.
        if has(BASE) {
            pass.push(stage(BASE, 2, true));
        } else {
            let (color, alpha) = ops(2, true, true, false);
            pass.push(Stage {
                texture: 0,
                color,
                alpha,
                set: 0,
                source: 10,
                clamp: 3,
                filter: 1,
            });
        }
        d.passes.push(pass);
        d.blends.push(if m.flags & BLEND != 0 {
            [1, blend_mode(m.source_blend), blend_mode(m.destination_blend)]
        } else {
            [0, 0, 0]
        });
        d.alpha_tests.push(d.alpha_test);
        return d;
    }
    // The base stage with the detail stage, then the dark stage.
    if has(BASE) {
        pass.push(stage(BASE, 2, true));
        if has(DETAIL) {
            pass.push(stage(DETAIL, 3, false));
        }
    } else if !has(DARK) {
        let (color, alpha) = ops(2, true, true, false);
        pass.push(Stage {
            texture: 0,
            color,
            alpha,
            set: 0,
            source: 10,
            clamp: 3,
            filter: 1,
        });
    }
    if has(DARK) {
        let first = pass.is_empty();
        pass.push(stage(DARK, 2, first));
    }
    let mut passes: Vec<(Vec<Stage>, u32)> = Vec::new();
    // Each decal in a pass of its own: `setCTPipelineState` (0x6B41B0) first acquires the
    // sub-pass for a pixel shader (0x6B3EE0), which moves to a new sub-pass when the one
    // in progress already has its pixel shader, as it has after its base stage; only then
    // does it take a sub-pass with capacity for the stage (0x6B3B30).
    for i in 0..m.decals as usize {
        let map = DECAL0 + i;
        if map < m.maps.len() && has(map) {
            passes.push((core::mem::take(&mut pass), pass_slot));
            pass_slot = 1;
            pass.push(stage(map, 1, true));
        }
    }
    // The environment map with the bump and gloss maps.
    if m.environment.present {
        let needed = 1 + has(BUMP) as u32 + has(GLOSS) as u32;
        // A new pass takes the alpha template of the blend slot of its first stage
        // (`template_for` of `setCTPipelineState`): 8 for the bump stage, else 0 for the
        // stage of the environment map, which adds. The enchanted items of the game have a
        // gloss map (a texture of one colour), so their glow is always a pass of its own.
        // Without a gloss map `initOrCheckSubpass` 0x6B3D70 decides, with blend slot 0: a new
        // pass when this is not the first pass and it starts with another slot, or has no room.
        if has(GLOSS) || (!passes.is_empty() && pass_slot != 0) || pass.len() as u32 + needed > 8 {
            passes.push((core::mem::take(&mut pass), pass_slot));
            pass_slot = if has(BUMP) { 8 } else { 0 };
        }
        if has(BUMP) {
            pass.push(stage(BUMP, 8, pass.is_empty()));
        }
        // The stage of the environment map has blend slot 0 (it adds). As a first stage it
        // takes the texture alone (SELECTARG1: `configureStageFromTextureProp` 0x6B5A20
        // clears its apply flag); after another stage it adds the texture to the current
        // colour (ADD). Its coordinates come from the effect's mode (the plugin's
        // `effect_stage_words`): 0 and 1 the camera-space position, 2 and 3 the camera-space
        // reflection vector of set 0 (0x30000), 4 the camera-space normal.
        let first = pass.is_empty();
        let (mut color, alpha) = ops(0, first, true, true);
        let reflection = matches!(m.environment_coordinates, 2 | 3);
        // The Morrowind Code Patch's hook on the coordinate index (0x6C1BA4 to 0x736F80 in the
        // patched game) scales the map by the lit colour when the index is the camera-space
        // reflection vector of set 0 and nothing else (it compares the whole index with
        // 0x30000): SELECTARG1 becomes MODULATE(texture, diffuse) and ADD becomes
        // MULTIPLYADD(current + texture * diffuse); argument 0 is the current colour
        // (`stream.rs`). A projected map (mode 0 or 1) and a diffuse cube map (mode 4) keep the
        // engine's combiner.
        if envmap_lit && reflection {
            color = if first { [4, 2, 0] } else { [25, 2, 0] };
        }
        pass.push(Stage {
            texture: m.environment.texture,
            color,
            alpha,
            set: 0,
            source: 8,
            clamp: m.environment.clamp,
            filter: m.environment.filter,
        });
        if has(GLOSS) {
            pass.push(stage(GLOSS, 2, false));
        }
    }
    // The glow stage (blend slot 0), in the pass when `initOrCheckSubpass` allows it: the first
    // pass, or a pass that starts with slot 0, and with room.
    if has(GLOW) {
        if (!passes.is_empty() && pass_slot != 0) || pass.len() >= 8 {
            passes.push((core::mem::take(&mut pass), pass_slot));
            pass_slot = 0;
        }
        pass.push(stage(GLOW, 0, pass.is_empty()));
    }
    // The stage of the fog map has blend slot 1 (`resetForNewFrame` 0x6B31E5 writes it). When
    // the pass holds a stage, the fog map starts a pass of its own (0x6B55D7, then
    // `acquireSubpassForPixelShader` 0x6B3F9B: a sub-pass holds a stage when its count is set,
    // `appendStage` 0x6B7A25). There it is the first stage: the texture alone for the colour
    // and the alpha (0x6B55F7 clears the apply flag; 0x6B5714), and the pass blends by
    // template 1, SRCALPHA and INVSRCALPHA (0x6B92D0). So an opaque fog texture covers the
    // pass before it, the material's blend too. The engine's first draw after
    // `resetForNewFrame` keeps the fog map in the pass; that case is not followed.
    if m.fog_map.present {
        if !pass.is_empty() {
            passes.push((core::mem::take(&mut pass), pass_slot));
            pass_slot = 1;
        }
        let (mut color, alpha) = ops(1, true, false, true);
        // The Code Patch's hook on the coordinate index (0x736F80) scales the texture by the
        // lit colour for the reflection vector of set 0, as for the environment map above.
        if envmap_lit && matches!(m.fog_map_coordinates, 2 | 3) {
            color = [4, 2, 0];
        }
        pass.push(Stage {
            texture: m.fog_map.texture,
            color,
            alpha,
            set: 1,
            source: 9,
            clamp: m.fog_map.clamp,
            filter: m.fog_map.filter,
        });
    }
    if !pass.is_empty() {
        passes.push((pass, pass_slot));
    }
    for (index, (stages, slot)) in passes.into_iter().enumerate() {
        d.passes.push(stages);
        d.blends.push(if index == 0 {
            if m.flags & BLEND != 0 {
                [1, blend_mode(m.source_blend), blend_mode(m.destination_blend)]
            } else {
                [0, 0, 0]
            }
        } else {
            template_blend(slot)
        });
        d.alpha_tests
            .push(if index == 0 { d.alpha_test } else { template_alpha_test(slot) });
    }
    d
}

/// The `D3DMATERIAL8` of the colours of a material (ambient, diffuse, specular, emissive,
/// shininess, alpha, as the records have them): diffuse, ambient, specular, emissive with the
/// alpha, then the power (`NiDX8MaterialManager::Entry::Update` 0x6C2240).
pub fn d3d_material(values: &[f32; 14]) -> [f32; 17] {
    let mut material = [0.0f32; 17];
    for (i, from) in [3usize, 0, 6, 9].into_iter().enumerate() {
        material[i * 4] = values[from];
        material[i * 4 + 1] = values[from + 1];
        material[i * 4 + 2] = values[from + 2];
        material[i * 4 + 3] = values[13];
    }
    material[16] = values[12];
    material
}

/// The blend factors of an alpha property (`NiAlphaProperty`): one, the source alpha, its
/// inverse.
const ALPHA_ONE: u32 = 0;
const ALPHA_SOURCE: u32 = 6;
const ALPHA_INVERSE_SOURCE: u32 = 7;
/// The vertex colours ignored, and the lighting of the emissive, ambient and diffuse colours
/// (`NiVertexColorProperty`): the colour, and so the alpha, comes from the material.
const VERTEX_SOURCE_IGNORE: u32 = 0;
const LIGHTING_EMISSIVE_AMBIENT_DIFFUSE: u32 = 1;
/// The apply mode "modulate" of the base map (`NiTexturingProperty`).
const APPLY_MODULATE: u32 = 2;

/// True when a draw cannot change one pixel of the picture: its blend keeps the destination
/// for a source alpha of 0 (the source alpha with its inverse, or with one), it writes no
/// depth and no stencil, and its alpha is the material's alpha of 0: the vertex colours are
/// ignored, the material lights it, and no texture stage but the base, modulated, acts on
/// the alpha (the dark, detail, gloss, glow, bump and decal maps and the effects run in
/// further stages). The engine's faders at rest are such draws: three full-screen quads
/// each frame. Fog changes the colour, not the alpha.
pub fn keeps_picture(m: &Material, material_alpha: f32) -> bool {
    let blend_keeps = m.flags & BLEND != 0
        && m.source_blend == ALPHA_SOURCE
        && matches!(m.destination_blend, ALPHA_INVERSE_SOURCE | ALPHA_ONE);
    let writes_no_more = m.flags & (DEPTH_WRITE | STENCIL) == 0;
    let alpha_of_material = m.source_mode == VERTEX_SOURCE_IGNORE && m.lighting_mode == LIGHTING_EMISSIVE_AMBIENT_DIFFUSE;
    let base = &m.maps[BASE];
    let base_alone = !base.present || m.apply_mode == APPLY_MODULATE;
    let no_other_stage = m.maps.iter().skip(1).all(|map| !map.present)
        && m.decals == 0
        && m.flags & (ENVIRONMENT_MAP | FOG_MAP | PROJECTED_LIGHTS | PROJECTED_SHADOWS) == 0;
    blend_keeps && writes_no_more && alpha_of_material && base_alone && no_other_stage && material_alpha == 0.0
}

/// The flag of a shape record for a draw into the Code Patch's picture of the character: it
/// draws a pass that blends in a way of its own, by the texture's alpha
/// (`Pass::code_patch_picture`).
const CODE_PATCH_PICTURE: u32 = 128;

/// [`keeps_picture`] for a shape's draw: not a draw into the Code Patch's picture of the
/// character, and one pass only (the rule is of the first pass's state).
pub fn draw_keeps_picture(shape_flags: u32, m: &Material, material_alpha: f32, passes: usize) -> bool {
    shape_flags & CODE_PATCH_PICTURE == 0 && passes == 1 && keeps_picture(m, material_alpha)
}

#[cfg(test)]
mod fog_map_tests {
    use super::*;

    /// A material record with a fog map of the coordinate mode `coordinates`, and a base map
    /// when `base` is set.
    fn material(base: bool, coordinates: u32) -> Material {
        let mut words = [0u32; WORDS];
        words[1] = FOG_MAP;
        words[6] = 2;
        if base {
            words[8] = 0x100;
            words[12] = 1;
        }
        words[85] = 0x200;
        words[88] = coordinates;
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Material::parse(&bytes).unwrap()
    }

    /// SELECTARG1 of the texture.
    const TEXTURE_ALONE: [u32; 3] = [2, 2, 0];

    #[test]
    fn the_fog_map_after_a_stage_takes_a_pass_of_its_own() {
        let d = derive(&material(true, 0), 1, false);
        assert_eq!(d.passes.len(), 2);
        assert!(d.passes[0].iter().all(|s| s.source != 9));
        let fog = &d.passes[1][0];
        assert_eq!(fog.source, 9);
        assert_eq!(fog.color, TEXTURE_ALONE);
        assert_eq!(fog.alpha, TEXTURE_ALONE);
        // Template 1: SRCALPHA and INVSRCALPHA.
        assert_eq!(d.blends[1], [1, 5, 6]);
    }

    #[test]
    fn without_a_base_map_the_fog_map_follows_the_stage_with_no_texture() {
        let d = derive(&material(false, 0), 1, false);
        assert_eq!(d.passes[0][0].source, 10);
        assert_eq!(d.passes.len(), 2);
        assert_eq!(d.passes[1][0].source, 9);
        assert_eq!(d.passes[1][0].color, TEXTURE_ALONE);
    }

    #[test]
    fn the_code_patch_scales_a_fog_map_of_the_reflection_by_the_lit_colour() {
        for coordinates in [2, 3] {
            let d = derive(&material(true, coordinates), 1, true);
            // MODULATE of the texture and the diffuse colour; the alpha stays the texture's.
            assert_eq!(d.passes[1][0].color, [4, 2, 0]);
            assert_eq!(d.passes[1][0].alpha, TEXTURE_ALONE);
        }
        for coordinates in [0, 1, 4] {
            let d = derive(&material(true, coordinates), 1, true);
            assert_eq!(d.passes[1][0].color, TEXTURE_ALONE);
        }
        let d = derive(&material(true, 2), 1, false);
        assert_eq!(d.passes[1][0].color, TEXTURE_ALONE);
    }
}

#[cfg(test)]
mod engine_rule_tests {
    use super::*;

    /// A material record with a base map (texture 1, the coordinate set `base_set`) and an
    /// environment map (texture 5) of a sphere map (the reflection vector); with `gloss` also
    /// a gloss map (texture 3), which puts the environment map first in a pass of its own.
    fn material(gloss: bool, base_set: u32) -> Material {
        material_of_mode(gloss, base_set, 2)
    }

    /// The same with the effect's coordinate mode `mode` (0 and 1 projected, 2 a sphere map,
    /// 3 a specular cube map, 4 a diffuse cube map).
    fn material_of_mode(gloss: bool, base_set: u32, mode: u32) -> Material {
        let mut words = [0u32; WORDS];
        words[84] = mode;
        words[1] = ENVIRONMENT_MAP;
        words[6] = 2;
        words[8] = 1;
        words[11] = base_set;
        words[12] = 1;
        if gloss {
            words[8 + GLOSS * 5] = 3;
            words[12 + GLOSS * 5] = 1;
        }
        words[81] = 5;
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Material::parse(&bytes).unwrap()
    }

    fn environment_stage(d: &Derived) -> Stage {
        *d.passes.iter().flatten().find(|s| s.source == 8).unwrap()
    }

    fn sources_of(lighting_mode: u32, source_mode: u32, has_color: bool) -> [u32; 3] {
        let mut m = material(false, 0);
        m.lighting_mode = lighting_mode;
        m.source_mode = source_mode;
        derive(&m, 1, false).vertex_sources(has_color)
    }

    #[test]
    fn a_source_that_the_engine_leaves_is_fixed() {
        // The three defined modes keep their values.
        assert_eq!(sources_of(1, 0, true), [0, 0, 0]);
        assert_eq!(sources_of(1, 1, true), [0, 1, 0]);
        assert_eq!(sources_of(1, 2, true), [1, 0, 1]);
        // A source mode past them, with the lights on: the engine writes no source, here all
        // three are fixed. The emissive-only mode leaves the diffuse and the ambient.
        assert_eq!(sources_of(1, 3, true), [1, 0, 1]);
        assert_eq!(sources_of(1, 77, true), [1, 0, 1]);
        assert_eq!(sources_of(0, 0, true), [1, 0, 1]);
        // No vertex colours: only the material.
        assert_eq!(sources_of(1, 3, false), [0, 0, 0]);
    }

    #[test]
    fn the_code_patch_scales_an_environment_map_by_the_lit_colour() {
        // After the base stage: ADD, or MULTIPLYADD with the Code Patch's hook.
        assert_eq!(environment_stage(&derive(&material(false, 0), 1, false)).color, [7, 2, 1]);
        assert_eq!(environment_stage(&derive(&material(false, 0), 1, true)).color, [25, 2, 0]);
        // First in a pass of its own (with a gloss map): SELECTARG1 of the texture, or
        // MODULATE by the diffuse colour.
        assert_eq!(environment_stage(&derive(&material(true, 0), 1, false)).color, [2, 2, 0]);
        assert_eq!(environment_stage(&derive(&material(true, 0), 1, true)).color, [4, 2, 0]);
    }

    #[test]
    fn the_code_patch_leaves_other_coordinates_alone() {
        // The hook compares the whole coordinate index with the camera-space reflection
        // vector of set 0: a projected map (modes 0 and 1) and a diffuse cube map (mode 4)
        // keep ADD and SELECTARG1 (the rainbow particles of the test level's exhibits 107 and
        // 108 drew black when every map took MULTIPLYADD by their black vertex colour).
        for mode in [0, 1, 4] {
            assert_eq!(
                environment_stage(&derive(&material_of_mode(false, 0, mode), 1, true)).color,
                [7, 2, 1],
                "mode {mode}"
            );
            assert_eq!(
                environment_stage(&derive(&material_of_mode(true, 0, mode), 1, true)).color,
                [2, 2, 0],
                "mode {mode}"
            );
        }
        assert_eq!(
            environment_stage(&derive(&material_of_mode(false, 0, 3), 1, true)).color,
            [25, 2, 0]
        );
    }

    #[test]
    fn the_emissive_only_mode_takes_no_light_and_a_black_ambient() {
        // `NiDX8LightManager::setState` 0x6BB200 and `updateLights` 0x6BB6C0: lighting mode 0
        // (emissive) with the sources "ignore" (0) and "ambient and diffuse" (2) clears
        // `useAmbientDiffuse`: no light, a black ambient. With the source "emissive" (1) the
        // lighting is off. The full mode (1) takes the lights.
        let of = |lighting: u32, source: u32| {
            let mut words = [0u32; WORDS];
            words[68] = source;
            words[69] = lighting;
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            derive(&Material::parse(&bytes).unwrap(), 1, false)
        };
        for source in [0, 2] {
            let d = of(0, source);
            assert!(d.lighting && d.no_lights, "source {source}");
        }
        assert!(!of(0, 1).lighting);
        for source in [0, 1, 2] {
            let d = of(1, source);
            assert!(d.lighting && !d.no_lights, "source {source}");
        }
    }

    #[test]
    fn the_base_stage_takes_the_set_of_its_map_up_to_the_last_of_the_geometry() {
        // The numbers of `base_map_coordinate_set` of the plugin, which does the work of MWSE's
        // patch at 0x6B42AC.
        for (base_set, sets, expected) in [(2, 3, 2), (2, 2, 1), (0, 3, 0), (3, 0, 0)] {
            let d = derive(&material(false, base_set), sets, false);
            assert_eq!(d.passes[0][0].source, BASE as u32);
            assert_eq!(d.passes[0][0].set, expected, "set {base_set} of {sets}");
        }
    }
}

#[cfg(test)]
mod pass_slot_tests {
    use super::*;

    /// The record of a base map and the maps of `slots`, each with its index as its texture;
    /// the environment map, with the source 8 of a stage, when `environment` is set.
    fn material(slots: &[usize], environment: bool) -> Material {
        let mut words = [0u32; WORDS];
        words[6] = 2;
        for &map in [BASE].iter().chain(slots) {
            words[8 + map * 5] = map as u32 + 1;
            words[12 + map * 5] = 1;
            if map == DECAL0 {
                words[7] = 1;
            }
        }
        if environment {
            words[1] = ENVIRONMENT_MAP;
            words[81] = 9;
            words[84] = 2;
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Material::parse(&bytes).unwrap()
    }

    /// The sources of the stages of each pass.
    fn passes(m: &Material) -> Vec<Vec<u32>> {
        derive(m, 1, false)
            .passes
            .iter()
            .map(|pass| pass.iter().map(|stage| stage.source).collect())
            .collect()
    }

    const ENVIRONMENT: u32 = 8;
    const ADD: [u32; 3] = [1, 2, 2];

    /// A record with a base map and `decals` decals of the textures 100, 101 and on, with a clamp
    /// mode that tells each one.
    fn with_decals(decals: usize) -> Vec<u8> {
        let mut words = vec![0u32; WORDS_WITH_EFFECTS + decals.saturating_sub(2) * MAP_WORDS];
        words[0] = words.len() as u32;
        words[7] = decals as u32;
        words[8] = 50;
        words[8 + 4] = 1;
        for i in 0..decals {
            let at = if i < 2 {
                8 + (DECAL0 + i) * MAP_WORDS
            } else {
                WORDS_WITH_EFFECTS + (i - 2) * MAP_WORDS
            };
            words[at] = 100 + i as u32;
            words[at + 1] = i as u32;
            words[at + 4] = 1;
        }
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// The owner's rule: every engine value. `setCTPipelineState` draws each decal in a pass of
    /// its own, with no cap (`ports/ct_pipeline_state.rs`, the loop at 6B4B43).
    #[test]
    fn every_decal_of_a_record_has_its_pass() {
        for decals in [0, 1, 2, 3, 8, 40] {
            let m = Material::parse(&with_decals(decals)).unwrap();
            let d = derive(&m, 1, false);
            assert_eq!(d.passes.len(), 1 + decals, "{decals} decals");
            for i in 0..decals {
                let stage = d.passes[1 + i][0];
                assert_eq!(stage.texture, 100 + i as u32);
                assert_eq!(stage.clamp, i as u32);
                // The sampler and the coordinate of a stage find their map by its source.
                assert_eq!(m.map_of_source(stage.source).texture, 100 + i as u32);
                assert!(
                    !matches!(stage.source, 8..=10),
                    "a decal must not read as the environment map, the fog map or no texture"
                );
            }
        }
    }

    #[test]
    fn a_record_without_the_words_of_its_decals_has_only_its_maps() {
        let mut data = with_decals(4);
        data.truncate((WORDS_WITH_EFFECTS + MAP_WORDS) * 4);
        let m = Material::parse(&data).unwrap();
        assert_eq!(m.maps.len(), 9);
        assert_eq!(derive(&m, 1, false).passes.len(), 4);
    }

    #[test]
    fn a_stage_of_slot_0_joins_the_first_pass() {
        let [base, glow] = [BASE as u32, GLOW as u32];
        assert_eq!(passes(&material(&[GLOW], false)), [vec![base, glow]]);
        assert_eq!(passes(&material(&[], true)), [vec![base, ENVIRONMENT]]);
        assert_eq!(passes(&material(&[GLOW], true)), [vec![base, ENVIRONMENT, glow]]);
    }

    #[test]
    fn a_stage_of_slot_0_does_not_join_a_decal_pass() {
        let [base, decal, glow] = [BASE as u32, DECAL0 as u32, GLOW as u32];
        let d = derive(&material(&[DECAL0, GLOW], false), 1, false);
        assert_eq!(
            passes(&material(&[DECAL0, GLOW], false)),
            [vec![base], vec![decal], vec![glow]]
        );
        // A pass of its own adds: in the decal's pass it blended by the decal's alpha.
        assert_eq!(d.blends[2], ADD);

        let d = derive(&material(&[DECAL0], true), 1, false);
        assert_eq!(
            passes(&material(&[DECAL0], true)),
            [vec![base], vec![decal], vec![ENVIRONMENT]]
        );
        assert_eq!(d.blends[2], ADD);
        // The first stage of a pass takes the texture alone (SELECTARG1).
        assert_eq!(d.passes[2][0].color, [2, 2, 0]);
    }

    #[test]
    fn the_glow_does_not_join_a_bump_pass_after_the_first() {
        let [base, decal, bump, glow] = [BASE as u32, DECAL0 as u32, BUMP as u32, GLOW as u32];
        assert_eq!(
            passes(&material(&[DECAL0, BUMP, GLOW], true)),
            [vec![base], vec![decal], vec![bump, ENVIRONMENT], vec![glow]]
        );
    }

    #[test]
    fn the_glow_joins_a_pass_after_the_first_that_starts_with_slot_0() {
        let [base, gloss, glow] = [BASE as u32, GLOSS as u32, GLOW as u32];
        assert_eq!(
            passes(&material(&[GLOSS, GLOW], true)),
            [vec![base], vec![ENVIRONMENT, gloss, glow]]
        );
    }

    /// The sources of the stages of each pass for a geometry of `sets` texture sets.
    fn passes_of_sets(m: &Material, sets: u32) -> Vec<Vec<u32>> {
        derive(m, sets, false)
            .passes
            .iter()
            .map(|pass| pass.iter().map(|stage| stage.source).collect())
            .collect()
    }

    #[test]
    fn a_geometry_without_texture_sets_gets_no_stage_of_the_dark_detail_glow_gloss_and_decal_maps() {
        let [base, dark, detail, gloss, glow, decal] = [BASE, DARK, DETAIL, GLOSS, GLOW, DECAL0].map(|map| map as u32);
        let every_map = material(&[DARK, DETAIL, GLOSS, GLOW, DECAL0], false);
        // The control: with a set, the engine's stages exist.
        let with_a_set: Vec<u32> = passes_of_sets(&every_map, 1).into_iter().flatten().collect();
        for source in [base, dark, detail, glow, decal] {
            assert!(with_a_set.contains(&source), "source {source} in {with_a_set:?}");
        }
        // Without a set only the base stage is made, and no pass of a decal.
        assert_eq!(passes_of_sets(&every_map, 0), [vec![base]]);
        // With the environment map the gloss stage is not made either.
        let with_environment = material(&[GLOSS], true);
        assert_eq!(passes_of_sets(&with_environment, 0), [vec![base, ENVIRONMENT]]);
        assert!(passes_of_sets(&with_environment, 1).iter().flatten().any(|&s| s == gloss));
    }

    #[test]
    fn a_geometry_without_texture_sets_keeps_the_bump_map_of_the_environment_map() {
        let [base, bump] = [BASE as u32, BUMP as u32];
        // [V IDA 0x6B41B0] The bump map is read after the gate on the environment effect, not
        // under the test of the set count; its coordinate set is the last one, 0.
        let d = derive(&material(&[BUMP], true), 0, false);
        let sources: Vec<u32> = d.passes.iter().flatten().map(|s| s.source).collect();
        assert!(sources.contains(&bump) && sources.contains(&base), "{sources:?}");
        assert!(d.passes.iter().flatten().filter(|s| s.source == bump).all(|s| s.set == 0));
    }
}

#[cfg(test)]
mod stage_bump_tests {
    use super::*;

    #[test]
    fn a_bump_stage_has_the_luminance_of_its_record() {
        let mut words = [0u32; WORDS];
        for (k, value) in [0.5f32, 0.25, 1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
            words[48 + k] = value.to_bits();
        }
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let material = Material::parse(&bytes).unwrap();
        assert_eq!(material.stage_bump(), [1.0, 2.0, 3.0, 4.0, 0.5, 0.25]);
    }

    /// Verdict 1017: the role of a bump map comes from its slot. The texture of slot 5 is the bump
    /// map; the same texture in the base slot, or a slot 5 that is not present, is none.
    #[test]
    fn the_bump_map_is_the_texture_of_the_bump_slot() {
        let with = |slot: usize, present: u32| {
            let mut words = [0u32; WORDS];
            words[8 + slot * MAP_WORDS] = 0x3251;
            words[8 + slot * MAP_WORDS + 4] = present;
            let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            Material::parse(&bytes).unwrap()
        };
        assert_eq!(with(BUMP, 1).bump_texture(), Some(0x3251));
        assert_eq!(with(BUMP, 0).bump_texture(), None, "a slot that is not present");
        assert_eq!(with(BASE, 1).bump_texture(), None, "the base slot");
    }
}

#[cfg(test)]
mod keeps_picture_tests {
    use super::*;

    /// A fader's record: blend source alpha over its inverse, depth test, the vertex colours
    /// ignored, lit, a base map modulated.
    fn fader() -> [u32; WORDS] {
        let mut words = [0u32; WORDS];
        words[1] = BLEND | DEPTH_TEST;
        words[2] = ALPHA_SOURCE;
        words[3] = ALPHA_INVERSE_SOURCE;
        words[6] = APPLY_MODULATE;
        words[8] = 0x100;
        words[12] = 1;
        words[68] = VERTEX_SOURCE_IGNORE;
        words[69] = LIGHTING_EMISSIVE_AMBIENT_DIFFUSE;
        words
    }

    fn parse(words: &[u32; WORDS]) -> Material {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Material::parse(&bytes).unwrap()
    }

    #[test]
    fn a_fader_at_rest_keeps_the_picture() {
        assert!(keeps_picture(&parse(&fader()), 0.0));
        let mut additive = fader();
        additive[3] = ALPHA_ONE;
        assert!(keeps_picture(&parse(&additive), 0.0));
    }

    #[test]
    fn the_code_patch_picture_and_more_passes_are_drawn() {
        let m = parse(&fader());
        assert!(draw_keeps_picture(0, &m, 0.0, 1));
        // The Code Patch's character picture blends by the texture's alpha: drawn.
        assert!(!draw_keeps_picture(CODE_PATCH_PICTURE, &m, 0.0, 1));
        assert!(!draw_keeps_picture(0, &m, 0.0, 2));
    }

    #[test]
    fn a_draw_that_can_write_a_pixel_does_not() {
        // A visible alpha.
        assert!(!keeps_picture(&parse(&fader()), 0.01));
        // The depth written.
        let mut words = fader();
        words[1] |= DEPTH_WRITE;
        assert!(!keeps_picture(&parse(&words), 0.0));
        // The alpha from the vertex colours.
        let mut words = fader();
        words[68] = 2;
        assert!(!keeps_picture(&parse(&words), 0.0));
        // The base map replaces the alpha.
        let mut words = fader();
        words[6] = 0;
        assert!(!keeps_picture(&parse(&words), 0.0));
        // A second map in a further stage.
        let mut words = fader();
        words[13] = 0x200;
        words[17] = 1;
        assert!(!keeps_picture(&parse(&words), 0.0));
        // No blend.
        let mut words = fader();
        words[1] &= !BLEND;
        assert!(!keeps_picture(&parse(&words), 0.0));
    }
}

#[cfg(test)]
mod land_layers_tests {
    use super::*;

    /// One pass of one stage of the map `source`.
    fn pass(source: u32) -> Vec<Stage> {
        vec![Stage {
            texture: 1,
            color: [4, 2, 0],
            alpha: [2, 2, 0],
            set: 0,
            source,
            clamp: 3,
            filter: 2,
        }]
    }

    /// The passes of a land shape as the 5 captures of the gate have them (W811, verdict 1198 L1):
    /// the base map with no blend, then `decals` decal layers that blend by their alpha.
    fn land(decals: &[u32]) -> Derived {
        let mut passes = vec![pass(source_of_map(BASE))];
        passes.extend(decals.iter().map(|&source| pass(source)));
        let count = passes.len();
        let mut blends = vec![template_blend(1); count];
        blends[0] = [0; 3];
        Derived {
            passes,
            blends,
            alpha_tests: vec![[0; 3]; count],
            ..Derived::default()
        }
    }

    /// The forms of the captures are land layers: the base alone, and the base with a decal of
    /// map 6, map 7 or a map past the 8.
    #[test]
    fn the_captured_land_forms_are_land_layers() {
        assert!(land(&[]).land_layers());
        assert!(land(&[source_of_map(DECAL0)]).land_layers());
        assert!(land(&[source_of_map(DECAL0 + 1), SOURCE_PAST_THE_MAPS]).land_layers());
    }

    /// Another form (L1's "other form", counted as `land_other_forms`) gets no variant: no pass,
    /// a first pass that blends or is not the base map, a later pass that is no decal, adds, has
    /// an alpha test or has two stages.
    #[test]
    fn another_form_is_not_land_layers() {
        let decal = source_of_map(DECAL0);
        assert!(!Derived::default().land_layers(), "no pass");

        let mut blended_base = land(&[]);
        blended_base.blends[0] = template_blend(1);
        assert!(!blended_base.land_layers(), "a base that blends");

        let mut glow_first = land(&[]);
        glow_first.passes[0] = pass(source_of_map(GLOW));
        assert!(!glow_first.land_layers(), "a first pass of the glow map");

        assert!(!land(&[source_of_map(GLOW)]).land_layers(), "a glow layer");

        let mut adds = land(&[decal]);
        adds.blends[1] = template_blend(0);
        assert!(!adds.land_layers(), "a layer that adds");

        let mut tested = land(&[decal]);
        tested.alpha_tests[1] = [1, 5, 128];
        assert!(!tested.land_layers(), "a layer with an alpha test");

        let mut two_stages = land(&[decal]);
        two_stages.passes[1].extend(pass(decal));
        assert!(!two_stages.land_layers(), "a layer of two stages");
    }
}
