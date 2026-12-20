use glam::DVec3;
use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, array, geom, load};
use stagecraft_geom::{Lod, PlanStyle, mesh, plan};
fn run(e: &mut Engine, cmd: &str, args: Value) -> Value {
    e.execute(cmd, args).unwrap_or_else(|err| panic!("{cmd}: {err}"))
}
fn create(e: &mut Engine, cmd: &str, args: Value) -> Id {
    serde_json::from_value(run(e, cmd, args)["id"].clone()).unwrap()
}
fn read(e: &Engine, id: Id) -> array::Array {
    array::spec(&e.doc().objects[&id]).unwrap()
}
#[test]
fn hinges_are_coincident_and_updates_preserve_the_fixed_end() {
    for flown in [true, false] {
        let mut a = array::Array::new("array10", 4, flown).unwrap();
        a.splay = vec![1., 3., 5.];
        a.tilt = 8.;
        let [_, d, h] = a.profile().size;
        let edge = |p: &stagecraft_core::Placement, sign: f64| {
            geom::placement_to_affine(p).transform_point3(DVec3::new(0., -d * 0.5, sign * h * 0.5))
        };
        let before = a.poses();
        for pair in before.windows(2) {
            assert!(edge(&pair[0], -1.).distance(edge(&pair[1], 1.)) < 1e-7);
        }
        a.splay[1] += 1.;
        let after = a.poses();
        let fixed = if flown { 0 } else { 3 };
        assert_eq!(before[fixed], after[fixed]);
        assert_ne!(before[3 - fixed], after[3 - fixed]);
    }
}
#[test]
fn stack_rehang_report_variants_and_reopen() {
    let mut e = Engine::new();
    let sub = create(&mut e, "prop.create", json!({"preset":"sub"}));
    let pole = create(&mut e, "prop.create", json!({"preset":"pole","parent":sub}));
    let t = create(&mut e, "truss.create", json!({"start":[0,0,5000],"end":[6000,0,5000]}));
    let id = create(
        &mut e,
        "array.create",
        json!({"parent":pole,"model":"array8","count":3,"splay":[2,5],"cabinet_kg":12,"hardware_kg":3,"yaw":15}),
    );
    let a = read(&e, id);
    assert!(!a.flown);
    assert_eq!(load::load_of(e.doc(), id).total_kg(), 39.);
    assert_eq!(geom::world_placement(e.doc(), id).unwrap().position[2], 1750.);
    let o = &e.doc().objects[&id];
    assert!(mesh(e.doc(), o, Lod::Full).triangle_count() > 100);
    assert!(!plan(e.doc(), o, &PlanStyle::default()).is_empty());
    run(&mut e, "variant.create", json!({"group":"PA","ids":[sub]}));
    run(&mut e, "array.rehang", json!({"id":id,"parent":t,"along":4500}));
    let b = read(&e, id);
    assert!(b.flown);
    assert_eq!(a.cabinets, b.cabinets);
    assert_eq!(b.hardware_kg, None);
    for (p, q) in a.poses().iter().zip(b.poses()) {
        assert_eq!(p.rotation, q.rotation);
    }
    assert_eq!(e.doc().objects[&id].placement.position[0], 4500.);
    assert_eq!(stagecraft_core::mounts::warning(e.doc(), id), None);
    assert_eq!(load::load_of(e.doc(), t).attached_kg, 36.);
    assert_eq!(load::load_of(e.doc(), t).unknown, 1);
    let list = run(&mut e, "materials.list", json!({}));
    assert!(list["rows"].as_array().unwrap().iter().any(|r| r["item"] == b.profile().name && r["quantity"] == 3));
    assert!(list.to_string().contains("Flying frame"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pa.stagecraft");
    run(&mut e, "doc.save", json!({"path":path}));
    let mut other = Engine::open(path).unwrap();
    assert_eq!(read(&other, id), b);
    run(&mut other, "variant.switch", json!({"group":"PA","name":"A"}));
    assert_eq!(read(&other, id), a);
    assert_eq!(load::load_of(other.doc(), t).attached_kg, 0.);
}
#[test]
fn invalid_edits_do_not_damage_arrays() {
    let mut e = Engine::new();
    let id = create(&mut e, "array.create", json!({"count":2,"tilt":7}));
    let a = read(&e, id);
    for args in [
        json!({"id":id,"splay":[3,4]}),
        json!({"id":id,"count":0}),
        json!({"id":id,"model":"missing"}),
        json!({"id":id,"cabinet_kg":-1}),
        json!({"id":id,"splay":[13]}),
    ] {
        assert!(e.execute("array.update", args).is_err());
        assert_eq!(read(&e, id), a);
    }
    run(&mut e, "array.update", json!({"id":id,"count":4,"model":"array12","tilt":4}));
    assert_eq!(read(&e, id).cabinets[2..], a.cabinets);
    run(&mut e, "history.undo", json!({}));
    assert_eq!(read(&e, id), a);
}

#[test]
fn preset_roundtrip_preserves_mount_and_local_yaw() {
    let mut e = Engine::new();
    let t = create(&mut e, "truss.create", json!({"start":[0,0,5000],"end":[6000,0,5000]}));
    let source = create(
        &mut e,
        "array.create",
        json!({"parent":t,"model":"array10","count":3,"splay":[1,4],"tilt":3,"cabinet_kg":28,"hardware_kg":4}),
    );
    run(&mut e, "array.preset_save", json!({"id":source,"name":" Near fill "}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pa.stagecraft");
    run(&mut e, "doc.save", json!({"path":path}));
    let mut e = Engine::open(path).unwrap();
    let sub = create(&mut e, "prop.create", json!({"preset":"sub"}));
    let id = create(&mut e, "array.create", json!({"parent":sub,"count":1,"yaw":42}));
    let base = read(&e, id).cabinets[0];
    run(&mut e, "array.preset_apply", json!({"id":id,"name":"Near fill"}));
    let a = read(&e, id);
    assert!(!a.flown);
    assert_eq!(a.cabinets[2], base);
    assert_eq!(a.model, "array10");
    assert_eq!(a.tilt, 8.);
    assert_eq!(a.splay, vec![1., 4.]);
    assert_eq!(a.cabinet_kg, Some(28.));
    assert_eq!(a.hardware_kg, None);
    assert_eq!(e.doc().objects[&id].parent, Some(sub));
    assert_eq!(e.doc().objects[&id].placement.rotation[2], 42.);
    run(&mut e, "history.undo", json!({}));
    assert_eq!(read(&e, id).count(), 1);
}

#[test]
fn linked_stack_revisions_preserve_local_tilt() {
    let mut e = Engine::new();
    let sub = create(&mut e, "prop.create", json!({"preset":"sub"}));
    let source = create(&mut e, "array.create", json!({"parent":sub,"count":2,"tilt":3}));
    run(&mut e, "assembly.save", json!({"ids":[sub],"name":"PA"}));
    let copy = run(&mut e, "assembly.place", json!({"name":"PA","at":[2000,0,0]}))["ids"][0].clone();
    let id = e.doc().children(serde_json::from_value(copy).unwrap())[0];
    run(&mut e, "array.update", json!({"id":id,"tilt":17}));
    run(&mut e, "array.update", json!({"id":source,"count":4,"tilt":4}));
    run(&mut e, "assembly.save", json!({"ids":[sub],"name":"PA"}));
    run(&mut e, "assembly.update", json!({"id":id}));
    let a = read(&e, id);
    assert_eq!(a.count(), 4);
    assert_eq!(a.tilt, 17.);
    let stagecraft_core::ObjectKind::Model { bounds, .. } = e.doc().objects[&id].kind else { panic!() };
    assert_eq!(bounds, a.bounds());
}

#[test]
fn tilted_array_exports_as_a_complete_mesh() {
    stagecraft_geom::install();
    let mut e = Engine::new();
    let id = create(
        &mut e,
        "array.create",
        json!({"model":"array12","position":[123,456,0],"tilt":7,"count":3,"splay":[1,4]}),
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pa.mvr");
    run(&mut e, "mvr.export", json!({"path":path}));
    let mut back = Engine::new();
    run(&mut back, "mvr.import", json!({"path":path}));
    let expected = stagecraft_geom::world_mesh(e.doc(), &e.doc().objects[&id], Lod::Full);
    let actual = stagecraft_geom::world_mesh(back.doc(), &back.doc().objects[&id], Lod::Full);
    assert_eq!(expected.triangle_count(), actual.triangle_count());
    let (a, b) = expected.bounds().unwrap();
    let (c, d) = actual.bounds().unwrap();
    for (x, y) in a.into_iter().chain(b).zip(c.into_iter().chain(d)) {
        assert!((x - y).abs() < 0.01);
    }
}
