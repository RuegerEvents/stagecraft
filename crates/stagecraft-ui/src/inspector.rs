//! The context inspector: only the fields that fit the selection. With several objects
//! selected, a field shows a value when all agree, and an edit applies to all of them
//! (one undo step through `batch`).

use egui::{RichText, Ui};
use serde_json::{Value, json};
use stagecraft_core::model::Aim;
use stagecraft_core::units::Units;
use stagecraft_core::{Id, Object, ObjectKind};

use crate::app::Studio;
use crate::i18n::{t, tf};
use crate::lengths::{fmt_number, parse_number};
use crate::widgets::{self, button, edit_field_hint};

/// The one value all items share, if they do.
pub fn common<T: PartialEq>(mut it: impl Iterator<Item = T>) -> Option<T> {
    let first = it.next()?;
    for x in it {
        if x != first {
            return None;
        }
    }
    Some(first)
}

/// A labelled field; `None` as current shows the "mixed" hint.
pub(crate) fn field(ui: &mut Ui, key: &str, salt: &str, current: Option<String>) -> Option<String> {
    field_as(ui, t(key).to_owned(), key, salt, current)
}

/// A length field: the label names the project unit ("Width (m)"), the accessible
/// name stays "Inspector Width".
fn len_field(ui: &mut Ui, s: &Studio, key: &str, salt: &str, current: Option<String>) -> Option<String> {
    field_as(ui, crate::lengths::label(&crate::lengths::of(s), t(key)), key, salt, current)
}

fn field_as(ui: &mut Ui, label: String, key: &str, salt: &str, current: Option<String>) -> Option<String> {
    crate::widgets::prop_label(ui, label);
    let id = egui::Id::unique(("inspector", salt));
    let mixed = current.is_none();
    let hint = if mixed { t("inspector.mixed") } else { "" };
    let out =
        edit_field_hint(ui, id, &current.unwrap_or_default(), f32::INFINITY, &format!("Inspector {}", t(key)), hint);
    ui.end_row();
    out
}

fn batch(s: &mut Studio, steps: Vec<Value>) {
    match steps.len() {
        0 => {}
        1 => {
            let step = &steps[0];
            let _ = s.run(step["command"].as_str().unwrap_or_default(), step["args"].clone());
        }
        _ => {
            let _ = s.run("batch", json!({ "commands": steps }));
        }
    }
}

fn step(command: &str, args: Value) -> Value {
    json!({ "command": command, "args": args })
}

pub fn show(ui: &mut Ui, s: &mut Studio) {
    let u = crate::lengths::of(s);
    let sel: Vec<Id> = s.engine.selection().to_vec();
    let doc = s.engine.doc().clone();
    let objs: Vec<&Object> = sel.iter().filter_map(|id| doc.objects.get(id)).collect();
    if objs.is_empty() {
        if crate::designs::inspector(ui, s) {
            return;
        }
        if s.ui.sketch.selected.is_none() && s.ui.sketch.picked.is_empty() {
            ui.label(RichText::new(t("inspector.nothing")).weak());
            ui.add_space(8.0);
        }
        crate::sketch_ui::inspector(ui, s);
        ui.add_space(8.0);
        document_fields(ui, s);
        return;
    }
    let ty = common(objs.iter().map(|o| o.kind.type_name()));
    let title = match (objs.len(), ty) {
        (1, _) => format!("{} · {}", objs[0].name, t(&format!("type.{}", objs[0].kind.type_name()))),
        (n, Some(ty)) => tf("inspector.n_of_type", &[("n", &n), ("type", &t(&format!("type.{ty}.plural")))]),
        (n, None) => tf("inspector.n_objects", &[("n", &n)]),
    };
    if let [o] = objs.as_slice()
        && let Some(a) = stagecraft_core::array::spec(o)
    {
        crate::widgets::section(ui, format!("{} · {} × {}", o.name, a.count(), a.profile().name));
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("cmd.ui.array_editor")).clicked() {
                let _ = s.run("ui.array_editor", json!({"id":o.id}));
            }
            ui.weak(a.hardware_name());
        });
    } else {
        crate::widgets::section(ui, title);
    }
    ui.add_space(4.0);

    // Roots and objects whose parent is not selected: absolute edits apply to them,
    // their children follow.
    let tops: Vec<Id> =
        sel.iter().copied().filter(|id| !sel.iter().any(|o| o != id && doc.is_ancestor(*o, *id))).collect();
    let worlds: Vec<(Id, stagecraft_core::Placement)> =
        tops.iter().filter_map(|id| stagecraft_core::geom::world_placement(&doc, *id).map(|w| (*id, w))).collect();

    egui::Grid::new("inspector_common").num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
        let name = common(objs.iter().map(|o| o.name.clone()));
        if let Some(v) = field(ui, "inspector.name", "name", name) {
            batch(s, sel.iter().map(|id| step("object.rename", json!({ "id": id, "name": v }))).collect());
        }

        crate::widgets::prop_label(ui, t("inspector.layer"));
        let layer = common(objs.iter().map(|o| o.layer));
        let shown =
            layer.and_then(|l| doc.layers.get(&l)).map_or_else(|| t("inspector.mixed").to_owned(), |l| l.name.clone());
        let r = crate::widgets::combo_w(ui.available_width() - 8.0, "inspector_layer").selected_text(shown).show_ui(
            ui,
            |ui| {
                for l in doc.layers_sorted() {
                    if ui.selectable_label(layer == Some(l.id), &l.name).clicked() {
                        let _ = s.run("object.set_layer", json!({ "ids": sel, "layer": l.id }));
                    }
                }
            },
        );
        widgets::name(&r.response, egui::Role::ComboBox, format!("Inspector {}", t("inspector.layer")));
        ui.end_row();

        crate::designs::membership(ui, s, &sel);

        let constraint = if let [o] = objs.as_slice() { stagecraft_core::mounts::constraint(&doc, o.id) } else { None };
        // Floors, walls and ceilings name their height themselves ("Top height" …) below.
        let own_height = ty.is_some_and(|t| matches!(t, "floor" | "wall" | "ceiling"));
        for (axis, key) in [(0usize, "inspector.x"), (1, "inspector.y"), (2, "inspector.z")] {
            if matches!(
                constraint,
                Some(stagecraft_core::mounts::Constraint::Rail { .. } | stagecraft_core::mounts::Constraint::Fixed)
            ) || axis == 2 && constraint.is_some()
            {
                continue;
            }
            if axis == 2 && own_height {
                continue;
            }
            // Heights are above the object's layer, as in the tool options.
            let shown = |id: &Id, w: &stagecraft_core::Placement| {
                if axis == 2 { w.position[2] - layer_elevation(&doc, *id) } else { w.position[axis] }
            };
            let cur = common(worlds.iter().map(|(id, w)| u.field(shown(id, w))));
            let cur = cur.or_else(|| (worlds.is_empty()).then(String::new));
            if let Some(v) = len_field(ui, s, key, key, cur) {
                let Some(mm) = u.parse(&v) else {
                    s.ui.error(tf("status.bad_number", &[("text", &v)]));
                    continue;
                };
                let steps = worlds
                    .iter()
                    .filter_map(|(id, w)| {
                        let mut d = [0.0; 3];
                        d[axis] = mm - shown(id, w);
                        (d[axis].abs() > 1e-9).then(|| step("object.move", json!({ "ids": [id], "delta": d })))
                    })
                    .collect();
                batch(s, steps);
            }
        }
        // A fixture's base may stand or lie: its heading, not the last Euler angle.
        let fixtures = ty == Some("fixture");
        let turn = |id: &Id, w: &stagecraft_core::Placement| match stagecraft_core::geom::world(&doc, *id) {
            Some(world) if fixtures => stagecraft_core::mounting::heading(&world),
            _ => w.rotation[2],
        };
        let rot = common(worlds.iter().map(|(id, w)| fmt_number(turn(id, w))));
        if let Some(v) = field(ui, "inspector.rotation", "rotation", rot) {
            match crate::tools::parse_angle(&v) {
                Some(a) => {
                    let steps = worlds
                        .iter()
                        .filter_map(|(id, w)| {
                            let d = a - turn(id, w);
                            (d.abs() > 1e-9)
                                .then(|| step("object.rotate", json!({ "ids": [id], "angle": d, "pivot": w.position })))
                        })
                        .collect();
                    batch(s, steps);
                }
                None => s.ui.error(tf("status.bad_angle", &[("text", &v)])),
            }
        }
        if fixtures {
            mounting_rows(ui, s, &doc, &sel);
            head_rows(ui, s, &doc, &objs, &sel);
        }
    });

    if let [o] = objs.as_slice()
        && matches!(o.kind, ObjectKind::Fixture { .. } | ObjectKind::Model { .. })
    {
        crate::rigging::fields(ui, s, &doc, o);
    }
    crate::rigging::weight(ui, s, &objs);
    if let Some(ty) = ty {
        crate::widgets::rule(ui);
        egui::Grid::new("inspector_kind").num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
            kind_fields(ui, s, ty, &objs, &sel);
        });
    }

    if let [o] = objs.as_slice() {
        load_section(ui, &doc, o);
        crate::rigging::positions(ui, s, &doc, o);
    }

    tags_field(ui, s, &doc, &objs, &sel);
    widgets::rule(ui);
    crate::designs::selection(ui, s);

    let parents: Vec<Id> = objs.iter().filter_map(|o| o.parent).collect();
    if !parents.is_empty()
        && !(objs.len() == 1 && matches!(objs[0].kind, ObjectKind::Fixture { .. } | ObjectKind::Model { .. }))
    {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let names: Vec<String> =
                parents.iter().filter_map(|p| doc.objects.get(p).map(|o| o.name.clone())).collect();
            let shown = common(names.iter().cloned()).unwrap_or_else(|| t("inspector.mixed").to_owned());
            ui.label(tf("inspector.attached_to", &[("name", &shown)]));
            if let Some(&p) = common(parents.iter())
                && button(ui, t("inspector.select_parent"), "Select parent").clicked()
            {
                let _ = s.run("selection.set", json!({ "ids": [p] }));
            }
            if button(ui, t("inspector.detach"), "Detach").clicked() {
                let ids: Vec<Id> = objs.iter().filter(|o| o.parent.is_some()).map(|o| o.id).collect();
                let _ = s.run("object.detach", json!({ "ids": ids }));
            }
        });
    }
}

/// Elevation of the object's layer: the datum its heights are measured from.
fn layer_elevation(doc: &stagecraft_core::Document, id: Id) -> f64 {
    doc.objects.get(&id).and_then(|o| doc.layers.get(&o.layer)).map_or(0.0, |l| l.elevation)
}

/// A height above the layer (world z minus the layer's elevation) of the selected
/// objects, edited as a vertical move: a floor's top, a wall's base.
fn height_row(ui: &mut Ui, s: &mut Studio, sel: &[Id], key: &str, salt: &str) {
    let doc = s.engine.doc();
    let above =
        |id: &Id| stagecraft_core::geom::world_placement(doc, *id).map(|w| w.position[2] - layer_elevation(doc, *id));
    let heights: Vec<(Id, f64)> = sel.iter().filter_map(|id| above(id).map(|z| (*id, z))).collect();
    let u = Units::of(&doc.meta);
    let cur = common(heights.iter().map(|(_, z)| u.field(*z)));
    if let Some(v) = len_field(ui, s, key, salt, cur)
        && let Some(mm) = mm_or_error(s, &v)
    {
        let steps = heights
            .iter()
            .filter(|(_, z)| (mm - z).abs() > 1e-9)
            .map(|(id, z)| step("object.move", json!({ "ids": [id], "delta": [0.0, 0.0, mm - z] })))
            .collect();
        batch(s, steps);
    }
}

/// Under a height row: where that is in the world when the layer is raised or lowered.
fn world_note(ui: &mut Ui, s: &Studio, objs: &[&Object]) {
    let doc = s.engine.doc();
    let Some(layer) = common(objs.iter().map(|o| o.layer)).and_then(|l| doc.layers.get(&l)) else { return };
    if layer.elevation == 0.0 {
        return;
    }
    let world = |o: &&Object| stagecraft_core::geom::world_placement(doc, o.id).map_or(0.0, |w| w.position[2]);
    let u = Units::of(&doc.meta);
    let Some(z) = common(objs.iter().map(|o| u.field_with_unit(world(o)))) else { return };
    crate::widgets::prop_label(ui, "");
    let note =
        tf("inspector.world_height", &[("z", &z), ("layer", &layer.name), ("e", &u.field_with_unit(layer.elevation))]);
    ui.label(RichText::new(note).weak().small());
    ui.end_row();
}

/// How the base is mounted, with its angles when it is none of the usual ways.
fn mounting_rows(ui: &mut Ui, s: &mut Studio, doc: &stagecraft_core::Document, sel: &[Id]) {
    use stagecraft_core::mounting::{Mounting, of};
    let world = |id: &Id| stagecraft_core::geom::world(doc, *id).unwrap_or_default();
    let current = common(sel.iter().map(|id| of(&world(id))));
    let label = |m: Mounting| {
        t(match m {
            Mounting::Hanging => "inspector.mounting.hanging",
            Mounting::Standing => "inspector.mounting.standing",
            Mounting::Sideways => "inspector.mounting.sideways",
            Mounting::Free => "inspector.mounting.free",
        })
    };
    // "Free" shows the angles; typing one makes the base free.
    let key = ui.make_persistent_id(("mounting_free", sel));
    let mut free = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false) || current == Some(Mounting::Free);
    crate::widgets::prop_label(ui, t("inspector.mounting"));
    let shown = if free { label(Mounting::Free) } else { current.map_or_else(|| t("inspector.mixed"), label) };
    let r = crate::widgets::combo_w(ui.available_width() - 8.0, "inspector_mounting").selected_text(shown).show_ui(
        ui,
        |ui| {
            for m in [Mounting::Hanging, Mounting::Standing, Mounting::Sideways, Mounting::Free] {
                let on = if free { m == Mounting::Free } else { current == Some(m) };
                if ui.selectable_label(on, label(m)).clicked() {
                    free = m == Mounting::Free;
                    ui.data_mut(|d| d.insert_temp(key, free));
                    if !free {
                        let _ = s.run("fixture.orient", json!({ "ids": sel, "mounting": m }));
                    }
                }
            }
        },
    );
    r.response.clone().on_hover_text(t("inspector.mounting_hint"));
    widgets::name(&r.response, egui::Role::ComboBox, format!("Inspector {}", t("inspector.mounting")));
    ui.end_row();
    if !free {
        return;
    }
    let turns: Vec<(Id, [f64; 3])> =
        sel.iter().filter_map(|id| Some((*id, stagecraft_core::geom::world_placement(doc, *id)?.rotation))).collect();
    for (axis, name) in [(0usize, "inspector.base_x"), (1, "inspector.base_y")] {
        let now = common(turns.iter().map(|(_, r)| fmt_number(r[axis])));
        if let Some(v) = field(ui, name, name, now) {
            match crate::tools::parse_angle(&v) {
                Some(a) => {
                    let steps = turns.iter().map(|(id, r)| {
                        let mut r = *r;
                        r[axis] = a;
                        step("fixture.orient", json!({ "ids": [id], "rotation": r }))
                    });
                    batch(s, steps.collect());
                }
                None => s.ui.error(tf("status.bad_angle", &[("text", &v)])),
            }
        }
    }
}

/// Where the head points, for lamps whose type is known.
fn head_rows(ui: &mut Ui, s: &mut Studio, doc: &stagecraft_core::Document, objs: &[&Object], sel: &[Id]) {
    let typed =
        |o: &&Object| matches!(&o.kind, ObjectKind::Fixture { gdtf: Some(k), .. } if doc.fixture_types.contains_key(k));
    if !objs.iter().all(typed) {
        return;
    }
    let angle = |f: fn(&Aim) -> f64| {
        common(objs.iter().map(|o| match &o.kind {
            ObjectKind::Fixture { aim, .. } => fmt_number(f(aim)),
            _ => String::new(),
        }))
    };
    ui.label(RichText::new(t("inspector.head")).strong()).on_hover_text(t("inspector.head_hint"));
    ui.end_row();
    for (label, arg, value) in
        [("inspector.pan", "pan_deg", angle(|a| a.pan)), ("inspector.tilt", "tilt_deg", angle(|a| a.tilt))]
    {
        if let Some(v) = field(ui, label, arg, value) {
            match crate::tools::parse_angle(&v) {
                Some(n) => {
                    batch(s, sel.iter().map(|id| step("fixture.update", json!({ "id": id, arg: n }))).collect());
                }
                None => s.ui.error(tf("status.bad_angle", &[("text", &v)])),
            }
        }
    }
}

fn manual_zoom_row(ui: &mut Ui, s: &mut Studio, doc: &stagecraft_core::Document, objs: &[&Object], sel: &[Id]) {
    let Some(angles) = objs.iter().map(|o| stagecraft_core::patch::manual_zoom(doc, o)).collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let Some(first) = angles.first() else { return };
    let lo = angles.iter().map(|z| z.range[0]).fold(0., f64::max);
    let hi = angles.iter().map(|z| z.range[1]).fold(180., f64::min);
    if lo >= hi {
        return;
    }
    let current = common(angles.iter().map(|z| z.beam));
    crate::widgets::prop_label(ui, t("inspector.manual_zoom"));
    // Commit once on release so a drag across eight fixtures is one undo.
    let key = ui.make_persistent_id(("lens_drag", sel));
    let pending = ui.data(|d| d.get_temp::<f64>(key));
    let mut value = pending.or(current).unwrap_or(first.beam).clamp(lo, hi);
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 66.).clamp(55., 115.);
            ui.add(
                egui::Slider::new(&mut value, lo..=hi)
                    .clamping(egui::SliderClamping::Edits)
                    .max_decimals(1)
                    .custom_formatter(|n, _| {
                        if current.is_none() && pending.is_none() {
                            t("inspector.mixed").into()
                        } else {
                            format!("{}°", crate::lengths::fmt_number(n))
                        }
                    })
                    .custom_parser(|v| v.trim().trim_end_matches('°').replace(',', ".").parse().ok()),
            )
        })
        .inner
        .on_hover_text(t("inspector.manual_zoom_hint"));
    crate::widgets::name(&response, egui::Role::Slider, "Inspector Manual zoom");
    if response.dragged() {
        ui.data_mut(|d| d.insert_temp(key, value));
    } else if response.changed() || response.drag_stopped() && pending.is_some() {
        ui.data_mut(|d| d.remove::<f64>(key));
        if current != Some(value) {
            batch(s, sel.iter().map(|id| step("fixture.update", json!({"id":id,"manual_zoom_deg":value}))).collect());
        }
    }
    ui.end_row();
}

fn kind_fields(ui: &mut Ui, s: &mut Studio, ty: &str, objs: &[&Object], sel: &[Id]) {
    let u = crate::lengths::of(s);
    let in_unit = |v: f64| u.field(v);
    let each = |cmd: &str, f: &dyn Fn(Id) -> Value| sel.iter().map(|id| step(cmd, f(*id))).collect::<Vec<_>>();
    match ty {
        "floor" => {
            height_row(ui, s, sel, "inspector.top_height", "floor_top");
            world_note(ui, s, objs);
            let th = common(objs.iter().map(|o| match &o.kind {
                ObjectKind::Floor { thickness, .. } => in_unit(*thickness),
                _ => String::new(),
            }));
            if let Some(v) = len_field(ui, s, "inspector.thickness", "floor_thickness", th)
                && let Some(mm) = mm_or_error(s, &v)
            {
                batch(s, each("floor.update", &|id| json!({ "id": id, "thickness": mm })));
            }
            crate::sketch_ui::link_row(ui, s, sel);
        }
        "wall" => {
            let get = |f: fn(&ObjectKind) -> f64| common(objs.iter().map(|o| in_unit(f(&o.kind))));
            let h = get(|k| if let ObjectKind::Wall { height, .. } = k { *height } else { 0.0 });
            let th = get(|k| if let ObjectKind::Wall { thickness, .. } = k { *thickness } else { 0.0 });
            height_row(ui, s, sel, "inspector.base_height", "wall_base");
            world_note(ui, s, objs);
            if let Some(v) = len_field(ui, s, "inspector.height", "wall_height", h)
                && let Some(mm) = mm_or_error(s, &v)
            {
                batch(s, each("wall.update", &|id| json!({ "id": id, "height": mm })));
            }
            if let Some(v) = len_field(ui, s, "inspector.thickness", "wall_thickness", th)
                && let Some(mm) = mm_or_error(s, &v)
            {
                batch(s, each("wall.update", &|id| json!({ "id": id, "thickness": mm })));
            }
            crate::sketch_ui::link_row(ui, s, sel);
        }
        "truss" => {
            let profile = common(objs.iter().map(|o| match &o.kind {
                ObjectKind::Truss { profile, .. } => profile.clone(),
                _ => String::new(),
            }));
            crate::widgets::prop_label(ui, t("inspector.profile"));
            let shown = profile.clone().unwrap_or_else(|| t("inspector.mixed").to_owned());
            let r = crate::widgets::combo_w(ui.available_width() - 8.0, "inspector_profile")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for p in stagecraft_geom::truss_profiles() {
                        if ui.selectable_label(profile.as_deref() == Some(&p.name), &p.name).clicked() {
                            batch(s, each("truss.update", &|id| json!({ "id": id, "profile": p.name })));
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, format!("Inspector {}", t("inspector.profile")));
            ui.end_row();
            let len = common(objs.iter().map(|o| match &o.kind {
                ObjectKind::Truss { length, .. } => in_unit(*length),
                _ => String::new(),
            }));
            if let Some(v) = len_field(ui, s, "inspector.length", "truss_length", len)
                && let Some(mm) = mm_or_error(s, &v)
            {
                batch(s, each("truss.update", &|id| json!({ "id": id, "length": mm })));
            }
            if let Some(p) = profile.as_deref().and_then(stagecraft_geom::truss_profile) {
                crate::widgets::prop_label(ui, "");
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{} · {} × {} · {} kg/m",
                            p.maker,
                            u.field(p.width),
                            u.field_with_unit(p.height),
                            p.kg_per_m
                        ))
                        .weak(),
                    )
                    .wrap(),
                );
                ui.end_row();
            }
        }
        "fixture" => {
            let get = |f: fn(&ObjectKind) -> String| common(objs.iter().map(|o| f(&o.kind)));
            let fid = get(|k| match k {
                ObjectKind::Fixture { fid, .. } => fid.map(|f| f.to_string()).unwrap_or_default(),
                _ => String::new(),
            });
            let cid = get(|k| match k {
                ObjectKind::Fixture { cid, .. } => cid.clone().unwrap_or_default(),
                _ => String::new(),
            });
            let doc = s.engine.doc().clone();
            let ty = get(|k| match k {
                ObjectKind::Fixture { gdtf, .. } => gdtf.clone().unwrap_or_default(),
                _ => String::new(),
            });
            let mode = common(objs.iter().map(|o| stagecraft_sheet::labels::mode_name(&doc, o)));
            let addr = common(objs.iter().map(|o| stagecraft_core::patch::address_text(o)));
            if let Some(v) = field(ui, "inspector.fid", "fid", fid) {
                let v = v.trim();
                if v.is_empty() {
                    batch(s, each("fixture.update", &|id| json!({ "id": id, "fid": 0 })));
                } else if let Ok(n) = v.parse::<u32>() {
                    // Several fixtures cannot share a FID: number them from here.
                    if sel.len() == 1 {
                        let _ = s.run("fixture.update", json!({ "id": sel[0], "fid": n }));
                    } else {
                        let order = crate::table::plan_order(s.engine.doc(), sel);
                        let _ = s.run("fixture.number", json!({ "ids": order, "start": n }));
                    }
                } else {
                    s.ui.error(tf("status.bad_number", &[("text", &v)]));
                }
            }
            if let Some(v) = field(ui, "inspector.cid", "cid", cid) {
                batch(s, each("fixture.update", &|id| json!({ "id": id, "cid": v })));
            }
            let mut types: Vec<(String, String)> = vec![(String::new(), t("inspector.no_type").to_owned())];
            types.extend(doc.fixture_types.values().map(|ft| (ft.key.clone(), ft.display_name())));
            choice(ui, s, sel, "inspector.fixture_type", "fixture_type", ty.clone(), &types, "fixture.update", "gdtf");
            if let Some(ft) = ty.as_deref().and_then(|k| doc.fixture_types.get(k)) {
                if sel.len() == 1 {
                    ui.label("");
                    if button(ui, t("cmd.ui.fixturecraft_open"), "Inspector Edit in FixtureCraft").clicked() {
                        let _ = s.run("ui.fixturecraft_open", json!({"id":sel[0]}));
                    }
                    ui.end_row();
                }
                let modes: Vec<(String, String)> = ft
                    .modes
                    .iter()
                    .map(|m| (m.name.clone(), format!("{} · {} ch", m.name, m.footprint_text())))
                    .collect();
                choice(ui, s, sel, "inspector.mode", "fixture_mode", mode, &modes, "fixture.update", "mode");
            }
            manual_zoom_row(ui, s, &doc, objs, sel);
            if let Some(v) = field(ui, "inspector.address", "address", addr) {
                match crate::table::address_args(&v) {
                    Ok((first, extra)) => batch(
                        s,
                        each("fixture.update", &|id| json!({ "id": id, "address": first, "extra_addresses": extra })),
                    ),
                    Err(e) => s.ui.error(e),
                }
            }
            if sel.len() == 1 {
                let o = &doc.objects[&sel[0]];
                let fp = stagecraft_sheet::labels::footprint_text(&doc, o);
                if !fp.is_empty() {
                    crate::widgets::prop_label(ui, t("col.footprint"));
                    ui.label(fp);
                    ui.end_row();
                }
                if let Some(p) = stagecraft_core::patch::conflicts(&doc).remove(&sel[0]) {
                    crate::widgets::prop_label(ui, "");
                    ui.label(RichText::new(crate::table::problem_text(&doc, &p)).color(crate::theme::of(ui).warning));
                    ui.end_row();
                }
            }
            crate::widgets::prop_label(ui, t("inspector.weight"));
            let mass = common(objs.iter().map(|o| stagecraft_core::load::own_weight(o)));
            if let Some(v) = edit_field_hint(
                ui,
                egui::Id::unique(("fixture_weight", sel)),
                &mass.flatten().map(fmt_number).unwrap_or_default(),
                ui.available_width(),
                "Inspector Weight",
                if mass.is_some() { t("rig.unknown") } else { t("inspector.mixed") },
            ) {
                if v.trim().is_empty() {
                    let _ = s.run("load.set_weight", json!({"ids":sel}));
                } else if let Some(kg) = number_or_error(s, &v) {
                    let _ = s.run("load.set_weight", json!({"ids":sel,"weight_kg":kg}));
                }
            }
            ui.end_row();
            // Connected load: what counts (the fixture's own or its type's); typing a
            // value sets the fixture's own.
            let power_doc = doc.clone();
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.power",
                "fixture_power",
                |o| match stagecraft_core::power::of(&power_doc, o) {
                    stagecraft_core::power::Power::Watts(w) => Some(w),
                    _ => Some(0.0),
                },
                "fixture.update",
                "power_w",
            );
            let battery: Vec<bool> = objs
                .iter()
                .map(|o| stagecraft_core::power::of(&doc, o) == stagecraft_core::power::Power::Battery)
                .collect();
            let current = battery.first().copied().filter(|b| battery.iter().all(|x| x == b));
            flag(ui, s, sel, "inspector.battery", current, "fixture.update", "battery");
        }
        _ => crate::inspector::stage_fields(ui, s, ty, objs, sel),
    }
}

/// Arguments of [`num`] fields that are not lengths.
const NOT_LENGTHS: [&str; 9] =
    ["number", "fullness", "max_load", "kg_per_m", "weight_kg", "capacity_kg", "count", "steps", "power_w"];

/// A number field over the selection: shown when all agree, applied to all.
#[allow(clippy::too_many_arguments)]
fn num(
    ui: &mut Ui,
    s: &mut Studio,
    objs: &[&Object],
    sel: &[Id],
    key: &str,
    salt: &str,
    get: impl Fn(&Object) -> Option<f64>,
    cmd: &str,
    arg: &str,
) {
    // Lengths in the project unit; counts, factors and kg as plain numbers.
    let length = !NOT_LENGTHS.contains(&arg);
    let u = crate::lengths::of(s);
    let shown = |v: f64| if length { u.field(v) } else { fmt_number(v) };
    let cur = common(objs.iter().map(|o| get(o).map(shown).unwrap_or_default()));
    let edited = if length { len_field(ui, s, key, salt, cur) } else { field(ui, key, salt, cur) };
    if let Some(v) = edited
        && let Some(x) = if length { mm_or_error(s, &v) } else { number_or_error(s, &v) }
    {
        // Whole numbers go as integers so counts (batten numbers) parse too.
        let x = if x.fract() == 0.0 && x.abs() < 1e15 { json!(x as i64) } else { json!(x) };
        batch(s, sel.iter().map(|id| step(cmd, json!({ "id": id, arg: x }))).collect());
    }
}

/// A choice among fixed values (the JSON value and its label).
#[allow(clippy::too_many_arguments)]
fn choice(
    ui: &mut Ui,
    s: &mut Studio,
    sel: &[Id],
    key: &str,
    salt: &str,
    current: Option<String>,
    options: &[(String, String)],
    cmd: &str,
    arg: &str,
) {
    crate::widgets::prop_label(ui, t(key));
    let shown = current
        .as_ref()
        .and_then(|c| options.iter().find(|(v, _)| v == c).map(|o| o.1.clone()))
        .unwrap_or_else(|| t("inspector.mixed").to_owned());
    let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("inspector_choice", salt))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (v, label) in options {
                if ui.selectable_label(current.as_deref() == Some(v), label).clicked() {
                    let steps = sel.iter().map(|id| step(cmd, json!({ "id": id, arg: v }))).collect();
                    if cmd == "fixture.update"
                        && matches!(arg, "gdtf" | "mode")
                        && s.engine.doc().variants.groups.values().any(|g| sel.iter().any(|id| g.members.contains(id)))
                    {
                        s.ui.library.designs.replace = steps;
                    } else {
                        batch(s, steps);
                    }
                }
            }
        });
    widgets::name(&r.response, egui::Role::ComboBox, format!("Inspector {}", t(key)));
    ui.end_row();
}

fn flag(ui: &mut Ui, s: &mut Studio, sel: &[Id], key: &str, current: Option<bool>, cmd: &str, arg: &str) {
    crate::widgets::prop_label(ui, t(key));
    let mut on = current.unwrap_or(false);
    let r = ui.checkbox(&mut on, "");
    widgets::name(&r, egui::Role::CheckBox, format!("Inspector {}", t(key)));
    if r.changed() {
        batch(s, sel.iter().map(|id| step(cmd, json!({ "id": id, arg: on }))).collect());
    }
    ui.end_row();
}

fn colour(ui: &mut Ui, s: &mut Studio, sel: &[Id], current: Option<String>, cmd: &str) {
    crate::widgets::prop_label(ui, t("inspector.colour"));
    let mut rgb = current.as_deref().and_then(stagecraft_core::model::parse_color).unwrap_or([128, 128, 128]);
    let r = ui.color_edit_button_srgb(&mut rgb);
    widgets::name(&r, egui::Role::ColorWell, "Inspector colour");
    if r.changed() {
        let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        batch(s, sel.iter().map(|id| step(cmd, json!({ "id": id, "color": hex }))).collect());
    }
    ui.end_row();
}

fn opts(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(v, k)| ((*v).to_owned(), t(k).to_owned())).collect()
}

/// The value of a kind's enum field as its JSON string.
fn json_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Fields of the block-4 stage objects.
pub(crate) fn stage_fields(ui: &mut Ui, s: &mut Studio, ty: &str, objs: &[&Object], sel: &[Id]) {
    macro_rules! f {
        ($kind:pat => $v:expr) => {
            |o: &Object| match &o.kind {
                $kind => Some($v),
                _ => None,
            }
        };
    }
    let all_str = |f: &dyn Fn(&Object) -> Option<String>| common(objs.iter().map(|o| f(o).unwrap_or_default()));
    let all_bool = |f: &dyn Fn(&Object) -> Option<bool>| common(objs.iter().map(|o| f(o).unwrap_or(false)));
    match ty {
        "proscenium" => {
            let c = "proscenium.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.width",
                "pr_w",
                f!(ObjectKind::Proscenium { width, .. } => *width),
                c,
                "width",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "pr_h",
                f!(ObjectKind::Proscenium { height, .. } => *height),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.depth",
                "pr_d",
                f!(ObjectKind::Proscenium { depth, .. } => *depth),
                c,
                "depth",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.frame",
                "pr_f",
                f!(ObjectKind::Proscenium { frame, .. } => *frame),
                c,
                "frame",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.chamfer",
                "pr_c",
                f!(ObjectKind::Proscenium { chamfer, .. } => *chamfer),
                c,
                "chamfer",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.outer_chamfer",
                "pr_oc",
                f!(ObjectKind::Proscenium { outer_chamfer, .. } => *outer_chamfer),
                c,
                "outer_chamfer",
            );
            let show = all_bool(&f!(ObjectKind::Proscenium { show_iron, .. } => *show_iron));
            flag(ui, s, sel, "inspector.show_iron", show, c, "show_iron");
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.iron",
                "pr_i",
                f!(ObjectKind::Proscenium { iron, .. } => *iron),
                c,
                "iron",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.keep_clear",
                "pr_kc",
                f!(ObjectKind::Proscenium { keep_clear, .. } => *keep_clear),
                c,
                "keep_clear",
            );
        }
        "curtain" => {
            let c = "curtain.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.width",
                "cu_w",
                f!(ObjectKind::Curtain { width, .. } => *width),
                c,
                "width",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "cu_h",
                f!(ObjectKind::Curtain { height, .. } => *height),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.fullness",
                "cu_f",
                f!(ObjectKind::Curtain { fullness, .. } => *fullness),
                c,
                "fullness",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.opening",
                "cu_o",
                f!(ObjectKind::Curtain { opening, .. } => *opening),
                c,
                "opening",
            );
            let g = all_str(&f!(ObjectKind::Curtain { gather, .. } => json_str(gather)));
            let gathers = opts(&[("tab", "gather.tab"), ("italian", "gather.italian")]);
            choice(ui, s, sel, "inspector.gather", "cu_g", g, &gathers, c, "gather");
            let split = all_bool(&f!(ObjectKind::Curtain { split, .. } => *split));
            flag(ui, s, sel, "inspector.split", split, c, "split");
            colour(ui, s, sel, all_str(&f!(ObjectKind::Curtain { color, .. } => color.clone())), c);
        }
        "masking" => {
            let c = "masking.update";
            let r = all_str(&f!(ObjectKind::Masking { role, .. } => json_str(role)));
            let roles = opts(&[("leg", "masking.leg"), ("border", "masking.border")]);
            choice(ui, s, sel, "inspector.role", "ma_r", r, &roles, c, "role");
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.width",
                "ma_w",
                f!(ObjectKind::Masking { width, .. } => *width),
                c,
                "width",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "ma_h",
                f!(ObjectKind::Masking { height, .. } => *height),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.fullness",
                "ma_f",
                f!(ObjectKind::Masking { fullness, .. } => *fullness),
                c,
                "fullness",
            );
            colour(ui, s, sel, all_str(&f!(ObjectKind::Masking { color, .. } => color.clone())), c);
        }
        "batten" => {
            let c = "batten.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.number",
                "ba_n",
                f!(ObjectKind::Batten { number, .. } => f64::from(*number)),
                c,
                "number",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.position_y",
                "ba_y",
                |o| matches!(o.kind, ObjectKind::Batten { .. }).then_some(o.placement.position[1]),
                c,
                "y",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.trim",
                "ba_t",
                |o| matches!(o.kind, ObjectKind::Batten { .. }).then_some(o.placement.position[2]),
                c,
                "trim",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.length",
                "ba_l",
                f!(ObjectKind::Batten { length, .. } => *length),
                c,
                "length",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.max_load",
                "ba_m",
                f!(ObjectKind::Batten { max_load, .. } => *max_load),
                c,
                "max_load",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.kg_per_m",
                "ba_k",
                f!(ObjectKind::Batten { kg_per_m, .. } => *kg_per_m),
                c,
                "kg_per_m",
            );
        }
        "seat_row" => {
            let c = "seating.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.seats",
                "sr_n",
                f!(ObjectKind::SeatRow { count, .. } => *count as f64),
                c,
                "count",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.seat_width",
                "sr_w",
                f!(ObjectKind::SeatRow { seat_width, .. } => *seat_width),
                c,
                "seat_width",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.depth",
                "sr_d",
                f!(ObjectKind::SeatRow { depth, .. } => *depth),
                c,
                "depth",
            );
        }
        "platform" => {
            let c = "platform.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.width",
                "pl_w",
                f!(ObjectKind::Platform { width, .. } => *width),
                c,
                "width",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.depth",
                "pl_d",
                f!(ObjectKind::Platform { depth, .. } => *depth),
                c,
                "depth",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "pl_h",
                f!(ObjectKind::Platform { height, .. } => *height),
                c,
                "height",
            );
            let u = all_str(&f!(ObjectKind::Platform { under, .. } => json_str(under)));
            let unders = opts(&[("legs", "under.legs"), ("scissor", "under.scissor"), ("none", "under.none")]);
            choice(ui, s, sel, "inspector.under", "pl_u", u, &unders, c, "under");
            let sys = all_str(&f!(ObjectKind::Platform { system, .. } => system.clone().unwrap_or_default()));
            let mut systems = vec![(String::new(), t("option.none").to_owned())];
            systems.extend(stagecraft_geom::platform_systems().into_iter().map(|p| (p.name.clone(), p.name)));
            choice(ui, s, sel, "inspector.system", "pl_s", sys, &systems, c, "system");
        }
        "support" => {
            let c = "support.update";
            let st = all_str(&f!(ObjectKind::Support { style, .. } => json_str(style)));
            let styles = opts(&[
                ("base_plate", "support.base_plate"),
                ("stand", "support.stand"),
                ("ground_support", "support.ground_support"),
            ]);
            choice(ui, s, sel, "inspector.style", "su_s", st, &styles, c, "style");
            num(ui, s, objs, sel, "inspector.size", "su_z", f!(ObjectKind::Support { size, .. } => *size), c, "size");
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "su_h",
                f!(ObjectKind::Support { height, .. } => *height),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.weight",
                "su_w",
                f!(ObjectKind::Support { weight_kg, .. } => *weight_kg),
                c,
                "weight_kg",
            );
        }
        "hoist" => {
            let c = "hoist.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.capacity",
                "ho_c",
                f!(ObjectKind::Hoist { capacity_kg, .. } => *capacity_kg),
                c,
                "capacity_kg",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.weight",
                "ho_w",
                f!(ObjectKind::Hoist { weight_kg, .. } => *weight_kg),
                c,
                "weight_kg",
            );
            crate::widgets::prop_label(ui, t("inspector.sling"));
            ui.horizontal(|ui| {
                let on = objs.iter().any(|o| matches!(o.kind, ObjectKind::Hoist { sling: Some(_), .. }));
                let fit = if on { "inspector.sling_refit" } else { "inspector.sling_fit" };
                if button(ui, t(fit), "Inspector Sling").on_hover_text(t("inspector.sling_hint")).clicked() {
                    let _ = s.run("hoist.sling", json!({ "ids": sel }));
                }
                if on && button(ui, t("inspector.sling_remove"), "Inspector Remove sling").clicked() {
                    let _ = s.run("hoist.sling", json!({ "ids": sel, "remove": true }));
                }
            });
            ui.end_row();
        }
        "beam" => {
            let c = "beam.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.length",
                "be_l",
                f!(ObjectKind::Beam { length, .. } => *length),
                c,
                "length",
            );
            num(ui, s, objs, sel, "inspector.width", "be_w", f!(ObjectKind::Beam { width, .. } => *width), c, "width");
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "be_h",
                f!(ObjectKind::Beam { height, .. } => *height),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.max_load",
                "be_m",
                f!(ObjectKind::Beam { max_load, .. } => max_load.unwrap_or(0.0)),
                c,
                "max_load",
            );
        }
        "stair" => {
            let c = "stair.update";
            num(ui, s, objs, sel, "inspector.width", "st_w", f!(ObjectKind::Stair { width, .. } => *width), c, "width");
            num(ui, s, objs, sel, "inspector.rise", "st_r", f!(ObjectKind::Stair { rise, .. } => *rise), c, "rise");
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.steps",
                "st_n",
                f!(ObjectKind::Stair { steps, .. } => f64::from(*steps)),
                c,
                "steps",
            );
            num(ui, s, objs, sel, "inspector.going", "st_g", f!(ObjectKind::Stair { going, .. } => *going), c, "going");
            let left = all_bool(&f!(ObjectKind::Stair { rail_left, .. } => *rail_left));
            flag(ui, s, sel, "inspector.rail_left", left, c, "rail_left");
            let right = all_bool(&f!(ObjectKind::Stair { rail_right, .. } => *rail_right));
            flag(ui, s, sel, "inspector.rail_right", right, c, "rail_right");
            let solid = all_bool(&f!(ObjectKind::Stair { solid, .. } => *solid));
            flag(ui, s, sel, "inspector.solid", solid, c, "solid");
        }
        "railing" => {
            let c = "railing.update";
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.height",
                "ra_h",
                f!(ObjectKind::Railing { height, .. } => *height),
                c,
                "height",
            );
            let infill = common(objs.iter().map(|o| match &o.kind {
                ObjectKind::Railing { infill, .. } => json_str(infill),
                _ => String::new(),
            }));
            let options: Vec<(String, String)> =
                ["balusters", "bars", "none"].map(|k| (k.to_owned(), t(&format!("infill.{k}")).to_owned())).to_vec();
            choice(ui, s, sel, "inspector.infill", "ra_i", infill, &options, c, "infill");
        }
        "ceiling" => {
            let c = "ceiling.update";
            // The pitch: angle and the plan direction it rises in, around its pivot.
            for (key, salt, angle) in [("inspector.pitch", "ce_a", true), ("inspector.rises_to", "ce_d", false)] {
                let get = |o: &Object| match &o.kind {
                    ObjectKind::Ceiling { slope: Some(p), .. } => {
                        if angle {
                            p.angle
                        } else {
                            p.direction
                        }
                    }
                    _ => 0.0,
                };
                let shown = common(objs.iter().map(|o| fmt_number(get(o))));
                if let Some(v) = field(ui, key, salt, shown)
                    && let Some(x) = number_or_error(s, v.trim().trim_end_matches('°'))
                {
                    let steps = objs.iter().filter_map(|o| {
                        let ObjectKind::Ceiling { slope, .. } = &o.kind else { return None };
                        let mut p = json!({
                            "angle": slope.map_or(0.0, |p| p.angle),
                            "direction": slope.map_or(90.0, |p| p.direction),
                            "pivot": slope.map(|p| p.pivot),
                        });
                        p[if angle { "angle" } else { "direction" }] = json!(x);
                        Some(step(c, json!({ "id": o.id, "slope": p })))
                    });
                    batch(s, steps.collect());
                }
            }
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.underside",
                "ce_h",
                |o| matches!(o.kind, ObjectKind::Ceiling { .. }).then_some(o.placement.position[2]),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.thickness",
                "ce_t",
                f!(ObjectKind::Ceiling { thickness, .. } => *thickness),
                c,
                "thickness",
            );
            let show = all_bool(&f!(ObjectKind::Ceiling { show_in_plan, .. } => *show_in_plan));
            flag(ui, s, sel, "inspector.show_in_plan", show, c, "show_in_plan");
        }
        "underlay" => {
            let c = "underlay.update";
            let op = common(objs.iter().map(|o| match &o.kind {
                ObjectKind::Underlay { opacity, .. } => format!("{:.0}", opacity * 100.0),
                _ => String::new(),
            }));
            if let Some(v) = field(ui, "inspector.opacity", "ul_op", op) {
                match v.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>() {
                    Ok(x) if (0.0..=100.0).contains(&x) => {
                        batch(s, sel.iter().map(|id| step(c, json!({ "id": id, "opacity": x / 100.0 }))).collect())
                    }
                    _ => s.ui.error(tf("status.bad_number", &[("text", &v)])),
                }
            }
            let locked = all_bool(&f!(ObjectKind::Underlay { locked, .. } => *locked));
            flag(ui, s, sel, "inspector.locked", locked, c, "locked");
            let visible = common(objs.iter().map(|o| !o.style.hidden));
            flag(ui, s, sel, "inspector.visible", visible, c, "visible");
            if let [o] = objs
                && let ObjectKind::Underlay { format, extent: [lo, hi], scale, .. } = &o.kind
            {
                let u = crate::lengths::of(s);
                let size =
                    format!("{} × {}", u.field((hi[0] - lo[0]) * scale), u.field_with_unit((hi[1] - lo[1]) * scale));
                crate::widgets::prop_label(ui, t("inspector.size"));
                ui.label(RichText::new(format!("{} · {size}", json_str(format))).weak());
                ui.end_row();
            }
            crate::widgets::prop_label(ui, "");
            let unlocked = all_bool(&f!(ObjectKind::Underlay { locked, .. } => *locked)) != Some(true);
            if ui.add_enabled(unlocked, egui::Button::new(t("inspector.calibrate"))).clicked() {
                s.ui.set_tool(crate::state::Tool::Calibrate);
            }
            ui.end_row();
        }
        "note" => {
            let c = "note.update";
            let text = all_str(&f!(ObjectKind::Note { text, .. } => text.replace('\n', " / ")));
            if let Some(v) = field(ui, "inspector.text", "note_text", text) {
                let v = v.replace(" / ", "\n");
                batch(s, sel.iter().map(|id| step(c, json!({ "id": id, "text": v }))).collect());
            }
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.text_height",
                "note_h",
                f!(ObjectKind::Note { height, .. } => *height),
                c,
                "height",
            );
            num(
                ui,
                s,
                objs,
                sel,
                "inspector.wrap_width",
                "note_w",
                f!(ObjectKind::Note { width, .. } => *width),
                c,
                "width",
            );
            let frame = all_bool(&f!(ObjectKind::Note { frame, .. } => *frame));
            flag(ui, s, sel, "inspector.frame", frame, c, "frame");
        }
        "truss_node" | "truss_run" | "wing_set" => {
            if let [o] = objs {
                let info = match &o.kind {
                    ObjectKind::TrussNode { profile, arms, down, up } => {
                        let n = arms.len() + usize::from(*down) + usize::from(*up);
                        tf("inspector.node_info", &[("profile", profile), ("n", &n)])
                    }
                    ObjectKind::TrussRun { profile } => {
                        tf("inspector.run_info", &[("profile", profile), ("n", &s.engine.doc().children(o.id).len())])
                    }
                    _ => tf("inspector.set_info", &[("n", &s.engine.doc().children(o.id).len())]),
                };
                crate::widgets::prop_label(ui, "");
                ui.add(egui::Label::new(RichText::new(info).weak()).wrap());
                ui.end_row();
                if o.kind.is_group() {
                    crate::widgets::prop_label(ui, "");
                    if button(ui, t("inspector.select_members"), "Select members").clicked() {
                        let kids = s.engine.doc().children(o.id);
                        let _ = s.run("selection.set", json!({ "ids": kids }));
                    }
                    ui.end_row();
                }
            }
        }
        _ => {}
    }
}

/// Own weight, what hangs on it, and the limit, for one selected object.
fn load_section(ui: &mut Ui, doc: &stagecraft_core::Document, o: &Object) {
    let relevant = matches!(
        o.kind,
        ObjectKind::Truss { .. }
            | ObjectKind::TrussRun { .. }
            | ObjectKind::TrussNode { .. }
            | ObjectKind::Batten { .. }
            | ObjectKind::Beam { .. }
            | ObjectKind::Hoist { .. }
            | ObjectKind::Support { .. }
    ) || stagecraft_core::array::spec(o).is_some()
        || !doc.children(o.id).is_empty();
    if !relevant {
        return;
    }
    let rep = stagecraft_core::load::report(doc, &[o.id]);
    let row =
        rep.trusses.iter().chain(&rep.runs).chain(&rep.battens).chain(&rep.beams).chain(&rep.hoists).next().cloned();
    let (own, attached, total, unknown, limit, used, over) = match row {
        Some(r) => (r.own_kg, r.attached_kg, r.total_kg, r.unknown_weights, r.limit_kg, r.utilisation_pct, r.over),
        None => {
            let l = stagecraft_core::load::load_of(doc, o.id);
            (l.own_kg, l.attached_kg, l.total_kg(), l.unknown, None, None, false)
        }
    };
    crate::widgets::section(ui, t("inspector.load"));
    let kg = |v: f64| format!("{v:.1} kg");
    egui::Grid::new("inspector_load").num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
        crate::widgets::prop_label(ui, t("rig.source"));
        ui.label(stagecraft_core::load::source(o));
        ui.end_row();
        crate::widgets::prop_label(ui, t("load.own"));
        ui.label(if stagecraft_core::load::own_weight(o).is_none() { format!("{} + ?", kg(own)) } else { kg(own) });
        ui.end_row();
        crate::widgets::prop_label(ui, t("load.attached"));
        let text = RichText::new(kg(attached));
        ui.label(if over { text.color(ui.visuals().error_fg_color).strong() } else { text });
        ui.end_row();
        crate::widgets::prop_label(ui, t("load.total"));
        ui.label(RichText::new(if unknown > 0 { format!("{} + ?", kg(total)) } else { kg(total) }).strong());
        ui.end_row();
        if let Some(m) = limit {
            crate::widgets::prop_label(ui, t("load.limit"));
            ui.label(kg(m));
            ui.end_row();
        }
        if let Some(pct) = used {
            crate::widgets::prop_label(ui, t("load.used"));
            let text = RichText::new(format!("{pct:.0} %")).strong();
            ui.label(if over { text.color(ui.visuals().error_fg_color) } else { text });
            ui.end_row();
        }
    });
    lift_section(ui, &rep.lifts, o.id);
    if over {
        ui.label(RichText::new(t("load.over")).color(ui.visuals().error_fg_color));
    }
    if unknown > 0 {
        ui.label(RichText::new(tf("load.unknown", &[("n", &unknown)])).color(ui.visuals().warn_fg_color));
    }
}

/// Which hoists hold a truss and with how much, or what a hoist holds.
fn lift_section(ui: &mut Ui, lifts: &[stagecraft_core::lift::Lift], id: Id) {
    use stagecraft_core::lift::{Method, Status};
    for l in lifts {
        ui.add_space(4.0);
        let body = l.body == id;
        ui.label(
            RichText::new(if body { t("load.held_by").to_owned() } else { tf("load.holds", &[("name", &l.name)]) })
                .strong(),
        );
        egui::Grid::new(("lift", l.body)).num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
            for s in &l.shares {
                let bold =
                    |text: String| if s.hoist == id { RichText::new(text).strong() } else { RichText::new(text) };
                ui.label(bold(s.name.clone()));
                ui.label(bold(if s.slack { t("load.slack").to_owned() } else { format!("{:.1} kg", s.kg) }));
                ui.end_row();
            }
        });
        let warn = match l.status {
            Status::Ok => None,
            Status::Tips => Some("load.tips"),
            Status::Unsolved => Some("load.unsolved"),
        };
        if let Some(key) = warn {
            ui.label(RichText::new(t(key)).color(ui.visuals().warn_fg_color));
        }
        ui.weak(t(match l.method {
            Method::Single | Method::Lever => "load.static",
            Method::Continuous | Method::Rigid => "load.static_level",
        }));
    }
}

fn mm_or_error(s: &mut Studio, v: &str) -> Option<f64> {
    crate::lengths::parse_or_error(s, v)
}

fn number_or_error(s: &mut Studio, v: &str) -> Option<f64> {
    let r = parse_number(v);
    if r.is_none() {
        s.ui.error(tf("status.bad_number", &[("text", &v)]));
    }
    r
}

fn tags_field(ui: &mut Ui, s: &mut Studio, doc: &stagecraft_core::Document, objs: &[&Object], sel: &[Id]) {
    let mut all: Vec<Id> = objs.iter().flat_map(|o| o.tags.iter().copied()).collect();
    all.sort();
    all.dedup();
    let current: Vec<(Id, bool)> = all.iter().map(|t| (*t, objs.iter().all(|o| o.tags.contains(t)))).collect();
    let sel = sel.to_vec();
    crate::widgets::tag_editor(ui, s, doc, &current, "", move |s, tag, add| {
        let cmd = if add { "object.tag" } else { "object.untag" };
        let _ = s.run(cmd, json!({ "ids": sel, "tags": [tag] }));
    });
}

/// With nothing selected: what the document is, and the way to its settings.
fn document_fields(ui: &mut Ui, s: &mut Studio) {
    crate::widgets::section(ui, t("inspector.document"));
    let meta = s.engine.doc().meta.clone();
    let u = crate::lengths::of(s);
    let project = if meta.project.is_empty() { t("settings.untitled").to_owned() } else { meta.project.clone() };
    ui.label(RichText::new(project).strong());
    let units =
        tf("settings.summary", &[("unit", &t(&format!("unit.{}", u.unit.code()))), ("example", &u.with_unit(6155.0))]);
    ui.label(RichText::new(units).weak());
    ui.add_space(4.0);
    if button(ui, t("settings.open"), "Project Settings").clicked() {
        s.ui.project_settings = true;
    }
}
