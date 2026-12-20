//! Translate pointer gestures into the same undoable commands as the plan.
//! Preview against a temporary engine so a drag produces a single history entry.
use super::{
    Camera3d,
    camera::Ray,
    gizmo::{self, Handles, LABELS},
};
use crate::{app::Studio, designs::Pending, library_drag::Item, state::Tool};
use egui::{Key, PointerButton, Response, Ui};
use glam::DVec3;
use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, ObjectKind, geom, props};

pub(super) struct Move {
    ids: Vec<Id>,
    anchor: DVec3,
    start: egui::Pos2,
    vertical: bool,
    handle: Option<(Handles, usize)>,
    pub(super) readout: Option<String>,
    tool: Tool,
    cancelled: bool,
}

fn intersect(ray: Ray, point: DVec3, normal: DVec3) -> Option<DVec3> {
    let divisor = ray.dir.dot(normal);
    if divisor.abs() < 0.015 {
        return None;
    }
    let distance = (point - ray.origin).dot(normal) / divisor;
    (distance >= 0. && distance.is_finite()).then(|| ray.origin + distance * ray.dir)
}

fn plane(cam: &Camera3d) -> DVec3 {
    // In a straight elevation the horizontal plane is edge-on.
    if cam.back().z.abs() < 0.1 { cam.back().with_z(0.).normalize() } else { DVec3::Z }
}

fn snap(p: DVec3, grid: Option<f64>) -> DVec3 {
    if let Some(g) = grid.filter(|g| *g > 0.) { (p / g).round() * g } else { p }
}

impl Move {
    pub(super) fn handle(&self) -> Option<(Handles, usize)> {
        self.handle
    }
    fn command(&mut self, cam: &Camera3d, pos: egui::Pos2, grid: Option<f64>) -> Option<Command> {
        self.readout = None;
        if let Some((h, i)) = self.handle {
            if h.rotate {
                let angle = h.angle(i, self.start, pos);
                self.readout = Some(format!("{}  {angle:.1}°", LABELS[i]));
                return (angle.abs() > 0.001).then(|| {
                    (
                        "object.rotate",
                        json!({"ids":self.ids,"axis":LABELS[i].to_lowercase(),"angle":angle,"pivot":h.pivot.to_array()}),
                    )
                });
            }
            let pixels = (pos - self.start).dot(h.direction(i));
            let scale = cam.points_per_mm_at(h.pivot);
            let projected = h.basis[i].length();
            let mm = pixels as f64 / (scale * if projected < 0.12 { 1. } else { projected as f64 });
            let along = snap(DVec3::X * mm, grid).x;
            let delta = h.axes[i] * along;
            self.readout = Some(format!("{}  {:+.1} mm", LABELS[i], along));
            return (delta.length() > 0.001).then(|| ("object.move", json!({"ids":self.ids,"delta":delta.to_array()})));
        }
        let delta = self.delta(cam, pos, grid)?;
        (delta.length() > 0.001).then(|| ("object.move", json!({"ids":self.ids,"delta":delta.to_array()})))
    }
    fn delta(&self, cam: &Camera3d, pos: egui::Pos2, grid: Option<f64>) -> Option<DVec3> {
        if self.vertical {
            let height = (self.start.y - pos.y) as f64 / cam.points_per_mm_at(self.anchor);
            return Some(snap(DVec3::Z * height, grid));
        }
        let normal = plane(cam);
        let hit = intersect(cam.ray(pos), self.anchor, normal)?;
        let d = hit - self.anchor;
        // Never introduce depth drift when rounding in an elevation.
        let rounded = snap(d, grid);
        Some(rounded - normal * rounded.dot(normal))
    }
}

type Command = (&'static str, Value);

fn placement(s: &Studio, item: &Item, pos: egui::Pos2) -> Option<Command> {
    let v = &s.ui.view3d;
    let cam = &v.camera;
    let ray = cam.ray(pos);
    let doc = s.engine.doc();
    let hit = v.scene.hit(&ray, &v.section.planes());
    let layer =
        s.ui.active_layer
            .filter(|id| doc.layers.contains_key(id))
            .or_else(|| doc.layers_sorted().first().map(|l| l.id))?;
    let z = doc.layers[&layer].elevation;
    let normal = plane(cam);
    let mut surface = None;
    if let Some((id, p)) = hit {
        let o = &doc.objects[&id];
        let local = geom::world(doc, id)?.inverse().transform_point3(p);
        if let Item::Array(model) = item
            && crate::rigging::host(o)
        {
            return Some(("array.create", json!({"model":model,"parent":id,"along":local.x})));
        }
        if let Item::Prop(key) = item
            && let Some((preset, _)) = props::spec(o)
            && ((key.starts_with("top") && matches!(preset.key, "tripod" | "pole" | "crank"))
                || (*key == "pole" && preset.key == "sub"))
        {
            return Some(("prop.create", json!({"preset":key,"parent":id,"inherit_variant":true})));
        }
        if let Item::Fixture(key) = item {
            let mount = match o.kind {
                ObjectKind::Truss { length, .. } => Some((
                    [local.x.clamp(0., length), 0., -stagecraft_geom::kinds::truss::profile_of(o).height / 2.],
                    0.,
                )),
                ObjectKind::Batten { .. } => Some(([local.x, 0., -crate::tools::PIPE_HANG], 0.)),
                ObjectKind::Support { .. } => Some(([0., 0., stagecraft_geom::kinds::stage::support_top(o)], 180.)),
                _ => props::spec(o).and_then(|(p, [w, _, h])| match p.key {
                    "tbar" => Some(([local.x.clamp(-w / 2., w / 2.), 0., h - 19.], 0.)),
                    "crank" => Some(([0., 0., h], 180.)),
                    _ => None,
                }),
            };
            if let Some((point, angle)) = mount {
                return Some(fixture(s, key, json!({"parent":id,"position":point,"rotation":[angle,0.,0.]})));
            }
        }
        if let ObjectKind::Platform { height, .. } = o.kind {
            let top = local.with_z(height);
            match item {
                Item::Prop(key) => {
                    return Some((
                        "prop.create",
                        json!({"preset":key,"parent":id,"position":top.to_array(),"inherit_variant":true}),
                    ));
                }
                Item::Fixture(key) => {
                    return Some(fixture(
                        s,
                        key,
                        json!({"parent":id,"position":top.to_array(),"rotation":[180.,0.,0.]}),
                    ));
                }
                _ => surface = Some(geom::world(doc, id)?.transform_point3(top)),
            }
        } else if matches!(o.kind, ObjectKind::Floor { .. }) {
            surface = Some(p);
        }
    }
    let mut world = match surface {
        Some(p) => p,
        None => intersect(ray, cam.target.with_z(z), normal)?,
    };
    let rounded = snap(world, s.ui.snap.grid);
    world.x = rounded.x;
    world.y = rounded.y;
    if normal != DVec3::Z && surface.is_none() {
        world.z = rounded.z;
    }
    let [x, y, h] = (world - DVec3::Z * z).to_array();
    Some(match item {
        Item::Prop(key) => {
            ("prop.create", json!({"preset":key,"layer":layer,"position":[x,y,h],"inherit_variant":true}))
        }
        Item::Array(model) => ("array.create", json!({"model":model,"position":[x,y,h],"layer":layer})),
        Item::Assembly(name) => ("assembly.place", json!({"name":name,"at":world.to_array(),"layer":layer})),
        Item::Fixture(key) => fixture(s, key, json!({"layer":layer,"position":[x,y,h],"rotation":[180.,0.,0.]})),
        Item::Truss(profile) => {
            let height = h + stagecraft_geom::truss_profile_or_fallback(profile).height / 2.;
            (
                "truss.create",
                json!({"profile":profile,"layer":layer,"start":[x-1000.,y,height],"end":[x+1000.,y,height]}),
            )
        }
    })
}

fn fixture(s: &Studio, key: &str, mut args: Value) -> Command {
    args["gdtf"] = json!(key);
    args["inherit_variant"] = json!(true);
    let opt = &s.ui.options;
    if opt.fixture_type == key
        && s.engine.doc().fixture_types.get(key).is_some_and(|t| t.mode(&opt.fixture_mode).is_some())
    {
        args["mode"] = json!(opt.fixture_mode);
    }
    ("fixture.create", args)
}

fn execute(s: &mut Studio, (cmd, args): Command, commit: bool) -> Option<Engine> {
    let ids = |v: &Value| v.get("ids").cloned().or_else(|| v.get("id").map(|id| json!([id])));
    if commit {
        if let Ok(v) = s.run(cmd, args) {
            if let Some(ids) = ids(&v) {
                let _ = s.run("selection.set", json!({"ids":ids}));
            }
            s.ui.view3d.follow = false;
            s.ui.table.focused = false;
        }
        None
    } else {
        let mut preview = Engine::with_document(s.engine.doc().clone());
        let v = preview.execute(cmd, args).ok()?;
        let ids = ids(&v).unwrap_or_else(|| json!(s.engine.selection()));
        preview.execute("selection.set", json!({"ids":ids})).ok()?;
        Some(preview)
    }
}

pub(super) fn interact(ui: &Ui, resp: &Response, s: &mut Studio) -> (bool, Option<Engine>) {
    let (pos, start, shift, alt, cancel) = ui.input(|i| {
        (
            i.pointer.latest_pos(),
            i.pointer.press_origin(),
            i.modifiers.shift || i.key_down(Key::Space),
            i.modifiers.alt,
            i.key_pressed(Key::Escape),
        )
    });
    let primary = PointerButton::Primary;
    if cancel || resp.secondary_clicked() {
        s.ui.library.designs.pending = None;
    }
    if let Some(item) = resp.dnd_hover_payload::<Item>()
        && let Some(pos) = pos
    {
        let commit = resp.dnd_release_payload::<Item>().is_some();
        let preview = placement(s, &item, pos).and_then(|cmd| {
            if commit {
                s.ui.set_tool(Tool::Select);
            }
            execute(s, cmd, commit)
        });
        return (true, preview);
    }
    if resp.clicked_by(primary)
        && let Some(pos) = pos
    {
        let item = match &s.ui.library.designs.pending {
            Some(Pending::Array(k)) => Some(Item::Array(k)),
            Some(Pending::Prop(k)) => Some(Item::Prop(k)),
            Some(Pending::Assembly(n)) => Some(Item::Assembly(n.clone())),
            None => match s.ui.tool {
                Tool::Fixture if !s.ui.options.fixture_type.is_empty() => {
                    Some(Item::Fixture(s.ui.options.fixture_type.clone()))
                }
                Tool::Truss => Some(Item::Truss(s.ui.options.truss_profile.clone())),
                _ => None,
            },
        };
        if let Some(item) = item {
            if let Some(cmd) = placement(s, &item, pos) {
                s.ui.set_tool(Tool::Select);
                execute(s, cmd, true);
            }
            return (true, None);
        }
    }
    // Consume the entire gesture, including release, so a first drag can
    // neither transform the newly selected object nor orbit the camera.
    if s.ui.view3d.selecting_drag {
        s.ui.view3d.selecting_drag = ui.input(|i| i.pointer.primary_down());
        return (true, None);
    }
    let handles = gizmo::current(s);
    if resp.clicked_by(primary) && pos.is_some_and(|p| handles.is_some_and(|h| h.hit(p).is_some())) {
        return (true, None);
    }
    if resp.drag_started_by(primary)
        && !shift
        && let Some(start) = start
    {
        let tool = s.ui.tool;
        let v = &s.ui.view3d;
        let picked = handles.and_then(|h| h.hit(start).map(|i| (h, i)));
        let mut action = picked.map(|(h, i)| (h.pivot, Some((h, i))));
        if action.is_none()
            && matches!(tool, Tool::Move | Tool::Rotate)
            && let Some((id, anchor)) = v.scene.hit(&v.camera.ray(start), &v.section.planes())
        {
            if !s.engine.selection().contains(&id) {
                super::click_select(s, Some(id), false);
                s.ui.view3d.selecting_drag = ui.input(|i| i.pointer.primary_down());
                return (true, None);
            }
            if tool == Tool::Rotate {
                action = gizmo::current(s).map(|h| (anchor, Some((h, 2))));
            } else {
                let rail = handles.filter(|h| h.enabled == [true, false, false]).map(|h| (h, 0));
                action = Some((anchor, rail));
            }
        }
        if let Some((anchor, handle)) = action {
            s.ui.view3d.moving = Some(Move {
                ids: s.engine.selection().to_vec(),
                anchor,
                start,
                vertical: alt,
                handle,
                readout: None,
                tool,
                cancelled: false,
            });
        }
    }
    let Some(m) = s.ui.view3d.moving.as_mut() else { return (false, None) };
    m.cancelled |= cancel || m.ids != s.engine.selection() || m.tool != s.ui.tool;
    let commit = resp.drag_stopped_by(primary);
    let mut command = pos
        .filter(|p| !m.cancelled && resp.rect.contains(*p))
        .and_then(|p| m.command(&s.ui.view3d.camera, p, s.ui.snap.grid));
    if let [id] = m.ids.as_slice()
        && let Some(("object.move", ref mut args)) = command
        && let Ok(raw) = serde_json::from_value::<[f64; 3]>(args["delta"].clone())
    {
        let d = stagecraft_core::mounts::constrain_delta(s.engine.doc(), *id, raw);
        args["delta"] = json!(d);
        if let Some((h, i)) = m.handle
            && !h.rotate
        {
            m.readout = Some(format!("{}  {:+.1} mm", LABELS[i], DVec3::from_array(d).dot(h.axes[i])));
        }
        if DVec3::from_array(d).length() < 0.001 {
            command = None;
            if commit
                && matches!(
                    stagecraft_core::mounts::constraint(s.engine.doc(), *id),
                    Some(stagecraft_core::mounts::Constraint::Fixed)
                )
            {
                s.ui.info(crate::i18n::t("rig.fixed"));
            }
        }
    }
    if commit || !ui.input(|i| i.pointer.primary_down()) {
        s.ui.view3d.moving = None;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    (true, command.and_then(|cmd| execute(s, cmd, commit)))
}
