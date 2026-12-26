use super::{Config, Input, Preview, Protocol, Route, Snapshot, Universe, interfaces};
use crate::Session;
use egui::{Color32, RichText, Ui};
use fixturecraft::ui::{ACCENT, MUTED, PANEL};
use std::net::Ipv4Addr;

const GREEN: Color32 = Color32::from_rgb(112, 222, 178);

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    adapters: Vec<(String, Ipv4Addr)>,
    selected: usize,
    notice: Option<String>,
    error: Option<String>,
    pin: String,
    pin_rig: Option<u32>,
}

pub(crate) fn badge(line: Option<&Universe>) -> (&'static str, Color32) {
    match line.map(Universe::state) {
        Some("receiving") => ("Receiving", GREEN),
        Some("lost") => ("Lost · held", Color32::LIGHT_RED),
        Some(_) => ("Waiting", ACCENT),
        None => ("Stopped", MUTED),
    }
}

impl Panel {
    fn refresh(&mut self) {
        match interfaces() {
            Ok(list) => self.adapters = list,
            Err(e) => self.error = Some(e),
        }
    }

    pub fn button(&mut self, ui: &mut Ui, input: &Input) {
        let snapshot = &input.snapshot;
        let running = input.running();
        let healthy = snapshot.universes.values().filter(|l| !l.active.is_empty()).count();
        let text = if !running {
            RichText::new("DMX input…")
        } else if let Some((name, at, _)) = input.playing() {
            RichText::new(format!("{name}  {}", crate::ui::rehearsal::clock(at))).color(ACCENT)
        } else {
            let total = snapshot.universes.len();
            let color = if snapshot.error.is_some() || snapshot.universes.values().any(|l| l.state() == "lost") {
                Color32::LIGHT_RED
            } else if total == healthy {
                GREEN
            } else {
                ACCENT
            };
            RichText::new(format!("DMX  {healthy}/{total}")).color(color)
        };
        if ui.button(text).on_hover_text("Art-Net and sACN input, routing and signal monitor").clicked() {
            if self.open {
                self.open = false;
            } else {
                self.open();
            }
        }
    }

    pub fn open(&mut self) {
        self.open = true;
        self.refresh();
    }

    pub fn show(&mut self, ctx: &egui::Context, s: &mut Session) {
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new("DMX input")
            .open(&mut open)
            .default_size([785., 590.])
            .min_width(685.)
            .vscroll(true)
            .frame(egui::Frame::window(&ctx.style_of(ctx.theme())).fill(PANEL).inner_margin(12))
            .show(ctx, |ui| {
                let running = s.input.running();
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(53, 66, 79);
                let pin_incomplete = !running
                    && s.input.config.routes.get(self.selected).is_some_and(|r| {
                        self.pin_rig == Some(r.rig)
                            && !self.pin.trim().is_empty()
                            && self.pin.trim().parse::<Ipv4Addr>().is_err()
                    });
                ui.horizontal_wrapped(|ui| {
                    if running {
                        let playing = s.input.playing().is_some();
                        if ui.button(if playing { "Stop playback" } else { "Stop input" }).clicked() {
                            s.input.stop(&mut s.units);
                            self.notice = Some("Local controls restored".into());
                        }
                    } else if ui.add_enabled(!pin_incomplete, egui::Button::new("Start input")).clicked() {
                        self.notice = None;
                        self.error = s.input.start(s.input.config.clone(), &mut s.units).err();
                    }
                    if ui
                        .add_enabled(!pin_incomplete, egui::Button::new("Save setup"))
                        .on_hover_text("Save on this computer for this rig")
                        .clicked()
                    {
                        self.error = s.input.save().err();
                        self.notice = self.error.is_none().then(|| "Setup saved".to_owned());
                    }
                    if ui.add_enabled(!running, egui::Button::new("Load setup")).clicked() {
                        self.error = s.input.recall().err();
                        self.notice = self.error.is_none().then(|| "Setup loaded".to_owned());
                        self.pin_rig = None;
                    }
                    if let Some(msg) = &self.notice {
                        ui.colored_label(MUTED, msg);
                    }
                });
                if pin_incomplete {
                    ui.colored_label(Color32::LIGHT_RED, "Enter a sender IPv4 address or clear the field.");
                }
                if let Some(e) = self.error.as_ref().or(s.input.snapshot.error.as_ref()) {
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
                let running = s.input.running();
                let config = &mut s.input.config;
                ui.add_enabled_ui(!running, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let selected = self
                            .adapters
                            .iter()
                            .find(|(_, ip)| *ip == config.interface)
                            .map(|(name, ip)| format!("{name} · {ip}"))
                            .unwrap_or_else(|| {
                                if config.interface.is_unspecified() {
                                    "Automatic".into()
                                } else {
                                    config.interface.to_string()
                                }
                            });
                        egui::ComboBox::from_label("Interface").width(185.).selected_text(selected).show_ui(ui, |ui| {
                            ui.selectable_value(&mut config.interface, Ipv4Addr::UNSPECIFIED, "Automatic");
                            for (name, ip) in &self.adapters {
                                ui.selectable_value(&mut config.interface, *ip, format!("{name} · {ip}"));
                            }
                        });
                        if ui.button("Refresh").clicked() {
                            self.refresh();
                        }
                        let label = |p| match p {
                            Preview::Ignore => "Ignore",
                            Preview::Include => "Include",
                            Preview::Only => "Only",
                        };
                        egui::ComboBox::from_label("sACN preview").selected_text(label(config.preview)).show_ui(
                            ui,
                            |ui| {
                                for p in [Preview::Ignore, Preview::Include, Preview::Only] {
                                    ui.selectable_value(&mut config.preview, p, label(p));
                                }
                            },
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Map from patch");
                        for protocol in [Protocol::ArtNet, Protocol::Sacn] {
                            if ui
                                .button(protocol.label())
                                .on_hover_text("Rebuild routes from all patched breaks")
                                .clicked()
                            {
                                config.routes = Config::for_rig(&s.units, protocol).routes;
                                self.pin_rig = None;
                            }
                        }
                        if ui.button("+ Route").clicked() {
                            let rig = config.routes.iter().map(|r| r.rig).max().unwrap_or_default().saturating_add(1);
                            let protocol = config.routes.last().map_or(Protocol::Sacn, |r| r.protocol);
                            config.routes.push(Route::new(protocol, rig));
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong("Universe routing");
                    ui.colored_label(MUTED, "Art-Net uses the 0-based Port-Address. Rig universes start at 1.");
                });
                let missing = config.unmapped(&s.units);
                if !missing.is_empty() {
                    ui.colored_label(
                        ACCENT,
                        format!(
                            "No route for rig universes {}. Their levels stay local.",
                            missing.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
                        ),
                    );
                }
                let snapshot = &s.input.snapshot;
                let mut remove = None;
                egui::ScrollArea::vertical().id_salt("routes").max_height(190.).auto_shrink([false, true]).show(
                    ui,
                    |ui| {
                        egui::Grid::new("dmx-routes").striped(true).spacing([10., 5.]).show(ui, |ui| {
                            for title in ["Protocol", "Wire", "Rig", "Status", "Sender", "Age", "Rate", ""] {
                                ui.strong(title);
                            }
                            ui.end_row();
                            for (i, r) in config.routes.iter_mut().enumerate() {
                                let line = snapshot.universes.get(&r.rig);
                                ui.add_enabled_ui(!running, |ui| {
                                    egui::ComboBox::from_id_salt(("protocol", i))
                                        .width(89.)
                                        .selected_text(r.protocol.label())
                                        .show_ui(ui, |ui| {
                                            for p in [Protocol::ArtNet, Protocol::Sacn] {
                                                if ui.selectable_value(&mut r.protocol, p, p.label()).changed() {
                                                    r.wire = Route::new(p, r.rig).wire;
                                                }
                                            }
                                        })
                                        .response
                                        .on_hover_text(format!("Protocol for route {}", i + 1));
                                });
                                let w = ui
                                    .add_enabled(!running, egui::DragValue::new(&mut r.wire).range(r.protocol.range()));
                                let desc = if r.protocol == Protocol::ArtNet {
                                    format!(
                                        "Net {} · Sub-Net {} · Universe {}",
                                        r.wire >> 8,
                                        (r.wire >> 4) & 15,
                                        r.wire & 15
                                    )
                                } else {
                                    format!("Multicast group {}", super::receiver::group(r.wire))
                                };
                                w.on_hover_text(desc);
                                ui.add_enabled(!running, egui::DragValue::new(&mut r.rig).range(1..=u32::MAX))
                                    .on_hover_text("Rig universe");
                                let (text, color) = badge(line);
                                if ui.selectable_label(i == self.selected, RichText::new(text).color(color)).clicked() {
                                    self.selected = i;
                                    self.pin_rig = None;
                                }
                                if let Some(src) = line.and_then(|l| l.source.as_ref()) {
                                    ui.monospace(src.ip.to_string());
                                    ui.monospace(format!("{} ms", src.last.elapsed().as_millis()));
                                    ui.monospace(if line.is_some_and(|l| !l.active.is_empty()) {
                                        format!("{:.1} Hz", src.rate)
                                    } else {
                                        "—".into()
                                    });
                                } else {
                                    ui.label(r.source.map_or_else(|| "Any".into(), |ip| ip.to_string()));
                                    ui.label("—");
                                    ui.label("—");
                                }
                                if ui.add_enabled(!running, egui::Button::new("Remove")).clicked() {
                                    remove = Some(i);
                                }
                                ui.end_row();
                            }
                        });
                    },
                );
                if let Some(i) = remove {
                    config.routes.remove(i);
                    self.pin_rig = None;
                }
                if config.routes.is_empty() {
                    ui.colored_label(ACCENT, "No routes. Add a route or load a patched MVR.");
                    return;
                }
                self.selected = self.selected.min(config.routes.len() - 1);
                let r = &mut config.routes[self.selected];
                let line = snapshot.universes.get(&r.rig);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("Monitor · Rig {}", r.rig));
                    ui.label(format!("{} {}   /   UDP {}", r.protocol.label(), r.wire, r.protocol.input_port(config.interface)));
                    if self.pin_rig != Some(r.rig) || running {
                        self.pin = r.source.map_or_else(String::new, |ip| ip.to_string());
                        self.pin_rig = Some(r.rig);
                    }
                    ui.add_enabled_ui(!running, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Sender IP");
                            if ui
                                .add(egui::TextEdit::singleline(&mut self.pin).desired_width(125.).hint_text("Any"))
                                .changed()
                            {
                                if self.pin.trim().is_empty() {
                                    r.source = None;
                                } else if let Ok(ip) = self.pin.trim().parse() {
                                    r.source = Some(ip);
                                }
                            }
                        });
                    });
                });
                monitor(ui, line, snapshot);
                if running {
                    ui.colored_label(
                        MUTED,
                        "Stop input to edit routes. Signal loss holds the last frame. Stopping restores local levels.",
                    );
                } else {
                    ui.colored_label(
                        MUTED,
                        format!("Click a status to inspect its universe. Direct Art-Net unicast to this computer on UDP {}.",super::Protocol::ArtNet.input_port(config.interface)),
                    );
                }
            });
        self.open = open;
    }
}

fn monitor(ui: &mut Ui, line: Option<&Universe>, snapshot: &Snapshot) {
    if let Some(line) = line {
        if line.active.len() > 1 {
            ui.colored_label(
                ACCENT,
                format!("{} active sources. Highest priority wins, ties keep the current sender.", line.active.len()),
            );
            ui.horizontal_wrapped(|ui| {
                for (ip, priority) in &line.active {
                    ui.monospace(format!("{ip} ({priority})"));
                }
            });
        }
        if let Some(src) = &line.source {
            ui.horizontal_wrapped(|ui| {
                if src.cid.is_some() {
                    ui.label(&src.name);
                    ui.label(format!("Priority {}", src.priority));
                    if src.preview {
                        ui.colored_label(ACCENT, "Preview");
                    }
                }
                ui.label(format!("{} slots   ·   Sequence {}   ·   {} packets", src.slots, src.sequence, line.frames));
                if line.state() == "lost" {
                    ui.colored_label(Color32::LIGHT_RED, "Signal lost · holding");
                } else if src.levels.iter().all(|v| *v == 0) {
                    ui.colored_label(GREEN, "All slots zero");
                }
            });
            slot_grid(ui, &src.levels, line.active.is_empty());
        } else {
            ui.colored_label(ACCENT, "Waiting for a matching sender. Local levels remain visible.");
        }
        ui.label(format!(
            "Filtered {}   ·   Out of order {}   ·   Unmapped {}   ·   Other packets {}",
            line.filtered, line.reordered, snapshot.unmapped, snapshot.ignored
        ));
    }
}

fn slot_grid(ui: &mut Ui, levels: &[u8; 512], held: bool) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 160.), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let cell = egui::vec2((rect.width() - 37.) / 32., rect.height() / 16.);
    for (i, &v) in levels.iter().enumerate() {
        let pos = rect.left_top() + egui::vec2(37. + (i % 32) as f32 * cell.x, (i / 32) as f32 * cell.y);
        if i % 64 == 0 {
            painter.text(
                pos - egui::vec2(7., 0.),
                egui::Align2::RIGHT_TOP,
                (i + 1).to_string(),
                egui::FontId::monospace(10.),
                MUTED,
            );
        }
        let slot = egui::Rect::from_min_size(pos, cell);
        let shade = (if held { ACCENT } else { GREEN }).gamma_multiply(0.13 + 0.87 * v as f32 / 255.);
        painter.rect_filled(slot.shrink(0.75), 1., shade);
        if response.hover_pos().is_some_and(|p| slot.contains(p)) {
            response.clone().on_hover_text(format!("Slot {}   ·   {v}   ·   {:.1}%", i + 1, v as f32 * 100. / 255.));
        }
    }
}
