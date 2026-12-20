//! File and message dialogs through `craft-dialogs`: a [`FileRequest`] is queued, the native
//! dialog shows after the frame and its answer arrives on a later frame, where the matching
//! command runs. Nothing blocks inside `App::ui`: a modal AppKit loop there let winit re-enter
//! its event handler (a file dragged over the window) and abort the app.

use std::path::{Path, PathBuf};

use craft_dialogs::{Answer, Dialogs, FileDialog, Message, MessageButtons, MessageLevel, MessageResult};
use serde_json::{Value, json};

use crate::app::Studio;
use crate::i18n::{t, tf};
use crate::state::FileRequest;

/// What to do with a dialog's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    /// Decide how to handle the open document before continuing.
    Unsaved(FileRequest),
    /// Untitled document. Resume only once the chosen file was written.
    SaveThen(FileRequest),
    Revert,
    /// A file dialog; the paths go to the request's command.
    File(FileRequest),
    /// "Restore the unsaved changes?" for an autosaved copy a crashed instance left.
    Recover(crate::recovery::Found),
}

/// The dialog queue. The app gives it a wake-up that repaints; tests answer through
/// [`Dialogs::set_override`].
pub fn queue() -> Dialogs<Then> {
    Dialogs::new(craft_dialogs::Wake::none())
}

fn save_dialog(stem: &str) -> FileDialog {
    FileDialog::save().filter("StageCraft", &["stagecraft"]).file_name(format!("{stem}.stagecraft"))
}

fn project_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

impl Studio {
    fn pdf_folder(&self) -> Option<PathBuf> {
        let project = project_key(self.engine.path()?);
        if let Some((_, dir)) =
            self.prefs.get().files.pdf_folders.iter().find(|(key, dir)| key == &project && dir.is_dir())
        {
            return Some(dir.clone());
        }
        let parent = project.parent()?;
        let plans = parent.join("Pläne");
        Some(if plans.is_dir() { plans } else { parent.to_owned() })
    }

    fn remember_pdf_folder(&mut self, path: &Path) {
        let Some(project) = self.engine.path().map(|p| project_key(p)) else { return };
        let Some(folder) = project_key(path).parent().map(Path::to_owned) else { return };
        self.prefs.update(|prefs| {
            let folders = &mut prefs.files.pdf_folders;
            folders.retain(|(key, _)| key != &project);
            folders.insert(0, (project, folder));
            folders.truncate(100);
        });
    }

    /// Queue the pending [`FileRequest`] and act on answers that arrived. The app calls this
    /// every frame, then `dialogs.show_pending(window)`.
    pub fn file_dialogs(&mut self) {
        for (then, answer) in self.dialogs.take_answers() {
            match (then, answer) {
                (Then::Unsaved(req), Answer::Message(answer)) => match answer {
                    MessageResult::Custom(label) if label == t("dialog.discard") => self.proceed(req),
                    MessageResult::No => self.proceed(req),
                    MessageResult::Custom(label) if label == t("menu.save") => self.save_then(req),
                    MessageResult::Yes => self.save_then(req),
                    _ => {}
                },
                (Then::SaveThen(req), Answer::Paths(paths)) if paths.len() == 1 => {
                    if self.run("doc.save", json!({"path":paths[0]})).is_ok() {
                        self.proceed(req);
                    }
                }
                (Then::Revert, Answer::Message(answer)) => {
                    if matches!(answer, MessageResult::Ok)
                        || matches!(answer,MessageResult::Custom(label) if label==t("dialog.revert.action"))
                    {
                        self.proceed(FileRequest::Revert);
                    }
                }
                (Then::File(req), Answer::Paths(paths)) if !paths.is_empty() => self.answered(req, paths),
                (Then::Recover(found), Answer::Message(answer)) => {
                    if matches!(answer, MessageResult::Yes | MessageResult::Ok)
                        || matches!(&answer,MessageResult::Custom(label) if label==t("dialog.restore"))
                    {
                        let args =
                            json!({ "path": found.copy, "discard": true, "restore": true, "file": found.entry.file });
                        if self.run("doc.open", args).is_ok() {
                            self.ui.info(t("status.recovered"));
                            found.discard();
                        }
                    } else if matches!(answer, MessageResult::No)
                        || matches!(&answer,MessageResult::Custom(label) if label==t("dialog.discard"))
                    {
                        found.discard();
                    }
                }
                (_, Answer::Unavailable(why)) => self.ui.error(tf("status.dialog_unavailable", &[("why", &why)])),
                _ => {}
            }
        }
        let Some(req) = self.ui.file_request.take() else { return };
        // Opening the file that is open, unchanged, is nothing to do (Finder, Open Recent).
        if let FileRequest::OpenPath(p) = &req
            && !self.engine.dirty()
            && self.engine.path().is_some_and(|open| same_file(open, p))
        {
            return;
        }
        let discards = matches!(
            req,
            FileRequest::Open
                | FileRequest::OpenPath(_)
                | FileRequest::New
                | FileRequest::Close
                | FileRequest::Revert
                | FileRequest::Quit
        );
        if discards && self.engine.dirty() && self.ui.native_dialogs {
            let file = self
                .engine
                .path()
                .and_then(|path| path.file_name())
                .map_or_else(|| t("app.untitled").to_owned(), |name| name.to_string_lossy().into_owned());
            let title = match req {
                FileRequest::New => "dialog.new.title",
                FileRequest::Open | FileRequest::OpenPath(_) => "dialog.open.title",
                FileRequest::Quit => "dialog.quit.title",
                FileRequest::Revert => "dialog.revert.title",
                _ => "dialog.close.title",
            };
            let cancel = t("design.cancel").to_owned();
            let (buttons, then) = if matches!(req, FileRequest::Revert) {
                (MessageButtons::OkCancelCustom(t("dialog.revert.action").into(), cancel), Then::Revert)
            } else {
                (
                    MessageButtons::YesNoCancelCustom(t("menu.save").into(), t("dialog.discard").into(), cancel),
                    Then::Unsaved(req),
                )
            };
            self.dialogs.ask_message(
                Message {
                    level: MessageLevel::Warning,
                    title: tf(title, &[("file", &file)]),
                    description: t("dialog.unsaved.text").into(),
                    buttons,
                },
                then,
            );
        } else {
            self.proceed(req);
        }
    }

    fn save_then(&mut self, req: FileRequest) {
        if self.engine.path().is_none() {
            self.dialogs.ask(save_dialog(t("app.untitled")), Then::SaveThen(req));
        } else if self.run("doc.save", Value::Null).is_ok() {
            self.proceed(req);
        }
    }

    /// Ask whether to restore the newest copy a crashed instance left behind.
    pub fn offer_recovery(&mut self, found: Vec<crate::recovery::Found>) {
        let Some(newest) = found.into_iter().next() else { return };
        let name = newest
            .entry
            .file
            .as_ref()
            .and_then(|f| f.file_name())
            .map_or_else(|| t("app.untitled").to_owned(), |n| n.to_string_lossy().into_owned());
        let message = Message {
            level: MessageLevel::Warning,
            title: t("dialog.recover.title").to_owned(),
            description: tf("dialog.recover.text", &[("file", &name)]),
            buttons: MessageButtons::YesNoCancelCustom(
                t("dialog.restore").into(),
                t("dialog.discard").into(),
                t("design.cancel").into(),
            ),
        };
        self.dialogs.ask_message(message, Then::Recover(newest));
    }

    /// Show the request's file dialog (or, for New, just do it).
    fn proceed(&mut self, req: FileRequest) {
        let stem = |s: &Studio, default: &str| {
            s.engine
                .path()
                .and_then(|p| p.file_stem())
                .map_or_else(|| default.to_owned(), |n| n.to_string_lossy().into_owned())
        };
        let dialog = match req {
            FileRequest::New | FileRequest::Close => {
                let _ = self.run("doc.new", json!({ "discard": true }));
                return;
            }
            FileRequest::OpenPath(path) => {
                self.open_document(&path);
                return;
            }
            FileRequest::Revert => {
                if let Some(path) = self.engine.path().cloned() {
                    self.open_document(&path);
                }
                return;
            }
            FileRequest::ExportSvg => {
                let doc = self.engine.doc();
                let Some(sheet) = crate::sheets::current(doc, &self.ui.sheets).and_then(|id| doc.sheets.get(&id))
                else {
                    self.ui.error(t("palette.need.sheets"));
                    return;
                };
                let name = if sheet.number.is_empty() { sheet.name.clone() } else { sheet.number.clone() };
                FileDialog::save().filter("SVG", &["svg"]).file_name(format!("{} {name}.svg", stem(self, "Sheet")))
            }
            FileRequest::Quit => {
                // The app sees the flag and closes the window on its next frame.
                self.ui.quit_confirmed = true;
                return;
            }
            FileRequest::Open => FileDialog::open().filter("StageCraft", &["stagecraft"]),
            FileRequest::SaveAs => save_dialog(&stem(self, t("app.untitled"))),
            FileRequest::ExportPdf => {
                let save =
                    FileDialog::save().filter("PDF", &["pdf"]).file_name(format!("{}.pdf", stem(self, "Sheets")));
                if let Some(dir) = self.pdf_folder() { save.directory(dir) } else { save }
            }
            FileRequest::ImportSet(_) => FileDialog::open().filter("StageCraft set", &["json"]),
            FileRequest::ExportSet(_) => {
                FileDialog::save().filter("StageCraft set", &["json"]).file_name("assembly.json")
            }
            FileRequest::ExportMaterials(_) => {
                FileDialog::save().filter("CSV", &["csv"]).file_name(format!("{}-materials.csv", stem(self, "Design")))
            }
            FileRequest::ExportMvr => {
                FileDialog::save().filter("MVR", &["mvr"]).file_name(format!("{}.mvr", stem(self, "Untitled")))
            }
            FileRequest::ImportGdtf => FileDialog::open_many().filter("GDTF", &["gdtf"]),
            FileRequest::ImportMvr => FileDialog::open().filter("MVR", &["mvr"]),
            FileRequest::ImportModel => FileDialog::open().filter("3D model", MODEL_EXTENSIONS),
            FileRequest::ImportUnderlay => FileDialog::open().filter("Drawing", UNDERLAY_EXTENSIONS),
            FileRequest::BeautyShot(..) => {
                FileDialog::open().filter("BeamCraft / PNG / JPEG", &["beamcraft", "png", "jpg", "jpeg"])
            }
            FileRequest::Logo => FileDialog::open().filter("Image", &["png", "jpg", "jpeg"]),
        };
        self.dialogs.ask(dialog, Then::File(req));
    }

    /// Open a `.stagecraft` file, dropping unsaved changes (the caller asked). A file that
    /// is gone leaves the recent files.
    pub fn open_document(&mut self, path: &Path) {
        if self.run("doc.open", json!({ "path": path, "discard": true })).is_err() && !path.exists() {
            self.ui.recent_files.retain(|p| p != path);
        }
    }

    /// Open or import files by their extension, as a drop on the window or the Finder hands
    /// them over: a `.stagecraft` file opens (the last one, asking about unsaved changes
    /// first), `.mvr` and 3D models are imported into the document, `.gdtf` files go to the
    /// library, drawings become underlays.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let mut gdtf = Vec::new();
        for path in paths {
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            match ext.as_str() {
                "stagecraft" => self.ui.file_request = Some(FileRequest::OpenPath(path)),
                "gdtf" => gdtf.push(path),
                "mvr" => self.answered(FileRequest::ImportMvr, vec![path]),
                e if MODEL_EXTENSIONS.contains(&e) => self.answered(FileRequest::ImportModel, vec![path]),
                e if UNDERLAY_EXTENSIONS.contains(&e) => self.answered(FileRequest::ImportUnderlay, vec![path]),
                _ => self.ui.error(tf("status.cannot_open", &[("file", &path.display())])),
            }
        }
        if !gdtf.is_empty() {
            self.answered(FileRequest::ImportGdtf, gdtf);
        }
    }

    /// Run the request's command with the chosen paths.
    fn answered(&mut self, req: FileRequest, paths: Vec<PathBuf>) {
        let path = paths[0].clone();
        match req {
            FileRequest::New
            | FileRequest::Quit
            | FileRequest::Close
            | FileRequest::Revert
            | FileRequest::OpenPath(_) => {}
            FileRequest::ExportSvg => {
                let doc = self.engine.doc();
                let Some(sheet) = crate::sheets::current(doc, &self.ui.sheets) else { return };
                if self.run("sheet.export_svg", json!({ "path": path, "sheet": sheet })).is_ok() {
                    self.ui.info(tf("status.exported", &[("path", &path.display())]));
                }
            }
            FileRequest::Open => {
                let _ = self.run("doc.open", json!({ "path": path, "discard": true }));
            }
            FileRequest::SaveAs => {
                if self.run("doc.save", json!({ "path": path })).is_ok() {
                    self.ui.info(t("status.saved"));
                }
            }
            FileRequest::ExportPdf => {
                if self.run("sheet.export_pdf", json!({ "path": path })).is_ok() {
                    self.remember_pdf_folder(&path);
                    self.ui.info(tf("status.exported", &[("path", &path.display())]));
                }
            }
            FileRequest::ImportSet(name) => {
                let _ = self.run("assembly.import", json!({"name":name,"path":path}));
            }
            FileRequest::ExportSet(name) => {
                let _ = self.run("assembly.export", json!({"name":name,"path":path}));
            }
            FileRequest::ExportMaterials(rental) => {
                if self.run("materials.list", json!({"path":path,"source": rental.then_some("rental")})).is_ok() {
                    self.ui.info(tf("status.exported", &[("path", &path.display())]));
                }
            }
            FileRequest::ExportMvr => {
                if self.run("mvr.export", json!({ "path": path })).is_ok() {
                    self.ui.info(tf("status.exported", &[("path", &path.display())]));
                }
            }
            FileRequest::ImportGdtf => {
                let steps: Vec<Value> =
                    paths.iter().map(|p| json!({ "command": "gdtf.import", "args": { "path": p } })).collect();
                if self.run("batch", json!({ "commands": steps })).is_ok() {
                    self.ui.info(tf("library.imported", &[("n", &paths.len())]));
                }
            }
            FileRequest::ImportMvr => {
                if let Ok(r) = self.run("mvr.import", json!({ "path": path })) {
                    self.ui.fit_pending = true;
                    self.ui.view3d.fit_pending = true;
                    let n = |k: &str| r[k].as_u64().unwrap_or(0).to_string();
                    let warnings = r["warnings"].as_array().map_or(0, Vec::len).to_string();
                    self.ui.info(tf(
                        "status.mvr_imported",
                        &[
                            ("fixtures", &n("fixtures")),
                            ("trusses", &n("trusses")),
                            ("models", &n("models")),
                            ("warnings", &warnings),
                        ],
                    ));
                }
            }
            FileRequest::ImportModel => {
                let mut args = json!({ "path": path });
                args["layer"] = self.active_layer_arg();
                if self.run("model.import", args).is_ok() {
                    self.ui.view3d.fit_pending = true;
                }
            }
            FileRequest::ImportUnderlay => {
                if let Ok(r) = self.run("underlay.import", json!({ "path": path })) {
                    self.ui.fit_pending = true;
                    if let Ok(id) = serde_json::from_value::<stagecraft_core::Id>(r["id"].clone()) {
                        let _ = self.run("selection.set", json!({ "ids": [id] }));
                    }
                    self.ui.info(t("status.underlay_imported"));
                }
            }
            FileRequest::BeautyShot(sheet, viewport) => {
                crate::sheets::beauty::start(self, sheet, viewport, path.to_owned())
            }
            FileRequest::Logo => {
                let _ = self.run("doc.set_meta", json!({ "logo_file": path }));
            }
        }
    }
}

/// What File > Import model offers (`model.import` reads all of them).
pub const MODEL_EXTENSIONS: &[&str] = &stagecraft_core::model_file::EXTENSIONS;

/// What File > Import underlay offers.
pub const UNDERLAY_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "pdf", "svg", "dxf", "dwg"];

/// Whether two paths name the same file (the Finder hands over absolute, canonical paths).
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}
