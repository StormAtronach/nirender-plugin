//! The ground blend of W811: 4 land textures for each pixel, with the weights of the prototype
//! grass_expirements (its `texture_binding_array.wgsl`). The design is the Architect's W811 v2,
//! section 3.1.
//!
//! The land has one texture for each square of 512 units (one VTEX entry). A pixel takes its own
//! square, the neighbour on each axis toward the pixel, and the diagonal neighbour between them.
//! On each axis the neighbour's weight is `smoothstep(0, 1, abs(f - 0.5))`, with `f` the fraction
//! of the pixel in its square, so the own texture has the weight 1 at the centre of its square,
//! 0.5 at the middle of an edge and 0.25 at a corner.
//!
//! One home for two shaders: the near land (the crate's world shader) and the distant land
//! (render-link's `XE Mod Landscape.wgsl`) put [`LAND_BLEND_WGSL`] in front of their own code.
//! Each gives its own square and fraction, and reads its own texture ids for the 4 squares.
//! [`land_blend`] is the twin of the WGSL on the CPU, for the tests.

/// The WGSL of the blend: the struct `LandBlend` and the functions `land_blend` and
/// `land_blend_mix`.
///
/// - `land_blend(fraction)` gives the offsets of the 4 squares from the own square (the own
///   square, the horizontal neighbour, the vertical neighbour, the diagonal neighbour) and their
///   weights, which add up to 1.
/// - `land_blend_mix(samples, weights, linear)` adds the 4 samples by their weights. With
///   `linear` true it adds them in linear light (power 2.2 before the sum and 1 / 2.2 after it),
///   as the prototype does: the owner's pick (D1387). With `linear` false it adds the values as
///   the scene has them (gamma values), the test arm. The alpha is always added as it is.
///   `samples[0]` is the own square's texel. When all 4 samples equal it, the blend is that
///   texel, with no sum and no power (W811 step 5b, D1394). In linear light the power of a
///   sample equal to the own texel is made once. A caller reads a texture once for the
///   neighbours that share it: the distant land gives them the own sample, the near land one
///   shared read (the implicit gradients of its own read can give another sample).
pub const LAND_BLEND_WGSL: &str = r"
struct LandBlend {
    squares: array<vec2<i32>, 4>,
    weights: vec4<f32>,
}

fn land_blend(fraction: vec2<f32>) -> LandBlend {
    let side = select(vec2<i32>(1), vec2<i32>(-1), fraction < vec2<f32>(0.5));
    let neighbour = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), abs(fraction - vec2<f32>(0.5)));
    let own = vec2<f32>(1.0) - neighbour;
    var blend: LandBlend;
    blend.squares = array<vec2<i32>, 4>(vec2<i32>(0), vec2<i32>(side.x, 0), vec2<i32>(0, side.y), side);
    blend.weights = vec4<f32>(own.x * own.y, neighbour.x * own.y, own.x * neighbour.y, neighbour.x * neighbour.y);
    return blend;
}

fn land_blend_light(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(pow(max(texel.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)), texel.a);
}

fn land_blend_mix(samples: array<vec4<f32>, 4>, weights: vec4<f32>, linear: bool) -> vec4<f32> {
    var list = samples;
    let own = list[0];
    if all(list[1] == own) && all(list[2] == own) && all(list[3] == own) {
        return own;
    }
    if !linear {
        return own * weights[0] + list[1] * weights[1] + list[2] * weights[2] + list[3] * weights[3];
    }
    let own_light = land_blend_light(own);
    var sum = own_light * weights[0];
    for (var at = 1; at < 4; at++) {
        var light = own_light;
        if any(list[at] != own) {
            light = land_blend_light(list[at]);
        }
        sum += light * weights[at];
    }
    return vec4<f32>(pow(max(sum.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)), sum.a);
}
";

/// The ground blend of a session: off (the engine's base and decal), in the values of the
/// scene, or in linear light. The extension gives it ([`crate::ExtensionSettings::land_blend`]); the
/// near land and the distant land take the one value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LandBlendMode {
    #[default]
    Off,
    Gamma,
    Linear,
}

impl LandBlendMode {
    /// The setting (MGE XE's `distant_land.land_blend`) with the test switches over it:
    /// `MGE_XE_LAND_BLEND=0` or `1` turns the blend off or on. The blend is in linear light (the
    /// owner's D1387); `MGE_XE_LAND_BLEND_LINEAR=0` blends the scene's values, the test arm.
    pub fn of(setting: bool) -> LandBlendMode {
        if !crate::switches::on("MGE_XE_LAND_BLEND").unwrap_or(setting) {
            LandBlendMode::Off
        } else if crate::switches::on("MGE_XE_LAND_BLEND_LINEAR") == Some(false) {
            LandBlendMode::Gamma
        } else {
            LandBlendMode::Linear
        }
    }

    /// The value for a land shader: 0 off, 1 the scene's values, 2 linear.
    pub fn uniform(self) -> f32 {
        match self {
            LandBlendMode::Off => 0.0,
            LandBlendMode::Gamma => 1.0,
            LandBlendMode::Linear => 2.0,
        }
    }
}

/// The 4 squares of a pixel and their weights: the twin of the WGSL function `land_blend`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandBlend {
    /// The offsets from the own square: the own square, the horizontal neighbour, the vertical
    /// neighbour, the diagonal neighbour.
    pub squares: [[i32; 2]; 4],
    /// The weights of the 4 squares, in the same order. They add up to 1.
    pub weights: [f32; 4],
}

/// The squares and the weights of a pixel at `fraction` (0 to 1 on each axis) in its own square,
/// as the WGSL function `land_blend` computes them.
pub fn land_blend(fraction: [f32; 2]) -> LandBlend {
    let side = fraction.map(|f| if f < 0.5 { -1 } else { 1 });
    let neighbour = fraction.map(|f| smoothstep((f - 0.5).abs()));
    let own = neighbour.map(|n| 1.0 - n);
    LandBlend {
        squares: [[0, 0], [side[0], 0], [0, side[1]], side],
        weights: [
            own[0] * own[1],
            neighbour[0] * own[1],
            own[0] * neighbour[1],
            neighbour[0] * neighbour[1],
        ],
    }
}

/// WGSL's `smoothstep(0, 1, x)`.
fn smoothstep(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prototype's weights at `uv` in a square (texture_binding_array.wgsl:48-75 of
    /// grass_expirements d2e9f63): `f = 1 - abs(uv - 0.5)`, then the smoothstep of `f` is the
    /// own texture's weight on each axis. Returned in [`LandBlend`]'s order: own, horizontal,
    /// vertical, diagonal.
    fn prototype_weights(uv: [f32; 2]) -> [f32; 4] {
        let f = uv.map(|u| {
            let f = 1.0 - (u - 0.5).abs();
            f * f * (3.0 - 2.0 * f)
        });
        let m = f.map(|f| 1.0 - f);
        [f[0] * f[1], m[0] * f[1], f[0] * m[1], m[0] * m[1]]
    }

    /// The prototype's neighbour on one axis: the quarter of the square that holds `u` (its
    /// `exterior.rs:89-132`; the lower quarters take the square below or to the left).
    fn prototype_side(u: f32) -> i32 {
        if u < 0.5 {
            -1
        } else {
            1
        }
    }

    #[test]
    fn the_weights_equal_the_prototype_over_a_grid_of_points() {
        const POINTS: usize = 64;
        for row in 0..POINTS {
            for column in 0..POINTS {
                // The centres of a 64 x 64 grid of cells over the square.
                let uv = [(column as f32 + 0.5) / POINTS as f32, (row as f32 + 0.5) / POINTS as f32];
                let blend = land_blend(uv);
                let expected = prototype_weights(uv);
                for (weight, wanted) in blend.weights.iter().zip(expected) {
                    assert!(
                        (weight - wanted).abs() <= 1e-6,
                        "{uv:?}: weights {:?}, prototype {expected:?}",
                        blend.weights
                    );
                }
                let side = uv.map(prototype_side);
                assert_eq!(blend.squares, [[0, 0], [side[0], 0], [0, side[1]], side], "{uv:?}");
                let sum: f32 = blend.weights.iter().sum();
                assert!((sum - 1.0).abs() <= 1e-6, "{uv:?}: the weights add up to {sum}");
            }
        }
    }

    #[test]
    fn the_own_weight_is_one_at_the_centre_half_at_an_edge_and_a_quarter_at_a_corner() {
        let own = |uv: [f32; 2]| land_blend(uv).weights[0];
        assert!((own([0.5, 0.5]) - 1.0).abs() <= 1e-6, "the centre");
        for edge in [[0.0, 0.5], [1.0, 0.5], [0.5, 0.0], [0.5, 1.0]] {
            assert!((own(edge) - 0.5).abs() <= 1e-6, "the middle of the edge at {edge:?}");
        }
        for corner in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
            let blend = land_blend(corner);
            for weight in blend.weights {
                assert!((weight - 0.25).abs() <= 1e-6, "the corner {corner:?}: {:?}", blend.weights);
            }
        }
    }

    #[test]
    fn the_neighbour_is_on_the_side_of_the_pixel() {
        assert_eq!(land_blend([0.25, 0.25]).squares, [[0, 0], [-1, 0], [0, -1], [-1, -1]]);
        assert_eq!(land_blend([0.75, 0.25]).squares, [[0, 0], [1, 0], [0, -1], [1, -1]]);
        assert_eq!(land_blend([0.25, 0.75]).squares, [[0, 0], [-1, 0], [0, 1], [-1, 1]]);
        assert_eq!(land_blend([0.75, 0.75]).squares, [[0, 0], [1, 0], [0, 1], [1, 1]]);
    }

    #[test]
    fn the_two_sides_of_an_edge_give_the_same_weights_to_the_same_squares() {
        // A pixel just left of the edge x = 1 of square 0, and one just right of it in square 1.
        let left = land_blend([1.0 - 1e-4, 0.3]);
        let right = land_blend([1e-4, 0.3]);
        let by_square = |blend: LandBlend, base: i32| -> Vec<([i32; 2], f32)> {
            let mut list: Vec<_> = blend
                .squares
                .iter()
                .zip(blend.weights)
                .map(|(square, weight)| ([square[0] + base, square[1]], weight))
                .collect();
            list.sort_by_key(|(square, _)| *square);
            list
        };
        for ((left_square, left_weight), (right_square, right_weight)) in
            by_square(left, 0).into_iter().zip(by_square(right, 1))
        {
            assert_eq!(left_square, right_square);
            assert!(
                (left_weight - right_weight).abs() <= 1e-3,
                "{left_square:?}: {left_weight} and {right_weight}"
            );
        }
    }

    #[test]
    fn the_wgsl_is_valid() {
        // The WGSL alone has no entry point; a small one calls both functions.
        let source = format!(
            "{LAND_BLEND_WGSL}
@fragment
fn main(@location(0) fraction: vec2<f32>) -> @location(0) vec4<f32> {{
    let blend = land_blend(fraction);
    let samples = array<vec4<f32>, 4>(vec4<f32>(1.0), vec4<f32>(0.5), vec4<f32>(0.25), vec4<f32>(0.0));
    return land_blend_mix(samples, blend.weights, fraction.x > 0.5) + vec4<f32>(vec2<f32>(blend.squares[3]), 0.0, 0.0);
}}
"
        );
        crate::assert_wgsl("land blend", &source);
    }
}
