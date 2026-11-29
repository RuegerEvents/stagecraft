//! Files and the edit menu: Open Recent, files handed over by a drop (or the Finder),
//! Close, Revert, copy and paste between documents, Duplicate.

use std::path::{Path, PathBuf};

use craft_menu::{CommandRef, Node};
use serde_json::{Value, json};
use stagecraft_core::Engine;
use stagecraft_ui::Studio;
use stagecraft_ui::state::FileRequest;

/// One frame of what `Studio::show` does with files and dialogs, without a window.
fn frame(s: &mut Studio) {
    let paths = std::mem::take(&mut s.ui.open_queue);
    if !paths.is_empty() {
        s.open_paths(paths);
    }
    s.file_dialogs();
    s.dialogs.show_pending::<eframe::Frame>(None);
}

fn saved(dir: &Path, name: &str, layer: &str) -> PathBuf {
    let mut e = Engine::new();
    e.execute("layer.create", json!({ "name": layer })).unwrap();
    let path = dir.join(name);
    e.execute("doc.save", json!({ "path": path })).unwrap();
    path
}

fn has_layer(s: &Studio, name: &str) -> bool {
    s.engine.doc().layers.values().any(|l| l.name == name)
}

/// The File menu's Open Recent rows: (label, command).
fn open_recent(s: &Studio) -> Vec<(String, CommandRef)> {
    let bar = stagecraft_ui::menu::bar(s);
    let file = &bar.menus[0];
    let rows = file
        .children
        .iter()
        .find_map(|n| match n {
            Node::Submenu { label, children, .. } if label == "Open Recent" => Some(children),
            _ => None,
        })
        .expect("File > Open Recent");
    rows.iter()
        .filter_map(|n| match n {
            Node::Item(i) => Some((i.label.clone(), i.command.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn opened_and_saved_files_are_recent_newest_first_and_reopen_from_the_menu() {
    let dir = tempfile::tempdir().unwrap();
    let a = saved(dir.path(), "a.stagecraft", "Layer A");
    let mut s = Studio::new(Engine::new());
    assert_eq!(open_recent(&s)[0].0, "No Recent Files");

    s.run("doc.open", json!({ "path": a })).unwrap();
    let b = dir.path().join("b.stagecraft");
    s.run("doc.save", json!({ "path": b })).unwrap();
    assert_eq!(s.ui.recent_files, [std::path::absolute(&b).unwrap(), std::path::absolute(&a).unwrap()]);
    let rows = open_recent(&s);
    assert_eq!(rows[0].0, "b.stagecraft");
    assert_eq!(rows[1].0, "a.stagecraft");
    assert_eq!(rows.last().unwrap().1.id, "ui.clear_recent");

    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.close"));
    frame(&mut s);
    assert!(s.engine.path().is_none() && !has_layer(&s, "Layer A"), "File > Close leaves an empty document");

    stagecraft_ui::menu::run(&mut s, &rows[1].1);
    frame(&mut s);
    frame(&mut s);
    assert_eq!(s.engine.path(), Some(&a));
    assert!(has_layer(&s, "Layer A"));
    assert_eq!(s.ui.recent_files[0], std::path::absolute(&a).unwrap(), "used again: first");

    s.run("ui.clear_recent", json!({})).unwrap();
    assert!(s.ui.recent_files.is_empty());
}

#[test]
fn two_files_of_one_name_show_their_folders() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("tour")).unwrap();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let mut s = Studio::new(Engine::new());
    for d in ["tour", "home"] {
        let p = saved(&dir.path().join(d), "show.stagecraft", d);
        s.run("doc.open", json!({ "path": p, "discard": true })).unwrap();
    }
    let labels: Vec<String> = open_recent(&s).into_iter().map(|r| r.0).collect();
    assert_eq!(labels[..2], ["show.stagecraft — home", "show.stagecraft — tour"]);
}

#[test]
fn a_missing_recent_file_is_dropped_with_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let a = saved(dir.path(), "a.stagecraft", "Layer A");
    let mut s = Studio::new(Engine::new());
    s.run("doc.open", json!({ "path": a })).unwrap();
    std::fs::remove_file(&a).unwrap();
    let row = open_recent(&s)[0].1.clone();
    stagecraft_ui::menu::run(&mut s, &row);
    assert!(s.ui.status.as_ref().is_some_and(|(_, err)| *err));
    assert!(s.ui.recent_files.is_empty());
}

#[test]
fn dropped_files_open_or_import_by_their_kind() {
    let dir = tempfile::tempdir().unwrap();
    let doc = saved(dir.path(), "plan.stagecraft", "Dropped");
    let gdtf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gdtf/StageCraft Demo@Spot 300.gdtf");
    let mut s = Studio::new(Engine::new());
    s.run("ui.open_files", json!({ "paths": [gdtf] })).unwrap();
    frame(&mut s);
    assert_eq!(s.engine.doc().fixture_types.len(), 1, "a .gdtf goes to the library");

    // The library import made the document dirty: without native dialogs, the file opens anyway.
    s.run("ui.open_files", json!({ "paths": [doc] })).unwrap();
    frame(&mut s);
    assert!(has_layer(&s, "Dropped"));

    // The open file again, unchanged: nothing happens.
    s.run("layer.create", json!({ "name": "Unsaved" })).unwrap();
    s.run("doc.save", Value::Null).unwrap();
    s.ui.file_request = Some(FileRequest::OpenPath(doc.clone()));
    frame(&mut s);
    assert!(has_layer(&s, "Unsaved"));

    let odd = dir.path().join("notes.txt");
    std::fs::write(&odd, "x").unwrap();
    s.run("ui.open_files", json!({ "paths": [odd] })).unwrap();
    frame(&mut s);
    assert!(s.ui.status.as_ref().is_some_and(|(m, err)| *err && m.contains("notes.txt")));
}

#[test]
fn revert_reads_the_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let a = saved(dir.path(), "a.stagecraft", "Layer A");
    let mut s = Studio::new(Engine::open(&a).unwrap());
    s.run("layer.create", json!({ "name": "Changed" })).unwrap();
    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.revert"));
    frame(&mut s);
    assert!(!has_layer(&s, "Changed") && has_layer(&s, "Layer A"));
    assert!(!s.engine.dirty());
}

fn platform(s: &mut Studio, x: f64) -> stagecraft_core::Id {
    let r =
        s.run("platform.create", json!({ "position": [x, 1000.0, 0.0], "width": 2000, "depth": 1000, "height": 400 }));
    serde_json::from_value(r.unwrap()["id"].clone()).unwrap()
}

#[test]
fn copy_in_one_document_and_paste_in_another() {
    let mut s = Studio::new(Engine::new());
    let id = platform(&mut s, 0.0);
    s.run("selection.set", json!({ "ids": [id] })).unwrap();
    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.copy"));
    assert!(s.ui.clipboard.is_some());

    s.run("doc.new", json!({ "discard": true })).unwrap();
    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.paste"));
    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.paste"));
    let doc = s.engine.doc();
    let xs: Vec<f64> = doc.objects.values().map(|o| o.placement.position[0]).collect();
    assert_eq!(xs.len(), 2);
    assert!(xs.contains(&0.0), "the first paste lands where the copy was: {xs:?}");
    assert!(xs.contains(&s.ui.grid_step), "the second one grid step off: {xs:?}");
    assert_eq!(s.engine.selection().len(), 1, "the pasted copy is selected");

    // Cut: copied, then gone.
    let sel = s.engine.selection().to_vec();
    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.cut"));
    assert_eq!(s.engine.doc().objects.len(), 1);
    assert!(!s.engine.doc().objects.contains_key(&sel[0]));
}

#[test]
fn duplicate_copies_in_place_and_selects_the_copies() {
    let mut s = Studio::new(Engine::new());
    let id = platform(&mut s, 500.0);
    s.run("selection.set", json!({ "ids": [id] })).unwrap();
    stagecraft_ui::menu::run(&mut s, &CommandRef::new("app.duplicate"));
    assert_eq!(s.engine.doc().objects.len(), 2);
    let copy = s.engine.selection()[0];
    assert_ne!(copy, id);
    assert_eq!(s.engine.doc().objects[&copy].placement.position, s.engine.doc().objects[&id].placement.position);
}
