//! An editor opened by StageCraft owns a private draft. Project changes
//! require an explicit request and an acknowledgement for that exact draft.
use crate::{Session, editor::panel::Panel};
use serde_json::{Value, json};
use stagecraft_mvr::link::fixture::{Message, Viewer};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() -> (Message, Vec<u8>) + Send>;

pub struct Project {
    key: String,
    uses: usize,
    tx: Sender<Job>,
    rx: Receiver<Message>,
    seq: u64,
    observed: Option<(u64, bool)>,
    due: Option<Instant>,
    ready: bool,
    applying: bool,
    note: String,
    viewer: Viewer,
}

pub fn open() -> Result<(Session, Project), String> {
    let Some((Message::Open { key, mode, uses }, data)) =
        Message::read(std::io::stdin().lock()).map_err(|e| e.to_string())?
    else {
        return Err("Missing StageCraft profile".into());
    };
    let mut session = Session::load(&data)?;
    if session.mode != mode {
        session.select(&mode)?;
    }
    let (tx, output) = mpsc::channel::<Job>();
    let (input, rx) = mpsc::channel();
    let closed = input.clone();
    std::thread::spawn(move || {
        let mut reader = std::io::stdin().lock();
        while let Ok(Some((message, _))) = Message::read(&mut reader) {
            if input.send(message).is_err() {
                break;
            }
        }
        let _ = input.send(Message::Detach);
    });
    std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        for job in output {
            let (msg, bytes) = job();
            if msg.write(&mut out, &bytes).is_err() {
                break;
            }
        }
        let _ = closed.send(Message::Detach);
    });
    Ok((
        session,
        Project {
            key,
            uses,
            tx,
            rx,
            seq: 0,
            observed: None,
            due: None,
            ready: false,
            applying: false,
            note: String::new(),
            viewer: Viewer::Updating,
        },
    ))
}

impl Project {
    fn send(&self, m: Message) {
        let _ = self.tx.send(Box::new(move || (m, Vec::new())));
    }

    fn can_apply(&self, s: &Session, panel: &Panel) -> bool {
        self.ready
            && self.observed == Some((s.revision, false))
            && !self.applying
            && !panel.modified()
            && panel.original.is_none()
            && s.review.is_none()
    }
    fn apply(&mut self, s: &Session, panel: &Panel) -> Result<(), String> {
        if !self.can_apply(s, panel) {
            return Err("Wait for a validated draft and finish pending edits first.".into());
        }
        self.applying = true;
        self.note = "Updating project…".into();
        self.send(Message::Apply { seq: self.seq });
        Ok(())
    }

    fn tool(&mut self, s: &mut Session, panel: &mut Panel, name: &str, args: &Value) -> Result<Value, String> {
        if self.applying || panel.modified() {
            return Err("Finish the pending edit first.".into());
        }
        match name {
            "project_compare" => {
                let original = args["original"].as_bool().ok_or("Specify original")?;
                panel.original = if original { Some(s.original()?) } else { None };
                Ok(json!({"original":original}))
            }
            "project_apply" => {
                if args["revision"].as_u64() != Some(s.revision) {
                    return Err("Refresh the draft revision before applying.".into());
                }
                self.apply(s, panel)?;
                Ok(json!({"applying":true}))
            }
            "fixture_inspect"
            | "fixture_tree"
            | "fixture_validate"
            | "fixture_transform"
            | "fixture_edit"
            | "fixture_undo"
            | "fixture_redo"
            | "fixture_model_inspect"
            | "fixture_model_propose"
            | "fixture_model_apply"
            | "fixture_model_discard"
            | "fixture_mode"
            | "fixture_set"
            | "fixture_defaults" => s.execute(name, args),
            _ => Err("This action is unavailable on a linked profile.".into()),
        }
    }

    pub(crate) fn poll(
        &mut self,
        ctx: &egui::Context,
        s: &mut Session,
        panel: &mut Panel,
        error: &mut Option<String>,
    ) -> bool {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Message::Focus { mode } => {
                    if s.mode != mode {
                        if self.applying || panel.modified() {
                            *error = Some("Finish the pending edit before switching DMX modes.".into());
                        } else {
                            *error = s.select(&mode).err();
                        }
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Message::Preview { seq, viewer } if seq == self.seq => self.viewer = viewer,
                Message::Feedback { seq, uses, applied, error: problem } if seq == self.seq => {
                    self.uses = uses;
                    self.applying = false;
                    if let Some(reason) = problem {
                        self.ready = false;
                        self.note = reason;
                    } else if applied {
                        s.project_applied();
                        self.ready = false;
                        self.observed = Some((s.revision, false));
                        self.note = "Applied to project".into();
                    } else if self.observed == Some((s.revision, false)) && s.project_changed() {
                        self.ready = true;
                        self.note = "Draft ready".into();
                    } else {
                        self.note = "Project original".into();
                    }
                }
                Message::Tool { request, name, args } => {
                    let value = match self.tool(s, panel, &name, &args) {
                        Ok(result) => json!({"result":result}),
                        Err(reason) => json!({"error":reason}),
                    };
                    let value = if value.to_string().len() > 950_000 {
                        json!({"error":"Result too large. Filter the tree by tag."})
                    } else {
                        value
                    };
                    self.send(Message::Result { request, value });
                }
                Message::Detach => {
                    *error = Some("StageCraft disconnected. You can still export the local draft.".into());
                    return false;
                }
                _ => {}
            }
        }
        ctx.request_repaint_after(Duration::from_millis(80));
        true
    }

    pub(crate) fn bar(&mut self, ui: &mut egui::Ui, s: &Session, panel: &Panel, error: &mut Option<String>) -> bool {
        let mut connected = true;
        egui::Panel::top("stagecraft project").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("StageCraft");
                ui.label(&self.key);
                ui.separator();
                let caption = format!("Apply to project · {} fixtures", self.uses);
                if ui
                    .add_enabled(self.can_apply(s, panel), egui::Button::new(caption))
                    .on_hover_text("Update this type for every fixture in the open project. Undo in StageCraft.")
                    .clicked()
                {
                    *error = self.apply(s, panel).err();
                }
                if ui
                    .add_enabled(!self.applying, egui::Button::new("Disconnect"))
                    .on_hover_text("Restore the project in BeamCraft. Keep editing this copy locally.")
                    .clicked()
                {
                    self.send(Message::Detach);
                    connected = false;
                }
                ui.colored_label(crate::ui::ACCENT, &self.note);
                ui.separator();
                ui.label(match self.viewer {
                    Viewer::Offline => "BeamCraft disconnected",
                    Viewer::Updating => "Updating BeamCraft…",
                    Viewer::Loaded => "Loaded in BeamCraft",
                    Viewer::Missing if self.uses == 0 => "No fixtures in plan",
                    Viewer::Missing => "BeamCraft could not load every fixture",
                    Viewer::Failed => "BeamCraft update failed",
                });
            });
        });
        if self.applying {
            ui.disable();
        }
        connected
    }

    pub(crate) fn sync(&mut self, s: &Session, panel: &Panel) {
        let original = panel.original.is_some();
        if self.applying {
            return;
        }
        if self.observed != Some((s.revision, original)) {
            self.observed = Some((s.revision, original));
            self.ready = false;
            self.note = "Preparing preview…".into();
            self.viewer = Viewer::Updating;
            self.due = Some(Instant::now() + Duration::from_millis(100));
        }
        if self.due.is_none_or(|t| t > Instant::now()) {
            return;
        }
        self.due = None;
        self.seq += 1;
        let seq = self.seq;
        let revision = s.revision;
        if original || !s.project_changed() {
            self.send(Message::Original { seq, revision, reason: None });
        } else if let Some(reason) = s.errors().into_iter().next() {
            self.send(Message::Original { seq, revision, reason: Some(reason) });
        } else {
            let pack = s.project_snapshot();
            let _ = self.tx.send(Box::new(move || match pack() {
                Ok(bytes) => (Message::Draft { seq, revision }, bytes),
                Err(reason) => (Message::Original { seq, revision, reason: Some(reason) }, vec![]),
            }));
        }
    }
}
