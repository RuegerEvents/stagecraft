use glam::{Mat4, Vec3};
use stagecraft_gdtf::mesh::{FixtureMesh, Mesh};

/// Returns the nearest part hit by a world-space ray.
pub(super) fn pick(mesh: &FixtureMesh, transforms: &[Mat4], origin: Vec3, direction: Vec3) -> Option<usize> {
    if !origin.is_finite() || !direction.is_finite() || direction.length_squared() <= f32::EPSILON {
        return None;
    }

    let mut nearest = f32::INFINITY;
    let mut result = None;
    for (index, part) in mesh.parts.iter().enumerate() {
        let Some(model) = part.mesh.as_deref() else { continue };
        let Some(&world) = transforms.get(index) else { continue };
        if !world.is_finite() || world.determinant().abs() <= f32::EPSILON {
            continue;
        }
        let inverse = world.inverse();
        let local_origin = inverse.transform_point3(origin);
        let local_direction = inverse.transform_vector3(direction);
        if !local_origin.is_finite() || !local_direction.is_finite() {
            continue;
        }
        if let Some(t) = hit_mesh(model, local_origin, local_direction, nearest) {
            nearest = t;
            result = Some(index);
        }
    }
    result
}

fn hit_mesh(mesh: &Mesh, origin: Vec3, direction: Vec3, limit: f32) -> Option<f32> {
    let (lo, hi) = mesh.bounds()?;
    if !lo.is_finite() || !hi.is_finite() || !ray_aabb(origin, direction, lo, hi, limit) {
        return None;
    }
    let mut nearest = limit;
    for tri in mesh.indices.as_chunks::<3>().0 {
        let (Some(a), Some(b), Some(c)) = (
            mesh.positions.get(tri[0] as usize),
            mesh.positions.get(tri[1] as usize),
            mesh.positions.get(tri[2] as usize),
        ) else {
            continue;
        };
        let (a, b, c) = (Vec3::from_array(*a), Vec3::from_array(*b), Vec3::from_array(*c));
        if !a.is_finite() || !b.is_finite() || !c.is_finite() {
            continue;
        }
        if let Some(t) = ray_triangle(origin, direction, a, b, c)
            && t < nearest
        {
            nearest = t;
        }
    }
    (nearest < limit).then_some(nearest)
}

fn ray_aabb(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3, limit: f32) -> bool {
    let (mut near, mut far) = (0.0_f32, limit);
    for axis in 0..3 {
        if d[axis].abs() <= f32::EPSILON {
            if o[axis] < lo[axis] || o[axis] > hi[axis] {
                return false;
            }
        } else {
            let a = (lo[axis] - o[axis]) / d[axis];
            let b = (hi[axis] - o[axis]) / d[axis];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return false;
            }
        }
    }
    far > 0.0
}

// Möller–Trumbore without a facing test, so both sides are selectable.
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if !det.is_finite() || det.abs() <= 1e-8 {
        return None;
    }
    let inv = det.recip();
    let tvec = o - a;
    let u = tvec.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = tvec.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0 && t.is_finite()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_mesh_is_pickable_from_either_side() {
        let session = crate::Session::demo();
        let mesh = session.file.mesh(Some(&session.mode), stagecraft_gdtf::Lod::Default);
        let transforms: Vec<_> = mesh.parts.iter().map(|p| p.instance.world).collect();
        let flat = mesh.flatten();
        let (lo, hi) = flat.bounds().expect("demo mesh bounds");
        let center = (lo + hi) * 0.5;
        let origin = center + Vec3::new(0.0, 0.0, (hi.z - lo.z).max(1.0) * 2.0);
        assert!(pick(&mesh, &transforms, origin, -Vec3::Z).is_some());
        assert!(pick(&mesh, &transforms, origin, Vec3::Z).is_none());
        assert!(pick(&mesh, &transforms, 2. * center - origin, Vec3::Z).is_some());
    }
}
