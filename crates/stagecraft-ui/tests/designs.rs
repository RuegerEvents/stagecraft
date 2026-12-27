use egui::{Event, PointerButton, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use stagecraft_core::{Engine, props};
use stagecraft_ui::Studio;

#[test]
fn place_from_library_and_switch_in_panel() {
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
    h.get_by_label("12″ Top").click();
    h.run_steps(4);
    let pos = h.state().ui.camera.to_screen([0., 0.]);
    h.hover_at(pos);
    h.run_steps(3);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    h.run_steps(4);
    let id = h.state().engine.selection()[0];
    assert_eq!(props::spec(&h.state().engine.doc().objects[&id]).unwrap().0.key, "top12");
    h.state_mut()
        .run("variant.create", json!({"group":"Audio","ids":[id],"original":"Compact","name":"Large"}))
        .unwrap();
    h.state_mut().run("prop.replace", json!({"id":id,"preset":"top15"})).unwrap();
    h.run_steps(4);
    h.state_mut().run("ui.float_panel", json!({"panel":"variants","x":280,"y":150,"width":320,"height":480})).unwrap();
    h.run_steps(5);
    h.get_by_label("Active option Audio").click();
    h.run_steps(4);
    h.get_by_label("Compact").click();
    h.run_steps(4);
    assert_eq!(props::spec(&h.state().engine.doc().objects[&id]).unwrap().0.key, "top12");

    h.get_by_label("Active option Audio").click();
    h.run_steps(4);
    h.get_by_label("Duplicate active option…").click();
    h.run_steps(5);
    h.event(Event::Text("Tour".into()));
    h.run_steps(3);
    h.get_by_label("Duplicate").click();
    h.run_steps(6);
    assert_eq!(h.state().engine.doc().variants.groups["Audio"].active, "Tour");
    h.state_mut().run("selection.set", json!({"ids":[id]})).unwrap();
    h.run_steps(4);
    h.get_by_label("Inspector variant").click();
    h.run_steps(4);
    h.get_by_label("Shared").click();
    h.run_steps(4);
    h.get_by_label("Cancel").click();
    h.run_steps(6);
    assert!(h.state().engine.doc().variants.groups["Audio"].members.contains(&id));
}

#[test]
fn chairs_and_tables_are_covered_together_in_the_inspector() {
    let mut e = Engine::new();
    let mut place = |preset: &str, x: f64| {
        e.execute("prop.create", json!({"preset":preset,"position":[x,0,0]})).unwrap()["id"].clone()
    };
    let (chair, table, case) = (place("chair", 0.), place("table", 2000.), place("flight_case", 5000.));
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_max_steps(12)
        .with_size(vec2(1500., 1400.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(e));
    let covered =
        |h: &Harness<Studio>| h.state().engine.doc().objects.values().filter(|o| props::cover(o).is_some()).count();
    h.state_mut().run("selection.set", json!({"ids":[chair, table]})).unwrap();
    h.run_steps(5);
    for expected in [2, 0] {
        h.get_by_label("Fabric cover").click();
        h.run_steps(4);
        assert_eq!(covered(&h), expected);
    }
    h.state_mut().run("selection.set", json!({"ids":[chair, case]})).unwrap();
    h.run_steps(5);
    assert!(h.query_by_label("Fabric cover").is_none(), "a flight case takes none");
}

#[test]
fn empty_group_and_combination_are_inspectable() {
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_max_steps(12)
        .with_size(vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(Engine::new()));
    h.run_steps(4);
    h.state_mut().run("ui.float_panel", json!({"panel":"variants","x":280,"y":150,"width":320,"height":480})).unwrap();
    h.run_steps(5);
    h.get_by_label("New group").click();
    h.run_steps(5);
    h.event(Event::Text("Lighting".into()));
    h.run_steps(3);
    h.get_by_label("Create group").click();
    h.run_steps(6);
    h.get_by_label("Group Lighting").click();
    h.run_steps(4);
    h.get_by_label("Option name A");
    h.state_mut().run("variant.save", json!({"name":"Full"})).unwrap();
    h.run_steps(4);
    h.get_by_label("Combination Full").click();
    h.run_steps(4);
    h.get_by_label("Inspector Name").click();
    h.run_steps(4);
    h.event(Event::Text("Concert".into()));
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    h.get_by_label("Combination Concert");
    h.get_by_label("Combination option Lighting").click();
    h.run_steps(4);
    h.get_by_label("A").click();
    h.run_steps(4);
    assert_eq!(h.state().engine.doc().variants.combinations["Concert"]["Lighting"], "A");
    h.get_by_label("Delete combination").click();
    h.run_steps(4);
    assert!(h.state().engine.doc().variants.combinations.is_empty());
    h.get_by_label("Group Lighting").click();
    h.run_steps(4);
    h.get_by_label("Delete option A").click();
    h.run_steps(4);
    let close = h.get_by_label("Close Delete option");
    assert!(close.rect().center().y < h.get_by_label("Cancel").rect().center().y);
    close.click();
    h.run_steps(6);
    assert_eq!(h.state().engine.doc().variants.groups["Lighting"].options.len(), 2);
    h.get_by_label("Delete option A").click();
    h.run_steps(4);
    h.get_by_label("Delete").click();
    h.run_steps(6);
    assert_eq!(h.state().engine.doc().variants.groups["Lighting"].active, "B");
    h.get_by_label("Delete group…").click();
    h.run_steps(4);
    h.get_by_label("Delete").click();
    h.run_steps(6);
    assert!(h.state().engine.doc().variants.groups.is_empty());
}
