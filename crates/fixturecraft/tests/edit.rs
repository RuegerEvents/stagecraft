use fixturecraft::Session;
use serde_json::{Value, json};
use std::io::{Cursor, Write};

fn node(s: &mut Session, tag: &str, name: &str) -> Value {
    let tree = s.execute("fixture_tree", &json!({"tag":tag})).unwrap();
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| name.is_empty() || r["attributes"]["Name"] == name)
        .unwrap()
        .clone()
}
fn update(s: &mut Session, n: &Value, attrs: Value) -> Result<Value, String> {
    s.execute("fixture_edit", &json!({"node":n["id"],"attributes":attrs}))
}

#[test]
fn shutter_boundary_is_data_and_undoable() {
    let mut s = Session::demo();
    s.set(3, 7).unwrap();
    let open = node(&mut s, "ChannelFunction", "Open");
    assert_eq!(s.state().beams[0].intensity, 0.);
    assert_eq!(update(&mut s, &open, json!({"DMXFrom":"7/1"})).unwrap()["valid"], true);
    assert_eq!(s.state().beams[0].intensity, 1.);
    assert!(s.dirty());
    assert!(s.execute("fixture_edit", &json!({"revision":0,"node":open["id"]})).is_err());
    s.execute("fixture_undo", &json!({})).unwrap();
    assert!(!s.dirty());
    assert_eq!(s.state().beams[0].intensity, 0.);
    s.execute("fixture_redo", &json!({})).unwrap();
    assert_eq!(s.state().beams[0].intensity, 1.);
    assert!(s.execute("fixture_new", &json!({"template":"moving_head"})).is_err());
}

#[test]
fn geometry_changes_move_lens_and_invalid_edits_are_atomic() {
    let mut s = Session::demo();
    let beam = node(&mut s, "Beam", "Beam");
    let old = s.state().beams[0].origin;
    update(&mut s, &beam, json!({"Position":"{1,0,0,0}{0,1,0,0}{0,0,1,-0.23}{0,0,0,1}","BeamAngle":"32"})).unwrap();
    assert!((s.state().beams[0].origin.z - old.z + 60.).abs() < 0.1);
    assert!(update(&mut s, &beam, json!({"BeamAngle":"NaN"})).is_err());
    assert_eq!(s.state().beams[0].angle_deg, 32.);
}

#[test]
fn mode_copy_and_collision_check() {
    let mut s = Session::demo();
    let m = node(&mut s, "DMXMode", "Standard");
    s.execute("fixture_edit", &json!({"node":m["id"],"action":"duplicate","attributes":{"Name":"Tour"}})).unwrap();
    s.select("Tour").unwrap();
    let channel = node(&mut s, "DMXChannel", "");
    update(&mut s, &channel, json!({"Offset":"3,4"})).unwrap();
    assert!(!s.errors().is_empty());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.gdtf");
    assert!(s.export(&path, false).is_err());
    assert!(!path.exists());
    s.execute("fixture_undo", &json!({})).unwrap();
    s.export(&path, false).unwrap();
    assert!(s.export(&path, false).is_err());
    assert!(Session::load(&std::fs::read(path).unwrap()).unwrap().file.fixture.mode("Tour").is_some());
}

#[test]
fn opaque_files_and_unknown_elements_survive() {
    let s = Session::demo();
    let xml = std::str::from_utf8(s.file.archive.get("description.xml").unwrap())
        .unwrap()
        .replace("</FixtureType>", r#"<!-- comment --><vendor:Data xmlns:vendor="urn:test" Extra='1'/></FixtureType>"#);
    let mut writer = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in [("description.xml", xml.as_bytes()), ("vendor/payload.bin", &[0u8, 255, 42] as &[u8])] {
        writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(data).unwrap();
    }
    let bytes = writer.finish().unwrap().into_inner();
    let mut s = Session::load(&bytes).unwrap();
    let profile = node(&mut s, "FixtureType", "");
    update(&mut s, &profile, json!({"Name":"A & B \"ø\""})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.gdtf");
    s.export(&path, false).unwrap();
    let copy = Session::load(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(copy.file.fixture.name, "A & B \"ø\"");
    assert_eq!(copy.file.archive.get("vendor/payload.bin").unwrap(), [0, 255, 42]);
    let expected = xml.replacen("Name=\"Bench Spot\"", "Name=\"A &amp; B &quot;ø&quot;\"", 1);
    assert_eq!(copy.file.archive.get("description.xml").unwrap(), expected.as_bytes());
}

#[test]
fn templates_are_distinct_and_can_be_exported() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::demo();
    for template in ["moving_head", "dimmer", "spectrum"] {
        let id = s.file.fixture.fixture_type_id.clone();
        s.execute("fixture_new", &json!({"template":template})).unwrap();
        assert_ne!(id, s.file.fixture.fixture_type_id);
        assert!(s.dirty());
        s.export(&dir.path().join(format!("{template}.gdtf")), false).unwrap();
        assert!(!s.dirty());
        let profile = node(&mut s, "FixtureType", "");
        update(&mut s, &profile, json!({"Description":"Custom profile"})).unwrap();
        assert!(s.dirty());
        s.execute("fixture_undo", &json!({})).unwrap();
        assert!(!s.dirty());
    }
}

#[test]
#[ignore = "local GDTF corpus"]
fn local_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let mut loaded = 0;
    for entry in std::fs::read_dir("../../testdata/private/gdtf").into_iter().flatten().flatten() {
        if !entry.path().extension().is_some_and(|s| s.eq_ignore_ascii_case("gdtf")) {
            continue;
        }
        let mut s = Session::load(&std::fs::read(entry.path()).unwrap()).unwrap();
        loaded += 1;
        assert!(s.errors().is_empty(), "profile {loaded} has blocking issues");
        let profile = node(&mut s, "FixtureType", "");
        update(&mut s, &profile, json!({"Description":"Round trip test"})).unwrap();
        let path = dir.path().join(format!("{loaded}.gdtf"));
        s.export(&path, false).unwrap();
        let reloaded = Session::load(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(reloaded.file.fixture.description, "Round trip test");
    }
}

#[test]
fn add_a_mode_and_channel_then_rename_targets() {
    let mut s = Session::demo();
    let modes = node(&mut s, "DMXModes", "");
    let add=s.execute("fixture_edit",&json!({"action":"add","node":modes["id"],"tag":"DMXMode","attributes":{"Name":"Single","Geometry":"Base"}})).unwrap();
    assert_eq!(add["valid"], false);
    s.select("Single").unwrap();
    let tree = s.execute("fixture_tree", &json!({"tag":"DMXChannels"})).unwrap();
    let container = tree["nodes"].as_array().unwrap().last().unwrap();
    let add=s.execute("fixture_edit",&json!({"action":"add","node":container["id"],"tag":"DMXChannel","attributes":{"Offset":"1","DMXBreak":"1","Geometry":"Beam","Attribute":"Dimmer"}})).unwrap();
    assert_eq!(add["valid"], true);
    assert_eq!(s.frame, vec![vec![255]]);
    let beam = node(&mut s, "Beam", "Beam");
    update(&mut s, &beam, json!({"Name":"Lens"})).unwrap();
    let ch = &s.file.fixture.mode("Single").unwrap().channels[0];
    assert_eq!(ch.initial_function.as_deref(), Some("Lens_Dimmer.Dimmer.Dimmer 1"));
    assert_eq!(ch.geometry, "Lens");
    assert!(s.errors().is_empty());
    let function = node(&mut s, "ChannelFunction", "Dimmer 1");
    s.execute("fixture_edit", &json!({"action":"remove","node":function["id"]})).unwrap();
    assert!(!s.errors().is_empty());
}

#[test]
fn pivot_keeps_neutral_mesh_and_changes_tilt_motion_in_one_edit() {
    let mut s = Session::demo();
    let head = node(&mut s, "Axis", "Head");
    let joint = head["id"].as_u64().unwrap() as usize;
    let original = s.file.archive.get("description.xml").unwrap().to_vec();
    let neutral = s.state().beams[0].origin;
    let housing = s.runtime.mesh.parts.iter().find(|p| p.instance.name == "Head").unwrap().instance.world;
    s.set(1, 65535).unwrap();
    let tilted = s.state().beams[0].origin;
    let shift = json!({"node":joint,"axis":"z","move_mm":40.0,"pivot":true,"revision":0});
    assert_eq!(s.execute("fixture_transform", &shift).unwrap()["valid"], true);
    assert!((s.state().beams[0].origin - tilted).length() > 60.);
    assert!(s.execute("fixture_transform", &shift).is_err());
    let corrected = s.runtime.mesh.parts.iter().find(|p| p.instance.model.as_deref() == Some("HeadModel")).unwrap();
    assert!(corrected.instance.world.abs_diff_eq(housing, 0.001));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pivot.gdtf");
    s.export(&path, false).unwrap();
    let mut reload = Session::load(&std::fs::read(path).unwrap()).unwrap();
    assert!(reload.state().beams[0].origin.abs_diff_eq(neutral, 0.01));
    reload.set(1, 65535).unwrap();
    assert!(reload.state().beams[0].origin.abs_diff_eq(s.state().beams[0].origin, 0.01));
    s.execute("fixture_undo", &json!({})).unwrap();
    assert_eq!(s.file.archive.get("description.xml").unwrap(), original);
    assert!(!s.can_undo());
    s.execute("fixture_redo", &json!({})).unwrap();
    s.execute("fixture_transform", &json!({"node":joint,"axis":"y","rotate_deg":25.0,"pivot":true})).unwrap();
    assert!(
        s.runtime
            .mesh
            .parts
            .iter()
            .find(|p| p.instance.model.as_deref() == Some("HeadModel"))
            .unwrap()
            .instance
            .world
            .abs_diff_eq(housing, 0.001)
    );
    assert_eq!(s.runtime.mesh.parts.iter().filter(|p| p.instance.name.starts_with("Head housing")).count(), 1);
}

#[test]
fn local_transforms_follow_the_parent_and_reject_invalid_targets() {
    let mut s = Session::demo();
    let beam = node(&mut s, "Beam", "Beam");
    let id = &beam["id"];
    for invalid in [
        json!({"node":id,"axis":"x","pivot":true,"move_mm":12}),
        json!({"node":id,"axis":"x","rotate_deg":45,"move_mm":12}),
        json!({"node":1,"axis":"x","move_mm":12}),
    ] {
        assert!(s.execute("fixture_transform", &invalid).is_err());
    }
    assert!(!s.dirty());
    s.set(0, 65535).unwrap();
    let before = s.state().beams[0].clone();
    s.execute("fixture_transform", &json!({"node":id,"axis":"x","move_mm":15})).unwrap();
    assert!((s.state().beams[0].origin - before.origin).abs_diff_eq(glam::Vec3::NEG_Y * 15., 0.01));
    s.execute("fixture_transform", &json!({"node":id,"axis":"x","rotate_deg":90})).unwrap();
    assert!(s.state().beams[0].direction.abs_diff_eq(glam::Vec3::X, 0.001));
}

#[test]
fn edit_one_pixel_without_moving_the_shared_definition() {
    let mut s = Session::load(include_bytes!("../../../testdata/gdtf/StageCraft Demo@Pixel Bar 8.gdtf")).unwrap();
    let pixel = node(&mut s, "GeometryReference", "Pixel 3");
    let before = s.state().beams;
    assert_eq!(before.len(), 8);
    s.execute("fixture_transform", &json!({"node":pixel["id"],"axis":"z","move_mm":12})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bar.gdtf");
    s.export(&path, false).unwrap();
    let after = Session::load(&std::fs::read(path).unwrap()).unwrap().state().beams;
    for (i, (a, b)) in before.iter().zip(after).enumerate() {
        let offset = if i == 2 { 12. } else { 0. };
        assert!((b.origin - a.origin).abs_diff_eq(glam::Vec3::Z * offset, 0.001));
    }
}
