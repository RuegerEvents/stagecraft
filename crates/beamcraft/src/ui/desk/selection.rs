use super::{Device, Session, Ui, cmy_index, extra, rgb_index, wheel, write};
use stagecraft_mvr::Uuid;

#[derive(Default)]
pub(in crate::ui) struct Selection {
    ids: Vec<Uuid>,
    anchor: Option<Uuid>,
}

impl Selection {
    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }
    pub(in crate::ui) fn multiple(&self) -> bool {
        self.len() > 1
    }
    pub(in crate::ui) fn contains(&self, id: Uuid) -> bool {
        self.ids.contains(&id)
    }
    pub(super) fn primary(&self) -> Option<Uuid> {
        self.ids.first().copied()
    }
    pub(in crate::ui) fn single(&mut self, s: &Session) {
        self.all(s.selected.and_then(|i| s.units.get(i)).map(|u| u.uuid).into_iter().collect());
    }
    pub(in crate::ui) fn sync(&mut self, s: &Session) {
        if self.primary() != s.selected.and_then(|i| s.units.get(i)).map(|u| u.uuid) {
            self.single(s);
        } else {
            self.ids.retain(|id| s.units.iter().any(|u| u.uuid == *id));
        }
    }
    pub(super) fn all(&mut self, ids: Vec<Uuid>) {
        self.ids = ids;
        self.anchor = self.primary();
    }
    /// Make the first selected fixture the session's own selection.
    pub(super) fn lead(&self, s: &mut Session) {
        s.selected = s.units.iter().position(|u| self.primary() == Some(u.uuid));
    }
    /// A click on a fixture, in the list or in the view: ranges follow the list as shown.
    pub(in crate::ui) fn click(&mut self, s: &mut Session, search: &str, id: Uuid, m: egui::Modifiers) {
        let visible: Vec<_> = super::rows(s, search).iter().map(|(_, u)| u.uuid).collect();
        self.pick(&visible, id, m);
        self.lead(s);
    }
    pub(super) fn pick(&mut self, visible: &[Uuid], id: Uuid, m: egui::Modifiers) {
        let toggle = m.command || m.ctrl;
        if m.shift
            && let Some(a) = visible.iter().position(|v| Some(*v) == self.anchor)
            && let Some(b) = visible.iter().position(|v| *v == id)
        {
            if !toggle {
                self.ids.clear();
            }
            for &v in &visible[a.min(b)..=a.max(b)] {
                if !self.contains(v) {
                    self.ids.push(v);
                }
            }
        } else if toggle {
            if self.contains(id) {
                self.ids.retain(|v| *v != id);
                self.anchor = self.primary();
            } else {
                self.ids.push(id);
                self.anchor = Some(id);
            }
        } else {
            self.all(vec![id]);
        }
    }

    pub(in crate::ui) fn edit(&self, ui: &mut Ui, s: &mut Session, error: &mut Option<String>) {
        ui.heading(format!("{} fixtures", self.len()));
        let indices: Vec<_> = s
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| self.contains(u.uuid) && u.live.is_none() && u.device.is_some())
            .map(|(i, _)| i)
            .collect();
        let same = indices.first().is_some_and(|&i| {
            indices.iter().all(|&j| {
                let (a, b) = (&s.units[i], &s.units[j]);
                a.profile.as_ref().map(|p| p.0) == b.profile.as_ref().map(|p| p.0)
                    && a.device.as_ref().unwrap().file.fixture.fixture_type_id
                        == b.device.as_ref().unwrap().file.fixture.fixture_type_id
            })
        });
        if let Some(first) = indices.first().and_then(|&i| s.units[i].manual_zoom) {
            if indices.iter().all(|&i| s.units[i].manual_zoom == Some(first)) {
                ui.weak(format!("Manual zoom · {}°", first.beam));
            } else {
                ui.weak("Manual zoom · mixed");
            }
        }
        let mut group: Vec<_> = s
            .units
            .iter_mut()
            .filter(|u| self.contains(u.uuid) && u.live.is_none())
            .filter_map(|u| Some((u.uuid, u.device.as_mut()?)))
            .collect();
        if group.len() != self.len() {
            ui.weak(format!("{} skipped · live input or missing profile", self.len() - group.len()));
        }
        if group.is_empty() {
            return;
        }
        let before: Vec<_> = group.iter().map(|(_, d)| d.frame.clone()).collect();
        let mode = if same {
            let first = &group[0].1;
            let mixed = group.iter().any(|(_, d)| d.mode != first.mode);
            ui.strong(&first.file.fixture.name);
            let mode = super::mode_picker(ui, first, mixed);
            ui.separator();
            if mixed {
                ui.weak("Choose a shared DMX mode to edit all channels.");
                group_controls(ui, &mut group, error);
            } else {
                ui.push_id(("shared_fixture", &self.ids), |ui| super::controls(ui, &mut group, error));
            }
            mode
        } else {
            group_controls(ui, &mut group, error);
            None
        };
        if group.iter().zip(before).any(|((_, d), old)| d.frame != old) {
            s.show.dirty = true;
            s.show.looks.cancel();
        }
        if let Some(mode) = mode {
            *error = s.set_modes(&indices, &mode).err();
        }
    }
}

fn level(d: &Device, i: usize) -> f32 {
    let ch = &d.runtime.channels[i];
    ch.read(&d.breaks()).unwrap_or_default() as f32 / ch.max.max(1) as f32
}

pub(super) struct Mix {
    pub(super) dim: Option<usize>,
    emitters: Vec<usize>,
    ratios: Vec<f32>,
    /// Cyan, magenta and yellow filters, used when there are no colour emitters.
    filters: Option<[usize; 3]>,
    pub(super) intensity: f32,
    pub(super) rgb: Option<[f32; 3]>,
}
impl Mix {
    pub(super) fn read(ui: &Ui, id: Uuid, d: &Device) -> Self {
        let channels = &d.runtime.channels;
        let attr = |i: usize| channels[i].patch.attribute.as_str();
        let dim = channels.iter().position(|ch| ch.patch.attribute == "Dimmer");
        let emitters: Vec<_> =
            (0..channels.len()).filter(|&i| rgb_index(attr(i)).is_some() || extra(attr(i))).collect();
        let peak = emitters.iter().map(|&i| level(d, i)).fold(0., f32::max);
        let key = egui::Id::unique(("group_mix", id, &d.mode));
        let ratios = if peak > 0. {
            let values: Vec<_> = emitters.iter().map(|&i| level(d, i) / peak).collect();
            ui.data_mut(|data| data.insert_temp(key, values.clone()));
            values
        } else {
            ui.data(|data| data.get_temp::<Vec<f32>>(key)).filter(|v| v.len() == emitters.len()).unwrap_or_else(|| {
                emitters.iter().map(|&i| if rgb_index(attr(i)).is_some() { 1. } else { 0. }).collect()
            })
        };
        let rgb =
            match [0, 1, 2].map(|n| emitters.iter().position(|&i| rgb_index(attr(i)) == Some(n)).map(|k| ratios[k])) {
                [Some(r), Some(g), Some(b)] => Some([r, g, b]),
                _ => None,
            };
        let filters = match [0, 1, 2].map(|n| (0..channels.len()).find(|&i| cmy_index(attr(i)) == Some(n))) {
            [Some(c), Some(m), Some(y)] if rgb.is_none() => Some([c, m, y]),
            _ => None,
        };
        let rgb = rgb.or_else(|| filters.map(|f| f.map(|i| 1. - level(d, i))));
        Self { dim, emitters, ratios, filters, intensity: dim.map_or(peak, |i| level(d, i)), rgb }
    }
    pub(super) fn apply(
        &self,
        ui: &Ui,
        id: Uuid,
        d: &mut Device,
        dimmer: Option<f32>,
        mut rgb: Option<[f32; 3]>,
        error: &mut Option<String>,
    ) {
        if let (Some(i), Some(v)) = (self.dim, dimmer) {
            write(d, i, v, error);
        }
        if let Some(filters) = self.filters
            && let Some(rgb) = rgb.take()
        {
            for (i, v) in filters.into_iter().zip(rgb) {
                write(d, i, 1. - v, error);
            }
        }
        if rgb.is_none() && self.dim.is_some() {
            return;
        }
        let mut ratios = self.ratios.clone();
        if let Some(rgb) = rgb {
            if let Some(i) = d.runtime.channels.iter().position(|c| c.cct_rgb_mix()) {
                write(d, i, 1., error);
            }
            for (v, &i) in ratios.iter_mut().zip(&self.emitters) {
                *v = rgb_index(&d.runtime.channels[i].patch.attribute).map_or(0., |c| rgb[c]);
            }
            ui.data_mut(|data| data.insert_temp(egui::Id::unique(("group_mix", id, &d.mode)), ratios.clone()));
        }
        let gain = if self.dim.is_some() { 1. } else { dimmer.unwrap_or(self.intensity) };
        for (&i, v) in self.emitters.iter().zip(ratios) {
            write(d, i, v * gain, error);
        }
    }
}

fn group_controls(ui: &mut Ui, group: &mut [(Uuid, &mut Device)], error: &mut Option<String>) {
    let mixes: Vec<_> = group.iter().map(|(id, d)| Mix::read(ui, *id, d)).collect();
    let mut dimmer = None;
    let mut color = None;
    if mixes.iter().all(|m| m.dim.is_some() || m.rgb.is_some()) {
        let mut v = mixes[0].intensity * 100.;
        let mixed = mixes.iter().any(|m| (m.intensity * 100. - v).abs() > 0.1);
        let label = ui.strong(if mixed { "Dimmer · mixed" } else { "Dimmer" });
        ui.spacing_mut().slider_width = (ui.available_width() - 90.).max(40.);
        if ui
            .add(
                egui::Slider::new(&mut v, 0.0..=100.).clamping(egui::SliderClamping::Edits).suffix("%").max_decimals(1),
            )
            .labelled_by(label.id)
            .changed()
        {
            dimmer = Some(v / 100.);
        }
        ui.horizontal(|ui| {
            for (name, value) in [("Off", 0.), ("Full", 1.)] {
                if ui.small_button(name).clicked() {
                    dimmer = Some(value);
                }
            }
        });
    } else {
        ui.weak("No common dimmer");
    }
    if mixes.iter().all(|m| m.rgb.is_some()) {
        ui.strong(if mixes.iter().any(|m| m.rgb != mixes[0].rgb) { "Color · mixed" } else { "Color" });
        let mut rgb = mixes[0].rgb.unwrap();
        if wheel(ui, &mut rgb) {
            color = Some(rgb);
        }
        if ui.small_button("White").clicked() {
            color = Some([1.; 3]);
        }
    }
    if dimmer.is_some() || color.is_some() {
        for ((id, d), mix) in group.iter_mut().zip(mixes) {
            mix.apply(ui, *id, d, dimmer, color, error);
        }
    }
    ui.weak("Select one fixture type and mode for more controls.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    #[test]
    fn shift_range_uses_filtered_order_and_command_toggles() {
        let s = Session::demo();
        let ids = [3, 0, 2, 1].map(|i| s.units[i].uuid);
        let mut sel = Selection::default();
        sel.pick(&ids, ids[0], egui::Modifiers::NONE);
        sel.pick(&ids, ids[2], egui::Modifiers::SHIFT);
        assert_eq!(sel.ids, ids[..3]);
        sel.pick(&ids, ids[1], egui::Modifiers::COMMAND);
        assert_eq!(sel.ids, [ids[0], ids[2]]);
        sel.pick(&ids, ids[3], egui::Modifiers::CTRL);
        assert_eq!(sel.ids, [ids[0], ids[2], ids[3]]);
    }
    #[test]
    fn group_dimmer_leaves_other_channels_and_live_units_untouched() {
        let mut s = Session::demo();
        let mut sel = Selection::default();
        sel.all(s.units[..3].iter().map(|u| u.uuid).collect());
        s.units[2].live = s.units[3].device.take();
        let mut expected = Vec::new();
        for (i, u) in s.units.iter_mut().enumerate() {
            let Some(d) = u.device.as_mut() else {
                expected.push(None);
                continue;
            };
            let before = d.frame.clone();
            if i < 2 {
                let k = d.runtime.channels.iter().position(|ch| ch.patch.attribute == "Dimmer").unwrap();
                d.set(k, 0).unwrap();
            }
            expected.push(Some(std::mem::replace(&mut d.frame, before)));
        }
        let mut h = Harness::builder().with_size(egui::vec2(320., 800.)).build_ui_state(
            move |ui, s: &mut Session| {
                let mut err = None;
                sel.edit(ui, s, &mut err);
                assert!(err.is_none());
            },
            s,
        );
        h.run_steps(3);
        h.get_by_label("Off").click();
        h.run_steps(3);
        for (u, want) in h.state().units.iter().zip(expected) {
            assert_eq!(u.device.as_ref().map(|d| &d.frame), want.as_ref());
        }
        assert!(h.state().show.dirty);
    }
    /// A discharge head: a dimmer, CMY filters and three colour wheels, no emitters.
    fn subtractive() -> Session {
        let mut s = Session::demo();
        let source = s.units[0].device.as_ref().unwrap();
        let mut file = (*source.file).clone();
        let mode = file.fixture.modes.iter_mut().find(|m| m.name == source.mode).unwrap();
        mode.channels.retain(|c| !c.logical_channels[0].attribute.starts_with("ColorAdd"));
        let wheel = mode.channels.iter().find(|c| c.logical_channels[0].attribute == "Color1").unwrap().clone();
        for (n, offset) in [("Color2", 101), ("Color3", 102)] {
            let mut c = wheel.clone();
            c.offsets = vec![offset];
            c.initial_function = None;
            c.logical_channels[0].attribute = n.into();
            for f in &mut c.logical_channels[0].functions {
                f.attribute = n.into();
            }
            mode.channels.push(c);
        }
        let mode = mode.name.clone();
        let device = Device::for_mode(std::sync::Arc::new(file), &mode).unwrap();
        s.units.truncate(2);
        for u in &mut s.units {
            u.device = Some(device.clone());
        }
        s
    }
    #[test]
    fn the_colour_picker_drives_cmy_filters() {
        let mut s = subtractive();
        let mut error = None;
        egui::__run_test_ui(|ui| {
            let (id, d) = (s.units[0].uuid, s.units[0].device.as_mut().unwrap());
            Mix::read(ui, id, d).apply(ui, id, d, Some(0.5), Some([1., 0.25, 0.]), &mut error);
            let mix = Mix::read(ui, id, d);
            assert!(mix.rgb.unwrap().iter().zip([1., 0.25, 0.]).all(|(a, b)| (a - b).abs() < 0.01), "{:?}", mix.rgb);
            assert!((mix.intensity - 0.5).abs() < 0.01, "filters are no dimmer");
            let level = |a: &str| level(d, d.runtime.channels.iter().position(|c| c.patch.attribute == a).unwrap());
            assert!(level("ColorSub_C") < 0.01 && (level("ColorSub_M") - 0.75).abs() < 0.01);
            assert!(level("ColorSub_Y") > 0.99);
        });
        assert!(error.is_none());
    }
    #[test]
    fn every_colour_wheel_is_offered_beside_the_picker() {
        let s = subtractive();
        let mut selection = Selection::default();
        selection.all(s.units.iter().map(|u| u.uuid).collect());
        let d = s.units[0].device.as_ref().unwrap();
        let index = d.runtime.channels.iter().position(|c| c.patch.attribute == "Color3").unwrap();
        let (raw, _, tint) = d.runtime.channels[index].color_slots().last().unwrap();
        assert_ne!(tint, glam::Vec3::ONE);
        let mut h = Harness::builder().with_size(egui::vec2(330., 1400.)).build_ui_state(
            move |ui, s: &mut Session| {
                let mut err = None;
                selection.edit(ui, s, &mut err);
                assert!(err.is_none());
            },
            s,
        );
        h.run_steps(4);
        for label in ["Color", "Color wheel 1", "Color wheel 2", "Color wheel 3", "Cyan", "Magenta", "Yellow"] {
            assert!(h.query_all_by_label(label).next().is_some(), "{label}");
        }
        h.get_all_by_role(egui::Role::Button)
            .rfind(|b| {
                b.accesskit_node().label().is_some_and(|l| l.starts_with("Color ") && l.ends_with(&format!(" {raw}")))
            })
            .unwrap()
            .click();
        h.run_steps(4);
        for u in &h.state().units {
            let d = u.device.as_ref().unwrap();
            assert_eq!(d.runtime.channels[index].read(&d.breaks()).unwrap(), raw);
        }
    }
    #[test]
    fn matching_heads_share_gobo_picker_without_copying_position() {
        let s = Session::demo();
        let mut selection = Selection::default();
        selection.all(s.units[..2].iter().map(|u| u.uuid).collect());
        let positions: Vec<_> =
            s.units[..2].iter().map(|u| u.device.as_ref().unwrap().frame[0][..4].to_vec()).collect();
        let d = s.units[0].device.as_ref().unwrap();
        let (index, ch) = d.runtime.channels.iter().enumerate().find(|(_, ch)| ch.patch.attribute == "Gobo1").unwrap();
        let (raw, name) = ch.gobo_slots().find(|(v, _)| ch.gobo_mask(*v).is_some()).unwrap();
        let name = name.to_string();
        let mut h = Harness::builder().with_size(egui::vec2(330., 920.)).build_ui_state(
            move |ui, s: &mut Session| {
                let mut err = None;
                selection.edit(ui, s, &mut err);
                assert!(err.is_none());
            },
            s,
        );
        h.run_steps(4);
        h.get_by_role_and_label(egui::Role::ComboBox, "Gobo1").click();
        h.run_steps(4);
        h.get_by_label(&name).click();
        h.run_steps(4);
        for (u, pos) in h.state().units.iter().zip(positions) {
            let d = u.device.as_ref().unwrap();
            assert_eq!(&d.frame[0][..4], pos.as_slice());
            assert_eq!(d.runtime.channels[index].read(&d.breaks()).unwrap(), raw);
        }
    }

    #[test]
    fn negative_exposure_does_not_resize_panel() {
        let mut h = Harness::builder()
            .with_context_setup(fixturecraft::ui::setup)
            .with_size(egui::vec2(920., 630.))
            .build_ui_state(
                |ui, state: &mut (lighting_renderer::Settings, f32)| {
                    let r = egui::Panel::right("inspector")
                        .default_size(320.)
                        .min_size(280.)
                        .frame(egui::Frame::NONE.inner_margin(15))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                                fixturecraft::ui::exposure(ui, &mut state.0);
                                fixturecraft::ui::room_light(ui, &mut state.0);
                            });
                        });
                    state.1 = r.response.rect.width();
                },
                (lighting_renderer::Settings::default(), 0.),
            );
        h.run_steps(4);
        let width = h.state().1;
        let rect = h.get_by_role_and_label(egui::Role::Slider, "Exposure").rect();
        let mut pos = rect.center();
        h.hover_at(pos);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
            h.run_steps(2);
            if pressed {
                pos.x = rect.left() + 2.;
                h.hover_at(pos);
                h.run_steps(8);
            }
        }
        assert!(h.state().0.exposure_ev < -2.);
        assert_eq!(h.state().1, width);
    }
}
