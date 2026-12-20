//! Render a saved show in BeamCraft's own process. Once placed, the sheet
//! only needs the embedded image, including for headless PDF/SVG exports.
use super::{Id, Studio, Ui, json, t, widgets};
use crate::dialog_ui;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[derive(serde::Deserialize)]
struct Catalog {
    looks: Vec<String>,
    cameras: Vec<String>,
}

enum Step {
    Choose(Catalog),
    Rendered(tempfile::TempDir),
}

pub(crate) struct Job {
    path: PathBuf,
    sheet: Id,
    viewport: Option<Id>,
    catalog: Option<Catalog>,
    look: Option<String>,
    camera: Option<String>,
    pending: Option<Receiver<Result<Step, String>>>,
}

fn run(path: &Path, request: Option<serde_json::Value>) -> Result<Vec<u8>, String> {
    let program = crate::beamcraft::executable().map_err(|e| e.message)?;
    let mut command = Command::new(program);
    command.arg("--sheet").arg(path);
    if let Some(request) = request {
        command.arg(request.to_string());
    }
    let result = command.output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr);
        return Err(format!("{} {}", t("sheets.beauty.error"), message.trim()));
    }
    Ok(result.stdout)
}

fn worker(f: impl FnOnce() -> Result<Step, String> + Send + 'static) -> Receiver<Result<Step, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}

pub(crate) fn start(s: &mut Studio, sheet: Id, viewport: Option<Id>, path: PathBuf) {
    let mut job = Job { path, sheet, viewport, catalog: None, look: None, camera: None, pending: None };
    if !job.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("beamcraft")) {
        job.place(s, &job.path);
        return;
    }
    let file = job.path.clone();
    job.pending =
        Some(worker(move || serde_json::from_slice(&run(&file, None)?).map(Step::Choose).map_err(|e| e.to_string())));
    s.ui.sheets.beauty = Some(job);
}

impl Job {
    fn place(&self, s: &mut Studio, path: &Path) {
        let Some(sheet) = s.engine.doc().sheets.get(&self.sheet) else { return };
        if let Some(id) = self.viewport {
            if sheet.viewport(id).is_some_and(|v| v.view == super::ViewKind::BeautyShot) {
                let _ = s.run("viewport.update", json!({"viewport":id,"image_file":path}));
            }
            return;
        }
        let name = self
            .look
            .as_deref()
            .or(self.camera.as_deref())
            .or_else(|| self.path.file_stem()?.to_str())
            .unwrap_or(t("sheets.view.beauty"));
        let [w, h] = sheet.size();
        let width = (w * 0.39).min(h * 0.54);
        let height = width * 9. / 16.;
        let [x, y] = [[0.27, 0.72], [0.72, 0.72], [0.27, 0.36], [0.72, 0.36]][sheet.viewports.len() % 4];
        if let Ok(result) = s.run(
            "viewport.create",
            json!({"sheet":self.sheet,"view":"beauty_shot","name":name,
                "position":[w*x,h*y],"scale":1,"crop":[[0.,0.],[width,height]],"image_file":path}),
        ) {
            s.ui.sheets.viewport = serde_json::from_value(result["id"].clone()).ok();
        }
    }

    fn render(&mut self) {
        let file = self.path.clone();
        let look = self.look.clone();
        let camera = self.camera.clone();
        self.pending = Some(worker(move || {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            run(
                &file,
                Some(json!({"path":dir.path().join("BeamCraft.png"),"look":look,"camera":camera,
                "width":1920,"height":1080,"quality":"offline"})),
            )?;
            Ok(Step::Rendered(dir))
        }));
    }
}

fn picker(ui: &mut Ui, label: &str, options: &[String], selected: &mut Option<String>) {
    let field = ui.label(label);
    widgets::combo_w(ui.available_width() - 8., label)
        .selected_text(selected.as_deref().unwrap_or(t("sheets.beauty.saved")))
        .truncate()
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, t("sheets.beauty.saved"));
            for name in options {
                ui.selectable_value(selected, Some(name.clone()), name);
            }
        })
        .response
        .labelled_by(field.id);
}

pub(crate) fn show(ctx: &egui::Context, s: &mut Studio) {
    let Some(mut job) = s.ui.sheets.beauty.take() else { return };
    if let Some(rx) = &job.pending {
        match rx.try_recv() {
            Ok(Ok(Step::Choose(c))) => {
                job.pending = None;
                job.catalog = Some(c);
            }
            Ok(Ok(Step::Rendered(dir))) => {
                job.place(s, &dir.path().join("BeamCraft.png"));
                return;
            }
            Ok(Err(message)) => {
                s.ui.error(message);
                return;
            }
            Err(TryRecvError::Disconnected) => {
                s.ui.error(t("sheets.beauty.error"));
                return;
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(80)),
        }
    }
    let close = dialog_ui::modal(ctx, "sheet_beauty", t("sheets.view.beauty"), "camera", |ui| {
        ui.add(egui::Label::new(job.path.file_name().unwrap_or_default().to_string_lossy()).truncate());
        if job.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t(if job.catalog.is_none() { "sheets.beauty.loading" } else { "sheets.beauty.render" }));
            });
            dialog_ui::cancel(ui);
        } else if let Some(c) = &job.catalog {
            ui.weak(t("sheets.beauty.source"));
            ui.add_space(6.);
            picker(ui, t("sheets.beauty.look"), &c.looks, &mut job.look);
            picker(ui, t("sheets.beauty.camera"), &c.cameras, &mut job.camera);
            if dialog_ui::actions(ui, t("sheets.beauty.place"), true, false) {
                job.render();
                ctx.request_repaint();
            }
        }
    });
    if !close {
        s.ui.sheets.beauty = Some(job);
    }
}
