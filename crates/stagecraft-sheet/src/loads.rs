//! Shared mass callouts for live plans and printed plan viewports. Coordinates
//! are paper millimetres. Leaders terminate at physical attachment points.
use crate::fonts::text_width;
use crate::prim::{HAlign, P2, Pen, Prim, Rgb, VAlign};
use glam::DVec3;
use stagecraft_core::mounts;
use stagecraft_core::{
    Document, Id, ObjectKind, geom,
    load::{Index, is_over, utilisation},
    units::Language,
};
use std::collections::BTreeSet;

fn kg(mass: f64, unknown: usize) -> String {
    match (mass, unknown) {
        (_, 0) => format!("{mass:.1} kg"),
        (0., _) => format!("? kg ({unknown})"),
        _ => format!("{mass:.1} kg + {unknown} ?"),
    }
}

struct Layout {
    frame: [P2; 2],
    used: Vec<[P2; 2]>,
    drawing: Vec<Prim>,
}
impl Layout {
    fn add(&mut self, point: P2, text: String, warning: bool, total: bool) {
        let [[left, bottom], [right, top]] = self.frame;
        let [x, y] = point;
        if x < left || x > right || y < bottom || y > top {
            return;
        }
        let size = if total { 2.25 } else { 2.0 };
        let height = size + 2.6;
        let width = text_width(&text, size, total) + 3.;
        let mut centre = None;
        'search: for row in 0..24 {
            for side in [1., -1.] {
                let sign = if total { side } else { -side };
                let cy = y + (6. + row as f64 * (height + 0.6)) * sign;
                if cy - height / 2. < bottom || cy + height / 2. > top {
                    continue;
                }
                for dx in [0., width + 1., -width - 1.] {
                    let cx = (x + dx).min(right - width / 2.).max(left + width / 2.);
                    let rect = [[cx - width / 2., cy - height / 2.], [cx + width / 2., cy + height / 2.]];
                    if self.used.iter().any(|[a, b]| {
                        a[0] < rect[1][0] + 0.5
                            && b[0] > rect[0][0] - 0.5
                            && a[1] < rect[1][1] + 0.5
                            && b[1] > rect[0][1] - 0.5
                    }) {
                        continue;
                    }
                    centre = Some(([cx, cy], rect));
                    break 'search;
                }
            }
        }
        let color = if warning { Rgb(174, 54, 24) } else { Rgb(17, 71, 109) };
        let pen = Pen { color, width: 0.23, dash: None };
        self.drawing.push(Prim::Circle { center: point, radius: 0.8, pen: None, fill: Some(color) });
        let Some((pos, [min, max])) = centre else { return };
        self.used.push([min, max]);
        self.drawing.push(Prim::line(point, pos, pen.clone()));
        self.drawing.push(Prim::rect(min, max, Some(pen), Some(Rgb::WHITE)));
        self.drawing.push(Prim::Text {
            pos,
            text,
            size,
            angle: 0.,
            h: HAlign::Center,
            v: VAlign::Middle,
            bold: total,
            color,
        });
    }
}

/// Each visible host's subtotal includes its whole physical branch, even
/// when a display tag hides a child. Hidden child callouts are suppressed.
pub fn annotations(doc: &Document, ids: &[Id], frame: [P2; 2], map: impl Fn(P2) -> P2) -> Vec<Prim> {
    let index = Index::new(doc);
    let shown = ids.iter().copied().collect::<BTreeSet<_>>();
    let mut layout = Layout { frame, used: vec![], drawing: vec![] };
    let de = doc.meta.sheet_language == Language::De;
    let total = if de { "Summe" } else { "Total" };
    for id in ids {
        let o = &doc.objects[id];
        if o.style.hidden {
            continue;
        }
        let linear = mounts::rail(&o.kind).is_some();
        let host = linear
            || matches!(
                o.kind,
                ObjectKind::Hoist { .. }
                    | ObjectKind::TrussRun { .. }
                    | ObjectKind::Support { .. }
                    | ObjectKind::TrussNode { .. }
            );
        let model = matches!(o.kind, ObjectKind::Fixture { .. } | ObjectKind::Model { .. });
        if !host && !model {
            continue;
        }
        let Some(world) = geom::world(doc, *id) else { continue };
        let branch = index.carried(*id);
        let mut at = world.translation;
        if let Some(r) = mounts::rail(&o.kind) {
            at = world.transform_point3(DVec3::X * (r.min + r.max) / 2.);
        }
        let anchor = map([at.x, at.y]);
        let issue = mounts::warning(doc, *id).is_some();
        let mut text = if host {
            let own = kg(branch.own_kg, usize::from(stagecraft_core::load::own_weight(o).is_none()));
            let own_label = if de { "Eigen" } else { "Own" };
            let sum = format!("{own_label} {own}  ·  {total} {}", kg(branch.total_kg(), branch.unknown));
            match (&o.kind, utilisation(o, &branch)) {
                // What the hook holds against what it may hold.
                (ObjectKind::Hoist { .. }, Some(pct)) => {
                    let load = if de { "Last" } else { "Load" };
                    format!("{load} {} ({pct:.0} %)  ·  {sum}", kg(branch.attached_kg, branch.unknown))
                }
                _ => sum,
            }
        } else {
            let (own, missing) = index.own(*id);
            let mut label = kg(own, missing);
            if let Some(array) = stagecraft_core::array::spec(o) {
                let cab = kg(array.cabinet_kg.unwrap_or_default(), usize::from(array.cabinet_kg.is_none()));
                let frame = kg(array.hardware_kg.unwrap_or_default(), usize::from(array.hardware_kg.is_none()));
                label = format!("{} × {cab} + {frame} = {label}", array.count());
            } else if branch.attached_kg > 0. || branch.unknown > missing {
                label.push_str(&format!("  ·  {total} {}", kg(branch.total_kg(), branch.unknown)));
            }
            label
        };
        let mut point = anchor;
        if let Some(parent) = o.parent.filter(|p| shown.contains(p))
            && mounts::rail(&doc.objects[&parent].kind).is_some()
        {
            let station = index.station(*id);
            text.push_str(&format!(" @ {:.2} m", station[0] * 0.001));
            if let Some(w) = geom::world(doc, parent) {
                let p = w.transform_point3(station.into());
                point = map([p.x, p.y]);
            }
        }
        if let ObjectKind::Fixture { fid: Some(fid), .. } = o.kind {
            text = format!("#{fid}  {text}");
        }
        if issue {
            text.insert_str(0, "! ");
        }
        layout.add(point, text, issue || branch.unknown > 0 || is_over(o, &branch), host);
    }
    layout.drawing
}
