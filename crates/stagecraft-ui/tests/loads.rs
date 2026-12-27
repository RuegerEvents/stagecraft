//! Exercise the same plan loads toggle that shows the mass annotations.
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use stagecraft_core::Engine;
use stagecraft_ui::Studio;

#[test]
fn status_toggle_and_command_share_the_plan_setting() {
    let mut engine = Engine::new();
    engine.execute("truss.create", json!({"start":[0,0,4500],"end":[3000,0,4500]})).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_size(egui::vec2(1500., 1000.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(engine));
    h.run_steps(4);
    assert!(!h.state().ui.loads);
    h.get_by_label("Toggle load labels").click();
    h.run_steps(4);
    assert_eq!(h.state_mut().run("ui.state", json!({})).unwrap()["loads"], true);
    h.state_mut().run("ui.loads", json!({"visible":false})).unwrap();
    assert!(!h.state().ui.loads);
    let sheet = h.state_mut().run("sheet.create", json!({})).unwrap()["id"].clone();
    h.state_mut().run("ui.set_view", json!({"view":"sheets"})).unwrap();
    h.run_steps(4);
    h.get_by_label("Toggle load labels").click();
    h.run_steps(4);
    assert!(!h.state().ui.loads);
    let id: stagecraft_core::Id = serde_json::from_value(sheet).unwrap();
    assert!(h.state().engine.doc().sheets[&id].loads);
}

#[test]
fn hoists_show_their_share_and_utilisation() {
    let mut e = Engine::new();
    let truss = e
        .execute("truss.create", json!({"name":"Front","start":[0,0,6700],"end":[9000,0,6700],"profile":"F34"}))
        .unwrap()["id"]
        .clone();
    e.execute("fixture.create", json!({"parent":truss,"position":[0,0,-145],"weight_kg":40})).unwrap();
    for (name, x) in [("Left", 1000), ("Right", 9000)] {
        e.execute("hoist.create", json!({"name":name,"position":[x,0,6845],"capacity_kg":250})).unwrap();
    }
    let hoist = e.doc().objects.values().find(|o| o.name == "Left").unwrap().id;
    e.execute("selection.set", json!({"ids":[hoist]})).unwrap();
    let mut h = Harness::builder()
        .with_context_setup(stagecraft_ui::framework::install_headless)
        .with_size(egui::vec2(1500., 1500.))
        .build_ui_state(|ui, s: &mut Studio| s.show(ui), Studio::new(e));
    h.run_steps(4);
    h.get_by_label("Show Hoists").click();
    h.state_mut().run("ui.loads", json!({"visible":true})).unwrap();
    h.state_mut().run("ui.zoom_to_fit", json!({})).unwrap();
    h.run_steps(6);
    // 45 kg in the middle and 40 kg at the end, on hooks at 1 m and 9 m: 70.3 and 14.7 kg.
    assert!(h.query_all_by_label("70.3 kg").count() >= 2, "attached, and its share of the truss");
    h.get_by_label("28 %");
    h.get_by_label("Holds Front");
    h.get_by_label("14.7 kg");
    if let Ok(dir) = std::env::var("STAGECRAFT_SCREENSHOTS") {
        h.render().unwrap().save(format!("{dir}/60-hoists.png")).unwrap();
    }
    // The truss names its hoists.
    h.state_mut().run("selection.set", json!({"ids":[truss]})).unwrap();
    h.run_steps(4);
    h.get_by_label("Held by");
}
