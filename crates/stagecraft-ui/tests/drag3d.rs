use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use glam::DVec3;
use serde_json::json;
use stagecraft_core::{Engine, Id, geom};
use stagecraft_ui::Studio;
type H = Harness<'static, Studio>;
fn setup(e: Engine) -> H {
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_max_steps(12)
        .with_size(vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(e));
    h.run_steps(4);
    h.state_mut().run("ui.set_view", json!({"view":"3d"})).unwrap();
    h.run_steps(4);
    h.state_mut()
        .run("ui.camera", json!({"eye":[2000,-5000,4500],"target":[0,0,0],"projection":"perspective"}))
        .unwrap();
    h.run_steps(4);
    h
}
fn screen(h: &H, p: [f64; 3]) -> Pos2 {
    h.state().ui.view3d.camera.to_screen(DVec3::from_array(p)).unwrap()
}
fn drag(h: &mut H, start: Pos2, end: Pos2, cancel: bool) {
    let modifiers = Modifiers::NONE;
    h.hover_at(start);
    h.run_steps(3);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers });
    h.run_steps(3);
    for i in 1..=4 {
        h.hover_at(start.lerp(end, i as f32 / 4.));
        h.run_steps(2);
    }
    if cancel {
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
    }
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers });
    h.run_steps(4);
}
fn drop_item(h: &mut H, label: &str, p: [f64; 3]) -> Id {
    let start = h.get_by_label(label).rect().center();
    drag(h, start, screen(h, p), false);
    h.state().engine.selection()[0]
}
#[test]
fn drop_move_cancel_and_undo() {
    let mut h = setup(Engine::new());
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.event(Event::Text("flight".into()));
    h.run_steps(4);
    let id = drop_item(&mut h, "Flight case", [0., 0., 0.]);
    let position = |h: &H| geom::world_placement(h.state().engine.doc(), id).unwrap().position;
    assert_eq!(position(&h), [0.; 3]);
    h.state_mut().run("ui.set_tool", json!({"tool":"move"})).unwrap();
    h.run_steps(3);
    let camera = h.state().ui.view3d.camera;
    let from = screen(&h, [0., 0., 760.]);
    let to = screen(&h, [1000., 500., 760.]);
    drag(&mut h, from, to, true);
    assert_eq!(position(&h), [0.; 3]);
    drag(&mut h, from, to, false);
    assert_eq!(position(&h), [1000., 500., 0.]);
    assert_eq!(camera, h.state().ui.view3d.camera);
    h.state_mut().run("history.undo", json!({})).unwrap();
    assert_eq!(position(&h), [0.; 3]);
    let a = camera.rect.left_bottom() + vec2(40., -80.);
    drag(&mut h, a, a + vec2(40., 0.), false);
    assert_ne!(camera.yaw, h.state().ui.view3d.camera.yaw);
}
#[test]
fn deck_drop_uses_visible_surface_and_parent() {
    let mut e = Engine::new();
    let deck = e.execute("platform.create", json!({"width":3000,"depth":1800,"height":600})).unwrap()["id"].clone();
    let mut h = setup(e);
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.event(Event::Text("top12".into()));
    h.run_steps(4);
    let id = drop_item(&mut h, "12″ Top", [0., 0., 600.]);
    let doc = h.state().engine.doc();
    assert_eq!(json!(doc.objects[&id].parent), deck);
    assert_eq!(geom::world_placement(doc, id).unwrap().position[2], 600.);
}

#[test]
fn alt_drag_changes_height_only_and_moves_children_once() {
    let mut e = Engine::new();
    let id = e.execute("prop.create", json!({"preset":"flight_case"})).unwrap()["id"].clone();
    let child =
        e.execute("prop.create", json!({"preset":"plant_s","parent":id,"position":[1000,0,760]})).unwrap()["id"]
            .clone();
    e.execute("selection.set", json!({"ids":[id,child]})).unwrap();
    let mut h = setup(e);
    let start = screen(&h, [0., 0., 760.]);
    h.state_mut().run("ui.set_tool", json!({"tool":"move"})).unwrap();
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    drag(&mut h, start, start - vec2(0., 60.), false);
    let doc = h.state().engine.doc();
    let p = geom::world_placement(doc, serde_json::from_value(id).unwrap()).unwrap().position;
    assert!(p[2] > 0. && p[0] == 0. && p[1] == 0., "{p:?}");
    assert_eq!(
        geom::world_placement(doc, serde_json::from_value(child).unwrap()).unwrap().position,
        [1000., 0., 760. + p[2]]
    );
}

#[test]
fn split_view_drops_into_3d_without_switching_views() {
    let mut h = setup(Engine::new());
    h.state_mut().run("ui.set_view", json!({"view":"split"})).unwrap();
    h.run_steps(4);
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.event(Event::Text("F34".into()));
    h.run_steps(4);
    let id = drop_item(&mut h, "Truss F34", [0., 0., 0.]);
    assert!(matches!(
        h.state().engine.doc().objects[&id].kind,
        stagecraft_core::ObjectKind::Truss { length: 2000., .. }
    ));
    assert_eq!(h.state().ui.view, stagecraft_ui::View::Split);
}

fn selected_case() -> (H, Id) {
    let mut e = Engine::new();
    let id: Id =
        serde_json::from_value(e.execute("prop.create", json!({"preset":"flight_case"})).unwrap()["id"].clone())
            .unwrap();
    e.execute("selection.set", json!({"ids":[id]})).unwrap();
    (setup(e), id)
}

#[test]
fn trackpad_axes_constrain_motion_without_modifiers() {
    let (mut h, id) = selected_case();
    h.state_mut().run("ui.set_tool", json!({"tool":"move"})).unwrap();
    h.run_steps(3);
    for (i, axis) in [DVec3::X, DVec3::Y, DVec3::Z].into_iter().enumerate() {
        let cam = h.state().ui.view3d.camera;
        let (lo, hi) = h.state().ui.view3d.scene.bounds_of(&[id]).unwrap();
        let centre = cam.to_screen((lo + hi) * 0.5).unwrap();
        let (right, up) = cam.right_up();
        let dir = vec2(axis.dot(right) as f32, -axis.dot(up) as f32).normalized();
        let start = centre + dir * 74.;
        drag(&mut h, start, start + dir * 52. + dir.rot90() * 10., false);
        let pos = geom::world_placement(h.state().engine.doc(), id).unwrap().position;
        assert!(pos[i] > 0. && pos[(i + 1) % 3] == 0. && pos[(i + 2) % 3] == 0., "axis {i}: {pos:?}");
        assert_eq!(cam, h.state().ui.view3d.camera);
        h.state_mut().run("history.undo", json!({})).unwrap();
        h.run_steps(3);
    }
}

#[test]
fn rotate_tool_turns_the_selection_instead_of_moving_or_orbiting() {
    let (mut h, id) = selected_case();
    h.state_mut().run("ui.camera", json!({"view":"top","projection":"orthographic"})).unwrap();
    h.state_mut().run("ui.set_tool", json!({"tool":"rotate"})).unwrap();
    h.run_steps(4);
    let centre = screen(&h, [0., 0., 380.]);
    let cam = h.state().ui.view3d.camera;
    drag(&mut h, centre + vec2(47., -47.), centre + vec2(-47., -47.), false);
    let p = geom::world_placement(h.state().engine.doc(), id).unwrap();
    assert!((p.rotation[2] - 90.).abs() < 0.1, "{p:?}");
    assert_eq!(p.position, [0.; 3]);
    assert_eq!(cam, h.state().ui.view3d.camera);
    h.state_mut().run("history.undo", json!({})).unwrap();
    assert_eq!(geom::world_placement(h.state().engine.doc(), id).unwrap().rotation, [0.; 3]);
}

#[test]
fn select_only_orbits_and_transform_requires_an_existing_selection() {
    let (mut h, id) = selected_case();
    let from = screen(&h, [0., 0., 760.]);
    let yaw = h.state().ui.view3d.camera.yaw;
    drag(&mut h, from, from + vec2(60., 0.), false);
    assert_ne!(h.state().ui.view3d.camera.yaw, yaw);
    assert_eq!(geom::world_placement(h.state().engine.doc(), id).unwrap().position, [0.; 3]);
    for tool in ["move", "rotate"] {
        h.state_mut().run("selection.clear", json!({})).unwrap();
        h.state_mut().run("ui.set_tool", json!({"tool":tool})).unwrap();
        h.run_steps(4);
        let cam = h.state().ui.view3d.camera;
        let from = screen(&h, [0., 0., 760.]);
        let to = from + vec2(50., 20.);
        let before = h.state().engine.doc().objects[&id].placement;
        drag(&mut h, from, to, false);
        assert_eq!(h.state().engine.selection(), [id]);
        assert_eq!(h.state().engine.doc().objects[&id].placement, before);
        assert_eq!(cam, h.state().ui.view3d.camera);
        drag(&mut h, from, to, false);
        assert_ne!(h.state().engine.doc().objects[&id].placement, before);
        h.state_mut().run("history.undo", json!({})).unwrap();
    }
}

#[test]
fn lamp_gizmo_slides_along_rotated_truss_and_holds_height() {
    let mut e = Engine::new();
    let rail = e.execute("truss.create", json!({"start":[0,-1500,1000],"end":[0,1500,1000]})).unwrap()["id"].clone();
    let light: Id = serde_json::from_value(
        e.execute("fixture.create", json!({"parent":rail,"position":[1500,0,-145]})).unwrap()["id"].clone(),
    )
    .unwrap();
    e.execute("selection.set", json!({"ids":[light]})).unwrap();
    let mut h = setup(e);
    h.state_mut().run("ui.set_tool", json!({"tool":"move"})).unwrap();
    h.run_steps(3);
    let cam = h.state().ui.view3d.camera;
    let (r, u) = cam.right_up();
    let dir = vec2(r.y as f32, -u.y as f32).normalized();
    let p = geom::world_placement(h.state().engine.doc(), light).unwrap().position;
    let start = screen(&h, p) + dir * 72.;
    drag(&mut h, start, start + dir * 44. + dir.rot90() * 33., false);
    let moved = geom::world_placement(h.state().engine.doc(), light).unwrap().position;
    assert!((moved[0] - p[0]).abs() < 0.01 && moved[1] > p[1] && (moved[2] - p[2]).abs() < 0.01, "{p:?} -> {moved:?}");
    assert_eq!(json!(h.state().engine.doc().objects[&light].parent), rail);
    assert_eq!(h.state().ui.view3d.camera, cam);
}

#[test]
fn escape_clears_the_selection_in_all_model_views() {
    let (mut h, id) = selected_case();
    for view in ["plan", "3d", "split"] {
        h.state_mut().run("ui.set_view", json!({"view":view})).unwrap();
        h.state_mut().run("selection.set", json!({"ids":[id]})).unwrap();
        h.state_mut().run("ui.set_tool", json!({"tool":"move"})).unwrap();
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.state().engine.selection().is_empty(), "{view}");
    }
}
