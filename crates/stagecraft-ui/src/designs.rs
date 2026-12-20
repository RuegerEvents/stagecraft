//! Shared library, placement and presentation controls.
use crate::{
    app::Studio,
    dialog_ui,
    i18n::t,
    state::{FileRequest, Tool, View},
};
use egui::Ui;
use serde_json::{Value, json};
use stagecraft_core::{Id, ObjectKind, props};

#[derive(Default)]
pub(crate) struct State {
    pub(crate) rehang: Option<(Id, Id, f64)>,
    target: Option<Target>,
    include: bool,
    pub(crate) category: String,
    pub(crate) preset: String,
    pub(crate) array_editor: Option<Id>,
    removal: Option<(String, Option<String>, String)>,
    edit: Option<Edit>,
    input: String,
    focus_input: bool,
    problem: Option<String>,
    names: [String; 2],
    template: String,
    pub pending: Option<Pending>,
    delete: Vec<Id>,
    pub(crate) replace: Vec<Value>,
    row: Option<(Id, u32, f64, f64)>,
    preview: Option<(Id, Value)>,
}
impl State {
    pub fn clear_target(&mut self) {
        self.target = None;
    }
    fn begin(&mut self, edit: Edit) {
        self.include = true;
        self.edit = Some(edit);
        self.input.clear();
        self.names = ["A".into(), "B".into()];
        self.focus_input = true;
        self.problem = None;
    }
    pub fn reset_preview(&mut self) {
        self.row = None;
        self.preview = None;
        self.pending = None;
    }
}
pub(crate) enum Pending {
    Array(&'static str),
    Prop(&'static str),
    Assembly(String),
}

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Group(String),
    Combination(String),
}

fn inspect(s: &mut Studio, target: Target) {
    let _ = s.run("selection.clear", json!({}));
    s.ui.library.designs.target = Some(target);
    crate::dock::bring_forward(&mut s.ui.layout, crate::state::PanelKind::Inspector);
}

pub fn inspector(ui: &mut Ui, s: &mut Studio) -> bool {
    use crate::widgets;
    let Some(target) = s.ui.library.designs.target.clone() else { return false };
    let doc = s.engine.doc().clone();
    let v = &doc.variants;
    let (name, kind, title) = match &target {
        Target::Group(n) if v.groups.contains_key(n) => (n, "group", t("design.group_title")),
        Target::Combination(n) if v.combinations.contains_key(n) => (n, "combination", t("design.combo_title")),
        _ => {
            s.ui.library.designs.target = None;
            return false;
        }
    };
    widgets::section(ui, title);
    let mut renamed = None;
    egui::Grid::new(("variant_properties", kind, name)).num_columns(2).spacing([6., 3.]).show(ui, |ui| {
        if let Some(new) =
            crate::inspector::field(ui, "inspector.name", &format!("variant_{kind}_{name}"), Some(name.clone()))
        {
            renamed = Some(new);
        }
        if let Target::Combination(_) = target {
            for (key, g) in &v.groups {
                widgets::prop_label(ui, key);
                let current = v.combinations[name].get(key);
                let r = widgets::combo_w(ui.available_width() - 8., key)
                    .selected_text(current.map_or(t("design.unchanged"), String::as_str))
                    .show_ui(ui, |ui| {
                        for option in g.options.keys() {
                            if ui.selectable_label(current == Some(option), option).clicked() && current != Some(option)
                            {
                                let _ = s.run("variant.update", json!({"name":name,"group":key,"option":option}));
                            }
                        }
                    });
                widgets::name(&r.response, egui::Role::ComboBox, format!("Combination option {key}"));
                ui.end_row();
            }
        }
    });
    if let Some(new) = renamed {
        if let Ok(result) = s.run("variant.rename", json!({"target":kind,"name":name,"new_name":new})) {
            let new = result["name"].as_str().unwrap().to_owned();
            s.ui.library.designs.target = Some(match target {
                Target::Group(_) => Target::Group(new),
                Target::Combination(_) => Target::Combination(new),
            });
        }
        return true;
    }
    match &target {
        Target::Group(group) => {
            let g = &v.groups[group];
            widgets::section(ui, t("design.options"));
            for option in g.options.keys() {
                ui.horizontal(|ui| {
                    if widgets::icon_button(ui, widgets::Icon::Dot(option == &g.active), &format!("Activate {option}"))
                        .on_hover_text(t("design.activate"))
                        .clicked()
                        && option != &g.active
                    {
                        let _ = s.run("variant.switch", json!({"group":group,"name":option}));
                    }
                    if let Some(new) = widgets::edit_field_hint(
                        ui,
                        egui::Id::unique(("option", group, option)),
                        option,
                        ui.available_width() - 26.,
                        &format!("Option name {option}"),
                        "",
                    ) {
                        let _ = s.run(
                            "variant.rename",
                            json!({"target":"option","group":group,"name":option,"new_name":new}),
                        );
                    }
                    if ui
                        .add_enabled_ui(g.options.len() > 1, |ui| {
                            widgets::icon_button(ui, widgets::Icon::Close, &format!("Delete option {option}"))
                        })
                        .inner
                        .on_hover_text(t("design.remove_option"))
                        .on_disabled_hover_text(t("design.last_option"))
                        .clicked()
                    {
                        let fallback = if option == &g.active {
                            g.options.keys().find(|k| *k != option).unwrap()
                        } else {
                            &g.active
                        };
                        s.ui.library.designs.removal = Some((group.clone(), Some(option.clone()), fallback.clone()));
                    }
                });
            }
            if widgets::button(ui, t("design.duplicate"), &format!("Duplicate option in {group}")).clicked() {
                s.ui.library.designs.begin(Edit::Duplicate(group.clone()));
            }
            if g.members.is_empty() {
                ui.weak(t("design.add_hint"));
            } else if ui.button(format!("{} ({})", t("design.select_members"), g.members.len())).clicked() {
                let _ = s.run("selection.set", json!({"ids":g.members}));
            }
            if ui.button(t("design.remove_group")).clicked() {
                s.ui.library.designs.removal = Some((group.clone(), None, g.active.clone()));
            }
        }
        Target::Combination(_) => {
            if ui.button(t("design.delete_combo")).clicked() && s.run("variant.forget", json!({"name":name})).is_ok() {
                s.ui.library.designs.target = None;
            }
        }
    }
    true
}

pub fn variants(ui: &mut Ui, s: &mut Studio) {
    let doc = s.engine.doc().clone();
    let ids = s.engine.selection().to_vec();
    use crate::{
        listview::{self, Col},
        widgets,
    };
    let groups = &doc.variants.groups;
    if header(ui, &[Col::fill(t("design.group")), Col::fill(t("design.active"))], t("design.create"), true) {
        let free = ids.iter().all(|id| !groups.values().any(|g| g.members.contains(id)));
        s.ui.library.designs.begin(Edit::Group(if free { ids } else { vec![] }));
    }
    if groups.is_empty() {
        ui.weak(t("design.empty"));
    } else {
        for (group, g) in groups {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
                let target = Target::Group(group.clone());
                let selected = s.ui.library.designs.target.as_ref() == Some(&target);
                let r = ui.add_sized([width, 20.], egui::Button::selectable(selected, group).truncate());
                widgets::name(&r, egui::Role::Button, format!("Group {group}"));
                if r.on_hover_text(group).clicked() {
                    inspect(s, target.clone());
                }
                let r = widgets::combo_w(width, ("active", group)).selected_text(&g.active).show_ui(ui, |ui| {
                    for name in g.options.keys() {
                        if ui.selectable_label(name == &g.active, name).clicked() {
                            if name == &g.active || s.run("variant.switch", json!({"group":group,"name":name})).is_ok()
                            {
                                inspect(s, target.clone());
                            }
                        }
                    }
                    ui.separator();
                    if ui.button(t("design.duplicate")).clicked() {
                        s.ui.library.designs.begin(Edit::Duplicate(group.clone()));
                        ui.close();
                    }
                });
                widgets::name(&r.response, egui::Role::ComboBox, format!("Active option {group}"));
            });
        }
        ui.add_space(4.);
        let cols = [Col::fill(t("design.saved"))];
        if header(ui, &cols, t("design.save_combination"), true) {
            s.ui.library.designs.begin(Edit::Save);
        }
        if doc.variants.combinations.is_empty() {
            ui.weak(t("design.no_saved"));
        }
        for (name, choices) in &doc.variants.combinations {
            let active = choices.len() == groups.len()
                && choices.iter().all(|(g, n)| groups.get(g).is_some_and(|group| &group.active == n));
            let target = Target::Combination(name.clone());
            let (r, cells, ink) = listview::row(
                ui,
                &cols,
                s.ui.library.designs.target.as_ref() == Some(&target),
                &format!("Combination {name}"),
            );
            listview::cell(ui, cells[0], &format!("{}  {name}", if active { "✓" } else { "  " }), ink, false);
            if r.on_hover_text(choices.iter().map(|(g, n)| format!("{g} · {n}")).collect::<Vec<_>>().join("\n"))
                .clicked()
            {
                if active || s.run("variant.apply", json!({"name":name})).is_ok() {
                    inspect(s, target);
                }
            }
        }
    }
    for o in doc.objects.values().filter(|o| o.parent.is_some() || o.attrs.contains_key("missing_mount")) {
        let Some(reason) = stagecraft_core::mounts::warning(&doc, o.id) else { continue };
        let label = if reason == "missing_mount" { t("design.missing_mount") } else { t("rig.invalid_mount") };
        if ui.button(format!("⚠ {} · {}", label, o.name)).clicked() {
            let _ = s.run("selection.set", json!({"ids":[o.id]}));
        }
    }
}

enum Edit {
    Group(Vec<Id>),
    Duplicate(String),
    Save,
    Share(Vec<Id>),
    Transfer(Vec<Id>, String),
}

fn header(ui: &mut Ui, cols: &[crate::listview::Col<'_>], action: &str, enabled: bool) -> bool {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - ui.spacing().item_spacing.x - 18.).max(0.);
        ui.allocate_ui(egui::vec2(width, 20.), |ui| crate::listview::header(ui, cols));
        ui.add_enabled_ui(enabled, |ui| crate::widgets::icon_button(ui, crate::widgets::Icon::Plus, action))
            .inner
            .on_hover_text(action)
            .clicked()
    })
    .inner
}

fn edit_dialog(ui: &mut Ui, s: &mut Studio) {
    let state = &mut s.ui.library.designs;
    let Some(edit) = state.edit.take() else { return };
    let mut command = None;
    let (title, action, cmd) = match &edit {
        Edit::Group(_) => (t("design.create"), t("design.create_button"), "variant.create"),
        Edit::Duplicate(_) => (t("design.duplicate"), t("design.duplicate_button"), "variant.duplicate"),
        Edit::Save => (
            t("design.save_combination"),
            if s.engine.doc().variants.combinations.contains_key(state.input.trim()) {
                t("design.update")
            } else {
                t("design.save_combination")
            },
            "variant.save",
        ),
        Edit::Transfer(..) => (t("design.transfer"), t("design.move"), "variant.assign"),
        Edit::Share(_) => (t("design.make_selection_shared"), t("design.share"), "variant.assign"),
    };
    let closed = dialog_ui::modal(ui.ctx(), "variant_edit", title, "list", |ui| {
        if let Edit::Duplicate(group) = &edit {
            if let Some(g) = s.engine.doc().variants.groups.get(group) {
                ui.label(format!("{group} · {}", g.active));
            }
        }
        let sharing = matches!(edit, Edit::Share(_) | Edit::Transfer(..));
        if let Edit::Transfer(_, group) = &edit {
            ui.strong(group);
            ui.label(t("design.transfer_hint"));
        } else if sharing {
            ui.label(t("design.share_warning"));
        } else {
            ui.label(match edit {
                Edit::Group(_) => t("design.group"),
                Edit::Duplicate(_) => t("design.option_name"),
                _ => t("design.combination_name"),
            });
            let r = ui.text_edit_singleline(&mut state.input);
            if state.focus_input {
                r.request_focus();
                state.focus_input = false;
            }
            if let Edit::Group(ids) = &edit {
                if ids.is_empty() {
                    ui.weak(t("design.empty_group"));
                } else {
                    ui.checkbox(&mut state.include, t("design.include"));
                }
                for (i, key) in ["design.original", "design.copy"].iter().enumerate() {
                    ui.label(t(key));
                    ui.text_edit_singleline(&mut state.names[i]);
                }
            }
        }
        if let Some(message) = &state.problem {
            ui.colored_label(ui.visuals().error_fg_color, message);
        }
        let ready = sharing || !state.input.trim().is_empty();
        if dialog_ui::actions(ui, action, ready, sharing)
            || (ready && !sharing && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            let name = state.input.trim();
            let args = match &edit {
                Edit::Group(ids) => {
                    let ids = if state.include { ids.as_slice() } else { &[] };
                    json!({"group":name,"ids":ids,"original":state.names[0].trim(),"name":state.names[1].trim()})
                }
                Edit::Duplicate(group) => json!({"group":group,"name":name}),
                Edit::Save => json!({"name":name}),
                Edit::Transfer(ids, group) => json!({"group":group,"ids":ids}),
                Edit::Share(ids) => json!({"group":"","ids":ids}),
            };
            command = Some((cmd, args));
        }
    });
    if closed {
        return;
    }
    if let Some((cmd, args)) = command {
        let next = match &edit {
            Edit::Duplicate(group) => Some(Target::Group(group.clone())),
            Edit::Group(_) => Some(Target::Group(state.input.trim().into())),
            Edit::Save => Some(Target::Combination(state.input.trim().into())),
            _ => None,
        };
        match s.run(cmd, args) {
            Ok(_) => {
                if let Some(target) = next {
                    inspect(s, target);
                }
                return;
            }
            Err(e) => s.ui.library.designs.problem = Some(e.message),
        }
    }
    s.ui.library.designs.edit = Some(edit);
}

pub fn membership(ui: &mut Ui, s: &mut Studio, ids: &[Id]) {
    use crate::widgets;
    let groups = &s.engine.doc().variants.groups;
    if groups.is_empty() {
        return;
    }
    let current = crate::inspector::common(
        ids.iter().map(|id| groups.iter().find(|(_, g)| g.members.contains(id)).map(|(n, _)| n.as_str()).unwrap_or("")),
    );
    let shared = t("design.shared");
    let caption = |group: &str| format!("{} · {}", group, groups[group].active);
    let shown = match current {
        Some("") => shared.to_owned(),
        Some(group) => caption(group),
        None => t("inspector.mixed").to_owned(),
    };
    widgets::prop_label(ui, t("design.membership"));
    let mut choice = None;
    let r = widgets::combo_w(ui.available_width() - 8., "variant_membership").selected_text(shown).show_ui(ui, |ui| {
        if ui.selectable_label(current == Some(""), shared).clicked() && current != Some("") {
            choice = Some(String::new());
        }
        for group in groups.keys() {
            let active = current == Some(group.as_str());
            if ui.selectable_label(active, caption(group)).clicked() && !active {
                choice = Some(group.clone());
            }
        }
    });
    widgets::name(&r.response, egui::Role::ComboBox, "Inspector variant");
    ui.end_row();
    if let Some(group) = choice {
        if group.is_empty() {
            s.ui.library.designs.begin(Edit::Share(ids.to_vec()));
        } else if ids.iter().any(|id| groups.iter().any(|(key, g)| key != &group && g.members.contains(id))) {
            s.ui.library.designs.begin(Edit::Transfer(ids.to_vec(), group));
        } else {
            let _ = s.run("variant.assign", json!({"group":group,"ids":ids}));
        }
    }
}

pub fn delete(s: &mut Studio, ids: Vec<Id>) {
    let doc = s.engine.doc();
    if doc.variants.groups.values().any(|g| {
        g.members.iter().any(|id| {
            let mut current = doc.objects.get(id);
            if !current.is_some_and(|o| matches!(o.kind, ObjectKind::Fixture { address: Some(_), .. })) {
                return false;
            }
            while let Some(o) = current {
                if ids.contains(&o.id) {
                    return true;
                }
                current = o.parent.and_then(|p| doc.objects.get(&p));
            }
            false
        })
    }) {
        s.ui.library.designs.delete = ids;
    } else {
        let _ = s.run("object.delete", json!({"ids":ids}));
    }
}
pub fn confirm(ui: &mut Ui, s: &mut Studio) {
    crate::rigging::preview(ui, s);
    edit_dialog(ui, s);
    if let Some((group, name, mut fallback)) = s.ui.library.designs.removal.take() {
        let mut remove = false;
        let v = &s.engine.doc().variants;
        let Some(g) = v.groups.get(&group) else { return };
        let title = if name.is_some() { t("design.remove_option") } else { t("design.remove_group") };
        let closed = dialog_ui::modal(ui.ctx(), "remove_variant", title.trim_end_matches('…'), "trash-2", |ui| {
            ui.strong(&group);
            if let Some(option) = &name {
                ui.label(option);
                ui.label(t("design.fallback"));
                crate::widgets::combo_w(ui.available_width(), "fallback").selected_text(&fallback).show_ui(ui, |ui| {
                    for key in g.options.keys().filter(|key| *key != option) {
                        ui.selectable_value(&mut fallback, key.clone(), key);
                    }
                });
            } else {
                ui.label(crate::i18n::tf("design.keep_active", &[("name", &g.active)]));
                if v.combinations.values().any(|c| c.len() == 1 && c.contains_key(&group)) {
                    ui.label(t("design.empty_after_delete"));
                }
                for key in g.options.keys().filter(|k| *k != &g.active) {
                    ui.label(format!("− {key}"));
                }
            }
            let affected = v
                .combinations
                .iter()
                .filter(|(_, choices)| choices.get(&group).is_some_and(|key| name.as_ref().is_none_or(|n| n == key)))
                .map(|(n, _)| n.clone())
                .collect::<Vec<_>>();
            if !affected.is_empty() {
                ui.label(t("design.affected"));
                ui.weak(affected.join(", "));
            }
            remove = dialog_ui::actions(ui, t("design.delete"), true, true);
        });
        if remove {
            if s.run("variant.delete", json!({"group":group,"name":name,"fallback":name.as_ref().map(|_|&fallback)}))
                .is_ok()
                && name.is_none()
            {
                s.ui.library.designs.clear_target();
            }
        } else if !closed {
            s.ui.library.designs.removal = Some((group, name, fallback));
        }
    }
    if !s.ui.library.designs.replace.is_empty() {
        let closed = dialog_ui::modal(ui.ctx(), "replace_scope", t("design.replace_equipment"), "copy", |ui| {
            for (all, label) in [(false, t("design.only_here")), (true, t("design.everywhere"))] {
                if dialog_ui::choice(ui, label) {
                    let mut steps = std::mem::take(&mut s.ui.library.designs.replace);
                    for step in &mut steps {
                        if is_replacement(step) {
                            step["args"]["all_variants"] = json!(all);
                        }
                    }
                    let _ = s.run("batch", json!({"commands":steps}));
                }
            }
            dialog_ui::cancel(ui);
        });
        if closed {
            s.ui.library.designs.replace.clear();
        }
    }
    if s.ui.library.designs.delete.is_empty() {
        return;
    }
    let closed = dialog_ui::modal(ui.ctx(), "design_delete", t("design.remove_from_this_option"), "trash-2", |ui| {
        for (reserve, label) in
            [(true, t("design.keep_dmx_addresses_reserved")), (false, t("design.release_addresses_here"))]
        {
            if dialog_ui::choice(ui, label) {
                let ids = std::mem::take(&mut s.ui.library.designs.delete);
                let _ = s.run("object.delete", json!({"ids":ids,"reserve_patch":reserve}));
            }
        }
        dialog_ui::cancel(ui);
    });
    if closed {
        s.ui.library.designs.delete.clear();
    }
}

fn arm(s: &mut Studio, p: Pending) {
    s.ui.set_tool(Tool::Select);
    if s.ui.view == View::Sheets {
        let _ = s.run("ui.set_view", json!({"view":"plan"}));
    }
    s.ui.library.designs.pending = Some(p);
    s.ui.info(t("design.click_in_plan_to_place_esc_cancels"));
}
pub fn place(s: &mut Studio, mut at: [f64; 3], hit: Option<Id>) {
    let layer = s.active_layer_arg();
    let result = match s.ui.library.designs.pending.take() {
        Some(Pending::Array(model)) => {
            let mut args = json!({"model":model,"position":at,"layer":layer});
            if let Some(id) = hit.filter(|id| s.engine.doc().objects.get(id).is_some_and(crate::rigging::host)) {
                let along = stagecraft_core::geom::world(s.engine.doc(), id)
                    .map(|w| w.inverse().transform_point3(glam::DVec3::new(at[0], at[1], w.translation.z)).x);
                args = json!({"model":model,"parent":id,"along":along});
            }
            s.run("array.create", args)
        }
        Some(Pending::Prop(key)) => {
            let mount = hit.filter(|id| {
                s.engine.doc().objects.get(id).and_then(props::spec).is_some_and(|(p, _)| {
                    (key.starts_with("top") && matches!(p.key, "tripod" | "pole" | "crank"))
                        || (key == "pole" && p.key == "sub")
                })
            });
            let args = match mount {
                Some(parent) => json!({"preset":key,"parent":parent,"inherit_variant":true}),
                None => json!({"preset":key,"position":at,"layer":layer,"inherit_variant":true}),
            };
            s.run("prop.create", args)
        }
        Some(Pending::Assembly(name)) => {
            if let Some(active) = s.ui.active_layer.and_then(|id| s.engine.doc().layers.get(&id)) {
                at[2] = active.elevation;
            }
            s.run("assembly.place", json!({"name":name,"at":at,"layer":layer}))
        }
        None => return,
    };
    if let Ok(v) = result {
        let ids = v.get("ids").cloned().unwrap_or_else(|| json!([v["id"]]));
        let _ = s.run("selection.set", json!({"ids":ids}));
    }
}

pub fn library(ui: &mut Ui, s: &mut Studio) {
    use crate::{
        library_drag::{self, Item},
        listview::{self, Col},
        widgets,
    };
    let all = t("library.all");
    let categories = [
        all,
        t("design.lighting"),
        "Audio",
        "Stands",
        t("design.truss"),
        "Decor",
        "Furniture",
        "Equipment",
        t("design.my_sets"),
    ];
    ui.horizontal(|ui| {
        let state = &mut s.ui.library;
        let r = ui.add(
            egui::TextEdit::singleline(&mut state.filter)
                .hint_text(t("library.search"))
                .desired_width((ui.available_width() - 36.).max(40.)),
        );
        widgets::name(&r, egui::Role::TextInput, "Filter library");
        let plus = widgets::icon_button(ui, widgets::Icon::Plus, t("library.add")).on_hover_text(t("library.add"));
        egui::Popup::menu(&plus).show(|ui| {
            crate::library::imports(ui, s);
            if ui.button(t("design.import_3d_model")).clicked() {
                s.ui.file_request = Some(FileRequest::ImportModel);
                ui.close();
            }
            if ui.button(t("library.manage")).clicked() {
                s.ui.library.designs.category = t("design.my_sets").into();
                s.ui.library.filter.clear();
                ui.close();
            }
        });
    });
    let state = &mut s.ui.library;
    let cat = &mut state.designs.category;
    if cat.is_empty() {
        *cat = all.into();
    }
    let r = widgets::combo_w(ui.available_width(), "library_category").selected_text(cat.as_str()).show_ui(ui, |ui| {
        for label in categories {
            ui.selectable_value(cat, label.to_owned(), label);
        }
    });
    widgets::name(&r.response, egui::Role::ComboBox, "Library category");
    let category = cat.clone();
    let query = state.filter.trim().to_lowercase();
    let visible = |c: &str| category == all || category == c;
    let matches = |label: &str| query.split_whitespace().all(|w| label.to_lowercase().contains(w));
    let scroll_id = ui.make_persistent_id("library_filter");
    let changed = ui.data_mut(|d| {
        let old = d.get_temp_mut_or_default::<(String, String)>(scroll_id);
        if *old != (category.clone(), query.clone()) {
            *old = (category.clone(), query.clone());
            true
        } else {
            false
        }
    });
    let mut area = egui::ScrollArea::vertical().id_salt("library_rows").auto_shrink([false, false]);
    if changed {
        area = area.vertical_scroll_offset(0.);
    }
    area.show(ui, |ui| {
        let mut hits = false;
        if visible(t("design.lighting")) {
            if s.ui.tutorial.active && query.is_empty() {
                crate::library::imports(ui, s);
            }
            if s.engine.doc().fixture_types.values().any(|ft| matches(&ft.display_name())) {
                crate::library::fixtures(ui, s);
                hits = true;
            }
        }
        let cols = [Col::fixed("", 48.), Col::fill("")];
        for c in &categories[2..8] {
            if !visible(c) {
                continue;
            }
            let mut first = true;
            for p in props::CATALOG
                .iter()
                .filter(|p| p.category == *c && matches(&format!("{} {} {}", p.category, p.name, p.key)))
            {
                if first {
                    listview::group(ui, c);
                    first = false;
                }
                hits = true;
                let active = matches!(s.ui.library.designs.pending,Some(Pending::Prop(k)) if k==p.key);
                let (r, cells, ink) = listview::catalog_row(ui, &cols, active, p.name);
                library_drag::source(&r, Item::Prop(p.key));
                thumbnail(ui, cells[0], egui::Id::unique(("prop_preview", p.key)), p.category == "Decor", || {
                    stagecraft_geom::kinds::preset_mesh(p)
                });
                listview::cell(ui, cells[1], p.name, ink, false);
                let [w, d, h] = p.size;
                if r.on_hover_text(format!("{} · {w} × {d} × {h} mm\n{}", p.name, t("library.drag"))).clicked() {
                    arm(s, Pending::Prop(p.key));
                }
            }
            if *c == "Audio" {
                for model in stagecraft_core::array::MODELS
                    .iter()
                    .filter(|m| matches(&format!("Audio line array {} {}", m.key, m.name)))
                {
                    if first {
                        listview::group(ui, c);
                        first = false;
                    }
                    hits = true;
                    let active = matches!(s.ui.library.designs.pending,Some(Pending::Array(k)) if k==model.key);
                    let (r, cells, ink) = listview::catalog_row(ui, &cols, active, model.name);
                    library_drag::source(&r, Item::Array(model.key));
                    thumbnail(ui, cells[0], egui::Id::unique(("array_preview", model.key)), false, || {
                        stagecraft_geom::kinds::array::mesh(
                            &stagecraft_core::array::Array::new(model.key, 4, true).unwrap(),
                        )
                    });
                    listview::cell(ui, cells[1], model.name, ink, false);
                    if r.on_hover_text(t("array.drag")).clicked() {
                        arm(s, Pending::Array(model.key));
                    }
                }
            }
            if *c == t("design.truss") {
                for p in stagecraft_geom::truss_profiles() {
                    if !matches(&format!("Truss {} {}", p.name, p.maker)) {
                        continue;
                    }
                    if first {
                        listview::group(ui, c);
                        first = false;
                    }
                    hits = true;
                    let active = s.ui.tool == Tool::Truss && s.ui.options.truss_profile == p.name;
                    let (r, cells, ink) = listview::catalog_row(ui, &cols, active, &format!("Truss {}", p.name));
                    library_drag::source(&r, Item::Truss(p.name.clone()));
                    thumbnail(
                        ui,
                        cells[0],
                        egui::Id::unique(("truss_preview", &p.name, p.width.to_bits())),
                        false,
                        || stagecraft_geom::kinds::truss::mesh_piece(p.width * 3.0, &p, stagecraft_geom::Lod::Full),
                    );
                    listview::cell(ui, cells[1], &format!("{} · {}", p.name, p.maker), ink, false);
                    if r.on_hover_text(format!("{} · {} mm\n{}", p.name, p.width, t("library.drag"))).clicked() {
                        let _ = s.run("ui.set_tool_options", json!({"truss_profile":p.name}));
                        s.ui.set_tool(Tool::Truss);
                    }
                }
            }
        }
        if visible(t("design.my_sets")) {
            let doc = s.engine.doc().clone();
            let mut first = true;
            for (name, item) in doc.library.templates.iter().filter(|(name, _)| matches(name)) {
                if first {
                    listview::group(ui, t("design.my_sets"));
                    first = false;
                }
                hits = true;
                let (r, cells, ink) = listview::catalog_row(
                    ui,
                    &cols,
                    matches!(&s.ui.library.designs.pending,Some(Pending::Assembly(k)) if k==name),
                    name,
                );
                library_drag::source(&r, Item::Assembly(name.clone()));
                listview::cell(ui, cells[0], &format!("v{}", item.revision), ink, false);
                listview::cell(ui, cells[1], name, ink, false);
                r.context_menu(|ui| {
                    if ui.button(t("design.export")).clicked() {
                        s.ui.file_request = Some(FileRequest::ExportSet(name.clone()));
                        ui.close();
                    }
                });
                if r.on_hover_text(t("library.drag")).clicked() {
                    arm(s, Pending::Assembly(name.clone()));
                }
            }
            if category != all {
                sets(ui, s);
            }
        }
        if !hits && !query.is_empty() {
            listview::empty(ui, t("share.no_hits"));
        }
    });
}
fn sets(ui: &mut Ui, s: &mut Studio) {
    crate::widgets::section(ui, t("library.manage"));
    ui.add(egui::TextEdit::singleline(&mut s.ui.library.designs.template).hint_text(t("design.set_name")));
    let name = s.ui.library.designs.template.trim().to_owned();
    let doc = s.engine.doc().clone();
    let label = if doc.library.templates.contains_key(&name) {
        t("design.save_new_revision")
    } else {
        t("design.save_selection_as_set")
    };
    if ui.add_enabled(!name.is_empty() && !s.engine.selection().is_empty(), egui::Button::new(label)).clicked() {
        let _ = s.run("assembly.save", json!({"name":name,"ids":s.engine.selection()}));
    }
    if ui.add_enabled(!name.is_empty(), egui::Button::new(t("design.import_set_under_this_name"))).clicked() {
        s.ui.file_request = Some(FileRequest::ImportSet(name));
    }
}
pub fn selection(ui: &mut Ui, s: &mut Studio) {
    let ids = s.engine.selection().to_vec();
    let doc = s.engine.doc().clone();
    let Some(&id) = ids.first() else {
        ui.weak(t("design.select_an_object_in_the_plan"));
        return;
    };
    ui.strong(t("design.material_source"));
    ui.horizontal_wrapped(|ui| {
        for (key, label) in [("rental", t("design.rental")), ("venue", t("design.venue")), ("owned", t("design.owned"))]
        {
            let active =
                ids.iter().all(|i| doc.objects.get(i).and_then(|o| o.attrs.get("source")).is_some_and(|v| v == key));
            if ui.selectable_label(active, label).clicked() {
                let _ = s.run("object.set_attrs", json!({"ids":ids,"attrs":{"source":key}}));
            }
        }
    });
    if ids.len() != 1 {
        return;
    }
    let Some(o) = doc.objects.get(&id) else { return };
    if matches!(o.kind, ObjectKind::Model { .. }) && stagecraft_core::array::spec(o).is_none() {
        let current = props::spec(o).map(|(p, _)| p);
        ui.menu_button(t("design.replace_with"), |ui| {
            for model in
                doc.objects.values().filter(|o| matches!(&o.kind,ObjectKind::Model{parts,..} if !parts.is_empty()))
            {
                if ui.button(format!("{} · {}", model.name, &model.id.to_string()[..6])).clicked() {
                    s.ui.library.designs.replace =
                        vec![json!({"command":"prop.replace","args":{"id":id,"model_id":model.id}})];
                    ui.close();
                }
            }
            for p in props::CATALOG
                .iter()
                .filter(|p| current.is_none_or(|current| p.category == current.category && p.key != current.key))
            {
                if ui.button(p.name).clicked() {
                    s.ui.library.designs.replace =
                        vec![json!({"command":"prop.replace","args":{"id":id,"preset":p.key}})];
                    ui.close();
                }
            }
        });
    }
    if let Some((_, mut size)) = props::spec(o) {
        for (value, label) in size.iter_mut().zip([t("design.width"), t("design.depth"), t("design.height")]) {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.add(egui::DragValue::new(value).range(1.0..=100000.).suffix(" mm"));
            });
        }
        if props::spec(o).unwrap().1 != size {
            let _ = s.run("prop.update", json!({"id":id,"size":size}));
        }
    }
    if matches!(&o.kind,ObjectKind::Model{parts,..} if !parts.is_empty())
        && o.parent.is_some()
        && ui.button(t("design.save_current_socket")).clicked()
    {
        let _ = s.run("mount.socket", json!({"id":id}));
    }
    for instance in &doc.library.instances {
        if instance.ids.contains(&id)
            && doc.library.templates.get(&instance.name).is_some_and(|v| v.revision > instance.revision)
        {
            if ui.button(t("design.preview_set_update")).clicked() {
                s.ui.library.designs.preview = s.run("assembly.preview", json!({"id":id})).ok().map(|v| (id, v));
            }
            if let Some((key, v)) = &s.ui.library.designs.preview
                && *key == id
            {
                ui.label(format!("{} · v{} → v{}", instance.name, v["from"], v["to"]));
                for change in v["changes"].as_array().into_iter().flatten() {
                    if let Ok(updated) = serde_json::from_value::<stagecraft_core::Object>(change.clone()) {
                        ui.strong(&updated.name);
                        if let Some((_, [w, d, h])) = props::spec(&updated) {
                            ui.label(format!("{w} × {d} × {h} mm"));
                        }
                        if let Some(old) = doc.objects.get(&updated.id) {
                            let before = json!(old);
                            for (key, value) in change.as_object().unwrap() {
                                if &before[key] != value {
                                    ui.weak(key);
                                }
                            }
                        }
                    }
                }
                if ui.button(t("design.apply_update")).clicked() {
                    let _ = s.run("assembly.update", json!({"id":id}));
                    s.ui.library.designs.preview = None;
                }
            }
        }
    }
    ui.collapsing(t("design.row_along_x"), |ui| {
        let row = doc.library.rows.iter().find(|r| r.ids.contains(&id));
        if let Some([dx, dy]) = row.and_then(|r| r.offset_mm(&doc, id)).filter(|[x, y]| x.hypot(*y) > 0.1) {
            ui.label(format!("{} · Δx {dx:.1} mm · Δy {dy:.1} mm", t("design.offset")));
            if ui.button(t("design.realign")).clicked() {
                let _ = s.run("object.move", json!({"ids":[id],"delta":[-dx,-dy,0]}));
            }
        }
        let state = &mut s.ui.library.designs;
        if state.row.is_none_or(|r| r.0 != id) {
            state.row = Some((
                id,
                row.map_or(3, |r| r.ids.len() as u32),
                row.map_or(1500., |r| r.spacing_mm),
                row.map_or(0., |r| r.angle_deg),
            ));
        }
        let (_, count, spacing, angle) = state.row.as_mut().unwrap();
        ui.label(t("design.count_and_spacing"));
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(count).range(1..=1000));
            ui.add(egui::DragValue::new(spacing).range(1.0..=100000.).suffix(" mm"));
        });
        ui.horizontal(|ui| {
            ui.label(t("design.direction"));
            ui.add(egui::DragValue::new(&mut *angle).range(-360.0..=360.0).suffix("°"));
        });
        let mut args = json!({"id":id,"count":count,"spacing_mm":spacing,"angle_deg":angle});
        if let Some(row) = row
            && row.ids.len() > (*count as usize)
        {
            let n = *count as usize;
            ui.label(t("design.select_members_to_remove"));
            let mut remove = Vec::new();
            for (i, key) in row.ids.iter().enumerate() {
                let check = ui.make_persistent_id((id, key, n, row.ids.len()));
                let mut checked = ui.data(|d| d.get_temp::<bool>(check)).unwrap_or(i >= n);
                if ui
                    .checkbox(
                        &mut checked,
                        format!("{} · {}", i + 1, doc.objects.get(key).map_or("?", |o| o.name.as_str())),
                    )
                    .changed()
                {
                    ui.data_mut(|d| d.insert_temp(check, checked));
                }
                if checked {
                    remove.push(key);
                }
            }
            if remove.len() != row.ids.len() - n {
                return;
            }
            args["remove"] = json!(remove);
        }
        if ui.button(t("design.apply_row")).clicked() {
            let _ = s.run(if row.is_some() { "row.resize" } else { "row.create" }, args);
        }
    });
}

/// Cache the projected catalog mesh once for each preset. Depth-sort triangles
/// for a small orthographic thumbnail without opening a second GPU viewport.
fn thumbnail(ui: &Ui, rect: egui::Rect, key: egui::Id, green: bool, build: impl FnOnce() -> stagecraft_geom::Mesh) {
    use glam::Vec3;
    if !ui.is_rect_visible(rect) {
        return;
    }
    let mut mesh = ui.data_mut(|d| {
        d.get_temp_mut_or_insert_with(key, || {
            let source = build();
            let eye = Vec3::new(0.55, -1., 0.42).normalize();
            let right = Vec3::Z.cross(eye).normalize();
            let up = eye.cross(right);
            let mut bounds = egui::Rect::NOTHING;
            let points: Vec<_> = source
                .positions
                .iter()
                .map(|pos| {
                    let v = Vec3::from(*pos);
                    let point = egui::pos2(v.dot(right), -v.dot(up));
                    bounds.extend_with(point);
                    (point, v.dot(eye))
                })
                .collect();
            let k = 40. / bounds.width().max(bounds.height()).max(0.01);
            let mut out = egui::Mesh::default();
            for ((pt, _), n) in points.iter().zip(&source.normals) {
                let light = Vec3::from(*n).dot(Vec3::new(-0.3, -0.5, 0.8)).max(0.);
                let shade = (78. + 135. * light) as u8;
                let color = if green {
                    egui::Color32::from_rgb(shade / 2, shade, shade / 2)
                } else {
                    egui::Color32::from_rgb(shade, shade + 7, shade + 16)
                };
                out.vertices.push(egui::epaint::Vertex {
                    pos: ((*pt - bounds.center()) * k).to_pos2(),
                    uv: egui::epaint::WHITE_UV,
                    color,
                });
            }
            let mut faces = source.indices.as_chunks::<3>().0.to_vec();
            let depth = |f: &[u32; 3]| f.iter().map(|i| points[*i as usize].1).sum::<f32>();
            faces.sort_by(|a, b| depth(a).total_cmp(&depth(b)));
            for face in faces {
                out.add_triangle(face[0], face[1], face[2]);
            }
            out
        })
        .clone()
    });
    mesh.translate(rect.center().to_vec2());
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn is_replacement(step: &Value) -> bool {
    let args = &step["args"];
    step["command"] == "prop.replace"
        || (step["command"] == "fixture.update" && (args.get("gdtf").is_some() || args.get("mode").is_some()))
}
pub fn ask_scope(s: &Studio, steps: &[Value]) -> bool {
    let groups = &s.engine.doc().variants.groups;
    !groups.is_empty()
        && steps.iter().any(|step| {
            is_replacement(step)
                && serde_json::from_value::<Id>(step["args"]["id"].clone())
                    .is_ok_and(|id| groups.values().any(|g| g.members.contains(&id)))
        })
}
