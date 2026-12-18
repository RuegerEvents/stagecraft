//! Rehearsal controls shared with the show command interface.
use super::*;
use crate::stage::Kind;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub enum Request {
    Open,
    Attach(stagecraft_mvr::Uuid),
    Save,
    Export,
    Discard,
    Media(Kind),
}

pub struct Panel {
    pub tab: usize,
    look: String,
    view: String,
    version: u64,
    size: usize,
    offline: bool,
    selected: usize,
    thumbs: BTreeMap<String, egui::TextureHandle>,
    pub message: String,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            tab: 0,
            look: String::new(),
            view: String::new(),
            version: 0,
            size: 1,
            offline: true,
            selected: 0,
            thumbs: BTreeMap::new(),
            message: String::new(),
        }
    }
}
const RES: [(u32, u32); 4] = [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)];
fn add_args(s: &Session, kind: Kind) -> Value {
    let center = s.camera().target;
    let base = s.deck.unwrap_or(s.floor);
    let p = match kind {
        Kind::Person => [center[0], center[1], base as f64],
        Kind::Wall => [center[0], center[1] + 1800., base as f64],
        Kind::Projector => [center[0], center[1] - 3000., base as f64 + 3600.],
    };
    json!({"kind":kind,"position":p,"target":[center[0],center[1],base]})
}
fn vec_edit(ui: &mut Ui, name: &str, v: &mut [f32; 3], speed: f32, limit: f32) -> bool {
    ui.label(name);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        for (x, label) in v.iter_mut().zip(["X", "Y", "Z"]) {
            let response =
                ui.add(egui::DragValue::new(x).range(-limit..=limit).speed(speed).prefix(format!("{label} ")));
            changed |= response.changed();
        }
    });
    changed
}

impl Panel {
    pub fn file(&mut self, ui: &mut Ui, dialogs: &mut Dialogs<Request>) {
        let save = |dialogs: &mut Dialogs<Request>| {
            dialogs
                .ask(FileDialog::save().filter("BeamCraft", &["beamcraft"]).file_name("Show.beamcraft"), Request::Save)
        };
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            save(dialogs);
        }
        ui.menu_button("Project", |ui| {
            if ui.button("Save project…").clicked() {
                save(dialogs);
                ui.close();
            }
            ui.separator();
            ui.strong("PNG export");
            for (i, (w, h)) in RES.iter().enumerate() {
                ui.selectable_value(&mut self.size, i, format!("{w} × {h}"));
            }
            ui.checkbox(&mut self.offline, "Offline quality")
                .on_hover_text("Four passes in Studio with denser haze sampling. The camera and video stay frozen.");
            if ui.button("Export PNG…").clicked() {
                dialogs.ask(FileDialog::save().filter("PNG", &["png"]).file_name("Stage.png"), Request::Export);
                ui.close();
            }
        });
    }

    pub fn handle(&mut self, s: &mut Session, req: Request, path: &std::path::Path) -> Result<(), String> {
        match req {
            Request::Discard => return Ok(()),
            Request::Open => {
                s.open(path)?;
                *self = Self::default();
            }
            Request::Attach(id) => s.attach(id, path, None)?,
            Request::Media(kind) => {
                let mut args = add_args(s, kind);
                args["path"] = json!(path);
                s.show_command("stage_add", &args)?;
                self.selected = s.show.items.len() - 1;
            }
            Request::Save | Request::Export => {
                let mut file = path.to_owned();
                let save = matches!(req, Request::Save);
                let typed = file.extension().is_some();
                if !typed {
                    file.set_extension(if save { "beamcraft" } else { "png" });
                }
                let (w, h) = RES[self.size];
                s.show_command(
                    if save { "show_save" } else { "render_png" },
                    &json!({"path":file,"width":w,"height":h,"offline":self.offline,"overwrite":typed}),
                )?;
                self.message = format!("Saved {}", file.display());
            }
        }
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Session, dialogs: &mut Dialogs<Request>, error: &mut Option<String>) {
        if self.version != s.show.camera_version {
            self.thumbs.clear();
            self.version = s.show.camera_version;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.spacing_mut().button_padding.x = 4.;
            for (i, title) in ["Rig", "Looks", "Views", "Stage"].iter().enumerate() {
                ui.selectable_value(&mut self.tab, i, *title);
            }
        });
        ui.separator();
        if self.tab == 0 {
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(self.tab)
            .auto_shrink([false, false])
            .show(ui, |ui| self.contents(ui, s, dialogs, error));
    }
    fn contents(&mut self, ui: &mut Ui, s: &mut Session, dialogs: &mut Dialogs<Request>, error: &mut Option<String>) {
        let mut action = None;
        match self.tab {
            1 | 2 => {
                let camera = self.tab == 2;
                let names =
                    if camera { s.show.cameras.keys().cloned().collect::<Vec<_>>() } else { s.show.looks.names() };
                let mut pose = s.camera();
                let (field, time) =
                    if camera { (&mut self.view, &mut s.show.travel) } else { (&mut self.look, &mut s.show.fade) };
                ui.strong(if camera { "Camera views" } else { "Lighting looks" });
                ui.add(
                    egui::TextEdit::singleline(field)
                        .hint_text(if camera { "View name" } else { "Look name" })
                        .desired_width(f32::INFINITY),
                );
                let exists = names.iter().any(|v| v == field.trim());
                let label = match (camera, exists) {
                    (true, true) => "Update view",
                    (true, false) => "Store view",
                    (false, true) => "Update look",
                    _ => "Store look",
                };
                if ui.add_enabled(!field.trim().is_empty(), egui::Button::new(label)).clicked() {
                    action = Some((if camera { "camera_store" } else { "look_store" }, json!({"name":field.trim()})));
                    self.thumbs.remove(field.trim());
                    field.clear();
                }
                ui.horizontal(|ui| {
                    ui.label(if camera { "Travel" } else { "Fade" });
                    s.show.dirty |=
                        ui.add(egui::DragValue::new(time).speed(0.1).range(0.0..=120.).suffix(" s")).changed();
                });
                if camera {
                    if ui.add(egui::Slider::new(&mut pose.fov, 5.0..=120.).text("FOV").suffix("°")).changed() {
                        action = Some(("camera_set", json!(pose)));
                    }
                } else if s.input.running() {
                    ui.colored_label(ACCENT, "Live input active. Stop input to recall.");
                }
                for name in names {
                    ui.separator();
                    ui.push_id(&name, |ui| {
                        let recall = if camera {
                            let thumb = self.thumbs.entry(name.clone()).or_insert_with(|| {
                                ui.ctx().load_texture(
                                    &name,
                                    egui::ColorImage::from_rgba_unmultiplied([240, 135], &s.show.cameras[&name].thumb),
                                    egui::TextureOptions::LINEAR,
                                )
                            });
                            let w = ui.available_width().min(240.);
                            ui.add(
                                egui::Image::new((thumb.id(), egui::vec2(w, w * 9. / 16.))).sense(egui::Sense::click()),
                            )
                            .clicked()
                        } else {
                            false
                        };
                        if ui
                            .add_enabled(
                                camera || !s.input.running(),
                                egui::Button::new(&name).min_size(egui::vec2(ui.available_width(), 26.)),
                            )
                            .clicked()
                            || recall
                        {
                            action = Some((
                                if camera { "camera_recall" } else { "look_recall" },
                                json!({"name":name,"seconds":time}),
                            ));
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("Edit").on_hover_text("Use this name for an updated snapshot").clicked()
                            {
                                field.clone_from(&name);
                            }
                            ui.menu_button("Remove", |ui| {
                                if ui.button("Confirm removal").clicked() {
                                    action = Some((
                                        if camera { "camera_delete" } else { "look_delete" },
                                        json!({"name":name}),
                                    ));
                                    self.thumbs.remove(&name);
                                    ui.close();
                                }
                            });
                        });
                    });
                }
            }
            _ => {
                ui.strong("Add to stage");
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Person").clicked() {
                        action = Some(("stage_add", add_args(s, Kind::Person)));
                        self.selected = s.show.items.len();
                    }
                    for (title, kind) in [("LED wall…", Kind::Wall), ("Projector…", Kind::Projector)] {
                        if ui.button(title).on_hover_text("Local image or video, up to 12 seconds").clicked() {
                            dialogs.ask(
                                FileDialog::open()
                                    .filter("Media", &["png", "jpeg", "jpg", "mp4", "mov", "webm", "mkv", "avi"]),
                                Request::Media(kind),
                            );
                        }
                    }
                });
                if !s.show.items.is_empty() {
                    self.selected = self.selected.min(s.show.items.len() - 1);
                    let item = &s.show.items[self.selected];
                    egui::ComboBox::from_id_salt("object")
                        .width(ui.available_width())
                        .truncate()
                        .selected_text(format!("{} · {}", self.selected + 1, item.name))
                        .show_ui(ui, |ui| {
                            for (i, obj) in s.show.items.iter().enumerate() {
                                ui.selectable_value(&mut self.selected, i, format!("{} · {}", i + 1, obj.name));
                            }
                        })
                        .response
                        .labelled_by(ui.label("Stage object").id);
                    let obj = &s.show.items[self.selected];
                    let mut position = obj.position;
                    let mut aim = obj.target;
                    let (mut yaw, mut height, mut width, mut brightness) =
                        (obj.yaw, obj.height, obj.width, obj.brightness);
                    let mut changed = vec_edit(ui, "Position · mm", &mut position, 10., 1e6);
                    if obj.kind == Kind::Projector {
                        changed |= vec_edit(ui, "Target · mm", &mut aim, 10., 1e6);
                    }
                    ui.horizontal(|ui| {
                        ui.label("Height");
                        changed |= ui
                            .add(egui::DragValue::new(&mut height).speed(10.).range(10.0..=100000.).suffix(" mm"))
                            .changed();
                    });
                    if obj.kind != Kind::Person {
                        ui.horizontal(|ui| {
                            ui.label("Width");
                            changed |= ui
                                .add(egui::DragValue::new(&mut width).speed(10.).range(10.0..=100000.).suffix(" mm"))
                                .changed();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Brightness");
                            changed |=
                                ui.add(egui::DragValue::new(&mut brightness).speed(0.02).range(0.0..=5.)).changed();
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label(if obj.kind == Kind::Projector { "Roll" } else { "Rotation" });
                        changed |= ui.add(egui::DragValue::new(&mut yaw).speed(1.).suffix("°")).changed();
                    });
                    if changed {
                        action = Some((
                            "stage_update",
                            json!({"index":self.selected,"position":position,"target":aim,"height":height,"width":width,"brightness":brightness,"yaw":yaw}),
                        ));
                    }
                    if ui.button("Remove object").clicked() {
                        action = Some(("stage_remove", json!({"index":self.selected})));
                    }
                }
                ui.separator();
                ui.strong("Fog & airflow");
                s.show.dirty |= vec_edit(ui, "Wind · m/s", &mut s.show.fog.wind, 0.02, 10.);
                if ui.button("Detect fog channels").clicked() {
                    s.show.dirty = true;
                    s.show.fog = crate::stage::Fog::detect(&s.units);
                }
                let mut remove = None;
                for (i, source) in s.show.fog.sources.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        let Some(u) = s.units.iter().find(|u| u.uuid == source.uuid) else { return };
                        ui.label(format!("{} · {}", u.name, source.kind));
                        if let Some(d) = u.device.as_ref() {
                            let before = (source.channel, source.fan);
                            let label = ui.label("Output channel");
                            egui::ComboBox::from_id_salt("output")
                                .width(ui.available_width())
                                .truncate()
                                .selected_text(
                                    d.runtime.channels.get(source.channel).map_or("Missing", |c| &c.patch.attribute),
                                )
                                .show_ui(ui, |ui| {
                                    for (j, ch) in d.runtime.channels.iter().enumerate() {
                                        ui.selectable_value(
                                            &mut source.channel,
                                            j,
                                            format!("{} · {}", j + 1, ch.patch.attribute),
                                        );
                                    }
                                })
                                .response
                                .labelled_by(label.id);
                            let label = ui.label("Fan channel");
                            egui::ComboBox::from_id_salt("fan")
                                .width(ui.available_width())
                                .truncate()
                                .selected_text(
                                    source
                                        .fan
                                        .and_then(|i| d.runtime.channels.get(i))
                                        .map_or("Automatic", |c| &c.patch.attribute),
                                )
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut source.fan, None, "Automatic");
                                    for (j, ch) in d.runtime.channels.iter().enumerate() {
                                        ui.selectable_value(
                                            &mut source.fan,
                                            Some(j),
                                            format!("{} · {}", j + 1, ch.patch.attribute),
                                        );
                                    }
                                })
                                .response
                                .labelled_by(label.id);
                            s.show.dirty |= before != (source.channel, source.fan);
                        }
                        if ui.small_button("Unmap").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    s.show.dirty = true;
                    s.show.fog.sources.remove(i);
                }
                if let Some(i) = s.selected
                    && s.units[i].device.as_ref().is_some_and(|d| !d.runtime.channels.is_empty())
                    && s.show.fog.sources.len() < 8
                {
                    ui.label(format!("Map {}", s.units[i].name));
                    for kind in ["haze", "fog"] {
                        if ui.small_button(format!("Add {kind} source")).clicked() {
                            let mut sources = json!(s.show.fog.sources);
                            sources
                                .as_array_mut()
                                .unwrap()
                                .push(json!({"uuid":s.units[i].uuid,"channel":0,"kind":kind}));
                            action = Some(("fog_set", json!({"sources":sources})));
                        }
                    }
                }
            }
        }
        if let Some((name, args)) = action {
            *error = s.show_command(name, &args).err();
        }
    }
}
