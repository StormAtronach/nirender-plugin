//! The bits of the two flag words of a draw's record (audit B10 and E4): `counts.w`
//! ([`crate::DrawData::counts`] 3) and `light_range.w` ([`crate::DrawData::light_range`] 3).
//!
//! [`BITS`] is the one list of them: each bit with its word, its owner and whether it is a fact
//! of the stage key (`stage_shaders`). The masks below are made from the list, and [`wgsl`] gives
//! the world shader the same names as WGSL constants (`request::world_shader_source` joins them to
//! `shader.wgsl`), so neither the shader nor an extension's text writes a bit as a number. An
//! extension's text is a part of the world shader, so it reads the names too.
//!
//! The same number means different things in the two words (128, 256 and 512): each bit has a
//! name of its own, and the list says its word.
//!
//! The owner of a bit of `counts.w` is the side that sets it: this crate ([`Owner::Helper`]) or the
//! extension in its shade ([`Owner::Extension`]; in MGE XE, render-link's `shade_flags`). Each side
//! leaves the other's bits as they are; this crate's shader reads some of the extension's
//! ([`PER_PIXEL_BIT`], [`SHADED_BIT`]). The extension's bits are [`EXTENSION_OWN`]. Every bit of
//! `light_range.w` is this crate's.

/// The word of a draw's record that holds a bit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Word {
    /// `counts.w`: the shade of the draw.
    Counts,
    /// `light_range.w`: where the draw takes its lights, its matrix and its values from.
    LightRange,
}

/// The side that sets a bit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Owner {
    /// This crate.
    Helper,
    /// The extension, in its `shade` and `shade_table` ([`crate::Extension::shade`]).
    Extension,
}

/// One bit of a flag word.
#[derive(Clone, Copy, Debug)]
pub struct Bit {
    /// The name of the constant, in Rust and in WGSL.
    pub name: &'static str,
    pub word: Word,
    pub value: u32,
    pub owner: Owner,
    /// The bit is a fact of the stage key: it chooses a branch of the stage pipeline's `fs` or of
    /// the extension's shade, so each value has a pipeline of its own.
    pub stage_key: bool,
}

/// The constants of the bits, and [`BITS`] with each one, from one list.
macro_rules! bits {
    ($($(#[$meta:meta])* $name:ident = $value:expr, $word:ident, $owner:ident, $key:literal;)*) => {
        $($(#[$meta])* pub const $name: u32 = $value;)*

        /// Every bit of the two words.
        pub const BITS: &[Bit] = &[
            $(Bit { name: stringify!($name), word: Word::$word, value: $name, owner: Owner::$owner, stage_key: $key },)*
        ];
    };
}

bits! {
    // counts.w

    /// The extension's functions shade the draw (`extension_shade` before the texture stages,
    /// `extension_finish` after them).
    SHADED_BIT = 1, Counts, Extension, true;
    /// With [`UNDER_WATER_PAIR_BIT`] ([`UNDER_WATER_BITS`]): the draw adds to the picture and the
    /// camera is under water, so the light of the draw goes to the colour of the water with the
    /// distance (render-link).
    UNDER_WATER_BIT = 2, Counts, Extension, true;
    /// The draw is the sky dome, and the extension gives its shape and its colour
    /// (`extension_sky_position`, `extension_sky_color`). Only the stream sets it (`stream::sky_bits`).
    SKY_DOME_BIT = 4, Counts, Helper, true;
    /// The draw is the shadow of a moon: the extension gives its colour and the draw keeps its
    /// alpha. Only the stream sets it (`stream::sky_bits`).
    MOON_SHADOW_BIT = 8, Counts, Helper, true;
    /// The extension's shade makes the light of the pixel from the lights; without it the shade
    /// keeps the vertex stage's colour (render-link).
    SHADE_LIGHTS_BIT = 16, Counts, Extension, true;
    /// The draw takes the sun's shadow, with the sun in `extension[5]` and `[7]` (render-link).
    SUN_SHADOW_BIT = 32, Counts, Extension, true;
    /// With [`SUN_SHADOW_BIT`]: the draw blends, and its shadow takes its alpha (render-link).
    SUN_SHADOW_ALPHA_BIT = 64, Counts, Extension, false;
    /// The extension lights the draw for each pixel: the vertex stage makes no light and the
    /// colour is not kept between 0 and 1 between the stages. Without it the vertex stage
    /// lights the draw with the draw's own list (`shader.wgsl`, the vertex stage), and a draw of
    /// the world keeps its own lights in that list and adds the world's point lights that reach
    /// it (`crate::lights::world_lights_in_reach`), but not a draw with
    /// [`crate::DrawLights::OwnOnly`].
    PER_PIXEL_BIT = 128, Counts, Extension, true;
    /// The other half of [`UNDER_WATER_BITS`]; not a fact of the stage key (render-link).
    UNDER_WATER_PAIR_BIT = 256, Counts, Extension, false;
    /// A point light is the light of the game (its colour, its ambient colour, the whole falloff
    /// and the range); without it, the light packed as MGE XE on Direct3D 9 has it (render-link,
    /// `distant_land.per_pixel_original_lights` off).
    GAME_LIGHTS_BIT = 512, Counts, Extension, true;
    /// A draw of the clouds of the sky (MGE_LINK_CLASS_SKY_CLOUDS) whose colour comes from
    /// `extension_clouds_color`, when the frame has sky values and the extension says that it has
    /// the function ([`crate::FrameParameters::clouds`]). The fragment stage gives the function's
    /// colour and alpha after the draw's alpha test, with no shade, no texture stages and no
    /// finish; the vertex stage gives it the direction from the camera, as for the sky dome. No
    /// other draw's shader has the function's code.
    CLOUDS_HOOK_BIT = 1 << 10, Counts, Helper, true;
    /// A draw of the quads of a particle system whose colour goes through
    /// `extension_particle_color`, when the extension says for the frame that it has the function
    /// ([`crate::FrameParameters::particles`]; before the frame's answers, the last frame's). The
    /// fragment stage calls the function after the texture stages and before the draw's alpha
    /// test; the fog, the finish and the draw's state stay as they are. No other draw's shader has
    /// the function's code.
    PARTICLE_HOOK_BIT = 1 << 11, Counts, Helper, true;
    /// Set only with the PBR maps on (W755): stage 0 of a lit draw multiplies (MODULATE)
    /// the texture by the light, and that texture has a spec map (`tag::TEXTURE_COMPANIONS`). The
    /// record's `pbr` names the slots of the maps ([`crate::data::DrawData::pbr`]). The fragment
    /// stage reads the maps before its branches (`pbr_read` in `shader.wgsl`), and the extension's
    /// shade lights the draw with them when it also lights it for each pixel (`draw_pbr`). No
    /// other draw's shader reads the maps.
    PBR_BIT = 1 << 12, Counts, Helper, true;
    /// Stage 0 reads a BILERP map of the sky with its own read of W632's `graphics.sky_map_filter`
    /// ([`crate::SkyMapFilter`]): the area read (`sky_map_read` in `shader.wgsl`). No other draw's
    /// shader has the read's code. A line of the stage pipeline list from before W632 has the bit
    /// clear, which is the same pipeline as before.
    AREA_READ_BIT = 1 << 13, Counts, Helper, true;
    /// W811, design w811-near-ground-v2 section 3.3: the land variant of a land shape's first
    /// pass, which the main view draws in the place of the shape's passes while the ground blend
    /// is on and the land grid exists. Stage 0 reads 4 land textures and blends them (`land_texel`
    /// in `shader.wgsl`, [`crate::LAND_BLEND_WGSL`]); the record's `land` holds the shape's own
    /// square ([`crate::data::DrawData::land`]). No other draw's shader reads the land grid. A line
    /// of the stage pipeline list from before W811 has the bit clear, which is the same pipeline
    /// as before.
    LAND_BIT = 1 << 14, Counts, Helper, true;
    /// A lit draw with no lights, none of its own, none from the clusters and none of the world
    /// (the module `light_keys`). The shader of the extension leaves out its light loop, the
    /// lookup of the clusters and the lights of the world for such a draw. The colour does not
    /// change.
    NO_LIGHTS_BIT = 1 << 15, Counts, Helper, true;
    /// `distant_land.pbr_lights` "bright": only the PBR functions of the extension read it
    /// (render-link).
    PBR_BRIGHT_BIT = 1 << 16, Counts, Extension, false;
    /// A particle of the world that fades where it comes near the solid surface behind it
    /// (`soft_particle` in `shader.wgsl`, `crate::soft_particles`). The record's `land` holds the
    /// distance of the fade and what fades. A frame with [`crate::FrameParameters::soft_particles`]
    /// 0 has no such draw.
    SOFT_BIT = 1 << 17, Counts, Helper, true;

    // light_range.w

    /// The draw takes the lights of its pixel's cluster (`cluster_lights` in the shader).
    CLUSTER_LIGHTS_BIT = 1, LightRange, Helper, false;
    /// The shader reads the world matrix of the draw from its instance, never from
    /// `Draw.world[0]`: every retained record has it (`retained.rs`).
    INSTANCE_WORLD_BIT = 2, LightRange, Helper, false;
    /// The draw takes the values of its view from `scene` (`from_scene` in the shader).
    FROM_SCENE_BIT = 4, LightRange, Helper, true;
    /// The lights of the draw are `lights_retained[light_indexes[i]]` (`light_at` in the shader).
    RETAINED_LIGHTS_BIT = 8, LightRange, Helper, false;
    /// A material with flat shading (NiShadeProperty off): the shader takes the lit colour and
    /// the normal of the first vertex of each triangle, as Direct3D 8 does
    /// (`crate::flat_shading_bit`).
    FLAT_BIT = 16, LightRange, Helper, true;
    /// The draw may take the point lights of the world in the cluster of its pixel
    /// (`MGE_XE_LIGHTS=world`, `world_lights_here` in the shader). A lit draw of the world of the
    /// stream and a retained slot with lights have it.
    WORLD_LIGHTS_BIT = 32, LightRange, Helper, false;
    /// A pass that adds to the picture ([`crate::adds_to_picture`]): the fog makes the draw darker
    /// and adds no fog colour (`fogged` in the shader).
    ADDS_BIT = 64, LightRange, Helper, true;
    /// With [`WORLD_LIGHTS_BIT`]: the draw is in the world's own space
    /// (`crate::lights::DrawSpace::World`), so the world's lights take the origin of the
    /// retained set (`clusters.origin`, `world_light` in the shader) in place of the translation
    /// to the camera.
    WORLD_SPACE_LIGHTS_BIT = 128, LightRange, Helper, false;
    /// A draw of the sky, of any of its classes (`engine::scene::sky_class`), with or without the
    /// sky values of the extension. The fog view (`VIEW_FOG` in the shader) gives it the sky's
    /// colour: the sky takes no fog of the draws.
    SKY_DRAW_BIT = 256, LightRange, Helper, false;
    /// A draw with a stencil test that can fail (the test on, its function not D3DCMP_ALWAYS). In
    /// the game this is the dark overlay of the stencil shadows: `ShadowManager::render` 0x4352A0
    /// draws the volumes with the function ALWAYS, then the overlay with "not equal 0", and is the
    /// only writer of the stencil. The fog view leaves the pixels of such a draw as they are.
    STENCIL_TEST_BIT = 512, LightRange, Helper, false;
    /// A draw of the rain, the snow or a storm (`CLASS_WEATHER_PARTICLES` of the plugin). Their
    /// meshes are emissive (0.3 for the snow, 1 for the rain), but they are no light: the glow
    /// of the picture and the glow view (`VIEW_GLOW` in the shader) have none of them. A frame with
    /// [`crate::FrameParameters::weather_glows`] has no such draw.
    WEATHER_DRAW_BIT = 1024, LightRange, Helper, false;
    /// A draw of the table whose place or bones changed in this frame or in the one before, in a
    /// session that asks for the things that move ([`crate::FrameParameters::moving`]):
    /// `draw_stands_still` of the shader is false for it.
    MOVING_BIT = 2048, LightRange, Helper, false;
}

/// The bits of `word` of the list, of `owner` and with `stage_key` when they are given.
const fn mask(word: Word, owner: Option<Owner>, stage_key: Option<bool>) -> u32 {
    let mut bits = 0;
    let mut i = 0;
    while i < BITS.len() {
        let bit = BITS[i];
        let owner_fits = match owner {
            Some(owner) => bit.owner as u8 == owner as u8,
            None => true,
        };
        let key_fits = match stage_key {
            Some(key) => bit.stage_key == key,
            None => true,
        };
        if bit.word as u8 == word as u8 && owner_fits && key_fits {
            bits |= bit.value;
        }
        i += 1;
    }
    bits
}

/// The bits of `counts.w` in a stage key (`stage_shaders`): each one chooses a branch of `fs` or
/// of the extension's shade. A draw of the retained table also takes the bits of its kind from
/// the scene (`draw_counts_w`): those stay values of the frame, but for the sky's bits.
pub const SHADE_BITS: u32 = mask(Word::Counts, None, Some(true));

/// The bits of `light_range.w` in a stage key: the scene's values, flat shading and a draw that
/// adds to the picture.
pub const LIGHT_FACT_BITS: u32 = mask(Word::LightRange, None, Some(true));

/// The bits of `counts.w` that the extension sets; this crate never sets them.
pub const EXTENSION_OWN: u32 = mask(Word::Counts, Some(Owner::Extension), None);

/// The sky's bits of `counts.w`: the dome and the shadow of a moon. The scene's bits of a table's
/// kind never have them (`retained::apply_shade` takes them out), so a stage pipeline's
/// `draw_counts_w` takes them out of the scene's part too, and a table's draw has them as
/// constants (`StageKey::constants`).
pub const SKY_BITS: u32 = SKY_DOME_BIT | MOON_SHADOW_BIT;

/// The two bits that together say that the draw adds to the picture under water.
pub const UNDER_WATER_BITS: u32 = UNDER_WATER_BIT | UNDER_WATER_PAIR_BIT;

/// The bits of `counts.w` of the draws whose store keeps the values above 1 in a global tone mode
/// (W766 commit 6, `request::world_store_wgsl`): a draw lit for each pixel, the sky and the
/// clouds.
pub const KEEPS_ABOVE_1_BITS: u32 = PER_PIXEL_BIT | SKY_BITS | CLOUDS_HOOK_BIT;

/// Bit 4 of `pbr.z` of a draw with [`PBR_BIT`]: the draw has a normal map in `pbr.x`. Bits 1 and 2
/// are the plugin's flags: 1 the normal map has a height in its alpha, 2 the spec map is a PBR map.
pub const PBR_NORMAL: u32 = 4;
/// Bit 8 of `pbr.z`: the green of the spec map is the smoothness and its blue is not the ambient
/// occlusion (`pbr_layout` of the shader).
pub(crate) const PBR_SMOOTHNESS: u32 = 8;

/// The masks and the other flags that [`wgsl`] names besides [`BITS`].
const MASKS: [(&str, u32); 8] = [
    ("SHADE_BITS", SHADE_BITS),
    ("LIGHT_FACT_BITS", LIGHT_FACT_BITS),
    ("EXTENSION_OWN", EXTENSION_OWN),
    ("SKY_BITS", SKY_BITS),
    ("UNDER_WATER_BITS", UNDER_WATER_BITS),
    ("KEEPS_ABOVE_1_BITS", KEEPS_ABOVE_1_BITS),
    ("PBR_NORMAL", PBR_NORMAL),
    ("PBR_SMOOTHNESS", PBR_SMOOTHNESS),
];

/// Each bit is one bit, and no two bits of one word share it.
const fn bits_are_apart() -> bool {
    let mut i = 0;
    while i < BITS.len() {
        if !BITS[i].value.is_power_of_two() {
            return false;
        }
        let mut j = i + 1;
        while j < BITS.len() {
            if BITS[i].word as u8 == BITS[j].word as u8 && BITS[i].value == BITS[j].value {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}
const _: () = assert!(bits_are_apart(), "two bits of one word share a value");

/// The bits as WGSL constants, with the masks: the text that the world shader joins to
/// `shader.wgsl` (`request::world_shader_source`).
pub fn wgsl() -> String {
    let mut text = String::from("\n// The bits of `counts.w` and `light_range.w` (`draw_bits.rs`).\n");
    for bit in BITS {
        text += &format!("const {}: u32 = {}u;\n", bit.name, bit.value);
    }
    for (name, value) in MASKS {
        text += &format!("const {name}: u32 = {value}u;\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The masks keep the numbers they had before the list (the stage keys of a pipeline list on
    /// disk hold the shade bits), and render-link's bits are the extension's.
    #[test]
    fn the_masks_keep_their_numbers() {
        assert_eq!(SHADE_BITS, 65215 | SOFT_BIT);
        assert_eq!(LIGHT_FACT_BITS, 4 | 16 | 64);
        assert_eq!(SKY_BITS, 12);
        assert_eq!(KEEPS_ABOVE_1_BITS, 1164);
        assert_eq!(EXTENSION_OWN, 1 | 2 | 16 | 32 | 64 | 128 | 256 | 512 | 65536);
        assert_eq!(UNDER_WATER_BITS, 258);
        // The crate's own bits are outside the extension's.
        let helper = mask(Word::Counts, Some(Owner::Helper), None);
        assert_eq!(helper, 4 | 8 | 1024 | 2048 | 4096 | 8192 | 16384 | 32768 | SOFT_BIT);
        assert_eq!(helper & EXTENSION_OWN, 0);
        assert_eq!(mask(Word::LightRange, Some(Owner::Extension), None), 0);
    }

    /// The WGSL has each name once, with its value, and passes naga with a reader of each.
    #[test]
    fn the_wgsl_names_each_bit_once() {
        let text = wgsl();
        for bit in BITS {
            assert_eq!(text.matches(&format!("\nconst {}: ", bit.name)).count(), 1, "{}", bit.name);
            assert!(text.contains(&format!("\nconst {}: u32 = {}u;\n", bit.name, bit.value)));
        }
        let names: Vec<&str> = BITS
            .iter()
            .map(|bit| bit.name)
            .chain(MASKS.iter().map(|(name, _)| *name))
            .collect();
        let reads: String = names.iter().map(|name| format!(" | {name}")).collect();
        crate::assert_wgsl(
            "the bits",
            &format!("{text}@compute @workgroup_size(1) fn main() {{ let all = 0u{reads}; }}\n"),
        );
    }
}
