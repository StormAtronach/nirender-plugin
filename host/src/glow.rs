//! The glow in the alpha of the scene picture: 1 less the part of a pixel's colour that is light of
//! its own (its emissive colour, its glow map, a flame).
//!
//! The back buffer of the game has no alpha, and a read of it gives 1. So the alpha of the scene
//! picture is free, and a clear writes 1 into it: no glow. The post chain makes `glowframe` from it.
//!
//! - A solid draw writes 1 less its own glow ([`Entry::Solid`]).
//! - A draw that adds to the picture is light as a whole: it raises the glow by its brightness.
//! - A draw that blends over the picture covers the glow behind it by its alpha. One that is
//!   light itself (`PipelineKey::glows`) raises the glow by its alpha.
//! - A draw that multiplies the picture, and the dark overlay of the stencil shadows, leave the part
//!   as it is.
//!
//! [`scene_state`] gives the blend of a pipeline and its fragment entry together, because the two
//! must agree. The factors that read the alpha of the picture get the value that the game reads, 1.

use crate::data::{DrawPart, PipelineKey, TARGET_SCENE};
use crate::depth;
use wgpu::{BlendComponent, BlendFactor, BlendOperation, BlendState, ColorWrites};

const ZERO: u32 = 1;
const ONE: u32 = 2;
const SRC_COLOR: u32 = 3;
const INV_SRC_COLOR: u32 = 4;
const SRC_ALPHA: u32 = 5;
const INV_SRC_ALPHA: u32 = 6;
const DEST_ALPHA: u32 = 7;
const INV_DEST_ALPHA: u32 = 8;
const SRC_ALPHA_SAT: u32 = 11;
/// D3DCMP_ALWAYS.
const ALWAYS: u32 = 8;
const COLOUR: u32 = 7;
const ALPHA: u32 = 8;

/// The least emissive colour of a draw that counts as light when it blends over the picture.
const LEAST_LIGHT: f32 = 0.5;

/// What the fragment entry of a draw gives as its alpha (`glow_store` in `shader.wgsl`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Entry {
    /// The alpha of the draw.
    Plain,
    /// 1 less the glow of a solid draw.
    Solid,
    /// The brightness of a draw that adds its colour.
    Adds,
    /// The same for a draw that adds its colour times its alpha: the entry multiplies, and the
    /// blend takes the colour as it is.
    AddsByAlpha,
}

impl Entry {
    /// The name of the entry in the world shader; `past_far`: with the test against the distant
    /// land, which only a blend has.
    pub(crate) fn name(self, past_far: bool) -> &'static str {
        match (self, past_far) {
            (Entry::Plain, false) => "fs",
            (Entry::Plain, true) => "fs_past_far",
            (Entry::Solid, _) => "fs_solid",
            (Entry::Adds, false) => "fs_adds",
            (Entry::Adds, true) => "fs_adds_past_far",
            (Entry::AddsByAlpha, false) => "fs_adds_by_alpha",
            (Entry::AddsByAlpha, true) => "fs_adds_by_alpha_past_far",
        }
    }
}

/// The state of a pipeline that draws into the scene picture or elsewhere.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct State {
    pub(crate) entry: Entry,
    pub(crate) blend: Option<BlendState>,
    pub(crate) write: ColorWrites,
}

/// The alpha of the picture stays.
const KEEP: BlendComponent = factors(BlendFactor::Zero, BlendFactor::One);
/// The draw covers the glow by its alpha: `a + picture (1 - a)`.
const COVER: BlendComponent = factors(BlendFactor::One, BlendFactor::OneMinusSrcAlpha);
/// The draw raises the glow by its alpha: `picture (1 - a)`.
const RAISE: BlendComponent = factors(BlendFactor::Zero, BlendFactor::OneMinusSrcAlpha);

const fn factors(src_factor: BlendFactor, dst_factor: BlendFactor) -> BlendComponent {
    BlendComponent {
        src_factor,
        dst_factor,
        operation: BlendOperation::Add,
    }
}

/// The blend, the entry and the channels of the pipeline of `key`.
pub(crate) fn scene_state(key: &PipelineKey) -> State {
    let in_scene = key.target == TARGET_SCENE && key.part == DrawPart::Picture;
    if !in_scene || key.color_write & COLOUR != COLOUR {
        return State {
            entry: Entry::Plain,
            blend: crate::d3d::blend_state(key.blend),
            write: ColorWrites::from_bits_truncate(key.color_write),
        };
    }
    let write = ColorWrites::from_bits_truncate(COLOUR | ALPHA);
    let [on, source, picture] = key.blend;
    let replaces = (source, picture) == (ONE, ZERO) && !depth::draws_past_far(key.blend, key.depth);
    if on == 0 || replaces {
        return State {
            entry: Entry::Solid,
            blend: None,
            write,
        };
    }
    let own = if key.glows { RAISE } else { COVER };
    let (entry, alpha) = match (source, picture) {
        (SRC_ALPHA, ONE) => (Entry::AddsByAlpha, RAISE),
        (ONE, ONE | INV_SRC_COLOR) | (SRC_COLOR, ONE) => (Entry::Adds, RAISE),
        (SRC_ALPHA | ONE, INV_SRC_ALPHA) if !can_fail(key.stencil) => (Entry::Plain, own),
        _ => (Entry::Plain, KEEP),
    };
    let source = if entry == Entry::AddsByAlpha { ONE } else { source };
    let factor = |value| crate::d3d::blend_factor(with_alpha_of_one(value));
    State {
        entry,
        blend: Some(BlendState {
            color: factors(factor(source), factor(picture)),
            alpha,
        }),
        write,
    }
}

/// The factor for a picture whose alpha is 1, as the back buffer of the game gives it.
fn with_alpha_of_one(factor: u32) -> u32 {
    match factor {
        DEST_ALPHA => ONE,
        INV_DEST_ALPHA | SRC_ALPHA_SAT => ZERO,
        other => other,
    }
}

/// A stencil test that can fail (`PipelineKey::stencil`): the overlay of the stencil shadows.
fn can_fail(stencil: [u32; 7]) -> bool {
    stencil[0] != 0 && stencil[4] != ALWAYS
}

/// A draw is light itself when it is lit and its emissive colour is bright or comes from the vertices.
/// `emissive`: the colour of the material.
fn is_light(lit: bool, emissive: [f32; 4], from_vertices: bool) -> bool {
    lit && (from_vertices || emissive[..3].iter().any(|&channel| channel >= LEAST_LIGHT))
}

/// `PipelineKey::glows` of a pass with this blend, from the record of its draw. Only the blend by the
/// alpha needs it, so another blend has false and no second pipeline.
pub(crate) fn glows(blend: [u32; 3], data: &crate::DrawData) -> bool {
    let covers = blend[0] != 0 && matches!(blend[1], SRC_ALPHA | ONE) && blend[2] == INV_SRC_ALPHA;
    covers
        && data.light_range[3] & crate::WEATHER_DRAW_BIT == 0
        && is_light(data.flags[0] != 0, data.material_emissive, data.more[1] == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::TARGET_TEXTURE;

    fn key(blend: [u32; 3]) -> PipelineKey {
        PipelineKey {
            blend,
            color_write: COLOUR,
            ..crate::stage_shaders::first_world_key(1)
        }
    }

    /// The factor's value for a source `s` with the alpha `sa` over a picture `d` with the alpha `da`.
    fn value(factor: BlendFactor, s: f32, sa: f32, d: f32, da: f32) -> f32 {
        match factor {
            BlendFactor::Zero => 0.0,
            BlendFactor::One => 1.0,
            BlendFactor::Src => s,
            BlendFactor::OneMinusSrc => 1.0 - s,
            BlendFactor::SrcAlpha => sa,
            BlendFactor::OneMinusSrcAlpha => 1.0 - sa,
            BlendFactor::DstAlpha => da,
            BlendFactor::OneMinusDstAlpha => 1.0 - da,
            BlendFactor::Dst => d,
            BlendFactor::OneMinusDst => 1.0 - d,
            BlendFactor::SrcAlphaSaturated => sa.min(1.0 - da),
            other => panic!("{other:?}"),
        }
    }

    fn blended(component: BlendComponent, s: f32, sa: f32, d: f32, da: f32) -> f32 {
        s * value(component.src_factor, s, sa, d, da) + d * value(component.dst_factor, s, sa, d, da)
    }

    /// Each of the 121 blends gives the scene the colour that the game's blend gives over a picture
    /// with the alpha 1, whatever glow the picture has, and leaves the alpha in 0..1.
    #[test]
    fn every_blend_gives_the_colour_of_the_game() {
        for source in 1..=11 {
            for picture in 1..=11 {
                let blend = [1, source, picture];
                let state = scene_state(&key(blend));
                let game = crate::d3d::blend_state(blend).unwrap().color;
                for (s, sa, d, glow) in [(0.7, 0.3, 0.4, 0.0), (0.2, 0.9, 0.6, 0.8), (1.0, 1.0, 1.0, 1.0)] {
                    let wanted = blended(game, s, sa, d, 1.0);
                    let own = if state.entry == Entry::AddsByAlpha { s * sa } else { s };
                    let ours = state.blend.map_or(own, |blend| blended(blend.color, own, sa, d, 1.0 - glow));
                    assert!((ours - wanted).abs() < 1e-6, "{blend:?}: {ours} for {wanted}");
                    let Some(blend) = state.blend else { continue };
                    let part = 1.0 - glow;
                    let alpha = sa * value(blend.alpha.src_factor, sa, sa, part, part)
                        + part * value(blend.alpha.dst_factor, sa, sa, part, part);
                    assert!((-1e-6..=1.0 + 1e-6).contains(&alpha), "{alpha}");
                }
            }
        }
    }

    /// The glow after a draw: a flame raises it, smoke covers it, lit glass raises it, and a shadow
    /// leaves it.
    #[test]
    fn the_glow_goes_up_and_down() {
        let after = |key: &PipelineKey, alpha: f32, glow: f32| {
            let component = scene_state(key).blend.unwrap().alpha;
            let part = 1.0 - glow;
            1.0 - (alpha * value(component.src_factor, alpha, alpha, part, part)
                + part * value(component.dst_factor, alpha, alpha, part, part))
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-6, "{a} for {b}");
        near(after(&key([1, SRC_ALPHA, ONE]), 0.6, 0.0), 0.6);
        near(after(&key([1, ONE, ONE]), 1.0, 0.2), 1.0);
        let smoke = key([1, SRC_ALPHA, INV_SRC_ALPHA]);
        near(after(&smoke, 0.25, 0.8), 0.6);
        near(after(&PipelineKey { glows: true, ..smoke }, 0.25, 0.8), 0.85);
        near(after(&key([1, 9, ZERO]), 0.5, 0.8), 0.8);
        let shadow = PipelineKey {
            stencil: [1, 1, 1, 1, 6, !0, !0],
            ..smoke
        };
        near(after(&shadow, 0.5, 0.8), 0.8);
    }

    /// A texture that the game draws into keeps its own alpha, and a draw that writes no colour, or
    /// another part of the draw, writes what it wrote.
    #[test]
    fn only_a_picture_of_the_scene_holds_the_glow() {
        let plain = |key: PipelineKey, write: u32| {
            let state = scene_state(&key);
            assert_eq!(state.entry, Entry::Plain);
            assert_eq!(state.blend, crate::d3d::blend_state(key.blend));
            assert_eq!(state.write, ColorWrites::from_bits_truncate(write));
        };
        let flame = key([1, SRC_ALPHA, ONE]);
        plain(
            PipelineKey {
                target: TARGET_TEXTURE,
                color_write: 15,
                ..flame
            },
            15,
        );
        plain(PipelineKey { color_write: 0, ..flame }, 0);
        plain(
            PipelineKey {
                part: DrawPart::NormalSolid,
                color_write: 15,
                blend: [0; 3],
                ..flame
            },
            15,
        );
        let solid = scene_state(&key([0, 2, 1]));
        assert_eq!(
            (solid.entry, solid.blend, solid.write),
            (Entry::Solid, None, ColorWrites::ALL)
        );
    }

    /// Each entry is in the world shader, for a draw and for a draw past the far plane.
    #[test]
    fn the_shader_has_every_entry() {
        let shader = include_str!("shader.wgsl");
        for entry in [Entry::Plain, Entry::Solid, Entry::Adds, Entry::AddsByAlpha] {
            for past_far in [false, true] {
                let name = entry.name(past_far);
                assert_eq!(shader.matches(&format!("\nfn {name}(")).count(), 1, "{name}");
            }
        }
    }

    #[test]
    fn a_dim_emissive_colour_is_no_light() {
        assert!(is_light(true, [1.0, 0.8, 0.2, 1.0], false));
        assert!(is_light(true, [0.0; 4], true));
        assert!(!is_light(true, [0.3, 0.3, 0.3, 1.0], false));
        assert!(!is_light(false, [1.0; 4], true));
    }
}
