//! object.copy / object.paste between documents.

use std::path::PathBuf;

use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, ObjectKind, geom};

fn run(e: &mut Engine, name: &str, args: Value) -> Value {
    e.execute(name, args).unwrap_or_else(|err| panic!("{name} failed: {err}"))
}

fn id(v: &Value) -> Id {
    v["id"].as_str().expect("id").parse().expect("uuid")
}

fn ids(v: &Value) -> Vec<Id> {
    v["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().parse().unwrap()).collect()
}

const SPOT: &str = "StageCraft Demo@Spot 300";

fn spot_gdtf() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gdtf/StageCraft Demo@Spot 300.gdtf")
}

/// A source document: a truss on a raised layer with a typed, tagged fixture on it.
fn source() -> (Engine, Id, Id) {
    let mut e = Engine::new();
    run(&mut e, "gdtf.import", json!({ "path": spot_gdtf() }));
    run(&mut e, "layer.create", json!({ "name": "Gallery", "elevation": 4000 }));
    let truss = id(&run(
        &mut e,
        "truss.create",
        json!({ "layer": "Gallery", "start": [0, 2000, 1000], "end": [3000, 2000, 1000] }),
    ));
    let fx = id(&run(
        &mut e,
        "fixture.create",
        json!({ "parent": truss, "position": [500, 0, -300], "fid": 7, "gdtf": SPOT }),
    ));
    run(&mut e, "object.tag", json!({ "ids": [fx], "tags": ["Licht"] }));
    run(&mut e, "object.tag", json!({ "ids": [truss], "tags": ["Rigging"] }));
    (e, truss, fx)
}

fn world_pos(e: &Engine, id: Id) -> [f64; 3] {
    geom::world_placement(e.doc(), id).unwrap().position
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

#[test]
fn copy_does_not_change_the_document() {
    let (mut e, truss, _) = source();
    let undo = e.journal().len();
    let clip = run(&mut e, "object.copy", json!({ "ids": [truss] }));
    assert_eq!(clip["stagecraft_clip"], 1);
    assert_eq!(clip["objects"].as_array().unwrap().len(), 2);
    assert_eq!(clip["tops"].as_array().unwrap().len(), 1);
    assert_eq!(clip["fixture_types"][0]["key"], SPOT);
    assert_eq!(clip["assets"].as_array().unwrap().len(), 1);
    assert_eq!(clip["tags"].as_array().unwrap().len(), 2);
    assert_eq!(e.journal().len(), undo);
}

#[test]
fn paste_into_another_document_brings_type_asset_and_tags() {
    let (mut src, truss, fx) = source();
    let clip = run(&mut src, "object.copy", json!({ "ids": [truss, fx] }));

    let mut dst = Engine::new();
    // A tag of the same name exists here and is reused.
    let licht = id(&run(&mut dst, "tag.create", json!({ "name": "Licht" })));
    let r = run(&mut dst, "object.paste", json!({ "clip": clip, "offset": [100, 200, 0] }));
    let tops = ids(&r);
    assert_eq!(tops.len(), 1, "the fixture comes with its truss");
    let new_truss = tops[0];
    let new_fx: Id = r["map"][fx.to_string()].as_str().unwrap().parse().unwrap();
    let doc = dst.doc();
    assert_eq!(doc.objects.len(), 2);
    assert_eq!(doc.objects[&new_fx].parent, Some(new_truss));
    assert_eq!(doc.objects[&new_truss].parent, None);
    // The source layer does not exist here: the default layer at elevation 0 takes it,
    // and the world position is kept (plus the offset).
    let stage = doc.layers_sorted()[0].id;
    assert_eq!(doc.objects[&new_truss].layer, stage);
    let want = world_pos(&src, truss);
    assert!(close(world_pos(&dst, new_truss), [want[0] + 100.0, want[1] + 200.0, want[2]]));
    let want = world_pos(&src, fx);
    assert!(close(world_pos(&dst, new_fx), [want[0] + 100.0, want[1] + 200.0, want[2]]));
    // Fixture type and its GDTF travelled.
    let t = &doc.fixture_types[SPOT];
    assert!(doc.assets.contains_key(&t.asset));
    assert_eq!(doc.assets[&t.asset].data, src.doc().assets[&t.asset].data);
    assert!(matches!(&doc.objects[&new_fx].kind, ObjectKind::Fixture { gdtf: Some(k), fid: Some(7), .. } if k == SPOT));
    // Tags: Licht reused, Rigging created.
    assert_eq!(doc.objects[&new_fx].tags, vec![licht]);
    assert_eq!(doc.tags.len(), 2);
    let rigging = doc.tags.values().find(|t| t.name == "Rigging").unwrap().id;
    assert_eq!(doc.objects[&new_truss].tags, vec![rigging]);

    // One undo step removes it all.
    run(&mut dst, "history.undo", json!({}));
    let doc = dst.doc();
    assert!(doc.objects.is_empty());
    assert!(doc.fixture_types.is_empty());
    assert!(doc.assets.is_empty());
    assert_eq!(doc.tags.len(), 1);
}

#[test]
fn paste_twice_gives_new_ids_and_keeps_the_library() {
    let (mut e, truss, fx) = source();
    let clip = run(&mut e, "object.copy", json!({ "ids": [fx] }));
    let a = ids(&run(&mut e, "object.paste", json!({ "clip": clip.clone(), "layer": "Gallery" })));
    let b = ids(&run(&mut e, "object.paste", json!({ "clip": clip, "layer": "Gallery" })));
    assert_ne!(a, b);
    assert!(!a.contains(&fx) && !b.contains(&fx));
    let doc = e.doc();
    assert_eq!(doc.objects.len(), 4);
    assert_eq!(doc.fixture_types.len(), 1);
    assert_eq!(doc.assets.len(), 1);
    assert_eq!(doc.tags.len(), 2);
    // A single fixture copied off its truss is pasted as a root, in place.
    assert_eq!(doc.objects[&a[0]].parent, None);
    assert!(close(world_pos(&e, a[0]), world_pos(&e, fx)));
    assert_eq!(doc.objects[&truss].parent, None);
}

#[test]
fn malformed_clips_are_rejected() {
    let (mut e, truss, _) = source();
    let clip = run(&mut e, "object.copy", json!({ "ids": [truss] }));
    let before = e.doc().objects.len();
    let code = |e: &mut Engine, c: Value| e.execute("object.paste", json!({ "clip": c })).unwrap_err().code;

    assert_eq!(code(&mut e, json!({ "objects": [] })), "invalid_args");
    let mut c = clip.clone();
    c["stagecraft_clip"] = json!(99);
    assert_eq!(code(&mut e, c), "invalid_args");
    let mut c = clip.clone();
    c["tops"] = json!([]);
    assert_eq!(code(&mut e, c), "invalid_args");
    let mut c = clip.clone();
    c["objects"][1]["parent"] = json!(Id::new_v4());
    assert_eq!(code(&mut e, c), "invalid_args", "orphan");
    // The source document already has the GDTF, so its bytes are not read there; a
    // fresh document checks them.
    let mut fresh = Engine::new();
    let mut c = clip.clone();
    c["assets"][0]["data"] = json!("AAAA");
    assert_eq!(code(&mut fresh, c), "invalid_args", "hash mismatch");
    let mut c = clip.clone();
    c["assets"][0]["data"] = json!("!!");
    assert_eq!(code(&mut fresh, c), "invalid_args", "bad base64");
    let mut c = clip.clone();
    c["assets"] = json!([]);
    assert_eq!(code(&mut fresh, c), "invalid_args", "type without its GDTF");
    assert!(fresh.doc().objects.is_empty() && fresh.doc().fixture_types.is_empty());
    assert_eq!(e.doc().objects.len(), before);
}
