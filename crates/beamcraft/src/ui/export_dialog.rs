//! MP4 options with a measured estimate of the render time.
use super::*;

#[derive(PartialEq, Clone, Copy)]
enum Camera {
    Recorded,
    Current,
    Views,
}

pub struct Dialog {
    open: bool,
    size: usize,
    quality: usize,
    fps: u32,
    duration: f64,
    looping: bool,
    looks: Vec<String>,
    cameras: Vec<String>,
    /// Recording to render. None plays the looks.
    take: Option<String>,
    start: f64,
    camera: Camera,
    /// Options last seen, when they changed and whether they were measured.
    asked: Option<(Value, f64, bool)>,
}

impl Default for Dialog {
    fn default() -> Self {
        Self {
            open: false,
            size: 1,
            quality: 0,
            fps: 25,
            duration: 10.,
            looping: false,
            looks: vec![],
            cameras: vec![],
            take: None,
            start: 0.,
            camera: Camera::Current,
            asked: None,
        }
    }
}

/// Whole seconds in words, rounded up so an estimate does not promise too much.
fn span(seconds: f64) -> String {
    let s = seconds.ceil() as u64;
    match s {
        0..90 => format!("{s} s"),
        90..3600 => format!("{} min", s.div_ceil(60)),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

pub fn progress(status: &Value) -> String {
    let mut out = format!("{} / {} frames", status["frames"], status["total"]);
    if let Some(left) = status["remaining_s"].as_f64() {
        out += &format!("  ·  about {} left", span(left));
    }
    out
}

impl Dialog {
    #[cfg(test)]
    pub fn show_looks(&mut self) {
        self.take = None;
    }

    pub fn open(&mut self, s: &mut Session) {
        self.open = true;
        self.asked = None;
        // The scene may have changed since the last measurement.
        s.video.drop_estimate();
    }

    pub fn open_take(&mut self, s: &mut Session, name: &str) {
        self.open(s);
        self.select(s, Some(name.into()));
    }

    fn select(&mut self, s: &Session, take: Option<String>) {
        if let Some(t) = take.as_ref().and_then(|n| s.show.takes.get(n)) {
            self.start = 0.;
            self.duration = t.seconds();
            self.camera = if t.has_moves() { Camera::Recorded } else { Camera::Current };
        } else if self.take.is_some() {
            self.duration = 10.;
        }
        self.take = take;
    }

    pub fn rename_look(&mut self, old: &str, new: &str) {
        for n in self.looks.iter_mut().filter(|n| *n == old) {
            *n = new.into();
        }
    }

    pub fn args(&self, s: &Session) -> Value {
        let (w, h) = RES[self.size];
        let mut args =
            json!({"width":w,"height":h,"fps":self.fps,"duration":self.duration,"quality":QUALITY[self.quality]});
        if let Some(name) = self.take.as_ref().filter(|n| s.show.takes.contains_key(*n)) {
            args["take"] = json!(name);
            args["start"] = json!(self.start);
            args["recorded_camera"] = json!(self.camera == Camera::Recorded);
            args["cameras"] = json!(if self.camera == Camera::Views { self.cameras.as_slice() } else { &[] });
        } else {
            args["looks"] = json!(self.looks);
            args["cameras"] = json!(self.cameras);
            args["loop"] = json!(self.looping);
        }
        args
    }

    pub fn show(&mut self, ctx: &egui::Context, dialogs: &mut Dialogs<Request>, s: &mut Session) {
        if self.take.as_ref().is_some_and(|n| !s.show.takes.contains_key(n)) {
            self.select(s, None);
        }
        let mut open = self.open;
        let at = ctx.content_rect().center() - egui::vec2(215., 230.);
        egui::Window::new("Export MP4").open(&mut open).default_pos(at).resizable(true).default_width(430.).show(
            ctx,
            |ui| {
                egui::ScrollArea::vertical().max_height(400.).show(ui, |ui| self.contents(ui, s));
                ui.separator();
                self.status(ui, dialogs, s);
            },
        );
        if self.open && !open {
            s.video.drop_estimate();
        }
        self.open = open;
    }

    fn contents(&mut self, ui: &mut Ui, s: &mut Session) {
        ui.spacing_mut().interact_size.y = 28.;
        egui::Grid::new("video_options").num_columns(2).spacing([14., 8.]).show(ui, |ui| {
            let label = ui.label("Show");
            let mut take = self.take.clone();
            let length = |n: &String| format!("{n}  ·  {}", clock(s.show.takes[n].seconds()));
            egui::ComboBox::from_id_salt("video_source")
                .width(230.)
                .truncate()
                .selected_text(take.as_ref().map_or("Looks and views".into(), length))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut take, None, "Looks and views");
                    for name in s.show.takes.keys() {
                        ui.selectable_value(&mut take, Some(name.clone()), length(name));
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text("Record DMX input in the Takes tab to render it here.");
            if take != self.take {
                self.select(s, take);
            }
            ui.end_row();

            if let Some(t) = self.take.as_ref().and_then(|n| s.show.takes.get(n)) {
                let label = ui.label("Camera");
                let name = |c| match c {
                    Camera::Recorded => "Recorded moves",
                    Camera::Current => "Current view",
                    Camera::Views => "Stored views",
                };
                egui::ComboBox::from_id_salt("video_camera")
                    .width(230.)
                    .selected_text(name(self.camera))
                    .show_ui(ui, |ui| {
                        for c in [Camera::Recorded, Camera::Current, Camera::Views] {
                            let there = match c {
                                Camera::Recorded => t.has_moves(),
                                Camera::Current => true,
                                Camera::Views => !s.show.cameras.is_empty(),
                            };
                            ui.add_enabled_ui(there, |ui| ui.selectable_value(&mut self.camera, c, name(c)));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                ui.label("Range");
                ui.horizontal(|ui| {
                    let end = t.seconds();
                    let from = ui.label("from");
                    let start = egui::DragValue::new(&mut self.start).range(0. ..=(end - 0.1).max(0.)).speed(0.1);
                    ui.add(start.suffix(" s").max_decimals(1)).labelled_by(from.id);
                    self.duration = self.duration.min(end - self.start);
                    let to = ui.label("for");
                    let length = egui::DragValue::new(&mut self.duration).range(0.04..=end - self.start).speed(0.1);
                    ui.add(length.suffix(" s").max_decimals(1)).labelled_by(to.id);
                });
                ui.end_row();
            } else {
                let label = ui.label("Duration");
                ui.horizontal(|ui| {
                    let length = egui::DragValue::new(&mut self.duration).range(0.1..=crate::take::MAX_SECONDS);
                    ui.add(length.speed(0.1).suffix(" s")).labelled_by(label.id);
                    ui.checkbox(&mut self.looping, "Loop tracks");
                });
                ui.end_row();
            }

            let label = ui.label("Size");
            egui::ComboBox::from_id_salt("video_size")
                .width(230.)
                .selected_text(size_name(self.size))
                .show_ui(ui, |ui| {
                    for i in 0..RES.len() {
                        ui.selectable_value(&mut self.size, i, size_name(i));
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();

            let label = ui.label("Frame rate");
            egui::ComboBox::from_id_salt("video_fps")
                .width(230.)
                .selected_text(format!("{} fps", self.fps))
                .show_ui(ui, |ui| {
                    for fps in [24, 25, 30, 50, 60] {
                        ui.selectable_value(&mut self.fps, fps, format!("{fps} fps"));
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();
            quality_row(ui, "video_quality", &mut self.quality);
            ui.end_row();
        });
        if self.take.is_none() {
            ui.label("Choose looks and views in playback order. An empty track keeps its current state.");
            track_picker(ui, "Looks", &s.show.looks.names(), &mut self.looks);
        }
        if self.take.is_none() || self.camera == Camera::Views {
            let names: Vec<_> = s.show.cameras.keys().cloned().collect();
            track_picker(ui, "Cameras", &names, &mut self.cameras);
        }
    }

    fn status(&mut self, ui: &mut Ui, dialogs: &mut Dialogs<Request>, s: &mut Session) {
        if !s.video.running() {
            self.measure(ui, s);
        }
        let status = s.video.status();
        let state = status["state"].as_str().unwrap_or("idle");
        if s.video.running() {
            let share = status["frames"].as_f64().unwrap_or(0.) / status["total"].as_f64().unwrap_or(1.);
            ui.add(egui::ProgressBar::new(share as f32).text(progress(&status)));
            if state == "running" && ui.button("Cancel export").clicked() {
                s.video.cancel();
            }
            ui.weak("Keep BeamCraft open until rendering finishes.");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        if state != "idle" {
            ui.label(format!("{}: {}", state, status["path"].as_str().unwrap_or("")));
            if let Some(err) = status["error"].as_str() {
                ui.colored_label(Color32::LIGHT_RED, err);
            }
        }
        let frames = (self.duration * f64::from(self.fps)).round().max(1.);
        let estimate = &status["estimate"];
        ui.horizontal(|ui| match (estimate["state"].as_str(), estimate["seconds"].as_f64()) {
            (_, Some(seconds)) => {
                ui.strong(format!("Render time: about {}", span(seconds)));
                ui.weak(format!("{frames} frames")).on_hover_text(
                    "Measured on a few frames of this export. Other work on the graphics card makes it slower.",
                );
            }
            (Some("failed"), _) => {
                ui.colored_label(Color32::LIGHT_RED, estimate["error"].as_str().unwrap_or("No estimate"));
            }
            _ => {
                ui.spinner();
                ui.label("Measuring the render time…");
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
            }
        });
        if ui.button("Export MP4…").clicked() {
            let name = self.take.as_deref().unwrap_or("Stage");
            dialogs
                .ask(FileDialog::save().filter("MP4 video", &["mp4"]).file_name(format!("{name}.mp4")), Request::Video);
        }
        ui.weak("H.264, no sound. Needs FFmpeg.");
    }

    /// Measure once the options rest, so that dragging a value starts one run.
    fn measure(&mut self, ui: &Ui, s: &mut Session) {
        let args = self.args(s);
        let now = ui.input(|i| i.time);
        if self.asked.as_ref().is_none_or(|(old, ..)| *old != args) {
            self.asked = Some((args, now, false));
        }
        let (args, since, done) = self.asked.as_mut().unwrap();
        if !*done && now - *since > 0.4 {
            *done = true;
            // Invalid options show up again when exporting.
            let _ = s.show_command("render_estimate", args);
        } else if !*done {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

pub(super) fn size_name(i: usize) -> String {
    let (w, h) = RES[i];
    format!("{w} × {h}  ·  {}", ["HD", "Full HD", "QHD", "4K"][i])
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

pub(super) fn quality_row(ui: &mut Ui, id: &str, quality: &mut usize) {
    let label = ui.label("Quality");
    ui.horizontal(|ui| {
        let (rect, help) = ui.allocate_exact_size(egui::vec2(18., 22.), egui::Sense::click());
        help.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "About export quality"));
        let color = if help.hovered() { ACCENT } else { MUTED };
        ui.painter().circle_stroke(rect.center(), 7.5, egui::Stroke::new(1.3, color));
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "i", egui::FontId::proportional(12.), color);
        let help = help.on_hover_cursor(egui::CursorIcon::PointingHand);
        egui::Popup::from_toggle_button_response(&help).show(|ui| {
            ui.set_max_width(262.);
            ui.strong("Export quality");
            ui.label(
                "Preview renders one pass in the selected preview mode, as the window does while something moves.",
            );
            ui.label("Offline combines four Studio samples for smoother edges.");
            ui.label("Maximum uses 16 samples, individual LEDs and finer shadows. It takes the longest.");
        });
        let names = ["Preview", "Offline", "Maximum"];
        egui::ComboBox::from_id_salt(id)
            .width(203.)
            .selected_text(names[*quality])
            .show_ui(ui, |ui| {
                for (i, q) in names.iter().enumerate() {
                    ui.selectable_value(quality, i, *q);
                }
            })
            .response
            .labelled_by(label.id);
    });
}
