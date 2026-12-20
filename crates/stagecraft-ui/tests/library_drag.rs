use egui::{Event, PointerButton, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use stagecraft_core::{Engine, props};
use stagecraft_ui::Studio;

fn drag(h: &mut Harness<'static, Studio>, label: &str, at: [f64; 2]) {
    let start = h.get_by_label(label).rect().center();
    let end = h.state().ui.camera.to_screen(at);
    h.hover_at(start);
    h.run_steps(3);
    for (pos, pressed) in [(start, true), (end, false)] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(3);
        if pressed {
            h.hover_at(start + vec2(-20., 0.));
            h.run_steps(3);
            h.hover_at(end);
            h.run_steps(3);
        }
    }
}
#[test]
fn drag_catalog_item_and_assembly() {
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_max_steps(12)
        .with_size(vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(Engine::new()));
    h.run_steps(4);
    h.state_mut().run("ui.float_panel", json!({"panel":"library","x":850,"y":150,"width":370,"height":650})).unwrap();
    h.run_steps(5);
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.event(Event::Text("top12".into()));
    h.run_steps(4);
    drag(&mut h, "12″ Top", [0., 0.]);
    assert_eq!(h.state().engine.doc().objects.len(), 1);
    let id = h.state().engine.selection()[0];
    assert_eq!(props::spec(&h.state().engine.doc().objects[&id]).unwrap().0.key, "top12");
    h.state_mut().run("assembly.save", json!({"name":"PA","ids":[id]})).unwrap();
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    for _ in 0..5 {
        h.key_press(egui::Key::Backspace);
    }
    h.event(Event::Text("PA".into()));
    h.run_steps(4);
    drag(&mut h, "PA", [-2000., 0.]);
    assert_eq!(h.state().engine.doc().objects.len(), 2);
}

#[test]
fn drop_fixture_on_two_metre_truss() {
    let mut e = Engine::new();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gdtf/StageCraft Demo@Spot 300.gdtf");
    e.execute("gdtf.import", json!({"path":path})).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_max_steps(12)
        .with_size(vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(e));
    h.run_steps(4);
    h.state_mut().run("ui.float_panel", json!({"panel":"library","x":850,"y":150,"width":370,"height":650})).unwrap();
    h.run_steps(5);
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.event(Event::Text("F34".into()));
    h.run_steps(4);
    drag(&mut h, "Truss F34", [0., 0.]);
    let id = h.state().engine.selection()[0];
    assert!(matches!(
        h.state().engine.doc().objects[&id].kind,
        stagecraft_core::ObjectKind::Truss { length: 2000., .. }
    ));
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.state_mut().run("variant.create", json!({"group":"Rig","ids":[id]})).unwrap();
    for _ in 0..3 {
        h.key_press(egui::Key::Backspace);
    }
    h.run_steps(4);
    drag(&mut h, "Fixture type StageCraft Demo@Spot 300", [0., 0.]);
    let light = h.state().engine.selection()[0];
    assert_eq!(h.state().engine.doc().objects[&light].parent, Some(id));
    assert!(h.state().engine.doc().variants.groups["Rig"].members.contains(&light));
    h.state_mut().run("variant.switch", json!({"group":"Rig","name":"A"})).unwrap();
    assert!(!h.state().engine.doc().objects.contains_key(&light));
}

#[test]
fn dropping_array_on_stack_prefers_pole_to_sub() {
    let mut e = Engine::new();
    let sub = e.execute("prop.create", json!({"preset":"sub"})).unwrap()["id"].clone();
    let pole = e.execute("prop.create", json!({"preset":"pole","parent":sub})).unwrap()["id"].clone();
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_size(vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(e));
    h.run_steps(4);
    h.get_by_label("Filter library").click();
    h.run_steps(3);
    h.event(Event::Text("array8".into()));
    h.run_steps(4);
    drag(&mut h, "Generic 8″ array", [0., 0.]);
    let doc = h.state().engine.doc();
    let id = h.state().engine.selection()[0];
    assert_eq!(json!(doc.objects[&id].parent), pole);
    assert!(!stagecraft_core::array::spec(&doc.objects[&id]).unwrap().flown);
}
