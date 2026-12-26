//! Recorded DMX input: record, play, rename and hand over to the export.
use super::*;

const RED: Color32 = Color32::from_rgb(255, 92, 92);

impl Panel {
    /// Toolbar control. Hidden without a signal to record.
    pub fn record_button(&mut self, ui: &mut Ui, s: &mut Session, error: &mut Option<String>) {
        if !s.input.receiving() {
            return;
        }
        let (text, command) = match s.input.recording() {
            Some(time) => (RichText::new(format!("Stop  {}", clock(time.as_secs_f64()))).color(RED), "take_stop"),
            None => (RichText::new("Record"), "take_record"),
        };
        let id = egui::IdSalt::new("record dot");
        let button = egui::Button::new((egui::Atom::custom(id, egui::vec2(10., 10.)), text)).atom_ui(ui);
        if let Some((_, rect)) = button.custom_rects().find(|(i, _)| *i == id) {
            if command == "take_stop" {
                ui.painter().rect_filled(rect.shrink(0.5), 1., RED);
            } else {
                ui.painter().circle_filled(rect.center(), 4.5, RED);
            }
        }
        let hint = "Record the DMX input and the camera. Stopped recordings appear in the Takes tab.";
        if button.response.on_hover_text(hint).clicked() {
            *error = s.show_command(command, &json!({})).err();
            if command == "take_stop" {
                self.tab = 4;
            }
        }
    }

    pub(super) fn takes(&mut self, ui: &mut Ui, s: &mut Session, error: &mut Option<String>) {
        if s.input.receiving() {
            self.record_button(ui, s, error);
        } else if s.input.playing().is_none() {
            ui.label("Start DMX input to record a show from your desk.");
            if ui.button("DMX input…").clicked() {
                self.input_requested = true;
            }
        }
        ui.separator();
        if let Some(editor) = &mut self.take_editor {
            let title = ui.strong("Rename take");
            let field = egui::TextEdit::singleline(&mut editor.name).desired_width(f32::INFINITY);
            let r = ui.add(field).labelled_by(title.id);
            if std::mem::take(&mut editor.focus) {
                r.request_focus();
            }
            let old = editor.original.clone().unwrap_or_default();
            let name = editor.name.trim().to_owned();
            let valid = !name.is_empty() && (name == old || !s.show.takes.contains_key(&name));
            let mut save = valid && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut close = false;
            ui.horizontal(|ui| {
                save |= ui.add_enabled(valid, egui::Button::new("Rename")).clicked();
                close = ui.button("Cancel").clicked();
            });
            if save && name != old {
                *error = s.show_command("take_rename", &json!({"name":old,"to":name})).err();
            }
            if save || close {
                self.take_editor = None;
            }
            ui.separator();
        }
        if s.show.takes.is_empty() {
            ui.weak("No takes yet. A take keeps every DMX change with its timing and the camera moves.");
            return;
        }
        let playing = s.input.playing().map(|(name, at, length)| (name.to_owned(), at, length));
        let mut command = None;
        let mut export = None;
        egui::ScrollArea::vertical().id_salt("takes").auto_shrink([false, false]).show(ui, |ui| {
            for (name, take) in &s.show.takes {
                ui.push_id(name, |ui| {
                    ui.strong(name);
                    let n = take.universes();
                    ui.colored_label(
                        MUTED,
                        format!(
                            "{}  ·  {n} {}{}",
                            clock(take.seconds()),
                            if n == 1 { "universe" } else { "universes" },
                            if take.has_moves() { "  ·  camera" } else { "" }
                        ),
                    );
                    let here = playing.as_ref().filter(|(p, ..)| p == name);
                    if let Some((_, at, length)) = here {
                        ui.add(egui::ProgressBar::new((at / length.max(0.001)) as f32).desired_height(6.));
                    }
                    ui.horizontal(|ui| {
                        let (text, action) = if here.is_some() { ("Stop", "take_stop") } else { ("Play", "take_play") };
                        let ready = !s.input.receiving();
                        if ui
                            .add_enabled(ready, egui::Button::new(text))
                            .on_disabled_hover_text("Stop DMX input to play a take.")
                            .clicked()
                        {
                            command = Some((action, json!({"name":name})));
                        }
                        if ui.button("Export MP4…").clicked() {
                            export = Some(name.clone());
                        }
                        menu_button(ui, "Edit", |ui| {
                            if ui.button("Rename…").clicked() {
                                let (original, name) = (Some(name.clone()), name.clone());
                                self.take_editor = Some(LookEditor { original, name, focus: true });
                                ui.close();
                            }
                            ui.menu_button("Delete", |ui| {
                                if ui.button("Delete take").clicked() {
                                    command = Some(("take_delete", json!({"name":name})));
                                    ui.close();
                                }
                            });
                        });
                    });
                });
                ui.separator();
            }
        });
        if let Some((name, args)) = command {
            *error = s.show_command(name, &args).err();
        }
        if let Some(name) = export {
            self.video.open_take(s, &name);
        }
    }
}
