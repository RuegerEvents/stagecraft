//! Small shaded pictures of catalog meshes for the library list. Drawn on the CPU with a
//! depth test per pixel, so they need no GPU viewport and long triangles next to narrow
//! parts still hide each other correctly.

use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use glam::Vec3;
use stagecraft_geom::Mesh;

/// Side of the square picture, points.
const SIZE: f32 = 40.0;
/// Samples per pixel in each direction.
const SAMPLES: usize = 4;

/// Draw the picture of a mesh centred in `rect`. It is made once per `key` and pixel density.
pub(crate) fn show(ui: &Ui, rect: Rect, key: egui::Id, green: bool, build: impl FnOnce() -> Mesh) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let ppp = ui.ctx().pixels_per_point();
    let px = (SIZE * ppp).round().max(1.0) as usize;
    let key = key.with(px);
    let tex = ui.data(|d| d.get_temp::<TextureHandle>(key)).unwrap_or_else(|| {
        let tex = ui.ctx().load_texture("library-thumbnail", render(&build(), px, green), TextureOptions::LINEAR);
        ui.data_mut(|d| d.insert_temp(key, tex.clone()));
        tex
    });
    // On whole pixels, so the picture is not blurred by resampling.
    let size = Vec2::splat(px as f32 / ppp);
    let min = rect.center() - size / 2.0;
    let min = pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(tex.id(), Rect::from_min_size(min, size), uv, Color32::WHITE);
}

/// The mesh seen from the front right and above, fitted into `px` × `px` on a clear ground.
fn render(mesh: &Mesh, px: usize, green: bool) -> ColorImage {
    let n = px * SAMPLES;
    let eye = Vec3::new(0.55, -1., 0.42).normalize();
    let right = Vec3::Z.cross(eye).normalize();
    let up = eye.cross(right);
    let mut bounds = Rect::NOTHING;
    let mut points: Vec<Vec3> = mesh
        .positions
        .iter()
        .map(|p| {
            let v = Vec3::from(*p);
            let q = Vec3::new(v.dot(right), -v.dot(up), v.dot(eye));
            bounds.extend_with(pos2(q.x, q.y));
            q
        })
        .collect();
    let k = n as f32 / bounds.width().max(bounds.height()).max(0.01);
    let shift = Vec2::splat(n as f32 / 2.0) - bounds.center().to_vec2() * k;
    for p in &mut points {
        *p = Vec3::new(p.x * k + shift.x, p.y * k + shift.y, p.z);
    }
    let shades: Vec<f32> = mesh
        .normals
        .iter()
        .map(|v| 78. + 135. * Vec3::from(*v).dot(Vec3::new(-0.3, -0.5, 0.8)).clamp(0., 1.))
        .collect();

    let mut depth = vec![f32::NEG_INFINITY; n * n];
    let mut samples = vec![Color32::TRANSPARENT; n * n];
    for f in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = f.map(|i| points[i as usize]);
        let [sa, sb, sc] = f.map(|i| shades[i as usize]);
        let cross = |p: Vec3, q: Vec3, at: Vec2| (q.x - p.x) * (at.y - p.y) - (q.y - p.y) * (at.x - p.x);
        let area = cross(a, b, vec2(c.x, c.y));
        if area.abs() < 1e-6 {
            continue;
        }
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        let range = |lo: f32, hi: f32| (lo.floor().max(0.) as usize)..(hi.ceil().max(0.) as usize).min(n);
        for y in range(lo.y, hi.y) {
            for x in range(lo.x, hi.x) {
                let at = vec2(x as f32 + 0.5, y as f32 + 0.5);
                let (wa, wb) = (cross(b, c, at) / area, cross(c, a, at) / area);
                let wc = 1. - wa - wb;
                if wa < 0. || wb < 0. || wc < 0. {
                    continue;
                }
                let z = wa * a.z + wb * b.z + wc * c.z;
                let i = y * n + x;
                if z > depth[i] {
                    depth[i] = z;
                    let s = (wa * sa + wb * sb + wc * sc) as u8;
                    samples[i] = if green {
                        Color32::from_rgb(s / 2, s, s / 2)
                    } else {
                        Color32::from_rgb(s, s.saturating_add(7), s.saturating_add(16))
                    };
                }
            }
        }
    }

    let mut out = ColorImage::filled([px, px], Color32::TRANSPARENT);
    for (i, p) in out.pixels.iter_mut().enumerate() {
        let (x0, y0) = (i % px * SAMPLES, i / px * SAMPLES);
        let mut sum = [0u32; 4];
        for y in y0..y0 + SAMPLES {
            for s in &samples[y * n + x0..][..SAMPLES] {
                for (t, v) in sum.iter_mut().zip(s.to_array()) {
                    *t += v as u32;
                }
            }
        }
        let [r, g, b, a] = sum.map(|v| (v / (SAMPLES * SAMPLES) as u32) as u8);
        *p = Color32::from_rgba_premultiplied(r, g, b, a);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lectern's front panel is one flat face. The narrow side panels behind it must
    /// not show through.
    #[test]
    fn hidden_parts_do_not_show_through_a_front_panel() {
        let preset = stagecraft_core::props::CATALOG.iter().find(|p| p.key == "lectern").unwrap();
        let px = 80;
        let img = render(&stagecraft_geom::kinds::preset_mesh(preset), px, false);
        let front = img[(px / 2, px / 2)];
        assert_eq!(front.a(), 255);
        for y in px * 35 / 100..px * 75 / 100 {
            for x in px * 42 / 100..px * 55 / 100 {
                assert_eq!(img[(x, y)], front, "pixel {x},{y}");
            }
        }
    }
}
