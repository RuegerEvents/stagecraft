//! One private child connection per open plan. The main thread only clones the
//! persistent document and polls acknowledgements. At most one export is in
//! flight. Edits made during export are coalesced into the next snapshot.
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stagecraft_core::{CmdError, CmdResult, Document, Engine, Id};
use stagecraft_mvr::link::{self, Ack, Camera, Header, fixture::Viewer};

use crate::commands::UiCtx;
use crate::i18n::{t, tf};
use crate::{Studio, UiState};

struct Snapshot {
    doc: Document,
    hidden_tags: BTreeSet<Id>,
    header: Header,
}

impl Snapshot {
    fn write(mut self, out: &mut impl std::io::Write) -> Result<(), String> {
        for o in self.doc.objects.values() {
            if self.doc.layers.get(&o.layer).is_some_and(|l| !l.visible)
                || o.tags.iter().any(|tag| self.hidden_tags.contains(tag))
            {
                self.header.hidden.push(o.id);
            }
        }
        let (bytes, summary) = stagecraft_core::mvr::export(&self.doc).map_err(|e| e.message)?;
        if let Some(warnings) = summary["warnings"].as_array() {
            self.header.warnings.extend(warnings.iter().filter_map(|v| v.as_str().map(str::to_owned)));
        }
        link::write_scene(out, &self.header, &bytes).map_err(|e| e.to_string())
    }
}

enum Event {
    Applied(Ack),
    Failed(String),
    Closed,
}

pub(crate) struct Link {
    pid: u32,
    jobs: Sender<Snapshot>,
    events: Receiver<Event>,
    revision: u64,
    busy: bool,
    pending: Option<Instant>,
    focus: bool,
    key: String,
    last: Option<Ack>,
    error: Option<String>,
    journal: usize,
    path: Option<PathBuf>,
    hidden_tags: BTreeSet<Id>,
}

pub(crate) fn executable() -> Result<PathBuf, CmdError> {
    let program = match std::env::var_os("STAGECRAFT_BEAMCRAFT") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .map_err(|e| CmdError::io(e.to_string()))?
            .with_file_name(format!("beamcraft{}", std::env::consts::EXE_SUFFIX)),
    };
    if !program.is_absolute() || !program.is_file() {
        return Err(CmdError::io(t("beamcraft.missing")));
    }
    Ok(program)
}

impl Link {
    fn start(engine: &Engine) -> Result<Self, CmdError> {
        let mut child = Command::new(executable()?)
            .arg("--stagecraft-link")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| CmdError::io(e.to_string()))?;
        let pid = child.id();
        let mut out = child.stdin.take().unwrap();
        let mut input = child.stdout.take().unwrap();
        let (jobs, rx) = mpsc::channel::<Snapshot>();
        let (tx, events) = mpsc::channel();
        let results = tx.clone();
        std::thread::spawn(move || {
            while let Ok(ack) = link::read_ack(&mut input) {
                if ack.revision == 0 || results.send(Event::Applied(ack)).is_err() {
                    break;
                }
            }
            let _ = results.send(Event::Closed);
            // BeamCraft keeps running independently after we close its stdin.
            let _ = child.wait();
        });
        std::thread::spawn(move || {
            for snapshot in rx {
                if let Err(message) = snapshot.write(&mut out)
                    && tx.send(Event::Failed(message)).is_err()
                {
                    break;
                }
            }
        });
        let key = engine.path().map_or_else(
            || uuid::Uuid::new_v4().simple().to_string(),
            |path| {
                let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                stagecraft_core::asset::hash_hex(canonical.as_os_str().as_encoded_bytes())
            },
        );
        Ok(Self {
            pid,
            jobs,
            events,
            revision: 0,
            busy: false,
            pending: None,
            focus: false,
            key,
            last: None,
            error: None,
            journal: 0,
            path: None,
            hidden_tags: BTreeSet::new(),
        })
    }

    fn observe(&mut self, engine: &Engine, tags: &BTreeSet<Id>) {
        self.journal = engine.journal().len();
        self.hidden_tags.clone_from(tags);
        self.path = engine.path().cloned();
    }
}

pub(crate) fn preview_status(ui: &UiState, hash: &str, uses: usize) -> Viewer {
    let Some(link) = &ui.beamcraft else { return Viewer::Offline };
    if link.pending.is_some() || link.busy {
        Viewer::Updating
    } else if link.error.is_some() {
        Viewer::Failed
    } else if uses > 0 && link.last.as_ref().and_then(|a| a.profiles.get(hash)).copied().unwrap_or(0) >= uses {
        Viewer::Loaded
    } else {
        Viewer::Missing
    }
}

pub(crate) fn status(ui: &UiState) -> Value {
    let Some(link) = &ui.beamcraft else { return json!({"linked":false}) };
    json!({"linked":true,"pid":link.pid,"revision":link.revision,"busy":link.busy,
        "pending":link.pending.is_some(),"last_applied":link.last,"error":link.error})
}

pub(crate) fn send(c: &mut UiCtx, focus: bool) -> CmdResult {
    poll(c.ui);
    if c.ui.beamcraft.is_none() {
        if !focus {
            return Err(CmdError::invalid(t("beamcraft.no_link")));
        }
        c.ui.beamcraft = Some(Link::start(c.engine)?);
    }
    let link = c.ui.beamcraft.as_mut().unwrap();
    link.focus |= focus;
    link.pending = Some(Instant::now());
    link.observe(c.engine, &c.ui.hidden_tags);
    dispatch(c.engine, c.ui)?;
    c.ui.info(t(if focus { "beamcraft.starting" } else { "beamcraft.sending" }));
    Ok(status(c.ui))
}

pub(crate) fn queue(ui: &mut UiState) {
    if let Some(link) = &mut ui.beamcraft {
        link.pending = Some(Instant::now());
    }
}

fn dispatch(engine: &Engine, ui: &mut UiState) -> Result<(), CmdError> {
    let Some(link) = &mut ui.beamcraft else { return Ok(()) };
    if link.busy || link.pending.is_none_or(|at| at > Instant::now()) {
        return Ok(());
    }
    let cam = &ui.view3d.camera;
    let camera = (link.last.is_none() && ui.view.shows_3d() && !ui.view3d.fit_pending).then(|| Camera {
        target: cam.target.to_array(),
        distance: cam.distance,
        yaw: cam.yaw,
        pitch: cam.pitch,
        fov: cam.fov,
    });
    let mut title = engine
        .path()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| t("app.untitled").to_owned());
    let mut doc = engine.doc().clone();
    if crate::fixturecraft::preview(ui, &mut doc) {
        title = tf("fixturecraft.preview", &[("title", &title)]);
    }
    let link = ui.beamcraft.as_mut().unwrap();
    let header = Header {
        revision: link.revision + 1,
        title,
        camera,
        focus: link.focus,
        key: link.key.clone(),
        hidden: vec![],
        warnings: vec![],
    };
    let snapshot = Snapshot { doc, hidden_tags: ui.hidden_tags.clone(), header };
    link.jobs.send(snapshot).map_err(|_| CmdError::io(t("beamcraft.disconnected")))?;
    link.revision += 1;
    link.busy = true;
    link.focus = false;
    link.pending = None;
    link.error = None;
    Ok(())
}

pub(crate) fn poll(ui: &mut UiState) {
    while let Some(link) = &mut ui.beamcraft {
        let error = match link.events.try_recv() {
            Ok(Event::Applied(ack)) if ack.revision == link.revision => {
                link.busy = false;
                if let Some(e) = ack.error {
                    e
                } else {
                    let msg = tf(
                        "beamcraft.ready",
                        &[("fixtures", &ack.fixtures), ("models", &ack.models), ("warnings", &ack.warnings)],
                    );
                    let first = link.last.is_none();
                    link.last = Some(ack);
                    if first
                        || link.last.as_ref().is_some_and(|ack| ack.warnings > 0)
                        || ui
                            .status
                            .as_ref()
                            .is_some_and(|(v, _)| v == t("beamcraft.sending") || v == t("beamcraft.starting"))
                    {
                        ui.info(msg);
                    }
                    continue;
                }
            }
            Ok(Event::Failed(e)) => e,
            Err(TryRecvError::Empty) => return,
            _ => {
                ui.beamcraft = None;
                ui.info(t("beamcraft.disconnected"));
                return;
            }
        };
        link.busy = false;
        link.error = Some(error.clone());
        ui.error(tf("beamcraft.error", &[("message", &error)]));
    }
}

pub(crate) fn tick(s: &mut Studio, ctx: &egui::Context) {
    let ui = &mut s.ui;
    poll(ui);
    let Some(link) = &mut ui.beamcraft else { return };
    if link.journal != s.engine.journal().len()
        || link.hidden_tags != ui.hidden_tags
        || link.path.as_ref() != s.engine.path()
    {
        link.observe(&s.engine, &ui.hidden_tags);
        if !link.focus {
            link.pending = Some(Instant::now() + Duration::from_millis(180));
        }
    }
    if let Err(e) = dispatch(&s.engine, ui) {
        ui.beamcraft = None;
        ui.error(e.message);
        return;
    }
    let link = ui.beamcraft.as_ref().unwrap();
    let interval = if link.busy {
        Duration::from_millis(60)
    } else if let Some(next) = link.pending {
        next.saturating_duration_since(Instant::now())
    } else {
        Duration::from_millis(800)
    };
    ctx.request_repaint_after(interval);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsaved_scene_transfers_geometry_visibility_and_profiles() {
        let mut studio = Studio::new(crate::demo::engine());
        assert!(studio.engine.path().is_none());
        let doc = studio.engine.doc();
        let ceiling = doc.tags.values().find(|t| t.name == "ceiling").unwrap().id;
        studio.ui.hidden_tags.insert(ceiling);
        let snapshot = Snapshot {
            doc: doc.clone(),
            hidden_tags: studio.ui.hidden_tags.clone(),
            header: Header {
                revision: 3,
                title: "Demo".into(),
                key: "test".into(),
                focus: true,
                hidden: vec![],
                warnings: vec![],
                camera: None,
            },
        };
        let mut bytes = Vec::new();
        snapshot.write(&mut bytes).unwrap();
        let (header, mvr) = link::read_scene(bytes.as_slice()).unwrap().unwrap();
        assert!(!header.hidden.is_empty());
        assert!(header.hidden.iter().all(|id| doc.objects[id].tags.contains(&ceiling)));
        let file = stagecraft_mvr::read_mvr(&mvr).unwrap().mvr;
        assert!(!file.scene.geometry_instances().is_empty());
        let fixtures = file.scene.objects_of(stagecraft_mvr::ObjectKind::Fixture).collect::<Vec<_>>();
        assert!(!fixtures.is_empty());
        for f in fixtures {
            assert!(doc.objects.contains_key(&f.uuid));
            let name = file.resources.resolve_gdtf(f.gdtf_spec.as_deref().unwrap()).unwrap();
            let embedded = file.resources.get(name).unwrap();
            assert!(crate::demo::DEMO_GDTFS.iter().any(|(_, b)| *b == embedded));
        }
    }
}
