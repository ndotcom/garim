// SPDX-License-Identifier: GPL-3.0-or-later
//! A singular value decomposition of a 3x3 matrix by one-sided Jacobi, and
//! the rotation nearest to a matrix, for the pose solver's Procrustes step.
//!
//! Garim's own code: MediaPipe uses Eigen's two-sided Jacobi SVD, which has
//! no Rust port among the projects read, and a linear-algebra crate would be
//! a new dependency for one 3x3 factorisation. One-sided Jacobi is the
//! textbook method for small matrices (Demmel and Veselić, "Jacobi's method
//! is more accurate than QR", 1992; Golub and Van Loan, section 8.6.3); its
//! stopping tolerance, stopping rule and sweep cap are LAPACK's
//! (`sgesvj.f` and `INSTALL/slamch.f` at v3.12.0), not invented here.
//! Only `+ - * /` and `sqrt`, so the arithmetic is the same on every system.

type Mat3 = [[f32; 3]; 3];
type Vec3 = [f32; 3];

/// LAPACK's rotation threshold on the cosine between two columns:
/// `CTOL * EPSLN` with `CTOL = sqrt(M)` (M = 3 rows, `sgesvj.f` L445, L464)
/// and `EPSLN = SLAMCH('E')`, half of `f32::EPSILON` under rounding
/// (`slamch.f` L102).
const TOL: f32 = 1.732_050_8 * (f32::EPSILON * 0.5);
/// Above this `|theta|`, LAPACK takes the tangent as `0.5 / theta` so that
/// `theta²` never overflows: `BIGTHETA = 1 / sqrt(EPSLN)` (`sgesvj.f` L462,
/// L911-913), 2^12 exactly.
const BIG_THETA: f32 = 4096.0;
/// LAPACK's sweep cap, `NSWEEP = 30` (`sgesvj.f` L343). Measured: at most 4
/// sweeps on MediaPipe's landmarks of the fixtures.
const MAX_SWEEPS: usize = 30;

/// `A = U * diag(singular) * Vᵀ`, all matrices row-major, the singular
/// vectors in the columns of `u` and `v`.
pub(crate) struct Svd3 {
    pub(crate) u: Mat3,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the pose solver needs only U and V; the tests check the values"
        )
    )]
    pub(crate) singular: Vec3,
    pub(crate) v: Mat3,
}

/// One-sided Jacobi on a 3x3 matrix, by LAPACK's criterion: a pair of
/// columns p, q is rotated when `|a_p · a_q| > TOL * |a_p| * |a_q|`
/// (`sgesvj.f` L860-894: the test is on the cosine between the columns).
/// It stops after a sweep that rotated none of its three pairs (L786, L656,
/// L1494) and after at most 30 sweeps in any case; LAPACK's second early
/// exit (L1488-1491) is left out, as it only stops sooner. The tangent is
/// LAPACK's: from `theta`, with `t = 0.5 / theta` when `|theta|` exceeds
/// `BIG_THETA`; a pair with a zero column is not rotated.
///
/// Every entry is first divided by the largest absolute entry (never
/// multiplied by its reciprocal, which overflows for a subnormal) and the
/// singular values multiplied back, so the largest column's squares neither
/// overflow nor underflow; a zero matrix skips the sweeps.
///
/// Singular values are non-negative and sorted descending. `v` is
/// orthonormal by construction. With s1 >= s2 >= s3: u1 is the normalised
/// first column of A*V when `s1 > 0`, else (1, 0, 0); u2 is the normalised
/// second column when `s2 > TOL * s1`, else `e_k × u1` normalised, k the
/// axis of u1's smallest absolute component (the lowest index on a tie); u3
/// is always `u1 × u2`, so det(U) = +1; then v3 is negated when
/// `(A * v3) · u3 < 0`, so that A = U * diag(s) * Vᵀ also for a matrix of
/// negative determinant. All of this is computed on the scaled matrix.
///
/// For every finite input `u` and `v` are finite; a singular value is
/// infinite only when it exceeds `f32::MAX` after multiplying back. A pose
/// built from a factorisation that did not converge is refused by
/// `FacePose::new`.
pub(crate) fn svd3(a: Mat3) -> Svd3 {
    svd3_counting(a).0
}

/// [`svd3`] and the number of sweeps it ran.
fn svd3_counting(a: Mat3) -> (Svd3, usize) {
    let largest = a
        .iter()
        .flatten()
        .fold(0.0_f32, |m, x| if x.abs() > m { x.abs() } else { m });
    // Columns of the scaled matrix; a zero matrix stays zero (no 0 / 0).
    let scaled: [Vec3; 3] = if largest > 0.0 {
        [0, 1, 2].map(|j| [a[0][j] / largest, a[1][j] / largest, a[2][j] / largest])
    } else {
        [[0.0; 3]; 3]
    };
    let mut w = scaled;
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let sweeps = if largest > 0.0 {
        sweep(&mut w, &mut v)
    } else {
        0
    };
    let mut s = w.map(|c| dot(c, c).sqrt());
    sort_descending(&mut s, &mut w, &mut v);
    let u = left_vectors(&w, &s);
    if dot(times(&scaled, v[2]), u[2]) < 0.0 {
        v[2] = v[2].map(|x| -x);
    }
    let svd = Svd3 {
        u: from_columns(&u),
        singular: s.map(|x| x * largest),
        v: from_columns(&v),
    };
    (svd, sweeps)
}

/// Sweeps over the three column pairs until one rotates none, at most
/// [`MAX_SWEEPS`] times; returns the number run. `w` holds A*V's columns,
/// `v` V's.
fn sweep(w: &mut [Vec3; 3], v: &mut [Vec3; 3]) -> usize {
    for done in 1..=MAX_SWEEPS {
        let mut rotated = false;
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            rotated |= rotate_pair(w, v, p, q);
        }
        if !rotated {
            return done;
        }
    }
    MAX_SWEEPS
}

/// One Jacobi rotation of columns p and q when they are further from
/// orthogonal than [`TOL`]; `false` when the pair is left as it is.
fn rotate_pair(w: &mut [Vec3; 3], v: &mut [Vec3; 3], p: usize, q: usize) -> bool {
    let (alpha, beta, gamma) = (dot(w[p], w[p]), dot(w[q], w[q]), dot(w[p], w[q]));
    if !(alpha > 0.0 && beta > 0.0 && gamma.abs() > TOL * alpha.sqrt() * beta.sqrt()) {
        return false;
    }
    let theta = (beta - alpha) / (2.0 * gamma);
    let t = if theta.abs() > BIG_THETA {
        0.5 / theta
    } else {
        let sign = if theta >= 0.0 { 1.0 } else { -1.0 };
        sign / (theta.abs() + (1.0 + theta * theta).sqrt())
    };
    let c = 1.0 / (1.0 + t * t).sqrt();
    let s = c * t;
    for m in [w, v] {
        let (mp, mq) = (m[p], m[q]);
        m[p] = [0, 1, 2].map(|i| c * mp[i] - s * mq[i]);
        m[q] = [0, 1, 2].map(|i| s * mp[i] + c * mq[i]);
    }
    true
}

/// Sorts the singular values descending with plain comparisons, moving the
/// columns of `w` and `v` with them.
fn sort_descending(s: &mut Vec3, w: &mut [Vec3; 3], v: &mut [Vec3; 3]) {
    for (i, j) in [(0, 1), (1, 2), (0, 1)] {
        if s[i] < s[j] {
            s.swap(i, j);
            w.swap(i, j);
            v.swap(i, j);
        }
    }
}

/// U's columns from A*V's sorted columns `w` and their norms `s`, as
/// [`svd3`] states.
fn left_vectors(w: &[Vec3; 3], s: &Vec3) -> [Vec3; 3] {
    let u1 = if s[0] > 0.0 {
        w[0].map(|x| x / s[0])
    } else {
        [1.0, 0.0, 0.0]
    };
    let u2 = if s[1] > TOL * s[0] {
        w[1].map(|x| x / s[1])
    } else {
        let mut k = 0;
        for i in [1, 2] {
            if u1[i].abs() < u1[k].abs() {
                k = i;
            }
        }
        let mut axis = [0.0; 3];
        axis[k] = 1.0;
        let c = cross(axis, u1);
        let n = dot(c, c).sqrt();
        c.map(|x| x / n)
    };
    [u1, u2, cross(u1, u2)]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The matrix with columns `columns`, times `x`.
fn times(columns: &[Vec3; 3], x: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| columns[0][i] * x[0] + columns[1][i] * x[1] + columns[2][i] * x[2])
}

fn from_columns(columns: &[Vec3; 3]) -> Mat3 {
    [0, 1, 2].map(|i| [columns[0][i], columns[1][i], columns[2][i]])
}

fn determinant(m: &Mat3) -> f32 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// `U * diag(1, 1, d) * Vᵀ` of `design`'s SVD, with d = -1 when
/// det(U) * det(V) < 0: MediaPipe's reflection fix
/// (`procrustes_solver.cc:224-227`), which negates the column of the
/// smallest singular value. With u3 = u1 × u2, det(U) = +1, so d is the
/// sign of det(V).
pub(crate) fn nearest_rotation(design: Mat3) -> Mat3 {
    let Svd3 { u, v, .. } = svd3(design);
    let d = if determinant(&v) < 0.0 { -1.0 } else { 1.0 };
    [0, 1, 2]
        .map(|i| [0, 1, 2].map(|j| u[i][0] * v[j][0] + u[i][1] * v[j][1] + d * u[i][2] * v[j][2]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn column(m: &Mat3, j: usize) -> Vec3 {
        [m[0][j], m[1][j], m[2][j]]
    }

    fn det(m: &Mat3) -> f32 {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    /// Largest entry of `MᵀM - I` in magnitude.
    fn orthonormality_error(m: &Mat3) -> f32 {
        let mut worst = 0.0_f32;
        for i in 0..3 {
            for j in 0..3 {
                let (a, b) = (column(m, i), column(m, j));
                let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                let identity = if i == j { 1.0 } else { 0.0 };
                worst = worst.max((dot - identity).abs());
            }
        }
        worst
    }

    fn assert_orthonormal(svd: &Svd3, what: &str) {
        for (name, m) in [("u", &svd.u), ("v", &svd.v)] {
            assert!(m.iter().flatten().all(|x| x.is_finite()), "{what}: {name}");
            let error = orthonormality_error(m);
            assert!(error <= 1e-6, "{what}: {name} off by {error}");
        }
    }

    /// Largest entry of `A - U diag(s) Vᵀ`, in f64.
    fn reconstruction_error(a: &Mat3, svd: &Svd3) -> f64 {
        let mut worst = 0.0_f64;
        for i in 0..3 {
            for j in 0..3 {
                let mut sum = 0.0_f64;
                for k in 0..3 {
                    sum += f64::from(svd.u[i][k])
                        * f64::from(svd.singular[k])
                        * f64::from(svd.v[j][k]);
                }
                worst = worst.max((f64::from(a[i][j]) - sum).abs());
            }
        }
        worst
    }

    fn max_abs(a: &Mat3) -> f64 {
        a.iter()
            .flatten()
            .fold(0.0, |m: f64, x| m.max(f64::from(x.abs())))
    }

    fn assert_reconstructs(a: &Mat3, what: &str) {
        let svd = svd3(*a);
        let error = reconstruction_error(a, &svd);
        assert!(error <= 1e-5 * max_abs(a), "{what}: off by {error}");
    }

    /// Rotation about a unit-ish axis by the angle whose cosine and sine
    /// are given (test code may use trigonometry).
    fn rotation(axis: Vec3, angle: f32) -> Mat3 {
        let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let [x, y, z] = axis.map(|c| c / n);
        let (s, c) = angle.sin_cos();
        let k = 1.0 - c;
        [
            [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
            [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
            [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
        ]
    }

    fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
        let mut out = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        out
    }

    /// `R1 * diag(s) * R2`: a matrix with known singular values.
    fn with_singular_values(s: Vec3) -> Mat3 {
        let r1 = rotation([1.0, 2.0, 3.0], 0.7);
        let r2 = rotation([-2.0, 0.5, 1.0], 1.9);
        let d = [[s[0], 0.0, 0.0], [0.0, s[1], 0.0], [0.0, 0.0, s[2]]];
        mul(&mul(&r1, &d), &r2)
    }

    #[test]
    fn nearly_rank_deficient_matrix_gives_orthonormal_factors() {
        let a = with_singular_values([1.0, 0.5, 1e-7]);
        let svd = svd3(a);
        assert_orthonormal(&svd, "third 1e-7 of the first");
        assert_reconstructs(&a, "third 1e-7 of the first");
        assert!(svd.singular[2] < 1e-6, "{:?}", svd.singular);
    }

    #[test]
    fn nearly_rank_one_matrix_gives_orthonormal_factors() {
        let a = with_singular_values([1.0, 1e-6, 0.0]);
        let svd = svd3(a);
        assert_orthonormal(&svd, "second 1e-6 of the first, third zero");
        assert_reconstructs(&a, "second 1e-6 of the first, third zero");
        assert!((svd.singular[0] - 1.0).abs() < 1e-6, "{:?}", svd.singular);
    }

    #[test]
    fn huge_and_tiny_finite_matrices_give_finite_orthonormal_factors() {
        let base = with_singular_values([3.0, 2.0, 0.5]);
        let subnormal = [[1e-45, 0.0, 1e-45], [0.0, 1e-45, 0.0], [1e-45, 0.0, 0.0]];
        let mixed = [
            [1e-40, 3e-41, 0.0],
            [0.0, 1e-40, 2e-41],
            [5e-41, 0.0, 1e-40],
        ];
        let cases = [
            ("1e30", base.map(|r| r.map(|x| x * 1e30))),
            ("1e-30", base.map(|r| r.map(|x| x * 1e-30))),
            ("largest entry 1e-45", subnormal),
            ("largest entry 1e-40", mixed),
            ("all f32::MAX", [[f32::MAX; 3]; 3]),
        ];
        for (what, a) in cases {
            let svd = svd3(a);
            assert_orthonormal(&svd, what);
            assert!(svd.singular.iter().all(|s| *s >= 0.0), "{what}");
        }
        for (what, a) in &cases[..2] {
            assert_reconstructs(a, what);
        }
    }

    #[test]
    fn svd_of_a_reflection_reconstructs_it() {
        let flip = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];
        let negative = [[0.3, -1.2, 0.8], [2.0, 0.1, -0.4], [-0.7, 0.9, 1.5]];
        let negative = [negative[1], negative[0], negative[2]];
        assert!(det(&negative) < 0.0);
        for (what, a) in [("diag(1, 1, -1)", flip), ("negative determinant", negative)] {
            let svd = svd3(a);
            assert_orthonormal(&svd, what);
            assert!(det(&svd.u) > 0.0, "{what}: det(U) = +1");
            assert_reconstructs(&a, what);
        }
    }

    #[test]
    fn rank_one_fallback_is_the_stated_vector() {
        // u1 = (1, 0, 0): a tie between axes 1 and 2, the lower is taken:
        // e1 × u1 = (0, 0, -1).
        let svd = svd3([[2.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]]);
        assert_eq!(column(&svd.u, 0), [1.0, 0.0, 0.0]);
        assert_eq!(column(&svd.u, 1), [0.0, 0.0, -1.0]);
        // u1 = (0.6, 0.8, 0): the smallest component is on axis 2:
        // e2 × u1 = (-0.8, 0.6, 0).
        let svd = svd3([[0.6, 0.0, 0.0], [0.8, 0.0, 0.0], [0.0, 0.0, 0.0]]);
        let u2 = column(&svd.u, 1);
        for (got, want) in u2.iter().zip([-0.8, 0.6, 0.0]) {
            assert!((got - want).abs() < 1e-6, "{u2:?}");
        }
        assert_orthonormal(&svd, "rank one");
    }

    #[test]
    fn svd_stops_within_the_sweep_cap_on_adversarial_input() {
        let cases = [
            [
                [1.0, 1.0 + 1e-7, 1.0],
                [1.0, 1.0, 1.0 - 1e-7],
                [1.0, 1.0, 1.0],
            ],
            [
                [f32::MAX, f32::MIN_POSITIVE, 1.0],
                [1e-38, f32::MAX, 0.0],
                [0.0, 1e-45, f32::MAX],
            ],
            [
                [1.0, 1e-20, 1e-38],
                [1e-20, 1e-38, 1e-45],
                [1e-38, 1e-45, 0.0],
            ],
            [
                [-1.0, 1.0, -1.0],
                [1.0, -1.0, 1.0],
                [-1.0, 1.0, -1.0 + 1e-7],
            ],
        ];
        for a in cases {
            let (svd, sweeps) = svd3_counting(a);
            assert!(sweeps <= MAX_SWEEPS, "{sweeps}");
            assert!(svd.u.iter().chain(&svd.v).flatten().all(|x| x.is_finite()));
            assert!(svd.singular.iter().all(|s| *s >= 0.0));
        }
    }

    #[test]
    fn svd_of_a_diagonal_matrix_returns_its_entries_sorted() {
        let svd = svd3([[2.0, 0.0, 0.0], [0.0, -5.0, 0.0], [0.0, 0.0, 3.0]]);
        assert_eq!(svd.singular, [5.0, 3.0, 2.0]);
        assert_reconstructs(
            &[[2.0, 0.0, 0.0], [0.0, -5.0, 0.0], [0.0, 0.0, 3.0]],
            "diagonal",
        );
    }

    #[test]
    fn rank_deficient_and_zero_matrices_give_orthonormal_factors() {
        let cases = [
            ("zero", [[0.0; 3]; 3]),
            ("rank two", with_singular_values([2.0, 1.0, 0.0])),
            ("rank one", with_singular_values([2.0, 0.0, 0.0])),
            (
                "equal columns",
                [[1.0, 1.0, 1.0], [2.0, 2.0, 2.0], [3.0, 3.0, 3.0]],
            ),
        ];
        for (what, a) in cases {
            let svd = svd3(a);
            assert_orthonormal(&svd, what);
            assert_reconstructs(&a, what);
        }
    }

    #[test]
    fn nearest_rotation_of_a_reflection_has_determinant_one() {
        let flip = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]];
        let skewed = mul(
            &rotation([0.2, 1.0, -0.4], 0.9),
            &[[1.0, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, -0.1]],
        );
        for a in [flip, skewed] {
            let r = nearest_rotation(a);
            assert!((det(&r) - 1.0).abs() < 1e-5, "{}", det(&r));
            assert!(orthonormality_error(&r) < 1e-6);
        }
    }

    fn matrix() -> impl Strategy<Value = Mat3> {
        let entry = (-1000.0_f32..1000.0, -6_i32..6).prop_map(|(x, e)| x * 10f32.powi(e));
        proptest::array::uniform3(proptest::array::uniform3(entry))
    }

    proptest! {
        #[test]
        fn svd_factors_are_orthonormal(a in matrix()) {
            assert_orthonormal(&svd3(a), "random");
        }

        #[test]
        fn svd_reconstructs_the_matrix(a in matrix()) {
            let svd = svd3(a);
            let error = reconstruction_error(&a, &svd);
            prop_assert!(error <= 1e-5 * max_abs(&a), "off by {}", error);
        }

        #[test]
        fn singular_values_are_non_negative_and_descending(a in matrix()) {
            let s = svd3(a).singular;
            prop_assert!(s[0] >= s[1] && s[1] >= s[2] && s[2] >= 0.0, "{:?}", s);
        }

        #[test]
        fn nearest_rotation_of_a_rotation_is_itself(
            axis in proptest::array::uniform3(-1.0_f32..1.0),
            angle in -3.1_f32..3.1,
        ) {
            prop_assume!(axis.iter().map(|c| c * c).sum::<f32>() > 1e-3);
            let r = rotation(axis, angle);
            let nearest = nearest_rotation(r);
            for (got, want) in nearest.iter().flatten().zip(r.iter().flatten()) {
                prop_assert!((got - want).abs() < 2e-6, "{:?} {:?}", nearest, r);
            }
        }
    }
}
