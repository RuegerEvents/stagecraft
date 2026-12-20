use serde_json::{Value, json};
use stagecraft_core::Engine;

#[test]
fn client_choice_survives_reopen_and_exports_only_visible_equipment() {
    let mut e = Engine::new();
    let mut run = |cmd: &str, args: Value| e.execute(cmd, args).unwrap();
    let plant = run("prop.create", json!({"preset":"plant_l"}))["id"].clone();
    run("object.set_attrs", json!({"ids":[plant],"attrs":{"source":"venue"}}));
    let speaker = run("prop.create", json!({"preset":"top12"}))["id"].clone();
    run("object.set_attrs", json!({"ids":[speaker],"attrs":{"source":"rental"}}));
    run("variant.create", json!({"group":"PA","ids":[speaker]}));
    run("prop.replace", json!({"id":speaker,"preset":"top15"}));
    let stand = run("prop.create", json!({"preset":"tbar"}))["id"].clone();
    run("variant.create", json!({"group":"Lighting","ids":[stand]}));
    run("object.delete", json!({"ids":[stand]}));
    run("variant.switch", json!({"group":"Lighting","name":"A"}));
    run("variant.save", json!({"name":"Client"}));
    run("variant.switch", json!({"group":"PA","name":"A"}));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("show.stagecraft");
    run("doc.save", json!({"path":file}));
    let mut other = Engine::new();
    other.execute("doc.open", json!({"path":file})).unwrap();
    other.execute("variant.apply", json!({"name":"Client"})).unwrap();
    let all = other.execute("materials.list", json!({})).unwrap();
    assert_eq!(all["rows"].as_array().unwrap().len(), 3);
    let csv = dir.path().join("rental.csv");
    let only = other.execute("materials.list", json!({"path":csv,"source":"rental"})).unwrap();
    assert_eq!(only["rows"].as_array().unwrap().len(), 1);
    let text = std::fs::read_to_string(csv).unwrap();
    assert!(text.contains("15″ Top") && text.contains("PA = B") && !text.contains("12″ Top"), "{text}");
}
