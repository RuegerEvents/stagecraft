use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, geom, load, mounts};
fn add(e: &mut Engine, cmd: &str, args: Value) -> Id {
    serde_json::from_value(e.execute(cmd, args).unwrap()["id"].clone()).unwrap()
}
fn local(e: &Engine, id: Id) -> [f64; 3] {
    e.doc().objects[&id].placement.position
}
#[test]
fn sloped_truss_projects_commands_and_undo_restores_load_path() {
    let mut e = Engine::new();
    let t = add(&mut e, "truss.create", json!({"start":[0,0,1000],"end":[0,3000,5000],"profile":"F34"}));
    let f = add(&mut e, "fixture.create", json!({"parent":t,"weight_kg":12}));
    let z = local(&e, f)[2];
    assert!(z < 0.);
    let delta = [900., 300., 400.];
    let projected = mounts::constrain_delta(e.doc(), f, delta);
    assert!((glam::DVec3::from(projected) - glam::DVec3::new(0., 300., 400.)).length() < 0.001);
    e.execute("object.move", json!({"ids":[f],"delta":delta})).unwrap();
    assert!((local(&e, f)[0] - 500.).abs() < 0.001);
    assert_eq!(local(&e, f)[1..], [0., z]);
    e.execute("object.set_placement", json!({"id":f,"position":[10000,300,250]})).unwrap();
    assert_eq!(local(&e, f), [5000., 0., z]);
    e.execute("object.rotate", json!({"ids":[f],"angle":30,"pivot":[0,0,0]})).unwrap();
    assert_eq!(local(&e, f), [5000., 0., z]);
    e.execute("truss.update", json!({"id":t,"length":4000})).unwrap();
    assert_eq!(local(&e, f), [4000., 0., z]);
    let b = add(&mut e, "batten.create", json!({"number":1,"length":4000}));
    assert!(e.execute("mount.rehang", json!({"id":f,"parent":b,"along":3000})).is_err());
    e.execute("mount.rehang", json!({"id":f,"parent":b,"along":-500})).unwrap();
    assert_eq!(local(&e, f), [-500., 0., -60.]);
    assert_eq!(load::load_of(e.doc(), t).attached_kg, 0.);
    assert_eq!(load::load_of(e.doc(), b).attached_kg, 12.);
    e.execute("history.undo", json!({})).unwrap();
    assert_eq!(load::load_of(e.doc(), t).attached_kg, 12.);
    let before = geom::world_placement(e.doc(), f).unwrap();
    e.execute("object.detach", json!({"ids":[f]})).unwrap();
    assert_eq!(before, geom::world_placement(e.doc(), f).unwrap());
    assert_eq!(mounts::constraint(e.doc(), f), None);
}
#[test]
fn floor_and_fixed_mounts() {
    let mut e = Engine::new();
    let deck = add(&mut e, "platform.create", json!({"width":1000,"depth":2000,"height":400}));
    let stand = add(&mut e, "prop.create", json!({"preset":"tripod"}));
    let top = add(&mut e, "prop.create", json!({"preset":"top12","parent":stand}));
    e.execute("object.move", json!({"ids":[stand],"delta":[1200,1100,800]})).unwrap();
    assert_eq!(local(&e, stand), [500., 1000., 400.]);
    e.execute("platform.update", json!({"id":deck,"height":300})).unwrap();
    assert_eq!(local(&e, stand), [500., 1000., 300.]);
    e.execute("object.set_placement", json!({"id":top,"position":[12,13,14],"rotation":[12,15,32]})).unwrap();
    assert_eq!(local(&e, top), [0., 0., 1800.]);
    assert_eq!(e.doc().objects[&top].placement.rotation, [0., 0., 32.]);
    assert!(e.execute("mount.rehang", json!({"id":stand,"parent":top})).is_err());
    assert_eq!(mounts::warning(e.doc(), top), None);
}
#[test]
fn legacy_offset_is_reported_not_rewritten_and_detaching_releases_missing_mount() {
    let mut e = Engine::new();
    let t = add(&mut e, "truss.create", json!({"start":[0,0,1000],"end":[0,3000,1000]}));
    let f = add(&mut e, "fixture.create", json!({"parent":t,"position":[100,500,700]}));
    assert_eq!(e.execute("mount.report", json!({})).unwrap()["mounts"][0]["warning"], "displaced");
    assert_eq!(local(&e, f), [100., 500., 700.]);
    e.execute("variant.create", json!({"group":"Lights","ids":[f]})).unwrap();
    e.execute("variant.create", json!({"group":"Hosts","ids":[t]})).unwrap();
    e.execute("object.delete", json!({"ids":[t]})).unwrap();
    assert_eq!(mounts::warning(e.doc(), f), Some("missing_mount"));
    e.execute("object.detach", json!({"ids":[f]})).unwrap();
    e.execute("variant.switch", json!({"group":"Hosts","name":"A"})).unwrap();
    assert_eq!(e.doc().objects[&f].parent, None);
}

#[test]
fn parent_deletion_marks_a_missing_host_until_explicitly_detached() {
    let mut e = Engine::new();
    let stand = add(&mut e, "prop.create", json!({"preset":"crank"}));
    let lamp = add(&mut e, "fixture.create", json!({"parent":stand,"rotation":[180,0,0]}));
    e.execute("object.set_placement", json!({"id":lamp,"rotation":[10,20,30]})).unwrap();
    assert_eq!(e.doc().objects[&lamp].placement.rotation, [180., 0., 30.]);
    let before = geom::world_placement(e.doc(), lamp).unwrap();
    e.execute("object.delete", json!({"ids":[stand]})).unwrap();
    assert_eq!(mounts::warning(e.doc(), lamp), Some("missing_mount"));
    assert_eq!(geom::world_placement(e.doc(), lamp).unwrap(), before);
    e.execute("object.detach", json!({"ids":[lamp]})).unwrap();
    assert_eq!(mounts::warning(e.doc(), lamp), None);
}

#[test]
fn explicit_socket_reseats_and_replacement_resets_weight() {
    let mut e = Engine::new();
    let stand = add(&mut e, "prop.create", json!({"preset":"tripod"}));
    let top = add(&mut e, "prop.create", json!({"preset":"top12","parent":stand}));
    e.execute("mount.socket", json!({"id":top,"position":[100,-20,10]})).unwrap();
    assert_eq!(local(&e, top), [-100., 20., 1790.]);
    e.execute("object.set_attrs", json!({"ids":[top],"attrs":{"weight_kg":"19"}})).unwrap();
    assert_eq!(load::own_weight(&e.doc().objects[&top]), Some(19.));
    e.execute("prop.replace", json!({"id":top,"preset":"top10"})).unwrap();
    assert_eq!(load::own_weight(&e.doc().objects[&top]), None);
    assert_eq!(local(&e, top), [0., 0., 1800.]);
}

#[test]
fn duplicate_stays_on_rail_but_paste_without_host_is_marked() {
    let mut e = Engine::new();
    let t = add(&mut e, "truss.create", json!({"start":[0,0,1000],"end":[1000,0,1000]}));
    let f = add(&mut e, "fixture.create", json!({"parent":t}));
    let copy = e.execute("object.duplicate", json!({"ids":[f],"offset":[300,400,500]})).unwrap();
    let d: Id = serde_json::from_value(copy["ids"][0].clone()).unwrap();
    assert_eq!(local(&e, d), [300., 0., local(&e, f)[2]]);
    let clip = e.execute("object.copy", json!({"ids":[f]})).unwrap();
    let paste = e.execute("object.paste", json!({"clip":clip})).unwrap();
    let p: Id = serde_json::from_value(paste["ids"][0].clone()).unwrap();
    assert_eq!(mounts::warning(e.doc(), p), Some("missing_mount"));
    assert_eq!(e.doc().objects[&p].parent, None);
    e.execute("mount.rehang", json!({"id":p,"parent":t,"along":900})).unwrap();
    assert_eq!(mounts::warning(e.doc(), p), None);
}

#[test]
fn a_beam_carries_fixtures_like_a_truss() {
    let mut e = Engine::new();
    // Rises 30° from left to right, clamps on a bracket 250 mm to the left of the axis.
    let b = add(
        &mut e,
        "beam.create",
        json!({"start":[0,0,5000],"end":[8660.254,0,10000],"width":240,"height":360,"hang":[250,50],"max_load":30}),
    );
    let f = add(&mut e, "fixture.create", json!({"position":[4000,-900,6000],"weight_kg":12}));
    assert!(mounts::compatible(e.doc(), f, b));
    e.execute("mount.rehang", json!({"id":f,"parent":b,"along":5000})).unwrap();
    assert_eq!(local(&e, f), [5000., 250., 50.]);
    assert_eq!(mounts::warning(e.doc(), f), None);
    assert!(e.execute("mount.rehang", json!({"id":f,"parent":b,"along":10001})).is_err());
    // It slides along the beam only, and follows its changes.
    e.execute("object.set_placement", json!({"id":f,"position":[99000,0,0]})).unwrap();
    assert!((local(&e, f)[0] - 10000.).abs() < 0.01);
    e.execute("beam.update", json!({"id":b,"length":6000,"hang_below":true})).unwrap();
    assert_eq!(local(&e, f), [6000., 0., -180.]);
    // The beam itself belongs to the building; what hangs on it counts, against its limit.
    let r = e.execute("load.report", json!({})).unwrap();
    assert_eq!((r["beams"][0]["own_kg"].as_f64(), r["beams"][0]["attached_kg"].as_f64()), (Some(0.), Some(12.)));
    assert_eq!((r["beams"][0]["over"].as_bool(), r["suspended_kg"].as_f64()), (Some(false), Some(12.)));
    let g = add(&mut e, "fixture.create", json!({"parent":b,"weight_kg":20}));
    assert_eq!(local(&e, g)[2], -180.);
    assert_eq!(e.execute("load.report", json!({})).unwrap()["beams"][0]["over"], true);
    let a = e.execute("array.create", json!({"model":"generic_10","parent":b,"along":1000}));
    assert!(a.is_ok() || !a.unwrap_err().to_string().contains("choose a truss"));
}
