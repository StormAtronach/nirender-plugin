//! What a lamp's own object keeps of its light: the shade of a hanging lamp, the bowl of a brazier,
//! the caps of a lantern.
//!
//! The object of a lamp casts no shadow of it ([`crate::world_lights`]): a shadow map cannot tell a
//! bowl from the polygons of a thin candle stand. Here the solid parts of the object are read one
//! time, as rays from the light in rings about the vertical. The rings that are covered from
//! straight up, and those from straight down, are the shade: two angles and the size of the object
//! round the light. A part that glows (the paper of a lantern) or that blends (glass) stops no light,
//! and an object that is closed all round lets the light through its sides, or it would give none.

use crate::gen::layouts::{
    NiAVObject as AV, NiAlphaProperty as ALPHA, NiGeometry as G, NiMaterialProperty as MATERIAL, NiPropertyState as PS,
    NiTriShapeData as DATA,
};
use crate::link::DRAW_SHAPE;
use crate::mem::rd;

/// The rings of rays from straight up to straight down, and the rays of each.
const RINGS: usize = 37;
const RAYS: usize = 8;
const RING_STEP: f32 = 180.0 / (RINGS - 1) as f32;
/// The rays of a ring that a covered ring has at least.
const COVERED: usize = 6;
/// The fewest rings of a shade.
const RINGS_AT_LEAST: usize = 2;
/// The part of all directions from which on an object is closed.
const CLOSED: f32 = 0.8;
/// A hit nearer than this is a quad at the light itself, as the marker of a flame.
const NEAR: f32 = 0.01;
/// A ray on the edge of two triangles meets them both, and not none by the rounding.
const EDGE: f32 = 1e-4;
/// A material that emits this much of a channel glows.
const GLOW: f32 = 0.5;
/// The object stands upright: the least cosine of its tilt.
const UPRIGHT: f32 = 0.9;
/// The most triangles that are read of an object.
const TRIANGLES: usize = 1 << 15;
const ALPHA_BLEND: u16 = 1;

/// The shade of a lamp. The default has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shade {
    /// The degrees from straight up, and from straight down, that are covered.
    pub top: u8,
    pub bottom: u8,
    /// How far the covering parts are from the light, in world units: they keep their light.
    pub size: u8,
}

impl Shade {
    /// The word of the stream ([`crate::stream_records::tag::WORLD_LIGHTS`]).
    pub fn word(self) -> u32 {
        u32::from(self.top) | u32::from(self.bottom) << 8 | u32::from(self.size) << 16
    }
}

type Point = [f32; 3];

fn sub(a: Point, b: Point) -> Point {
    core::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The nearest hit of each ray from the light, which is at the origin.
struct Rays {
    directions: [[Point; RAYS]; RINGS],
    hits: [[f32; RAYS]; RINGS],
}

impl Rays {
    fn new() -> Self {
        let directions = core::array::from_fn(|ring| {
            let (down, up) = (ring as f32 * RING_STEP).to_radians().sin_cos();
            core::array::from_fn(|ray| {
                // Each second ring is turned by half a step.
                let turn = (ray as f32 + 0.5 * (ring % 2) as f32) * core::f32::consts::TAU / RAYS as f32;
                [down * turn.cos(), down * turn.sin(), up]
            })
        });
        Self {
            directions,
            hits: [[f32::INFINITY; RAYS]; RINGS],
        }
    }

    fn add(&mut self, corners: [Point; 3]) {
        let [a, b, c] = corners;
        let (first, last) = rings_of(corners);
        let (e, f) = (sub(b, a), sub(c, a));
        for ring in first..=last {
            for ray in 0..RAYS {
                let d = self.directions[ring][ray];
                let p = cross(d, f);
                let det = dot(e, p);
                if det.abs() < 1e-6 {
                    continue;
                }
                let t = [-a[0], -a[1], -a[2]];
                let u = dot(t, p) / det;
                let q = cross(t, e);
                let v = dot(d, q) / det;
                let distance = dot(f, q) / det;
                if u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE && distance > NEAR {
                    let hit = &mut self.hits[ring][ray];
                    *hit = hit.min(distance);
                }
            }
        }
    }

    fn shade(&self) -> Shade {
        let count = |ring: usize| self.hits[ring].iter().filter(|hit| hit.is_finite()).count();
        let (mut covered, mut all) = (0.0, 0.0);
        for ring in 0..RINGS {
            let share = (ring as f32 * RING_STEP).to_radians().sin();
            covered += share * count(ring) as f32 / RAYS as f32;
            all += share;
        }
        if covered > CLOSED * all {
            return Shade::default();
        }
        let from_end = |ring_of: &dyn Fn(usize) -> usize| {
            let rings = (0..RINGS).take_while(|&i| count(ring_of(i)) >= COVERED).count();
            if rings < RINGS_AT_LEAST {
                return (0, 0.0);
            }
            let size = (0..rings)
                .flat_map(|i| self.hits[ring_of(i)])
                .filter(|hit| hit.is_finite())
                .fold(0.0, f32::max);
            // The edge is between the last covered ring and the next one.
            (((rings as f32 - 0.5) * RING_STEP) as u8, size)
        };
        let (top, top_size) = from_end(&|i| i);
        let (bottom, bottom_size) = from_end(&|i| RINGS - 1 - i);
        Shade {
            top,
            bottom,
            size: top_size.max(bottom_size).ceil().min(255.0) as u8,
        }
    }
}

/// The first and the last ring that a triangle can meet: those within the angle of its farthest
/// corner about its middle.
fn rings_of(corners: [Point; 3]) -> (usize, usize) {
    const ALL: (usize, usize) = (0, RINGS - 1);
    let middle: Point = core::array::from_fn(|i| (corners[0][i] + corners[1][i] + corners[2][i]) / 3.0);
    let length = dot(middle, middle).sqrt();
    if length < 1e-3 {
        return ALL;
    }
    let mut least = 1.0f32;
    for corner in corners {
        let far = dot(corner, corner).sqrt();
        if far < 1e-3 {
            return ALL;
        }
        least = least.min(dot(middle, corner) / (length * far));
    }
    // A wide triangle has no such cone.
    if least < 0.1 {
        return ALL;
    }
    let angle = least.acos().to_degrees();
    let polar = (middle[2] / length).clamp(-1.0, 1.0).acos().to_degrees();
    let ring = |degrees: f32| (degrees / RING_STEP).clamp(0.0, (RINGS - 1) as f32);
    (ring(polar - angle).floor() as usize, ring(polar + angle).ceil() as usize)
}

/// The shade of the light in the object with the scene node `node`. [`None`] for an object that does
/// not stand upright: its angles are not those of the others of its kind.
///
/// # Safety
///
/// `light` is a live `NiLight` below the live node `node`, whose world transforms are up to date, on
/// the main thread.
pub unsafe fn read(node: usize, light: usize) -> Option<Shade> {
    if rd::<[Point; 3]>(node, AV::worldTransform_rotation)[2][2] < UPRIGHT {
        return None;
    }
    let place: Point = rd(light, AV::worldTransform_translation);
    let mut shapes = Vec::new();
    crate::cell_casts::shapes_under(node, 0, &mut shapes);
    let mut rays = Rays::new();
    let mut read = 0;
    for (shape, kind) in shapes {
        if kind != DRAW_SHAPE || rd::<usize>(shape, G::skinInstance) != 0 || lets_light_through(shape) {
            continue;
        }
        let data: usize = rd(shape, G::spModelData);
        if data == 0 {
            continue;
        }
        let vertices: usize = rd(data, DATA::vertices);
        let list: usize = rd(data, DATA::pusTriList);
        let count = rd::<u16>(data, DATA::vertexCount);
        let triangles = rd::<u16>(data, DATA::triangleCount) as usize;
        read += triangles;
        if vertices == 0 || list == 0 || read > TRIANGLES {
            continue;
        }
        let rotation: [Point; 3] = rd(shape, AV::worldTransform_rotation);
        let translation: Point = rd(shape, AV::worldTransform_translation);
        let scale: f32 = rd(shape, AV::worldTransform_scale);
        let from_light = |index: u16| -> Point {
            let p: Point = rd(vertices, usize::from(index) * core::mem::size_of::<Point>());
            core::array::from_fn(|i| dot(rotation[i], p) * scale + translation[i] - place[i])
        };
        for i in 0..triangles {
            let corners: [u16; 3] = rd(list, i * core::mem::size_of::<[u16; 3]>());
            if corners.iter().all(|&corner| corner < count) {
                rays.add(corners.map(from_light));
            }
        }
    }
    Some(rays.shade())
}

/// The shape glows by itself, or blends.
///
/// # Safety
///
/// `shape` is a live `NiGeometry`.
unsafe fn lets_light_through(shape: usize) -> bool {
    let state: usize = rd(shape, G::spPropertyState);
    if state == 0 {
        return false;
    }
    let alpha: usize = rd(state, PS::propAlpha);
    let material: usize = rd(state, PS::propMaterial);
    (alpha != 0 && rd::<u16>(alpha, ALPHA::flags) & ALPHA_BLEND != 0)
        || (material != 0
            && rd::<Point>(material, MATERIAL::emissive)
                .iter()
                .any(|&channel| channel >= GLOW))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall round the light from one angle to another, both from straight up, `radius` away.
    fn wall(rays: &mut Rays, from: f32, to: f32, radius: f32) {
        let at = |degrees: f32, turn: usize| -> Point {
            let (down, up) = degrees.to_radians().sin_cos();
            let (y, x) = (turn as f32 * core::f32::consts::TAU / 16.0).sin_cos();
            [radius * down * x, radius * down * y, radius * up]
        };
        let steps = ((to - from) / 5.0) as usize;
        for i in 0..steps {
            let (a, b) = (from + i as f32 * 5.0, from + (i + 1) as f32 * 5.0);
            for turn in 0..16 {
                rays.add([at(a, turn), at(b, turn), at(b, turn + 1)]);
                rays.add([at(a, turn), at(b, turn + 1), at(a, turn + 1)]);
            }
        }
    }

    fn shade_of(walls: &[(f32, f32)]) -> Shade {
        let mut rays = Rays::new();
        walls.iter().for_each(|&(from, to)| wall(&mut rays, from, to, 20.0));
        rays.shade()
    }

    #[test]
    fn a_shade_has_the_angles_that_it_covers() {
        let near = |a: u8, b: f32| (f32::from(a) - b).abs() <= RING_STEP;
        // The bowl of a brazier, a hanging shade, a lantern with two caps.
        let bowl = shade_of(&[(110.0, 180.0)]);
        assert!(bowl.top == 0 && near(bowl.bottom, 70.0), "{bowl:?}");
        assert!((18..=21).contains(&bowl.size), "{bowl:?}");
        let hanging = shade_of(&[(0.0, 80.0)]);
        assert!(near(hanging.top, 80.0) && hanging.bottom == 0, "{hanging:?}");
        let lantern = shade_of(&[(0.0, 50.0), (140.0, 180.0)]);
        assert!(near(lantern.top, 50.0) && near(lantern.bottom, 40.0), "{lantern:?}");
    }

    #[test]
    fn an_open_and_a_closed_object_have_none() {
        assert_eq!(shade_of(&[]), Shade::default());
        assert_eq!(shade_of(&[(0.0, 180.0)]), Shade::default());
        // A band at the sides covers neither end.
        assert_eq!(shade_of(&[(60.0, 120.0)]), Shade::default());
        // A thin post on one side.
        let mut rays = Rays::new();
        rays.add([[20.0, -1.0, 30.0], [20.0, 1.0, 30.0], [20.0, 0.0, -30.0]]);
        assert_eq!(rays.shade(), Shade::default());
    }

    #[test]
    fn a_triangle_tests_each_ring_that_it_meets() {
        // The same walls with every ring tested.
        let mut culled = Rays::new();
        wall(&mut culled, 30.0, 95.0, 12.0);
        for ring in 0..RINGS {
            let angle = ring as f32 * RING_STEP;
            let hits = culled.hits[ring].iter().filter(|hit| hit.is_finite()).count();
            if angle > 32.0 && angle < 93.0 {
                assert_eq!(hits, RAYS, "{angle}");
            } else if !(28.0..=97.0).contains(&angle) {
                assert_eq!(hits, 0, "{angle}");
            }
        }
    }

    #[test]
    fn the_word_holds_the_three() {
        let shade = Shade {
            top: 55,
            bottom: 32,
            size: 21,
        };
        assert_eq!(shade.word(), 55 + 32 * 256 + 21 * 65536);
    }
}
