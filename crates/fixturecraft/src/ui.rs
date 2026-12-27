use std::sync::{Arc, Mutex};

use crate::Session;
use crate::editor::panel::Panel;
use craft_dialogs::{Answer, Dialogs, FileDialog, Message, MessageButtons, MessageLevel, MessageResult, Wake};
use egui::{Color32, FontFamily, RichText, Ui};
use egui_wgpu::{RenderState, wgpu};
use glam::{Mat4, Vec3};
use lighting_renderer::{Camera, Instance, Mode, Model, Renderer, Settings, Target};
use std::path::PathBuf;

pub const ACCENT: Color32 = Color32::from_rgb(248, 191, 105);
pub const MUTED: Color32 = Color32::from_rgb(155, 164, 179);
pub const PANEL: Color32 = Color32::from_rgb(31, 35, 43);
const INK: Color32 = Color32::from_rgb(232, 235, 240);

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (family, name, bytes) in [
        (FontFamily::Proportional, "Inter", include_bytes!("../../../assets/fonts/Inter-Regular.ttf").as_slice()),
        (
            FontFamily::Monospace,
            "Roboto Mono",
            include_bytes!("../../../assets/fonts/RobotoMono-Regular.ttf").as_slice(),
        ),
    ] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(bytes)));
        fonts.families.get_mut(&family).unwrap().insert(0, name.into());
    }
    craft_ui::fonts::load(ctx, fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = egui::vec2(9., 7.);
        style.spacing.button_padding = egui::vec2(10., 6.);
        style.visuals.panel_fill = PANEL;
        style.visuals.override_text_color = Some(INK);
        style.visuals.selection.bg_fill = Color32::from_rgb(99, 73, 35);
        style.visuals.selection.stroke.color = ACCENT;
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(51, 58, 70);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(51, 58, 70);
        style.visuals.slider_trailing_fill = true;
    });
}

/// A button that opens a menu, marked by a triangle. Actions have none, and
/// titles that end in "…" open a dialog.
pub fn menu_button<R>(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui) -> R) {
    let id = egui::IdSalt::new("menu mark");
    let button = egui::Button::new((title, egui::Atom::custom(id, egui::vec2(10., 6.5)))).atom_ui(ui);
    if let Some((_, rect)) = button.custom_rects().find(|(i, _)| *i == id) {
        // The same mark as on a combo box.
        let color = ui.style().interact(&button.response).fg_stroke.color;
        let corners = vec![rect.left_top(), rect.right_top(), rect.center_bottom()];
        ui.painter().add(egui::Shape::convex_polygon(corners, color, egui::Stroke::NONE));
    }
    egui::Popup::menu(&button.response).show(contents);
}

pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub center: Vec3,
    pub floor: f32,
    pub fov: f32,
}

impl Orbit {
    fn fit(session: &Session) -> Self {
        let (lo, hi) = session.runtime.mesh.flatten().bounds().unwrap_or((Vec3::splat(-200.), Vec3::splat(200.)));
        let size = (hi - lo).max_element().clamp(200., 5000.);
        let floor = lo.z - size * 2.15;
        let mut center = (hi + lo) * 0.5;
        center.z = (hi.z + floor) * 0.5;
        Self { fov: 38., yaw: -1.06, pitch: 0.016, distance: (hi.z - floor) * 1.95, center, floor }
    }

    pub fn orbit(&mut self, delta: egui::Vec2) {
        self.yaw -= delta.x * 0.008;
        let pole = std::f32::consts::FRAC_PI_2 - 0.0001;
        self.pitch = (self.pitch + delta.y * 0.008).clamp(-pole, pole);
    }

    pub fn interact(&mut self, ui: &Ui, response: &egui::Response, size: egui::Vec2) {
        if response.dragged_by(egui::PointerButton::Secondary) {
            let delta =
                response.drag_delta() * (self.distance * 2. * (self.fov * 0.5).to_radians().tan() / size.y.max(1.));
            let (s, c) = self.yaw.sin_cos();
            let right = Vec3::new(-s, c, 0.);
            let up = (self.camera().eye - self.center).normalize().cross(right);
            self.center += up * delta.y - right * delta.x;
        } else if response.dragged() {
            self.orbit(response.drag_delta());
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(100., 2_000_000.);
        }
    }
    fn lens(&mut self, beam: &fixture_runtime::Beam) {
        let dir = beam.direction;
        self.center = beam.origin;
        self.yaw = dir.y.atan2(dir.x);
        self.pitch = dir.z.clamp(-1., 1.).asin();
        self.orbit(egui::Vec2::ZERO);
        self.distance = (beam.radius_mm * 18.).clamp(450., 6000.);
    }

    pub fn camera(&self) -> Camera {
        let (s, c) = self.yaw.sin_cos();
        let (v, h) = self.pitch.sin_cos();
        Camera {
            fov: self.fov,
            eye: self.center + self.distance * Vec3::new(c * h, s * h, v),
            target: self.center,
            floor: self.floor,
        }
    }
}

struct Preview {
    #[cfg(test)]
    rect: egui::Rect,
    rs: RenderState,
    renderer: Renderer,
    model: Option<(u64, Model)>,
    texture: Option<(Target, egui::TextureId)>,
    orbit: Orbit,
}

impl Preview {
    fn show(&mut self, ui: &mut Ui, draft: &Session, editor: &mut Panel, error: &mut Option<String>) {
        let size = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        #[cfg(test)]
        {
            self.rect = rect;
        }
        let px = ui.ctx().pixels_per_point();
        let device = &self.rs.device;
        let limit = device.limits().max_texture_dimension_2d;
        let [w, h] = [size.x, size.y].map(|v| ((v * px).round() as u32).clamp(1, limit));
        let session = editor.preview(draft);
        if self.model.as_ref().is_none_or(|(rev, _)| *rev != session.revision) {
            self.model = Some((session.revision, Model::new(device, &session.runtime.mesh)));
        }
        let o = &mut self.orbit;

        if self.texture.as_ref().is_none_or(|(t, _)| t.color.width() != w || t.color.height() != h) {
            let t = Target::new(device, w, h);
            let mut r = self.rs.renderer.write();
            let id = if let Some((_, id)) = &self.texture {
                r.update_egui_texture_from_wgpu_texture(device, &t.view, wgpu::FilterMode::Linear, *id);
                *id
            } else {
                r.register_native_texture(device, &t.view, wgpu::FilterMode::Linear)
            };
            self.texture = Some((t, id));
        }
        let (target, id) = self.texture.as_ref().unwrap();
        let mut state = session.state();
        let settings = session.preview;
        let painter = ui.painter_at(rect);
        painter.image(*id, rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), Color32::WHITE);
        self.renderer.highlight = match editor.viewport(ui, &response, o, draft, &mut state) {
            Ok(range) => range,
            Err(e) => {
                *error = Some(e);
                None
            }
        };
        self.renderer.settings = settings;
        self.renderer.seconds = ui.input(|i| i.time);
        if state.beams.iter().any(|b| b.animated()) {
            ui.ctx().request_repaint();
        }
        if settings.mode != Mode::Focus && settings.haze > 0. && settings.wisps > 0. && settings.speed > 0. {
            self.renderer.phase += ui.input(|i| i.stable_dt.min(0.1)) * settings.speed * 2.;
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        self.renderer.draw(
            device,
            &self.rs.queue,
            target,
            o.camera(),
            &self.model.as_ref().unwrap().1,
            &[Instance { placement: Mat4::IDENTITY, state: &state }],
        );
        let power =
            state.beams.iter().map(|b| b.level_at(self.renderer.seconds) * b.color.max_element()).fold(0., f32::max);
        let status = if state.beams.is_empty() {
            "No beam geometry".to_string()
        } else {
            format!("Output  {:.0}%", power * 100.)
        };
        painter.text(
            rect.left_top() + egui::vec2(20., 18.),
            egui::Align2::LEFT_TOP,
            status,
            egui::FontId::monospace(12.),
            if power > 0. { ACCENT } else { MUTED },
        );
        painter.text(
            rect.left_bottom() + egui::vec2(20., -16.),
            egui::Align2::LEFT_BOTTOM,
            if editor.active && editor.original.is_some() {
                "Original    /    Switch to draft to edit geometry"
            } else if self.renderer.highlight.is_some() {
                "Drag handles    /    Shift to snap    /    Drag away to orbit"
            } else if editor.active {
                "Click to select    /    Double-click to frame    /    Drag to orbit"
            } else {
                "Drag to orbit    /    Right-drag to pan    /    Scroll to zoom"
            },
            egui::FontId::proportional(12.),
            MUTED,
        );
    }
}

fn percent(ui: &mut Ui, label: &str, desc: &str, value: &mut f32, enabled: bool) {
    ui.horizontal(|ui| {
        let id = ui.add_sized([82., 20.], egui::Label::new(label).halign(egui::Align::Min)).on_hover_text(desc).id;
        ui.spacing_mut().slider_width = (ui.available_width() - 82.).max(40.);
        let mut percent = (*value * 100.).round();
        if ui
            .add_enabled(enabled, egui::Slider::new(&mut percent, 0.0..=100.0).integer().suffix("%"))
            .labelled_by(id)
            .on_hover_text(desc)
            .changed()
        {
            *value = percent / 100.;
        }
    });
}

pub fn exposure(ui: &mut Ui, settings: &mut Settings) {
    ui.horizontal(|ui| {
        let label = ui.add_sized([82., 20.], egui::Label::new("Exposure").halign(egui::Align::Min));
        ui.spacing_mut().slider_width = (ui.available_width() - 96.).max(40.);
        ui.add(egui::Slider::new(&mut settings.exposure_ev, -4.0..=4.0).step_by(0.1).suffix(" EV").fixed_decimals(1))
            .labelled_by(label.id)
            .on_hover_text("One stop doubles or halves the light in the preview. DMX levels stay unchanged.");
    });
}

pub fn room_light(ui: &mut Ui, settings: &mut Settings) {
    percent(
        ui,
        "Fill light",
        "Indirect light reflected from scenery. Zero disables the bounce.",
        &mut settings.fill,
        settings.mode != Mode::Focus,
    );
    percent(ui, "Room light", "Ambient light in the room around the fixtures.", &mut settings.ambient, true);
    if settings.mode != Mode::Focus {
        percent(ui, "Bloom", "Soft halos around bright highlights.", &mut settings.glare, true);
        percent(ui, "Lens flare", "Streaks from visible highlights in the camera lens.", &mut settings.flare, true);
    }
}

pub fn atmosphere(ui: &mut Ui, settings: &mut Settings) {
    ui.horizontal(|ui| {
        ui.strong("Atmosphere");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Reset").clicked() {
                *settings = Settings {
                    mode: settings.mode,
                    exposure_ev: settings.exposure_ev,
                    ambient: settings.ambient,
                    fill: settings.fill,
                    flare: settings.flare,
                    glare: settings.glare,
                    shadows: settings.shadows,
                    reflections: settings.reflections,
                    roughness: settings.roughness,
                    ..Default::default()
                };
            }
        });
    });
    let flowing = settings.haze > 0. && settings.wisps > 0.;
    let hazy = settings.haze > 0.;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        percent(ui, "Haze", "Density of the air. Zero leaves only the lens and floor spot.", &mut settings.haze, true);
        percent(ui, "Wisps", "Contrast of the clouds. Zero gives even haze.", &mut settings.wisps, hazy);
        percent(ui, "Turbulence", "How much the drifting clouds curl and break up.", &mut settings.turbulence, flowing);
        percent(ui, "Speed", "Drift speed. Zero freezes the current pattern.", &mut settings.speed, flowing);
    });
}

pub fn surfaces(ui: &mut Ui, settings: &mut Settings) {
    egui::CollapsingHeader::new("Surface lighting").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut settings.shadows, "Shadows")
                .on_hover_text("Block light when another object lies between the lamp and the surface.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reset").clicked() {
                    let defaults = Settings::default();
                    settings.shadows = defaults.shadows;
                    settings.reflections = defaults.reflections;
                    settings.roughness = defaults.roughness;
                }
            });
        });
        percent(ui, "Reflections", "How strongly the stage reflects the rig.", &mut settings.reflections, true);
        percent(
            ui,
            "Roughness",
            "How broadly reflections spread across the floor.",
            &mut settings.roughness,
            settings.reflections > 0.,
        );
    });
}

/// Returns whether Defaults was explicitly requested, even if the frame already matched.
pub fn channel_controls(ui: &mut Ui, s: &mut Session, error: &mut Option<String>) -> bool {
    controls(ui, s, error, None)
}

fn controls(ui: &mut Ui, s: &mut Session, error: &mut Option<String>, selected: Option<(usize, Option<u32>)>) -> bool {
    let mut defaults = false;
    ui.horizontal_wrapped(|ui| {
        if let Some((i, Some(start))) = selected {
            ui.strong("Test boundary");
            for (name, value) in
                [("Before", start.checked_sub(1)), ("Start", Some(start)), ("After", start.checked_add(1))]
            {
                if let Some(v) = value
                    && v <= s.runtime.channels[i].max
                    && ui.button(format!("{name}  {v}")).clicked()
                {
                    *error = s.set(i, v).err();
                }
            }
        } else {
            ui.strong("Channel controls");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Defaults").clicked() {
                defaults = true;
                s.frame = s.runtime.defaults();
            }
        });
    });

    let state = s.state();
    let raw_values: Vec<_> = {
        let breaks = s.breaks();
        s.runtime.channels.iter().map(|ch| ch.read(&breaks).unwrap()).collect()
    };
    let first = selected.map(|(i, _)| i);
    for i in first.into_iter().chain((0..raw_values.len()).filter(|i| Some(*i) != first)) {
        let original = raw_values[i];
        let ch = &s.runtime.channels[i];
        let mut raw = original;
        let name = &ch.patch.attribute;
        let physical = if let Some(slot) = ch.slot_name(raw) {
            slot.to_string()
        } else {
            match state.channels[i] {
                Some(v) => match ch.active_attribute(raw) {
                    "Gobo1WheelSpin" | "Gobo2WheelSpin" | "Gobo1PosRotate" | "Gobo2PosRotate" | "Prism1PosRotate" => {
                        format!("{v:.1}°/s")
                    }
                    "CTC" | "CTO" | "CTB" if v >= 1000. => format!("{v:.0} K"),
                    "Tint" if v == 0. => "Neutral".into(),
                    "Tint" => format!("{:.0}% {}", v.abs() * 100., if v > 0. { "green" } else { "magenta" }),
                    "Pan" | "Tilt" | "Zoom" | "Gobo1Pos" | "Gobo2Pos" | "Prism1Pos" => format!("{v:.1}°"),
                    "StrobeDuration" => format!("{:.0} ms", v * 1000.),
                    "StrobeDurationCycle" => format!("{:.0}%", v * 100.),
                    a if a.contains("Strobe") && !a.contains("StrobeMode") => format!("{v:.1} Hz"),
                    "Dimmer" | "Iris" | "Frost" | "Frost1" | "Frost2" => format!("{:.1}%", v * 100.),
                    "Shutter1" if v == 0. => "Closed".into(),
                    "Shutter1" if v == 1. => "Open".into(),
                    _ => format!("{v:.2}"),
                },
                None => "Raw only".into(),
            }
        };
        ui.push_id(i, |ui| {
            let label = ui
                .horizontal(|ui| {
                    let title = if ch.patch.geometry != ch.patch.source_geometry {
                        format!("{} · {}", ch.patch.geometry, name)
                    } else {
                        name.clone()
                    };
                    let label = ui.label(RichText::new(title).strong());
                    let slots = ch.patch.offsets.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
                    ui.label(
                        RichText::new(format!("{}.{slots}", ch.patch.dmx_break)).size(11.).monospace().color(MUTED),
                    )
                    .on_hover_text(&ch.patch.geometry);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(physical).color(ACCENT).monospace());
                    });
                    label.id
                })
                .inner;
            ui.spacing_mut().slider_width = ui.available_width() - 76.;
            ui.add(egui::Slider::new(&mut raw, 0..=ch.max).integer())
                .labelled_by(label)
                .on_hover_text(&ch.patch.geometry);
            ui.add_space(1.);
        });
        if raw != original {
            *error = s.set(i, raw).err();
            ui.ctx().request_repaint();
        }
    }
    if !s.runtime.warnings.is_empty() {
        ui.separator();
        ui.colored_label(ACCENT, format!("{} preview warnings", s.runtime.warnings.len()));
        for warning in &s.runtime.warnings {
            ui.label(warning);
        }
    }
    defaults
}

enum Action {
    New(&'static str),
    Open(PathBuf),
    Close,
}
enum Then {
    Open,
    Export(u64),
    Discard(Action, u64),
}
pub struct App {
    session: Arc<Mutex<Session>>,
    preview: Preview,
    dialogs: Dialogs<Then>,
    editor: Panel,
    project: Option<crate::project::Project>,
    closing: bool,
    error: Option<String>,
}

impl App {
    pub fn new(ctx: egui::Context, rs: RenderState, session: Arc<Mutex<Session>>) -> Self {
        let renderer = Renderer::new(&rs.device, &rs.queue);
        let orbit = Orbit::fit(&session.lock().unwrap());
        Self {
            session,
            editor: Panel::default(),
            project: None,
            closing: false,
            preview: Preview {
                #[cfg(test)]
                rect: egui::Rect::NOTHING,
                rs,
                renderer,
                model: None,
                texture: None,
                orbit,
            },
            dialogs: Dialogs::new(Wake::new(move || ctx.request_repaint())),
            error: None,
        }
    }

    pub fn with_project(mut self, project: Option<crate::project::Project>) -> Self {
        self.project = project;
        self
    }

    pub fn with_editor(mut self, edit: bool) -> Self {
        self.editor.active = edit;
        self
    }

    /// Answers must arrive while the window is covered too, so this belongs to `logic`.
    fn answers(&mut self, ctx: &egui::Context, s: &mut Session) {
        for (then, answer) in self.dialogs.take_answers() {
            match (then, answer) {
                (Then::Open, Answer::Paths(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        self.request(ctx, s, Action::Open(path));
                    }
                }
                (Then::Export(rev), Answer::Paths(paths)) => {
                    if let Some(mut path) = paths.into_iter().next() {
                        if rev != s.revision || self.editor.modified() {
                            self.error = Some("The fixture changed. Export again.".into());
                            continue;
                        }
                        let overwrite = path.extension().is_some();
                        if !overwrite {
                            path.set_extension("gdtf");
                        }
                        self.error = s.export(&path, overwrite).err();
                        if self.error.is_none() {
                            self.editor.notice = format!("Exported {}", path.display());
                        }
                    }
                }
                (Then::Discard(action, rev), Answer::Message(MessageResult::Ok | MessageResult::Yes)) => {
                    if rev == s.revision {
                        self.proceed(ctx, s, action);
                    } else {
                        self.error = Some("The fixture changed. Try again.".into());
                    }
                }
                (_, Answer::Unavailable(e)) => self.error = Some(e.to_string()),
                _ => (),
            }
        }
    }

    fn unsaved(&self, s: &Session) -> bool {
        self.editor.modified() || s.dirty() || s.review.is_some()
    }

    fn request(&mut self, ctx: &egui::Context, s: &mut Session, action: Action) {
        if self.project.is_some() && !matches!(action, Action::Close) {
            self.error = Some("Disconnect from StageCraft before opening another profile.".into());
            return;
        }
        if self.unsaved(s) {
            self.dialogs.ask_message(
                Message {
                    level: MessageLevel::Warning,
                    title: "Discard unsaved changes?".into(),
                    description: "This will discard changes and pending fields since your last export.".into(),
                    buttons: MessageButtons::OkCancel,
                },
                Then::Discard(action, s.revision),
            );
        } else {
            self.proceed(ctx, s, action);
        }
    }

    fn proceed(&mut self, ctx: &egui::Context, s: &mut Session, action: Action) {
        let edit = self.editor.active || matches!(action, Action::New(_));
        self.error = match action {
            Action::Open(path) => s.open(&path).map(|()| craft_desktop::note_recent(&path)),
            Action::New(template) => s
                .new_profile(template)
                .and_then(|()| if template == "measured_head" { s.begin_measurements() } else { Ok(()) }),
            Action::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }
        .err();
        if self.error.is_none() {
            self.editor = Panel::default();
            self.editor.active = edit;
            self.preview.orbit = Orbit::fit(s);
        }
    }

    fn show(&mut self, ui: &mut Ui) {
        let session = self.session.clone();
        let mut s = session.lock().unwrap();
        if let Some(link) = &mut self.project
            && !link.bar(ui, &s, &self.editor, &mut self.error)
        {
            self.project = None;
        }
        let dropped = craft_desktop::open_request(ui);
        if let Some(path) = dropped {
            self.request(ui.ctx(), &mut s, Action::Open(path));
        }
        egui::Panel::top("tools")
            .exact_size(54.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin::symmetric(16, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("FixtureCraft").size(18.).strong());
                    ui.separator();
                    if self.project.is_none() {
                        menu_button(ui, "New", |ui| {
                            for (title, template) in [
                                ("Measured moving head", "measured_head"),
                                ("Dimmer", "dimmer"),
                                ("Moving head", "moving_head"),
                                ("Spectrum", "spectrum"),
                            ] {
                                if ui.button(title).clicked() {
                                    ui.close();
                                    self.request(ui.ctx(), &mut s, Action::New(template));
                                }
                            }
                        });
                        if ui.button("Open GDTF…").clicked()
                            || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O))
                        {
                            self.dialogs.ask(FileDialog::open().filter("GDTF", &["gdtf"]), Then::Open);
                        }
                    }
                    if ui
                        .add_enabled(
                            s.review.is_none(),
                            egui::Button::selectable(self.editor.active && s.review.is_none(), "Edit fixture"),
                        )
                        .clicked()
                    {
                        if self.editor.modified() {
                            self.error = Some("Apply or revert the pending fields first.".into());
                        } else {
                            self.editor.active = !self.editor.active;
                            self.editor.original = None;
                        }
                    }
                    if ui
                        .add_enabled(s.review.is_none(), egui::Button::selectable(s.review.is_some(), "Measurements"))
                        .on_hover_text("Review and edit model dimensions in millimetres")
                        .clicked()
                    {
                        if self.editor.modified() {
                            self.error = Some("Apply or revert the pending fields first.".into());
                        } else {
                            self.editor.original = None;
                            self.error = s.begin_measurements().err();
                        }
                    }
                    if ui.add_enabled(s.review.is_none(), egui::Button::new("Export…")).clicked()
                        || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S))
                    {
                        if self.editor.modified() || s.review.is_some() {
                            self.error = Some("Apply or discard pending changes before exporting.".into());
                        } else if let Some(e) = s.errors().first() {
                            self.error = Some(format!("Fix before export: {e}"));
                        } else {
                            let filename = format!("{}@{}@Edit.gdtf", s.file.fixture.manufacturer, s.file.fixture.name)
                                .replace(['/', '\\', ':'], "-");
                            self.dialogs.ask(
                                FileDialog::save().filter("GDTF", &["gdtf"]).file_name(filename),
                                Then::Export(s.revision),
                            );
                        }
                    }
                    ui.separator();
                    if ui.button("Reset view").clicked() {
                        self.preview.orbit = Orbit::fit(s.reviewed_model());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_label("Render")
                            .width(100.)
                            .selected_text(format!("{:?}", s.preview.mode))
                            .show_ui(ui, |ui| {
                                for (mode, desc) in [
                                    (Mode::Focus, "Sharp beam edges and a measuring grid"),
                                    (Mode::Live, "Fast haze and lens glare"),
                                    (Mode::Studio, "Volume scattering through moving haze"),
                                ] {
                                    ui.selectable_value(&mut s.preview.mode, mode, format!("{mode:?}"))
                                        .on_hover_text(desc);
                                }
                            });
                        if ui
                            .add_enabled(!s.runtime.mesh.beams().is_empty(), egui::Button::new("Lens view"))
                            .on_hover_text("Look into the first beam at its current angle")
                            .clicked()
                            && let Some(beam) = s.reviewed_model().state().beams.first()
                        {
                            self.preview.orbit.lens(beam);
                        }
                    });
                });
            });
        if let Some(message) = self.error.clone() {
            egui::Panel::top("error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ACCENT, message);
                    if ui.button("Dismiss").clicked() {
                        self.error = None;
                    }
                });
            });
        }
        if !self.editor.notice.is_empty() {
            egui::Panel::top("exported").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Dismiss").clicked() {
                        self.editor.notice.clear();
                    }
                    ui.label(&self.editor.notice);
                });
            });
        }
        let reviewing = s.review.is_some();
        if self.editor.active || reviewing {
            if reviewing {
                self.editor.original = None;
                self.editor.notice.clear();
                if let Err(e) = s.review_panels(ui) {
                    self.error = Some(e);
                }
                if s.review.is_none() {
                    self.editor.active = true;
                }
            } else {
                self.editor.show(ui, &mut s, &mut self.error);
            }
            egui::Panel::bottom("test faders")
                .default_size(150.)
                .min_size(70.)
                .max_size(300.)
                .resizable(true)
                .frame(egui::Frame::NONE.fill(PANEL).inner_margin(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .id_salt(self.editor.test_channel(&s).map(|p| p.0))
                        .show(ui, |ui| {
                            let selected = if reviewing { None } else { self.editor.test_channel(&s) };
                            controls(ui, &mut s, &mut self.error, selected);
                        });
                });
        } else {
            egui::Panel::right("controls")
                .default_size(325.)
                .min_size(280.)
                .max_size(465.)
                .frame(egui::Frame::NONE.fill(PANEL).inner_margin(18))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.label(RichText::new(&s.file.fixture.manufacturer).color(MUTED));
                        ui.label(RichText::new(&s.file.fixture.name).size(23.).strong());

                        let mut mode = s.mode.clone();
                        egui::ComboBox::from_label("DMX mode")
                            .width(ui.available_width() - 90.)
                            .selected_text(&mode)
                            .show_ui(ui, |ui| {
                                for m in &s.file.fixture.modes {
                                    ui.selectable_value(&mut mode, m.name.clone(), &m.name);
                                }
                            });
                        if mode != s.mode {
                            self.error = s.select(&mode).err();
                        }
                        let slots: usize = s.frame.iter().map(Vec::len).sum();
                        let axes = s.runtime.mesh.axes().len();
                        let beams = s.runtime.mesh.beams().len();
                        ui.label(
                            RichText::new(format!(
                                "{slots} {}   /   {axes} {}   /   {beams} {}",
                                if slots == 1 { "slot" } else { "slots" },
                                if axes == 1 { "axis" } else { "axes" },
                                if beams == 1 { "beam" } else { "beams" }
                            ))
                            .color(MUTED)
                            .size(12.),
                        );
                        ui.separator();
                        exposure(ui, &mut s.preview);
                        room_light(ui, &mut s.preview);
                        if s.preview.mode != Mode::Focus {
                            atmosphere(ui, &mut s.preview);
                            surfaces(ui, &mut s.preview);
                        }
                        ui.separator();
                        channel_controls(ui, &mut s, &mut self.error);
                    });
                });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if reviewing {
                s.sync_review();
                self.preview.show(ui, s.reviewed_model(), &mut Panel::default(), &mut self.error);
            } else {
                self.preview.show(ui, &s, &mut self.editor, &mut self.error);
            }
        });
        if let Err(e) = self.editor.finish_drag(&mut s) {
            self.error = Some(e);
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let session = self.session.clone();
        let mut s = session.lock().unwrap();
        self.answers(ctx, &mut s);
        if craft_desktop::hold_close(ctx, !self.closing && self.unsaved(&s)) && !self.dialogs.is_open() {
            self.request(ctx, &mut s, Action::Close);
            self.dialogs.show_pending(Some(&*frame));
        }
        // A linked editor may be completely covered by the visualizer.
        if let Some(link) = &mut self.project {
            if link.poll(ctx, &mut s, &mut self.editor, &mut self.error) {
                link.sync(&s, &self.editor);
            } else {
                self.project = None;
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.show(ui);
        self.dialogs.show_pending(Some(&*frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn measurement_preview() {
        use egui_kittest::kittest::Queryable;
        use serde_json::json;
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let mut s = Session::demo();
        s.preview.speed = 0.;
        let revision = s.execute("fixture_new", &json!({"template":"measured_head"})).unwrap()["revision"].clone();
        let data = json!({"revision":revision,"measurements":[
            {"key":"base_width","mm":448,"basis":"drawing","source":"Front elevation · 1"},
            {"key":"base_depth","mm":280,"basis":"drawing","source":"Side elevation · 2"},
            {"key":"base_height","mm":90,"basis":"measured","source":"Mount to underside"},
            {"key":"yoke_width","mm":385,"basis":"estimate","source":"Scaled from front view"},
            {"key":"yoke_depth","mm":105,"basis":"estimate","source":"Side view"},
            {"key":"head_width","mm":260,"basis":"drawing","source":"Section A"},
            {"key":"overall_height","mm":540,"basis":"drawing","source":"Side elevation · 2"}
        ]});
        let session = Arc::new(Mutex::new(s));
        let app = App::new(egui::Context::default(), rs, session.clone());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(setup)
            .with_max_steps(16)
            .with_size(egui::vec2(1360., 860.))
            .renderer(renderer)
            .build_ui_state(|ui, a: &mut App| a.show(ui), app);
        h.run();
        session.lock().unwrap().execute("fixture_model_propose", &data).unwrap();
        h.step();
        h.run();
        let proposal = h.render().unwrap();
        if let Ok(path) = std::env::var("FIXTURECRAFT_MEASURE_SCREENSHOT") {
            proposal.save(path).unwrap();
        }
        h.get_by_label("Show current").click();
        h.run();
        assert_ne!(h.render().unwrap().as_raw(), proposal.as_raw());
        h.get_by_label("Show proposal").click();
        h.run();
        let field = h.get_by_label("Base width").rect().center();
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let inspect =
            || session.lock().unwrap().execute("fixture_model_inspect", &json!({})).unwrap()["proposal"].clone();
        let id = inspect()["id"].clone();
        let end = field + egui::vec2(34., 0.);
        h.hover_at(field);
        h.run();
        h.event(pointer(field, true));
        h.run();
        h.event(egui::Event::PointerMoved(end));
        h.run();
        h.event(pointer(end, false));
        h.run();
        let updated = inspect();
        assert_ne!(id, updated["id"]);
        assert_eq!(updated["measurements"][0]["submitted_mm"], 448.);
        assert_ne!(updated["measurements"][0]["mm"], 448.);
        assert!(session.lock().unwrap().execute("fixture_model_apply", &json!({"id":id})).is_err());
        let tick = h.get_by_label("Base depth").rect().right_center() + egui::vec2(14., 0.);
        h.hover_at(tick);
        h.run();
        h.event(pointer(tick, true));
        h.event(pointer(tick, false));
        h.run();
        assert_eq!(inspect()["measurements"][1]["enabled"], false);
        h.get_by_label("Apply changes").click();
        h.run();
        assert!(session.lock().unwrap().review.is_none());
        assert_eq!(session.lock().unwrap().file.fixture.model("Base").unwrap().width_m, 0.255);
        assert!(session.lock().unwrap().can_undo());
        h.get_by_label("Undo").click();
        h.run();
        assert!(!session.lock().unwrap().can_undo());
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn geometry_viewport() {
        use egui::{Event, Modifiers, PointerButton, Pos2};
        use egui_kittest::kittest::Queryable;
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let session = Arc::new(Mutex::new(Session::demo()));
        session.lock().unwrap().preview.speed = 0.;
        let app = App::new(egui::Context::default(), rs, session.clone()).with_editor(true);
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(setup)
            .with_max_steps(16)
            .with_size(egui::vec2(1320., 820.))
            .renderer(renderer)
            .build_ui_state(|ui, a: &mut App| a.show(ui), app);
        h.run();
        let head = session.lock().unwrap().runtime.mesh.parts.iter().position(|p| p.instance.name == "Head").unwrap();
        let project = |app: &App| {
            let rect = app.preview.rect;
            let vp = app.preview.orbit.camera().projection(rect.aspect_ratio());
            let g = session.lock().unwrap().state().transforms[head].w_axis.truncate();
            let p = vp.project_point3(g);
            rect.center() + egui::vec2(p.x * rect.width(), -p.y * rect.height()) * 0.5
        };
        let pointer = |pos: Pos2, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let center = project(h.state());
        h.hover_at(center);
        h.run();
        h.event(pointer(center, true));
        h.event(pointer(center, false));
        h.run();
        if h.state().preview.renderer.highlight.as_ref().unwrap().start != head {
            h.get_by_label("Select joint").click();
            h.run();
        }
        assert_eq!(h.state().preview.renderer.highlight.as_ref().unwrap().start, head);
        h.get_by_label("Frame part").click();
        h.run();
        let before = session.lock().unwrap().state().beams[0].origin;
        let start = project(h.state()) - egui::vec2(0., 60.);
        let end = start - egui::vec2(0., 40.);
        let pitch = h.state().preview.orbit.pitch;
        for cancel in [true, false] {
            h.hover_at(start);
            h.run();
            h.event(pointer(start, true));
            h.run();
            h.event(Event::PointerMoved(end));
            h.run();
            assert!(!session.lock().unwrap().dirty());
            if cancel {
                h.key_press(egui::Key::Escape);
                h.run();
            }
            h.event(pointer(end, false));
            h.run();
            assert_eq!(h.state().preview.orbit.pitch, pitch);
            assert_eq!(session.lock().unwrap().dirty(), !cancel);
        }
        let offset = session.lock().unwrap().state().beams[0].origin - before;
        assert!(offset.z > 10. && offset.truncate().length() < 0.001, "{offset:?}");
        h.get_by_label("Undo").click();
        h.run();
        assert!(!session.lock().unwrap().can_undo());
        for button in ["Rotate", "Edit pivot"] {
            h.get_by_label(button).click();
            h.run();
        }
        if let Ok(path) = std::env::var("FIXTURECRAFT_GEOMETRY_SCREENSHOT") {
            h.render().unwrap().save(path).unwrap();
        }
        let center = project(h.state());
        let start = center + egui::vec2(62., -48.);
        let end = center + egui::vec2(45., -65.);
        h.hover_at(start);
        h.run();
        h.event(pointer(start, true));
        h.run();
        h.event(Event::PointerMoved(end));
        h.run();
        h.event(pointer(end, false));
        h.run();
        let s = session.lock().unwrap();
        assert!(s.can_undo(), "rotation drag should move the pivot");
        assert!(s.state().beams[0].origin.abs_diff_eq(before, 0.01));
        let axis = s.runtime.mesh.parts[head].instance.local;
        assert!(!glam::Mat3::from_mat4(axis).abs_diff_eq(glam::Mat3::IDENTITY, 0.01));
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn edit_preview() {
        use egui_kittest::kittest::Queryable;
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let session = Arc::new(Mutex::new(Session::demo()));
        session.lock().unwrap().preview.speed = 0.;
        let app = App::new(egui::Context::default(), rs, session.clone());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(setup)
            .with_max_steps(12)
            .with_size(egui::vec2(1320., 820.))
            .renderer(renderer)
            .build_ui_state(|ui, app: &mut App| app.show(ui), app);
        h.run();
        for button in ["Edit fixture", "DMX", "8/1  Open"] {
            h.get_by_label(button).click();
            h.run();
        }
        h.get_by_label("Before  7").click();
        h.run();
        assert_eq!(session.lock().unwrap().state().beams[0].intensity, 0.);
        h.get_by_label("DMX start").focus();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_by_label("DMX start").type_text("7/1");
        h.run();
        h.get_by_label("Apply").click();
        h.run();
        assert_eq!(session.lock().unwrap().state().beams[0].intensity, 1.);
        let draft = h.render().unwrap();
        if let Ok(path) = std::env::var("FIXTURECRAFT_EDITOR_SCREENSHOT") {
            draft.save(path).unwrap();
        }
        h.get_by_label("Show original").click();
        h.run();
        let original = h.render().unwrap();
        let bright = |img: &image::RgbaImage| {
            img.enumerate_pixels()
                .filter(|(x, y, p)| (270..970).contains(x) && (120..620).contains(y) && p[0] > 180)
                .count()
        };
        assert!(bright(&draft) > bright(&original) + 100);
        for button in ["Show draft", "Undo"] {
            h.get_by_label(button).click();
            h.run();
        }
        assert_eq!(session.lock().unwrap().state().beams[0].intensity, 0.);
        h.get_by_label("Redo").click();
        h.run();
        assert_eq!(session.lock().unwrap().state().beams[0].intensity, 1.);
        for button in ["Geometry", "Base", "Models", "BaseModel", "Wheels", "Add first wheel", "Apply"] {
            h.get_by_label(button).click();
            h.run();
        }
        assert_eq!(session.lock().unwrap().file.fixture.wheels.len(), 1);
    }

    #[test]
    fn orbit_can_look_up_from_under_the_floor() {
        let mut orbit = Orbit::fit(&Session::demo());
        orbit.orbit(egui::vec2(0., -500.));
        let camera = orbit.camera();
        assert!(camera.eye.z < camera.floor);
        assert!((camera.target - camera.eye).normalize().z > 0.999);
    }

    #[test]
    #[ignore = "requires a native wgpu adapter"]
    fn preview() {
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let session = Arc::new(Mutex::new(Session::demo()));
        session.lock().unwrap().preview.speed = 0.;
        let app = App::new(egui::Context::default(), rs, session.clone());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(setup)
            .with_max_steps(12)
            .with_size(egui::vec2(1120., 760.))
            .renderer(renderer)
            .build_ui_state(|ui, app: &mut App| app.show(ui), app);
        h.run();
        let open = h.render().unwrap();
        if let Ok(path) = std::env::var("FIXTURECRAFT_SCREENSHOT") {
            open.save(path).unwrap();
        }
        assert_eq!(h.state().preview.renderer.phase, 0.);
        session.lock().unwrap().preview.speed = Settings::default().speed;
        h.step();
        h.step();
        assert!(h.state().preview.renderer.phase > 0.);
        session.lock().unwrap().preview.speed = 0.;
        let frozen = h.state().preview.renderer.phase;
        session.lock().unwrap().set(3, 7).unwrap();
        h.step();
        h.run();
        let closed = h.render().unwrap();
        assert_eq!(h.state().preview.renderer.phase, frozen);
        let bright = |img: &image::RgbaImage| {
            img.enumerate_pixels().filter(|(x, y, p)| *x < 740 && *y > 400 && p[0] > 180).count()
        };
        assert!(bright(&open) > bright(&closed) + 1000);
        let mut capture = |name: &str, change: fn(&mut Preview, &mut Session)| {
            change(&mut h.state_mut().preview, &mut session.lock().unwrap());
            h.step();
            h.run();
            let image = h.render().unwrap();
            if let Some(path) = std::env::var_os("FIXTURECRAFT_SCREENSHOT") {
                image.save(std::path::Path::new(&path).with_file_name(format!("fixturecraft-{name}.png"))).unwrap();
            }
            image
        };
        let clear = capture("clear", |_, s| {
            s.set(3, 255).unwrap();
            s.preview.haze = 0.;
        });
        let shifted = capture("shifted", |p, s| {
            s.preview.haze = Settings::default().haze;
            p.renderer.phase = 2.3;
        });
        let region = |img: &image::RgbaImage| -> u64 {
            (350..580).flat_map(|y| (320..470).map(move |x| img.get_pixel(x, y)[0] as u64)).sum()
        };
        assert!(region(&open) > region(&clear) + 100000);
        assert!(bright(&clear) > bright(&closed) + 1000);
        assert_ne!(region(&open), region(&shifted));
        let live = capture("live", |_, s| {
            s.preview.mode = Mode::Live;
        });
        let focus = capture("focus", |_, s| {
            s.preview.mode = Mode::Focus;
        });
        assert_ne!(region(&live), region(&focus));
        capture("angle", |p, s| {
            s.preview.mode = Mode::Studio;
            p.orbit.pitch = -0.83;
        });
        let below = capture("below", |p, _| {
            p.orbit.orbit(egui::vec2(0., -500.));
        });
        assert!(below.get_pixel(396, 406)[0] > 230);
        let lens = capture("lens", |p, s| {
            p.orbit.lens(&s.state().beams[0]);
        });
        let clear_glow = capture("clear-glow", |_, s| s.preview.haze = 0.);
        let clean_lens = capture("lens-glass", |_, s| {
            s.preview.glare = 0.;
        });
        assert!(bright(&clear_glow) > bright(&clean_lens) + 500);
        let dark = capture("dark", |_, s| {
            s.preview.glare = 1.;
            s.set(3, 0).unwrap();
        });
        assert!(clean_lens.get_pixel(396, 406)[0] > 230);
        assert!(dark.get_pixel(396, 406)[0] < 160);
        assert!(bright(&lens) > bright(&clean_lens) + 500);
        let dimmed = capture("dimmed", |_, s| {
            s.set(3, 255).unwrap();
            s.set(2, 0).unwrap();
        });
        assert_eq!(region(&dark), region(&dimmed));
    }
}
