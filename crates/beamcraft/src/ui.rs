pub(crate) mod export;
mod rehearsal;
use crate::Session;
use craft_dialogs::{Answer, Dialogs, FileDialog, Message, MessageButtons, MessageLevel, MessageResult, Wake};
use egui::{Color32, RichText, Ui};
use egui_wgpu::{RenderState, wgpu};
use fixture_runtime::State;
use fixturecraft::ui::{ACCENT, MUTED, Orbit, PANEL, atmosphere, channel_controls};
use glam::Vec3;
use lighting_renderer::{Batch, Instance, Mode, Model, Renderer, Target};
use std::sync::{Arc, Mutex};

struct Group {
    model: Model,
    units: Vec<usize>,
}

struct Scene {
    generation: u64,
    extras: Vec<(usize, Model)>,
    frames: Vec<usize>,
    revision: u64,
    scenery: Vec<Model>,
    groups: Vec<Group>,
}

impl Scene {
    fn render(
        &mut self,
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &Target,
        camera: lighting_renderer::Camera,
        s: &Session,
    ) -> bool {
        for (model, source) in self.scenery.iter_mut().zip(&s.scenery) {
            model.finish = source.surface.change.finish();
        }
        let mut effects = lighting_renderer::Effects::default();
        effects.counts[2] = renderer.effects.counts[2];
        effects.counts[3] = if effects.counts[2] > 0. { renderer.effects.counts[3] } else { 0.5 };
        s.show.fog.effects(&s.units, &mut effects);
        effects.drift[..3].copy_from_slice(&(Vec3::from(s.show.fog.wind) * s.show.time as f32 * 1000.).to_array());
        let mut video = false;
        let mut layer = s.pictures.pixels.len();
        for (i, item) in s.show.items.iter().enumerate() {
            if let Some(clip) = &item.clip {
                let frame = clip.index(s.show.time);
                if frame != self.frames[i] {
                    renderer.video_frame(queue, layer as u32, &clip.frames[frame]);
                    self.frames[i] = frame;
                }
                if item.kind == crate::stage::Kind::Projector {
                    effects.projectors[effects.counts[0] as usize] = item.projection(layer);
                    effects.counts[0] += 1.;
                }
                layer += 1;
                video |= clip.frames.len() > 1;
            }
        }
        renderer.effects = effects;
        let states: Vec<_> = s.units.iter().map(|u| u.live.as_ref().or(u.device.as_ref()).map(|d| d.state())).collect();
        let rigid = State { channels: vec![], transforms: vec![glam::Mat4::IDENTITY], beams: vec![] };
        let static_instances: Vec<Vec<_>> = s
            .scenery
            .iter()
            .map(|m| m.placements.iter().map(|&placement| Instance { placement, state: &rigid }).collect())
            .collect();
        let fixtures: Vec<Vec<_>> = self
            .groups
            .iter()
            .map(|g| {
                g.units
                    .iter()
                    .map(|&i| Instance { placement: s.units[i].world, state: states[i].as_ref().unwrap() })
                    .collect()
            })
            .collect();
        let extras: Vec<_> = self
            .extras
            .iter_mut()
            .map(|(index, model)| {
                let item = &s.show.items[*index];
                if item.kind == crate::stage::Kind::Wall {
                    model.finish.color = Some(Vec3::splat(item.brightness));
                }
                [Instance { placement: item.placement(), state: &rigid }]
            })
            .collect();
        let batches: Vec<_> = self
            .scenery
            .iter()
            .zip(&static_instances)
            .map(|(model, instances)| Batch { model, instances })
            .chain(self.extras.iter().zip(&extras).map(|((_, model), instances)| Batch { model, instances }))
            .chain(self.groups.iter().zip(&fixtures).map(|(g, instances)| Batch { model: &g.model, instances }))
            .collect();
        let animated = self
            .groups
            .iter()
            .flat_map(|g| &g.units)
            .any(|&i| states[i].as_ref().is_some_and(|s| s.beams.iter().any(|b| b.animated())));
        renderer.draw_scene(device, queue, target, camera, &batches);
        animated || video
    }
    fn textures(renderer: &mut Renderer, device: &wgpu::Device, queue: &wgpu::Queue, s: &Session) {
        if s.show.items.iter().all(|i| i.clip.is_none()) {
            renderer.set_pictures(device, queue, &s.pictures.pixels);
        } else {
            let mut pictures = s.pictures.pixels.clone();
            pictures.extend(s.show.items.iter().filter_map(|i| i.clip.as_ref().map(|c| c.frames[0].clone())));
            renderer.set_pictures(device, queue, &pictures);
        }
    }
    fn upload(device: &wgpu::Device, s: &Session) -> Self {
        let scenery = s.scenery.iter().map(|m| Model::painted(device, &m.mesh, &m.paint)).collect();
        let mut groups = Vec::<Group>::new();
        let mut indices = std::collections::HashMap::new();
        for (i, u) in s.units.iter().enumerate() {
            if u.hidden {
                continue;
            }
            let Some(d) = &u.device else { continue };
            let index = *indices.entry(Arc::as_ptr(&d.runtime)).or_insert_with(|| {
                groups.push(Group { model: Model::new(device, &d.runtime.mesh), units: vec![] });
                groups.len() - 1
            });
            groups[index].units.push(i);
        }
        let mut layer = s.pictures.pixels.len();
        let mut extras = vec![];
        for (i, item) in s.show.items.iter().enumerate() {
            use crate::stage::Kind;
            let model = match item.kind {
                Kind::Person => {
                    let m = crate::person::mannequin();
                    let paint = m
                        .positions
                        .iter()
                        .map(|p| {
                            let color = if p[2] > 1500. || (p[0].abs() > 200. && p[2] < 900.) {
                                [0.60, 0.38, 0.28]
                            } else if p[2] < 850. {
                                [0.07, 0.08, 0.10]
                            } else {
                                [0.65, 0.65, 0.65]
                            };
                            lighting_renderer::Paint { color, metal: 0., roughness: 0.91, ..Default::default() }
                        })
                        .collect::<Vec<_>>();
                    Model::painted(device, &m, &paint)
                }
                Kind::Projector => {
                    layer += 1;
                    continue;
                }
                Kind::Wall => {
                    let paint = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]].map(|uv| lighting_renderer::Paint {
                        color: [1.; 3],
                        layer: layer as f32,
                        grain: 6.,
                        uv,
                        ..Default::default()
                    });
                    layer += 1;
                    Model::painted(device, &crate::stage::wall(), &paint)
                }
            };
            extras.push((i, model));
        }
        Self {
            revision: s.revision,
            scenery,
            groups,
            generation: s.show.generation,
            extras,
            frames: vec![0; s.show.items.len()],
        }
    }
}

pub(crate) fn fit(s: &Session, aspect: f32) -> Orbit {
    let span = (s.high - s.low).max(Vec3::splat(1000.));
    Orbit {
        center: (s.high + s.low) * 0.5,
        floor: s.floor,
        yaw: -std::f32::consts::FRAC_PI_2,
        pitch: 0.21,
        fov: 38.,
        distance: 1.58 * (span.x / aspect.max(0.35)).max(span.z + 0.20 * span.y) + 0.4 * span.y,
    }
}

/// Frame the playing area from the audience, ignoring the building shell.
pub(crate) fn stage_view(s: &Session, aspect: f32) -> Orbit {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = -lo;
    for u in s.units.iter().filter(|u| !u.hidden) {
        let at = u.world.w_axis.truncate();
        lo = lo.min(at);
        hi = hi.max(at);
    }
    if !lo.is_finite() {
        return fit(s, aspect);
    }
    lo.z = s.deck.unwrap_or(s.floor).min(lo.z);
    let span = (hi - lo).max(Vec3::splat(1000.));
    let distance = (2.27 * span.x / aspect.max(0.35)).max(1.96 * span.z) + span.y * 0.25;
    let eye_height = lo.z + 520.;
    let center_z = lo.z + span.z * 0.40;
    Orbit {
        center: Vec3::new((lo.x + hi.x) * 0.5, lo.y + span.y * 0.68, center_z),
        pitch: ((eye_height - center_z) / distance).asin(),
        yaw: -std::f32::consts::FRAC_PI_2,
        floor: s.floor,
        fov: 30.,
        distance,
    }
}

#[derive(Default)]
struct FrameRate {
    start: f64,
    last: f64,
    count: u32,
    fps: Option<f64>,
}

impl FrameRate {
    fn update(&mut self, now: f64) {
        if now - self.last > 0.5 || self.last == 0. {
            *self = Self { start: now, last: now, ..Self::default() };
            return;
        }
        self.last = now;
        self.count += 1;
        if now - self.start >= 0.5 {
            self.fps = Some(f64::from(self.count) / (now - self.start));
            self.start = now;
            self.count = 0;
        }
    }
}

pub struct App {
    session: Arc<Mutex<Session>>,
    rs: RenderState,
    renderer: Renderer,
    scene: Option<Scene>,
    orbit: Orbit,
    texture: Option<(Target, egui::TextureId)>,
    dialogs: Dialogs<rehearsal::Request>,
    rehearsal: rehearsal::Panel,
    pending_open: Option<std::path::PathBuf>,
    closing: bool,
    error: Option<String>,
    search: String,
    labels: bool,
    #[cfg(test)]
    view_rect: egui::Rect,
    surface: Option<usize>,
    reveal_surface: bool,
    look_at: bool,
    fit_all: bool,
    stage_view: bool,
    issues: bool,
    input: crate::input::panel::Panel,
    frames: FrameRate,
}

impl App {
    pub fn new(ctx: egui::Context, rs: RenderState, session: Arc<Mutex<Session>>) -> Self {
        let orbit = fit(&session.lock().unwrap(), 1.);
        Self {
            session,
            renderer: Renderer::new(&rs.device, &rs.queue),
            rs,
            scene: None,
            orbit,
            texture: None,
            rehearsal: Default::default(),
            pending_open: None,
            closing: false,
            dialogs: Dialogs::new(Wake::new(move || ctx.request_repaint())),
            error: None,
            search: String::new(),
            labels: false,
            #[cfg(test)]
            view_rect: egui::Rect::NOTHING,
            surface: None,
            reveal_surface: false,
            look_at: false,
            fit_all: true,
            stage_view: false,
            issues: false,
            input: Default::default(),
            frames: FrameRate::default(),
        }
    }

    fn view(&mut self, ui: &mut Ui, s: &mut Session) {
        let size = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        #[cfg(test)]
        {
            self.view_rect = rect;
        }
        let device = &self.rs.device;
        let pp = ui.ctx().pixels_per_point();
        let [w, h] =
            [size.x, size.y].map(|v| ((v * pp).round() as u32).clamp(1, device.limits().max_texture_dimension_2d));
        if self.scene.as_ref().is_none_or(|old| old.revision != s.revision || old.generation != s.show.generation) {
            let new_rig = self.scene.as_ref().is_none_or(|old| old.revision != s.revision);
            let first = self.scene.is_none();
            Scene::textures(&mut self.renderer, device, &self.rs.queue, s);
            self.scene = Some(Scene::upload(device, s));
            if first || (new_rig && s.linked.is_none()) {
                self.fit_all = true;
                self.search.clear();
                self.surface = None;
                if let Some(cam) = s.initial_camera.take() {
                    self.orbit = crate::link::orbit(cam, s.floor);
                    self.fit_all = false;
                }
            } else {
                self.orbit.floor = s.floor;
            }
        }
        if self.fit_all {
            self.orbit = fit(s, w as f32 / h as f32);
            self.fit_all = false;
        }
        if std::mem::take(&mut self.stage_view) {
            self.orbit = stage_view(s, w as f32 / h as f32);
        }
        if self.look_at {
            if let Some(i) = s.selected {
                self.orbit.center = s.units[i].world.w_axis.truncate() - Vec3::Z * 250.;
                self.orbit.distance = 2500.;
            }
            self.look_at = false;
        }
        if std::mem::take(&mut s.show.apply_camera)
            && let Some(pose) = s.show.current
        {
            self.orbit = crate::link::orbit(pose, s.floor);
        }
        if response.dragged() || (response.hovered() && ui.input(|i| i.smooth_scroll_delta.y != 0.)) {
            s.show.flight = None;
        }
        self.orbit.interact(ui, &response, size);
        s.show.current = Some(crate::show::pose(&self.orbit));
        let scene = self.scene.as_mut().unwrap();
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
        let settings = s.preview;
        self.renderer.settings = settings;
        self.renderer.deck = s.deck;
        self.renderer.seconds = s.show.time;
        if !cfg!(test) {
            self.renderer.phase = s.show.phase;
        }
        if settings.mode != Mode::Focus && settings.haze > 0. && settings.wisps > 0. && settings.speed > 0. {
            self.renderer.phase += ui.input(|i| i.stable_dt.min(0.1)) * settings.speed * 2.;
            s.show.phase = self.renderer.phase;
            // Let presentation pace animated frames instead of adding a timer after rendering.
            ui.ctx().request_repaint();
        }
        let cam = self.orbit.camera();
        let animated = scene.render(&mut self.renderer, device, &self.rs.queue, target, cam, s);
        if animated {
            ui.ctx().request_repaint();
        }

        let painter = ui.painter_at(rect);
        if settings.speed > 0. && settings.haze > 0. && settings.wisps > 0. && settings.mode != Mode::Focus
            || animated
            || s.input.running()
        {
            self.frames.update(self.renderer.seconds);
        } else {
            self.frames = FrameRate::default();
        }
        painter.image(*id, rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), Color32::WHITE);
        if let Some(fps) = self.frames.fps {
            painter.text(
                rect.right_bottom() - egui::vec2(12., 14.),
                egui::Align2::RIGHT_BOTTOM,
                format!("{fps:.0} fps"),
                egui::FontId::monospace(11.),
                MUTED,
            );
        }
        let forward = (cam.target - cam.eye).normalize();
        let right = forward.cross(Vec3::Z).normalize();
        let up = right.cross(forward);
        let mut nearest = None;
        let mut radius = 24.;
        for (i, u) in s.units.iter().enumerate() {
            if u.hidden {
                continue;
            }
            let p = u.world.w_axis.truncate() - cam.eye;
            let depth = forward.dot(p);
            if depth <= 5. {
                continue;
            }
            let point = rect.center()
                + egui::vec2(right.dot(p), -up.dot(p)) * (size.y * 0.5 / (depth * (cam.fov * 0.5).to_radians().tan()));
            if let Some(mouse) = response.hover_pos()
                && mouse.distance(point) < radius
            {
                radius = mouse.distance(point);
                nearest = Some(i);
            }
            if self.labels || s.selected == Some(i) {
                let color = if s.selected == Some(i) {
                    ACCENT
                } else if u.device.is_none() {
                    Color32::LIGHT_RED
                } else {
                    Color32::WHITE
                };
                painter.circle_stroke(point, 5., (1.5, color));
                painter.text(
                    point - egui::vec2(0., 11.),
                    egui::Align2::CENTER_BOTTOM,
                    if u.fid.is_empty() { &u.name } else { &u.fid },
                    egui::FontId::monospace(12.),
                    color,
                );
            }
        }
        if response.clicked()
            && ui.input(|i| i.modifiers.shift)
            && let Some(mouse) = response.interact_pointer_pos()
        {
            let delta = (mouse - rect.center()) * (2. * (cam.fov * 0.5).to_radians().tan() / size.y);
            let dir = (forward + delta.x * right - delta.y * up).normalize();
            let mut best = f32::INFINITY;
            for (i, (model, item)) in scene.scenery.iter().zip(&s.scenery).enumerate() {
                for &transform in &item.placements {
                    if let Some(distance) = model.hit_distance(transform, cam.eye, dir)
                        && distance < best
                    {
                        best = distance;
                        self.surface = Some(i);
                        self.reveal_surface = true;
                    }
                }
            }
            ui.ctx().request_repaint();
        } else if let Some(i) = nearest {
            if response.clicked() {
                s.selected = Some(i);
            }
            response.on_hover_text(format!("{}  {}  ·  {}", s.units[i].fid, s.units[i].name, s.units[i].address()));
        }
        painter.text(
            rect.left_bottom() + egui::vec2(14., -14.),
            egui::Align2::LEFT_BOTTOM,
            "Orbit  ·  Right-drag to pan  ·  Scroll to zoom  ·  Shift-click material",
            egui::FontId::proportional(12.),
            MUTED,
        );
    }

    fn discard(&mut self, path: Option<std::path::PathBuf>) {
        self.pending_open = path;
        self.dialogs.ask_message(
            Message {
                level: MessageLevel::Warning,
                title: "Discard unsaved show edits?".into(),
                description: "Cancel to save a .beamcraft project before continuing.".into(),
                buttons: MessageButtons::OkCancel,
            },
            rehearsal::Request::Discard,
        );
    }
    fn show(&mut self, ui: &mut Ui) {
        let session = self.session.clone();
        let mut s = session.lock().unwrap();
        if s.tick() {
            ui.ctx().request_repaint();
        }
        if !self.closing && s.show.dirty && ui.input(|i| i.viewport().close_requested()) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.discard(None);
        }
        if let Some(path) = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            if s.show.dirty {
                self.discard(Some(path));
            } else {
                self.error = self.rehearsal.handle(&mut s, rehearsal::Request::Open, &path).err();
            }
        }
        for (fixture, answer) in self.dialogs.take_answers() {
            match answer {
                Answer::Paths(paths) => {
                    if let Some(path) = paths.first() {
                        if matches!(fixture, rehearsal::Request::Open) && s.show.dirty {
                            self.discard(Some(path.clone()));
                        } else {
                            self.error = self.rehearsal.handle(&mut s, fixture, path).err();
                        }
                    }
                }
                Answer::Message(MessageResult::Ok | MessageResult::Yes)
                    if matches!(fixture, rehearsal::Request::Discard) =>
                {
                    if let Some(path) = self.pending_open.take() {
                        self.error = self.rehearsal.handle(&mut s, rehearsal::Request::Open, &path).err();
                    } else {
                        self.closing = true;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                Answer::Saved { path, .. } => self.error = self.rehearsal.handle(&mut s, fixture, &path).err(),
                Answer::Unavailable(e) => self.error = Some(e.to_string()),
                _ => (),
            }
        }
        self.stage_view |= std::mem::take(&mut s.stage_requested);
        if std::mem::take(&mut s.focus_requested) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        let s = &mut *s;
        if s.input.running() {
            s.input.sync(&mut s.units);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        egui::Panel::top("tools")
            .exact_size(54.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin::symmetric(16, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(if s.show.dirty { "BeamCraft *" } else { "BeamCraft" }).strong().size(18.));
                    ui.separator();
                    self.rehearsal.file(ui, &mut self.dialogs);
                    if ui.button("Open…").clicked()
                        || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O))
                    {
                        self.dialogs.ask(
                            FileDialog::open().filter("BeamCraft or MVR", &["beamcraft", "mvr"]),
                            rehearsal::Request::Open,
                        );
                    }
                    if ui.button("Fit rig").clicked() {
                        self.fit_all = true;
                    }
                    if ui.add_enabled(s.selected.is_some(), egui::Button::new("Frame selected")).clicked() {
                        self.look_at = true;
                    }
                    ui.checkbox(&mut self.labels, "Fixture IDs");
                    self.input.button(ui, &s.input);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_label("Render")
                            .width(100.)
                            .selected_text(format!("{:?}", s.preview.mode))
                            .show_ui(ui, |ui| {
                                for mode in [Mode::Focus, Mode::Live, Mode::Studio] {
                                    ui.selectable_value(&mut s.preview.mode, mode, format!("{mode:?}"));
                                }
                            });
                        if !s.warnings.is_empty()
                            && ui
                                .button(
                                    RichText::new(format!(
                                        "{} {}",
                                        s.warnings.len(),
                                        if s.warnings.len() == 1 { "warning" } else { "warnings" }
                                    ))
                                    .color(ACCENT),
                                )
                                .clicked()
                        {
                            self.issues = true;
                        }
                    });
                });
            });
        self.input.show(ui.ctx(), s);
        if !self.rehearsal.message.is_empty() {
            egui::Panel::top("saved").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Dismiss").clicked() {
                        self.rehearsal.message.clear();
                    }
                    ui.label(&self.rehearsal.message);
                });
            });
        }
        if let Some(e) = self.error.clone() {
            egui::Panel::top("error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ACCENT, e);
                    if ui.button("Dismiss").clicked() {
                        self.error = None;
                    }
                });
            });
        }
        egui::Window::new("Import warnings").open(&mut self.issues).vscroll(true).show(ui.ctx(), |ui| {
            for w in &s.warnings {
                ui.label(w);
            }
        });
        egui::Panel::left("rig")
            .default_size(225.)
            .min_size(180.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(14))
            .show(ui, |ui| {
                if let Some(rev) = s.linked {
                    ui.label(RichText::new(format!("StageCraft  ·  Linked  ·  {rev}")).color(ACCENT).size(12.));
                }
                ui.label(RichText::new(&s.title).size(17.).strong());
                ui.colored_label(
                    MUTED,
                    format!(
                        "{} fixtures  ·  {} models",
                        s.units.len(),
                        s.scenery.iter().map(|m| m.placements.len()).sum::<usize>()
                    ),
                );
                if ui
                    .button("Stage view")
                    .on_hover_text("Frame the playing area from the audience using the fixture positions.")
                    .clicked()
                {
                    self.stage_view = true;
                }
                self.rehearsal.show(ui, s, &mut self.dialogs, &mut self.error);
                if self.rehearsal.tab != 0 {
                    return;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Filter by name, ID, patch")
                        .desired_width(f32::INFINITY),
                );
                let query = self.search.trim().to_lowercase();
                let mut pick = None;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (i, u) in s.units.iter().enumerate() {
                        let name = format!("{}   {}", u.fid, u.name);
                        if !query.is_empty()
                            && !format!("{} {} {}", name, u.layer, u.address()).to_lowercase().contains(&query)
                        {
                            continue;
                        }
                        let active = Some(i) == s.selected;
                        ui.push_id(i, |ui| {
                            let color = if active {
                                ACCENT
                            } else if u.device.is_none() {
                                Color32::LIGHT_RED
                            } else {
                                Color32::WHITE
                            };
                            let b = egui::Button::new(RichText::new(name).color(color)).frame(active).truncate();
                            if ui.add_sized([ui.available_width(), 25.], b).clicked() {
                                pick = Some(i);
                            }
                            ui.label(RichText::new(u.address()).monospace().color(MUTED).size(11.));
                            ui.separator();
                        });
                    }
                });
                if pick.is_some() {
                    s.selected = pick;
                }
            });
        let prior = s.preview;
        let material = self.surface.and_then(|i| s.scenery.get(i)).map(|m| m.surface.change);
        egui::Panel::right("inspector")
            .default_size(320.)
            .min_size(280.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(15))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    fixturecraft::ui::exposure(ui, &mut s.preview);
                    fixturecraft::ui::room_light(ui, &mut s.preview);
                    if s.preview.mode != Mode::Focus {
                        ui.collapsing("Atmosphere", |ui| atmosphere(ui, &mut s.preview));
                        fixturecraft::ui::surfaces(ui, &mut s.preview);
                    } else {
                        ui.checkbox(&mut s.preview.shadows, "Shadows");
                    }
                    ui.separator();
                    crate::material::controls(
                        ui,
                        &mut s.scenery,
                        &mut self.surface,
                        std::mem::take(&mut self.reveal_surface),
                    );
                    if let Some(i) = s.selected {
                        let u = &mut s.units[i];
                        ui.label(RichText::new(&u.layer).color(MUTED));
                        ui.label(RichText::new(format!("{}   {}", u.fid, u.name)).size(20.).strong());
                        ui.label(RichText::new(u.address()).monospace().color(ACCENT));
                        if u.hidden {
                            ui.colored_label(ACCENT, "Hidden in StageCraft");
                        }
                        if let Some(msg) = &u.issue {
                            ui.colored_label(ACCENT, msg);
                        }
                        if u.device.is_none() && ui.button("Load missing GDTF…").clicked() {
                            self.dialogs
                                .ask(FileDialog::open().filter("GDTF", &["gdtf"]), rehearsal::Request::Attach(u.uuid));
                        }
                        if let Some(live) = &mut u.live {
                            for a in &u.patch {
                                if let Some(line) = s.input.snapshot.universes.get(&a.universe()) {
                                    let (label, color) = crate::input::panel::badge(Some(line));
                                    ui.colored_label(color, format!("DMX {} · {label}", a.universe()));
                                }
                            }
                            ui.label(format!("{}  ·  {}", live.file.fixture.name, live.mode));
                            ui.add_enabled_ui(false, |ui| channel_controls(ui, live, &mut self.error));
                        } else if let Some(d) = &mut u.device {
                            let mut mode = d.mode.clone();
                            if d.file.fixture.modes.len() > 1 {
                                egui::ComboBox::from_label("DMX mode")
                                    .width((ui.available_width() - 86.).max(80.))
                                    .truncate()
                                    .selected_text(&mode)
                                    .show_ui(ui, |ui| {
                                        for m in &d.file.fixture.modes {
                                            ui.selectable_value(&mut mode, m.name.clone(), &m.name);
                                        }
                                    });
                            } else {
                                ui.label(format!("{}  ·  {}", d.file.fixture.name, d.mode));
                            }
                            ui.separator();
                            let before = d.frame.clone();
                            ui.push_id(u.uuid.to_string(), |ui| channel_controls(ui, d, &mut self.error));
                            if before != d.frame {
                                s.show.dirty = true;
                                s.show.looks.cancel();
                            }
                            if mode != d.mode {
                                self.error = s.set_mode(i, &mode).err();
                            }
                        }
                    } else {
                        ui.label("No fixtures in this scene");
                    }
                });
            });
        s.show.dirty |= prior != s.preview
            || self
                .surface
                .and_then(|i| s.scenery.get(i))
                .is_some_and(|m| material.unwrap_or_default() != m.surface.change);
        egui::CentralPanel::no_frame().show(ui, |ui| self.view(ui, s));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.show(ui);
        self.dialogs.show_pending(Some(&*frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "GPU and UDP loopback"]
    fn input_monitor() {
        use crate::input::packets;
        use std::net::{Ipv4Addr, UdpSocket};
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let session = Arc::new(Mutex::new(Session::demo()));
        session.lock().unwrap().preview.speed = 0.;
        let mut app = App::new(egui::Context::default(), rs, session.clone());
        app.input.open = true;
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(fixturecraft::ui::setup)
            .with_size(egui::vec2(1440., 870.))
            .renderer(renderer)
            .build_ui_state(|ui, a: &mut App| a.show(ui), app);
        h.run_steps(12);
        let save = |name: &str, image: image::RgbaImage| {
            if let Some(path) = std::env::var_os("BEAMCRAFT_SCREENS") {
                image.save(std::path::Path::new(&path).join(format!("{name}.png"))).unwrap();
            }
        };
        save("Input", h.render().unwrap());
        session
            .lock()
            .unwrap()
            .execute(
                "dmx_start",
                &serde_json::json!({"interface":"127.0.0.1",
            "routes":[{"rig":1,"wire":0,"protocol":"artnet"},{"rig":2,"wire":101,"protocol":"sacn"}]}),
            )
            .unwrap();
        let (art_port, sacn_port) = session.lock().unwrap().input.test_ports();
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut frame = [0; 512];
        for chunk in frame[..120].as_chunks_mut::<20>().0 {
            chunk[..18].copy_from_slice(&[128, 0, 96, 0, 213, 255, 255, 80, 40, 0, 0, 0, 0, 55, 255, 0, 0, 0]);
        }
        for seq in 1..=4 {
            udp.send_to(&packets::artnet(0, seq, &frame), (Ipv4Addr::LOCALHOST, art_port)).unwrap();
            udp.send_to(&packets::sacn(101, 2, seq, 110, 0, &[180; 48]), (Ipv4Addr::LOCALHOST, sacn_port)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        h.run_steps(12);
        save("Monitor", h.render().unwrap());
        let mut s = session.lock().unwrap();
        assert_eq!(s.units[0].live.as_ref().unwrap().frame[0][4], 213);
        assert_eq!(s.units[6].live.as_ref().unwrap().frame[1][0], 180);
        s.execute("dmx_stop", &serde_json::json!({})).unwrap();
    }

    #[test]
    #[ignore = "native wgpu adapter"]
    fn render_rig() {
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let session = Arc::new(Mutex::new(Session::demo()));
        session.lock().unwrap().preview.speed = 0.;
        let app = App::new(egui::Context::default(), rs, session.clone());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(fixturecraft::ui::setup)
            .with_max_steps(12)
            .with_size(egui::vec2(1440., 870.))
            .renderer(renderer)
            .build_ui_state(|ui, a: &mut App| a.show(ui), app);
        for mode in [Mode::Live, Mode::Studio, Mode::Focus] {
            session.lock().unwrap().preview.mode = mode;
            h.step();
            h.run();
            let image = h.render().unwrap();
            if let Some(path) = std::env::var_os("BEAMCRAFT_SCREENS") {
                image.save(std::path::Path::new(&path).join(format!("{mode:?}.png"))).unwrap();
            }
            let mut red = 0;
            let mut blue = 0;
            for (_, _, p) in image::imageops::crop_imm(&image, 260, 150, 820, 570).to_image().enumerate_pixels() {
                red += usize::from(p[0] > 100 && p[0].saturating_sub(p[2]) > 30);
                blue += usize::from(p[2] > 100 && p[2].saturating_sub(p[0]) > 30);
            }
            assert!(red > 500 && blue > 500, "{mode:?}: {red} red and {blue} blue");
        }
        // A mask must affect actual projected pixels, not just the channel readout.
        let masked = h.render().unwrap();
        for i in [2, 3] {
            session.lock().unwrap().units[i].device.as_mut().unwrap().set(15, 0).unwrap();
        }
        h.step();
        h.run();
        let open = h.render().unwrap();
        assert!(
            (555..715)
                .any(|y| (500..835).any(|x| open.get_pixel(x, y)[0].saturating_sub(masked.get_pixel(x, y)[0]) > 40))
        );
        use egui_kittest::kittest::Queryable;
        let rect = h.state().view_rect;
        let p = h.state().orbit.camera().projection(rect.aspect_ratio()).project_point3(Vec3::Z * 450.);
        let pos = rect.center() + egui::vec2(p.x * rect.width(), -p.y * rect.height()) * 0.5;
        let selected = session.lock().unwrap().selected;
        h.hover_at(pos);
        h.run();
        for pressed in [true, false] {
            h.event_modifiers(
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::SHIFT,
                },
                egui::Modifiers::SHIFT,
            );
        }
        h.run();
        let model = h.state().surface.expect("Shift-click should pick a material");
        assert!(session.lock().unwrap().scenery[model].surface.name.contains("Deck"));
        h.get_by_label("Velvet").click();
        h.run();
        assert_eq!(session.lock().unwrap().scenery[model].surface.change.color, Some([64, 8, 19]));
        h.get_by_label("Restore original").click();
        h.run();
        assert_eq!(session.lock().unwrap().scenery[model].surface.change, Default::default());
        assert_eq!(session.lock().unwrap().selected, selected);
    }

    #[test]
    #[ignore = "native wgpu adapter"]
    fn occlusion_and_reflections() {
        use glam::Mat4;
        use stagecraft_gdtf::{PrimitiveType, models::primitives::primitive};
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let mut rig = Session::demo();
        rig.preview.speed = 0.;
        rig.preview.haze = 0.;
        rig.preview.glare = 0.;
        rig.preview.reflections = 0.;
        rig.preview.mode = Mode::Studio;
        // Put a short bar halfway through the first amber cone. Its cast
        // shadow must move independently of the visible bar in the camera.
        let u = &rig.units[0];
        let b = &u.device.as_ref().unwrap().state().beams[0];
        let center = u.world.transform_point3(b.origin + b.direction * 2500.);
        rig.scenery.push(crate::rig::Scenery {
            surface: Default::default(),
            paint: vec![],
            mesh: primitive(&PrimitiveType::Cube, Vec3::new(280., 530., 200.)),
            placements: vec![Mat4::from_translation(center)],
        });
        let session = Arc::new(Mutex::new(rig));
        let app = App::new(egui::Context::default(), rs, session.clone());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(fixturecraft::ui::setup)
            .with_max_steps(12)
            .with_size(egui::vec2(1440., 870.))
            .renderer(renderer)
            .build_ui_state(|ui, a: &mut App| a.show(ui), app);
        let mut render = |name: &str, change: fn(&mut Session)| {
            change(&mut session.lock().unwrap());
            h.step();
            h.run();
            let image = h.render().unwrap();
            if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
                image.save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
            }
            image
        };
        let blocked = render("Blocked", |_| {});
        let clear = render("Unshadowed", |s| s.preview.shadows = false);
        let moved = render("Moved", |s| {
            s.preview.shadows = true;
            s.scenery.last_mut().unwrap().placements[0].w_axis.x += 1300.;
        });
        let pixels = |a: &image::RgbaImage, b: &image::RgbaImage| {
            (600..680)
                .flat_map(|y| (445..560).map(move |x| (x, y)))
                .filter(|&(x, y)| a.get_pixel(x, y)[0].saturating_sub(b.get_pixel(x, y)[0]) > 80)
                .count()
        };
        assert!(pixels(&clear, &blocked) > 200, "No shadow on the deck");
        assert!(pixels(&moved, &blocked) > 200, "Moving the blocker left a stale shadow");
        let matte = render("Matte", |s| {
            s.preview.haze = 0.6;
            s.preview.roughness = 0.;
        });
        let polished = render("Polished", |s| s.preview.reflections = 1.);
        let rough = render("Rough", |s| s.preview.roughness = 0.95);
        let delta = |a: &image::RgbaImage, b: &image::RgbaImage| {
            (555..691)
                .flat_map(|y| (360..970).map(move |x| (x, y)))
                .map(|(x, y)| a.get_pixel(x, y)[2].abs_diff(b.get_pixel(x, y)[2]) as u64)
                .sum::<u64>()
        };
        assert!(delta(&polished, &matte) > 20000);
        assert!(delta(&polished, &rough) > 20000);
    }

    #[test]
    #[ignore = "native wgpu and local MVR corpus"]
    fn render_local_rigs() {
        let rs = egui_kittest::wgpu::create_render_state(
            egui_kittest::wgpu::default_wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
        let session = Arc::new(Mutex::new(Session::demo()));
        session.lock().unwrap().preview.speed = 0.;
        let app = App::new(egui::Context::default(), rs, session.clone());
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(fixturecraft::ui::setup)
            .with_size(egui::vec2(1024., 680.))
            .renderer(renderer)
            .build_ui_state(|ui, a: &mut App| a.show(ui), app);
        let mut count = 0;
        let mut dirs = vec![std::path::PathBuf::from("../../testdata/private")];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            for item in entries.flatten() {
                let path = item.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("mvr")) {
                    continue;
                }
                session.lock().unwrap().open(&path).unwrap();
                h.step();
                h.step();
                h.render().expect("render MVR");
                count += 1;
            }
        }
        println!("Rendered {count} local rigs");
    }
}

#[cfg(test)]
mod review;
