use super::{Basis, Measurement, Review, Target};
use crate::{
    Session,
    ui::{ACCENT, MUTED, PANEL},
};
use egui::{Align2, Color32, FontId, RichText, Stroke, Ui, pos2, vec2};
use glam::{Mat4, Vec3};
use stagecraft_gdtf::{Silhouette, silhouette::silhouette_with};

const BLUE: Color32 = Color32::from_rgb(112, 196, 241);

/// Orthographic outlines computed once for the current model, independent of
/// camera pose and faders. The crosshairs mark articulated joint centres.
#[derive(Clone)]
pub(super) struct Elevation {
    silhouette: Silhouette,
    joints: Vec<[f32; 2]>,
}

impl Elevation {
    fn new(s: &Session, side: bool) -> Self {
        let mesh = &s.runtime.mesh;
        let rotation = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2)
            * if side { Mat4::from_rotation_z(-std::f32::consts::FRAC_PI_2) } else { Mat4::IDENTITY };
        let poses: Vec<_> = mesh.parts.iter().map(|p| rotation * p.instance.world).collect();
        Self {
            silhouette: silhouette_with(mesh, &poses),
            joints: mesh.axes().iter().map(|&i| poses[i].transform_point3(Vec3::ZERO).truncate().to_array()).collect(),
        }
    }

    fn show(&self, ui: &mut Ui, title: &str) {
        ui.label(RichText::new(title).color(MUTED).size(12.).strong());
        let Some(([x0, y0], [x1, y1])) = self.silhouette.bounds() else {
            ui.label("No visible mesh");
            return;
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 201.), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6., Color32::from_rgb(18, 24, 33));
        let w = x1 - x0;
        let h = y1 - y0;
        let scale = ((rect.width() - 36.) / w.max(1.)).min((rect.height() - 49.) / h.max(1.));
        let map =
            |[x, y]: [f32; 2]| rect.center() + vec2(x - (x0 + x1) * 0.5, (y0 + y1) * 0.5 - y) * scale + vec2(0., 11.);
        let tick = Stroke::new(1., Color32::from_rgb(79, 116, 143));
        for (_, part) in &self.silhouette.parts {
            painter.add(egui::Shape::convex_polygon(
                part.iter().copied().map(map).collect(),
                Color32::from_rgba_unmultiplied(88, 168, 230, 18),
                Stroke::new(1., BLUE),
            ));
        }
        let a = map([x0, y1]) - vec2(0., 8.);
        let b = map([x1, y1]) - vec2(0., 8.);
        painter.line_segment([a, b], tick);
        for p in [a, b] {
            painter.line_segment([p - vec2(0., 4.), p + vec2(0., 4.)], tick);
        }
        painter.text(
            pos2(rect.center().x, a.y - 4.),
            Align2::CENTER_BOTTOM,
            format!("{w:.1} mm"),
            FontId::monospace(11.),
            BLUE,
        );
        for &joint in &self.joints {
            let p = map(joint);
            painter.circle_stroke(p, 4., Stroke::new(1.4, ACCENT));
            for d in [vec2(7., 0.), vec2(0., 7.)] {
                painter.line_segment([p - d, p + d], Stroke::new(1., ACCENT));
            }
        }
        ui.label(RichText::new(format!("Height   {h:.1} mm")).monospace().color(MUTED).size(12.));
    }
}

fn field(ui: &mut Ui, t: &Target, value: &mut Measurement, provided: bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        let label = ui
            .allocate_ui_with_layout(
                vec2(ui.available_width() - 131., 26.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| ui.add(egui::Label::new(RichText::new(&t.label).strong()).truncate()),
            )
            .inner;
        label.clone().on_hover_text(&t.key);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if provided {
                changed |= ui
                    .checkbox(&mut value.enabled, "")
                    .on_hover_text(format!("Include {}", t.label))
                    .on_hover_text("Include in this edit")
                    .changed();
            } else {
                ui.add_space(24.);
            }
            let min = if t.signed { -1_000_000. } else { 0.001 };
            let response = ui
                .add(
                    egui::DragValue::new(&mut value.mm)
                        .speed(0.5)
                        .max_decimals(3)
                        .range(min..=1_000_000.)
                        .clamp_existing_to_range(false)
                        .suffix(" mm"),
                )
                .labelled_by(label.id);
            if response.changed() {
                value.enabled = true;
                changed = true;
            }
        });
    });
    ui.horizontal(|ui| {
        let (name, color) = match value.basis {
            Basis::Drawing => ("Drawing", BLUE),
            Basis::Measured => ("Measured", Color32::from_rgb(129, 215, 181)),
            Basis::Estimate => ("Estimate", ACCENT),
            Basis::Manual => ("Manual", Color32::WHITE),
        };
        if provided {
            ui.label(RichText::new(name).color(color).size(12.));
            if let Some(old) = value.submitted_mm.filter(|&old| old != value.mm) {
                ui.label(RichText::new(format!("Edited from {old}")).size(12.).color(ACCENT));
            }
            ui.add(egui::Label::new(RichText::new(&value.source).size(12.).color(MUTED)).truncate())
                .on_hover_text(format!("{}\nCurrent: {} mm", value.source, t.mm));
        } else {
            ui.label(RichText::new("Current profile").color(MUTED).size(12.));
        }
    });
    changed
}

impl Review {
    fn dimensions(&mut self, ui: &mut Ui, s: &Session) -> bool {
        ui.label(RichText::new("Measurements").size(20.).strong());
        let count = self.measurements.iter().filter(|v| v.enabled).count();
        let estimates = self.measurements.iter().filter(|v| v.enabled && v.basis == Basis::Estimate).count();
        ui.horizontal(|ui| {
            ui.label(format!("{count} included"));
            if estimates!=0{ui.colored_label(ACCENT,format!("{estimates} estimated"));}
            let info=ui.small_button("i");
            egui::Popup::menu(&info).show(|ui|{
                ui.set_max_width(270.);
                ui.label("Drag a number or click to type. Uncheck a value to keep the current dimension. Notes stay in this review.");
                ui.label(if self.linked{"Both drops start at the hanging surface. Measure the head from its rear to the lens face, with the beam pointing down. Unspecified dimensions use the template."}else{"Width is X, depth Y and height Z. Geometry positions are relative to their parent. Shared model edits affect all its instances."});
            });
        });
        if self.linked {
            ui.label(RichText::new("Moving head · check DMX and optics separately").size(12.).color(MUTED));
        }
        if let Some(error) = &self.error {
            ui.colored_label(ACCENT, error);
        }
        for warning in &self.warnings {
            ui.colored_label(ACCENT, warning);
        }
        let mut accept = false;
        ui.horizontal_wrapped(|ui| {
            accept = ui.add_enabled(self.candidate.is_some(), egui::Button::new("Apply changes")).clicked();
            if ui.button(if self.measurements.is_empty() { "Done" } else { "Discard" }).clicked() {
                self.dismiss = true;
            }
            if ui
                .add_enabled(
                    self.candidate.is_some(),
                    egui::Button::new(if self.compare { "Show proposal" } else { "Show current" }),
                )
                .clicked()
            {
                self.compare = !self.compare;
            }
        });
        ui.separator();
        if self.targets.len() > 16 {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Find part or dimension")
                    .desired_width(f32::INFINITY),
            );
        }
        let query = self.search.trim().to_lowercase();
        let mut change = None;
        let existing: std::collections::HashMap<_, _> =
            self.measurements.iter().enumerate().map(|(i, m)| (&m.key, i)).collect();
        let entries: Vec<_> =
            self.targets.iter().filter(|t| query.is_empty() || t.label.to_lowercase().contains(&query)).collect();
        if entries.is_empty() {
            ui.label("No matching dimensions");
        }
        egui::ScrollArea::vertical().id_salt("measurement list").show_rows(ui, 61., entries.len(), |ui, range| {
            for &t in &entries[range] {
                let index = existing.get(&t.key).copied();
                let mut m = index.map(|i| self.measurements[i].clone()).unwrap_or_else(|| Measurement {
                    key: t.key.clone(),
                    mm: t.mm,
                    source: format!("Current: {} mm", t.mm),
                    basis: Basis::Manual,
                    enabled: true,
                    submitted_mm: None,
                });
                let previous = m.mm;
                if ui
                    .push_id(&t.key, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        let changed = field(ui, t, &mut m, index.is_some());
                        ui.separator();
                        changed
                    })
                    .inner
                {
                    if previous != m.mm && m.basis != Basis::Manual {
                        m.submitted_mm =
                            Some(index.and_then(|i| self.measurements[i].submitted_mm).unwrap_or(previous));
                    }
                    change = Some((index, m));
                }
            }
        });
        if let Some((index, m)) = change {
            if let Some(i) = index {
                self.measurements[i] = m;
            } else {
                self.measurements.push(m);
            }
            self.compare = false;
            self.error = self.rebuild(s).err();
            self.drawings = None;
            ui.ctx().request_repaint();
            accept = false;
        }
        accept
    }
}

impl Session {
    pub(crate) fn review_panels(&mut self, ui: &mut Ui) -> Result<(), String> {
        let Some(mut review) = self.review.take() else { return Ok(()) };
        let frame = || egui::Frame::NONE.fill(PANEL).inner_margin(14);
        let accept = egui::Panel::right("measured dimensions")
            .default_size(376.)
            .min_size(328.)
            .max_size(540.)
            .frame(frame())
            .show(ui, |ui| review.dimensions(ui, self))
            .inner;
        if review.dismiss {
            ui.ctx().request_repaint();
            return Ok(());
        }

        if ui.available_width() > 595. {
            let model = if review.compare { &*self } else { review.candidate.as_ref().unwrap_or(&*self) };
            let rev = model.revision;
            if review.drawings.as_ref().is_none_or(|(id, _)| *id != rev) {
                review.drawings = Some((rev, [Elevation::new(model, false), Elevation::new(model, true)]));
            }
            let (_, views) = review.drawings.as_ref().unwrap();
            egui::Panel::left("model elevations").default_size(244.).min_size(190.).max_size(310.).frame(frame()).show(
                ui,
                |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.label(RichText::new("Neutral pose").size(18.).strong());
                        ui.label(
                            RichText::new(if review.compare || review.candidate.is_none() {
                                "Current profile"
                            } else {
                                "Proposed geometry"
                            })
                            .color(ACCENT),
                        );
                        ui.add_space(6.);
                        views[0].show(ui, "FRONT   /   X–Z");
                        ui.add_space(9.);
                        views[1].show(ui, "SIDE   /   Y–Z");
                        ui.separator();
                        ui.label(
                            RichText::new("Crosshairs show joint centres. Outlines approximate each part.")
                                .size(12.)
                                .color(MUTED),
                        );
                    });
                },
            );
        }
        let id = review.id;
        self.review = Some(review);
        if accept {
            self.accept_model(id)?;
            ui.ctx().request_repaint();
        }
        Ok(())
    }
    pub(crate) fn sync_review(&mut self) {
        if let Some(model) = self.review.as_mut().and_then(|r| r.candidate.as_mut()) {
            model.frame.clone_from(&self.frame);
            model.preview = self.preview;
        }
    }

    pub(crate) fn reviewed_model(&self) -> &Session {
        self.review.as_deref().filter(|r| !r.compare).and_then(|r| r.candidate.as_ref()).unwrap_or(self)
    }
}
