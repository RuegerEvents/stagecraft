//! Attachment controls shared by the inspector and both scene context menus.
use crate::{
    app::Studio,
    i18n::{t, tf},
    lengths, widgets,
};
use egui::{RichText, Ui};
use serde_json::{Value, json};
use stagecraft_core::{Document, Id, Object, ObjectKind, array, geom, load, mounts, props};

pub fn supported(o: &Object) -> bool {
    matches!(o.kind, ObjectKind::Fixture { .. } | ObjectKind::Model { .. }) || o.parent.is_some()
}

pub fn host(o: &Object) -> bool {
    matches!(o.kind, ObjectKind::Truss { .. } | ObjectKind::Batten { .. })
        || props::spec(o).is_some_and(|(p, _)| matches!(p.key, "pole" | "sub"))
}

fn describe(doc: &Document, id: Id) -> String {
    let o = &doc.objects[&id];
    let u = stagecraft_core::units::Units::of(&doc.meta);
    let Some(p) = geom::world_placement(doc, id) else { return o.name.clone() };
    let [x, y, z] = p.position;
    format!("{} · {} / {} / {}", o.name, u.field(x), u.field(y), u.field_with_unit(z))
}

pub fn choose(ui: &mut Ui, s: &mut Studio, id: Id) {
    let doc = s.engine.doc().clone();
    let Some(o) = doc.objects.get(&id) else { return };
    let label =
        if o.parent.is_some() || o.attrs.contains_key("missing_mount") { t("rig.rehang") } else { t("rig.attach") };
    ui.menu_button(label, |ui| {
        let mut candidates: Vec<_> = doc
            .objects
            .values()
            .filter(|p| {
                p.id != id
                    && !doc.is_ancestor(id, p.id)
                    && if array::spec(o).is_some() { host(p) } else { mounts::compatible(&doc, id, p.id) }
            })
            .map(|p| (describe(&doc, p.id), p.id))
            .collect();
        candidates.sort();
        if candidates.is_empty() {
            ui.weak(t("rig.no_host"));
        }
        egui::ScrollArea::vertical().max_height(280.).show(ui, |ui| {
            for (name, parent) in candidates {
                if ui.selectable_label(o.parent == Some(parent), name).clicked() {
                    let along = geom::world(&doc, parent)
                        .zip(geom::world(&doc, id))
                        .map(|(p, c)| p.inverse().transform_point3(c.translation).x)
                        .unwrap_or_default();
                    let along = match doc.objects[&parent].kind {
                        ObjectKind::Truss { length, .. } => along.clamp(0., length),
                        ObjectKind::Batten { length, .. } => along.clamp(-length / 2., length / 2.),
                        _ => 0.,
                    };
                    s.ui.library.designs.rehang = Some((id, parent, along));
                    ui.close();
                }
            }
        });
    });
}

pub fn preview(ui: &mut Ui, s: &mut Studio) {
    let Some((id, parent, mut along)) = s.ui.library.designs.rehang.take() else { return };
    let doc = s.engine.doc();
    let (Some(o), Some(p)) = (doc.objects.get(&id), doc.objects.get(&parent)) else { return };
    let is_array = array::spec(o).is_some();
    let cmd = if is_array { "array.rehang" } else { "mount.rehang" };
    let mut commit = None;
    let closed = crate::dialog_ui::modal(ui.ctx(), "rehang", t("rig.preview"), "link", |ui| {
        ui.strong(&o.name);
        if let Some(old) = o.parent.filter(|key| doc.objects.contains_key(key)) {
            ui.weak(describe(doc, old));
        }
        ui.label(format!("→ {}", describe(doc, parent)));
        let mut args = json!({"id":id,"parent":parent});
        let range = match p.kind {
            ObjectKind::Truss { length, .. } => Some(0.0..=length),
            ObjectKind::Batten { length, .. } => Some(-length / 2.0..=length / 2.0),
            _ => None,
        };
        if let Some(range) = range {
            ui.label(t("rig.along"));
            ui.add(egui::Slider::new(&mut along, range).suffix(" mm"));
            args["along"] = json!(along);
        }
        let mut trial = stagecraft_core::Engine::with_document(doc.clone());
        let valid = match trial.execute(cmd, args.clone()) {
            Ok(_) => {
                let load = load::load_of(trial.doc(), parent);
                ui.label(format!(
                    "{} · {:.1} kg → {:.1} kg",
                    t("load.attached"),
                    load::load_of(doc, parent).attached_kg,
                    load.attached_kg
                ));
                if let Some(from) = o.parent.filter(|from| *from != parent && doc.objects.contains_key(from)) {
                    ui.label(format!(
                        "{} · {:.1} kg → {:.1} kg",
                        doc.objects[&from].name,
                        load::load_of(doc, from).attached_kg,
                        load::load_of(trial.doc(), from).attached_kg
                    ));
                }
                if load.unknown > 0 {
                    ui.colored_label(ui.visuals().warn_fg_color, tf("load.unknown", &[("n", &load.unknown)]));
                }
                if let Some(a) = array::spec(&trial.doc().objects[&id]) {
                    ui.label(a.hardware_name());
                }
                true
            }
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e.message);
                false
            }
        };
        if crate::dialog_ui::actions(ui, t("rig.apply"), valid, false) {
            commit = Some(args);
        }
    });
    if let Some(args) = commit {
        if s.run(cmd, args).is_ok() {
            let _ = s.run("selection.set", json!({"ids":[id]}));
        }
    } else if !closed {
        s.ui.library.designs.rehang = Some((id, parent, along));
    }
}

pub fn fields(ui: &mut Ui, s: &mut Studio, doc: &Document, o: &Object) {
    let id = o.id;
    if let Some(reason) = mounts::warning(doc, id) {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            t(match reason {
                "missing_mount" => "design.missing_mount",
                "displaced" => "rig.displaced",
                _ => "rig.incompatible",
            }),
        );
    }
    if let Some(parent) = o.parent.filter(|p| doc.objects.contains_key(p)) {
        ui.label(format!("{} · {}", t("rig.host"), doc.objects[&parent].name)).on_hover_text(describe(doc, parent));
        if matches!(mounts::constraint(doc, id), Some(mounts::Constraint::Fixed)) {
            ui.weak(t("rig.fixed"));
        }
        if matches!(&o.kind, ObjectKind::Model { .. })
            && array::spec(o).is_none()
            && props::mount_point(doc, parent).is_some()
        {
            ui.collapsing(t("rig.adjust"), |ui| {
                let mut socket =
                    o.attrs.get("mount.socket").and_then(|v| serde_json::from_str::<[f64; 3]>(v).ok()).unwrap_or_else(
                        || {
                            geom::placement_to_affine(&o.placement)
                                .inverse()
                                .transform_point3(props::mount_point(doc, parent).unwrap().into())
                                .to_array()
                        },
                    );
                let original = socket;
                for (label, value) in ["X", "Y", "Z"].iter().zip(&mut socket) {
                    ui.horizontal(|ui| {
                        ui.label(*label);
                        ui.add(egui::DragValue::new(value).suffix(" mm"));
                    });
                }
                if socket != original {
                    let _ = s.run("mount.socket", json!({"id":id,"position":socket}));
                }
            });
        }
        if let Some(mounts::Constraint::Rail { min, max }) = mounts::constraint(doc, id) {
            let u = lengths::of(s);
            let mut p = o.placement.position;
            egui::Grid::new(("mount_position", id)).num_columns(2).show(ui, |ui| {
                widgets::prop_label(ui, lengths::label(&u, t("rig.station")));
                if let Some(text) = widgets::edit_field(
                    ui,
                    egui::Id::unique(("along", id)),
                    &u.field(p[0]),
                    ui.available_width(),
                    "Mount position",
                ) && let Some(mm) = lengths::parse_or_error(s, &text)
                {
                    p[0] = mm.clamp(min, max);
                    let _ = s.run("object.set_placement", json!({"id":id,"position":p}));
                }
                ui.end_row();
            });
        }
    }
    ui.horizontal_wrapped(|ui| {
        choose(ui, s, id);
        if let Some(parent) = o.parent
            && ui.button(t("inspector.select_parent")).clicked()
        {
            let _ = s.run("selection.set", json!({"ids":[parent]}));
        }
        if (o.parent.is_some() || o.attrs.contains_key("missing_mount")) && ui.button(t("inspector.detach")).clicked() {
            let _ = s.run("object.detach", json!({"ids":[id]}));
        }
    });
}

pub fn weight(ui: &mut Ui, s: &mut Studio, objects: &[&Object]) {
    if !objects.iter().all(|o| matches!(o.kind, ObjectKind::Model { .. }) && array::spec(o).is_none()) {
        return;
    }
    let ids: Vec<_> = objects.iter().map(|o| o.id).collect();
    let kg = crate::inspector::common(objects.iter().map(|o| load::own_weight(o)));
    egui::Grid::new("model_weight").num_columns(2).show(ui, |ui| {
        widgets::prop_label(ui, t("rig.mass"));
        let hint = if kg.is_none() { t("inspector.mixed") } else { t("rig.unknown") };
        if let Some(v) = widgets::edit_field_hint(
            ui,
            egui::Id::unique(("object_mass", &ids)),
            &kg.flatten().map(lengths::fmt_number).unwrap_or_default(),
            ui.available_width(),
            "Object weight",
            hint,
        ) {
            let value = if v.trim().is_empty() {
                Value::Null
            } else if let Some(n) = lengths::parse_number(&v) {
                json!(n)
            } else {
                s.ui.error(t("rig.invalid"));
                return;
            };
            let _ = s.run("load.set_weight", json!({"ids":ids,"weight_kg":value}));
        }
        ui.end_row();
    });
}

pub fn positions(ui: &mut Ui, s: &mut Studio, doc: &Document, o: &Object) {
    if !matches!(
        o.kind,
        ObjectKind::Truss { .. } | ObjectKind::TrussRun { .. } | ObjectKind::Batten { .. } | ObjectKind::Hoist { .. }
    ) {
        return;
    }
    let positions = load::positions(doc, o.id);
    if positions.is_empty() {
        return;
    }
    let u = lengths::of(s);
    ui.collapsing(t("rig.points"), |ui| {
        for point in positions {
            let text = format!(
                "{} · {} · {:.1} kg{}",
                u.field_with_unit(point.along_mm),
                point.name,
                point.known_kg,
                if point.unknown > 0 { " + ?" } else { "" }
            );
            if ui.selectable_label(false, RichText::new(text).small()).clicked() {
                let _ = s.run("selection.set", json!({"ids":[point.id]}));
            }
        }
        ui.weak(t("rig.scope"));
    });
}
