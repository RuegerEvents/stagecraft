//! Side elevation and controls for a single linked line array.
use crate::{app::Studio, i18n::t, lengths, widgets};
use egui::{Color32, Stroke, Ui};
use serde_json::json;
use stagecraft_core::{
    Id,
    array::{self, Array},
    geom,
};

pub fn editor(ui: &mut Ui, s: &mut Studio, id: Id, mut a: Array) {
    presets(ui, s, id);
    widgets::rule(ui);
    let old = a.clone();
    let mut count = a.count();
    let mut model = a.model.clone();
    let mut changes = serde_json::Map::new();
    egui::Grid::new(("array_edit", id)).num_columns(2).spacing([6., 3.]).show(ui, |ui| {
        widgets::prop_label(ui, t("array.model"));
        let r = widgets::combo_w(ui.available_width() - 8., ("array_model", id))
            .selected_text(a.profile().name)
            .show_ui(ui, |ui| {
                for m in array::MODELS {
                    ui.selectable_value(&mut model, m.key.to_owned(), m.name);
                }
            });
        widgets::name(&r.response, egui::Role::ComboBox, "Array model");
        ui.end_row();
        widgets::prop_label(ui, t("array.hardware"));
        ui.label(a.hardware_name());
        ui.end_row();
        widgets::prop_label(ui, t("array.count"));
        let r = ui.add(egui::DragValue::new(&mut count).range(1..=array::MAX_COUNT));
        widgets::name(&r, egui::Role::SpinButton, "Cabinet count");
        ui.end_row();
        widgets::prop_label(ui, t("array.tilt"));
        ui.add(egui::DragValue::new(&mut a.tilt).range(-90.0..=90.0).speed(0.25).suffix("°"));
        ui.end_row();
        for (field, key, mass) in
            [("cabinet_kg", "array.cabinet_mass", a.cabinet_kg), ("hardware_kg", "array.hardware_mass", a.hardware_kg)]
        {
            widgets::prop_label(ui, t(key));
            if let Some(text) = widgets::edit_field_hint(
                ui,
                egui::Id::unique((id, field)),
                &mass.map(lengths::fmt_number).unwrap_or_default(),
                ui.available_width(),
                t(key),
                t("rig.unknown"),
            ) {
                let n = if text.trim().is_empty() { Some(0.) } else { lengths::parse_number(&text) };
                if let Some(n) = n.filter(|n| *n >= 0.) {
                    changes.insert(field.into(), json!(n));
                } else {
                    s.ui.error(t("rig.invalid"));
                }
            }
            ui.end_row();
        }
    });
    let selected = ui.make_persistent_id(("array_joint", id));
    let mut joint = ui.data(|d| d.get_temp::<usize>(selected)).unwrap_or_default().min(a.count().saturating_sub(2));
    side(ui, &mut a, &mut joint);
    if !a.splay.is_empty() {
        ui.weak(t("array.splay"));
        ui.horizontal(|ui| {
            let r = widgets::combo_w(88., ("joint", id))
                .selected_text(format!("{} – {}", joint + 1, joint + 2))
                .show_ui(ui, |ui| {
                    for i in 0..a.splay.len() {
                        ui.selectable_value(&mut joint, i, format!("{} – {}", i + 1, i + 2));
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, "Array joint");
            let max = a.profile().max_splay;
            ui.spacing_mut().slider_width = (ui.available_width() - 62.).max(40.);
            let r = ui.add(egui::Slider::new(&mut a.splay[joint], 0.0..=max).step_by(0.1).suffix("°"));
            widgets::name(&r, egui::Role::Slider, "Joint angle");
        });
        ui.data_mut(|d| d.insert_temp(selected, joint));
        if ui.button(t("array.equal")).clicked() {
            let angle = a.splay[joint];
            a.splay.fill(angle);
        }
    }
    ui.weak(t("array.note"));
    if model != old.model {
        changes.insert("model".into(), json!(model));
    }
    if count != a.count() {
        changes.insert("count".into(), json!(count));
    }
    if a.tilt != old.tilt {
        changes.insert("tilt".into(), json!(a.tilt));
    }
    if a.splay != old.splay {
        changes.insert("splay".into(), json!(a.splay));
    }
    if !changes.is_empty() {
        changes.insert("id".into(), json!(id));
        let _ = s.run("array.update", changes.into());
    }
}

/// Derive the sketch from the same cabinet transforms as the mesh. The highlighted
/// seam picks which of the n − 1 angles the slider edits, in top-to-bottom order.
fn side(ui: &mut Ui, a: &mut Array, joint: &mut usize) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 174.), egui::Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let colours = crate::theme::of(ui);
    p.rect_filled(rect, 4., colours.panel_dark);
    let [lo, hi] = a.bounds();
    let k = ((rect.width() - 50.) as f64 / (hi[1] - lo[1])).min((rect.height() - 24.) as f64 / (hi[2] - lo[2]));
    let screen = |y: f64, z: f64| {
        rect.center() + egui::vec2(((y - (hi[1] + lo[1]) / 2.) * k) as f32, (((hi[2] + lo[2]) / 2. - z) * k) as f32)
    };
    let [_, d, h] = a.profile().size;
    let end = a.hardware_height() * if a.flown { -1. } else { 1. };
    p.rect_filled(egui::Rect::from_two_pos(screen(-d / 2., 0.), screen(d / 2., end)), 1., colours.text2);
    let mut joints = Vec::new();
    for (i, pose) in a.poses().iter().enumerate() {
        let frame = geom::placement_to_affine(pose);
        let at = |y, z| {
            let v = frame.transform_point3(glam::DVec3::new(0., y, z));
            screen(v.y, v.z)
        };
        let rear = (h / 2. - d * (a.profile().max_splay / 2.).to_radians().tan()).max(1.);
        let points = vec![at(-d / 2., h / 2.), at(d / 2., rear), at(d / 2., -rear), at(-d / 2., -h / 2.)];
        if i > 0 {
            joints.push(points[0]);
        }
        p.add(egui::Shape::convex_polygon(points, Color32::from_rgb(50, 57, 68), Stroke::new(1., colours.text2)));
        if h * k > 14. {
            p.text(
                at(0., 0.),
                egui::Align2::CENTER_CENTER,
                (i + 1).to_string(),
                crate::theme::bold(11.),
                Color32::WHITE,
            );
        }
    }
    if !joints.is_empty() {
        let start = ui.input(|i| i.pointer.press_origin()).or_else(|| r.interact_pointer_pos());
        if (r.clicked() || r.drag_started())
            && let Some(pos) = start
            && let Some((i, _)) =
                joints.iter().enumerate().min_by(|(_, a), (_, b)| a.distance(pos).total_cmp(&b.distance(pos)))
        {
            *joint = i;
            ui.data_mut(|d| d.insert_temp(r.id, a.splay[i]));
        }
        if r.dragged()
            && let Some(angle) = ui.data(|d| d.get_temp::<f64>(r.id))
        {
            let change = r.total_drag_delta().unwrap_or_default().x as f64 / 12.;
            a.splay[*joint] = ((angle + change) * 10.).round().clamp(0., a.profile().max_splay * 10.) / 10.;
        }
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        r.on_hover_text(t("array.drag_joint"));
    }
    for (i, pt) in joints.into_iter().enumerate() {
        p.circle_filled(
            pt,
            if i == *joint { 5. } else { 3. },
            if i == *joint { colours.accent } else { colours.text2 },
        );
    }
}

fn presets(ui: &mut Ui, s: &mut Studio, id: Id) {
    let doc = s.engine.doc().clone();
    ui.horizontal_wrapped(|ui| {
        ui.strong(t("array.presets"));
        if !doc.array_presets.is_empty() {
            ui.menu_button(t("array.apply"), |ui| {
                for (name, preset) in &doc.array_presets {
                    if ui.button(format!("{name} · {} × {}", preset.count(), preset.profile().name)).clicked() {
                        ui.close();
                        let _ = s.run("array.preset_apply", json!({"id":id,"name":name}));
                    }
                }
            });
        }
        let plus = widgets::icon_button(ui, widgets::Icon::Plus, t("array.save")).on_hover_text(t("array.save"));
        egui::Popup::menu(&plus).show(|ui| {
            ui.set_min_width(196.);
            let name = &mut s.ui.library.designs.preset;
            let r = ui.add(egui::TextEdit::singleline(name).hint_text(t("array.preset")).desired_width(176.));
            widgets::name(&r, egui::Role::TextInput, "Array preset name");
            let label = if doc.array_presets.contains_key(name.trim()) { t("array.revise") } else { t("array.save") };
            if ui.add_enabled(!name.trim().is_empty(), egui::Button::new(label)).clicked() {
                let args = json!({"id":id,"name":name.trim()});
                if s.run("array.preset_save", args).is_ok() {
                    s.ui.library.designs.preset.clear();
                    ui.close();
                }
            }
        });
    });
}

pub fn show(ctx: &egui::Context, s: &mut Studio) {
    let Some(id) = s.ui.library.designs.array_editor else { return };
    let Some((name, a)) = s.engine.doc().objects.get(&id).and_then(|o| array::spec(o).map(|a| (o.name.clone(), a)))
    else {
        s.ui.library.designs.array_editor = None;
        return;
    };
    let title = format!("{} · {}", name, if a.flown { t("array.flown") } else { t("array.stacked") });
    let open = crate::dialog_ui::floating(ctx, "array_editor", &title, "sliders", "Array editor", 380., |ui| {
        editor(ui, s, id, a);
        let mass = stagecraft_core::load::load_of(s.engine.doc(), id);
        ui.separator();
        ui.strong(format!(
            "{} · {:.1} kg{}",
            t("load.total"),
            mass.total_kg(),
            if mass.unknown > 0 { " + ?" } else { "" }
        ));
        if mass.unknown > 0 {
            ui.colored_label(ui.visuals().warn_fg_color, crate::i18n::tf("load.unknown", &[("n", &mass.unknown)]));
        }
    });
    if !open {
        s.ui.library.designs.array_editor = None;
    }
}
