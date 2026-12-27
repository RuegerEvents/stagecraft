mod desk;
pub(crate) mod export;
mod refine;
pub(crate) mod rehearsal;
use crate::Session;
use craft_dialogs::{Answer, Dialogs, FileDialog, Message, MessageButtons, MessageLevel, MessageResult, Wake};
use egui::{Color32, RichText, Ui};
use egui_wgpu::{RenderState, wgpu};
use fixture_runtime::State;
use fixturecraft::ui::{ACCENT, MUTED, Orbit, PANEL, atmosphere};
use glam::Vec3;
use lighting_renderer::{Batch, Instance, Mode, Model, Renderer, Target};
use std::sync::{Arc, Mutex};

struct Group {
    model: Model,
    units: Vec<usize>,
}

fn rigid() -> State {
    State { channels: vec![], transforms: vec![glam::Mat4::IDENTITY], beams: vec![] }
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
    /// The fixture whose drawn body the ray meets first, in its current pose and in
    /// front of the scenery.
    fn pick_unit(&self, s: &Session, eye: Vec3, dir: Vec3) -> Option<usize> {
        let (unit, distance) = self
            .groups
            .iter()
            .flat_map(|g| g.units.iter().map(move |&i| (g, i)))
            .filter_map(|(g, i)| {
                let state = s.units[i].state()?;
                let instance = Instance { placement: s.units[i].world, state: &state };
                Some((i, g.model.hit_distance(&instance, eye, dir)?))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        self.pick_surface(s, eye, dir).is_none_or(|(_, d)| distance <= d).then_some(unit)
    }

    fn pick_surface(&self, s: &Session, eye: Vec3, dir: Vec3) -> Option<(usize, f32)> {
        let state = &rigid();
        self.scenery
            .iter()
            .zip(&s.scenery)
            .enumerate()
            .flat_map(|(i, (model, item))| {
                item.placements.iter().filter_map(move |&placement| {
                    model.hit_distance(&Instance { placement, state }, eye, dir).map(|d| (i, d))
                })
            })
            .filter(|(_, d)| *d > 5. && d.is_finite())
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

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
        let states: Vec<_> = s.units.iter().map(|u| u.state()).collect();
        let rigid = rigid();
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
        let triangles =
            s.scenery.iter().flat_map(|m| {
                m.placements.iter().flat_map(move |placement| {
                    m.mesh.indices.as_chunks::<3>().0.iter().map(move |t| {
                        t.map(|i| placement.transform_point3(Vec3::from_array(m.mesh.positions[i as usize])))
                    })
                })
            });
        renderer.set_deck(queue, s.deck, triangles);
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
        if now - self.last > 0.5 || now <= self.last || self.last == 0. {
            *self = Self { start: now, last: now, ..Self::default() };
            return;
        }
        self.last = now;
        self.count += 1;
        if self.fps.is_none() || now - self.start >= 0.5 {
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
    selection: desk::Selection,
    labels: bool,
    #[cfg(test)]
    view_rect: egui::Rect,
    surface: Option<usize>,
    reveal_surface: bool,
    scene_tab: bool,
    look_at: bool,
    fit_all: bool,
    stage_view: bool,
    issues: bool,
    input: crate::input::panel::Panel,
    frames: FrameRate,
    refinement: refine::Refinement,
    animated: bool,
    fullscreen: Option<bool>,
}

impl App {
    pub fn new(ctx: egui::Context, rs: RenderState, session: Arc<Mutex<Session>>) -> Self {
        let orbit = fit(&session.lock().unwrap(), 1.);
        Self {
            session,
            renderer: Renderer::rig(&rs.device, &rs.queue),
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
            selection: Default::default(),
            labels: false,
            #[cfg(test)]
            view_rect: egui::Rect::NOTHING,
            surface: None,
            reveal_surface: false,
            scene_tab: false,
            look_at: false,
            fit_all: true,
            stage_view: false,
            issues: false,
            input: Default::default(),
            frames: FrameRate::default(),
            refinement: Default::default(),
            animated: false,
            fullscreen: None,
        }
    }

    fn view(&mut self, ui: &mut Ui, s: &mut Session, playing: bool) {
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
        let navigating = desk::navigate(ui, &response, &mut self.orbit, |eye, ray| {
            self.scene.as_ref()?.pick_surface(s, eye, ray).map(|(_, d)| d)
        });
        if navigating {
            s.input.release_camera();
            s.show.flight = None;
        }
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
        let drift = settings.haze > 0. && settings.wisps > 0. && settings.speed > 0.;
        let moving = navigating || playing || self.animated || s.input.running();
        let pass = self.refinement.plan(ui.ctx(), s, [w, h], moving, drift);
        // Motion takes fewer steps through the haze and draws broad washes at
        // half size. Drifting haze never settles, but its frames are averaged
        // over subpixel samples. A view at rest gets the full integration.
        let settled = matches!(pass, refine::Pass::Sample(_)) && !drift;
        self.renderer.effects.counts[2] = if settled { 1. } else { 0. };
        self.renderer.effects.counts[3] = 0.5;
        self.renderer.jitter = glam::Vec2::ZERO;
        if let refine::Pass::Sample(i) = pass {
            export::sample_offset(&mut self.renderer, i, export::Quality::Offline.samples());
        }
        let animated =
            pass != refine::Pass::Cached && scene.render(&mut self.renderer, device, &self.rs.queue, target, cam, s);
        self.animated = animated;
        if matches!(pass, refine::Pass::Sample(_)) && !animated {
            self.refinement.finish(ui.ctx(), device, &self.rs.queue, target);
        }
        if animated {
            ui.ctx().request_repaint();
        }

        let painter = ui.painter_at(rect);
        // Count actual viewport renders, including navigation. The cached
        // image keeps the last reading without forcing a continuous redraw.
        if pass != refine::Pass::Cached {
            self.frames.update(self.renderer.seconds);
        }
        painter.image(*id, rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), Color32::WHITE);
        if self.fullscreen.is_some() {
            return;
        }
        {
            painter.text(
                rect.right_bottom() - egui::vec2(12., 14.),
                egui::Align2::RIGHT_BOTTOM,
                self.frames.fps.map_or_else(|| "– fps".into(), |fps| format!("{fps:.0} fps")),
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
            if self.labels || self.selection.contains(u.uuid) {
                let color = if self.selection.contains(u.uuid) {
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
        let ray = |mouse: egui::Pos2| {
            let delta = (mouse - rect.center()) * (2. * (cam.fov * 0.5).to_radians().tan() / size.y);
            (forward + delta.x * right - delta.y * up).normalize()
        };
        // The body under the pointer wins; a click close to a marker still finds
        // fixtures that are tiny or hidden from here.
        if let Some(i) = response.hover_pos().and_then(|mouse| scene.pick_unit(s, cam.eye, ray(mouse))) {
            nearest = Some(i);
        }
        let modifiers = ui.input(|i| i.modifiers);
        if let Some(i) = nearest {
            if response.clicked() {
                self.selection.click(s, &self.search, s.units[i].uuid, modifiers);
                self.scene_tab = false;
                ui.ctx().request_repaint();
            }
            response.on_hover_text(format!("{}  {}  ·  {}", s.units[i].fid, s.units[i].name, s.units[i].address()));
        } else if response.clicked()
            && modifiers.shift
            && let Some(mouse) = response.interact_pointer_pos()
        {
            if let Some((i, _)) = scene.pick_surface(s, cam.eye, ray(mouse)) {
                self.surface = Some(i);
                self.reveal_surface = true;
            }
            ui.ctx().request_repaint();
        }
        painter.text(
            rect.left_bottom() + egui::vec2(14., -14.),
            egui::Align2::LEFT_BOTTOM,
            "Drag to orbit  ·  Two fingers to pan  ·  Pinch to zoom  ·  Shift/Cmd-click more fixtures  ·  Shift-click material",
            egui::FontId::proportional(12.),
            MUTED,
        );
    }

    fn toggle_fullscreen(&mut self, ui: &Ui) {
        let enabled = match self.fullscreen.take() {
            Some(previous) => previous,
            None => {
                self.fullscreen = Some(ui.input(|i| i.viewport().fullscreen.unwrap_or(false)));
                true
            }
        };
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(enabled));
        ui.ctx().request_repaint();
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
    /// Answers must arrive while the window is covered too, so this belongs to `logic`.
    fn answers(&mut self, ctx: &egui::Context, s: &mut Session) {
        for (fixture, answer) in self.dialogs.take_answers() {
            match answer {
                Answer::Paths(paths) => {
                    if let Some(path) = paths.first() {
                        if matches!(fixture, rehearsal::Request::Open) && s.show.dirty {
                            self.discard(Some(path.clone()));
                        } else {
                            self.error = self.rehearsal.handle(s, fixture, path).err();
                        }
                    }
                }
                Answer::Message(MessageResult::Ok | MessageResult::Yes)
                    if matches!(fixture, rehearsal::Request::Discard) =>
                {
                    if let Some(path) = self.pending_open.take() {
                        self.error = self.rehearsal.handle(s, rehearsal::Request::Open, &path).err();
                    } else {
                        self.closing = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                Answer::Saved { path, .. } => self.error = self.rehearsal.handle(s, fixture, &path).err(),
                Answer::Unavailable(e) => self.error = Some(e.to_string()),
                _ => (),
            }
        }
    }

    fn show(&mut self, ui: &mut Ui) {
        let session = self.session.clone();
        let mut s = session.lock().unwrap();
        let playing = s.tick();
        if playing {
            ui.ctx().request_repaint();
        }
        if let Some(path) = craft_desktop::open_request(ui) {
            if s.show.dirty {
                self.discard(Some(path));
            } else {
                self.error = self.rehearsal.handle(&mut s, rehearsal::Request::Open, &path).err();
            }
        }
        if !self.dialogs.is_open() && !ui.ctx().text_edit_focused() && !egui::Popup::is_any_open(ui.ctx()) {
            let toggle = ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::F11)
                    || (self.fullscreen.is_some() && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            });
            if toggle {
                self.toggle_fullscreen(ui);
            }
        }
        if !self.dialogs.is_open() && desk::clear_selection(ui, &mut s.selected, &mut self.surface) {
            self.reveal_surface = false;
            self.look_at = false;
        }
        self.selection.sync(&s);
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
        if self.fullscreen.is_some() {
            egui::CentralPanel::no_frame().show(ui, |ui| self.view(ui, s, playing));
            if ui.input(|i| i.pointer.hover_pos().is_some_and(|p| p.y < 54.)) {
                egui::Area::new(egui::Id::unique("exit_fullscreen")).anchor(egui::Align2::RIGHT_TOP, [-14., 12.]).show(
                    ui.ctx(),
                    |ui| {
                        if ui.button("Exit full screen · Esc").clicked() {
                            self.toggle_fullscreen(ui);
                        }
                    },
                );
            }
            return;
        }
        egui::Panel::top("tools")
            .exact_size(54.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin::symmetric(16, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(if s.show.dirty { "BeamCraft *" } else { "BeamCraft" }).strong().size(18.));
                    ui.separator();
                    self.rehearsal.file(ui, &mut self.dialogs, s);
                    if ui.button("Open…").clicked()
                        || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O))
                    {
                        self.dialogs.ask(
                            FileDialog::open().filter("BeamCraft or MVR", &["beamcraft", "mvr"]),
                            rehearsal::Request::Open,
                        );
                    }
                    ui.separator();
                    if ui.button("Fit rig").clicked() {
                        self.fit_all = true;
                    }
                    if ui.add_enabled(s.selected.is_some(), egui::Button::new("Frame selected")).clicked() {
                        self.look_at = true;
                    }
                    if ui.button("Full screen").on_hover_text("3D only · F11 to toggle · Esc to leave").clicked() {
                        self.toggle_fullscreen(ui);
                    }
                    ui.checkbox(&mut self.labels, "Fixture IDs");
                    ui.separator();
                    self.input.button(ui, &s.input);
                    self.rehearsal.record_button(ui, s, &mut self.error);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mode_button = egui::ComboBox::from_id_salt("render_mode")
                            .width(100.)
                            .selected_text(format!("{:?}", s.preview.mode))
                            .show_ui(ui, |ui| {
                                for mode in [Mode::Focus, Mode::Live, Mode::Studio] {
                                    ui.selectable_value(&mut s.preview.mode, mode, format!("{mode:?}")).on_hover_text(
                                        match mode {
                                            Mode::Focus => "Check beam direction and focus.",
                                            Mode::Live => "Interactive lighting preview for editing.",
                                            Mode::Studio => {
                                                "Full lighting while navigating. Refines to four samples when still."
                                            }
                                        },
                                    );
                                }
                            })
                            .response
                            .on_hover_text(
                                "Preview quality · Focus for aiming, Live for editing, Studio for automatic refinement",
                            );
                        mode_button
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Preview quality"));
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
        if s.video.running() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            let status = s.video.status();
            egui::Panel::top("export_progress").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("MP4 export  ·  {}", rehearsal::progress(&status)));
                    if status["state"] == "running" && ui.small_button("Cancel export").clicked() {
                        s.video.cancel();
                    }
                });
            });
        }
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
            .default_size(282.)
            .min_size(224.)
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
                if std::mem::take(&mut self.rehearsal.input_requested) {
                    self.input.open();
                }
                if self.rehearsal.tab != 0 {
                    return;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Filter by name, ID, patch")
                        .desired_width(f32::INFINITY),
                );
                if desk::fixtures(ui, s, &self.search, &mut self.selection) {
                    self.scene_tab = false;
                }
            });
        let prior = s.preview;
        let material = self.surface.and_then(|i| s.scenery.get(i)).map(|m| m.surface.change);
        egui::Panel::right("inspector")
            .default_size(320.)
            .min_size(280.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(15))
            .show(ui, |ui| {
                if self.reveal_surface {
                    self.scene_tab = true;
                }
                self.scene_tab = desk::tabs(ui, usize::from(self.scene_tab), &["Fixture", "Scene"]) == 1;
                egui::ScrollArea::vertical().id_salt(self.scene_tab).auto_shrink([false, false]).show(ui, |ui| {
                    if self.scene_tab {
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
                        return;
                    }
                    if self.selection.multiple() {
                        self.selection.edit(ui, s, &mut self.error);
                        return;
                    }
                    if let Some(i) = s.selected {
                        let u = &mut s.units[i];
                        ui.label(RichText::new(&u.layer).color(MUTED));
                        ui.label(RichText::new(format!("{}   {}", u.fid, u.name)).size(20.).strong());
                        ui.label(RichText::new(u.address()).monospace().color(ACCENT));
                        if let Some(zoom) = u.manual_zoom {
                            ui.weak(format!("Manual zoom · {}°", zoom.beam))
                                .on_hover_text("Set on the fixture in StageCraft");
                        }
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
                            ui.push_id((u.uuid.to_string(), "live"), |ui| {
                                ui.add_enabled_ui(false, |ui| {
                                    desk::controls(ui, &mut [(u.uuid, live)], &mut self.error)
                                })
                            });
                        } else if let Some(d) = &mut u.device {
                            ui.label(&d.file.fixture.name);
                            let mode = desk::mode_picker(ui, d, false);
                            ui.separator();
                            let before = d.frame.clone();
                            ui.push_id(u.uuid.to_string(), |ui| {
                                desk::controls(ui, &mut [(u.uuid, d)], &mut self.error)
                            });
                            if before != d.frame {
                                s.show.dirty = true;
                                s.show.looks.cancel();
                            }
                            if let Some(mode) = mode {
                                self.error = s.set_mode(i, &mode).err();
                            }
                        }
                    } else {
                        ui.weak(if s.units.is_empty() {
                            "No fixtures in this scene"
                        } else {
                            "Select a fixture in the list or in the 3D view."
                        });
                    }
                });
            });
        s.show.dirty |= prior != s.preview
            || self
                .surface
                .and_then(|i| s.scenery.get(i))
                .is_some_and(|m| material.unwrap_or_default() != m.surface.change);
        egui::CentralPanel::no_frame().show(ui, |ui| self.view(ui, s, playing));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let session = self.session.clone();
        let mut s = session.lock().unwrap();
        self.answers(ctx, &mut s);
        let unsaved = !self.closing && s.show.dirty;
        if craft_desktop::hold_close(ctx, unsaved) && !self.dialogs.is_open() {
            self.discard(None);
            self.dialogs.show_pending(Some(&*frame));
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
        {
            use egui_kittest::kittest::Queryable;
            h.state_mut().input.open = false;
            h.get_by_label("Record").click();
            h.run_steps(3);
            for seq in 5..=20 {
                frame[4] = seq * 10;
                udp.send_to(&packets::artnet(0, seq, &frame), (Ipv4Addr::LOCALHOST, art_port)).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                if seq == 12 {
                    h.state_mut().orbit.yaw += 0.4;
                }
                h.step();
            }
            save("Recording", h.render().unwrap());
            h.get_by_label_contains("Stop  0:").click();
            h.run_steps(4);
            h.get_by_label("Take 1");
            save("Recorded", h.render().unwrap());
            let s = session.lock().unwrap();
            let take = &s.show.takes["Take 1"];
            assert!(take.universes() == 2 && take.has_moves() && take.seconds() > 0.3);
            let mut player = crate::take::Player::new(take.clone());
            player.seek(take.seconds());
            assert_eq!(player.universe(1).unwrap()[4], 200);
            player.seek(0.);
            assert_eq!((player.universe(1).unwrap()[4], player.universe(2).unwrap()[0]), (213, 180));
        }
        let mut s = session.lock().unwrap();
        assert_eq!(s.units[0].live.as_ref().unwrap().frame[0][4], 200);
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
    fn clicks_on_fixture_bodies_select_like_the_list() {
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
        h.run();
        // Close up, so that the lens is far from the marker at the clamp.
        let (first, step) = {
            let s = session.lock().unwrap();
            let lens = |i: usize| {
                let b = &s.units[i].state().unwrap().beams[0];
                s.units[i].world.transform_point3(b.origin)
            };
            (lens(1), lens(2) - lens(1))
        };
        let orbit = &mut h.state_mut().orbit;
        orbit.center = first + step;
        orbit.distance = 6500.;
        h.run();
        let mut click = |i: usize, modifiers: egui::Modifiers| {
            let a = h.state();
            let rect = a.view_rect;
            let project = |p: Vec3| {
                let p = a.orbit.camera().projection(rect.aspect_ratio()).project_point3(p);
                rect.center() + egui::vec2(p.x * rect.width(), -p.y * rect.height()) * 0.5
            };
            let (pos, marker) = {
                let s = session.lock().unwrap();
                let u = &s.units[i];
                let b = &u.state().unwrap().beams[0];
                (project(u.world.transform_point3(b.origin - b.direction * 60.)), project(u.world.w_axis.truncate()))
            };
            assert!(pos.distance(marker) > 24., "the click must miss the marker: {pos} {marker}");
            h.hover_at(pos);
            h.run();
            for pressed in [true, false] {
                h.event_modifiers(
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers },
                    modifiers,
                );
            }
            h.run();
            let s = session.lock().unwrap();
            (0..s.units.len()).filter(|&i| h.state().selection.contains(s.units[i].uuid)).collect::<Vec<_>>()
        };
        assert_eq!(click(1, egui::Modifiers::NONE), [1]);
        assert_eq!(click(3, egui::Modifiers::SHIFT), [1, 2, 3]);
        assert_eq!(click(2, egui::Modifiers::COMMAND), [1, 3]);
        assert_eq!(click(2, egui::Modifiers::NONE), [2]);
        assert!(h.state().surface.is_none(), "no material under a fixture");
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
