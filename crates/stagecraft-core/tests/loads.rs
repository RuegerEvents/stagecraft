use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, load};

fn run(e: &mut Engine, name: &str, args: Value) -> Value {
    e.execute(name, args).unwrap_or_else(|error| panic!("{name}: {error}"))
}
fn id(value: &Value) -> Id {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn station_and_missing_weights_survive_rehang_and_undo() {
    let mut e = Engine::new();
    let rail = run(&mut e, "truss.create", json!({"start":[0,0,5000],"end":[0,3000,5000]}))["id"].clone();
    let array =
        run(&mut e, "array.create", json!({"parent":rail,"along":1200,"count":3,"cabinet_kg":12}))["id"].clone();
    let report = run(&mut e, "load.report", json!({"ids":[rail]}));
    let row = &report["trusses"][0];
    assert_eq!(row["unknown_weights"], 1);
    assert_eq!(row["attached_kg"], 36.);
    assert_eq!(row["positions"][0]["along_mm"], 1200.);
    assert_eq!(row["positions"][0]["position"][1], 1200.);
    assert_eq!(report["suspended_unknown"], 1);
    run(&mut e, "array.update", json!({"id":array,"hardware_kg":4}));
    let before = load::load_of(e.doc(), id(&rail));
    assert_eq!(before.unknown, 0);
    assert_eq!(before.attached_kg, 40.);
    let sub = run(&mut e, "prop.create", json!({"preset":"sub"}))["id"].clone();
    let pole = run(&mut e, "prop.create", json!({"preset":"pole","parent":sub}))["id"].clone();
    assert_eq!(load::load_of(e.doc(), id(&sub)).unknown, 2);
    run(&mut e, "load.set_weight", json!({"ids":[sub],"weight_kg":50}));
    run(&mut e, "load.set_weight", json!({"ids":[pole],"weight_kg":3}));
    run(&mut e, "array.rehang", json!({"id":array,"parent":pole}));
    assert_eq!(load::load_of(e.doc(), id(&rail)).attached_kg, 0.);
    let stack = load::load_of(e.doc(), id(&sub));
    assert_eq!((stack.total_kg(), stack.unknown), (89., 1));
    let report = run(&mut e, "load.report", json!({}));
    assert_eq!(report["arrays"][0]["total_kg"], 36.);
    assert_eq!(report["arrays"][0]["source"], "array");
    assert_eq!(report["arrays"][0]["unknown_weights"], 1);
    let supported = report["supports"].as_array().unwrap().iter().find(|row| row["id"] == sub).unwrap();
    assert_eq!(supported["total_kg"], 89.);
    assert_eq!(supported["unknown_weights"], 1);
    assert_eq!(report["suspended_unknown"], 0);
    run(&mut e, "history.undo", json!({}));
    assert_eq!(load::load_of(e.doc(), id(&rail)), before);
    assert!(e.execute("load.set_weight", json!({"ids":[pole],"weight_kg":-1})).is_err());
    run(&mut e, "load.set_weight", json!({"ids":[pole]}));
    let stack = load::load_of(e.doc(), id(&sub));
    assert_eq!((stack.total_kg(), stack.unknown), (50., 1));
}
