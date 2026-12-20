//! Screen-sized world-axis handles. Drawing and picking use the same projected paths.
use super::Camera3d;
use crate::{app::Studio, state::Tool, theme};
use egui::{Color32, Pos2, Stroke, Vec2};
use glam::DVec3;
use stagecraft_core::{Id, geom};

pub(super) const AXES: [DVec3; 3] = [DVec3::X, DVec3::Y, DVec3::Z];
pub(super) const LABELS: [&str; 3] = ["X", "Y", "Z"];
const LENGTH: f32 = 80.;
const RADIUS: f32 = 66.;

pub(super) fn pivot(s: &Studio, ids: &[Id]) -> Option<DVec3> {
    let doc = s.engine.doc();
    let scene = &s.ui.view3d.scene;
    if ids.is_empty() || !ids.iter().any(|i| scene.visible().contains(i)) {
        return None;
    }
    // An attached device turns about its mount.
    if let [id] = ids
        && doc.objects.get(id)?.parent.is_some()
    {
        return Some(geom::world(doc, *id)?.translation);
    }
    let (a, b) = scene.bounds_of(ids)?;
    Some((a + b) * 0.5)
}

#[derive(Clone, Copy)]
pub(super) struct Handles {
    pub pivot: DVec3,
    pub centre: Pos2,
    pub basis: [Vec2; 3],
    pub rotate: bool,
    pub axes: [DVec3; 3],
    pub enabled: [bool; 3],
}
impl Handles {
    pub fn new(cam: &Camera3d, pivot: DVec3, rotate: bool) -> Option<Self> {
        let centre = cam.to_screen(pivot)?;
        let (r, u) = cam.right_up();
        let basis = AXES.map(|axis| egui::vec2(axis.dot(r) as f32, -axis.dot(u) as f32));
        Some(Self { pivot, centre, basis, rotate, axes: AXES, enabled: [true; 3] })
    }
    pub fn direction(&self, i: usize) -> Vec2 {
        let d = self.basis[i];
        // An end-on axis has no projected length. Give it a diagonal grip.
        if d.length() < 0.12 { egui::vec2(1., -1.).normalized() } else { d.normalized() }
    }
    fn ring(&self, i: usize) -> Vec<Pos2> {
        (0..=96)
            .map(|j| {
                let (sin, cos) = (j as f32 * std::f32::consts::TAU / 96.).sin_cos();
                self.centre + (self.basis[(i + 1) % 3] * cos + self.basis[(i + 2) % 3] * sin) * RADIUS
            })
            .collect()
    }
    pub fn hit(&self, p: Pos2) -> Option<usize> {
        let mut closest = if self.rotate { 8. } else { 11. };
        let mut best = None;
        for i in 0..3 {
            if !self.enabled[i] {
                continue;
            }
            let d = self.direction(i);
            let distance = if self.rotate {
                self.ring(i)
                    .windows(2)
                    .map(|pair| {
                        let v = pair[1] - pair[0];
                        let t = ((p - pair[0]).dot(v) / v.length_sq().max(1e-6)).clamp(0., 1.);
                        (pair[0] + v * t).distance(p)
                    })
                    .fold(f32::INFINITY, f32::min)
            } else {
                let offset = p - self.centre;
                (offset - d * offset.dot(d).clamp(56., LENGTH + 12.)).length()
            };
            if distance < closest {
                closest = distance;
                best = Some(i);
            }
        }
        best
    }
    pub fn angle(&self, i: usize, start: Pos2, end: Pos2) -> f64 {
        let a = self.basis[(i + 1) % 3];
        let b = self.basis[(i + 2) % 3];
        let cross = |v: Vec2, w: Vec2| v.x * w.y - v.y * w.x;
        let polar = |p: Pos2| {
            let v = p - self.centre;
            cross(a, v).atan2(cross(v, b))
        };
        if cross(a, b).abs() < 0.13 || start.distance(self.centre) < 10. {
            // A ring viewed edge-on collapses to a line.
            let d = if a.length() > b.length() { a } else { b };
            return ((end - start).dot(d.normalized()) / RADIUS).to_degrees() as f64;
        }
        let delta = polar(end) - polar(start);
        delta.sin().atan2(delta.cos()).to_degrees() as f64
    }
}

pub(super) fn current(s: &Studio) -> Option<Handles> {
    if !matches!(s.ui.tool, Tool::Move | Tool::Rotate) || s.ui.library.designs.pending.is_some() {
        return None;
    }
    let v = &s.ui.view3d;
    let centre = pivot(s, s.engine.selection())?;
    let mut handles = Handles::new(&v.camera, centre, s.ui.tool == Tool::Rotate)?;
    if let [id] = s.engine.selection() {
        let doc = s.engine.doc();
        let o = doc.objects.get(id)?;
        let array = stagecraft_core::array::spec(o).is_some();
        if array && handles.rotate {
            handles.enabled = [false, false, true];
        }
        if let Some(constraint) = stagecraft_core::mounts::constraint(doc, *id) {
            use stagecraft_core::mounts::Constraint;
            if handles.rotate {
                if matches!(constraint, Constraint::Fixed | Constraint::Surface { .. }) {
                    handles.enabled = [false, false, true];
                }
            } else {
                handles.enabled = match constraint {
                    Constraint::Rail { .. } => [true, false, false],
                    Constraint::Fixed => return None,
                    Constraint::Surface { .. } => [true, true, false],
                };
                let parent = geom::world(doc, o.parent?)?;
                let (r, u) = v.camera.right_up();
                handles.axes = AXES.map(|axis| parent.transform_vector3(axis).normalize());
                handles.basis = handles.axes.map(|axis| egui::vec2(axis.dot(r) as f32, -axis.dot(u) as f32));
            }
        }
    }
    Some(handles)
}

pub(super) fn paint(ui: &egui::Ui, s: &Studio, resp: &egui::Response) {
    let Some(mut h) = current(s) else { return };
    let v = &s.ui.view3d;
    let active = v.moving.as_ref().and_then(|m| m.handle());
    if let Some((original, _)) = active
        && original.rotate
    {
        h = original;
    }
    let hover = resp.hover_pos().and_then(|p| h.hit(p));
    if hover.is_some() && v.moving.is_none() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    let painter = ui.painter_at(resp.rect);
    let colours = theme::of(ui).axes;
    let outline = Color32::from_black_alpha(185);
    for (i, col) in colours.into_iter().enumerate() {
        if !h.enabled[i] {
            continue;
        }
        let hot = active.map(|(_, i)| i).or(hover) == Some(i);
        let width = if hot { 4. } else { 2.5 };
        if h.rotate {
            let points = h.ring(i);
            painter.add(egui::Shape::line(points.clone(), Stroke::new(width + 2., outline)));
            painter.add(egui::Shape::line(points, Stroke::new(width, col)));
        } else {
            let d = h.direction(i);
            let tip = h.centre + d * LENGTH;
            let base = tip - d * 15.;
            let side = egui::vec2(-d.y, d.x) * if hot { 8. } else { 6. };
            let grip = h.centre + d * 45.;
            painter.line_segment([h.centre, grip], Stroke::new(1.5, col));
            painter.line_segment([grip, base], Stroke::new(width + 2., outline));
            painter.line_segment([grip, base], Stroke::new(width, col));
            painter.add(egui::Shape::convex_polygon(
                vec![tip, base + side, base - side],
                col,
                Stroke::new(1., outline),
            ));
            let label = tip + d * 11.;
            painter.circle_filled(label, 8., outline);
            painter.text(label, egui::Align2::CENTER_CENTER, LABELS[i], theme::bold(11.), Color32::WHITE);
        }
    }
    painter.circle_filled(h.centre, 4., Color32::WHITE);
    painter.circle_stroke(h.centre, 4., Stroke::new(1., outline));
    if let Some(m) = &v.moving
        && let Some(label) = m.readout.as_ref()
    {
        let pos = h.centre + egui::vec2(12., 12.);
        let galley = painter.layout_no_wrap(label.clone(), theme::bold(12.), Color32::WHITE);
        painter.rect_filled(egui::Rect::from_min_size(pos, galley.size()).expand(4.), 3., outline);
        painter.galley(pos, galley, Color32::WHITE);
    }
}
