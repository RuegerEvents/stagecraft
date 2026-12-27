//! BeamCraft's fixture list and profile-aware local controls.
use super::{ACCENT, MUTED, Orbit, Session};
use egui::{Align2, Color32, Event, FontId, MouseWheelUnit, PointerButton, RichText, Sense, Stroke, Ui, Vec2, vec2};
use fixturecraft::Session as Device;
use glam::Vec3;

pub(super) fn clear_selection(ui: &Ui, fixture: &mut Option<usize>, material: &mut Option<usize>) -> bool {
    let ctx = ui.ctx();
    // egui may surrender focus at the start of the Escape frame.
    let focused = ctx.text_edit_focused() || egui::Popup::is_any_open(ctx);
    let was_focused = ctx.data_mut(|d| {
        std::mem::replace(d.get_temp_mut_or_default::<bool>(egui::Id::unique("beamcraft_previous_focus")), focused)
    });
    if was_focused
        || ctx.text_edit_focused()
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
    {
        return false;
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        *fixture = None;
        *material = None;
        return true;
    }
    false
}

fn gestures(events: &[Event]) -> (Vec2, f32) {
    let mut pan = Vec2::ZERO;
    let mut zoom = 1.;
    for e in events {
        match e {
            Event::Zoom(z) if *z > 0. => zoom *= z,
            Event::MouseWheel { unit, delta, modifiers, source, .. } => match unit {
                MouseWheelUnit::Point
                    if *source != egui::MouseWheelSource::Wheel && !(modifiers.command || modifiers.ctrl) =>
                {
                    pan += *delta
                }
                MouseWheelUnit::Point => zoom *= (delta.y * 0.004).exp(),
                MouseWheelUnit::Line => zoom *= 1.15_f32.powf(delta.y),
                MouseWheelUnit::Page => zoom *= 1.5_f32.powf(delta.y),
            },
            _ => {}
        }
    }
    (pan, zoom.clamp(0.25, 4.))
}

pub(super) fn navigate(
    ui: &Ui,
    r: &egui::Response,
    cam: &mut Orbit,
    hit: impl FnOnce(Vec3, Vec3) -> Option<f32>,
) -> bool {
    let (mut pan, zoom) = if r.hovered() { ui.input(|i| gestures(&i.events)) } else { (Vec2::ZERO, 1.) };
    if r.dragged_by(PointerButton::Secondary)
        || r.dragged_by(PointerButton::Middle)
        || r.dragged_by(PointerButton::Primary) && ui.input(|i| i.modifiers.shift)
    {
        pan += r.drag_delta();
    } else if r.dragged_by(PointerButton::Primary) {
        cam.orbit(r.drag_delta());
    }
    if pan != Vec2::ZERO || zoom != 1. {
        let (sin, cos) = cam.yaw.sin_cos();
        let right = Vec3::new(-sin, cos, 0.);
        let up = (cam.camera().eye - cam.center).normalize().cross(right);
        let plane = |delta: Vec2| {
            (right * delta.x - up * delta.y) * (2. * (cam.fov * 0.5).to_radians().tan() / r.rect.height().max(1.))
        };
        let offset = r.hover_pos().unwrap_or(r.rect.center()) - r.rect.center();
        // A wall under the pointer is neither a collision plane nor an
        // orbit target. Only use scene depth to set the pan sensitivity,
        // once per gesture so passing a silhouette cannot change its speed.
        let camera = cam.camera();
        let forward = (camera.target - camera.eye).normalize();
        let key = r.id.with("pan_depth");
        if pan != Vec2::ZERO {
            let now = ui.input(|i| i.time);
            let start = r.drag_started()
                || ui.input(|i| {
                    i.events.iter().any(|e| matches!(e, Event::MouseWheel { phase: egui::TouchPhase::Start, .. }))
                });
            let previous = ui.data(|d| d.get_temp::<(f64, f32)>(key));
            let depth = match previous {
                Some((time, depth)) if !start && now - time < 0.18 => depth,
                _ => {
                    let ray = (forward + plane(offset)).normalize();
                    hit(camera.eye, ray).map_or(cam.distance, |d| (d * ray.dot(forward)).clamp(100., 2_000_000.))
                }
            };
            cam.center -= plane(pan) * depth;
            ui.data_mut(|d| d.insert_temp(key, (now, depth)));
        }
        if zoom != 1. {
            ui.data_mut(|d| d.remove::<(f64, f32)>(key));
            // Exponential dolly at room scale, constant travel per pinch
            // near the pivot. Continue through it by carrying the pivot along.
            let transition = 1500.;
            let track = if cam.distance >= transition {
                (cam.distance / transition).ln()
            } else {
                cam.distance / transition - 1.
            };
            let next_track = track - zoom.ln();
            let desired = if next_track >= 0. { transition * next_track.exp() } else { transition * (1. + next_track) };
            let desired = desired.min(2_000_000.);
            let next = desired.max(100.);
            cam.center += plane(offset) * (cam.distance - desired) + forward * (next - desired);
            cam.distance = next;
        }
    }
    r.dragged() || pan != Vec2::ZERO || zoom != 1.
}

mod selection;
pub(super) use selection::Selection;

pub(super) fn tabs(ui: &mut Ui, mut current: usize, titles: &[&str]) -> usize {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
    ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1., Color32::from_gray(68)));
    let width = bar.width() / titles.len() as f32;
    for (i, &title) in titles.iter().enumerate() {
        let rect = egui::Rect::from_min_size(bar.min + vec2(i as f32 * width, 0.), vec2(width, bar.height()));
        let r = ui.interact(rect, ui.make_persistent_id(("tab", title)), Sense::click());
        if r.clicked() {
            current = i;
        }
        let active = current == i;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, title));
        if r.hovered() {
            ui.painter().rect_filled(rect, 3., Color32::from_white_alpha(12));
        }
        if active {
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(2., ACCENT));
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            title,
            FontId::proportional(13.),
            if active || r.hovered() { Color32::WHITE } else { MUTED },
        );
    }
    current
}

/// The fixtures the list shows for a search, in its order.
fn rows<'a>(s: &'a Session, search: &str) -> Vec<(usize, &'a crate::rig::Unit)> {
    let query = search.trim().to_lowercase();
    let mut rows: Vec<_> = s
        .units
        .iter()
        .enumerate()
        .filter(|(_, u)| {
            query.is_empty()
                || format!("{} {} {} {}", u.fid, u.name, u.layer, u.address()).to_lowercase().contains(&query)
        })
        .collect();
    rows.sort_by_key(|(_, u)| u.fid.parse::<u32>().unwrap_or(u32::MAX));
    rows
}

pub(super) fn fixtures(ui: &mut Ui, s: &mut Session, search: &str, selection: &mut Selection) -> bool {
    let rows = rows(s, search);
    let visible: Vec<_> = rows.iter().map(|(_, u)| u.uuid).collect();
    let mut pick = None;
    let all = ui
        .horizontal(|ui| {
            ui.weak(format!("{} selected", selection.len()))
                .on_hover_text("Cmd/Ctrl-click to toggle · Shift-click for a range");
            ui.add_enabled(
                !rows.is_empty(),
                egui::Button::new(if search.trim().is_empty() { "Select all" } else { "Select results" }).small(),
            )
            .clicked()
        })
        .inner;
    ui.add_space(5.);
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(header, 3., Color32::from_rgb(23, 26, 32));
    for (label, x, anchor) in [
        ("ID", header.left() + 6., Align2::LEFT_CENTER),
        ("Fixture", header.left() + 45., Align2::LEFT_CENTER),
        ("DMX", header.right() - 10., Align2::RIGHT_CENTER),
    ] {
        p.text(egui::pos2(x, header.center().y), anchor, label, FontId::proportional(11.), MUTED);
    }
    ui.spacing_mut().item_spacing.y = 1.;
    egui::ScrollArea::vertical().id_salt("fixture_rows").auto_shrink([false, false]).show(ui, |ui| {
        if rows.is_empty() {
            ui.weak("No matching fixtures");
        }
        for (_, u) in rows {
            let active = selection.contains(u.uuid);
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::click());
            let address = u.address();
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    true,
                    active,
                    format!("{} {} {}", u.fid, u.name, address),
                )
            });
            let p = ui.painter();
            if active || r.hovered() {
                p.rect_filled(
                    rect,
                    4.,
                    if active { ACCENT.gamma_multiply(0.22) } else { Color32::from_white_alpha(14) },
                );
            }
            if active {
                p.rect_filled(egui::Rect::from_min_size(rect.min, vec2(3., rect.height())), 2., ACCENT);
            }
            let y = rect.center().y;
            let col = if u.device.is_none() {
                Color32::LIGHT_RED
            } else if u.hidden {
                MUTED
            } else {
                Color32::WHITE
            };
            let text = |start: f32, end: f32, value: &str, color: Color32, font: FontId, align: Align2| {
                let cell = egui::Rect::from_x_y_ranges(start..=end, rect.y_range());
                let x = if align == Align2::RIGHT_CENTER { end } else { start };
                p.with_clip_rect(cell).text(egui::pos2(x, y), align, value, font, color);
            };
            text(
                rect.left() + 6.,
                rect.left() + 42.,
                &u.fid,
                if active { ACCENT } else { MUTED },
                FontId::monospace(11.5),
                Align2::LEFT_CENTER,
            );
            text(rect.left() + 45., rect.right() - 62., &u.name, col, FontId::proportional(12.5), Align2::LEFT_CENTER);
            text(
                rect.right() - 59.,
                rect.right() - 6.,
                address.split(" / ").next().unwrap_or("–"),
                MUTED,
                FontId::monospace(11.),
                Align2::RIGHT_CENTER,
            );
            if r.clicked() {
                pick = Some(u.uuid);
            }
            r.on_hover_text(format!("{} · {}\n{} · {}", u.fid, u.name, u.layer, address));
        }
    });
    if all {
        selection.all(visible);
        selection.lead(s);
    } else if let Some(id) = pick {
        selection.click(s, search, id, ui.input(|i| i.modifiers));
    }
    all || pick.is_some()
}

fn wheel(ui: &mut Ui, rgb: &mut [f32; 3]) -> bool {
    use egui::ecolor::Hsva;
    let mut hsv = Hsva::from_rgb(*rgb);
    let (rect, r) = ui.allocate_exact_size(vec2(140., 140.), Sense::click_and_drag());
    let center = rect.center();
    let radius = 65.;
    let mut mesh = egui::Mesh::default();
    let point = |h: f32| Vec2::angled(h * std::f32::consts::TAU);
    for j in 0..=96 {
        let h = j as f32 / 96.;
        for sat in [0., 1.] {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: center + point(h) * radius * sat,
                uv: egui::epaint::WHITE_UV,
                color: Hsva::new(h, sat, 1., 1.).into(),
            });
        }
        let i = 2 * j;
        if j > 0 {
            mesh.add_triangle(i - 2, i - 1, i + 1);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let mut changed = false;
    if (r.clicked() || r.dragged())
        && let Some(p) = r.interact_pointer_pos()
    {
        let d = p - center;
        hsv.h = (d.angle() / std::f32::consts::TAU).rem_euclid(1.);
        hsv.s = (d.length() / radius).min(1.);
        hsv.v = 1.;
        *rgb = hsv.to_rgb();
        changed = true;
    }
    let pos = center + point(hsv.h) * hsv.s * radius;
    ui.painter().circle_stroke(pos, 6., Stroke::new(3., Color32::BLACK));
    ui.painter().circle_stroke(pos, 6., Stroke::new(1.5, Color32::WHITE));
    r.on_hover_text("Drag to mix hue and saturation · Centre for white");
    changed
}

// An 8-bit percentage has no exact midpoint. Show whole percents for
// coarse channels (128/255 displays as 50%) and retain fine resolution.
fn display_decimals(unit: &str, max: u32) -> usize {
    if unit == " K" || (unit == "%" && max == 255) { 0 } else { 1 }
}

fn write(d: &mut Device, i: usize, level: f32, error: &mut Option<String>) {
    let max = d.runtime.channels[i].max;
    if let Err(e) = d.set(i, (level.clamp(0., 1.) as f64 * max as f64).round() as u32) {
        *error = Some(e);
    }
}
fn rgb_index(a: &str) -> Option<usize> {
    match a {
        "ColorAdd_R" | "ColorRGB_Red" => Some(0),
        "ColorAdd_G" | "ColorRGB_Green" => Some(1),
        "ColorAdd_B" | "ColorRGB_Blue" => Some(2),
        _ => None,
    }
}
/// The filter that takes red, green or blue away.
fn cmy_index(a: &str) -> Option<usize> {
    ["ColorSub_C", "ColorSub_M", "ColorSub_Y"].iter().position(|c| *c == a)
}
fn extra(a: &str) -> bool {
    matches!(a, "ColorAdd_W" | "ColorRGB_White" | "ColorAdd_WW" | "ColorAdd_CW" | "ColorAdd_RY" | "ColorAdd_UV")
}
fn color_wheels(ui: &mut Ui, channels: &[fixture_runtime::Channel], raw: &[u32], edits: &mut Vec<(usize, u32)>) {
    let wheels = || channels.iter().enumerate().filter(|(_, ch)| ch.color_slots().next().is_some());
    let several = wheels().count() > 1;
    for (n, (i, ch)) in wheels().enumerate() {
        ui.strong(if several { format!("Color wheel {}", n + 1) } else { "Color wheel".into() });
        // Split positions repeat a slot, so the name alone does not tell which one is set.
        let current = ch.color_slots().map(|s| s.0).filter(|v| *v <= raw[i]).max();
        ui.horizontal_wrapped(|ui| {
            for (v, name, color) in ch.color_slots() {
                let color = egui::Rgba::from_rgb(color.x, color.y, color.z);
                let active = current == Some(v) && ch.slot_name(raw[i]) == Some(name);
                let button = egui::Button::new("").fill(Color32::from(color)).min_size(vec2(22., 22.));
                let r = ui.add(if active { button.stroke(Stroke::new(2., ACCENT)) } else { button });
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), format!("Color {name} {v}"))
                });
                if r.on_hover_text(name).clicked() {
                    edits.push((i, v));
                }
            }
        });
        if let Some(name) = ch.slot_name(raw[i]) {
            ui.label(name);
        }
    }
}
fn gobo_image(ui: &Ui, ch: &fixture_runtime::Channel, v: u32, size: f32) -> egui::Image<'static> {
    let mask = ch.gobo_mask(v);
    let id = egui::Id::unique(("gobo_thumbnail", mask.map(|m| m.as_ptr() as usize)));
    // Keep the mask alive with its texture so a later profile cannot reuse the address.
    type Cached = (Option<fixture_runtime::Mask>, egui::TextureHandle);
    let (_, texture) = ui.data(|d| d.get_temp::<Cached>(id)).unwrap_or_else(|| {
        let side = fixture_runtime::MASK_SIZE as usize;
        let mut pixels = vec![0; side * side];
        for (i, p) in pixels.iter_mut().enumerate() {
            let x = (i % side) as f32 + 0.5 - side as f32 / 2.;
            let y = (i / side) as f32 + 0.5 - side as f32 / 2.;
            if x * x + y * y < (side as f32 * 0.49).powi(2) {
                *p = mask.map_or(255, |m| m[i]);
            }
        }
        let tex = ui.ctx().load_texture(
            "Gobo",
            egui::ColorImage::from_gray([side, side], &pixels),
            egui::TextureOptions::LINEAR,
        );
        let entry = (mask.cloned(), tex);
        ui.data_mut(|d| d.insert_temp(id, entry.clone()));
        entry
    });
    egui::Image::new((texture.id(), vec2(size, size))).corner_radius(3.)
}

fn gobo_picker(ui: &mut Ui, ch: &fixture_runtime::Channel, raw: u32, mixed: bool, label: egui::Id) -> Option<u32> {
    ch.gobo_slots().next()?;
    let mut picked = None;
    ui.horizontal(|ui| {
        if !mixed && ch.slot_name(raw).is_some() {
            ui.add(gobo_image(ui, ch, raw, 30.));
        }
        egui::ComboBox::from_id_salt("gobo")
            .width(ui.available_width())
            .truncate()
            .selected_text(if mixed { "Mixed" } else { ch.slot_name(raw).unwrap_or("Choose gobo") })
            .show_ui(ui, |ui| {
                for (v, name) in ch.gobo_slots() {
                    let icon = gobo_image(ui, ch, v, 36.);
                    let button =
                        egui::Button::image_and_text(icon, name).selected(!mixed && ch.slot_name(raw) == Some(name));
                    if ui.add_sized([ui.available_width(), 42.], button).clicked() {
                        picked = Some(v);
                    }
                }
            })
            .response
            .labelled_by(label);
    });
    picked
}

pub(super) fn mode_picker(ui: &mut Ui, d: &Device, mixed: bool) -> Option<String> {
    if d.file.fixture.modes.len() < 2 {
        ui.weak(&d.mode);
        return None;
    }
    let mut next = None;
    egui::ComboBox::from_label("DMX mode")
        .width((ui.available_width() - 86.).max(80.))
        .truncate()
        .selected_text(if mixed { "Mixed" } else { &d.mode })
        .show_ui(ui, |ui| {
            for m in &d.file.fixture.modes {
                if ui.selectable_label(!mixed && d.mode == m.name, &m.name).clicked() {
                    next = Some(m.name.clone());
                }
            }
        })
        .response
        .on_hover_text(
            "Changing mode resets the affected fixtures to their profile defaults. Check the original patch.",
        );
    next
}

pub(super) fn controls(ui: &mut Ui, group: &mut [(stagecraft_mvr::Uuid, &mut Device)], error: &mut Option<String>) {
    let mixes: Vec<_> = group.iter().map(|(id, d)| selection::Mix::read(ui, *id, d)).collect();
    let primary = &mixes[0];
    let ((_, d), others) = group.split_first_mut().unwrap();
    let runtime = d.runtime.clone();
    let channels = &runtime.channels;
    let frames = d.breaks();
    let raw: Vec<_> = channels.iter().map(|ch| ch.read(&frames).unwrap_or_default()).collect();
    let level = |i: usize| raw[i] as f32 / channels[i].max.max(1) as f32;
    let attr = |i: usize| channels[i].patch.attribute.as_str();
    let indices = 0..channels.len();
    let dim = primary.dim;
    let has_rgb = primary.rgb.is_some();
    let mut intensity = primary.intensity;
    let mut rgb = primary.rgb.unwrap_or([0.; 3]);
    let mixed = |i: usize| others.iter().any(|(_, other)| channels[i].read(&other.breaks()).ok() != Some(raw[i]));
    let mut edits = Vec::new();
    let mut color_changed = false;
    let mut intensity_changed = false;
    if dim.is_some() || has_rgb {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(82.);
                let dimmer_label = ui.strong(if mixes.iter().any(|m| (m.intensity - intensity).abs() > 0.001) {
                    "Dimmer · mixed"
                } else {
                    "Dimmer"
                });
                if dim.is_none() {
                    dimmer_label
                        .clone()
                        .on_hover_text("Scales the emitter channels together while preserving their mix.");
                }
                let mut percent = intensity * 100.;
                ui.spacing_mut().slider_width = 114.;
                let r = ui
                    .add(
                        egui::Slider::new(&mut percent, 0.0..=100.)
                            .clamping(egui::SliderClamping::Edits)
                            .vertical()
                            .show_value(false),
                    )
                    .labelled_by(dimmer_label.id);
                if r.changed() {
                    intensity = percent / 100.;
                    intensity_changed = true;
                }
                ui.label(RichText::new(format!("{percent:.0}%")).monospace().color(ACCENT));
                ui.horizontal(|ui| {
                    for (label, v) in [("Off", 0.), ("Full", 1.)] {
                        if ui.small_button(label).clicked() {
                            intensity = v;
                            intensity_changed = true;
                        }
                    }
                });
            });
            if has_rgb {
                ui.vertical(|ui| {
                    ui.strong(if mixes.iter().any(|m| m.rgb != primary.rgb) { "Color · mixed" } else { "Color" });
                    color_changed = wheel(ui, &mut rgb);
                    ui.horizontal(|ui| {
                        for (name, c) in
                            [("White", [1., 1., 1.]), ("Warm", [1., 0.52, 0.2]), ("Cool", [0.54, 0.76, 1.])]
                        {
                            if ui.small_button(name).clicked() {
                                rgb = c;
                                color_changed = true;
                            }
                        }
                    });
                });
            } else {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    color_wheels(ui, channels, &raw, &mut edits);
                });
            }
        });
    }
    // Beside the dimmer when there is room, else below the mixing colours.
    if has_rgb || dim.is_none() {
        color_wheels(ui, channels, &raw, &mut edits);
    }
    let crossfade = channels.iter().position(|ch| ch.cct_rgb_mix());
    for (i, ch) in channels.iter().enumerate() {
        if ch.gobo_slots().next().is_some() {
            ui.push_id(i, |ui| {
                let title = ui.strong(attr(i));
                if let Some(v) = gobo_picker(ui, ch, raw[i], mixed(i), title.id) {
                    edits.push((i, v));
                }
            });
        }
        if attr(i) == "Shutter1"
            && let (Some(closed), Some(open)) = (ch.shutter_level(false), ch.shutter_level(true))
        {
            ui.horizontal(|ui| {
                ui.label("Shutter");
                for (title, v) in [("Closed", closed), ("Open", open)] {
                    if ui.selectable_label(!mixed(i) && raw[i] == v, title).clicked() {
                        edits.push((i, v));
                    }
                }
            });
        }
    }
    for (label, attributes) in [
        ("Position", &["Pan", "Tilt"][..]),
        ("Optics", &["Zoom", "Focus1", "Iris", "Frost1", "Frost"][..]),
        (
            "Color channels",
            &[
                "CTC",
                "CTO",
                "CTB",
                "Tint",
                "ColorAdd_W",
                "ColorRGB_White",
                "ColorAdd_WW",
                "ColorAdd_CW",
                "ColorAdd_RY",
                "ColorAdd_UV",
                "ColorMixMode",
                "ColorSub_C",
                "ColorSub_M",
                "ColorSub_Y",
            ][..],
        ),
    ] {
        let mut first = true;
        for i in indices.clone().filter(|&i| attributes.contains(&attr(i))) {
            if first {
                ui.separator();
                ui.strong(label);
                first = false;
            }
            let (lo, hi, unit) = match (attr(i), channels[i].physical_scale()) {
                ("Pan" | "Tilt" | "Zoom", Some((lo, hi))) if hi > lo && (hi - lo) > 1. => (lo, hi, "°"),
                ("CTC" | "CTO" | "CTB", Some((lo, hi))) if lo.min(hi) >= 1000. => (lo, hi, " K"),
                _ => (0., 100., "%"),
            };
            let mut value = lo + level(i) * (hi - lo);
            let name = match attr(i) {
                "ColorAdd_W" | "ColorRGB_White" => "White",
                "ColorAdd_WW" => "Warm white",
                "ColorAdd_CW" => "Cool white",
                "ColorAdd_RY" => "Amber",
                "ColorAdd_UV" => "UV",
                "CTC" => "CCT",
                "ColorMixMode" if crossfade == Some(i) => "RGB mix",
                "ColorMixMode" => "Color mix",
                "Focus1" => "Focus",
                "Frost1" => "Frost",
                "ColorSub_C" => "Cyan",
                "ColorSub_M" => "Magenta",
                "ColorSub_Y" => "Yellow",
                other => other,
            };
            ui.horizontal(|ui| {
                let title = ui
                    .add_sized(
                        [74., 20.],
                        egui::Label::new(if mixed(i) { format!("{name} ·") } else { name.to_string() }),
                    )
                    .on_hover_text(if mixed(i) {
                        "Mixed values · editing applies to all selected fixtures"
                    } else {
                        name
                    });
                ui.spacing_mut().slider_width = (ui.available_width() - 86.).max(40.);
                if ui
                    .add(
                        egui::Slider::new(&mut value, lo..=hi)
                            .clamping(egui::SliderClamping::Edits)
                            .suffix(unit)
                            .max_decimals(display_decimals(unit, channels[i].max)),
                    )
                    .labelled_by(title.id)
                    .changed()
                {
                    edits.push((i, (((value - lo) / (hi - lo)) as f64 * channels[i].max as f64).round() as u32));
                    if attr(i) == "CTC"
                        && let Some(mix) = crossfade
                    {
                        edits.push((mix, 0));
                    }
                }
            });
        }
    }
    ui.separator();
    let defaults = ui
        .collapsing("All DMX channels", |ui| {
            let defaults = fixturecraft::ui::channel_controls(ui, d, error);
            let frames = d.breaks();
            for (i, ch) in channels.iter().enumerate() {
                if let Ok(v) = ch.read(&frames)
                    && v != raw[i]
                {
                    edits.push((i, v));
                }
            }
            defaults
        })
        .body_returned
        .unwrap_or(false);
    for ((id, device), mix) in group.iter_mut().zip(mixes) {
        if defaults {
            device.frame = device.runtime.defaults();
        }
        if intensity_changed || color_changed {
            mix.apply(ui, *id, device, intensity_changed.then_some(intensity), color_changed.then_some(rgb), error);
        }
        for &(i, v) in &edits {
            if let Err(e) = device.set(i, v) {
                *error = Some(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trackpad_pan_and_pinch_are_independent() {
        let motion = |source| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(15., 20.),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source,
        };
        assert_eq!(gestures(&[motion(egui::MouseWheelSource::Trackpad)]), (vec2(15., 20.), 1.));
        assert_eq!(gestures(&[Event::Zoom(1.25)]), (Vec2::ZERO, 1.25));
        let (pan, zoom) = gestures(&[motion(egui::MouseWheelSource::Wheel)]);
        assert_eq!(pan, Vec2::ZERO);
        assert!(zoom > 1.);
    }

    #[test]
    fn coarse_percentages_round_trip_as_displayed() {
        for n in 0..=100 {
            let raw = (n as f64 * 255. / 100.).round();
            assert_eq!(format!("{:.*}", display_decimals("%", 255), raw * 100. / 255.), n.to_string());
        }
        assert_eq!(display_decimals("%", 65535), 1);
        assert_eq!(display_decimals("°", 255), 1);
    }

    #[test]
    fn dimmer_preserves_full_channel_resolution() {
        let mut rig = Session::demo();
        let d = rig.units[0].device.as_mut().unwrap();
        let (i, ch) = d.runtime.channels.iter().enumerate().find(|(_, ch)| ch.patch.attribute == "Dimmer").unwrap();
        let max = ch.max;
        let mut error = None;
        for value in [0., 0.5, 1.] {
            write(d, i, value, &mut error);
            assert!(error.is_none());
            assert_eq!(d.runtime.channels[i].read(&d.breaks()).unwrap(), (max as f64 * value as f64).round() as u32);
        }
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    #[test]
    fn escape_clears_fixture_and_material_after_text_edit() {
        let mut h = Harness::builder().build_ui_state(
            |ui, state: &mut (Option<usize>, Option<usize>, String)| {
                clear_selection(ui, &mut state.0, &mut state.1);
                let label = ui.label("Filter");
                ui.text_edit_singleline(&mut state.2).labelled_by(label.id);
            },
            (Some(1), Some(2), String::new()),
        );
        h.run_steps(3);
        h.get_by_role(egui::Role::TextInput).click();
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().0, Some(1));
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!((h.state().0, h.state().1), (None, None));
    }

    #[test]
    fn pan_tracks_the_visible_depth_even_after_pinching_close() {
        let orbit = Orbit { yaw: 0., pitch: 0., distance: 250., center: Vec3::ZERO, floor: 0., fov: 45. };
        let mut h = Harness::builder().with_size(vec2(640., 480.)).build_ui_state(
            |ui, (cam, height): &mut (Orbit, f32)| {
                let (_, r) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                *height = r.rect.height();
                navigate(ui, &r, cam, |eye, ray| Some((-4750. - eye.x) / ray.x));
            },
            (orbit, 0.),
        );
        h.hover_at(egui::pos2(320., 240.));
        h.run_steps(3);
        for zoom in [1., 2., 2.] {
            h.event(Event::Zoom(zoom));
            h.run_steps(2);
            let before = h.state().0.camera().eye;
            h.event(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(40., 0.),
                modifiers: Default::default(),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Trackpad,
            });
            h.run_steps(2);
            let (cam, hgt) = h.state();
            let delta = cam.camera().eye - before;
            let pixels = -delta.y * hgt / (2. * (before.x + 4750.) * (cam.fov * 0.5).to_radians().tan());
            assert!((pixels - 40.).abs() < 0.05, "{pixels}");
            assert!(delta.x.abs() < 0.01);
            assert_eq!(cam.fov, 45.);
        }
    }

    #[test]
    fn pinch_passes_through_wall_and_orbit_pivot() {
        let orbit = Orbit { yaw: 0., pitch: 0., distance: 5000., center: Vec3::ZERO, floor: 0., fov: 45. };
        let mut h = Harness::builder().with_size(vec2(640., 480.)).build_ui_state(
            |ui, cam: &mut Orbit| {
                let (_, r) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                navigate(ui, &r, cam, |eye, ray| Some((4500. - eye.x) / ray.x));
            },
            orbit,
        );
        h.hover_at(egui::pos2(320., 240.));
        h.run_steps(3);
        for _ in 0..5 {
            let before = h.state().camera().eye;
            h.event(Event::Zoom(2.));
            h.run_steps(2);
            assert!(h.state().camera().eye.x < before.x - 900.);
        }
        assert!(h.state().camera().eye.x < 0.);
        assert_eq!(h.state().fov, 45.);
    }

    #[test]
    fn pan_does_not_zoom_and_pinch_changes_distance() {
        let orbit = Orbit { yaw: 0., pitch: 0., distance: 5000., center: Vec3::ZERO, floor: 0., fov: 45. };
        let mut h = Harness::builder().with_size(vec2(640., 480.)).build_ui_state(
            |ui, cam: &mut Orbit| {
                let (_, r) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                navigate(ui, &r, cam, |_, _| None);
            },
            orbit,
        );
        h.hover_at(egui::pos2(320., 240.));
        h.run_steps(3);
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(32., -40.),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
        });
        h.run_steps(2);
        assert!(h.state().center.y < 0. && h.state().center.z < 0.);
        assert_eq!(h.state().distance, 5000.);
        h.event(Event::Zoom(1.25));
        h.run_steps(2);
        assert!((h.state().distance - 4000.).abs() < 0.01);
    }

    #[test]
    fn dimmer_quick_actions_edit_frame() {
        let mut rig = Session::demo();
        let d = rig.units[0].device.take().unwrap();
        let index = d.runtime.channels.iter().position(|c| c.patch.attribute == "Dimmer").unwrap();
        let mut h = Harness::builder().with_size(vec2(340., 800.)).build_ui_state(
            |ui, d: &mut Device| {
                let mut err = None;
                controls(ui, &mut [(stagecraft_mvr::Uuid::default(), d)], &mut err);
                assert!(err.is_none());
            },
            d,
        );
        h.run_steps(3);
        for label in ["Off", "Full"] {
            h.get_by_label(label).click();
            h.run_steps(3);
            let d = h.state();
            let ch = &d.runtime.channels[index];
            assert_eq!(ch.read(&d.breaks()).unwrap(), if label == "Full" { ch.max } else { 0 });
        }
    }
}
