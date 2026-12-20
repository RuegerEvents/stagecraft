//! Static footprint of the main playing surface. The texture describes actual
//! triangles, so light can still pass through traps and beyond the apron.
use glam::{Vec2, Vec3};
use wgpu::*;

const SIDE: u32 = 2048;

pub(super) struct Deck {
    pub texture: Texture,
    pub uv: [f32; 4],
}

impl Deck {
    pub fn new(device: &Device) -> Self {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("stage footprint"),
            size: Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self { texture, uv: [0.; 4] }
    }

    pub fn update(&mut self, queue: &Queue, triangles: impl Iterator<Item = [Vec3; 3]>, height: Option<f32>) {
        self.uv = [0.; 4];
        let Some(z) = height else { return };
        let faces: Vec<_> = triangles
            .filter(|t| t.iter().all(|v| v.is_finite() && (v.z - z).abs() <= 1.))
            .map(|t| t.map(Vec3::truncate))
            .collect();
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = -lo;
        for &v in faces.iter().flatten() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        let span = hi - lo;
        if span.min_element() <= 0. || !span.is_finite() {
            return;
        }
        self.uv = [lo.x, lo.y, 1. / span.x, 1. / span.y];
        let mut pixels = vec![0; (SIDE * SIDE) as usize];
        for t in faces {
            raster(&mut pixels, SIDE as usize, t.map(|p| (p - lo) / span * SIDE as f32));
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            &pixels,
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIDE), rows_per_image: None },
            self.texture.size(),
        );
    }
}

// Scan each row at pixel centres using half-open edges, independent of winding.
fn raster(pixels: &mut [u8], side: usize, t: [Vec2; 3]) {
    let edge = |v: f32| ((v - 0.5).ceil() as usize).min(side);
    let [a, b, c] = t;
    for y in edge(a.y.min(b.y).min(c.y))..edge(a.y.max(b.y).max(c.y)) {
        let py = y as f32 + 0.5;
        let (mut left, mut right) = (side, 0);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if (u.y > py) != (v.y > py) {
                let x = edge(u.x + (v.x - u.x) * ((py - u.y) / (v.y - u.y)));
                left = left.min(x);
                right = right.max(x);
            }
        }
        if left < right {
            pixels[y * side + left..y * side + right].fill(255);
        }
    }
}

#[test]
fn shared_edges_are_solid_and_openings_remain_clear() {
    let mut px = [0; 64];
    let [a, b, c, d] = [[1., 1.], [6., 1.], [6., 6.], [1., 6.]].map(Vec2::from);
    raster(&mut px, 8, [a, b, c]);
    raster(&mut px, 8, [a, d, c]);
    for (i, p) in px.iter().enumerate() {
        assert_eq!(*p > 0, (1..6).contains(&(i % 8)) && (1..6).contains(&(i / 8)));
    }
}
