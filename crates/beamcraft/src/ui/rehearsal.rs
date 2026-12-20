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
    Video,
    Discard,
    Media(Kind),
}

struct LookEditor {
    original: Option<String>,
    name: String,
    focus: bool,
}

enum LookAction {
    Recall(String),
    Rename(String),
    Update(String),
    Delete(String),
}

pub struct Panel {
    pub tab: usize,
    look_editor: Option<LookEditor>,
    look_filter: String,
    view: String,
    version: u64,
    size: usize,
    pub(super) png_quality: usize,
    png_window: bool,
    video_window: bool,
    video_size: usize,
    video_quality: usize,
    video_duration: f64,
    video_fps: u32,
    video_loop: bool,
    video_looks: Vec<String>,
    video_cameras: Vec<String>,
    selected: usize,
    thumbs: BTreeMap<String, egui::TextureHandle>,
    pub message: String,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            tab: 0,
            look_editor: None,
            look_filter: String::new(),
            view: String::new(),
            version: 0,
            size: 1,
            png_quality: 1,
            png_window: false,
            video_window: false,
            video_size: 1,
            video_quality: 2,
            video_duration: 10.,
            video_fps: 25,
            video_loop: false,
            video_looks: Vec::new(),
            video_cameras: Vec::new(),
            selected: 0,
            thumbs: BTreeMap::new(),
            message: String::new(),
        }
    }
}
const QUALITY: [&str; 3] = ["preview", "offline", "maximum"];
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
    pub fn file(&mut self, ui: &mut Ui, dialogs: &mut Dialogs<Request>, s: &Session) {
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
            if ui.button("Export PNG…").clicked() {
                self.png_window = true;
                ui.close();
            }
            if ui.button("Export MP4…").clicked() {
                self.video_window = true;
                ui.close();
            }
        });
        if self.png_window {
            let mut export = false;
            egui::Window::new("Export PNG").open(&mut self.png_window).collapsible(false).resizable(false).show(
                ui.ctx(),
                |ui| {
                    ui.set_min_width(285.);
                    ui.horizontal(|ui| {
                        let label = ui.label("Size");
                        egui::ComboBox::from_id_salt("png_size")
                            .selected_text(format!("{} × {}", RES[self.size].0, RES[self.size].1))
                            .show_ui(ui, |ui| {
                                for (i, (w, h)) in RES.iter().enumerate() {
                                    ui.selectable_value(&mut self.size, i, format!("{w} × {h}"));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                    });
                    ui.horizontal(|ui| quality_picker(ui, "png_quality", &mut self.png_quality));
                    ui.separator();
                    export = ui.add_enabled(!s.video.running(), egui::Button::new("Export PNG…")).clicked();
                },
            );
            if export {
                self.png_window = false;
                dialogs.ask(FileDialog::save().filter("PNG", &["png"]).file_name("Stage.png"), Request::Export);
            }
        }
        if self.video_window {
            self.video_export_window(ui.ctx(), dialogs, s);
        }
    }

    fn video_export_window(&mut self, ctx: &egui::Context, dialogs: &mut Dialogs<Request>, s: &Session) {
        egui::Window::new("Export MP4").open(&mut self.video_window).resizable(true).default_width(408.).show(
            ctx,
            |ui| {
                egui::ScrollArea::vertical().max_height(500.).show(ui, |ui| {
                    ui.label("H.264 · Silent video · Requires FFmpeg");
                    ui.label("Keep BeamCraft open until rendering finishes.");
                    ui.label(
                        "Choose looks and views in playback order. Leave a track empty to keep its current state.",
                    );
                    ui.horizontal(|ui| {
                        let size_label = ui.label("Size");
                        egui::ComboBox::from_id_salt("video_size")
                            .selected_text(format!("{} × {}", RES[self.video_size].0, RES[self.video_size].1))
                            .show_ui(ui, |ui| {
                                for (i, (w, h)) in RES.iter().enumerate() {
                                    ui.selectable_value(&mut self.video_size, i, format!("{w} × {h}"));
                                }
                            })
                            .response
                            .labelled_by(size_label.id);
                        quality_picker(ui, "video_quality", &mut self.video_quality);
                    });
                    ui.horizontal(|ui| {
                        let duration = ui.label("Duration");
                        ui.add(
                            egui::DragValue::new(&mut self.video_duration).range(0.1..=600.).speed(0.1).suffix(" s"),
                        )
                        .labelled_by(duration.id);
                        let fps = ui.label("FPS");
                        ui.add(egui::DragValue::new(&mut self.video_fps).range(1..=60)).labelled_by(fps.id);
                        ui.checkbox(&mut self.video_loop, "Loop tracks");
                    });
                    track_picker(ui, "Looks", &s.show.looks.names(), &mut self.video_looks);
                    track_picker(
                        ui,
                        "Cameras",
                        &s.show.cameras.keys().cloned().collect::<Vec<_>>(),
                        &mut self.video_cameras,
                    );
                    let status = s.video.status();
                    let state = status["state"].as_str().unwrap_or("idle");
                    if state == "running" || state == "cancelling" {
                        let done = status["frames"].as_u64().unwrap_or(0) as u32;
                        let total = status["total"].as_u64().unwrap_or(0) as u32;
                        ui.add(
                            egui::ProgressBar::new(if total == 0 { 0. } else { done as f32 / total as f32 })
                                .text(format!("Rendering {done}/{total} frames")),
                        );
                        if state == "running" && ui.button("Cancel export").clicked() {
                            s.video.cancel();
                        }
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    } else if state != "idle" {
                        ui.label(format!("{}: {}", state, status["path"].as_str().unwrap_or("")));
                        if let Some(err) = status["error"].as_str() {
                            ui.colored_label(egui::Color32::RED, err);
                        }
                    }
                    if !s.video.running() && ui.button("Export MP4…").clicked() {
                        dialogs.ask(
                            FileDialog::save().filter("MP4 video", &["mp4"]).file_name("Stage.mp4"),
                            Request::Video,
                        );
                    }
                });
            },
        );
    }

    pub fn handle(&mut self, s: &mut Session, req: Request, path: &std::path::Path) -> Result<(), String> {
        match req {
            Request::Discard => return Ok(()),
            Request::Open => {
                s.open(path)?;
                craft_desktop::note_recent(path);
                *self = Self::default();
            }
            Request::Attach(id) => s.attach(id, path, None)?,
            Request::Media(kind) => {
                let mut args = add_args(s, kind);
                args["path"] = json!(path);
                s.show_command("stage_add", &args)?;
                self.selected = s.show.items.len() - 1;
            }
            Request::Save | Request::Export | Request::Video => {
                let mut file = path.to_owned();
                let save = matches!(req, Request::Save);
                let video = matches!(req, Request::Video);
                let typed = file.extension().is_some();
                if !typed {
                    file.set_extension(if save {
                        "beamcraft"
                    } else if video {
                        "mp4"
                    } else {
                        "png"
                    });
                }
                if video {
                    let (w, h) = RES[self.video_size];
                    let args = json!({
                        "path":file, "overwrite":typed, "width":w, "height":h,
                        "fps":self.video_fps, "duration":self.video_duration,
                        "quality":QUALITY[self.video_quality], "looks":self.video_looks,
                        "cameras":self.video_cameras, "loop":self.video_loop
                    });
                    s.show_command("render_video", &args)?;
                } else {
                    let (w, h) = RES[self.size];
                    let args =
                        json!({"path":file,"width":w,"height":h,"quality":QUALITY[self.png_quality],"overwrite":typed});
                    s.show_command(if save { "show_save" } else { "render_png" }, &args)?;
                    self.message = format!("Saved {}", file.display());
                }
            }
        }
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Session, dialogs: &mut Dialogs<Request>, error: &mut Option<String>) {
        if self.version != s.show.camera_version {
            self.thumbs.clear();
            self.version = s.show.camera_version;
        }
        self.tab = super::desk::tabs(ui, self.tab, &["Rig", "Looks", "Views", "Stage"]);
        if self.tab == 1 {
            self.looks(ui, s, error);
            return;
        }
        if self.tab == 0 {
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(self.tab)
            .auto_shrink([false, false])
            .show(ui, |ui| self.contents(ui, s, dialogs, error));
    }
    fn looks(&mut self, ui: &mut Ui, s: &mut Session, error: &mut Option<String>) {
        use LookAction::*;
        use egui::{Align, Align2, FontId, Layout, Sense, vec2};
        let names = s.show.looks.names();
        ui.horizontal(|ui| {
            let label = ui.label("Fade");
            s.show.dirty |= ui
                .add(egui::DragValue::new(&mut s.show.fade).speed(0.1).range(0.0..=120.).suffix(" s"))
                .labelled_by(label.id)
                .changed();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("+ Look").on_hover_text("Store current lighting as a new look").clicked() {
                    self.look_editor = Some(LookEditor { original: None, name: String::new(), focus: true });
                }
            });
        });
        if let Some(editor) = &mut self.look_editor {
            let title = ui.strong(if editor.original.is_some() { "Rename look" } else { "Store look" });
            let r =
                ui.add(egui::TextEdit::singleline(&mut editor.name).desired_width(f32::INFINITY)).labelled_by(title.id);
            if std::mem::take(&mut editor.focus) {
                r.request_focus();
            }
            let name = editor.name.trim();
            let duplicate = names.iter().any(|n| n == name);
            if duplicate && editor.original.as_deref() != Some(name) {
                ui.colored_label(ACCENT, "Name already in use");
            }
            let valid = !name.is_empty() && !duplicate;
            let mut save = valid && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut cancel = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
            ui.horizontal(|ui| {
                save |= ui
                    .add_enabled(valid, egui::Button::new(if editor.original.is_some() { "Rename" } else { "Store" }))
                    .clicked();
                cancel |= ui.button("Cancel").clicked();
            });
            if save {
                let result = if let Some(old) = editor.original.as_ref() {
                    s.show.looks.rename(old, name).map(|()| {
                        s.show.dirty = true;
                        for n in &mut self.video_looks {
                            if n == old {
                                *n = name.into();
                            }
                        }
                    })
                } else {
                    s.show_command("look_store", &json!({"name":name})).map(|_| ())
                };
                match result {
                    Ok(()) => {
                        self.look_filter.clear();
                        self.look_editor = None;
                    }
                    Err(e) => *error = Some(e),
                }
            } else if cancel {
                self.look_editor = None;
            }
        } else {
            ui.add(
                egui::TextEdit::singleline(&mut self.look_filter)
                    .hint_text("Filter looks")
                    .desired_width(f32::INFINITY),
            );
        }
        let live = s.input.running();
        if live {
            ui.colored_label(ACCENT, "Stop live input to recall looks.");
        }
        let current = if live { None } else { s.show.looks.current(&s.units) };
        let query = self.look_filter.trim().to_lowercase();
        let mut action = None;
        let width = ui.available_width();
        let number = 34.;
        let menu = 28.;
        let name_width = (width - number - menu).max(40.);
        ui.spacing_mut().item_spacing.y = 1.;
        let (bar, _) = ui.allocate_exact_size(vec2(width, 23.), Sense::hover());
        ui.painter().rect_filled(bar, 3., Color32::from_rgb(23, 26, 32));
        for (x, label) in [(0., "#"), (number, "Look")] {
            ui.painter().text(
                bar.left_center() + vec2(x + 6., 0.),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(11.),
                MUTED,
            );
        }
        egui::ScrollArea::vertical().id_salt("look_rows").auto_shrink([false, false]).show(ui, |ui| {
            let mut empty = true;
            egui::Grid::new("lighting_looks").num_columns(3).spacing(vec2(0., 1.)).min_col_width(0.).show(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    if !query.is_empty() && !name.to_lowercase().contains(&query) {
                        continue;
                    }
                    empty = false;
                    let active = current == Some(name.as_str());
                    let (num, title) = name
                        .split_once(" · ")
                        .filter(|(prefix, _)| prefix.parse::<usize>().ok() == Some(i + 1))
                        .map_or_else(|| (format!("{:02}", i + 1), name.as_str()), |(n, t)| (n.to_owned(), t));
                    let (cell, _) = ui.allocate_exact_size(vec2(number, 28.), Sense::hover());
                    let (body, _) = ui.allocate_exact_size(vec2(name_width, 28.), Sense::hover());
                    let rect = cell.union(body);
                    let row = ui.interact(rect, ui.make_persistent_id(("look", name)), Sense::click());
                    row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Row, !live, active, name));
                    let p = ui.painter();
                    let full = egui::Rect::from_min_max(rect.min, rect.max + vec2(menu, 0.));
                    let fill = if active {
                        ACCENT.gamma_multiply(0.22)
                    } else if row.hovered() {
                        Color32::from_white_alpha(16)
                    } else if i % 2 == 1 {
                        Color32::from_white_alpha(5)
                    } else {
                        Color32::TRANSPARENT
                    };
                    p.rect_filled(full, 3., fill);
                    if active {
                        p.rect_filled(egui::Rect::from_min_size(rect.min, vec2(3., rect.height())), 1., ACCENT);
                    }
                    p.text(
                        cell.left_center() + vec2(6., 0.),
                        Align2::LEFT_CENTER,
                        num,
                        FontId::monospace(11.5),
                        if active { ACCENT } else { MUTED },
                    );
                    let text = egui::WidgetText::from(RichText::new(title).size(12.5)).into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        name_width - 8.,
                        egui::TextStyle::Body,
                    );
                    p.galley(
                        body.left_center() + vec2(6., -text.size().y * 0.5),
                        text,
                        if live { MUTED } else { Color32::WHITE },
                    );
                    if !live && row.clicked() {
                        action = Some(Recall(name.clone()));
                    }
                    let mut actions = |ui: &mut Ui| {
                        if ui.button("Rename…").clicked() {
                            action = Some(Rename(name.clone()));
                            ui.close();
                        }
                        ui.menu_button("Update from current levels", |ui| {
                            if ui.button("Replace saved levels").clicked() {
                                action = Some(Update(name.clone()));
                                ui.close();
                            }
                        });
                        ui.separator();
                        ui.menu_button("Delete…", |ui| {
                            if ui.button("Delete look").clicked() {
                                action = Some(Delete(name.clone()));
                                ui.close();
                            }
                        });
                    };
                    row.context_menu(&mut actions);
                    row.on_hover_text(name);
                    ui.allocate_ui_with_layout(vec2(menu, 28.), Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().button_padding = vec2(4., 2.);
                        ui.push_id(name, |ui| {
                            let menu = ui.add(egui::Button::new("…").frame(false));
                            menu.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Actions for {name}"))
                            });
                            egui::Popup::menu(&menu).show(actions);
                            menu.on_hover_text(format!("Actions for {name}"))
                        });
                    });
                    ui.end_row();
                }
            });
            if empty {
                ui.weak(if names.is_empty() {
                    "Use + Look to store the current lighting."
                } else {
                    "No matching looks"
                });
            }
        });
        let Some(action) = action else {
            return;
        };
        let (cmd, args) = match action {
            Recall(name) => ("look_recall", json!({"name":name,"seconds":s.show.fade})),
            Rename(name) => {
                self.look_editor = Some(LookEditor { original: Some(name.clone()), name, focus: true });
                return;
            }
            Update(name) => ("look_store", json!({"name":name})),
            Delete(name) => ("look_delete", json!({"name":name})),
        };
        *error = s.show_command(cmd, &args).err();
    }

    fn contents(&mut self, ui: &mut Ui, s: &mut Session, dialogs: &mut Dialogs<Request>, error: &mut Option<String>) {
        let mut action = None;
        match self.tab {
            2 => {
                let names = s.show.cameras.keys().cloned().collect::<Vec<_>>();
                let mut pose = s.camera();
                let field = &mut self.view;
                let time = &mut s.show.travel;
                ui.strong("Camera views");
                ui.add(egui::TextEdit::singleline(field).hint_text("View name").desired_width(f32::INFINITY));
                let label = if names.iter().any(|v| v == field.trim()) { "Update view" } else { "Store view" };
                if ui.add_enabled(!field.trim().is_empty(), egui::Button::new(label)).clicked() {
                    action = Some(("camera_store", json!({"name":field.trim()})));
                    self.thumbs.remove(field.trim());
                    field.clear();
                }
                ui.horizontal(|ui| {
                    ui.label("Travel");
                    s.show.dirty |=
                        ui.add(egui::DragValue::new(time).speed(0.1).range(0.0..=120.).suffix(" s")).changed();
                });
                if ui.add(egui::Slider::new(&mut pose.fov, 5.0..=120.).text("FOV").suffix("°")).changed() {
                    action = Some(("camera_set", json!(pose)));
                }
                for name in names {
                    ui.separator();
                    ui.push_id(&name, |ui| {
                        let recall = {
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
                        };
                        if ui.add(egui::Button::new(&name).min_size(egui::vec2(ui.available_width(), 26.))).clicked()
                            || recall
                        {
                            action = Some(("camera_recall", json!({"name":name,"seconds":time})));
                        }
                        ui.horizontal(|ui| {
                            if ui.small_button("Edit").on_hover_text("Use this name for an updated snapshot").clicked()
                            {
                                field.clone_from(&name);
                            }
                            ui.menu_button("Remove", |ui| {
                                if ui.button("Confirm removal").clicked() {
                                    action = Some(("camera_delete", json!({"name":name})));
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

fn track_picker(ui: &mut Ui, title: &str, names: &[String], selected: &mut Vec<String>) {
    selected.retain(|n| names.contains(n));
    egui::CollapsingHeader::new(format!("{title} ({})", selected.len())).id_salt(title).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.small_button("Select all").clicked() {
                *selected = names.to_vec();
            }
            if ui.small_button("Clear").clicked() {
                selected.clear();
            }
            if ui.small_button("Sort").clicked() {
                selected.sort();
            }
        });
        egui::ScrollArea::vertical().id_salt(title).max_height(130.).show(ui, |ui| {
            for name in names {
                let mut on = selected.contains(name);
                let label = selected
                    .iter()
                    .position(|v| v == name)
                    .map_or_else(|| name.clone(), |i| format!("{}. {name}", i + 1));
                if ui.checkbox(&mut on, label).changed() {
                    if on {
                        selected.push(name.clone());
                    } else {
                        selected.retain(|v| v != name);
                    }
                }
            }
        });
    });
}

fn quality_picker(ui: &mut Ui, id: &str, quality: &mut usize) {
    let label = ui.label("Quality");
    let (rect, help) = ui.allocate_exact_size(egui::vec2(18., 22.), egui::Sense::click());
    help.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "About export quality"));
    let color = if help.hovered() { ACCENT } else { MUTED };
    ui.painter().circle_stroke(rect.center(), 7.5, egui::Stroke::new(1.3, color));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "i", egui::FontId::proportional(12.), color);
    let help = help.on_hover_cursor(egui::CursorIcon::PointingHand);
    egui::Popup::from_toggle_button_response(&help).show(|ui| {
        ui.set_max_width(262.);
        ui.strong("Export quality");
        ui.label("Preview uses one pass with the selected preview mode.");
        ui.label("Offline combines four Studio samples for smoother edges.");
        ui.label("Maximum uses 16 samples, individual LEDs and finer shadows. It takes the longest.");
    });
    let names = ["Preview", "Offline", "Maximum"];
    egui::ComboBox::from_id_salt(id)
        .selected_text(names[*quality])
        .show_ui(ui, |ui| {
            for (i, q) in names.iter().enumerate() {
                ui.selectable_value(quality, i, *q);
            }
        })
        .response
        .labelled_by(label.id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn look_row_recalls_and_menu_edits_without_recalling() {
        let mut scene = Session::demo();
        assert_eq!(scene.show.fade, 0.);
        scene.show_command("look_store", &json!({"name":"Opening"})).unwrap();
        scene.units[0].device.as_mut().unwrap().frame[0][0] ^= 1;
        scene.show_command("look_store", &json!({"name":"Finale"})).unwrap();
        let panel = Panel { tab: 1, ..Default::default() };
        let mut h = Harness::builder().with_size(egui::vec2(255., 560.)).build_ui_state(
            |ui, (p, s): &mut (Panel, Session)| {
                let mut err = None;
                p.looks(ui, s, &mut err);
                assert!(err.is_none(), "{err:?}");
            },
            (panel, scene),
        );
        h.run_steps(4);
        h.get_by_label("Opening").click();
        h.run_steps(3);
        let current = |s: &Session| s.show.looks.current(&s.units).map(str::to_owned);
        assert_eq!(current(&h.state().1).as_deref(), Some("Opening"));
        h.get_by_label("Actions for Finale").click();
        h.run_steps(3);
        h.get_by_label("Rename…").click();
        h.run_steps(3);
        assert_eq!(current(&h.state().1).as_deref(), Some("Opening"));
        h.state_mut().0.look_editor.as_mut().unwrap().name = "Outro".into();
        h.run_steps(3);
        h.get_by_label("Rename").click();
        h.run_steps(3);
        h.get_by_label("Outro").click();
        h.run_steps(3);
        assert_eq!(current(&h.state().1).as_deref(), Some("Outro"));
        h.state_mut().0.look_filter = "open".into();
        h.run_steps(3);
        assert!(h.query_by_label("Outro").is_none());
        h.get_by_label("Opening");
    }
}
