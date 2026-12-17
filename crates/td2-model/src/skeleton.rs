use crate::{Bone, Error, Result};

type Matrix = [f32; 16];

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn determinant(m: &Matrix) -> f32 {
    m[0] * (m[5] * m[10] - m[6] * m[9]) - m[4] * (m[1] * m[10] - m[2] * m[9])
        + m[8] * (m[1] * m[6] - m[2] * m[5])
}

pub(crate) fn check_affine(m: &Matrix) -> Result<()> {
    if !m.iter().all(|v| v.is_finite()) || [m[3], m[7], m[11], m[15]] != [0., 0., 0., 1.] {
        return Err(Error::Invalid("non-affine joint transform"));
    }
    let det = determinant(m);
    if !det.is_finite() || det == 0. {
        return Err(Error::Invalid("singular joint transform"));
    }
    Ok(())
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|k| {
        let row = k % 4;
        let col = k / 4;
        (0..4).map(|j| a[4 * j + row] * b[4 * col + j]).sum()
    })
}

// Pick the largest component first so a rotation by pi never divides by w.
fn quaternion(m: &Matrix) -> [f32; 4] {
    let trace = m[0] + m[5] + m[10];
    let mut q = if trace > 0. {
        [m[6] - m[9], m[8] - m[2], m[1] - m[4], 1. + trace]
    } else if m[0] >= m[5] && m[0] >= m[10] {
        [
            1. + m[0] - m[5] - m[10],
            m[1] + m[4],
            m[2] + m[8],
            m[6] - m[9],
        ]
    } else if m[5] >= m[10] {
        [
            m[1] + m[4],
            1. - m[0] + m[5] - m[10],
            m[6] + m[9],
            m[8] - m[2],
        ]
    } else {
        [
            m[2] + m[8],
            m[6] + m[9],
            1. - m[0] - m[5] + m[10],
            m[1] - m[4],
        ]
    };
    let norm = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    for v in &mut q {
        *v /= norm;
    }
    q
}

pub(crate) fn bone(
    name: String,
    matrix: Matrix,
    parent: Option<usize>,
    bones: &[Bone],
) -> Result<Bone> {
    check_affine(&matrix)?;
    let mut basis = matrix;
    let mut scale = [0.; 3];
    let mirrored = determinant(&matrix) < 0.;
    for (index, axis) in basis[..12].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let size = dot(axis, axis).sqrt();
        if !size.is_finite() || size == 0. {
            return Err(Error::Invalid("joint scale"));
        }
        scale[index] = if index == 0 && mirrored { -size } else { size };
        for component in &mut axis[..3] {
            *component /= scale[index];
        }
    }
    if [(0, 4), (0, 8), (4, 8)]
        .iter()
        .any(|&(i, j)| dot(&basis[i..], &basis[j..]).abs() > 1e-4)
    {
        return Err(Error::Unsupported("joint shear"));
    }
    let translation = [matrix[12], matrix[13], matrix[14]];
    let rotation = quaternion(&basis);

    // Invert T*R*S for joints absent from all mesh bind palettes. Keep
    // this calculation independent of the mesh-specific bind data.
    let mut inverse = [0.; 16];
    for row in 0..3 {
        for col in 0..3 {
            inverse[col * 4 + row] = basis[row * 4 + col] / scale[row];
        }
        inverse[12 + row] = -dot(&basis[row * 4..], &translation) / scale[row];
    }
    inverse[15] = 1.;
    let inverse_bind = if let Some(index) = parent {
        let ancestor = bones
            .get(index)
            .ok_or(Error::Invalid("joint parent order"))?;
        multiply(&inverse, &ancestor.inverse_bind)
    } else {
        inverse
    };
    check_affine(&inverse_bind)?;
    Ok(Bone {
        name,
        parent,
        translation,
        rotation,
        scale,
        inverse_bind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_rotation_scale_and_hierarchy_round_trip() {
        let parent = [
            0., 2., 0., 0., -3., 0., 0., 0., 0., 0., 4., 0., 1., 2., 3., 1.,
        ];
        let child = [
            1., 0., 0., 0., 0., -1., 0., 0., 0., 0., -1., 0., 0., 1., 0., 1.,
        ];
        let a = bone("a".into(), parent, None, &[]).unwrap();
        assert_eq!(a.scale, [2., 3., 4.]);
        assert!((a.rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        let b = bone("b".into(), child, Some(0), &[a]).unwrap();
        assert_eq!(b.rotation, [1., 0., 0., 0.]);
        let rest = multiply(&multiply(&parent, &child), &b.inverse_bind);
        for (k, v) in rest.iter().enumerate() {
            let expected = if k % 5 == 0 { 1. } else { 0. };
            assert!((v - expected).abs() < 1e-5);
        }
    }
}
