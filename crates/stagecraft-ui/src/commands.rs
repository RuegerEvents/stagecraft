//! The GUI's own registry: `ui.*` commands for tool, camera, theme, panels and
//! screenshots. They change UI state only, never the document, and are not undoable.
//! In GUI mode the control server lists, describes and runs them next to the core
//! registry (see [`UiExtension`]).

use std::path::PathBuf;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use stagecraft_core::model::{P2, P3};
use stagecraft_core::{CmdError, CmdResult, Engine};
use stagecraft_geom::section::Plane;

use crate::state::{PanelKind, PendingShot, ThemePref, Tool, UiState, View};
use crate::view3d::{self, Camera3d, Projection, Section, StdView};

/// What a `ui.*` command function gets.
pub struct UiCtx<'a> {
    pub engine: &'a mut Engine,
    pub ui: &'a mut UiState,
}

type RunFn = Box<dyn Fn(&mut UiCtx, Value) -> CmdResult + Send + Sync>;

pub struct UiEntry {
    pub name: &'static str,
    pub summary: &'static str,
    schema: fn() -> Value,
    run: RunFn,
}

impl UiEntry {
    pub fn schema(&self) -> Value {
        (self.schema)()
    }
    pub fn run(&self, ctx: &mut UiCtx, args: Value) -> CmdResult {
        (self.run)(ctx, args)
    }
}

#[derive(Default)]
pub struct UiRegistry {
    entries: Vec<UiEntry>,
}

fn schema_of<A: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(A)).expect("schema serialises")
}

impl UiRegistry {
    fn add<A>(&mut self, name: &'static str, summary: &'static str, f: fn(&mut UiCtx, A) -> CmdResult)
    where
        A: DeserializeOwned + JsonSchema + 'static,
    {
        assert!(self.get(name).is_none(), "ui command `{name}` registered twice");
        let schema = std::sync::OnceLock::new();
        let run: RunFn = Box::new(move |ctx, args| {
            let args = if args.is_null() { Value::Object(Default::default()) } else { args };
            stagecraft_core::command::check_fields(name, schema.get_or_init(schema_of::<A>), &args)?;
            let a: A = serde_json::from_value(args).map_err(|e| CmdError::invalid_args(format!("{name}: {e}")))?;
            f(ctx, a)
        });
        self.entries.push(UiEntry { name, summary, schema: schema_of::<A>, run });
    }

    pub fn get(&self, name: &str) -> Option<&UiEntry> {
        self.entries.iter().find(|e| e.name == name)
    }

    pub fn entries(&self) -> &[UiEntry] {
        &self.entries
    }
}

pub fn ui_registry() -> &'static UiRegistry {
    static REG: OnceLock<UiRegistry> = OnceLock::new();
    REG.get_or_init(|| {
        let mut r = UiRegistry::default();
        register(&mut r);
        r
    })
}

/// Kind reported for `ui.*` commands in `commands`/`describe`.
pub const UI_KIND: &str = "ui";

#[derive(Deserialize, JsonSchema)]
struct OpenFixture {
    /// UUID of a fixture in the open project. Defaults to the single selection.
    id: Option<stagecraft_core::Id>,
    /// Alternative to id. Open an embedded type from the library by its key.
    key: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct FixtureTool {
    /// Linked editor command, e.g. fixture_tree, fixture_edit, project_compare or project_apply.
    name: String,
    /// Command arguments. Use original (boolean) for project_compare and revision (integer) for project_apply.
    #[serde(default)]
    arguments: Value,
}
fn register(r: &mut UiRegistry) {
    r.add(
        "ui.fixturecraft_open",
        "Edit the embedded GDTF for the selected fixture or a library key in FixtureCraft.",
        |c, a: OpenFixture| crate::fixturecraft::open(c, a.id, a.key),
    );
    r.add(
        "ui.fixturecraft_tool",
        "Send an editor command to the linked window. Read its reply with ui.fixturecraft_status.",
        |c, a: FixtureTool| crate::fixturecraft::tool(c, a.name, a.arguments),
    );
    r.add(
        "ui.fixturecraft_status",
        "Get draft revision, affected fixture count, validation and last editor reply.",
        |c, _: NoArgs| {
            crate::fixturecraft::poll(c.engine, c.ui);
            Ok(crate::fixturecraft::status(c.ui))
        },
    );
    r.add(
        "ui.fixturecraft_stop",
        "Disconnect the editor, restoring the project version in BeamCraft.",
        |c, _: NoArgs| {
            crate::fixturecraft::stop(c.ui);
            Ok(json!({"linked":false}))
        },
    );
    r.add(
        "ui.beamcraft_open",
        "Launch BeamCraft with the current scene and follow edits. Reuse the linked window.",
        |c, _: NoArgs| crate::beamcraft::send(c, true),
    );
    r.add("ui.beamcraft_sync", "Resend the current scene to the linked BeamCraft window.", |c, _: NoArgs| {
        crate::beamcraft::send(c, false)
    });
    r.add("ui.beamcraft_stop", "Disconnect BeamCraft, leaving the last rig open.", |c, _: NoArgs| {
        c.ui.beamcraft = None;
        c.ui.info(crate::i18n::t("beamcraft.stopped"));
        Ok(json!({"linked":false}))
    });
    r.add(
        "ui.beamcraft_status",
        "Get the last acknowledged BeamCraft scene and pending update status.",
        |c, _: NoArgs| {
            crate::beamcraft::poll(c.ui);
            Ok(crate::beamcraft::status(c.ui))
        },
    );
    r.add("ui.state", "Tool, view, camera, theme, panels, hidden tags, selection and status", state);
    r.add(
        "ui.set_tool",
        "Pick the active tool (select, move, rotate, floor, wall, dimension, calibrate, truss, fixture, …)",
        set_tool,
    );
    r.add("ui.set_view", "Show the plan, the 3D view, both side by side (split), or the sheets", set_view);
    r.add(
        "ui.sheet",
        "Sheets mode: show a sheet (id, number or name), select a viewport, open its editor, fit the paper",
        sheet,
    );
    r.add(
        "ui.set_label_template",
        "Draw fixture labels in the plan with a label template (or FIDs only with null)",
        set_label_template,
    );
    r.add("ui.zoom", "Zoom the plan by a factor or to a scale", zoom);
    r.add("ui.pan", "Move the plan view by an offset or centre it on a point", pan);
    r.add("ui.zoom_to_fit", "Fit the drawing (or the selection) into the views shown", zoom_to_fit);
    r.add(
        "ui.camera",
        "3D camera: standard view (top, front, side, iso …), eye/target, projection, orbit, fit",
        camera,
    );
    r.add(
        "ui.section",
        "3D section: a clip plane (axis or free) or a section box, with filled cut faces; or off",
        section,
    );
    r.add("ui.set_theme", "Light, dark, or follow the system", set_theme);
    r.add(
        "ui.toggle_panel",
        "Show or hide a panel (layers, tags, sheets, library, share, inspector, table); it comes back where it was",
        toggle_panel,
    );
    r.add(
        "ui.layout",
        "The panel layout (docks, tab groups, floating windows) as JSON, or apply craft-ui docking actions to it",
        layout,
    );
    r.add("ui.float_panel", "Float a panel in its own window inside the app window, at a rect in points", float_panel);
    r.add("ui.reset_layout", "Put every panel back where a new user has it", reset_layout);
    r.add(
        "ui.tool_columns",
        "Tool palette buttons per row: auto (as many as fit), two or one; two and one also narrow the docked palette to fit",
        tool_columns,
    );
    r.add(
        "ui.share_search",
        "Search GDTF Share in the library panel (loads the cached list off the UI thread; returns hits once loaded)",
        share_search,
    );
    r.add(
        "ui.share_add",
        "Download a GDTF Share revision (rid) and import it into the document, in the background",
        share_add,
    );
    r.add("ui.set_tag_visible", "Show or hide objects carrying a tag in the views", set_tag_visible);
    r.add("ui.set_active_layer", "Layer that new objects go on", set_active_layer);
    r.add("ui.array_editor", "Open the selected array editor or close it", array_editor);
    r.add("ui.loads", "Show or hide mass labels and attachment stations on the plan", loads);
    r.add("ui.set_snap", "Turn snaps on or off and set the grid", set_snap);
    r.add(
        "ui.set_tool_options",
        "Options for new objects: fixture type, truss, wall, floor, batten, curtain, proscenium, wings, platform, support, hoist, ceiling, beam, stair, railing",
        set_options,
    );
    r.add(
        "ui.sketch_pick",
        "Pick sketch points and lines in the plan (as clicking them does), for the inspector's constraint buttons",
        sketch_pick,
    );
    r.add(
        "ui.sketch",
        "Sketch overlay in the plan: show lines/points, FreeCAD colours (green = fully constrained, red = conflicting), dimensions",
        sketch,
    );
    r.add(
        "ui.dimension",
        "Select a dimension in the plan (id, UUID or name) and optionally open its value editor; null clears",
        dimension,
    );
    r.add("ui.palette", "Open or close the command palette", palette);
    r.add(
        "ui.file_dialog",
        "Show a file dialog: open, save_as, export_pdf, import_gdtf, import_mvr, export_mvr, import_model, import_underlay, export_svg",
        file_dialog,
    );
    r.add(
        "ui.tutorial",
        "The guided tour \"Build a basic stage\": start (opens the Tutorial panel), next, back, stop; returns the step",
        tutorial,
    );
    r.add(
        "ui.project_settings",
        "Open or close the Project Settings window (units, sheet text, title block fields); no `open` toggles",
        project_settings,
    );
    r.add(
        "ui.app_settings",
        "Open or close the Settings window (the app's preferences); no `open` toggles",
        app_settings,
    );
    r.add("ui.shortcuts", "Open or close the Keyboard Shortcuts window; no `open` toggles", shortcuts);
    r.add(
        "ui.open_files",
        "Open or import files as a drop on the window does: .stagecraft opens (asking about unsaved changes), .mvr, .gdtf, 3D models and drawings are imported",
        open_files,
    );
    r.add("ui.recent_files", "The recent files of File > Open Recent, newest first", recent_files);
    r.add("ui.clear_recent", "Empty File > Open Recent (and the system's recent documents)", clear_recent);
    r.add("ui.screenshot", "Write a PNG of the window to `path` (answered after the next frame)", screenshot);
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

fn state(c: &mut UiCtx, _: NoArgs) -> CmdResult {
    let ui = &*c.ui;
    let cam = &ui.camera;
    Ok(json!({
        "beamcraft": crate::beamcraft::status(ui),
        "fixturecraft":crate::fixturecraft::status(ui),
        "tool": ui.tool,
        "view": ui.view,
        "camera": { "center": cam.center, "scale": cam.scale,
                    "visible": [cam.to_world(cam.rect.left_bottom()), cam.to_world(cam.rect.right_top())] },
        "camera3d": camera3d_json(&ui.view3d.camera),
        "section": ui.view3d.section,
        "section_hatch": ui.view3d.hatch,
        "theme": ui.theme,
        "tool_columns": ui.tool_columns,
        "panels": crate::dock::PANELS.iter().map(|p| (p, ui.layout.layout().contains(p))).collect::<std::collections::BTreeMap<_, _>>(),
        "hidden_tags": ui.hidden_tags,
        "active_layer": ui.active_layer,
        "loads":ui.loads,
        "snap": ui.snap,
        "tool_options": ui.options,
        "drawing": ui.gesture.points,
        "typed": ui.gesture.dim,
        "palette_open": ui.palette.open,
        "selection": c.engine.selection(),
        "status": ui.status.as_ref().map(|s| &s.0),
        "sheet": crate::sheets::current(c.engine.doc(), &ui.sheets),
        "sheet_viewport": ui.sheets.viewport,
        "viewport_editor": ui.sheets.editor,
        "plan_labels": ui.plan_labels,
        "tutorial": tutorial_json(ui),
        "tutorial_offer": ui.tutorial_offer,
        "project_settings": ui.project_settings,
        "app_settings": ui.app_settings,
        "shortcuts": ui.shortcuts_window,
        "sketch": { "show": ui.sketch.show, "colours": ui.sketch.colours, "dimensions": ui.sketch.dimensions,
                    "selected_dimension": ui.sketch.selected.map(crate::sketch_ui::dim_args),
                    "picked_layer": ui.sketch.picked_layer,
                    "picked": ui.sketch.picked.iter().map(|i| i.item_ref()).collect::<Vec<_>>(),
                    "editing": ui.sketch.editing.as_ref().map(|e| json!({ "dimension": crate::sketch_ui::dim_args(e.source), "text": e.text })) },
    }))
}

#[derive(Deserialize, JsonSchema)]
struct TutorialArgs {
    /// start, next (skips an unfinished step), back or stop. Omitted: only report.
    action: Option<crate::tutorial::Action>,
}

fn tutorial_json(ui: &UiState) -> Value {
    let tut = &ui.tutorial;
    let step = tut.current();
    json!({
        "active": tut.active,
        "step": tut.step + 1,
        "of": crate::tutorial::STEPS.len(),
        "id": step.map(|s| s.id),
        "title": step.map(|s| crate::i18n::t(&format!("tutorial.{}.title", s.id)).to_owned()),
        "finished": tut.finished(),
    })
}

#[derive(Deserialize, JsonSchema)]
struct ProjectSettingsArgs {
    /// true opens, false closes; omitted toggles.
    open: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct ArrayEditorArgs {
    /// Optional array object ID. Defaults to the single selected array.
    id: Option<stagecraft_core::Id>,
    /// Default true.
    open: Option<bool>,
}
fn array_editor(c: &mut UiCtx, a: ArrayEditorArgs) -> CmdResult {
    let id = if a.open == Some(false) {
        None
    } else {
        let id =
            a.id.or_else(|| match c.engine.selection() {
                [id] => Some(*id),
                _ => None,
            })
            .filter(|id| c.engine.doc().objects.get(id).and_then(stagecraft_core::array::spec).is_some())
            .ok_or_else(|| CmdError::invalid_args("select a single line array"))?;
        Some(id)
    };
    c.ui.library.designs.array_editor = id;
    Ok(json!({"id":id,"open":id.is_some()}))
}

fn project_settings(c: &mut UiCtx, a: ProjectSettingsArgs) -> CmdResult {
    c.ui.project_settings = a.open.unwrap_or(!c.ui.project_settings);
    Ok(json!({ "open": c.ui.project_settings }))
}

fn app_settings(c: &mut UiCtx, a: ProjectSettingsArgs) -> CmdResult {
    c.ui.app_settings = a.open.unwrap_or(!c.ui.app_settings);
    Ok(json!({ "open": c.ui.app_settings }))
}

fn shortcuts(c: &mut UiCtx, a: ProjectSettingsArgs) -> CmdResult {
    c.ui.shortcuts_window = a.open.unwrap_or(!c.ui.shortcuts_window);
    Ok(json!({ "open": c.ui.shortcuts_window }))
}

#[derive(Deserialize, JsonSchema)]
struct OpenFilesArgs {
    /// Files to open or import, handled on the next frame.
    paths: Vec<PathBuf>,
}

fn open_files(c: &mut UiCtx, a: OpenFilesArgs) -> CmdResult {
    if a.paths.is_empty() {
        return Err(CmdError::invalid_args("ui.open_files: no `paths`"));
    }
    if let Some(missing) = a.paths.iter().find(|p| !p.exists()) {
        let missing = missing.clone();
        c.ui.recent_files.retain(|p| p != &missing);
        return Err(CmdError::io(format!("{} does not exist", missing.display())));
    }
    let n = a.paths.len();
    c.ui.open_queue.extend(a.paths);
    Ok(json!({ "queued": n }))
}

fn recent_files(c: &mut UiCtx, _: NoArgs) -> CmdResult {
    Ok(json!({ "files": c.ui.recent_files }))
}

fn clear_recent(c: &mut UiCtx, _: NoArgs) -> CmdResult {
    c.ui.recent_files.clear();
    crate::macos::clear_recent();
    Ok(json!({}))
}

fn tutorial(c: &mut UiCtx, a: TutorialArgs) -> CmdResult {
    if let Some(action) = a.action {
        crate::tutorial::act(c.ui, action);
    }
    Ok(tutorial_json(c.ui))
}

#[derive(Deserialize, JsonSchema)]
struct SketchPickArgs {
    /// Layer id or name. Default: the first layer.
    layer: Option<String>,
    /// Sketch point ids.
    #[serde(default)]
    points: Vec<u32>,
    /// Sketch edge (line) ids.
    #[serde(default)]
    edges: Vec<u32>,
    /// Add to the current picks instead of replacing them.
    #[serde(default)]
    add: bool,
}

fn sketch_pick(c: &mut UiCtx, a: SketchPickArgs) -> CmdResult {
    use crate::sketch_ui::SketchItem;
    use stagecraft_core::sketch::{EdgeId, PointId};
    let doc = c.engine.doc();
    let layer = match a.layer.as_deref() {
        Some(r) => doc.layers.values().find(|l| l.name == r || l.id.to_string() == r).map(|l| l.id),
        None => doc.layers_sorted().first().map(|l| l.id),
    }
    .ok_or_else(|| CmdError::not_found("layer", a.layer.as_deref().unwrap_or("")))?;
    let sk = doc.sketches.get(&layer).ok_or_else(|| CmdError::invalid("the layer has no sketch"))?;
    let mut items = Vec::new();
    for p in a.points {
        sk.point(PointId(p)).ok_or_else(|| CmdError::not_found("sketch point", p))?;
        items.push(SketchItem::Point(PointId(p)));
    }
    for e in a.edges {
        sk.edge(EdgeId(e)).ok_or_else(|| CmdError::not_found("sketch edge", e))?;
        items.push(SketchItem::Edge(EdgeId(e)));
    }
    let v = &mut c.ui.sketch;
    if !a.add || v.picked_layer != Some(layer) {
        v.picked.clear();
    }
    v.picked_layer = Some(layer);
    for i in items {
        if !v.picked.contains(&i) {
            v.picked.push(i);
        }
    }
    v.selected = None;
    if !v.picked.is_empty() {
        c.engine.execute("selection.clear", Value::Null)?;
    }
    Ok(json!({ "layer": layer, "picked": v.picked.iter().map(|i| i.item_ref()).collect::<Vec<_>>() }))
}

#[derive(Deserialize, JsonSchema)]
struct LoadArgs {
    /// Whether to show load labels on the plan.
    visible: bool,
}
fn loads(c: &mut UiCtx, a: LoadArgs) -> CmdResult {
    c.ui.loads = a.visible;
    Ok(json!({"visible":a.visible}))
}

#[derive(Deserialize, JsonSchema)]
struct SketchViewArgs {
    /// Draw sketch lines, points and dimensions over the plan.
    show: Option<bool>,
    /// Colour by constraint state: fully constrained green, conflicting red.
    colours: Option<bool>,
    /// Draw dimensions (sketch and reference).
    dimensions: Option<bool>,
}

fn sketch(c: &mut UiCtx, a: SketchViewArgs) -> CmdResult {
    let v = &mut c.ui.sketch;
    if let Some(b) = a.show {
        v.show = b;
    }
    if let Some(b) = a.colours {
        v.colours = b;
    }
    if let Some(b) = a.dimensions {
        v.dimensions = b;
    }
    Ok(json!({ "show": v.show, "colours": v.colours, "dimensions": v.dimensions }))
}

#[derive(Deserialize, JsonSchema)]
struct DimensionArgs {
    /// Sketch dimension id (number), reference dimension UUID, or a dimension's name;
    /// null clears the selection.
    id: Option<Value>,
    /// Layer id or name, for sketch dimension ids that exist on several layers.
    layer: Option<String>,
    /// Open the value editor (driving dimensions), as a double-click does.
    #[serde(default)]
    edit: bool,
    /// Add it to the selected dimensions (as Shift-click does) instead of selecting it alone.
    #[serde(default)]
    add: bool,
}

fn dimension(c: &mut UiCtx, a: DimensionArgs) -> CmdResult {
    use stagecraft_geom::dims::DimSource;
    let Some(id) = a.id.filter(|v| !v.is_null()) else {
        c.ui.sketch.selected = None;
        c.ui.sketch.also.clear();
        c.ui.sketch.editing = None;
        return Ok(json!({}));
    };
    let doc = c.engine.doc();
    let only = match &a.layer {
        Some(l) => Some(
            doc.layers
                .values()
                .find(|x| x.name == *l || x.id.to_string() == *l)
                .map(|x| x.id)
                .ok_or_else(|| CmdError::not_found("layer", l))?,
        ),
        None => None,
    };
    let mut found: Vec<DimSource> = Vec::new();
    for (layer, s) in doc.sketches.iter().filter(|(l, _)| only.is_none_or(|o| o == **l)) {
        for d in &s.dimensions {
            let hit = match &id {
                Value::Number(n) => n.as_u64() == Some(d.id.0 as u64),
                Value::String(t) => d.name.as_deref() == Some(t.as_str()),
                _ => false,
            };
            if hit {
                found.push(DimSource::Sketch { layer: *layer, id: d.id });
            }
        }
    }
    if let Value::String(t) = &id {
        for d in doc.dimensions.values() {
            if d.id.to_string() == *t || d.name.as_deref() == Some(t.as_str()) {
                found.push(DimSource::Reference(d.id));
            }
        }
    }
    let src = match found.as_slice() {
        [one] => *one,
        [] => return Err(CmdError::not_found("dimension", &id)),
        _ => return Err(CmdError::invalid("several dimensions match; pass layer")),
    };
    if a.add && c.ui.sketch.selected.is_some_and(|x| x != src) {
        if !c.ui.sketch.also.contains(&src) {
            c.ui.sketch.also.push(src);
        }
        return Ok(json!({ "selected": 1 + c.ui.sketch.also.len() }));
    }
    c.ui.sketch.selected = Some(src);
    c.ui.sketch.also.clear();
    if a.edit {
        let DimSource::Sketch { layer, id } = src else {
            return Err(CmdError::invalid("reference dimensions have no value to edit"));
        };
        let d = c.engine.doc().sketches[&layer].dimension(id).cloned().expect("found");
        if !d.driving {
            return Err(CmdError::invalid("reference dimensions have no value to edit; make it driving first"));
        }
        let u = stagecraft_core::units::Units::of(&c.engine.doc().meta);
        let text = if d.measure.is_angle() { format!("{:.1}", d.value) } else { u.field(d.value) };
        c.ui.sketch.editing = Some(crate::sketch_ui::DimEdit { source: src, text, focus: true });
    }
    Ok(json!({ "selected": crate::sketch_ui::dim_args(src) }))
}

#[derive(Deserialize, JsonSchema)]
struct ToolArgs {
    tool: Tool,
}

fn set_tool(c: &mut UiCtx, a: ToolArgs) -> CmdResult {
    c.ui.set_tool(a.tool);
    Ok(json!({ "tool": a.tool }))
}

#[derive(Deserialize, JsonSchema)]
struct ViewArgs {
    view: View,
}

fn set_view(c: &mut UiCtx, a: ViewArgs) -> CmdResult {
    c.ui.view = a.view;
    if a.view != View::Sheets {
        c.ui.model_view = a.view;
    }
    Ok(json!({ "view": a.view }))
}

#[derive(Deserialize, JsonSchema)]
struct SheetArgs {
    /// Sheet id, number or name. Default: the one shown (or the first).
    sheet: Option<String>,
    /// Select this viewport (on the sheet); `null` clears the selection.
    #[serde(default, deserialize_with = "some")]
    viewport: Option<Option<stagecraft_core::Id>>,
    /// Open (true) or close the viewport editor for the selected viewport.
    editor: Option<bool>,
    /// Fit the paper into the window. Default true when the sheet changes.
    fit: Option<bool>,
}

/// Tells a missing field from an explicit `null`.
fn some<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn sheet(c: &mut UiCtx, a: SheetArgs) -> CmdResult {
    let doc = c.engine.doc();
    let before = crate::sheets::current(doc, &c.ui.sheets);
    if let Some(r) = &a.sheet {
        let id = if let Ok(id) = r.parse::<stagecraft_core::Id>()
            && doc.sheets.contains_key(&id)
        {
            id
        } else {
            doc.sheets
                .values()
                .find(|s| &s.number == r || &s.name == r)
                .map(|s| s.id)
                .ok_or_else(|| CmdError::not_found("sheet", r))?
        };
        c.ui.sheets.current = Some(id);
    }
    let cur =
        crate::sheets::current(doc, &c.ui.sheets).ok_or_else(|| CmdError::invalid("the document has no sheets"))?;
    if before != Some(cur) {
        c.ui.sheets.viewport = None;
        c.ui.sheets.fit_pending = true;
    }
    if let Some(v) = a.viewport {
        if let Some(v) = v
            && doc.sheets[&cur].viewport(v).is_none()
        {
            return Err(CmdError::not_found("viewport on this sheet", v));
        }
        c.ui.sheets.viewport = v;
    }
    if let Some(e) = a.editor {
        c.ui.sheets.editor = e && c.ui.sheets.viewport.is_some();
    }
    if let Some(f) = a.fit {
        c.ui.sheets.fit_pending = f;
    }
    c.ui.view = View::Sheets;
    Ok(json!({ "sheet": cur, "viewport": c.ui.sheets.viewport, "editor": c.ui.sheets.editor }))
}

#[derive(Deserialize, JsonSchema)]
struct LabelTemplateArgs {
    /// Template id or name; `null` = plain FIDs.
    template: Option<String>,
}

fn set_label_template(c: &mut UiCtx, a: LabelTemplateArgs) -> CmdResult {
    let doc = c.engine.doc();
    c.ui.plan_labels = match a.template {
        None => None,
        Some(r) => Some(
            doc.label_templates
                .values()
                .find(|t| t.id.to_string() == r || t.name == r)
                .map(|t| t.id)
                .ok_or_else(|| CmdError::not_found("label template", &r))?,
        ),
    };
    Ok(json!({ "template": c.ui.plan_labels }))
}

#[derive(Deserialize, JsonSchema)]
struct ZoomArgs {
    /// Multiply the zoom by this (2 = twice as close). Ignored when `scale` is given.
    factor: Option<f64>,
    /// Screen points per mm, e.g. 0.05 shows 20 m across 1000 points.
    scale: Option<f64>,
}

fn zoom(c: &mut UiCtx, a: ZoomArgs) -> CmdResult {
    let cam = &mut c.ui.camera;
    match (a.scale, a.factor) {
        (Some(s), _) if s > 0.0 => {
            cam.scale = s.clamp(crate::state::MIN_SCALE, crate::state::MAX_SCALE);
        }
        (None, Some(f)) if f > 0.0 => {
            let at = cam.rect.center();
            cam.zoom_at(at, f);
        }
        _ => return Err(CmdError::invalid_args("give a positive `factor` or `scale`")),
    }
    c.ui.fit_pending = false;
    Ok(json!({ "scale": cam.scale }))
}

#[derive(Deserialize, JsonSchema)]
struct PanArgs {
    /// Move the view by this many mm (x right, y upstage).
    by: Option<P2>,
    /// Centre the view on this world point, mm.
    center: Option<P2>,
}

fn pan(c: &mut UiCtx, a: PanArgs) -> CmdResult {
    let cam = &mut c.ui.camera;
    match (a.center, a.by) {
        (Some(p), _) => cam.center = p,
        (None, Some(d)) => cam.center = [cam.center[0] + d[0], cam.center[1] + d[1]],
        _ => return Err(CmdError::invalid_args("give `by` or `center`")),
    }
    c.ui.fit_pending = false;
    Ok(json!({ "center": cam.center }))
}

#[derive(Deserialize, JsonSchema)]
struct FitArgs {
    /// Fit only the selected objects. Default false.
    #[serde(default)]
    selection: bool,
}

fn zoom_to_fit(c: &mut UiCtx, a: FitArgs) -> CmdResult {
    let ids: Vec<_> =
        if a.selection { c.engine.selection().to_vec() } else { crate::canvas::visible_ids(c.engine.doc(), c.ui) };
    let mut out = json!({});
    if c.ui.view == View::Sheets {
        c.ui.sheets.fit_pending = true;
    }
    if c.ui.view.shows_plan() {
        let b = stagecraft_geom::pick::objects_bounds(c.engine.doc(), ids.clone(), &Default::default());
        if a.selection {
            c.ui.camera.fit(b);
        } else {
            crate::sketch_ui::fit(&mut c.ui.camera, c.engine.doc(), b);
        }
        c.ui.fit_pending = false;
        out["center"] = json!(c.ui.camera.center);
        out["scale"] = json!(c.ui.camera.scale);
    }
    if c.ui.view.shows_3d() {
        view3d::sync_scene(c.engine, c.ui);
        c.ui.view3d.fit(a.selection.then_some(ids.as_slice()));
        out["camera3d"] = camera3d_json(&c.ui.view3d.camera);
    }
    Ok(out)
}

pub fn camera3d_json(cam: &Camera3d) -> Value {
    let r = |v: glam::DVec3| v.to_array().map(|x| (x * 1000.0).round() / 1000.0);
    json!({
        "eye": r(cam.eye()),
        "target": r(cam.target),
        "projection": cam.projection,
        "fov": cam.fov,
        "yaw": cam.yaw,
        "pitch": cam.pitch,
        "distance": cam.distance,
    })
}

#[derive(Deserialize, JsonSchema)]
struct CameraArgs {
    /// A standard view: top, front (from the audience), back, side (from stage
    /// right, +x), left, iso (front right, above). Fits the model unless `fit` is false
    /// or `eye`/`target` are given.
    view: Option<StdView>,
    /// Eye position, world mm.
    eye: Option<P3>,
    /// Point looked at and orbited around, world mm.
    target: Option<P3>,
    /// perspective or orthographic.
    projection: Option<Projection>,
    /// Vertical field of view in degrees (perspective), 10–120. Default 40.
    fov: Option<f64>,
    /// Orbit by [yaw, pitch] degrees around the target.
    orbit: Option<[f64; 2]>,
    /// Move closer by this factor (2 = half the distance).
    zoom: Option<f64>,
    /// Fit everything shown after the other changes.
    fit: Option<bool>,
}

fn camera(c: &mut UiCtx, a: CameraArgs) -> CmdResult {
    let placed = a.eye.is_some() || a.target.is_some();
    let cam = &mut c.ui.view3d.camera;
    if let Some(p) = a.projection {
        cam.projection = p;
    }
    if let Some(f) = a.fov {
        if !stagecraft_core::sheet::FOV_RANGE.contains(&f) {
            return Err(CmdError::invalid_args("fov must be 10–120 degrees"));
        }
        cam.fov = f;
    }
    if let Some(v) = a.view {
        let (yaw, pitch) = v.angles();
        cam.set_angles(yaw, pitch);
    }
    if placed {
        let eye = a.eye.map_or(cam.eye(), glam::DVec3::from_array);
        let target = a.target.map_or(cam.target, glam::DVec3::from_array);
        if eye.distance(target) < 1.0 {
            return Err(CmdError::invalid_args("eye and target must be apart"));
        }
        cam.look(eye, target);
    }
    if let Some([dy, dp]) = a.orbit {
        cam.set_angles(cam.yaw + dy, cam.pitch + dp);
    }
    if let Some(z) = a.zoom {
        if z <= 0.0 {
            return Err(CmdError::invalid_args("zoom must be positive"));
        }
        let at = cam.rect.center();
        cam.zoom_at(at, z);
    }
    let fit = a.fit.unwrap_or(a.view.is_some() && !placed);
    // A camera placed by hand stays; a standard view keeps following the model.
    if placed || a.orbit.is_some() || a.zoom.is_some() {
        c.ui.view3d.follow = false;
    } else if a.view.is_some() {
        c.ui.view3d.follow = true;
    }
    if fit {
        view3d::sync_scene(c.engine, c.ui);
        c.ui.view3d.fit(None);
    } else {
        c.ui.view3d.fit_pending = false;
    }
    Ok(camera3d_json(&c.ui.view3d.camera))
}

#[derive(Deserialize, JsonSchema, Default)]
struct SectionBox {
    /// Lower corner, world mm. Default: the model's bounds, a tenth in from each side
    /// in plan, full height.
    min: Option<P3>,
    /// Upper corner, world mm.
    max: Option<P3>,
}

#[derive(Deserialize, JsonSchema)]
struct SectionArgs {
    /// Turn the section off.
    #[serde(default)]
    off: bool,
    /// An axis plane: x hides what is right of `offset` (stage left), y hides what is
    /// downstage of it (look from the audience at the cut), z hides what is above
    /// it. `flip` hides the other side.
    axis: Option<Axis>,
    /// Position of an axis plane along its axis, mm. Default: the model's centre.
    offset: Option<f64>,
    /// Hide the other side of an axis or free plane.
    #[serde(default)]
    flip: bool,
    /// A free plane: a point on it, world mm …
    origin: Option<P3>,
    /// … and its normal, which points to the hidden side.
    normal: Option<P3>,
    /// A section box: everything outside is hidden.
    #[serde(rename = "box")]
    section_box: Option<SectionBox>,
    /// Hatch the cut faces (true) or fill them solid (false). Unchanged when absent.
    hatch: Option<bool>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Axis {
    X,
    Y,
    Z,
}

fn section(c: &mut UiCtx, a: SectionArgs) -> CmdResult {
    if let Some(h) = a.hatch {
        c.ui.view3d.hatch = h;
    }
    view3d::sync_scene(c.engine, c.ui);
    let (lo, hi) = c.ui.view3d.scene.bounds().unwrap_or((glam::DVec3::ZERO, glam::DVec3::splat(1000.0)));
    let centre = (lo + hi) / 2.0;
    let sign = if a.flip { -1.0 } else { 1.0 };
    let new = if a.off {
        Section::Off
    } else if let Some(b) = a.section_box {
        let q = (hi - lo) / 10.0;
        let min = b.min.unwrap_or([lo.x + q.x, lo.y + q.y, lo.z - 1.0]);
        let max = b.max.unwrap_or([hi.x - q.x, hi.y - q.y, hi.z + 1.0]);
        if (0..3).any(|i| min[i] >= max[i]) {
            return Err(CmdError::invalid_args("box: min must be below max on every axis"));
        }
        Section::Box { min, max }
    } else if let Some(axis) = a.axis {
        let (i, n) = match axis {
            Axis::X => (0, [1.0, 0.0, 0.0]),
            Axis::Y => (1, [0.0, -1.0, 0.0]),
            Axis::Z => (2, [0.0, 0.0, 1.0]),
        };
        let mut origin = [0.0; 3];
        origin[i] = a.offset.unwrap_or(centre[i]);
        Section::Plane { plane: Plane::new(origin, n.map(|x| x * sign)) }
    } else if let Some(n) = a.normal {
        if glam::DVec3::from_array(n).length() < 1e-9 {
            return Err(CmdError::invalid_args("normal must not be zero"));
        }
        let origin = a.origin.unwrap_or(centre.to_array());
        Section::Plane { plane: Plane::new(origin, n.map(|x| x * sign)) }
    } else if a.hatch.is_some() {
        c.ui.view3d.section
    } else {
        return Err(CmdError::invalid_args("give `off`, `axis`, `normal` (with `origin`) or `box`"));
    };
    c.ui.view3d.section = new;
    Ok(json!({ "section": new, "hatch": c.ui.view3d.hatch }))
}

#[derive(Deserialize, JsonSchema)]
struct ThemeArgs {
    theme: ThemePref,
}

fn set_theme(c: &mut UiCtx, a: ThemeArgs) -> CmdResult {
    c.ui.theme = a.theme;
    Ok(json!({ "theme": a.theme }))
}

#[derive(Deserialize, JsonSchema)]
struct ToolColumnsArgs {
    /// auto, two or one.
    columns: crate::state::ToolColumns,
}

fn tool_columns(c: &mut UiCtx, a: ToolColumnsArgs) -> CmdResult {
    use crate::state::ToolColumns;
    c.ui.tool_columns = a.columns;
    let width = match a.columns {
        ToolColumns::Auto => crate::dock::LEFT_WIDTH,
        ToolColumns::Two => crate::toolsets::width_for(2),
        ToolColumns::One => crate::toolsets::width_for(1),
    };
    // A floating or closed palette keeps its size.
    let docked = crate::dock::apply(
        &mut c.ui.layout,
        vec![craft_behavior::dock::Action::resize_column(PanelKind::Tools, width)],
    )
    .is_ok();
    Ok(json!({ "columns": a.columns, "width": docked.then_some(width) }))
}

#[derive(Deserialize, JsonSchema)]
struct PanelArgs {
    panel: PanelKind,
    /// Show (true) or hide (false). Default: flip.
    visible: Option<bool>,
}

fn toggle_panel(c: &mut UiCtx, a: PanelArgs) -> CmdResult {
    let ws = &mut c.ui.layout;
    let visible = a.visible.unwrap_or(!ws.layout().contains(&a.panel));
    crate::dock::set_visible(ws, a.panel, visible).map_err(CmdError::invalid_args)?;
    Ok(json!({ "panel": a.panel, "visible": ws.layout().contains(&a.panel) }))
}

#[derive(Deserialize, JsonSchema)]
struct LayoutArgs {
    /// craft-ui docking actions, applied all or none, e.g.
    /// `{"Move": {"panel": "tags", "anchor": "inspector", "placement": {"Tab": {"before": null}}}}`,
    /// `{"Close": {"panel": "table"}}`, `{"Activate": {"panel": "sheets"}}`. Without
    /// actions the layout is only returned.
    #[serde(default)]
    actions: Vec<Value>,
}

fn layout(c: &mut UiCtx, a: LayoutArgs) -> CmdResult {
    let actions = a
        .actions
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<craft_behavior::dock::Action<PanelKind>>, _>>()
        .map_err(|e| CmdError::invalid_args(format!("ui.layout: {e}")))?;
    if !actions.is_empty() {
        crate::dock::apply(&mut c.ui.layout, actions).map_err(CmdError::invalid_args)?;
    }
    serde_json::to_value(&c.ui.layout).map_err(|e| CmdError::io(e.to_string()))
}

#[derive(Deserialize, JsonSchema)]
struct FloatArgs {
    panel: PanelKind,
    /// Left edge in points from the window's left. Default 320.
    #[serde(default = "default_float_x")]
    x: f32,
    /// Top edge in points from the window's top. Default 160.
    #[serde(default = "default_float_y")]
    y: f32,
    /// Width in points. Default 300.
    #[serde(default = "default_float_w")]
    width: f32,
    /// Height in points. Default 360.
    #[serde(default = "default_float_h")]
    height: f32,
}

fn default_float_x() -> f32 {
    320.0
}
fn default_float_y() -> f32 {
    160.0
}
fn default_float_w() -> f32 {
    300.0
}
fn default_float_h() -> f32 {
    360.0
}

fn float_panel(c: &mut UiCtx, a: FloatArgs) -> CmdResult {
    let ws = &mut c.ui.layout;
    if !ws.layout().contains(&a.panel) {
        crate::dock::set_visible(ws, a.panel, true).map_err(CmdError::invalid_args)?;
    }
    let rect = egui::Rect::from_min_size(egui::pos2(a.x, a.y), egui::vec2(a.width, a.height));
    crate::dock::apply(ws, vec![craft_behavior::dock::Action::float(a.panel, rect)]).map_err(CmdError::invalid_args)?;
    Ok(json!({ "panel": a.panel, "rect": [a.x, a.y, a.width, a.height] }))
}

fn reset_layout(c: &mut UiCtx, _: NoArgs) -> CmdResult {
    crate::dock::reset(&mut c.ui.layout);
    // The tutorial's place is above the inspector; it stays open only while it runs.
    if !c.ui.tutorial.active {
        crate::dock::set_visible(&mut c.ui.layout, PanelKind::Tutorial, false).map_err(CmdError::invalid)?;
    }
    Ok(json!({ "reset": true }))
}

#[derive(Deserialize, JsonSchema)]
struct ShareSearchArgs {
    /// Words that must all appear in manufacturer, fixture or revision.
    #[serde(default)]
    query: String,
    /// Fetch a new list from the server instead of the cached one.
    #[serde(default)]
    refresh: bool,
}

fn share_search(c: &mut UiCtx, a: ShareSearchArgs) -> CmdResult {
    let lib = &mut c.ui.library;
    lib.query = a.query;
    crate::dock::bring_forward(&mut c.ui.layout, PanelKind::Share);
    let started = lib.load_list(a.refresh);
    let hits: Vec<Value> = lib
        .hits(40)
        .iter()
        .map(|e| {
            let modes: Vec<Value> = e.modes.iter().map(|m| json!({ "name": m.name, "footprint": m.dmx_footprint })).collect();
            json!({ "rid": e.rid, "manufacturer": e.manufacturer, "fixture": e.fixture, "revision": e.revision, "modes": modes })
        })
        .collect();
    Ok(
        json!({ "loading": started || lib.busy(), "list_loaded": lib.list.is_some(), "hits": hits, "message": lib.message.as_ref().map(|m| &m.0) }),
    )
}

#[derive(Deserialize, JsonSchema)]
struct ShareAddArgs {
    /// GDTF Share revision id from `ui.share_search`.
    rid: u64,
}

fn share_add(c: &mut UiCtx, a: ShareAddArgs) -> CmdResult {
    let lib = &mut c.ui.library;
    let entry = lib
        .list
        .as_ref()
        .and_then(|l| l.iter().find(|e| e.rid == a.rid).cloned())
        .unwrap_or_else(|| stagecraft_gdtf::share::ShareEntry { rid: a.rid, ..Default::default() });
    lib.add(entry);
    Ok(json!({ "started": true, "rid": a.rid }))
}

#[derive(Deserialize, JsonSchema)]
struct TagVisibleArgs {
    /// Tag id or name.
    tag: String,
    visible: bool,
}

fn set_tag_visible(c: &mut UiCtx, a: TagVisibleArgs) -> CmdResult {
    let doc = c.engine.doc();
    let id = doc
        .tags
        .values()
        .find(|t| t.name == a.tag || t.id.to_string() == a.tag)
        .map(|t| t.id)
        .ok_or_else(|| CmdError::not_found("tag", &a.tag))?;
    if a.visible {
        c.ui.hidden_tags.remove(&id);
    } else {
        c.ui.hidden_tags.insert(id);
    }
    Ok(json!({ "hidden_tags": c.ui.hidden_tags }))
}

#[derive(Deserialize, JsonSchema)]
struct LayerArgs {
    /// Layer id or name.
    layer: String,
}

fn set_active_layer(c: &mut UiCtx, a: LayerArgs) -> CmdResult {
    let doc = c.engine.doc();
    let id = doc
        .layers
        .values()
        .find(|l| l.name == a.layer || l.id.to_string() == a.layer)
        .map(|l| l.id)
        .ok_or_else(|| CmdError::not_found("layer", &a.layer))?;
    c.ui.active_layer = Some(id);
    Ok(json!({ "active_layer": id }))
}

#[derive(Deserialize, JsonSchema)]
struct SnapArgs {
    /// Grid spacing in mm; 0 turns grid snapping off.
    grid: Option<f64>,
    endpoints: Option<bool>,
    midpoints: Option<bool>,
    /// Snap onto truss axes.
    truss: Option<bool>,
}

fn set_snap(c: &mut UiCtx, a: SnapArgs) -> CmdResult {
    let s = &mut c.ui.snap;
    if let Some(g) = a.grid {
        s.grid = (g > 0.0).then_some(g);
        if g > 0.0 {
            c.ui.grid_step = g;
        }
    }
    if let Some(v) = a.endpoints {
        s.endpoints = v;
    }
    if let Some(v) = a.midpoints {
        s.midpoints = v;
    }
    if let Some(v) = a.truss {
        s.truss = v;
    }
    Ok(json!(s))
}

#[derive(Deserialize, JsonSchema)]
struct OptionsArgs {
    /// Truss profile for new truss, e.g. F34.
    truss_profile: Option<String>,
    /// Height of new truss above the layer, mm.
    truss_height: Option<f64>,
    /// mm.
    wall_height: Option<f64>,
    /// mm.
    wall_thickness: Option<f64>,
    /// Bottom of new walls above the layer, mm (default 0).
    wall_base: Option<f64>,
    /// Top surface of new floors above the layer, mm (default 0; 1000 = a 1 m stage).
    floor_z: Option<f64>,
    /// Thickness of new floors, mm (default 20), down from the top.
    floor_thickness: Option<f64>,
    /// Trim height of new battens, mm.
    batten_trim: Option<f64>,
    /// mm.
    batten_length: Option<f64>,
    /// Top edge of new curtains that are not hung on a batten, mm.
    curtain_trim: Option<f64>,
    /// mm.
    curtain_height: Option<f64>,
    /// Opening of new prosceniums, mm.
    proscenium_width: Option<f64>,
    /// mm.
    proscenium_height: Option<f64>,
    /// Wings per new wing set.
    wing_count: Option<u32>,
    /// mm between wings.
    wing_spacing: Option<f64>,
    /// Clear width between the legs, mm.
    wing_opening: Option<f64>,
    /// Size preset of new platforms in metres, e.g. `2x1`.
    platform_preset: Option<String>,
    /// Deck top above the base, mm.
    platform_height: Option<f64>,
    /// Platform system from the catalogue; empty = none.
    platform_system: Option<String>,
    /// Support catalogue entry, e.g. `Base plate 600`.
    support_preset: Option<String>,
    /// Hook height of new hoists, mm.
    hoist_height: Option<f64>,
    /// Underside of new ceilings, mm.
    ceiling_height: Option<f64>,
    /// Cross-section of new beams, mm across.
    beam_width: Option<f64>,
    /// Cross-section of new beams, mm up.
    beam_height: Option<f64>,
    /// Height of the axis of new beams above the layer, mm.
    beam_level: Option<f64>,
    /// mm.
    stair_width: Option<f64>,
    /// Floor to floor of new stairs, mm.
    stair_rise: Option<f64>,
    /// mm.
    railing_height: Option<f64>,
    /// Fixture type (library key) the fixture tool places; empty = generic.
    fixture_type: Option<String>,
    /// Mode of new fixtures; empty = the type's first mode.
    fixture_mode: Option<String>,
}

fn set_options(c: &mut UiCtx, a: OptionsArgs) -> CmdResult {
    if let Some(k) = a.fixture_type.as_deref().filter(|k| !k.is_empty())
        && !c.engine.doc().fixture_types.contains_key(k)
    {
        return Err(CmdError::not_found("fixture type", k));
    }
    let o = &mut c.ui.options;
    if let Some(v) = a.fixture_type {
        o.fixture_type = v;
        o.fixture_mode.clear();
    }
    if let Some(v) = a.fixture_mode {
        o.fixture_mode = v;
    }
    if let Some(v) = a.truss_profile {
        o.truss_profile = v;
    }
    if let Some(v) = a.truss_height {
        o.truss_height = v;
    }
    for (slot, v) in [
        (&mut o.wall_height, a.wall_height),
        (&mut o.wall_thickness, a.wall_thickness),
        (&mut o.floor_thickness, a.floor_thickness),
        (&mut o.batten_length, a.batten_length),
        (&mut o.curtain_height, a.curtain_height),
        (&mut o.proscenium_width, a.proscenium_width),
        (&mut o.proscenium_height, a.proscenium_height),
        (&mut o.wing_spacing, a.wing_spacing),
        (&mut o.wing_opening, a.wing_opening),
        (&mut o.platform_height, a.platform_height),
        (&mut o.beam_width, a.beam_width),
        (&mut o.beam_height, a.beam_height),
        (&mut o.stair_width, a.stair_width),
        (&mut o.stair_rise, a.stair_rise),
        (&mut o.railing_height, a.railing_height),
    ] {
        if let Some(v) = v {
            if v <= 0.0 || !v.is_finite() {
                return Err(CmdError::invalid_args("sizes must be positive mm"));
            }
            *slot = v;
        }
    }
    for (slot, v) in [
        (&mut o.batten_trim, a.batten_trim),
        (&mut o.wall_base, a.wall_base),
        (&mut o.floor_z, a.floor_z),
        (&mut o.curtain_trim, a.curtain_trim),
        (&mut o.hoist_height, a.hoist_height),
        (&mut o.ceiling_height, a.ceiling_height),
        (&mut o.beam_level, a.beam_level),
    ] {
        if let Some(v) = v {
            if !v.is_finite() {
                return Err(CmdError::invalid_args("heights must be finite mm"));
            }
            *slot = v;
        }
    }
    if let Some(n) = a.wing_count {
        if !(1..=20).contains(&n) {
            return Err(CmdError::invalid_args("wing_count must be 1–20"));
        }
        o.wing_count = n;
    }
    for (slot, v) in [
        (&mut o.platform_preset, a.platform_preset),
        (&mut o.platform_system, a.platform_system),
        (&mut o.support_preset, a.support_preset),
    ] {
        if let Some(v) = v {
            *slot = v;
        }
    }
    Ok(json!(o))
}

#[derive(Deserialize, JsonSchema)]
struct PaletteArgs {
    /// Default true.
    #[serde(default = "yes")]
    open: bool,
}

fn yes() -> bool {
    true
}

fn palette(c: &mut UiCtx, a: PaletteArgs) -> CmdResult {
    if a.open {
        c.ui.palette.open();
    } else {
        c.ui.palette.close();
    }
    Ok(json!({ "open": a.open }))
}

#[derive(Deserialize, JsonSchema)]
struct FileDialogArgs {
    /// `open`, `save_as`, `export_pdf`, `import_gdtf`, `import_mvr`, `export_mvr`,
    /// `import_model` or `import_underlay`. The dialog shows after this frame; the GUI then runs the
    /// matching command (`mvr.import`, `model.import` …).
    dialog: String,
}

fn file_dialog(c: &mut UiCtx, a: FileDialogArgs) -> CmdResult {
    use crate::state::FileRequest as F;
    let r = match a.dialog.as_str() {
        "open" => F::Open,
        "save_as" => F::SaveAs,
        "export_pdf" => F::ExportPdf,
        "import_gdtf" => F::ImportGdtf,
        "import_mvr" => F::ImportMvr,
        "export_mvr" => F::ExportMvr,
        "import_model" => F::ImportModel,
        "import_underlay" => F::ImportUnderlay,
        "export_svg" => F::ExportSvg,
        d => return Err(CmdError::invalid_args(format!("unknown dialog `{d}`"))),
    };
    c.ui.file_request = Some(r);
    Ok(json!({ "dialog": a.dialog }))
}

#[derive(Deserialize, JsonSchema)]
pub struct ScreenshotArgs {
    /// Where to write the PNG. Parent directories must exist.
    pub path: PathBuf,
}

fn screenshot(c: &mut UiCtx, a: ScreenshotArgs) -> CmdResult {
    check_shot_path(&a.path)?;
    c.ui.shots.push(PendingShot { path: a.path.clone(), reply: None });
    Ok(json!({ "path": a.path, "pending": true }))
}

pub fn check_shot_path(p: &std::path::Path) -> Result<(), CmdError> {
    match p.parent() {
        Some(d) if d.as_os_str().is_empty() || d.is_dir() => Ok(()),
        _ => Err(CmdError::invalid_args(format!("{}: the directory does not exist", p.display()))),
    }
}

/// Lets the control server answer `ui.*` next to the core registry.
pub struct UiExtension<'a> {
    pub ui: &'a mut UiState,
}

impl stagecraft_control::Extension for UiExtension<'_> {
    fn commands(&self) -> Vec<Value> {
        ui_registry()
            .entries()
            .iter()
            .map(|e| json!({ "name": e.name, "kind": UI_KIND, "summary": e.summary }))
            .collect()
    }

    fn describe(&self, name: &str) -> Option<Value> {
        let e = ui_registry().get(name)?;
        Some(json!({ "name": e.name, "kind": UI_KIND, "summary": e.summary, "args": e.schema() }))
    }

    fn execute(&mut self, engine: &mut Engine, name: &str, args: Value) -> Option<Result<Value, CmdError>> {
        let e = ui_registry().get(name)?;
        Some(e.run(&mut UiCtx { engine, ui: self.ui }, args))
    }
}
