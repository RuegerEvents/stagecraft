use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use stagecraft_core::{Engine, Id, array, load};
use stagecraft_ui::Studio;

#[test]
fn edit_array_and_transfer_between_mounts() {
    let mut e = Engine::new();
    let t = e.execute("truss.create", json!({"name":"Front","start":[0,0,5000],"end":[4000,0,5000]})).unwrap()["id"]
        .clone();
    let sub = e.execute("prop.create", json!({"preset":"sub","name":"Base"})).unwrap()["id"].clone();
    let id: Id = serde_json::from_value(
        e.execute("array.create", json!({"parent":t,"splay":[1,2,3],"cabinet_kg":12,"hardware_kg":4})).unwrap()["id"]
            .clone(),
    )
    .unwrap();
    e.execute("selection.set", json!({"ids":[id]})).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_max_steps(12)
        .with_size(egui::vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(e));
    h.run_steps(5);
    h.get_by_label("Edit array…").click();
    h.run_steps(5);
    h.get_by_label("Apply angle to all joints").click();
    h.run_steps(4);
    assert_eq!(array::spec(&h.state().engine.doc().objects[&id]).unwrap().splay, [1., 1., 1.]);
    h.get_by_label("Close Array editor").click();
    h.run_steps(6);
    h.get_by_label("Rehang…").click();
    h.run_steps(5);
    let label = h.query_all_by_label_contains("Base ·").next().unwrap();
    label.click();
    h.run_steps(6);
    assert_eq!(json!(h.state().engine.doc().objects[&id].parent), t);
    h.get_by_label("Attach").click();
    h.run_steps(6);
    let doc = h.state().engine.doc();
    assert_eq!(json!(doc.objects[&id].parent), sub);
    assert!(!array::spec(&doc.objects[&id]).unwrap().flown);
    assert_eq!(load::load_of(doc, serde_json::from_value(t).unwrap()).attached_kg, 0.);
    assert_eq!(load::load_of(doc, id).unknown, 1);
}
