//! GDTF library, embedded assets, footprints, conflicts and auto-patch.

use std::path::PathBuf;

use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, ObjectKind, patch};

fn run(e: &mut Engine, name: &str, args: Value) -> Value {
    e.execute(name, args).unwrap_or_else(|err| panic!("{name} failed: {err}"))
}

fn id(v: &Value) -> Id {
    v["id"].as_str().expect("id").parse().expect("uuid")
}

fn demo_gdtf(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gdtf").join(format!("StageCraft Demo@{name}.gdtf"))
}

const PROFILE: &str = "StageCraft Demo@Profile 750";
const SPOT: &str = "StageCraft Demo@Spot 300";
const BAR: &str = "StageCraft Demo@Pixel Bar 8";

fn library(e: &mut Engine) {
    for n in ["Profile 750", "Spot 300", "Pixel Bar 8"] {
        run(e, "gdtf.import", json!({ "path": demo_gdtf(n) }));
    }
}

fn fixture(e: &Engine, id: Id) -> ObjectKind {
    e.doc().objects[&id].kind.clone()
}

#[test]
fn import_lists_modes_footprints_and_weight() {
    let mut e = Engine::new();
    let r = run(&mut e, "gdtf.import", json!({ "path": demo_gdtf("Spot 300") }));
    assert_eq!(r["key"], SPOT);
    // Importing the same file again changes nothing (no undo step).
    let undo_before = e.can_undo();
    let again = run(&mut e, "gdtf.import", json!({ "path": demo_gdtf("Spot 300") }));
    assert_eq!(again["unchanged"], true);
    assert_eq!(e.can_undo(), undo_before);
    run(&mut e, "gdtf.import", json!({ "path": demo_gdtf("Pixel Bar 8") }));
    let lib = run(&mut e, "gdtf.library", json!({}));
    let types = lib["types"].as_array().unwrap();
    assert_eq!(types.len(), 2);
    let spot = types.iter().find(|t| t["key"] == SPOT).unwrap();
    assert_eq!(spot["weight_kg"], 21.0);
    assert_eq!(spot["modes"][0]["name"], "Standard");
    assert_eq!(spot["modes"][0]["footprint"], "16");
    assert_eq!(spot["modes"][1]["footprint"], "6");
    assert_eq!(spot["symbol"], "silhouette");
    assert_eq!(spot["suggested_symbol"], "mh_spot");
    let size = spot["size_mm"].as_array().unwrap();
    assert!(size[2].as_f64().unwrap() > 400.0, "{size:?}");
    let bar = types.iter().find(|t| t["key"] == BAR).unwrap();
    assert_eq!(bar["modes"][0]["footprint"], "25");
    assert_eq!(bar["modes"][1]["footprint"], "2+24");
    assert_eq!(bar["symbol"], "gdtf_svg");
    assert_eq!(e.doc().assets.len(), 2);
    let bad = e.execute("gdtf.import", json!({ "path": "/nonexistent.gdtf" }));
    assert!(bad.is_err());
}

#[test]
fn fixtures_take_type_mode_and_weight() {
    let mut e = Engine::new();
    library(&mut e);
    let f = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 1, "address": "1.001" })));
    let ObjectKind::Fixture { mode, weight_kg, .. } = fixture(&e, f) else { panic!() };
    assert_eq!(mode.as_deref(), Some("Standard"));
    assert_eq!(weight_kg, Some(21.0));
    assert!(e.execute("fixture.create", json!({ "gdtf": SPOT, "mode": "Nope" })).is_err());
    assert!(e.execute("fixture.create", json!({ "gdtf": "Unknown@Type" })).is_err());

    // Weights count in load sums.
    let truss = id(&run(&mut e, "truss.create", json!({ "start": [0, 0, 6000], "end": [3000, 0, 6000] })));
    run(&mut e, "fixture.create", json!({ "gdtf": PROFILE, "parent": truss, "position": [500, 0, -150] }));
    run(&mut e, "fixture.create", json!({ "gdtf": PROFILE, "parent": truss, "position": [900, 0, -150] }));
    let l = stagecraft_core::load::load_of(e.doc(), truss);
    assert!((l.attached_kg - 15.0).abs() < 1e-9, "{l:?}");
    assert_eq!(l.unknown, 0);

    // Mode by update; a wrong mode is refused.
    let r = run(&mut e, "fixture.update", json!({ "id": f, "mode": "Basic" }));
    assert_eq!(r["footprint"], json!([6]));
    assert!(e.execute("fixture.update", json!({ "id": f, "mode": "Huge" })).is_err());
}

#[test]
fn set_type_keeps_patch_and_hand_weight() {
    let mut e = Engine::new();
    library(&mut e);
    let a = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 1, "address": 101 })));
    let b = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 2, "address": 201, "weight_kg": 30 })));
    run(&mut e, "fixture.set_type", json!({ "ids": [a, b], "gdtf_type": BAR, "mode": "Split" }));
    let ObjectKind::Fixture { gdtf, mode, address, extra_addresses, weight_kg, fid, .. } = fixture(&e, a) else {
        panic!()
    };
    assert_eq!(gdtf.as_deref(), Some(BAR));
    assert_eq!(mode.as_deref(), Some("Split"));
    assert_eq!((fid, address), (Some(1), Some(101)));
    assert!(extra_addresses.is_empty());
    assert_eq!(weight_kg, Some(4.2));
    let ObjectKind::Fixture { weight_kg, .. } = fixture(&e, b) else { panic!() };
    assert_eq!(weight_kg, Some(30.0), "a weight typed by hand stays");
    // Back to the spot: the bar's "Split" mode does not exist there, so the first mode.
    run(&mut e, "fixture.set_type", json!({ "ids": [a], "gdtf_type": SPOT }));
    let ObjectKind::Fixture { mode, .. } = fixture(&e, a) else { panic!() };
    assert_eq!(mode.as_deref(), Some("Standard"));
}

#[test]
fn footprints_and_conflicts() {
    let mut e = Engine::new();
    library(&mut e);
    let a = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 1, "address": "1.001" })));
    let b = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 2, "address": "1.016" })));
    let c = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 3, "address": "1.032" })));
    let doc = e.doc();
    assert_eq!(patch::footprint(doc, &doc.objects[&a]), vec![16]);
    let conf = patch::conflicts(doc);
    assert_eq!(conf[&a], vec![patch::Problem::Overlap { with: b }]);
    assert_eq!(conf[&b], vec![patch::Problem::Overlap { with: a }]);
    assert!(!conf.contains_key(&c));
    // Past the end of a universe.
    run(&mut e, "fixture.update", json!({ "id": c, "address": "1.500" }));
    let conf = patch::conflicts(e.doc());
    assert_eq!(conf[&c], vec![patch::Problem::CrossesUniverse { part: 0 }]);
    let check = run(&mut e, "patch.check", json!({}));
    assert_eq!(check["ok"], false);
    assert_eq!(check["conflicts"].as_array().unwrap().len(), 3);

    // Two breaks: one address each; the second break can clash on its own.
    let bar = id(&run(
        &mut e,
        "fixture.create",
        json!({ "gdtf": BAR, "mode": "Split", "fid": 10, "address": "2.001", "extra_addresses": ["3.001"] }),
    ));
    let doc = e.doc();
    assert_eq!(patch::footprint(doc, &doc.objects[&bar]), vec![2, 24]);
    assert_eq!(patch::address_text(&doc.objects[&bar]), "2.001 / 3.001");
    let other = id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 11, "address": "3.020" })));
    let conf = patch::conflicts(e.doc());
    assert!(conf[&bar].contains(&patch::Problem::Overlap { with: other }));
    let check = run(&mut e, "patch.check", json!({}));
    assert!(check["partly_patched"].as_array().unwrap().is_empty());
    run(&mut e, "fixture.update", json!({ "id": bar, "extra_addresses": [] }));
    let check = run(&mut e, "patch.check", json!({}));
    assert_eq!(check["partly_patched"], json!([bar]));
}

#[test]
fn auto_patch_in_order_skipping_used_slots() {
    let mut e = Engine::new();
    library(&mut e);
    // Something already sits at 1.020–1.035.
    run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": 99, "address": "1.020" }));
    let ids: Vec<Id> = (0..3)
        .map(|i| id(&run(&mut e, "fixture.create", json!({ "gdtf": SPOT, "fid": i + 1, "position": [i * 500, 0, 0] }))))
        .collect();
    let bar = id(&run(&mut e, "fixture.create", json!({ "gdtf": BAR, "mode": "Split", "fid": 20 })));
    // Patch order: the order given (the selection order in the GUI).
    let order = vec![ids[2], ids[0], ids[1], bar];
    let r = run(&mut e, "patch.auto", json!({ "ids": order, "start": "1.001", "gap": 0 }));
    let got: Vec<&str> = r["patched"].as_array().unwrap().iter().map(|p| p["address"].as_str().unwrap()).collect();
    // 1–16 fits before 20; 17–32 would hit 20, so after 35: 36–51, 52–67; the bar's
    // breaks follow at 68 and 70.
    assert_eq!(got, ["1.001", "1.036", "1.052", "1.068 / 1.070"]);
    assert!(patch::conflicts(e.doc()).is_empty());
    // A gap, and no block crosses into the next universe.
    let r = run(&mut e, "patch.auto", json!({ "ids": [ids[0], ids[1]], "start": "1.490", "gap": 4 }));
    let got: Vec<&str> = r["patched"].as_array().unwrap().iter().map(|p| p["address"].as_str().unwrap()).collect();
    assert_eq!(got, ["1.490", "2.001"]);
    // With no ids it patches the selection.
    run(&mut e, "selection.set", json!({ "ids": [ids[1], ids[0]] }));
    let r = run(&mut e, "patch.auto", json!({ "start": "5.001" }));
    assert_eq!(r["patched"][0]["id"], json!(ids[1]));
    assert_eq!(r["patched"][1]["address"], "5.017");
}

#[test]
fn embedded_types_survive_save_load_and_undo_shares_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan.stagecraft");
    let mut e = Engine::new();
    library(&mut e);
    let f = id(&run(
        &mut e,
        "fixture.create",
        json!({ "gdtf": BAR, "mode": "Split", "address": 1, "extra_addresses": [513] }),
    ));
    run(&mut e, "symbol.assign", json!({ "gdtf_type": SPOT, "symbol": "mh_wash" }));
    // Undo copies of the document share the asset bytes.
    let before = e.doc().clone();
    run(&mut e, "object.rename", json!({ "id": f, "name": "Bar A" }));
    for (k, a) in &e.doc().assets {
        assert!(a.data.shares(&before.assets[k].data));
    }
    run(&mut e, "doc.save", json!({ "path": path }));

    // The ZIP holds document.json and one entry per asset.
    let zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    assert_eq!(names.iter().filter(|n| n.starts_with("assets/") && n.ends_with(".gdtf")).count(), 3, "{names:?}");

    let mut back = Engine::open(&path).unwrap();
    assert_eq!(back.doc().fixture_types, e.doc().fixture_types);
    assert_eq!(back.doc().assets, e.doc().assets);
    assert_eq!(back.doc().objects[&f], e.doc().objects[&f]);
    let lib = run(&mut back, "gdtf.library", json!({}));
    let spot = lib["types"].as_array().unwrap().iter().find(|t| t["key"] == SPOT).unwrap().clone();
    assert_eq!(spot["symbol"], "assigned:mh_wash");
    // The embedded bytes still parse.
    for a in back.doc().assets.values() {
        stagecraft_gdtf::Gdtf::from_bytes(a.data.as_slice()).unwrap();
    }
}

#[test]
fn format_1_files_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.stagecraft");
    let mut e = Engine::new();
    let f = id(&run(&mut e, "fixture.create", json!({ "fid": 5, "address": "1.001" })));
    let mut v = serde_json::to_value(e.doc()).unwrap();
    let m = v.as_object_mut().unwrap();
    m.remove("assets");
    m.remove("fixture_types");
    m.insert("format".into(), json!(1));
    let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    w.start_file("document.json", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut w, serde_json::to_string(&v).unwrap().as_bytes()).unwrap();
    w.finish().unwrap();
    let back = Engine::open(&path).unwrap();
    assert_eq!(back.doc().format, stagecraft_core::model::FORMAT_VERSION);
    assert!(back.doc().assets.is_empty());
    assert_eq!(back.doc().objects[&f].kind, e.doc().objects[&f].kind);
}

#[test]
fn symbols_and_library_edits() {
    let mut e = Engine::new();
    library(&mut e);
    assert!(e.execute("symbol.assign", json!({ "gdtf_type": SPOT, "symbol": "teapot" })).is_err());
    run(&mut e, "symbol.assign", json!({ "gdtf_type": PROFILE, "symbol": "suggested" }));
    assert_eq!(e.doc().fixture_types[PROFILE].symbol.as_deref(), Some("profile"));
    run(&mut e, "symbol.assign", json!({ "gdtf_type": PROFILE, "symbol": "" }));
    assert_eq!(e.doc().fixture_types[PROFILE].symbol, None);
    let list = run(&mut e, "symbol.list", json!({}));
    assert_eq!(list["symbols"].as_array().unwrap().len(), 12);

    let f = id(&run(&mut e, "fixture.create", json!({ "gdtf": PROFILE })));
    assert!(e.execute("gdtf.remove", json!({ "type": PROFILE })).is_err());
    run(&mut e, "gdtf.remove", json!({ "type": PROFILE, "force": true }));
    let ObjectKind::Fixture { gdtf, weight_kg, .. } = fixture(&e, f) else { panic!() };
    assert_eq!((gdtf, weight_kg), (None, None));
    assert_eq!(e.doc().assets.len(), 2);
    run(&mut e, "history.undo", json!({}));
    assert_eq!(e.doc().assets.len(), 3);
}

#[test]
fn placeholder_types_work_like_gdtfs_until_the_real_one_replaces_them() {
    let mut e = Engine::new();
    let r = run(
        &mut e,
        "gdtf.create",
        json!({
            "manufacturer": "Astera", "name": "QuikSpot", "size_mm": [120, 120, 250],
            "weight_kg": 1.5, "power_w": 60, "modes": [{ "name": "1ch", "channels": 1 }, { "name": "8ch", "channels": 8 }]
        }),
    );
    let key = "Astera@QuikSpot";
    assert_eq!(r["key"], key);
    let t = &r["type"];
    assert_eq!(t["placeholder"], true);
    assert_eq!(t["weight_kg"], 1.5);
    assert_eq!(t["power_w"], 60.0);
    assert_eq!(t["modes"][1]["footprint"], "8");
    let size = t["size_mm"].as_array().unwrap();
    assert!((size[0].as_f64().unwrap() - 120.0).abs() < 1.0, "{size:?}");
    // Fixtures of it patch and weigh like any other.
    let f = id(&run(&mut e, "fixture.create", json!({ "gdtf": key, "mode": "8ch", "fid": 201, "address": "1.001" })));
    let load = run(&mut e, "object.get", json!({ "id": f }));
    assert_eq!(load["load"]["own_kg"], 1.5);
    // A follow spot gets the follow spot symbol from its name.
    let fs = run(&mut e, "gdtf.create", json!({ "manufacturer": "", "name": "LED Followspot" }));
    assert_eq!(fs["key"], "LED Followspot");
    assert_eq!(fs["type"]["symbol"], "assigned:followspot");
    assert_eq!(fs["type"]["modes"][0]["footprint"], "1");
    // Running it again on the placeholder replaces it; fixtures keep their mode.
    run(
        &mut e,
        "gdtf.create",
        json!({ "manufacturer": "Astera", "name": "QuikSpot", "weight_kg": 1.6,
        "modes": [{ "name": "8ch", "channels": 8 }] }),
    );
    assert_eq!(e.doc().fixture_types[key].weight_kg, Some(1.6));
    let ObjectKind::Fixture { mode, .. } = fixture(&e, f) else { panic!() };
    assert_eq!(mode.as_deref(), Some("8ch"));
    // A real GDTF imported under the key replaces the placeholder.
    run(&mut e, "gdtf.import", json!({ "path": demo_gdtf("Spot 300"), "key": key }));
    let t = &e.doc().fixture_types[key];
    assert!(!t.placeholder);
    assert_eq!(t.weight_kg, Some(21.0));
    let ObjectKind::Fixture { gdtf, fid, address, .. } = fixture(&e, f) else { panic!() };
    assert_eq!((gdtf.as_deref(), fid, address), (Some(key), Some(201), Some(1)));
    assert_eq!(run(&mut e, "object.get", json!({ "id": f }))["load"]["own_kg"], 21.0, "weight of the real GDTF");
    // …but never the other way round.
    let err = e.execute("gdtf.create", json!({ "manufacturer": "Astera", "name": "QuikSpot" })).unwrap_err();
    assert!(err.message.contains("read from a GDTF"), "{err}");
    assert_eq!(
        e.execute("gdtf.create", json!({ "name": "X", "modes": [{ "name": "a", "channels": 0 }] })).unwrap_err().code,
        "invalid_args"
    );
}

#[test]
fn placeholders_survive_save_and_mvr_export() {
    let dir = std::env::temp_dir().join(format!("stagecraft-placeholder-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut e = Engine::new();
    run(&mut e, "gdtf.create", json!({ "manufacturer": "Astera", "name": "QuikSpot", "weight_kg": 1.5 }));
    run(&mut e, "fixture.create", json!({ "gdtf": "Astera@QuikSpot", "fid": 1 }));
    let file = dir.join("p.stagecraft");
    run(&mut e, "doc.save", json!({ "path": file }));
    let back = Engine::open(&file).unwrap();
    assert!(back.doc().fixture_types["Astera@QuikSpot"].placeholder);
    let mvr = dir.join("p.mvr");
    run(&mut e, "mvr.export", json!({ "path": mvr }));
    let mut other = Engine::new();
    run(&mut other, "mvr.import", json!({ "path": mvr }));
    let t = other.doc().fixture_types.values().next().expect("type comes back from the MVR");
    assert_eq!((t.manufacturer.as_str(), t.name.as_str(), t.weight_kg), ("Astera", "QuikSpot", Some(1.5)));
    let _ = std::fs::remove_dir_all(dir);
}

mod share {
    use std::sync::Arc;

    use serde_json::json;
    use stagecraft_core::Engine;
    use stagecraft_core::share::{ShareHit, ShareHitMode, ShareProvider, install};

    use super::{SPOT, demo_gdtf, run};

    struct Mock;

    impl ShareProvider for Mock {
        fn search(&self, query: &str, latest_only: bool, _refresh: bool) -> Result<Vec<ShareHit>, String> {
            let all = vec![
                ShareHit {
                    rid: 7,
                    manufacturer: "StageCraft Demo".into(),
                    fixture: "Spot 300".into(),
                    revision: "v2".into(),
                    modes: vec![ShareHitMode { name: "Standard".into(), footprint: 16 }],
                    ..Default::default()
                },
                ShareHit {
                    rid: 6,
                    manufacturer: "StageCraft Demo".into(),
                    fixture: "Spot 300".into(),
                    ..Default::default()
                },
            ];
            let q = query.to_lowercase();
            Ok(all
                .into_iter()
                .filter(|h| format!("{} {}", h.manufacturer, h.fixture).to_lowercase().contains(&q))
                .filter(|h| !latest_only || h.rid == 7)
                .collect())
        }

        fn download(&self, rid: u64) -> Result<(String, Vec<u8>), String> {
            match rid {
                7 => Ok(("StageCraft Demo@Spot 300@v2.gdtf".into(), std::fs::read(demo_gdtf("Spot 300")).unwrap())),
                _ => Err(format!("rid {rid} unknown")),
            }
        }
    }

    #[test]
    fn search_and_add_through_the_installed_provider() {
        install(Arc::new(Mock));
        let mut e = Engine::new();
        let r = run(&mut e, "gdtf.share_search", json!({ "query": "spot 300" }));
        assert_eq!(r["total"], 1);
        assert_eq!(r["hits"][0]["rid"], 7);
        assert_eq!(r["hits"][0]["in_library"], false);
        assert_eq!(run(&mut e, "gdtf.share_search", json!({ "query": "spot", "all_revisions": true }))["total"], 2);
        // A placeholder is replaced when the download goes in under its key.
        run(&mut e, "gdtf.create", json!({ "manufacturer": "Demo", "name": "Spot", "key": "Spot" }));
        run(&mut e, "fixture.create", json!({ "gdtf": "Spot", "fid": 3 }));
        let added = run(&mut e, "gdtf.share_add", json!({ "rid": 7, "key": "Spot" }));
        assert_eq!(added["rid"], 7);
        assert!(!e.doc().fixture_types["Spot"].placeholder);
        assert!(e.doc().assets.values().any(|a| a.file_name.contains("@v2")));
        run(&mut e, "gdtf.share_add", json!({ "rid": 7 }));
        assert!(e.doc().fixture_types.contains_key(SPOT));
        assert_eq!(run(&mut e, "gdtf.share_search", json!({ "query": "spot 300" }))["hits"][0]["in_library"], true);
        let err = e.execute("gdtf.share_add", json!({ "rid": 99 })).unwrap_err();
        assert!(err.message.contains("rid 99"), "{err}");
    }
}

#[test]
fn connected_load_comes_from_the_type_unless_the_fixture_or_a_battery_says_otherwise() {
    let mut e = Engine::new();
    // A placeholder without power is unknown, not 0 W.
    run(&mut e, "gdtf.create", json!({ "manufacturer": "Generic", "name": "LED Followspot" }));
    assert_eq!(e.doc().fixture_types["Generic@LED Followspot"].power_w, None);
    let fs = id(&run(&mut e, "fixture.create", json!({ "gdtf": "Generic@LED Followspot", "fid": 1 })));
    let r = run(&mut e, "power.report", json!({}));
    assert_eq!(r["total"]["unknown"], 1);
    // The type gets a value; the fixture follows it.
    run(&mut e, "gdtf.update", json!({ "key": "Generic@LED Followspot", "power_w": 400 }));
    let r = run(&mut e, "power.report", json!({}));
    assert_eq!(r["fixtures"][0]["power"], json!({ "kind": "watts", "w": 400.0 }));
    // A battery type counts for nothing; its fixtures say so.
    run(&mut e, "gdtf.create", json!({ "manufacturer": "Astera", "name": "QuikSpot", "power_w": 60, "battery": true }));
    let q = id(&run(&mut e, "fixture.create", json!({ "gdtf": "Astera@QuikSpot", "fid": 2 })));
    // A fixture sets its own value, another runs on the mains after all.
    let q2 = id(&run(&mut e, "fixture.create", json!({ "gdtf": "Astera@QuikSpot", "fid": 3, "battery": false })));
    let f = run(&mut e, "fixture.update", json!({ "id": fs, "power_w": 350 }));
    assert_eq!(f["power"]["w"], 350.0);
    run(&mut e, "object.set_attrs", json!({ "ids": [fs], "attrs": { "circuit": "A1" } }));
    run(&mut e, "object.set_attrs", json!({ "ids": [q2], "attrs": { "circuit": "A1" } }));
    let r = run(&mut e, "power.report", json!({}));
    assert_eq!(r["total"]["watts"], 410.0);
    assert_eq!(r["total"]["battery"], 1);
    assert_eq!(r["circuits"]["A1"]["watts"], 410.0);
    assert_eq!(r["circuits"][""]["battery"], 1);
    let only = run(&mut e, "power.report", json!({ "ids": [q] }));
    assert_eq!(only["total"]["watts"], 0.0);
    // Back to the type's value.
    let f = run(&mut e, "fixture.update", json!({ "id": fs, "power_from_type": true }));
    assert_eq!(f["power"]["w"], 400.0);
    // The real GDTF replaces the placeholder: the battery flag stays.
    run(&mut e, "gdtf.import", json!({ "path": demo_gdtf("Spot 300"), "key": "Astera@QuikSpot" }));
    assert!(e.doc().fixture_types["Astera@QuikSpot"].battery);
    assert!(e.execute("gdtf.update", json!({ "key": "Astera@QuikSpot" })).is_err());
    assert!(e.execute("fixture.update", json!({ "id": fs, "power_w": -1 })).is_err());
}

#[test]
fn manual_optics_are_per_fixture_and_survive_project_and_mvr() {
    let mut e = Engine::new();
    let ty = run(&mut e, "gdtf.create", json!({"manufacturer":"Astera","name":"QuikSpot"}));
    let a = id(&run(&mut e, "fixture.create", json!({"gdtf":ty["key"],"fid":201,"address":"2.001"})));
    let b = id(&run(&mut e, "fixture.create", json!({"gdtf":ty["key"],"fid":202,"address":"2.101"})));
    let angle = |e: &Engine, id| stagecraft_core::patch::manual_zoom(e.doc(), &e.doc().objects[&id]).unwrap().beam;
    assert_eq!(angle(&e, a), 13.);
    for v in [12., 61.] {
        assert!(e.execute("fixture.update", json!({"id":a,"manual_zoom_deg":v})).is_err());
    }
    let r = run(&mut e, "fixture.update", json!({"id":a,"manual_zoom_deg":31.5}));
    assert_eq!(r["address"], "2.001");
    assert_eq!(angle(&e, b), 13.);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("zoom.stagecraft");
    run(&mut e, "doc.save", json!({"path":file}));
    let mut back = Engine::open(&file).unwrap();
    assert_eq!(angle(&back, a), 31.5);
    let file = dir.path().join("zoom.mvr");
    run(&mut back, "mvr.export", json!({"path":file}));
    let mut other = Engine::new();
    run(&mut other, "mvr.import", json!({"path":file}));
    let mut actual: Vec<_> = other
        .doc()
        .objects
        .values()
        .filter_map(|o| stagecraft_core::patch::manual_zoom(other.doc(), o).map(|z| z.beam))
        .collect();
    actual.sort_by(f64::total_cmp);
    assert_eq!(actual, [13., 31.5]);
    let custom = run(&mut e, "gdtf.create", json!({"manufacturer":"Demo","name":"Lens"}));
    run(&mut e, "fixture.update", json!({"id":a,"gdtf":custom["key"]}));
    assert!(stagecraft_core::patch::manual_zoom(e.doc(), &e.doc().objects[&a]).is_none());
    run(&mut e, "gdtf.update", json!({"key":custom["key"],"manual_zoom_range":[15,50,21,65]}));
    assert_eq!(angle(&e, a), 15.);
}

#[test]
fn fixtures_aim_at_a_point_and_keep_it() {
    let mut e = Engine::new();
    let ty = run(&mut e, "gdtf.create", json!({"manufacturer":"Demo","name":"Lamp"}));
    // Turned on the truss: the aim is worked out in the fixture's own frame.
    let a =
        id(&run(&mut e, "fixture.create", json!({"gdtf":ty["key"],"position":[1000,-8000,6000],"rotation":[0,0,-30]})));
    let bare = id(&run(&mut e, "fixture.create", json!({})));
    let r = run(&mut e, "fixture.aim", json!({"ids":[a],"target":[0,2000,1500]}));
    let hit = &r["fixtures"][0];
    assert!(hit["off_deg"].as_f64().unwrap() < 0.05, "{r}");
    assert!(hit["tilt_deg"].as_f64().unwrap() < -45.0, "a lamp focused by hand stays upright: {r}");
    let aim = |e: &Engine, id| match e.doc().objects[&id].kind {
        ObjectKind::Fixture { aim, .. } => [aim.pan, aim.tilt],
        _ => unreachable!(),
    };
    let set = aim(&e, a);
    assert_eq!([hit["pan_deg"].as_f64().unwrap(), hit["tilt_deg"].as_f64().unwrap()], set);
    assert!(e.execute("fixture.aim", json!({"ids":[bare],"target":[0,0,0]})).is_err(), "no type, nothing to turn");
    assert!(e.execute("fixture.update", json!({"id":a,"tilt_deg":1000})).is_err());
    let r = run(&mut e, "fixture.update", json!({"id":a,"pan_deg":12.5}));
    assert_eq!((&r["pan_deg"], r["tilt_deg"].as_f64().unwrap()), (&json!(12.5), set[1]));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("aim.stagecraft");
    run(&mut e, "doc.save", json!({"path":file}));
    let mut back = Engine::open(&file).unwrap();
    assert_eq!(aim(&back, a), [12.5, set[1]]);
    let file = dir.path().join("aim.mvr");
    run(&mut back, "mvr.export", json!({"path":file}));
    let mut other = Engine::new();
    run(&mut other, "mvr.import", json!({"path":file}));
    let mut all: Vec<_> = other
        .doc()
        .objects
        .values()
        .filter_map(|o| match o.kind {
            ObjectKind::Fixture { aim, .. } => Some([aim.pan, aim.tilt]),
            _ => None,
        })
        .collect();
    all.sort_by(|x, y| x[1].total_cmp(&y[1]));
    assert_eq!(all, [[12.5, set[1]], [0.0, 0.0]]);
}

#[test]
fn mounting_turns_the_base_and_keeps_the_light() {
    let mut e = Engine::new();
    let ty = run(&mut e, "gdtf.create", json!({"manufacturer":"Demo","name":"Lamp"}));
    let truss = id(&run(&mut e, "truss.create", json!({"start":[0,0,5000],"end":[6000,0,5000]})));
    let at = json!({"gdtf":ty["key"],"parent":truss,"position":[2000,0,-145],"rotation":[0,0,25]});
    let lit = id(&run(&mut e, "fixture.create", at.clone()));
    let rest = id(&run(&mut e, "fixture.create", at));
    run(&mut e, "fixture.aim", json!({"ids":[lit],"target":[1000,6000,4000]}));
    let place = |e: &Engine, id| stagecraft_core::geom::world_placement(e.doc(), id).unwrap().position;
    let before = place(&e, lit);
    let r = run(&mut e, "fixture.orient", json!({"ids":[lit,rest],"mounting":"standing"}));
    let [a, b] = [&r["fixtures"][0], &r["fixtures"][1]];
    for f in [a, b] {
        assert_eq!((&f["mounting"], f["heading_deg"].as_f64().unwrap().round()), (&json!("standing"), 25.0), "{r}");
    }
    assert_eq!(place(&e, lit), before, "the clamp stays");
    assert_eq!((&b["pan_deg"], &b["tilt_deg"]), (&json!(0.0), &json!(0.0)), "a head at rest follows the base");
    // Aiming afresh gives about the angles the mounting change worked out.
    let again = run(&mut e, "fixture.aim", json!({"ids":[lit],"target":[1000,6000,4000]}));
    for k in ["pan_deg", "tilt_deg"] {
        let (x, y) = (a[k].as_f64().unwrap(), again["fixtures"][0][k].as_f64().unwrap());
        assert!((x - y).abs() < 6.0, "{k}: {x} {y}");
    }
    let r = run(&mut e, "fixture.orient", json!({"ids":[lit],"rotation":[30,0,0]}));
    assert_eq!(r["fixtures"][0]["mounting"], "free");
    run(&mut e, "fixture.orient", json!({"ids":[lit],"mounting":"sideways","keep_light":false}));
    for bad in
        [json!({"ids":[lit]}), json!({"ids":[lit],"mounting":"free"}), json!({"ids":[truss],"mounting":"standing"})]
    {
        assert!(e.execute("fixture.orient", bad.clone()).is_err(), "{bad}");
    }
}
