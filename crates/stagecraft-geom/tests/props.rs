use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, geom, props};
use stagecraft_geom::{Lod, PlanStyle, mesh, plan};

fn create(e: &mut Engine, name: &str, args: Value) -> Id {
    serde_json::from_value(e.execute(name, args).unwrap()["id"].clone()).unwrap()
}

#[test]
fn catalog_draws_and_preserves_dimensions() {
    let mut e = Engine::new();
    for preset in props::CATALOG {
        let id = create(&mut e, "prop.create", json!({"preset":preset.key}));
        let o = &e.doc().objects[&id];
        assert_eq!(props::spec(o).unwrap().1, preset.size);
        assert!(!plan(e.doc(), o, &PlanStyle::default()).is_empty());
        assert!(mesh(e.doc(), o, Lod::Full).triangle_count() > 0);
    }
}

#[test]
fn deck_tripod_and_adjusted_socket() {
    let mut e = Engine::new();
    let deck = create(&mut e, "platform.create", json!({"rotation":90}));
    let stand = create(&mut e, "prop.create", json!({"preset":"tripod","position":[0,700,0]}));
    assert_eq!(e.doc().objects[&stand].parent, Some(deck));
    let top = create(&mut e, "prop.create", json!({"preset":"top12","position":[2000,0,0]}));
    e.execute("prop.mount", json!({"id":top,"parent":stand})).unwrap();
    assert_eq!(geom::world_placement(e.doc(), top).unwrap().position, [0., 700., 2200.]);
    assert!(e.execute("prop.mount", json!({"id":stand,"parent":top})).is_err());
    assert!(e.execute("prop.update", json!({"id":stand,"size":[1,1,-1]})).is_err());
    e.execute("prop.update", json!({"id":stand,"size":[1100,1100,2000]})).unwrap();
    assert_eq!(geom::world_placement(e.doc(), top).unwrap().position, [0., 700., 2400.]);
}

#[test]
fn replace_in_one_or_all_options() {
    let mut e = Engine::new();
    let stand = create(&mut e, "prop.create", json!({"preset":"tripod"}));
    let top = create(&mut e, "prop.create", json!({"preset":"top12","parent":stand}));
    e.execute("variant.create", json!({"group":"PA","ids":[stand]})).unwrap();
    e.execute("prop.replace", json!({"id":top,"preset":"top15"})).unwrap();
    assert_eq!(props::spec(&e.doc().objects[&top]).unwrap().0.key, "top15");
    e.execute("variant.switch", json!({"group":"PA","name":"A"})).unwrap();
    assert_eq!(props::spec(&e.doc().objects[&top]).unwrap().0.key, "top12");
    e.execute("prop.replace", json!({"id":top,"preset":"top10","all_variants":true})).unwrap();
    e.execute("variant.switch", json!({"group":"PA","name":"B"})).unwrap();
    assert_eq!(props::spec(&e.doc().objects[&top]).unwrap().0.key, "top10");
    assert_eq!(geom::world_placement(e.doc(), top).unwrap().position, [0., 0., 1800.]);
}

#[test]
fn catalog_meshes_survive_mvr_round_trip() {
    stagecraft_geom::install();
    let mut e = Engine::new();
    let stand = create(&mut e, "prop.create", json!({"preset":"tripod","position":[123,456,0]}));
    let top = create(&mut e, "prop.create", json!({"preset":"top12","parent":stand}));
    let plant = create(&mut e, "prop.create", json!({"preset":"plant_l","position":[2000,0,0]}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("props.mvr");
    e.execute("mvr.export", json!({"path":path})).unwrap();
    let mut back = Engine::new();
    back.execute("mvr.import", json!({"path":path})).unwrap();
    for id in [stand, top, plant] {
        let expected = stagecraft_geom::world_mesh(e.doc(), &e.doc().objects[&id], Lod::Full);
        let actual = stagecraft_geom::world_mesh(back.doc(), &back.doc().objects[&id], Lod::Full);
        assert_eq!(expected.triangle_count(), actual.triangle_count());
        let (lo, hi) = expected.bounds().unwrap();
        let (a, b) = actual.bounds().unwrap();
        for (x, y) in lo.into_iter().chain(hi).zip(a.into_iter().chain(b)) {
            assert!((x - y).abs() < 0.01, "{id}: {x} != {y}");
        }
    }
}

#[test]
fn furniture_and_case_fit_custom_sizes() {
    let mut e = Engine::new();
    for preset in ["chair", "table", "lectern", "flight_case"] {
        let id = create(&mut e, "prop.create", json!({"preset":preset,"size":[800,600,900]}));
        let o = &e.doc().objects[&id];
        let m = mesh(e.doc(), o, Lod::Full);
        assert_eq!(m.bounds(), Some(([-400., -300., 0.], [400., 300., 900.])), "{preset}");
        assert!(m.triangle_count() > 12);
    }
}

#[test]
fn chairs_and_tables_wear_covers() {
    use stagecraft_geom::MaterialClass;
    let mut e = Engine::new();
    let top = create(&mut e, "prop.create", json!({"preset":"top12"}));
    assert!(e.execute("prop.cover", json!({"ids":[top]})).is_err(), "a speaker has none");
    for size in [None, Some([1800., 800., 740.]), Some([600., 600., 900.])] {
        for preset in ["chair", "table"] {
            let size = size.unwrap_or(if preset == "chair" { [470., 510., 860.] } else { [1800., 750., 740.] });
            let id = create(&mut e, "prop.create", json!({"preset":preset,"size":size}));
            let bare = mesh(e.doc(), &e.doc().objects[&id], Lod::Full);
            e.execute("prop.cover", json!({"ids":[id]})).unwrap();
            e.execute("prop.cover", json!({"ids":[id],"color":"#aa2233"})).unwrap();
            e.execute("prop.cover", json!({"ids":[id]})).unwrap();
            let worn = mesh(e.doc(), &e.doc().objects[&id], Lod::Full);
            assert_eq!(worn.tint, Some([0xaa, 0x22, 0x33]), "covering again keeps the colour");
            assert!((0..worn.triangle_count()).any(|t| worn.material_of(t) == MaterialClass::Masking));
            for m in [&bare, &worn] {
                let (lo, hi) = m.bounds().unwrap();
                for i in 0..3 {
                    assert!((hi[i] - lo[i] - size[i] as f32).abs() < 1.5, "{preset} {size:?}: {lo:?} {hi:?}");
                }
                assert!(m.is_watertight() && m.volume() > 0., "{preset}");
                // The light falls on the outside. Smoothing may only tilt it at the thin hem.
                let inwards = m.indices.as_chunks::<3>().0.iter().filter(|t| {
                    let [a, b, c] = t.map(|i| glam::Vec3::from(m.positions[i as usize]));
                    let n = t.map(|i| glam::Vec3::from(m.normals[i as usize])).iter().sum::<glam::Vec3>();
                    (b - a).cross(c - a).dot(n) < 0.
                });
                assert!(inwards.count() * 50 < m.triangle_count(), "{preset}");
            }
            e.execute("prop.cover", json!({"ids":[id],"remove":true})).unwrap();
            assert_eq!(mesh(e.doc(), &e.doc().objects[&id], Lod::Full).triangle_count(), bare.triangle_count());
        }
    }
    let chair = create(&mut e, "prop.create", json!({"preset":"chair"}));
    assert!(e.execute("prop.cover", json!({"ids":[chair],"color":"white"})).is_err());
}

#[test]
fn manufacturer_replacement_aligns_socket_and_reuses_it_on_import() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("speaker.obj");
    std::fs::write(&path, "v 0 0 0\nv 400 0 0\nv 0 300 500\nf 1 2 3\n").unwrap();
    let mut e = Engine::new();
    let import = json!({"path":path,"unit":"mm","up":"z","position":[500,0,0]});
    let source = create(&mut e, "model.import", import.clone());
    e.execute("mount.socket", json!({"id":source,"position":[60,80,10]})).unwrap();
    let stand = create(&mut e, "prop.create", json!({"preset":"tripod"}));
    let top = create(&mut e, "prop.create", json!({"preset":"top12","parent":stand}));
    e.execute("object.rotate", json!({"ids":[top],"angle":90})).unwrap();
    let original = geom::world(e.doc(), top).unwrap();
    e.execute("variant.create", json!({"group":"PA","ids":[stand]})).unwrap();
    assert!(e.execute("prop.replace", json!({"id":top,"model_id":source,"preset":"top15"})).is_err());
    e.execute("prop.replace", json!({"id":top,"model_id":source,"all_variants":true})).unwrap();
    for name in ["B", "A"] {
        if name == "A" {
            e.execute("variant.switch", json!({"group":"PA","name":name})).unwrap();
        }
        let obj = &e.doc().objects[&top];
        assert_eq!(obj.parent, Some(stand));
        assert_eq!(obj.kind, e.doc().objects[&source].kind);
        assert_eq!(obj.attrs["mount.socket"], e.doc().objects[&source].attrs["mount.socket"]);
        let current = geom::world(e.doc(), top).unwrap();
        assert_eq!(current.matrix3, original.matrix3);
        assert!(current.transform_point3(glam::DVec3::new(60., 80., 10.)).distance(original.translation) < 1e-6);
    }
    let second = create(&mut e, "model.import", import);
    assert_eq!(e.doc().objects[&second].attrs["mount.socket"], e.doc().objects[&source].attrs["mount.socket"]);
    let changed_scale = create(&mut e, "model.import", json!({"path":path,"unit":"cm","up":"z"}));
    assert!(!e.doc().objects[&changed_scale].attrs.contains_key("mount.socket"));
}

#[test]
fn flight_case_lid_and_trim_cover_the_top_exactly_once() {
    let mut e = Engine::new();
    for size in [[1200., 600., 760.], [800., 450., 130.]] {
        let id = create(&mut e, "prop.create", json!({"preset":"flight_case","size":size}));
        let mesh = mesh(e.doc(), &e.doc().objects[&id], Lod::Full);
        let area: f64 = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| {
                let [a, b, c] = tri.map(|i| glam::Vec3::from(mesh.positions[i as usize]).as_dvec3());
                if [a, b, c].iter().all(|p| (p.z - size[2]).abs() < 0.001) {
                    (b - a).cross(c - a).z.abs() * 0.5
                } else {
                    0.
                }
            })
            .sum();
        assert!((area - size[0] * size[1]).abs() < 0.01);
    }
}

#[test]
fn speaker_grilles_use_a_single_inset_face_instead_of_repeating_ribs() {
    use stagecraft_geom::MaterialClass;
    let mut e = Engine::new();
    for preset in ["top12", "sub", "monitor", "array8"] {
        let id = if preset == "array8" {
            create(&mut e, "array.create", json!({"model":preset,"count":1}))
        } else {
            create(&mut e, "prop.create", json!({"preset":preset}))
        };
        let m = mesh(e.doc(), &e.doc().objects[&id], Lod::Full);
        let mut area = 0.0;
        for (i, face) in m.indices.as_chunks::<3>().0.iter().enumerate() {
            if m.material_of(i) != MaterialClass::Masking {
                continue;
            }
            let [a, b, c] = [0, 1, 2].map(|j| glam::Vec3::from(m.positions[face[j] as usize]));
            let normal = (b - a).cross(c - a);
            assert!(normal.y < 0., "{preset}");
            area -= normal.y * 0.5;
        }
        let [w, _, h] = if let Some((_, size)) = props::spec(&e.doc().objects[&id]) {
            size
        } else {
            stagecraft_core::array::spec(&e.doc().objects[&id]).unwrap().profile().size
        };
        let width = w * if preset == "array8" { 0.98 } else { 0.94 };
        assert!((area as f64 - width * h * (0.92 * 0.92 - 0.08 * 0.04)).abs() < 0.1, "{preset}");
    }
}
