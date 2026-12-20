use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, geom};
fn run(e: &mut Engine, name: &str, a: Value) -> Value {
    e.execute(name, a).unwrap_or_else(|err| panic!("{name}: {err}"))
}
fn id(v: &Value) -> Id {
    serde_json::from_value(v.clone()).unwrap()
}
#[test]
fn linked_templates_keep_local_edits_and_transfer_between_documents() {
    let mut e = Engine::new();
    let seed = run(&mut e, "prop.create", json!({"preset":"tripod","name":"Stand"}))["id"].clone();
    run(&mut e, "prop.create", json!({"preset":"top12","parent":seed}));
    run(&mut e, "assembly.save", json!({"ids":[seed],"name":"PA"}));
    let copy = run(&mut e, "assembly.place", json!({"name":"PA","at":[2000,0,0]}))["ids"][0].clone();
    run(&mut e, "prop.update", json!({"id":copy,"size":[900,900,1700]}));
    run(&mut e, "object.rename", json!({"id":seed,"name":"New stand"}));
    run(&mut e, "assembly.save", json!({"ids":[seed],"name":"PA"}));
    let preview = run(&mut e, "assembly.preview", json!({"id":copy}));
    assert_eq!(preview["to"], 2);
    let key = id(&copy);
    assert_eq!(e.doc().objects[&key].name, "Stand");
    run(&mut e, "assembly.update", json!({"id":copy}));
    assert_eq!(e.doc().objects[&key].name, "New stand");
    let child = e.doc().children(key)[0];
    assert_eq!(geom::world_placement(e.doc(), child).unwrap().position, [2000., 0., 1700.]);
    let clip = run(&mut e, "assembly.export", json!({"name":"PA"}));
    let mut other = Engine::new();
    run(&mut other, "assembly.import", json!({"name":"B","clip":clip}));
    assert!(other.doc().objects.is_empty());
    run(&mut other, "assembly.place", json!({"name":"B","at":[0,0,0]}));
    assert_eq!(other.doc().objects.len(), 2);
}
#[test]
fn row_offsets_and_preview() {
    let mut e = Engine::new();
    let seed = run(&mut e, "prop.create", json!({"preset":"plant_m"}))["id"].clone();
    let ids = run(&mut e, "row.create", json!({"id":seed,"count":3,"spacing_mm":1000}))["ids"].clone();
    run(&mut e, "object.move", json!({"ids":[ids[1]],"delta":[0,55,0]}));
    let v = run(&mut e, "row.preview", json!({"id":seed,"count":2,"spacing_mm":1500}));
    assert_eq!(v["remove"], json!([ids[2]]));
    assert_eq!(e.doc().objects.len(), 3);
    run(&mut e, "row.resize", json!({"id":seed,"count":2,"spacing_mm":1500}));
    assert_eq!(geom::world_placement(e.doc(), id(&ids[1])).unwrap().position, [1500., 55., 0.]);
}
#[test]
fn socket_inferred_from_attachment() {
    let mut e = Engine::new();
    let stand = run(&mut e, "prop.create", json!({"preset":"tripod"}))["id"].clone();
    // A legacy offset can be recorded as the socket. Normal dragging is now constrained.
    let top =
        run(&mut e, "prop.create", json!({"preset":"top12","parent":stand,"position":[0,-80,1800]}))["id"].clone();
    let v = run(&mut e, "mount.socket", json!({"id":top}));
    assert_eq!(v["position"], json!([0., 80., 0.]));
}
#[test]
fn deleted_row_member_can_be_replaced_and_template_patch_is_local() {
    let mut e = Engine::new();
    let seed = run(&mut e, "fixture.create", json!({"position":[0,0,0],"fid":10,"address":25}))["id"].clone();
    let ids = run(&mut e, "row.create", json!({"id":seed,"count":3,"spacing_mm":1000}))["ids"].clone();
    run(&mut e, "object.delete", json!({"ids":[ids[2]]}));
    run(&mut e, "row.resize", json!({"id":seed,"count":3,"spacing_mm":1000}));
    assert_eq!(e.doc().objects.len(), 3);
    run(&mut e, "assembly.save", json!({"name":"F","ids":[seed]}));
    let copy = run(&mut e, "assembly.place", json!({"name":"F","at":[0,0,0]}))["ids"][0].clone();
    run(&mut e, "assembly.update", json!({"id":copy}));
    assert!(matches!(
        e.doc().objects[&id(&copy)].kind,
        stagecraft_core::ObjectKind::Fixture { fid: None, address: None, .. }
    ));
    let roundtrip: stagecraft_core::Document = serde_json::from_value(json!(e.doc())).unwrap();
    assert_eq!(roundtrip.library, e.doc().library);
}
#[test]
fn template_file_roundtrip() {
    let mut e = Engine::new();
    let seed = run(&mut e, "prop.create", json!({"preset":"top12"}))["id"].clone();
    run(&mut e, "assembly.save", json!({"name":"Box","ids":[seed]}));
    let path = std::env::temp_dir().join(format!("{}.json", id(&seed)));
    run(&mut e, "assembly.export", json!({"name":"Box","path":path}));
    let mut other = Engine::new();
    run(&mut other, "assembly.import", json!({"name":"Other","path":path}));
    std::fs::remove_file(path).unwrap();
    run(&mut other, "assembly.place", json!({"name":"Other","at":[0,0,0]}));
    assert_eq!(other.doc().objects.len(), 1);
}
#[test]
fn variant_rows_and_template_revisions_switch_together() {
    let mut e = Engine::new();
    let seed = run(&mut e, "prop.create", json!({"preset":"plant_m","name":"Original"}))["id"].clone();
    run(&mut e, "assembly.save", json!({"name":"Plant","ids":[seed]}));
    let copy = run(&mut e, "assembly.place", json!({"name":"Plant","at":[0,0,0]}))["ids"][0].clone();
    run(&mut e, "row.create", json!({"id":copy,"count":3,"spacing_mm":1000}));
    run(&mut e, "variant.create", json!({"group":"Plants","ids":[copy]}));
    run(&mut e, "row.resize", json!({"id":copy,"count":4,"spacing_mm":1500}));
    run(&mut e, "object.rename", json!({"id":seed,"name":"New"}));
    run(&mut e, "assembly.save", json!({"name":"Plant","ids":[seed]}));
    run(&mut e, "assembly.update", json!({"id":copy}));
    run(&mut e, "variant.switch", json!({"group":"Plants","name":"A"}));
    assert_eq!(e.doc().objects.len(), 4);
    assert_eq!(e.doc().library.rows[0].spacing_mm, 1000.);
    assert_eq!(e.doc().library.instances.len(), 3);
    assert_eq!(run(&mut e, "assembly.preview", json!({"id":copy}))["from"], 1);
    run(&mut e, "row.resize", json!({"id":copy,"count":2,"spacing_mm":800}));
    run(&mut e, "variant.switch", json!({"group":"Plants","name":"B"}));
    assert_eq!(e.doc().objects.len(), 5);
    assert_eq!(e.doc().library.rows[0].spacing_mm, 1500.);
    assert_eq!(e.doc().library.instances.len(), 4);
    assert_eq!(run(&mut e, "assembly.preview", json!({"id":copy}))["from"], 2);
    run(&mut e, "variant.assign", json!({"group":"","ids":[copy]}));
    run(&mut e, "variant.switch", json!({"group":"Plants","name":"A"}));
    assert_eq!(e.doc().library.rows.len(), 1);
    assert_eq!(e.doc().library.instances.len(), 4);
}
#[test]
fn angled_rows_attach_to_individual_decks_and_keep_offsets() {
    let mut e = Engine::new();
    let deck_a = run(&mut e, "platform.create", json!({"position":[0,0,0],"height":200,"preset":"1x1"}))["id"].clone();
    let deck_b =
        run(&mut e, "platform.create", json!({"position":[0,1200,0],"height":400,"preset":"1x1"}))["id"].clone();
    let seed = run(&mut e, "prop.create", json!({"preset":"plant_m"}))["id"].clone();
    let ids = run(&mut e, "row.create", json!({"id":seed,"spacing_mm":1200,"angle_deg":90,"count":3}))["ids"].clone();
    let second = id(&ids[1]);
    let third = id(&ids[2]);
    assert_eq!(e.doc().objects[&id(&seed)].parent, Some(id(&deck_a)));
    assert_eq!(e.doc().objects[&second].parent, Some(id(&deck_b)));
    assert_eq!(e.doc().objects[&third].parent, None);
    run(&mut e, "object.move", json!({"ids":[deck_b],"delta":[180,0,0]}));
    run(&mut e, "row.resize", json!({"id":seed,"spacing_mm":1300,"count":3}));
    let [dx, dy] = e.doc().library.rows[0].offset_mm(e.doc(), second).unwrap();
    assert!((dx - 180.).abs() < 1e-6 && dy.abs() < 1e-6);
    let [x, y, z] = geom::world_placement(e.doc(), second).unwrap().position;
    assert!((x - 180.).abs() < 1e-6 && (y - 1300.).abs() < 1e-6 && (z - 400.).abs() < 1e-6);
    run(&mut e, "row.resize", json!({"id":seed,"spacing_mm":1300,"angle_deg":0,"count":3}));
    assert_eq!(e.doc().objects[&second].parent, None);
    let [dx, dy] = e.doc().library.rows[0].offset_mm(e.doc(), second).unwrap();
    assert!((dx - 180.).abs() < 1e-6 && dy.abs() < 1e-6);
    let [x, y, z] = geom::world_placement(e.doc(), second).unwrap().position;
    assert!((x - 1480.).abs() < 1e-6 && y.abs() < 1e-6 && z.abs() < 1e-6);
}
