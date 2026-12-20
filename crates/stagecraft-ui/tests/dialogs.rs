//! File dialogs never block the frame: a request is queued, shown after the frame and
//! answered on a later one (craft-dialogs, answered here by an override).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use craft_dialogs::{Answer, MessageResult, Request};
use serde_json::json;
use stagecraft_core::Engine;
use stagecraft_ui::Studio;
use stagecraft_ui::state::FileRequest;

/// One frame of the app's dialog handling, without a window.
fn frame(s: &mut Studio) {
    s.file_dialogs();
    s.dialogs.show_pending::<eframe::Frame>(None);
}

fn answer_with(s: &mut Studio, answers: Vec<Answer>) -> Rc<RefCell<Vec<Request>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let mut answers = answers.into_iter();
    s.dialogs.set_override(Some(Box::new(move |r: &Request| {
        log.borrow_mut().push(r.clone());
        answers.next().unwrap_or(Answer::Cancelled)
    })));
    seen
}

fn saved_doc(dir: &std::path::Path) -> PathBuf {
    let mut e = Engine::new();
    e.execute("layer.create", json!({ "name": "From disk" })).unwrap();
    let path = dir.join("a.stagecraft");
    e.execute("doc.save", json!({ "path": path })).unwrap();
    path
}

#[test]
fn open_is_answered_on_a_later_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_doc(dir.path());
    let mut s = Studio::new(Engine::new());
    let seen = answer_with(&mut s, vec![Answer::Paths(vec![path.clone()])]);
    s.ui.file_request = Some(FileRequest::Open);
    s.file_dialogs();
    assert!(seen.borrow().is_empty(), "nothing shows inside the frame");
    assert_eq!(s.dialogs.queued(), 1);
    s.dialogs.show_pending::<eframe::Frame>(None);
    frame(&mut s);
    assert_eq!(s.engine.path(), Some(&path));
    assert!(s.engine.doc().layers.values().any(|l| l.name == "From disk"));
    let Request::File(d) = &seen.borrow()[0] else { panic!("a file dialog") };
    assert_eq!(d.filters[0].extensions, ["stagecraft"]);
}

#[test]
fn unsaved_changes_ask_first_and_cancel_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved_doc(dir.path());
    let mut s = Studio::new(Engine::new());
    s.ui.native_dialogs = true;
    s.run("layer.create", json!({ "name": "Unsaved" })).unwrap();
    let seen = answer_with(&mut s, vec![Answer::Message(MessageResult::Cancel)]);
    s.ui.file_request = Some(FileRequest::Open);
    for _ in 0..3 {
        frame(&mut s);
    }
    assert_eq!(seen.borrow().len(), 1);
    assert!(matches!(seen.borrow()[0], Request::Message(_)));
    assert!(s.engine.doc().layers.values().any(|l| l.name == "Unsaved"));

    // Discard goes on to the file dialog, then opens.
    let seen = answer_with(
        &mut s,
        vec![Answer::Message(MessageResult::Custom("Discard Changes".into())), Answer::Paths(vec![path.clone()])],
    );
    s.ui.file_request = Some(FileRequest::Open);
    for _ in 0..4 {
        frame(&mut s);
    }
    assert_eq!(seen.borrow().len(), 2);
    assert_eq!(s.engine.path(), Some(&path));
}

#[test]
fn new_with_changes_asks_and_discard_continues() {
    let mut s = Studio::new(Engine::new());
    s.ui.native_dialogs = true;
    s.run("layer.create", json!({ "name": "Unsaved" })).unwrap();
    answer_with(&mut s, vec![Answer::Message(MessageResult::Custom("Discard Changes".into()))]);
    stagecraft_ui::panels::new_document(&mut s);
    assert!(s.engine.doc().layers.values().any(|l| l.name == "Unsaved"), "not before the answer");
    for _ in 0..3 {
        frame(&mut s);
    }
    assert!(!s.engine.doc().layers.values().any(|l| l.name == "Unsaved"));
}

#[test]
fn every_request_has_a_dialog_and_cancel_does_nothing() {
    for req in [
        FileRequest::SaveAs,
        FileRequest::ExportPdf,
        FileRequest::Logo,
        FileRequest::ImportGdtf,
        FileRequest::ImportMvr,
        FileRequest::ExportMvr,
        FileRequest::ImportModel,
        FileRequest::ImportUnderlay,
    ] {
        let mut s = Studio::new(Engine::new());
        let seen = answer_with(&mut s, vec![]);
        s.ui.file_request = Some(req.clone());
        frame(&mut s);
        frame(&mut s);
        assert_eq!(seen.borrow().len(), 1, "{req:?}");
        assert!(s.ui.status.is_none(), "{req:?}: {:?}", s.ui.status);
    }
}

#[test]
fn unavailable_is_an_error() {
    let mut s = Studio::new(Engine::new());
    answer_with(&mut s, vec![Answer::Unavailable("no window".into())]);
    s.ui.file_request = Some(FileRequest::ImportMvr);
    frame(&mut s);
    frame(&mut s);
    let (text, error) = s.ui.status.clone().unwrap();
    assert!(error && text.contains("no window"), "{text}");
}

fn unsaved() -> Studio {
    let mut s = Studio::new(Engine::new());
    s.ui.native_dialogs = true;
    s.run("layer.create", json!({"name":"Unsaved"})).unwrap();
    s
}
fn action(label: &str) -> Answer {
    Answer::Message(MessageResult::Custom(label.into()))
}

#[test]
fn cancel_is_safe_for_every_document_transition() {
    for req in [
        FileRequest::Quit,
        FileRequest::Close,
        FileRequest::New,
        FileRequest::Open,
        FileRequest::OpenPath("other.stagecraft".into()),
    ] {
        let mut s = unsaved();
        let log = answer_with(&mut s, vec![action("Cancel")]);
        s.ui.file_request = Some(req);
        for _ in 0..4 {
            frame(&mut s);
        }
        assert!(s.engine.dirty() && !s.ui.quit_confirmed);
        assert_eq!(log.borrow().len(), 1);
        let Request::Message(m) = &log.borrow()[0] else { panic!() };
        assert!(m.title.contains("Untitled"));
        assert_eq!(
            m.buttons,
            craft_dialogs::MessageButtons::YesNoCancelCustom("Save".into(), "Discard Changes".into(), "Cancel".into())
        );
    }
}

#[test]
fn quit_waits_for_a_successful_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.stagecraft");
    for (answer, ok) in [
        (Answer::Cancelled, false),
        (Answer::Paths(vec![dir.path().join("missing/blocked.stagecraft")]), false),
        (Answer::Paths(vec![path.clone()]), true),
    ] {
        let mut s = unsaved();
        let log = answer_with(&mut s, vec![action("Save"), answer]);
        s.ui.file_request = Some(FileRequest::Quit);
        frame(&mut s);
        frame(&mut s);
        assert!(!s.ui.quit_confirmed);
        frame(&mut s);
        assert_eq!(log.borrow().len(), 2);
        assert_eq!(s.ui.quit_confirmed, ok);
        assert_eq!(s.engine.dirty(), !ok);
        assert_eq!(path.exists(), ok);
    }
    assert!(Engine::open(path).unwrap().doc().layers.values().any(|l| l.name == "Unsaved"));
}

#[test]
fn save_before_open_writes_original_then_switches_documents() {
    let dir = tempfile::tempdir().unwrap();
    let original = saved_doc(dir.path());
    let other = dir.path().join("other.stagecraft");
    std::fs::copy(&original, &other).unwrap();
    let mut s = Studio::new(Engine::open(original.clone()).unwrap());
    s.ui.native_dialogs = true;
    s.run("layer.create", json!({"name":"Last edit"})).unwrap();
    let log = answer_with(&mut s, vec![action("Save")]);
    s.ui.file_request = Some(FileRequest::OpenPath(other.clone()));
    for _ in 0..4 {
        frame(&mut s);
    }
    assert_eq!(log.borrow().len(), 1);
    let Request::Message(m) = &log.borrow()[0] else { panic!() };
    assert!(m.title.contains("a.stagecraft"));
    assert_eq!(s.engine.path(), Some(&other));
    assert!(!s.engine.doc().layers.values().any(|l| l.name == "Last edit"));
    assert!(Engine::open(original).unwrap().doc().layers.values().any(|l| l.name == "Last edit"));
}

#[test]
fn pdf_folder_follows_project_and_only_successful_exports() {
    let dir = tempfile::tempdir().unwrap();
    let project = saved_doc(dir.path());
    let plans = dir.path().join("Pläne");
    let other = dir.path().join("Press");
    std::fs::create_dir(&plans).unwrap();
    std::fs::create_dir(&other).unwrap();
    let mut s = Studio::new(Engine::open(project).unwrap());
    s.run("sheet.create", json!({})).unwrap();
    let seen = answer_with(
        &mut s,
        vec![
            Answer::Paths(vec![other.join("test.pdf")]),
            Answer::Cancelled,
            Answer::Paths(vec![dir.path().join("missing/failed.pdf")]),
            Answer::Cancelled,
            Answer::Cancelled,
        ],
    );
    for _ in 0..4 {
        s.ui.file_request = Some(FileRequest::ExportPdf);
        frame(&mut s);
        frame(&mut s);
    }
    assert!(other.join("test.pdf").is_file());
    s.run("doc.save", json!({"path":dir.path().join("second.stagecraft")})).unwrap();
    s.ui.file_request = Some(FileRequest::ExportPdf);
    frame(&mut s);
    for (req, expected) in seen.borrow().iter().zip([&plans, &other, &other, &other, &plans]) {
        let Request::File(d) = req else { panic!() };
        assert_eq!(d.directory.as_ref().unwrap().canonicalize().unwrap(), expected.canonicalize().unwrap());
    }
    assert_eq!(seen.borrow().len(), 5);
}
