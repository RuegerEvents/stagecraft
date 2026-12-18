//! Neutral standing figure. Each row describes a cross section in mm,
//! from the sole to the crown. The audience is towards negative Y.
use glam::Vec3;
use stagecraft_gdtf::Mesh;

fn loft(mesh: &mut Mesh, side: f32, rows: &[[f32; 5]]) {
    const SIDES: usize = 24;
    let base = mesh.positions.len() as u32;
    for (r, section) in rows.iter().enumerate() {
        let [z, x, y, w, d] = *section;
        for i in 0..SIDES {
            let (s, c) = (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
            let point = |[z, x, y, w, d]: [f32; 5]| Vec3::new(side * x + c * w, y + s * d, z);
            let across = Vec3::new(-w * s, d * c, 0.);
            let along = point(rows[(r + 1).min(rows.len() - 1)]) - point(rows[r.saturating_sub(1)]);
            mesh.positions.push([side * x + c * w, y + s * d, z]);
            mesh.normals.push(across.cross(along).normalize_or_zero().to_array());
            if r > 0 {
                let a = base + ((r - 1) * SIDES + i) as u32;
                let b = base + ((r - 1) * SIDES + (i + 1) % SIDES) as u32;
                let n = SIDES as u32;
                mesh.indices.extend([a, b, a + n, b, b + n, a + n]);
            }
        }
    }
    let top = base + ((rows.len() - 1) * SIDES) as u32;
    for i in 1..SIDES as u32 - 1 {
        mesh.indices.extend([base, base + i + 1, base + i, top, top + i, top + i + 1]);
    }
}

pub fn mannequin() -> Mesh {
    let mut m = Mesh::default();
    for sign in [-1., 1.] {
        loft(
            &mut m,
            sign,
            &[
                [0., 118., -62., 54., 137.],
                [23., 118., -62., 55., 137.],
                [56., 118., -58., 55., 125.],
                [99., 118., 0., 42., 58.],
                [138., 117., 0., 39., 46.],
                [308., 107., 17., 60., 73.],
                [419., 100., 5., 56., 63.],
                [500., 96., -9., 55., 67.],
                [642., 88., 0., 74., 86.],
                [812., 82., 0., 89., 105.],
                [943., 81., 4., 85., 104.],
            ],
        );
        loft(
            &mut m,
            sign,
            &[
                [746., 243., -56., 9., 14.],
                [785., 244., -54., 24., 47.],
                [870., 245., -49., 29., 51.],
                [917., 247., -34., 25., 33.],
                [1068., 248., -4., 48., 54.],
                [1140., 242., 15., 41., 51.],
                [1250., 228., 10., 51., 60.],
                [1388., 210., 3., 59., 67.],
                [1448., 193., -2., 56., 60.],
                [1490., 174., -4., 18., 30.],
            ],
        );
    }
    loft(
        &mut m,
        0.,
        &[
            [823., 0., 0., 130., 88.],
            [917., 0., 4., 175., 121.],
            [990., 0., 0., 167., 115.],
            [1082., 0., -5., 154., 104.],
            [1150., 0., -6., 156., 107.],
            [1355., 0., -9., 193., 123.],
            [1426., 0., -3., 211., 108.],
            [1472., 0., 1., 193., 93.],
            [1518., 0., 0., 72., 66.],
            [1550., 0., 0., 59., 59.],
            [1600., 0., 0., 60., 66.],
        ],
    );
    loft(
        &mut m,
        0.,
        &[
            [1552., 0., -63., 32., 30.],
            [1578., 0., -35., 66., 72.],
            [1630., 0., -15., 82., 98.],
            [1702., 0., -5., 89., 107.],
            [1743., 0., 1., 83., 100.],
            [1778., 0., 4., 63., 76.],
            [1795., 0., 3., 33., 42.],
            [1800., 0., 2., 4., 6.],
        ],
    );
    loft(&mut m, 0., &[[1621., 0., -109., 14., 14.], [1639., 0., -117., 15., 18.], [1680., 0., -104., 7., 9.]]);
    m
}

#[cfg(test)]
mod tests {
    #[test]
    fn scale_and_indices() {
        let m = super::mannequin();
        let (low, high) = m.bounds().unwrap();
        assert_eq!((low.z, high.z), (0., 1800.));
        assert!(high.x - low.x < 620.);
        assert!(m.indices.iter().all(|i| (*i as usize) < m.positions.len()));
        assert!(m.normals.iter().all(|v| glam::Vec3::from(*v).is_normalized()));
    }
}
