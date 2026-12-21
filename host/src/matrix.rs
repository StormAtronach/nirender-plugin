//! The matrices of Direct3D: 16 numbers, row after row, a row vector times the matrix (`v a b`
//! is `v (a b)`). One home for the product, the inverse and the planes of a view, which the
//! helper and render-link (MGE XE's 64-bit renderer) share.

/// `a * b` for two matrices of Direct3D, row after row (row vectors: `v a b`).
pub fn multiply(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    core::array::from_fn(|i| {
        let (row, column) = (i / 4, i % 4);
        (0..4).map(|k| a[row * 4 + k] * b[k * 4 + column]).sum()
    })
}

/// `a * b` for two matrices with the layout of Direct3D, in f64.
pub fn multiply64(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    core::array::from_fn(|i| (0..4).map(|k| a[i / 4 * 4 + k] * b[k * 4 + i % 4]).sum())
}

/// The inverse of a matrix with the layout of Direct3D, in f64, or `None` when it has none (a
/// determinant under 1e-30): the cofactor expansion by 2 by 2 minors.
pub fn inverse64(m: &[f64; 16]) -> Option<[f64; 16]> {
    let at = |row: usize, column: usize| m[row * 4 + column];
    let s0 = at(0, 0) * at(1, 1) - at(1, 0) * at(0, 1);
    let s1 = at(0, 0) * at(1, 2) - at(1, 0) * at(0, 2);
    let s2 = at(0, 0) * at(1, 3) - at(1, 0) * at(0, 3);
    let s3 = at(0, 1) * at(1, 2) - at(1, 1) * at(0, 2);
    let s4 = at(0, 1) * at(1, 3) - at(1, 1) * at(0, 3);
    let s5 = at(0, 2) * at(1, 3) - at(1, 2) * at(0, 3);
    let c5 = at(2, 2) * at(3, 3) - at(3, 2) * at(2, 3);
    let c4 = at(2, 1) * at(3, 3) - at(3, 1) * at(2, 3);
    let c3 = at(2, 1) * at(3, 2) - at(3, 1) * at(2, 2);
    let c2 = at(2, 0) * at(3, 3) - at(3, 0) * at(2, 3);
    let c1 = at(2, 0) * at(3, 2) - at(3, 0) * at(2, 2);
    let c0 = at(2, 0) * at(3, 1) - at(3, 0) * at(2, 1);
    let determinant = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
    if determinant.abs() < 1e-30 {
        return None;
    }
    let d = 1.0 / determinant;
    Some([
        (at(1, 1) * c5 - at(1, 2) * c4 + at(1, 3) * c3) * d,
        (-at(0, 1) * c5 + at(0, 2) * c4 - at(0, 3) * c3) * d,
        (at(3, 1) * s5 - at(3, 2) * s4 + at(3, 3) * s3) * d,
        (-at(2, 1) * s5 + at(2, 2) * s4 - at(2, 3) * s3) * d,
        (-at(1, 0) * c5 + at(1, 2) * c2 - at(1, 3) * c1) * d,
        (at(0, 0) * c5 - at(0, 2) * c2 + at(0, 3) * c1) * d,
        (-at(3, 0) * s5 + at(3, 2) * s2 - at(3, 3) * s1) * d,
        (at(2, 0) * s5 - at(2, 2) * s2 + at(2, 3) * s1) * d,
        (at(1, 0) * c4 - at(1, 1) * c2 + at(1, 3) * c0) * d,
        (-at(0, 0) * c4 + at(0, 1) * c2 - at(0, 3) * c0) * d,
        (at(3, 0) * s4 - at(3, 1) * s2 + at(3, 3) * s0) * d,
        (-at(2, 0) * s4 + at(2, 1) * s2 - at(2, 3) * s0) * d,
        (-at(1, 0) * c3 + at(1, 1) * c1 - at(1, 2) * c0) * d,
        (at(0, 0) * c3 - at(0, 1) * c1 + at(0, 2) * c0) * d,
        (-at(3, 0) * s3 + at(3, 1) * s1 - at(3, 2) * s0) * d,
        (at(2, 0) * s3 - at(2, 1) * s1 + at(2, 2) * s0) * d,
    ])
}

/// The planes of a view in the space of the world (the layout of Direct3D, a row vector
/// times `view * projection`): left, right, bottom, top, near, far, each `(n, d)` with `n`
/// of length 1 and the inside where `n . p + d >= 0`. The product and the planes are in 64
/// bits, and that is the fix: the far plane of a perspective is the difference of two columns
/// that differ by about near / far, and in 32 bits that difference was lost to the rounding of
/// the world's coordinates in the product far from the origin of the world (a far plane of
/// 7168 between 7038 and 7299 at Narsis). What stays is the rounding of the 32-bit
/// projection's own near / far term: a few units, the same everywhere (7170.75 for 7168).
pub fn view_planes(view: &[f32; 16], projection: &[f32; 16]) -> [[f32; 4]; 6] {
    planes64(&multiply64(&view.map(f64::from), &projection.map(f64::from)))
}

/// The planes of [`view_planes`] from the product `view * projection` itself, in 64 bits.
pub fn planes64(m: &[f64; 16]) -> [[f32; 4]; 6] {
    let col = |c: usize| [m[c], m[4 + c], m[8 + c], m[12 + c]];
    let (c0, c1, c2, c3) = (col(0), col(1), col(2), col(3));
    let add = |a: [f64; 4], b: [f64; 4], sign: f64| {
        [a[0] + sign * b[0], a[1] + sign * b[1], a[2] + sign * b[2], a[3] + sign * b[3]]
    };
    let raw = [
        add(c3, c0, 1.0),
        add(c3, c0, -1.0),
        add(c3, c1, 1.0),
        add(c3, c1, -1.0),
        c2,
        add(c3, c2, -1.0),
    ];
    raw.map(|p| {
        let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-300);
        [
            (p[0] / length) as f32,
            (p[1] / length) as f32,
            (p[2] / length) as f32,
            (p[3] / length) as f32,
        ]
    })
}

/// The planes of [`planes64`] from a 32-bit product, in 32 bits: for an orthographic view (the
/// layers of a shadow map), whose far plane is not the difference of two columns that differ by
/// about near / far. A view in perspective takes [`view_planes`].
pub fn planes(m: &[f32; 16]) -> [[f32; 4]; 6] {
    let column = |j: usize| [m[j], m[4 + j], m[8 + j], m[12 + j]];
    let add = |a: [f32; 4], b: [f32; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
    let subtract = |a: [f32; 4], b: [f32; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
    let (x, y, z, w) = (column(0), column(1), column(2), column(3));
    let mut planes = [add(w, x), subtract(w, x), add(w, y), subtract(w, y), z, subtract(w, z)];
    for plane in &mut planes {
        let length = (plane[0] * plane[0] + plane[1] * plane[1] + plane[2] * plane[2])
            .sqrt()
            .max(1e-12);
        for value in plane.iter_mut() {
            *value /= length;
        }
    }
    planes
}

/// The planes of a layer of a shadow map ([`planes`], [`planes64`]) with the near one moved
/// `units` toward the light: the cull of casters whose shadow, that long, reaches the layer's box.
/// The four sides are parallel to the light, so only the near plane moves. The caster itself can
/// be outside the box: the unclipped depth draws it at the depth 0.
pub fn toward_light(mut planes: [[f32; 4]; 6], units: f32) -> [[f32; 4]; 6] {
    planes[4][3] += units;
    planes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the near plane moves, by whole units of the world also in a scaled box.
    #[test]
    fn the_near_plane_moves_toward_the_light() {
        // z from 100 to 1100 is the depth 0 to 1.
        let m: [f64; 16] = [
            0.01, 0.0, 0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 0.0, 0.001, 0.0, 0.0, 0.0, -0.1, 1.0,
        ];
        for box_planes in [planes64(&m), planes(&m.map(|v| v as f32))] {
            let moved = toward_light(box_planes, 250.0);
            let at = |p: [f32; 4], z: f32| p[2] * z + p[3];
            assert!(at(box_planes[4], 100.0).abs() < 1e-2);
            assert!(at(moved[4], -150.0).abs() < 1e-2);
            for i in [0, 1, 2, 3, 5] {
                assert_eq!(moved[i], box_planes[i]);
            }
        }
    }

    const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

    /// A scale of 2 then a move by (10, 20, 30), as row vectors take them.
    const SCALE: [f32; 16] = [2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    const MOVE: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0, 30.0, 1.0,
    ];

    /// The inverse times the matrix is the identity.
    #[test]
    fn the_inverse_undoes_the_matrix() {
        let m: [f64; 16] = [
            2.0, 0.5, 0.0, 1.0, -1.0, 3.0, 0.25, 0.0, 0.0, 1.0, 4.0, -2.0, 5.0, -3.0, 1.0, 1.0,
        ];
        let inv = inverse64(&m).expect("an inverse");
        let product = multiply64(&m, &inv);
        for row in 0..4 {
            for column in 0..4 {
                let identity = if row == column { 1.0 } else { 0.0 };
                let value = product[row * 4 + column];
                assert!((value - identity).abs() < 1e-9, "({row}, {column}) {value}");
            }
        }
        assert_eq!(inverse64(&[0.0; 16]), None);
    }

    /// The inverse of a scale and a move is the move back, then the scale back.
    #[test]
    fn the_inverse_of_a_known_matrix() {
        let m = multiply(&SCALE, &MOVE).map(f64::from);
        let inv = inverse64(&m).expect("an inverse");
        let expected = [
            0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, -5.0, -10.0, -15.0, 1.0,
        ];
        for (value, expected) in inv.iter().zip(expected) {
            assert!((value - expected).abs() < 1e-12, "{inv:?}");
        }
    }

    /// `v a b`: the first matrix acts first. A scale then a move takes (1, 1, 1) to (12, 22, 32);
    /// a move then a scale to (22, 42, 62).
    #[test]
    fn the_product_takes_the_first_matrix_first() {
        let point = |m: &[f32; 16]| -> [f32; 3] { core::array::from_fn(|c| (0..4).map(|k| m[k * 4 + c]).sum()) };
        assert_eq!(point(&multiply(&SCALE, &MOVE)), [12.0, 22.0, 32.0]);
        assert_eq!(point(&multiply(&MOVE, &SCALE)), [22.0, 42.0, 62.0]);
        let wide = multiply64(&SCALE.map(f64::from), &MOVE.map(f64::from));
        assert_eq!(wide, multiply(&SCALE, &MOVE).map(f64::from));
        assert_eq!(multiply(&IDENTITY, &MOVE), MOVE);
    }

    /// The planes of an orthographic box from -100 to 100 in x, -50 to 50 in y and 0 to 1000 in
    /// z (Direct3D's depth from 0 to 1), in both precisions.
    #[test]
    fn the_planes_of_a_known_projection() {
        let ortho = [
            0.01, 0.0, 0.0, 0.0, 0.0, 0.02, 0.0, 0.0, 0.0, 0.0, 0.001, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let expected = [
            [1.0, 0.0, 0.0, 100.0],
            [-1.0, 0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0, 50.0],
            [0.0, -1.0, 0.0, 50.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0, 1000.0],
        ];
        for planes in [
            planes(&ortho),
            planes64(&ortho.map(f64::from)),
            view_planes(&IDENTITY, &ortho),
        ] {
            for (plane, expected) in planes.iter().zip(expected) {
                for (value, expected) in plane.iter().zip(expected) {
                    assert!((value - expected).abs() < 1e-3, "{planes:?}");
                }
            }
        }
    }

    /// The near and far planes of a perspective (near 1, far 1001) are at their distances.
    #[test]
    fn the_planes_of_a_perspective() {
        let (near, far) = (1.0f32, 1001.0f32);
        let q = far / (far - near);
        let projection = [
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            q,
            1.0,
            0.0,
            0.0,
            -q * near,
            0.0,
        ];
        let planes = view_planes(&IDENTITY, &projection);
        assert!((planes[4][3] + near).abs() < 1e-3, "{planes:?}");
        assert!((planes[5][3] - far).abs() < 0.1, "{planes:?}");
        for plane in planes {
            let length = (plane[0] * plane[0] + plane[1] * plane[1] + plane[2] * plane[2]).sqrt();
            assert!((length - 1.0).abs() < 1e-5, "{plane:?}");
        }
    }
}
