//! The element list and inspector are projections of the same XML revision
//! exposed through fixture_tree. Only an explicit Apply commits a form.
mod viewport;
use super::xml::{self, Action, Edit, Fields, Row};
use crate::{
    Session,
    ui::{ACCENT, MUTED, PANEL},
};
use egui::{Color32, RichText, Ui};
use glam::{EulerRot, Mat4, Vec3};

#[derive(Default)]
pub(crate) struct Panel {
    pub active: bool,
    visual: viewport::Visual,
    pub original: Option<Session>,
    pub notice: String,
    rev: Option<u64>,
    rows: Vec<Row>,
    selected: usize,
    category: usize,
    search: String,
    pending: Fields,
    add: Option<String>,
    errors: Vec<String>,
    show_errors: bool,
    remove: bool,
}

const GROUPS: [&str; 6] = ["Fixture", "DMX", "Geometry", "Models", "Wheels", "All elements"];
fn group(rows: &[Row], mut i: usize) -> usize {
    while let Some(p) = rows[i].parent {
        match rows[i].tag.as_str() {
            "DMXModes" => return 1,
            "Geometries" => return 2,
            "Models" => return 3,
            "Wheels" => return 4,
            _ => i = p,
        }
    }
    0
}

fn start_fields(tag: &str, s: &Session) -> Fields {
    let mut fields = Fields::new();
    let mut put = |k: &str, v: &str| {
        fields.insert(k.into(), v.into());
    };
    if xml::fields(tag).contains(&"Name") {
        put("Name", &format!("New {tag}"))
    }
    match tag {
        "DMXMode" => put("Geometry", &s.file.fixture.modes[0].geometry),
        "DMXChannel" => {
            put("Geometry", &s.file.fixture.mode(&s.mode).unwrap().geometry);
            put("Offset", &(s.frame.first().map_or(0, Vec::len) + 1).to_string());
            put("DMXBreak", "1");
            put("Attribute", "Dimmer");
        }
        "LogicalChannel" => put("Attribute", "Dimmer"),
        "ChannelFunction" | "ChannelSet" => {
            if tag == "ChannelFunction" {
                put("Attribute", "Dimmer");
                put("Default", "0/1");
            }
            put("DMXFrom", "0/1");
            put("PhysicalFrom", "0");
            put("PhysicalTo", "1");
        }
        "Model" => {
            put("PrimitiveType", "Cube");
            for k in ["Length", "Width", "Height"] {
                put(k, "0.1")
            }
        }
        "Beam" => {
            put("BeamType", "Spot");
            put("BeamAngle", "15");
            put("FieldAngle", "23");
            put("LuminousFlux", "10000");
        }
        "Break" => {
            put("DMXBreak", "1");
            put("DMXOffset", "1");
        }
        _ => (),
    }
    fields
}

fn position(ui: &mut Ui, value: &mut String) -> bool {
    let Some(mut matrix) = (if value.is_empty() { Some(Mat4::IDENTITY) } else { stagecraft_gdtf::parse_matrix(value) })
    else {
        return ui.text_edit_singleline(value).on_hover_text("Position matrix").changed();
    };
    let mut changed = false;
    let mut xyz = matrix.w_axis.truncate().to_array().map(|x| x * 1000.);
    ui.label(RichText::new("Local position · mm").color(MUTED));
    ui.horizontal_wrapped(|ui| {
        for (axis, d) in ["X", "Y", "Z"].into_iter().zip(&mut xyz) {
            changed |= ui
                .add(egui::DragValue::new(d).speed(0.5).prefix(format!("{axis} ")))
                .on_hover_text(format!("{axis} position in mm"))
                .changed();
        }
    });
    if changed {
        matrix.w_axis = Vec3::from_array(xyz).mul_add(Vec3::splat(0.001), Vec3::ZERO).extend(1.);
    }
    let rotation = glam::Mat3::from_mat4(matrix);
    if (rotation.determinant() - 1.).abs() < 0.001
        && (rotation.transpose() * rotation).abs_diff_eq(glam::Mat3::IDENTITY, 1e-4)
    {
        let (z, y, x) = matrix.to_euler(EulerRot::ZYX);
        let mut angles = [x, y, z].map(f32::to_degrees);
        ui.label(RichText::new("Local rotation · degrees").color(MUTED));
        let mut rotate = false;
        ui.horizontal_wrapped(|ui| {
            for (axis, d) in ["X", "Y", "Z"].into_iter().zip(&mut angles) {
                rotate |= ui
                    .add(egui::DragValue::new(d).speed(0.5).prefix(format!("{axis} ")).suffix("°"))
                    .on_hover_text(format!("Rotate around {axis}"))
                    .changed();
            }
        });
        if rotate {
            let [x, y, z] = angles.map(f32::to_radians);
            let mut rotation = Mat4::from_euler(EulerRot::ZYX, z, y, x);
            rotation.w_axis = matrix.w_axis;
            matrix = rotation;
            changed = true;
        }
    }
    if changed {
        *value = super::transform::matrix_text(matrix);
    }
    changed
}

fn property(ui: &mut Ui, key: &str, value: &mut String, rows: &[Row]) -> bool {
    if key == "Position" {
        return position(ui, value);
    }
    let label = match key {
        "Length" => "Length · m",
        "Width" => "Width · m",
        "Height" => "Height · m",
        "BeamRadius" => "Lens radius · m",
        "BeamAngle" => "Beam angle · °",
        "FieldAngle" => "Field angle · °",
        "LuminousFlux" => "Luminous flux · lm",
        "ColorTemperature" => "Colour temperature · K",
        "PowerConsumption" => "Power · W",
        "DMXFrom" => "DMX start",
        "PhysicalFrom" => "Physical start",
        "PhysicalTo" => "Physical end",
        "RealFade" => "Fade time · s",
        "RealAcceleration" => "Acceleration time · s",
        "InitialFunction" => "Initial function",
        "Offset" => "Slots · coarse, fine",
        "DMXBreak" => "DMX break",
        "FixtureTypeID" => "Fixture type UUID",
        "ShortName" => "Short name",
        "LongName" => "Long name",
        "MediaFileName" => "Wheel image",
        "WheelSlotIndex" => "Wheel slot",
        "Color" => "Colour · x, y, Y",
        "Default" => "Default value",
        _ => key,
    };
    let caption = ui.horizontal(|ui|{
        let caption=ui.label(RichText::new(label).color(MUTED).size(12.));
        let hint=match key{
            "DMXFrom"=>"The function starts at this value. 8/1 means 8 at 8 bits. 32768/2 is the midpoint at 16 bits.",
            "Offset"=>"Enter slots in order of significance. For example, 1,2 makes slot 1 coarse and slot 2 fine. Use None for virtual channels.",
            "Default"=>"Initial value when you choose Defaults. The number after / is the byte count.",
            "Position"=>"Local position relative to the parent.",
            "WheelSlotIndex"=>"Use 1 for the first slot on this wheel.",
            _=>return caption,
        };
        let info=ui.small_button(RichText::new("i").strong().color(MUTED));
        egui::Popup::menu(&info).show(|ui|{ui.set_max_width(245.);ui.label(hint);});
        info.on_hover_text(hint);
        caption
    }).inner;
    let choices: Vec<&str> = match key {
        "Geometry" => rows.iter().filter(|r| group(rows, r.id) == 2).map(|r| r.attr("Name")).collect(),
        "Wheel" | "Model" | "Attribute" => rows.iter().filter(|r| r.tag == key).map(|r| r.attr("Name")).collect(),
        "PrimitiveType" => {
            vec!["Cube", "Cylinder", "Sphere", "Base1_1", "Yoke", "Head", "Scanner1_1", "Conventional1_1", "Pigtail"]
        }
        "BeamType" => vec!["Spot", "Wash", "None", "Rectangle", "PC", "Fresnel", "Glow"],
        "LampType" => vec!["LED", "Discharge", "Tungsten", "Halogen"],
        _ => vec![],
    };
    if choices.iter().any(|c| !c.is_empty()) {
        let old = value.clone();
        egui::ComboBox::from_id_salt(key)
            .width(ui.available_width())
            .selected_text(if value.is_empty() { "Choose…" } else { value.as_str() })
            .show_ui(ui, |ui| {
                if matches!(key, "Model" | "Wheel") {
                    ui.selectable_value(value, String::new(), "None");
                }
                for c in choices.into_iter().filter(|s| !s.is_empty()) {
                    ui.selectable_value(value, c.into(), c);
                }
            })
            .response
            .labelled_by(caption.id);
        old != *value
    } else {
        let mut text = egui::TextEdit::singleline(value).desired_width(f32::INFINITY);
        if matches!(key, "DMXFrom" | "Default" | "Highlight") {
            text = text.hint_text("e.g. 128/1 or 32768/2");
        }
        let mut changed = ui.add(text).labelled_by(caption.id).changed();
        if key == "DMXFrom"
            && let Some((number, width)) = value.split_once('/')
            && let Ok(bytes) = width.trim_end_matches(['s', 'S']).parse::<usize>()
            && (1..=4).contains(&bytes)
            && let Ok(mut raw) = number.parse::<u32>()
            && fixture_runtime::dmx(value, bytes).is_some()
        {
            let max = u32::MAX >> (8 * (4 - bytes));
            ui.spacing_mut().slider_width = ui.available_width();
            if ui
                .add(egui::Slider::new(&mut raw, 0..=max).integer().show_value(false))
                .on_hover_text("Drag the range boundary")
                .changed()
            {
                *value = format!("{raw}/{width}");
                changed = true;
            }
        }
        changed
    }
}

impl Panel {
    pub fn modified(&self) -> bool {
        !self.pending.is_empty() || self.add.is_some()
    }
    pub fn reset(&mut self) {
        self.pending.clear();
        self.add = None;
        self.remove = false;
    }

    fn refresh(&mut self, s: &Session) -> Result<(), String> {
        if self.rev != Some(s.revision) {
            if self.modified() {
                return Err("The profile changed while editing. Discard the pending fields to refresh.".into());
            }
            self.original = None;
            self.rows = s.tree()?;
            self.visual.refresh(&self.rows, s);
            self.errors = s.errors();
            self.selected = self.selected.clamp(1, self.rows.len().saturating_sub(1).max(1));
            self.rev = Some(s.revision);
        }
        Ok(())
    }

    fn pending_delta(&self, s: &Session) -> Result<Mat4, String> {
        let part = self.visual.part(self.selected).ok_or("Select an active geometry.")?;
        let local = s.runtime.mesh.parts[part].instance.local;
        if local.determinant().abs() < 1e-8 {
            return Err("The original position is singular.".into());
        }
        let desired =
            self.pending.get("Position").and_then(|v| stagecraft_gdtf::parse_matrix(v)).ok_or("Invalid position")?;
        Ok(local.inverse() * stagecraft_gdtf::mesh::to_mm(desired))
    }

    fn apply(&mut self, s: &mut Session, action: Action) -> Result<(), String> {
        let edit = Edit {
            node: self.selected,
            action,
            attributes: self.pending.clone(),
            tag: self.add.clone(),
            revision: self.rev,
        };
        let selected = if self.visual.pivot == Some(self.selected)
            && action == Action::Set
            && self.pending.contains_key("Position")
        {
            s.transform_local(self.selected, self.rev, true, self.pending_delta(s)?)?;
            self.selected
        } else {
            self.visual.pivot = None;
            s.edit(edit)?
        };
        self.reset();
        self.selected = selected;
        self.notice.clear();
        self.refresh(s)?;
        if let Some(row) = self.rows.get(self.selected)
            && row.tag == "DMXMode"
            && matches!(action, Action::Duplicate | Action::Add)
        {
            s.select(row.attr("Name"))?;
        }
        Ok(())
    }

    /// Index of the first physical instance of the selected XML channel and
    /// the start of the selected function/set in that instance's resolution.
    pub fn test_channel(&self, s: &Session) -> Option<(usize, Option<u32>)> {
        if self.rev != Some(s.revision) {
            return None;
        }
        let selected = self.rows.get(self.selected)?;
        if let Some(part) = self.visual.part(self.selected) {
            return s.runtime.channels.iter().position(|ch| ch.drives(part)).map(|i| (i, None));
        }
        let mut channel = selected;
        while channel.tag != "DMXChannel" {
            channel = self.rows.get(channel.parent?)?;
        }
        let container = channel.parent?;
        let mode = self.rows.get(self.rows.get(container)?.parent?)?;
        if mode.attr("Name") != s.mode {
            return None;
        }
        let index = self.rows[container + 1..channel.id]
            .iter()
            .filter(|r| r.parent == Some(container) && r.tag == "DMXChannel")
            .count();
        let (i, ch) = s.runtime.channels.iter().enumerate().find(|(_, ch)| ch.patch.channel == index)?;
        let start = fixture_runtime::dmx(selected.attr("DMXFrom"), ch.patch.offsets.len());
        Some((i, start))
    }

    pub fn preview<'a>(&'a mut self, s: &'a Session) -> &'a Session {
        if self.active
            && let Some(original) = &mut self.original
        {
            original.preview = s.preview;
            for (dst, src) in original.frame.iter_mut().zip(&s.frame) {
                let n = dst.len().min(src.len());
                dst[..n].copy_from_slice(&src[..n]);
            }
            return original;
        }
        s
    }

    fn pick(&mut self, index: usize, s: &mut Session, error: &mut Option<String>) {
        if self.modified() {
            *error = Some("Apply or revert the pending fields first.".into());
            return;
        }
        self.visual.pivot = None;
        self.visual.instance = None;
        self.selected = index;
        self.remove = false;
        let mut i = Some(index);
        while let Some(id) = i {
            let row = &self.rows[id];
            if row.tag == "DMXMode" && row.attr("Name") != s.mode {
                *error = s.select(row.attr("Name")).err();
                break;
            }
            i = row.parent;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, s: &mut Session, error: &mut Option<String>) {
        if let Err(e) = self.refresh(s) {
            *error = Some(e);
            if self.modified() {
                egui::Panel::top("edit conflict").show(ui, |ui| {
                    if ui.button("Discard pending fields").clicked() {
                        self.reset();
                        *error = None;
                    }
                });
            }
            return;
        }
        egui::Panel::top("edit tools")
            .exact_size(42.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin::symmetric(14, 0)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui.add_enabled(!self.modified() && s.can_undo(), egui::Button::new("Undo")).clicked() {
                        *error = s.restore(false).err();
                    }
                    if ui.add_enabled(!self.modified() && s.can_redo(), egui::Button::new("Redo")).clicked() {
                        *error = s.restore(true).err();
                    }
                    ui.separator();
                    let mut mode = s.mode.clone();
                    ui.add_enabled_ui(!self.modified(), |ui| {
                        egui::ComboBox::from_label("DMX mode").selected_text(&mode).width(160.).truncate().show_ui(
                            ui,
                            |ui| {
                                for m in &s.file.fixture.modes {
                                    ui.selectable_value(&mut mode, m.name.clone(), &m.name);
                                }
                            },
                        );
                    });
                    if mode != s.mode {
                        *error = s.select(&mode).err();
                        if self.category == 1
                            && let Some(row) = self.rows.iter().find(|r| r.tag == "DMXMode" && r.attr("Name") == mode)
                        {
                            self.selected = row.id;
                        }
                        self.original = None;
                    }
                    ui.label(
                        RichText::new(format!("{} slots", s.frame.iter().map(Vec::len).sum::<usize>())).color(MUTED),
                    );
                    if ui.button(if self.original.is_some() { "Show draft" } else { "Show original" }).clicked() {
                        if self.original.is_some() {
                            self.original = None
                        } else {
                            match s.original() {
                                Ok(original) => self.original = Some(original),
                                Err(e) => *error = Some(e),
                            }
                        }
                    }
                    if self.original.is_some() {
                        ui.colored_label(ACCENT, "Original");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let status = if self.errors.is_empty() {
                            RichText::new("Checks passed").color(Color32::from_rgb(112, 222, 178))
                        } else {
                            RichText::new(format!("{} issues", self.errors.len())).color(ACCENT)
                        };
                        if ui.button(status).clicked() {
                            self.show_errors = true;
                        }
                        if self.modified() {
                            ui.colored_label(ACCENT, "Pending fields");
                        } else if s.dirty() {
                            ui.colored_label(ACCENT, "Unsaved");
                        }
                    });
                });
            });
        egui::Window::new("Profile checks").open(&mut self.show_errors).vscroll(true).default_width(430.).show(
            ui.ctx(),
            |ui| {
                if self.errors.is_empty() {
                    ui.label("No blocking issues found.");
                }
                for e in &self.errors {
                    ui.colored_label(ACCENT, e);
                }
                if !s.runtime.warnings.is_empty() {
                    ui.separator();
                    ui.strong("Preview warnings");
                }
                for w in &s.runtime.warnings {
                    ui.label(w);
                }
            },
        );
        egui::Panel::left("profile tree")
            .default_size(245.)
            .min_size(185.)
            .max_size(400.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(14))
            .show(ui, |ui| {
                ui.strong("Fixture structure");
                ui.spacing_mut().button_padding = egui::vec2(6., 3.);
                ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
                ui.horizontal_wrapped(|ui| {
                    ui.visuals_mut().selection.bg_fill = Color32::from_rgb(65, 73, 88);
                    for (i, label) in GROUPS.iter().enumerate() {
                        if ui.selectable_label(self.category == i, *label).clicked() {
                            if self.modified() {
                                *error = Some("Apply or revert the pending fields first.".into());
                            } else {
                                self.visual.pivot = None;
                                self.category = i;
                                self.search.clear();
                                self.selected = self
                                    .rows
                                    .iter()
                                    .find(|r| r.id > 0 && (i == 5 || group(&self.rows, r.id) == i))
                                    .map_or(1, |r| r.id);
                                self.remove = false;
                            }
                        }
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Find part or channel")
                        .desired_width(f32::INFINITY),
                );
                ui.separator();
                let query = self.search.to_lowercase();
                let ids: Vec<_> = self
                    .rows
                    .iter()
                    .filter(|r| {
                        r.id > 0
                            && (self.category == 5 || group(&self.rows, r.id) == self.category)
                            && (query.is_empty()
                                || r.label.to_lowercase().contains(&query)
                                || r.tag.to_lowercase().contains(&query))
                    })
                    .map(|r| r.id)
                    .collect();
                let mut pick = None;
                if ids.is_empty() {
                    if self.category == 4 && self.search.is_empty() && !self.modified() {
                        if ui.button("Add first wheel").clicked() {
                            self.selected = 1;
                            self.pending = start_fields("Wheel", s);
                            self.add = Some("Wheel".into());
                        }
                    } else {
                        ui.label("No matching elements");
                    }
                }
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(58, 65, 78);
                ui.spacing_mut().interact_size.y = 22.;
                let mut scroll = egui::ScrollArea::vertical().id_salt(self.category);
                if std::mem::take(&mut self.visual.reveal)
                    && let Some(i) = ids.iter().position(|&n| n == self.selected)
                {
                    scroll = scroll.vertical_scroll_offset(
                        (i as f32 * (22. + ui.spacing().item_spacing.y) - ui.available_height() * 0.45).max(0.),
                    );
                }
                scroll.show_rows(ui, 22., ids.len(), |ui, range| {
                    for &i in &ids[range] {
                        let r = &self.rows[i];
                        ui.push_id(i, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(r.depth.saturating_sub(2).min(7) as f32 * 10.);
                                let label = if matches!(r.tag.as_str(), "Axis" | "Beam" | "DMXMode" | "LogicalChannel")
                                {
                                    format!("{} · {}", r.tag, r.label)
                                } else {
                                    r.label.clone()
                                };
                                let text = RichText::new(label).color(if self.selected == i {
                                    ACCENT
                                } else if matches!(r.tag.as_str(), "ChannelFunction" | "ChannelSet") {
                                    MUTED
                                } else {
                                    Color32::WHITE
                                });
                                let button = egui::Button::selectable(self.selected == i, text).truncate();
                                if ui.add(button).on_hover_text(&r.tag).clicked() {
                                    pick = Some(i);
                                }
                            });
                        });
                    }
                });
                if let Some(i) = pick {
                    self.pick(i, s, error);
                }
            });
        egui::Panel::right("edit properties")
            .default_size(318.)
            .min_size(255.)
            .max_size(480.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(15))
            .show(ui, |ui| {
                let Some(row) = self.rows.get(self.selected) else { return };
                let tag = self.add.as_deref().unwrap_or(&row.tag);
                let heading = match tag {
                    "DMXMode" => "DMX mode",
                    "DMXChannel" => "DMX channel",
                    "LogicalChannel" => "Logical channel",
                    "ChannelFunction" => "Channel function",
                    "ChannelSet" => "Channel set",
                    "FixtureType" => "Fixture",
                    "GeometryReference" => "Geometry reference",
                    "DMXModes" => "DMX modes",
                    "DMXChannels" => "DMX channels",
                    _ => tag,
                };
                ui.label(
                    RichText::new(if self.add.is_some() { format!("Add {heading}") } else { heading.into() })
                        .size(19.)
                        .strong(),
                );
                if !self.errors.is_empty() {
                    ui.colored_label(ACCENT, &self.errors[0]);
                }
                let dirty = self.modified();
                let mut action = None;
                let mut add = None;
                ui.horizontal_wrapped(|ui| {
                    if dirty && ui.button("Apply").clicked() {
                        action = Some(if self.add.is_some() { Action::Add } else { Action::Set });
                    }
                    if dirty && ui.button("Revert").clicked() {
                        action = None;
                        add = Some(String::new());
                    }
                    if !dirty {
                        if !xml::children(tag).is_empty() {
                            crate::ui::menu_button(ui, "Add", |ui| {
                                for child in xml::children(tag) {
                                    if ui.button(*child).clicked() {
                                        add = Some(child.to_string());
                                        ui.close();
                                    }
                                }
                            });
                        }
                        if row.parent.is_some_and(|p| xml::children(&self.rows[p].tag).contains(&tag)) {
                            if ui.button("Duplicate").clicked() {
                                action = Some(Action::Duplicate);
                            }
                            if ui.button("Remove").clicked() {
                                self.remove = true;
                            }
                        }
                    }
                });
                if self.remove {
                    ui.horizontal(|ui| {
                        if ui.button("Confirm removal").clicked() {
                            action = Some(Action::Remove);
                        }
                        if ui.button("Cancel").clicked() {
                            self.remove = false;
                        }
                    });
                }
                ui.separator();
                let mut select = None;
                let mut keys = xml::fields(tag).to_vec();
                if tag == "DMXChannel" && self.add.is_some() {
                    keys.push("Attribute");
                }
                if self.add.is_none() {
                    for k in row.attributes.keys() {
                        if !keys.contains(&k.as_str()) {
                            keys.push(k);
                        }
                    }
                }
                egui::ScrollArea::vertical().id_salt((row.id, tag)).auto_shrink([false, false]).show(ui, |ui| {
                    if self.add.is_none() && self.rev == Some(s.revision) && group(&self.rows, row.id) == 2 {
                        select = self.visual.tools(ui, row, s, !dirty && self.original.is_none());
                        if self.visual.pivot == Some(row.id) {
                            keys.retain(|&key| key == "Position");
                        }
                        ui.separator();
                    }
                    if keys.is_empty() && tag != "Geometries" {
                        ui.label("Select a child or add an element.");
                    }
                    for key in keys {
                        let old = if self.add.is_some() { "" } else { row.attr(key) };
                        let mut value = self.pending.get(key).map_or_else(|| old.to_owned(), Clone::clone);
                        if ui.push_id(key, |ui| property(ui, key, &mut value, &self.rows)).inner {
                            if value == old {
                                self.pending.remove(key);
                            } else {
                                self.pending.insert(key.into(), value);
                            }
                            self.remove = false;
                        }
                    }
                });
                let attribute = row.attr("Attribute").to_owned();
                if let Some(i) = select {
                    *error = self.select_part(i).err();
                }
                if let Some(tag) = add {
                    self.reset();
                    if !tag.is_empty() {
                        self.pending = start_fields(&tag, s);
                        if tag == "ChannelFunction" {
                            self.pending.insert("Attribute".into(), attribute);
                        }
                        self.add = Some(tag);
                    }
                }
                if let Some(action) = action {
                    *error = self.apply(s, action).err();
                }
            });
    }
}
