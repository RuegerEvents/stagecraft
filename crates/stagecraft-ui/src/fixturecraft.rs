//! One FixtureCraft draft per plan. Only the snapshot passed to BeamCraft
//! receives the overlay. A confirmed edit goes through the normal importer.
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use serde_json::{Value, json};
use stagecraft_core::{
    CmdError, CmdResult, Document, Engine, Id, ObjectKind,
    asset::Asset,
    fixture_type::{self, FixtureType},
    patch,
};
use stagecraft_mvr::link::fixture::{Message, Viewer};

use crate::{
    Studio, UiState,
    commands::UiCtx,
    i18n::{t, tf},
};

struct Draft {
    profile: FixtureType,
    asset: Asset,
}
impl Draft {
    fn read(key: &str, file: &str, bytes: Vec<u8>) -> Result<Self, CmdError> {
        let (profile, asset) = fixture_type::read_gdtf(file, bytes, Some(key))?;
        Ok(Self { profile, asset })
    }

    fn overlay(&self, doc: &mut Document) {
        doc.assets.insert(self.asset.hash.clone(), self.asset.clone());
        doc.fixture_types.insert(self.profile.key.clone(), self.profile.clone());
    }

    /// The ordinary importer allows mode fallback. A linked edit must
    /// preserve each patched mode and its break addresses instead.
    fn validate(&self, doc: &Document) -> Result<(), CmdError> {
        let key = &self.profile.key;
        let mut resized = false;
        for o in doc.objects.values().filter(|o| uses(&o.kind, key)) {
            let old = patch::mode(doc, o).ok_or_else(|| CmdError::invalid(t("fixturecraft.no_mode")))?;
            let ObjectKind::Fixture { mode: selected, .. } = &o.kind else { unreachable!() };
            let mode = self
                .profile
                .mode_or_first(selected.as_deref())
                .filter(|m| m.name == old.name)
                .ok_or_else(|| CmdError::invalid(tf("fixturecraft.missing_mode", &[("mode", &old.name)])))?;
            if !old.footprint.iter().map(|b| b.dmx_break).eq(mode.footprint.iter().map(|b| b.dmx_break)) {
                return Err(CmdError::invalid(tf("fixturecraft.breaks", &[("mode", &old.name)])));
            }
            resized |= old.footprint != mode.footprint;
        }
        if resized {
            let before = patch::conflicts(doc);
            let mut next = doc.clone();
            self.overlay(&mut next);
            for (id, problems) in patch::conflicts(&next) {
                if problems.iter().any(|p| before.get(&id).is_none_or(|old| !old.contains(p))) {
                    return Err(CmdError::invalid(tf("fixturecraft.patch", &[("fixture", &doc.objects[&id].name)])));
                }
            }
        }
        Ok(())
    }
}

fn uses(kind: &ObjectKind, key: &str) -> bool {
    matches!(kind,ObjectKind::Fixture{gdtf:Some(k),..} if k==key)
}
fn count(doc: &Document, key: &str) -> usize {
    doc.objects.values().filter(|o| uses(&o.kind, key)).count()
}

enum Event {
    Draft(u64, u64, Result<Box<Draft>, CmdError>),
    Control(Message),
    Closed,
}

pub(crate) struct Link {
    key: String,
    mode: String,
    base: String,
    pid: u32,
    tx: Sender<Message>,
    rx: Receiver<Event>,
    seq: u64,
    revision: u64,
    uses: usize,
    draft: Option<Box<Draft>>,
    error: Option<String>,
    request: u64,
    result: Option<Value>,
    journal: usize,
    applied: Option<u64>,
    viewer: Option<Viewer>,
}

fn executable() -> Result<PathBuf, CmdError> {
    let program = match std::env::var_os("STAGECRAFT_FIXTURECRAFT") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .map_err(|e| CmdError::io(e.to_string()))?
            .with_file_name(format!("fixturecraft{}", std::env::consts::EXE_SUFFIX)),
    };
    if !program.is_absolute() || !program.is_file() {
        return Err(CmdError::io(t("fixturecraft.missing")));
    }
    Ok(program)
}

impl Link {
    fn launch(engine: &Engine, key: String, mode: String) -> Result<Self, CmdError> {
        let doc = engine.doc();
        let asset =
            doc.assets.get(&doc.fixture_types[&key].asset).ok_or_else(|| CmdError::invalid(t("fixturecraft.asset")))?;
        if asset.data.len() > stagecraft_mvr::link::fixture::MAX_BYTES {
            return Err(CmdError::invalid(t("fixturecraft.large")));
        }
        let mut child = Command::new(executable()?)
            .arg("--stagecraft-link")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| CmdError::io(e.to_string()))?;
        let pid = child.id();
        let mut out = child.stdin.take().unwrap();
        let mut input = child.stdout.take().unwrap();
        let (tx, jobs) = mpsc::channel::<Message>();
        let (events, rx) = mpsc::channel();
        let uses = count(doc, &key);
        let file = asset.file_name.clone();
        let entry = key.clone();
        let bytes = asset.data.clone();
        let open = Message::Open { key: key.clone(), mode: mode.clone(), uses };
        std::thread::spawn(move || {
            if open.write(&mut out, bytes.as_slice()).is_ok() {
                for msg in jobs {
                    if msg.write(&mut out, &[]).is_err() {
                        break;
                    }
                }
            }
        });
        std::thread::spawn(move || {
            while let Ok(Some((message, data))) = Message::read(&mut input) {
                let event = match message {
                    Message::Detach => break,
                    Message::Draft { seq, revision } => {
                        Event::Draft(seq, revision, Draft::read(&entry, &file, data).map(Box::new))
                    }
                    other => Event::Control(other),
                };
                if events.send(event).is_err() {
                    break;
                }
            }
            let _ = events.send(Event::Closed);
            let _ = child.wait();
        });
        Ok(Self {
            key,
            mode,
            uses,
            base: asset.hash.clone(),
            pid,
            tx,
            rx,
            seq: 0,
            revision: 0,
            draft: None,
            error: None,
            request: 0,
            result: None,
            journal: engine.journal().len(),
            applied: None,
            viewer: None,
        })
    }

    fn matches(&self, doc: &Document) -> bool {
        doc.fixture_types.get(&self.key).is_some_and(|ty| ty.asset == self.base)
    }
    fn notify(&self, applied: bool) {
        let _ = self.tx.send(Message::Feedback { seq: self.seq, uses: self.uses, applied, error: self.error.clone() });
    }
    fn apply(&mut self, engine: &mut Engine, seq: u64) -> Result<(), CmdError> {
        if self.seq != seq || !self.matches(engine.doc()) {
            return Err(CmdError::new("conflict", t("fixturecraft.stale")));
        }
        let draft = self.draft.as_ref().ok_or_else(|| CmdError::invalid(t("fixturecraft.no_draft")))?;
        draft.validate(engine.doc())?;
        let asset = &draft.asset;
        engine.execute(
            "gdtf.import",
            json!({
                "key":self.key,"file_name":asset.file_name,
                "data_base64":stagecraft_core::sheet::base64_encode(asset.data.as_slice())
            }),
        )?;
        self.base = asset.hash.clone();
        self.draft = None;
        self.applied = Some(self.revision);
        Ok(())
    }
}

pub(crate) fn status(ui: &UiState) -> Value {
    let Some(link) = &ui.fixturecraft else { return json!({"linked":false}) };
    json!({"linked":true,"key":link.key,"mode":link.mode,"pid":link.pid,"uses":link.uses,"asset":link.base,
        "ready":link.seq>0,"revision":link.revision,"draft":link.draft.as_ref().map(|d|&d.asset.hash),
        "viewer":link.viewer,"error":link.error,"request":link.request,"reply":link.result,"applied":link.applied})
}

pub(crate) fn open(c: &mut UiCtx, id: Option<Id>, key: Option<String>) -> CmdResult {
    poll(c.engine, c.ui);
    let doc = c.engine.doc();
    let (key, mode) = if let Some(key) = key {
        if id.is_some() {
            return Err(CmdError::invalid_args(t("fixturecraft.choose")));
        }
        let ty = doc.fixture_types.get(&key).ok_or_else(|| CmdError::not_found("GDTF", &key))?;
        let mode = ty.mode(&c.ui.options.fixture_mode).or_else(|| ty.modes.first());
        (key, mode)
    } else {
        let id = id
            .or_else(|| match c.engine.selection() {
                [one] => Some(*one),
                _ => None,
            })
            .ok_or_else(|| CmdError::invalid(t("fixturecraft.choose")))?;
        let o = doc.objects.get(&id).ok_or_else(|| CmdError::not_found("fixture", id))?;
        let ty = patch::fixture_type(doc, o).ok_or_else(|| CmdError::invalid(t("fixturecraft.choose")))?;
        (ty.key.clone(), patch::mode(doc, o))
    };
    let mode = mode.ok_or_else(|| CmdError::invalid(t("fixturecraft.no_mode")))?.name.clone();
    if let Some(link) = &mut c.ui.fixturecraft {
        if link.key != key {
            return Err(CmdError::invalid(t("fixturecraft.busy")));
        }
        link.tx.send(Message::Focus { mode: mode.clone() }).map_err(|_| CmdError::io(t("fixturecraft.closed")))?;
        link.mode = mode;
    } else {
        let link = Link::launch(c.engine, key, mode)?;
        c.ui.fixturecraft = Some(link);
    }
    if c.ui.beamcraft.is_none()
        && let Err(e) = crate::beamcraft::send(c, true)
    {
        c.ui.error(e.message);
    }
    Ok(status(c.ui))
}

pub(crate) fn tool(c: &mut UiCtx, name: String, args: Value) -> CmdResult {
    poll(c.engine, c.ui);
    let link = c.ui.fixturecraft.as_mut().ok_or_else(|| CmdError::invalid(t("fixturecraft.closed")))?;
    if link.request > 0 && link.result.is_none() {
        return Err(CmdError::invalid(t("fixturecraft.wait")));
    }
    let request = link.request + 1;
    let message = Message::Tool { request, name, args };
    // Reject invalid sizes here instead of breaking a live pipe on the worker.
    message.write(std::io::sink(), &[]).map_err(|e| CmdError::invalid_args(e.to_string()))?;
    link.tx.send(message).map_err(|_| CmdError::io(t("fixturecraft.closed")))?;
    link.request = request;
    link.result = None;
    Ok(json!({"request":request}))
}

pub(crate) fn stop(ui: &mut UiState) {
    ui.fixturecraft = None;
    crate::beamcraft::queue(ui);
}

pub(crate) fn preview(ui: &UiState, doc: &mut Document) -> bool {
    if let Some(link) = &ui.fixturecraft
        && link.matches(doc)
        && let Some(draft) = &link.draft
    {
        draft.overlay(doc);
        return true;
    }
    false
}

pub(crate) fn poll(engine: &mut Engine, ui: &mut UiState) {
    let Some(mut link) = ui.fixturecraft.take() else { return };
    if !link.matches(engine.doc()) {
        crate::beamcraft::queue(ui);
        ui.error(t("fixturecraft.stale"));
        return;
    }
    if link.journal != engine.journal().len() {
        link.journal = engine.journal().len();
        let uses = count(engine.doc(), &link.key);
        if let Some(draft) = &link.draft
            && let Err(e) = draft.validate(engine.doc())
        {
            link.draft = None;
            link.error = Some(e.message);
            crate::beamcraft::queue(ui);
            link.notify(false);
        }
        if uses != link.uses {
            link.uses = uses;
            link.notify(false);
        }
    }
    while let Ok(event) = link.rx.try_recv() {
        let mut applied = false;
        match event {
            Event::Closed => {
                crate::beamcraft::queue(ui);
                ui.info(t("fixturecraft.closed"));
                return;
            }
            Event::Draft(seq, revision, result) => {
                link.seq = seq;
                link.revision = revision;
                match result.and_then(|d| {
                    d.validate(engine.doc())?;
                    Ok(d)
                }) {
                    Ok(draft) => {
                        link.draft = Some(draft);
                        link.error = None;
                    }
                    Err(e) => {
                        link.draft = None;
                        link.error = Some(e.message);
                    }
                }
            }
            Event::Control(Message::Original { seq, revision, reason }) => {
                let initial = link.seq == 0;
                link.seq = seq;
                link.revision = revision;
                link.draft = None;
                link.error = reason;
                if initial {
                    // The initial handoff already contains the unmodified plan.
                    link.notify(false);
                    link.viewer = None;
                    continue;
                }
            }
            Event::Control(Message::Apply { seq }) => {
                link.error = link.apply(engine, seq).err().map(|e| e.message);
                applied = link.error.is_none();
                if applied {
                    ui.info(t("fixturecraft.applied"));
                }
            }
            Event::Control(Message::Result { request, value }) if request == link.request => {
                link.result = Some(value);
                continue;
            }
            _ => continue,
        }
        crate::beamcraft::queue(ui);
        link.notify(applied);
        link.viewer = None;
    }
    let hash = link.draft.as_ref().map_or(&link.base, |draft| &draft.asset.hash);
    let viewer = crate::beamcraft::preview_status(ui, hash, link.uses);
    if link.viewer != Some(viewer) {
        link.viewer = Some(viewer);
        let _ = link.tx.send(Message::Preview { seq: link.seq, viewer });
    }
    ui.fixturecraft = Some(link);
}

pub(crate) fn tick(s: &mut Studio, ctx: &egui::Context) {
    poll(&mut s.engine, &mut s.ui);
    if s.ui.fixturecraft.is_some() {
        ctx.request_repaint_after(Duration::from_millis(70));
    }
}

pub(crate) fn context(s: &mut Studio, resp: &egui::Response, hit: Option<Id>) {
    let key = resp.id.with("fixture-context");
    if resp.secondary_clicked() {
        let eligible = hit.filter(|id| {
            s.engine
                .doc()
                .objects
                .get(id)
                .is_some_and(|o| crate::rigging::supported(o) || patch::fixture_type(s.engine.doc(), o).is_some())
        });
        resp.ctx.data_mut(|d| d.insert_temp(key, eligible));
    }
    if let Some(id) = resp.ctx.data(|d| d.get_temp::<Option<Id>>(key)).flatten() {
        resp.context_menu(|ui| {
            if s.engine.doc().objects.get(&id).is_some_and(|o| crate::rigging::supported(o)) {
                if stagecraft_core::array::spec(&s.engine.doc().objects[&id]).is_some()
                    && ui.button(t("cmd.ui.array_editor")).clicked()
                {
                    let _ = s.run("ui.array_editor", json!({"id":id}));
                    ui.close();
                }
                crate::rigging::choose(ui, s, id);
                if s.engine.doc().objects[&id].parent.is_some() && ui.button(t("inspector.detach")).clicked() {
                    ui.close();
                    let _ = s.run("object.detach", json!({"ids":[id]}));
                }
            }
            if s.engine.doc().objects.get(&id).is_some_and(|o| patch::fixture_type(s.engine.doc(), o).is_some())
                && ui.button(t("cmd.ui.fixturecraft_open")).clicked()
            {
                ui.close();
                let _ = s.run("ui.fixturecraft_open", json!({"id":id}));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stagecraft_gdtf::placeholder::{self, Placeholder};

    const KEY: &str = "Demo@Linked";
    fn profile(width: f32, slots: u32) -> Vec<u8> {
        placeholder::write(&Placeholder {
            manufacturer: "Demo".into(),
            name: "Linked".into(),
            long_name: "Linked".into(),
            description: String::new(),
            fixture_type_id: "c83b809e-c4bd-4026-bc36-2023b07f35b2".into(),
            size_m: [width, 0.2, 0.3],
            power_w: Some(150.),
            weight_kg: Some(8.),
            beam_angle: 20.,
            modes: vec![("Standard".into(), slots)],
        })
    }
    fn rig() -> Engine {
        let mut engine = Engine::new();
        let data = stagecraft_core::sheet::base64_encode(&profile(0.3, 4));
        for key in [KEY, "Second key"] {
            engine.execute("gdtf.import", json!({"key":key,"data_base64":data})).unwrap();
        }
        for (index, key) in [KEY, KEY, "Second key"].into_iter().enumerate() {
            engine
                .execute(
                    "fixture.create",
                    json!({"gdtf":key,"address":1+index*4,"fid":101+index,"position":[index*1000,0,5000]}),
                )
                .unwrap();
        }
        Engine::with_document(engine.doc().clone())
    }
    fn link(engine: &Engine, draft: Draft) -> Link {
        let (tx, _) = mpsc::channel();
        let (_, rx) = mpsc::channel();
        Link {
            key: KEY.into(),
            mode: "Standard".into(),
            base: engine.doc().fixture_types[KEY].asset.clone(),
            pid: 0,
            tx,
            rx,
            seq: 7,
            revision: 4,
            uses: 2,
            draft: Some(Box::new(draft)),
            error: None,
            request: 0,
            result: None,
            journal: 0,
            applied: None,
            viewer: None,
        }
    }

    #[test]
    fn draft_is_isolated_until_one_undoable_apply() {
        let mut e = rig();
        let old = e.doc().fixture_types[KEY].asset.clone();
        let draft = Draft::read(KEY, "linked.gdtf", profile(0.6, 4)).unwrap();
        let updated = draft.asset.hash.clone();
        let mut ui = UiState { fixturecraft: Some(link(&e, draft)), ..Default::default() };
        let mut snapshot = e.doc().clone();
        assert!(preview(&ui, &mut snapshot));
        assert_eq!(snapshot.fixture_types[KEY].asset, updated);
        assert_eq!(snapshot.fixture_types["Second key"].asset, old);
        assert!(!e.dirty() && !e.can_undo());
        let mut link = ui.fixturecraft.take().unwrap();
        assert!(link.apply(&mut e, 6).is_err());
        assert!(!e.can_undo());
        let ids = e.doc().objects.keys().copied().collect::<Vec<_>>();
        let mut scene = crate::view3d::scene::Scene::default();
        let camera = ui.view3d.camera;
        scene.sync(e.doc(), &ids, &[], &camera);
        let before = scene.mesh_builds;
        link.apply(&mut e, 7).unwrap();
        scene.sync(e.doc(), &ids, &[], &camera);
        assert_eq!(scene.mesh_builds - before, 2);
        assert_eq!(e.doc().fixture_types[KEY].asset, updated);
        assert_eq!(e.doc().fixture_types["Second key"].asset, old);
        assert!(patch::conflicts(e.doc()).is_empty());
        e.execute("history.undo", json!({})).unwrap();
        assert_eq!(e.doc().fixture_types[KEY].asset, old);
        assert!(!e.can_undo());
        assert!(!link.matches(e.doc()));
        e.execute("history.redo", json!({})).unwrap();
        assert_eq!(e.doc().fixture_types[KEY].asset, updated);
    }

    #[test]
    fn stale_or_incompatible_drafts_cannot_change_patch() {
        let mut e = rig();
        let mut draft = Draft::read(KEY, "linked.gdtf", profile(0.4, 6)).unwrap();
        assert!(draft.validate(e.doc()).unwrap_err().message.contains("conflict"));
        draft.profile.modes[0].footprint[0].dmx_break = 2;
        assert!(draft.validate(e.doc()).unwrap_err().message.contains("breaks"));
        draft.profile.modes[0].name = "Renamed".into();
        assert!(draft.validate(e.doc()).unwrap_err().message.contains("Standard"));
        let mut link = link(&e, Draft::read(KEY, "linked.gdtf", profile(0.4, 4)).unwrap());
        e.execute(
            "gdtf.import",
            json!({"key":KEY,"data_base64":stagecraft_core::sheet::base64_encode(&profile(0.8,4))}),
        )
        .unwrap();
        assert_eq!(link.apply(&mut e, 7).unwrap_err().code, "conflict");
        assert_eq!(e.doc().fixture_types[KEY].size_mm[0], 800.);
    }
}
