//! Geometry for the generic cabinet profiles. Front is local -Y.
//! Front-edge hinges stay coincident while the wedge backs close with splay.
use crate::{MaterialClass as Mat, Mesh, PlanPrim};
use glam::{DAffine3, DVec3 as V};
use stagecraft_core::{
    array::{Array, Model},
    geom,
};

fn corners(profile: &Model) -> [V; 8] {
    let [w, d, h] = profile.size;
    let x = w * 0.49;
    let y = d * 0.5;
    let z = h * 0.5;
    let rear = z - d * (profile.max_splay * 0.5).to_radians().tan();
    [
        V::new(-x, -y, -z),
        V::new(x, -y, -z),
        V::new(x, y, -rear),
        V::new(-x, y, -rear),
        V::new(-x, -y, z),
        V::new(x, -y, z),
        V::new(x, y, rear),
        V::new(-x, y, rear),
    ]
}

fn cabinet(profile: &Model) -> Mesh {
    let mut m = Mesh::empty();
    let [w, d, h] = profile.size;
    let p = corners(profile);
    m.set_material(Mat::Fixture);
    m.quad(p[3], p[2], p[1], p[0]);
    m.quad(p[4], p[5], p[6], p[7]);
    for i in 1..4 {
        let j = (i + 1) % 4;
        m.quad(p[i], p[j], p[j + 4], p[i + 4]);
    }
    super::props::grille(&mut m, p[0], p[1], p[4]);
    m.set_material(Mat::Metal);
    for side in [-1., 1.] {
        let x = side * w * 0.494;
        for y in [-0.44, 0.36] {
            let z = if y < 0. { h * 0.42 } else { h * 0.28 };
            let delta = V::new(w * 0.005, d * 0.035, z);
            let centre = V::new(x, d * y, 0.);
            m.cuboid(centre - delta, centre + delta);
        }
        let grip = V::new(x, 0., 0.);
        m.tube(grip - V::Y * d * 0.18, grip + V::Y * d * 0.18, 5., 8);
    }
    m
}

pub fn mesh(a: &Array) -> Mesh {
    let [w, d, _] = a.profile().size;
    let mut m = Mesh::empty();
    m.set_material(Mat::Metal);
    let sign = if a.flown { -1. } else { 1. };
    let frame = V::Z * (sign * (a.hardware_height() - 34.));
    if a.flown {
        for y in [-0.35, 0.35] {
            let rail = frame + V::Y * (d * y);
            let delta = V::new(w * 0.49, 14., 14.);
            m.cuboid(rail - delta, rail + delta);
            for x in [-0.36, 0.36] {
                m.tube(V::ZERO, rail + V::X * (w * x), 6., 8);
            }
        }
    } else {
        m.tube(V::ZERO, frame, 28., 16);
        let delta = V::new(w * 0.49, d * 0.4, 12.);
        m.cuboid(frame - delta, frame + delta);
    }
    for side in [-1., 1.] {
        let c = frame + V::X * (w * 0.455 * side);
        let delta = V::new(12., d * 0.47, 12.);
        m.cuboid(c - delta, c + delta);
        m.tube(c - V::Y * d * 0.43, V::new(c.x, -d * 0.5, sign * a.hardware_height()), 7., 8);
    }
    let body = cabinet(a.profile());
    for pose in a.poses() {
        m.append(&body.transformed(&geom::placement_to_affine(&pose)));
    }
    m
}

pub(super) fn plan(w: &DAffine3, a: &Array) -> Vec<PlanPrim> {
    let p = corners(a.profile());
    let mut parts: Vec<_> = a
        .poses()
        .into_iter()
        .map(|pose| {
            let frame = geom::placement_to_affine(&pose);
            p.iter().map(|v| frame.transform_point3(*v).as_vec3()).collect()
        })
        .collect();
    let [width, depth, _] = a.profile().size;
    let z = if a.flown { -1. } else { 1. } * (a.hardware_height() - 34.);
    parts.push(vec![
        V::ZERO.as_vec3(),
        V::new(-width * 0.49, -depth * 0.47, z).as_vec3(),
        V::new(width * 0.49, -depth * 0.47, z).as_vec3(),
        V::new(width * 0.49, depth * 0.47, z).as_vec3(),
        V::new(-width * 0.49, depth * 0.47, z).as_vec3(),
    ]);
    crate::gdtf::world_silhouette(&parts, w)
}
