//! One diffuse bounce from static scenery. A hierarchy in model space
//! keeps first-hit queries independent of camera position and resolution.
use super::{Batch, Light, MASK_SIZE, Mask, Paint};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use stagecraft_gdtf::Mesh;

struct Triangle {
    a: Vec3,
    e: Vec3,
    f: Vec3,
    color: Vec3,
    metal: f32,
    layer: i32,
}
struct Node {
    lo: Vec3,
    hi: Vec3,
    start: usize,
    end: usize,
    // Index following the entire subtree for stack-free traversal.
    skip: usize,
}

pub(super) struct SurfaceIndex {
    triangles: Vec<Triangle>,
    nodes: Vec<Node>,
}

impl SurfaceIndex {
    pub fn new(mesh: &Mesh, paint: &[Paint]) -> Self {
        let triangles = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| Vec3::from_array(mesh.positions[i as usize]));
                let p = paint.get(t[0] as usize).copied().unwrap_or_default();
                let color = Vec3::from_array(p.color);
                Triangle { a, e: b - a, f: c - a, color, metal: p.metal, layer: p.layer as i32 }
            })
            .collect();
        let mut index = Self { triangles, nodes: vec![] };
        if !index.triangles.is_empty() {
            index.partition(0, index.triangles.len());
        }
        index
    }

    fn partition(&mut self, start: usize, end: usize) {
        let index = self.nodes.len();
        let segment = &mut self.triangles[start..end];
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = -lo;
        for t in segment.iter() {
            lo = lo.min(t.a).min(t.a + t.e).min(t.a + t.f);
            hi = hi.max(t.a).max(t.a + t.e).max(t.a + t.f);
        }
        let leaf = segment.len() <= 12;
        self.nodes.push(Node {
            lo: lo - Vec3::splat(0.01),
            hi: hi + Vec3::splat(0.01),
            start,
            end: if leaf { end } else { start },
            skip: 0,
        });
        if !leaf {
            let axis = (hi - lo).max_position();
            let key = |t: &Triangle| 3. * t.a[axis] + t.e[axis] + t.f[axis];
            let mid = (end - start) / 2;
            segment.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
            self.partition(start, start + mid);
            self.partition(start + mid, end);
        }
        self.nodes[index].skip = self.nodes.len();
    }

    pub fn distance(&self, inverse: Mat4, eye: Vec3, direction: Vec3) -> Option<f32> {
        self.trace(inverse, eye, direction, f32::INFINITY).map(|h| h.distance)
    }

    fn trace(&self, inverse: Mat4, origin: Vec3, dir: Vec3, limit: f32) -> Option<Hit> {
        let o = inverse.transform_point3(origin);
        let d = inverse.transform_vector3(dir);
        if !d.is_finite() || !o.is_finite() {
            return None;
        }
        let inv = Vec3::from_array(d.to_array().map(|v| if v.abs() < 1e-12 { 1e12 } else { v.recip() }));
        let mut distance = limit;
        let mut result = None;
        let mut i = 0;
        while i < self.nodes.len() {
            let node = &self.nodes[i];
            let a = (node.lo - o) * inv;
            let b = (node.hi - o) * inv;
            if a.min(b).max_element().max(0.) > a.max(b).min_element().min(distance) {
                i = node.skip;
                continue;
            }
            for t in &self.triangles[node.start..node.end] {
                let p = d.cross(t.f);
                let det = t.e.dot(p);
                if det.abs() < 1e-9 {
                    continue;
                }
                let s = o - t.a;
                let u = s.dot(p) / det;
                if !(0.0..=1.0).contains(&u) {
                    continue;
                }
                let q = s.cross(t.e);
                let v = d.dot(q) / det;
                if v < 0. || u + v > 1. {
                    continue;
                }
                let z = t.f.dot(q) / det;
                if z > 0.1 && z < distance {
                    distance = z;
                    let normal = inverse.transpose().transform_vector3(t.e.cross(t.f)).normalize_or_zero();
                    result = Some(Hit {
                        distance,
                        normal: if normal.dot(dir) > 0. { -normal } else { normal },
                        color: t.color,
                        metal: t.metal,
                        layer: t.layer,
                    });
                }
            }
            i += 1;
        }
        result
    }
}

struct Hit {
    distance: f32,
    normal: Vec3,
    color: Vec3,
    metal: f32,
    layer: i32,
}

pub(super) const COUNT: usize = 12;
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Bounce {
    point_radius: [f32; 4],
    normal: [f32; 4],
    energy: [f32; 4],
}

impl Bounce {
    fn weight(&self) -> f32 {
        Vec4::from_array(self.energy).truncate().max_element()
    }
    fn add(&mut self, other: Self) {
        let a = Vec4::from_array(self.energy);
        let b = Vec4::from_array(other.energy);
        let w = other.weight() / (self.weight() + other.weight());
        self.energy = (a + b).to_array();
        self.point_radius =
            Vec4::from_array(self.point_radius).lerp(Vec4::from_array(other.point_radius), w).to_array();
    }
}

/// Estimate diffuse albedo once per texture when a scene loads. A low
/// frequency average is appropriate for the large footprint of a wash.
pub(super) fn mean_color(pixels: &[u8]) -> Vec3 {
    let mut total = Vec3::ZERO;
    let mut count = 0;
    for row in pixels.as_chunks::<{ super::TEXTURE_SIDE as usize * 4 }>().0.iter().step_by(8) {
        for p in row.as_chunks::<4>().0.iter().step_by(8) {
            let rgb = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 255.;
            total += rgb * rgb * (p[3] as f32 / 255.);
            count += 1;
        }
    }
    total / (count.max(1) as f32)
}

fn transmission(mask: &Mask) -> f32 {
    let mut sum = 0u32;
    let mut count = 0u32;
    let side = MASK_SIZE as usize;
    for y in (2..side).step_by(4) {
        for x in (2..side).step_by(4) {
            if x.abs_diff(side / 2).pow(2) + y.abs_diff(side / 2).pow(2) <= (side / 2).pow(2) {
                sum += mask[y * side + x] as u32;
                count += 1;
            }
        }
    }
    sum as f32 / (255 * count.max(1)) as f32
}

pub(super) fn estimate(
    lights: &[Light],
    batches: &[Batch<'_>],
    floor: f32,
    colors: &[Vec3],
    masks: &[Mask],
    limit: usize,
    out: &mut [Bounce; COUNT],
) -> usize {
    let surfaces: Vec<_> = batches
        .iter()
        .filter(|b| b.model.scenery)
        .flat_map(|b| b.model.surfaces.iter().map(move |(_, s)| (s, b.instances, b.model.finish)))
        .flat_map(|(s, instances, finish)| instances.iter().map(move |i| (s, i.placement.inverse(), finish)))
        .collect();
    let throughput: Vec<_> = masks.iter().map(transmission).collect();
    let opacity = |layer: f32| if layer < 0. { 1. } else { throughput[layer as usize] };
    let mut count = 0;
    for light in lights {
        let origin = Vec4::from_array(light.origin_radius).truncate();
        let dir = Vec4::from_array(light.direction_slope).truncate();
        let mut hit = Hit {
            distance: if dir.z < -0.001 { (floor - origin.z) / dir.z } else { f32::INFINITY },
            normal: Vec3::Z,
            color: Vec3::splat(0.24),
            metal: 0.,
            layer: -1,
        };
        for (s, transform, finish) in &surfaces {
            if let Some(mut h) = s.trace(*transform, origin, dir, hit.distance.min(30000.)) {
                h.color = finish.color.unwrap_or(h.color);
                h.metal = finish.metallic.unwrap_or(h.metal);
                if !finish.hide_texture
                    && h.layer >= 0
                    && let Some(tint) = colors.get(h.layer as usize)
                {
                    h.color *= *tint;
                }
                hit = h;
            }
        }
        if !(10.0..30000.).contains(&hit.distance) {
            continue;
        }
        let at = origin + dir * hit.distance;
        let radius =
            (light.origin_radius[3] + hit.distance * light.direction_slope[3] / light.optics[1]).clamp(200., 5000.);
        let intensity =
            light.intensity * light.optics[0] * light.right_iris[3].powi(2) * (-dir.dot(hit.normal)).max(0.);
        let mut pass = 1.;
        for (i, layer) in [light.color_mask[3], light.diffusion[1]].into_iter().enumerate() {
            let t = light.wheel[i].max(0.);
            pass *= opacity(layer) * (1. - t) + opacity(light.wheel[i + 2]) * t;
        }
        let power =
            Vec4::from_array(light.color_mask).truncate() * hit.color * (1. - hit.metal * 0.85) * intensity * pass;
        if power.max_element() < 1e-6 {
            continue;
        }
        let sample = Bounce {
            point_radius: at.extend(radius).to_array(),
            normal: hit.normal.extend(0.).to_array(),
            energy: power.extend(0.).to_array(),
        };
        if let Some(old) = out[..count].iter_mut().find(|b| {
            let q = Vec4::from_array(b.point_radius);
            Vec4::from_array(b.normal).truncate().dot(hit.normal) > 0.92
                && q.truncate().distance_squared(at) < (q.w.min(radius).max(650.)).powi(2)
        }) {
            old.add(sample);
        } else if count < limit {
            out[count] = sample;
            count += 1;
        } else if let Some(smallest) = out[..count].iter_mut().min_by(|a, b| a.weight().total_cmp(&b.weight()))
            && smallest.weight() < sample.weight()
        {
            *smallest = sample;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closest_surface_in_world_units() {
        let mut mesh = Mesh::default();
        for i in 0..32u32 {
            let z = i as f32;
            mesh.positions.extend([[0., 0., z], [1., 0., z], [0., 1., z]]);
            mesh.indices.extend([i * 3, i * 3 + 1, i * 3 + 2]);
        }
        let surfaces = SurfaceIndex::new(&mesh, &[]);
        let inv = Mat4::from_scale(Vec3::new(1., 1., 2.)).inverse();
        let h = surfaces.trace(inv, Vec3::new(0.2, 0.2, 100.), Vec3::NEG_Z, 200.).unwrap();
        assert_eq!(h.distance, 38.);
        assert_eq!(h.normal, Vec3::Z);
        assert!(surfaces.trace(inv, Vec3::new(2., 2., 100.), Vec3::NEG_Z, 200.).is_none());
    }
}
