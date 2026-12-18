//! Selection and local handles in the same camera and articulated pose as the
//! render pass. A drag only modifies a temporary State until pointer release.
use super::{Panel, Row, group};
use crate::editor::{
    picking,
    transform::{Axis, Transform, geometry},
};
use crate::{
    Session,
    ui::{ACCENT, Orbit},
};
use egui::{Color32, Painter, Pos2, Rect, Response, Stroke, Ui, Vec2};
use fixture_runtime::State;
use glam::{Mat4, Vec3};
use stagecraft_gdtf::FixtureMesh;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Visual {
    // One authored definition can have multiple instances in the active mode.
    rows: Vec<Option<usize>>,
    pub(super) instance: Option<usize>,
    rotate: bool,
    pub(super) pivot: Option<usize>,
    snap: bool,
    frame: bool,
    drag: Option<Drag>,
    commit: Option<Transform>,
    pub(super) reveal: bool,
}

fn subtree(mesh: &FixtureMesh, part: usize) -> Range<usize> {
    let end =
        mesh.parts[part + 1..].iter().take_while(|p| p.instance.parent.is_some_and(|parent| parent >= part)).count();
    part..part + 1 + end
}

impl Visual {
    pub(super) fn refresh(&mut self, rows: &[Row], s: &Session) {
        self.drag = None;
        if self.pivot.is_some_and(|id| rows.get(id).is_none_or(|r| r.tag != "Axis")) {
            self.pivot = None;
        }
        let mut lookup = HashMap::new();
        for r in rows.iter().filter(|r| geometry(&r.tag) && group(rows, r.id) == 2) {
            // Ambiguous names must never redirect an edit to another definition.
            lookup.entry((r.tag.as_str(), r.attr("Name"))).and_modify(|id| *id = None).or_insert(Some(r.id));
        }
        self.rows = s
            .runtime
            .mesh
            .parts
            .iter()
            .map(|p| {
                let g = &p.instance;
                let tag = if g.reference.as_ref() == Some(&g.name) { "GeometryReference" } else { g.kind.node_name() };
                lookup.get(&(tag, g.name.as_str())).copied().flatten()
            })
            .collect();
    }
    pub(super) fn part(&self, node: usize) -> Option<usize> {
        self.instance
            .filter(|&i| self.rows.get(i) == Some(&Some(node)))
            .or_else(|| self.rows.iter().position(|&id| id == Some(node)))
    }

    pub(super) fn tools(&mut self, ui: &mut Ui, row: &Row, s: &Session, enabled: bool) -> Option<usize> {
        let mut select = None;
        if row.tag == "Geometries" {
            ui.label("Click a part in the preview to edit it. Double-click to frame it.");
            return None;
        }
        if !geometry(&row.tag) {
            return None;
        }
        let Some(part) = self.part(row.id) else {
            ui.label("This part is not independently placed in the active mode.");
            return None;
        };
        let mesh = &s.runtime.mesh;
        let g = &mesh.parts[part].instance;
        let count = self.rows.iter().filter(|&&id| id == Some(row.id)).count();
        ui.label(egui::RichText::new(&g.path).color(ACCENT).size(12.));
        if count > 1 {
            ui.colored_label(ACCENT, format!("Shared definition · affects {count} instances"));
        }
        ui.add_enabled_ui(enabled, |ui| {
            ui.visuals_mut().selection.bg_fill = Color32::from_rgb(73, 85, 103);
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.rotate, false, "Move").on_hover_text("Drag a local axis in the preview");
                ui.selectable_value(&mut self.rotate, true, "Rotate")
                    .on_hover_text("Drag a coloured ring in the preview");
                if ui.button("Frame part").clicked() {
                    self.frame = true;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.snap, if self.rotate { "Snap 5°" } else { "Snap 5 mm" });
                if row.tag == "Axis" {
                    let mut pivot = self.pivot == Some(row.id);
                    if ui.checkbox(&mut pivot, "Edit pivot").changed() {
                        self.pivot = pivot.then_some(row.id);
                    }
                } else if let Some(i) = std::iter::successors(g.parent, |&i| mesh.parts[i].instance.parent)
                    .find(|&i| mesh.parts[i].instance.kind.is_axis())
                    && self.rows[i].is_some()
                    && ui.button("Select joint").on_hover_text(&mesh.parts[i].instance.name).clicked()
                {
                    select = Some(i);
                }
            });
            if self.pivot == Some(row.id) {
                ui.colored_label(ACCENT, "Adjust the joint while keeping the housing in place at zero pan and tilt.");
            }
        });
        select
    }
}

// Screen coordinates in logical points. Project and unproject with the exact
// reversed-Z matrix used by wgpu, including its 5 mm near plane.
struct Screen {
    rect: Rect,
    vp: Mat4,
    inverse: Mat4,
    eye: Vec3,
}
impl Screen {
    fn new(rect: Rect, orbit: &Orbit) -> Self {
        let camera = orbit.camera();
        let vp = camera.projection(rect.aspect_ratio());
        Self { rect, vp, inverse: vp.inverse(), eye: camera.eye }
    }
    fn project(&self, p: Vec3) -> Option<Pos2> {
        let h = self.vp * p.extend(1.);
        (h.is_finite() && h.w >= 5.)
            .then(|| self.rect.center() + Vec2::new(h.x * self.rect.width(), -h.y * self.rect.height()) * (0.5 / h.w))
    }
    fn near(&self, p: Pos2) -> Vec3 {
        let d = (p - self.rect.center()) * 2.;
        self.inverse.project_point3(Vec3::new(d.x / self.rect.width(), -d.y / self.rect.height(), 1.))
    }
    fn ray(&self, p: Pos2) -> Vec3 {
        (self.near(p) - self.eye).normalize_or_zero()
    }
    fn scale(&self, point: Vec3) -> f32 {
        let w = (self.vp * point.extend(1.)).w;
        2. * w / (self.rect.height() * self.vp.row(1).truncate().length())
    }
}

const COLORS: [Color32; 3] =
    [Color32::from_rgb(255, 103, 103), Color32::from_rgb(94, 226, 152), Color32::from_rgb(105, 174, 255)];
struct Handle {
    axis: Axis,
    path: Vec<Pos2>,
}
impl Handle {
    fn build(screen: &Screen, frame: Mat4, rotate: bool) -> Vec<Self> {
        let point = frame.w_axis.truncate();
        let Some(center) = screen.project(point) else { return vec![] };
        let scale = screen.scale(point);
        let mut handles = vec![];
        for axis in Axis::ALL {
            let i = axis as usize;
            let project =
                |d: Vec3| screen.project(point + frame.transform_vector3(d).normalize_or_zero() * scale * 85.);
            let path = if rotate {
                let u = Axis::ALL[(i + 1) % 3].unit();
                let v = Axis::ALL[(i + 2) % 3].unit();
                let ring: Option<Vec<_>> = (0..=96)
                    .map(|k| {
                        let (s, c) = (std::f32::consts::TAU * k as f32 / 96.).sin_cos();
                        project(u * c + v * s)
                    })
                    .collect();
                let Some(ring) = ring else { continue };
                ring
            } else {
                let Some(end) = project(axis.unit()) else { continue };
                if end.distance(center) < 15. {
                    continue;
                }
                vec![center, end]
            };
            handles.push(Self { axis, path });
        }
        handles
    }
    fn hit(handles: &[Self], p: Pos2) -> Option<(Axis, Vec2)> {
        let mut best = 9.;
        let mut hit = None;
        for h in handles {
            for pts in h.path.windows(2) {
                let d = pts[1] - pts[0];
                if d.length_sq() < 1e-5 {
                    continue;
                }
                // Include the letter at the tip of a move handle.
                let end = if h.path.len() == 2 { 1. + 12. / d.length() } else { 1. };
                let t = ((p - pts[0]).dot(d) / d.length_sq()).clamp(0., end);
                let distance = p.distance(pts[0] + t * d);
                if distance < best {
                    best = distance;
                    hit = Some((h.axis, d.normalized()));
                }
            }
        }
        hit
    }
    fn paint(self, painter: &Painter, hot: Option<Axis>) {
        let color = if hot == Some(self.axis) { Color32::WHITE } else { COLORS[self.axis as usize] };
        let line = Stroke::new(if hot == Some(self.axis) { 3.5 } else { 2.3 }, color);
        let shade = Stroke::new(line.width + 2., Color32::from_black_alpha(150));
        let end = *self.path.last().unwrap();
        let label = if self.path.len() == 2 {
            let arrow = end - self.path[0];
            painter.arrow(self.path[0], arrow, shade);
            painter.arrow(self.path[0], arrow, line);
            end + arrow.normalized() * 12.
        } else {
            let mid = self.path[12];
            painter.add(egui::Shape::line(self.path.clone(), shade));
            painter.add(egui::Shape::line(self.path, line));
            mid
        };
        painter.circle_filled(label, 8., Color32::from_black_alpha(200));
        painter.text(
            label,
            egui::Align2::CENTER_CENTER,
            format!("{:?}", self.axis),
            egui::FontId::monospace(12.),
            color,
        );
    }
}

struct Drag {
    op: Transform,
    start: Pos2,
    tangent: Vec2,
    frame: Mat4,
    last_angle: f32,
    total: f32,
}

impl Drag {
    fn update(&mut self, screen: &Screen, point: Pos2, snap: bool) -> f32 {
        let origin = self.frame.w_axis.truncate();
        let axis = self.frame.transform_vector3(self.op.axis.unit());
        let delta = point - self.start;
        let raw = if self.op.rotate_deg.is_some() {
            // Intersect the pointer ray with the joint plane. A ring seen
            // edge-on has no unique intersection, so use its screen tangent.
            let inverse = self.frame.inverse();
            let eye = inverse.transform_point3(screen.eye);
            let normal = self.op.axis.unit();
            let vector = |p| {
                let ray = inverse.transform_vector3(screen.ray(p));
                let denom = ray.dot(normal);
                if denom.abs() < 0.035 * ray.length() {
                    return None;
                }
                let t = -eye.dot(normal) / denom;
                if t <= 0. {
                    return None;
                }
                (eye + t * ray).try_normalize()
            };
            if let (Some(a), Some(b)) = (vector(self.start), vector(point)) {
                let angle = normal.dot(a.cross(b)).atan2(a.dot(b));
                let d = angle - self.last_angle;
                self.total += d.sin().atan2(d.cos());
                self.last_angle = angle;
                self.total.to_degrees()
            } else {
                (delta.dot(self.tangent) / 85.).to_degrees()
            }
        } else {
            // Closest point on the axis to the camera ray, in local mm.
            let along = |p| {
                let ray = screen.ray(p);
                let lateral = axis - ray * axis.dot(ray);
                (screen.eye - origin).dot(lateral) / lateral.length_squared().max(1e-8)
            };
            along(point) - along(self.start)
        };
        let amount = if snap { (raw / 5.).round() * 5. } else { (raw * 10.).round() * 0.1 };
        if self.op.rotate_deg.is_some() {
            self.op.rotate_deg = Some(amount);
        } else {
            self.op.move_mm = Some(amount);
        }
        amount
    }
}

// Preview the same local delta on every instance without reloading any XML or
// GPU resources. For a pivot the payload is also offset after the DMX pose.
fn preview(mesh: &FixtureMesh, rows: &[Option<usize>], state: &mut State, node: usize, pivot: bool, delta: Mat4) {
    for (i, p) in mesh.parts.iter().enumerate().filter(|(i, _)| rows[*i] == Some(node)) {
        let base = p.instance.parent.map_or(Mat4::IDENTITY, |parent| state.transforms[parent]) * p.instance.local;
        if base.determinant().abs() < 1e-8 {
            continue;
        }
        let mut change = base * delta * base.inverse();
        if pivot {
            let posed = state.transforms[i];
            change = change * posed * delta.inverse() * posed.inverse();
        }
        for t in &mut state.transforms[subtree(mesh, i)] {
            *t = change * *t;
        }
    }
    for beam in &mut state.beams {
        let t = state.transforms[beam.part];
        beam.origin = t.w_axis.truncate();
        beam.direction = t.transform_vector3(Vec3::NEG_Z).normalize_or_zero();
    }
}

impl Panel {
    pub(super) fn select_part(&mut self, part: usize) -> Result<(), String> {
        if self.modified() {
            return Err("Apply or revert the pending fields before selecting another part.".into());
        }
        let node = self.visual.rows[part].ok_or("This part has no unique editable geometry definition.")?;
        self.category = 2;
        self.search.clear();
        self.remove = false;
        self.selected = node;
        self.visual.instance = Some(part);
        self.visual.reveal = true;
        self.visual.pivot = None;
        Ok(())
    }

    pub(crate) fn finish_drag(&mut self, s: &mut Session) -> Result<(), String> {
        if let Some(op) = self.visual.commit.take() {
            s.transform(op)?;
            self.notice.clear();
            self.refresh(s)?;
        }
        Ok(())
    }

    pub(crate) fn viewport(
        &mut self,
        ui: &Ui,
        response: &Response,
        orbit: &mut Orbit,
        s: &Session,
        state: &mut State,
    ) -> Result<Option<Range<usize>>, String> {
        let rect = response.rect;
        if !self.active
            || self.original.is_some()
            || self.rev != Some(s.revision)
            || rect.width() < 2.
            || rect.height() < 2.
        {
            self.visual.drag = None;
            orbit.interact(ui, response, rect.size());
            return Ok(None);
        }
        let mesh = &s.runtime.mesh;
        let painter = ui.painter_at(rect);
        let point = ui.input(|i| i.pointer.interact_pos());
        if response.clicked_by(egui::PointerButton::Primary)
            && let Some(p) = point
        {
            let screen = Screen::new(rect, orbit);
            let on_handle = self.visual.part(self.selected).is_some_and(|part| {
                let g = &mesh.parts[part].instance;
                let frame = g.parent.map_or(Mat4::IDENTITY, |i| state.transforms[i]) * g.local;
                Handle::hit(&Handle::build(&screen, frame, self.visual.rotate), p).is_some()
            });
            if on_handle && !self.modified() {
                self.visual.frame = response.double_clicked();
            } else if let Some(i) = picking::pick(mesh, &state.transforms, screen.near(p), screen.ray(p)) {
                self.select_part(i)?;
                self.visual.frame = response.double_clicked();
                ui.ctx().request_repaint();
            } else if !self.modified() && self.category == 2 {
                self.selected = self.rows.iter().find(|r| r.tag == "Geometries").map_or(1, |r| r.id);
            }
        }
        let Some(part) = self.visual.part(self.selected) else {
            self.visual.drag = None;
            orbit.interact(ui, response, rect.size());
            return Ok(None);
        };
        let range = subtree(mesh, part);
        if std::mem::take(&mut self.visual.frame) {
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = -lo;
            for i in range.clone() {
                if let Some(m) = &mesh.parts[i].mesh {
                    for &p in &m.positions {
                        let world = state.transforms[i].transform_point3(p.into());
                        lo = lo.min(world);
                        hi = hi.max(world);
                    }
                }
            }
            if lo.is_finite() && hi.is_finite() {
                orbit.center = (hi + lo) * 0.5;
                orbit.distance = ((hi - lo).length() * 0.65
                    / ((orbit.fov * 0.5).to_radians().sin() * rect.aspect_ratio().min(1.)))
                .max(100.);
            } else {
                orbit.center = state.transforms[part].w_axis.truncate();
            }
        }
        if self.modified() {
            if self.add.is_none()
                && self.pending.contains_key("Position")
                && let Ok(delta) = self.pending_delta(s)
            {
                preview(mesh, &self.visual.rows, state, self.selected, self.visual.pivot == Some(self.selected), delta);
            }
            self.visual.drag = None;
            orbit.interact(ui, response, rect.size());
            return Ok(Some(range));
        }
        let g = &mesh.parts[part].instance;
        let base = g.parent.map_or(Mat4::IDENTITY, |i| state.transforms[i]) * g.local;
        if base.determinant().abs() < 1e-8 || !base.is_finite() {
            orbit.interact(ui, response, rect.size());
            return Ok(Some(range));
        }
        let mut screen = Screen::new(rect, orbit);
        let v = &mut self.visual;
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(start) = ui.input(|i| i.pointer.press_origin())
            && let Some((axis, tangent)) = Handle::hit(&Handle::build(&screen, base, v.rotate), start)
        {
            v.drag = Some(Drag {
                start,
                tangent,
                frame: base,
                last_angle: 0.,
                total: 0.,
                op: Transform {
                    node: self.selected,
                    revision: self.rev,
                    axis,
                    move_mm: (!v.rotate).then_some(0.),
                    rotate_deg: v.rotate.then_some(0.),
                    pivot: v.pivot == Some(self.selected),
                },
            });
        }
        let mut frame = base;
        let mut hot = None;
        if let Some(drag) = &mut v.drag {
            if ui.input(|i| i.key_pressed(egui::Key::Escape) || !i.focused) || drag.op.node != self.selected {
                v.drag = None;
                return Ok(Some(range));
            }
            if let Some(p) = point {
                let amount = drag.update(&screen, p, v.snap || ui.input(|i| i.modifiers.shift));
                let op = drag.op;
                preview(mesh, &v.rows, state, op.node, op.pivot, op.delta()?);
                frame = base * op.delta()?;
                hot = Some(op.axis);
                let units = if v.rotate { "°" } else { " mm" };
                painter.text(
                    rect.right_top() + egui::vec2(-16., 18.),
                    egui::Align2::RIGHT_TOP,
                    format!("{:?}   {amount:+.1}{units}    Esc to cancel", op.axis),
                    egui::FontId::monospace(13.),
                    ACCENT,
                );
                if ui.input(|i| i.pointer.primary_released()) && amount != 0. {
                    v.commit = Some(op);
                    ui.ctx().request_repaint();
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                v.drag = None;
            }
        } else {
            orbit.interact(ui, response, rect.size());
            screen = Screen::new(rect, orbit);
        }
        let handles = Handle::build(&screen, frame, v.rotate);
        if response.hovered()
            && let Some(p) = point
            && hot.is_none()
        {
            hot = Handle::hit(&handles, p).map(|h| h.0);
        }
        if hot.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        for handle in handles {
            handle.paint(&painter, hot);
        }
        if let Some(center) = screen.project(frame.w_axis.truncate()) {
            painter.circle(
                center,
                5.,
                if v.pivot == Some(self.selected) { ACCENT } else { Color32::WHITE },
                Stroke::new(1.5, Color32::BLACK),
            );
        }
        Ok(Some(range))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_matches_committed_pose_with_dmx_and_nested_transforms() {
        let mut s = Session::demo();
        s.set(0, 48000).unwrap();
        s.set(1, 58000).unwrap();
        let mut panel = Panel::default();
        for (axis, move_mm, rotate_deg, pivot) in [
            (Axis::Y, Some(-25.), None, false),
            (Axis::X, None, Some(28.), false),
            (Axis::Z, Some(35.), None, true),
            (Axis::Y, None, Some(-48.), true),
        ] {
            panel.refresh(&s).unwrap();
            let node = panel.rows.iter().find(|row| row.tag == "Axis" && row.attr("Name") == "Head").unwrap().id;
            let op = Transform { node, revision: panel.rev, axis, move_mm, rotate_deg, pivot };
            let mut state = s.state();
            preview(&s.runtime.mesh, &panel.visual.rows, &mut state, op.node, op.pivot, op.delta().unwrap());
            s.transform(op).unwrap();
            let after = s.state();
            assert!(state.beams[0].origin.abs_diff_eq(after.beams[0].origin, 0.002));
            assert!(state.beams[0].direction.abs_diff_eq(after.beams[0].direction, 1e-5));
        }
    }
}
