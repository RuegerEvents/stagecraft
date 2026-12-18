use fixturecraft::Session;
use serde_json::{Value, json};

fn inspect(s: &mut Session) -> Value {
    s.execute("fixture_model_inspect", &json!({})).unwrap()
}

fn measurements() -> Value {
    json!([
        {"key":"model:BaseModel:width","mm":420.0,"basis":"drawing","source":"p. 7"},
        {"key":"geometry:Beam:z","mm":-185.0,"basis":"estimate","source":"side view"}
    ])
}

#[test]
fn proposal_is_atomic_undoable_and_round_trips() {
    let mut s = Session::demo();
    let original_xml = s.file.archive.get("description.xml").unwrap().to_vec();
    let original_dmx = s.frame.clone();
    let revision = inspect(&mut s)["revision"].as_u64().unwrap();
    let proposed =
        s.execute("fixture_model_propose", &json!({"revision":revision,"measurements":measurements()})).unwrap();
    let id = proposed["proposal"]["id"].as_u64().unwrap();
    assert_eq!(s.file.archive.get("description.xml").unwrap(), &original_xml);
    let output = tempfile::tempdir().unwrap();
    let blocked = output.path().join("blocked.gdtf");
    assert!(s.execute("fixture_export", &json!({"path":blocked})).is_err());
    assert!(!blocked.exists());

    s.execute("fixture_model_apply", &json!({"id":id})).unwrap();
    assert_ne!(s.file.archive.get("description.xml").unwrap(), &original_xml);
    assert_eq!(s.frame, original_dmx);
    s.execute("fixture_undo", &json!({})).unwrap();
    assert_eq!(s.file.archive.get("description.xml").unwrap(), &original_xml);
    assert_eq!(s.frame, original_dmx);
    s.execute("fixture_redo", &json!({})).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("measured.gdtf");
    s.execute("fixture_export", &json!({"path":path})).unwrap();
    let mut reloaded = Session::load(&std::fs::read(path).unwrap()).unwrap();
    let targets = reloaded.execute("fixture_model_inspect", &json!({})).unwrap();
    assert!(
        targets["targets"].as_array().unwrap().iter().any(|t| t["key"] == "model:BaseModel:width" && t["mm"] == 420.0)
    );
    assert_eq!(reloaded.frame, original_dmx);
}

#[test]
fn reject_and_validate_measurement_proposals() {
    let mut s = Session::demo();
    let revision = inspect(&mut s)["revision"].as_u64().unwrap();
    let proposed =
        s.execute("fixture_model_propose", &json!({"revision":revision,"measurements":measurements()})).unwrap();
    let id = proposed["proposal"]["id"].as_u64().unwrap();
    assert!(s.execute("fixture_model_apply", &json!({"id":id + 1})).is_err());
    s.execute("fixture_model_discard", &json!({"id":id})).unwrap();
    assert!(inspect(&mut s)["proposal"].is_null());
    assert!(!s.dirty());

    for bad in [
        json!([]),
        json!([{"key":"model:BaseModel:width","mm":-1,"basis":"drawing","source":"p. 7"}]),
        json!([{"key":"model:BaseModel:width","mm":420,"basis":"unknown","source":"p. 7"}]),
        json!([{"key":"model:BaseModel:width","basis":"measured","source":"p. 7"}]),
        json!([{"key":"model:missing:width","mm":420,"basis":"drawing","source":"p. 7"}]),
        json!([
            {"key":"model:BaseModel:width","mm":420,"basis":"drawing","source":"p. 7"},
            {"key":"model:BaseModel:width","mm":421,"basis":"estimate","source":"side view"}
        ]),
    ] {
        assert!(s.execute("fixture_model_propose", &json!({"revision":revision,"measurements":bad})).is_err());
        assert!(inspect(&mut s)["proposal"].is_null());
    }
    assert!(
        s.execute("fixture_model_propose", &json!({"revision":revision + 1,"measurements":measurements()})).is_err()
    );
}

#[test]
fn measured_head_uses_mount_distances_and_preserves_links_after_export() {
    let mut s = Session::demo();
    s.execute("fixture_new", &json!({"template":"measured_head"})).unwrap();
    let info = inspect(&mut s);
    assert_eq!(info["linked_head"], true);
    let list = json!([
        {"key":"base_width","mm":431.5,"basis":"drawing","source":"dimension sheet"},
        {"key":"tilt_drop","mm":365.,"basis":"measured","source":"mount to pivot"},
        {"key":"overall_height","mm":550.,"basis":"drawing","source":"side elevation"},
        {"key":"head_depth","mm":230.,"basis":"estimate","source":"scaled from photo","enabled":false},
        {"key":"lens_diameter","mm":178.,"basis":"estimate","source":"front photo"}
    ]);
    let result = s.execute("fixture_model_propose", &json!({"revision":info["revision"],"measurements":list})).unwrap();
    let id = &result["proposal"]["id"];
    assert_eq!(result["proposal"]["can_apply"], true);
    assert!((result["proposal"]["size_mm"][2].as_f64().unwrap() - 550.).abs() < 0.01);
    assert!(s.execute("fixture_undo", &json!({})).is_err());
    assert!(s.execute("fixture_mode", &json!({"mode":"Basic"})).is_err());
    s.execute("fixture_model_apply", &json!({"id":id})).unwrap();
    assert!(s.errors().is_empty());
    let head = s.runtime.mesh.parts.iter().find(|p| p.instance.name == "Head").unwrap();
    assert!((head.instance.world.w_axis.z + 365.).abs() < 0.01);
    let state = s.state();
    assert!((state.beams[0].origin.z + 549.).abs() < 0.02);
    assert_eq!(state.beams[0].radius_mm, 89.);
    s.set(1, 65535).unwrap();
    assert!((s.state().beams[0].origin - state.beams[0].origin).length() > 300.);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("measured.gdtf");
    s.export(&path, false).unwrap();
    let mut copy = Session::load(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(inspect(&mut copy)["linked_head"], true);
    assert!(!std::str::from_utf8(copy.file.archive.get("description.xml").unwrap()).unwrap().contains("front photo"));
    let beam = copy.execute("fixture_tree", &json!({"tag":"Beam"})).unwrap()["nodes"][0]["id"].clone();
    copy.execute("fixture_edit", &json!({"node":beam,"attributes":{"BeamAngle":"19"}})).unwrap();
    assert_eq!(inspect(&mut copy)["linked_head"], false);
    assert_eq!(copy.state().beams[0].angle_deg, 19.);
}

#[test]
fn position_axes_merge_without_changing_orientation() {
    let mut s = Session::demo();
    let info = inspect(&mut s);
    let a = s
        .execute(
            "fixture_model_propose",
            &json!({"revision":info["revision"],"measurements":[
        {"key":"geometry:Beam:x","mm":10,"basis":"estimate","source":"front"},
        {"key":"geometry:Beam:y","mm":-5,"basis":"estimate","source":"side"}]}),
        )
        .unwrap();
    let before = s.state().beams[0].clone();
    s.execute("fixture_model_apply", &json!({"id":a["proposal"]["id"]})).unwrap();
    let after = s.state().beams[0].clone();
    assert!((after.origin - before.origin).abs_diff_eq(glam::vec3(10., -5., 0.), 0.01));
    assert_eq!(before.direction, after.direction);
}
