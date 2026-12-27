//! Sheets, viewports, title blocks, label templates, object attributes and export.

use std::collections::BTreeMap;
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ensure_exists, resolve_layer, resolve_tag};
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::model::{Document, Id, P2};
use crate::sheet::{
    LabelField, LabelRotation, LabelTemplate, Orientation, Paper, Sheet, Side, TagLines, TitleBlock, TitleItem,
    ViewKind, Viewport, default_label_fields, exporter,
};

pub(super) fn register(r: &mut Registry) {
    r.add("sheet.list", Kind::Query, "Sheets in order with their viewports", list);
    r.add("sheet.get", Kind::Query, "Everything about one sheet", get);
    r.add("sheet.create", Kind::Edit, "Create a drawing sheet (A4–A0 or custom, portrait/landscape)", create);
    r.add("sheet.update", Kind::Edit, "Rename, renumber, resize or reorder a sheet; pick its title block", update);
    r.add("sheet.delete", Kind::Edit, "Delete a sheet and its viewports", delete);
    r.add(
        "sheet.export_pdf",
        Kind::Query,
        "Write sheets as one vector PDF, a page per sheet (all sheets in order by default)",
        export_pdf,
    );
    r.add("sheet.export_svg", Kind::Query, "Write one sheet as SVG", export_svg);
    r.add(
        "viewport.create",
        Kind::Edit,
        "Put a view (plan, elevation, section, rendered 3D, fixture list) on a sheet at a scale",
        vp_create,
    );
    r.add(
        "viewport.update",
        Kind::Edit,
        "Change a viewport: view, scale, crop, position, hidden tags/layers, line weights, label template",
        vp_update,
    );
    r.add("viewport.delete", Kind::Edit, "Remove a viewport from its sheet", vp_delete);
    r.add("label.list", Kind::Query, "Label templates", label_list);
    r.add("label.create", Kind::Edit, "Create a label template (fields, rotation mode)", label_create);
    r.add("label.update", Kind::Edit, "Change a label template's name, rotation mode, fields or gap", label_update);
    r.add("label.delete", Kind::Edit, "Delete a label template; viewports using it show no labels", label_delete);
    r.add(
        "label.move",
        Kind::Edit,
        "Drag a fixture's label in one viewport by hand (offset in paper mm), or reset it",
        label_move,
    );
    r.add(
        "titleblock.list",
        Kind::Query,
        "Title block templates: the built-in compact (default) and generic ones, then the document's",
        tb_list,
    );
    r.add(
        "titleblock.create",
        Kind::Edit,
        "Create a title block template (a copy of the compact one by default)",
        tb_create,
    );
    r.add("titleblock.update", Kind::Edit, "Change a title block template's name, size or items", tb_update);
    r.add("titleblock.delete", Kind::Edit, "Delete a title block template; its sheets use the compact one", tb_delete);
    r.add(
        "object.set_attrs",
        Kind::Edit,
        "Set free attributes (gel, circuit, focus, note …) on objects; an empty value removes one",
        set_attrs,
    );
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

// ---- lookups ----

/// A sheet by id, number or name.
pub(crate) fn resolve_sheet(doc: &Document, r: &str) -> Result<Id, CmdError> {
    if let Ok(id) = r.parse::<Id>()
        && doc.sheets.contains_key(&id)
    {
        return Ok(id);
    }
    doc.sheets
        .values()
        .find(|s| s.number == r)
        .or_else(|| doc.sheets.values().find(|s| s.name == r))
        .map(|s| s.id)
        .ok_or_else(|| CmdError::not_found("sheet", r))
}

fn resolve_label(doc: &Document, r: &str) -> Result<Id, CmdError> {
    if let Ok(id) = r.parse::<Id>()
        && doc.label_templates.contains_key(&id)
    {
        return Ok(id);
    }
    doc.label_templates
        .values()
        .find(|t| t.name == r)
        .map(|t| t.id)
        .ok_or_else(|| CmdError::not_found("label template", r))
}

fn resolve_title_block(doc: &Document, r: &str) -> Result<Id, CmdError> {
    if let Ok(id) = r.parse::<Id>()
        && (doc.title_blocks.contains_key(&id) || TitleBlock::builtin(id).is_some())
    {
        return Ok(id);
    }
    doc.title_blocks.values().find(|t| t.name == r).map(|t| t.id).ok_or_else(|| CmdError::not_found("title block", r))
}

fn viewport_mut(doc: &mut Document, id: Id) -> Result<&mut Viewport, CmdError> {
    doc.viewport_mut(id).ok_or_else(|| CmdError::not_found("viewport", id))
}

fn paper_from(name: &str, width: Option<f64>, height: Option<f64>) -> Result<Paper, CmdError> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "a4" => Paper::A4,
        "a3" => Paper::A3,
        "a2" => Paper::A2,
        "a1" => Paper::A1,
        "a0" => Paper::A0,
        "custom" => {
            let (Some(w), Some(h)) = (width, height) else {
                return Err(CmdError::invalid_args("a custom paper needs width and height (mm)"));
            };
            if !(w >= 50.0 && h >= 50.0 && w <= 5000.0 && h <= 5000.0) {
                return Err(CmdError::invalid_args("custom paper must be 50–5000 mm on each side"));
            }
            Paper::Custom { width: w, height: h }
        }
        other => {
            return Err(CmdError::invalid_args(format!("unknown paper `{other}`; use a4, a3, a2, a1, a0 or custom")));
        }
    })
}

fn sheet_json(doc: &Document, s: &Sheet) -> Value {
    let [w, h] = s.size();
    let tb = TitleBlock::for_sheet(doc, s).name;
    json!({
        "id": s.id, "name": s.name, "combination": s.combination, "number": s.number, "paper": s.paper.name(),
        "orientation": s.orientation, "size": [w, h], "order": s.order,
        "title_block": if s.show_title_block { Some(tb) } else { None },
        "legend": s.show_legend, "loads":s.loads,
        "viewports": s.viewports.iter().map(|v| json!({
            "id": v.id, "name": v.name, "view": v.view, "scale": format!("1:{}", v.scale),
            "position": v.position, "crop": v.crop,
        })).collect::<Vec<_>>(),
    })
}

// ---- sheets ----

fn list(ctx: &mut Ctx, _: NoArgs) -> CmdResult {
    let doc = ctx.doc();
    Ok(json!(doc.sheets_sorted().into_iter().map(|s| sheet_json(doc, s)).collect::<Vec<_>>()))
}

#[derive(Deserialize, JsonSchema)]
struct SheetRef {
    /// Sheet id, number or name.
    sheet: String,
}

fn get(ctx: &mut Ctx, a: SheetRef) -> CmdResult {
    let id = resolve_sheet(ctx.doc(), &a.sheet)?;
    Ok(json!(ctx.doc().sheets[&id]))
}

#[derive(Deserialize, JsonSchema)]
struct CreateArgs {
    /// Show load labels on plans, default false.
    #[serde(default)]
    loads: bool,
    /// Saved combination name. An empty string follows the current design.
    combination: Option<String>,
    /// Default "Sheet <n>".
    name: Option<String>,
    /// Default: the next free number ("1", "2" …).
    number: Option<String>,
    /// a4, a3, a2, a1, a0 or custom. Default a3.
    paper: Option<String>,
    /// For custom paper, mm.
    width: Option<f64>,
    height: Option<f64>,
    /// Default landscape.
    #[serde(default)]
    orientation: Orientation,
    /// Title block template id or name, `compact` (default), `generic` or `none`.
    title_block: Option<String>,
}

/// `(template, shown)` from a title block argument.
fn title_block_arg(doc: &Document, r: &str) -> Result<(Option<Id>, bool), CmdError> {
    match r.to_ascii_lowercase().as_str() {
        "compact" | "" => return Ok((None, true)),
        "generic" => return Ok((Some(TitleBlock::GENERIC_ID), true)),
        "none" => return Ok((None, false)),
        _ => {}
    }
    let id = resolve_title_block(doc, r)?;
    Ok(((id != TitleBlock::COMPACT_ID).then_some(id), true))
}

fn combination(doc: &Document, name: String) -> Result<Option<String>, CmdError> {
    if name.is_empty() {
        return Ok(None);
    }
    if !doc.variants.combinations.contains_key(&name) {
        return Err(CmdError::not_found("combination", name));
    }
    Ok(Some(name))
}

fn create(ctx: &mut Ctx, a: CreateArgs) -> CmdResult {
    let doc = ctx.doc();
    let paper = paper_from(a.paper.as_deref().unwrap_or("a3"), a.width, a.height)?;
    let (title_block, show_title_block) = title_block_arg(doc, a.title_block.as_deref().unwrap_or("compact"))?;
    let number = match a.number {
        Some(n) => n,
        None => (1..).map(|i: u32| i.to_string()).find(|n| !doc.sheets.values().any(|s| &s.number == n)).expect("free"),
    };
    if doc.sheets.values().any(|s| s.number == number) {
        return Err(CmdError::invalid(format!("sheet number `{number}` is taken")));
    }
    let order = doc.sheets.values().map(|s| s.order + 1).max().unwrap_or(0);
    let s = Sheet {
        loads: a.loads,
        combination: combination(doc, a.combination.unwrap_or_default())?,
        id: Uuid::new_v4(),
        name: a.name.unwrap_or_else(|| format!("Sheet {number}")),
        number,
        paper,
        orientation: a.orientation,
        title_block,
        show_title_block,
        show_legend: true,
        order,
        viewports: Vec::new(),
    };
    let id = s.id;
    ctx.doc_mut().sheets.insert(id, s);
    Ok(json!({ "id": id }))
}

#[derive(Deserialize, JsonSchema)]
struct UpdateArgs {
    /// Show load labels on plans.
    loads: Option<bool>,
    /// Saved combination name. An empty string follows the current design.
    combination: Option<String>,
    /// Sheet id, number or name.
    sheet: String,
    name: Option<String>,
    number: Option<String>,
    /// a4, a3, a2, a1, a0 or custom (with width and height, mm).
    paper: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    orientation: Option<Orientation>,
    /// Title block template id or name, `compact`, `generic` or `none`.
    title_block: Option<String>,
    /// Show the legend of fixture types.
    legend: Option<bool>,
    order: Option<i32>,
}

fn update(ctx: &mut Ctx, a: UpdateArgs) -> CmdResult {
    let doc = ctx.doc();
    let id = resolve_sheet(doc, &a.sheet)?;
    if let Some(n) = &a.number
        && doc.sheets.values().any(|s| s.id != id && &s.number == n)
    {
        return Err(CmdError::invalid(format!("sheet number `{n}` is taken")));
    }
    let paper = match &a.paper {
        Some(p) => Some(paper_from(p, a.width, a.height)?),
        None => match (&doc.sheets[&id].paper, a.width, a.height) {
            (Paper::Custom { width, height }, w, h) if w.is_some() || h.is_some() => {
                Some(paper_from("custom", w.or(Some(*width)), h.or(Some(*height)))?)
            }
            _ => None,
        },
    };
    let tb = a.title_block.as_deref().map(|r| title_block_arg(doc, r)).transpose()?;
    let binding = a.combination.map(|name| combination(doc, name)).transpose()?;
    let s = ctx.doc_mut().sheets.get_mut(&id).expect("resolved");
    if let Some(loads) = a.loads {
        s.loads = loads;
    }
    if let Some(name) = binding {
        s.combination = name;
    }
    if let Some(v) = a.name {
        s.name = v;
    }
    if let Some(v) = a.number {
        s.number = v;
    }
    if let Some(p) = paper {
        s.paper = p;
    }
    if let Some(o) = a.orientation {
        s.orientation = o;
    }
    if let Some((t, shown)) = tb {
        s.title_block = t;
        s.show_title_block = shown;
    }
    if let Some(l) = a.legend {
        s.show_legend = l;
    }
    if let Some(o) = a.order {
        s.order = o;
    }
    let s = s.clone();
    Ok(sheet_json(ctx.doc(), &s))
}

fn delete(ctx: &mut Ctx, a: SheetRef) -> CmdResult {
    let id = resolve_sheet(ctx.doc(), &a.sheet)?;
    let doc = ctx.doc_mut();
    let removed = doc.sheets.remove(&id).expect("resolved");
    for hash in removed.viewports.into_iter().filter_map(|v| v.shot_asset) {
        release_shot(doc, &hash);
    }
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct ExportPdfArgs {
    /// Where to write the PDF.
    path: PathBuf,
    /// Sheet ids, numbers or names, in page order. Default: every sheet in order.
    sheets: Option<Vec<String>>,
}

fn export_pdf(ctx: &mut Ctx, a: ExportPdfArgs) -> CmdResult {
    let doc = ctx.doc();
    let ids: Vec<Id> = match &a.sheets {
        Some(v) => v.iter().map(|r| resolve_sheet(doc, r)).collect::<Result<_, _>>()?,
        None => doc.sheets_sorted().into_iter().map(|s| s.id).collect(),
    };
    if ids.is_empty() {
        return Err(CmdError::invalid("the document has no sheets; create one with sheet.create"));
    }
    let ex = exporter().ok_or_else(|| CmdError::invalid("no sheet exporter is installed in this build"))?;
    let bytes = ex.pdf(doc, &ids).map_err(CmdError::invalid)?;
    crate::file::write_atomic(&a.path, &bytes)?;
    Ok(json!({ "path": a.path, "pages": ids.len(), "bytes": bytes.len() }))
}

#[derive(Deserialize, JsonSchema)]
struct ExportSvgArgs {
    /// Where to write the SVG.
    path: PathBuf,
    /// Sheet id, number or name.
    sheet: String,
}

fn export_svg(ctx: &mut Ctx, a: ExportSvgArgs) -> CmdResult {
    let doc = ctx.doc();
    let id = resolve_sheet(doc, &a.sheet)?;
    let ex = exporter().ok_or_else(|| CmdError::invalid("no sheet exporter is installed in this build"))?;
    let svg = ex.svg(doc, id).map_err(CmdError::invalid)?;
    crate::file::write_atomic(&a.path, svg.as_bytes())?;
    Ok(json!({ "path": a.path, "bytes": svg.len() }))
}

// ---- viewports ----

/// A view by short name or in full.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum ViewArg {
    /// `plan`, `front`, `back`, `left`, `right` (elevations), `plan_3d` (top view from
    /// the 3D model, hidden lines removed), `rendered`, `fixture_list`, or `section_x` / `section_y` (cuts through the origin: x hides
    /// stage left of 0 and looks from there, y hides downstage and looks upstage).
    Name(String),
    Full(ViewKind),
}

impl ViewArg {
    fn resolve(self) -> Result<ViewKind, CmdError> {
        let ViewArg::Name(n) = self else {
            let ViewArg::Full(v) = self else { unreachable!() };
            if let ViewKind::Rendered { fov, shift, .. } = v {
                if fov.is_some_and(|f| !crate::sheet::FOV_RANGE.contains(&f)) {
                    return Err(CmdError::invalid_args("fov must be 10–120 degrees"));
                }
                if shift.is_some_and(|s| s.iter().any(|v| !(-2.0..=2.0).contains(v))) {
                    return Err(CmdError::invalid_args("shift must be within -2 to 2 picture heights"));
                }
            }
            return Ok(v);
        };
        Ok(match n.as_str() {
            "plan" => ViewKind::Plan,
            "front" => ViewKind::Elevation { side: Side::Front },
            "back" => ViewKind::Elevation { side: Side::Back },
            "left" => ViewKind::Elevation { side: Side::Left },
            "right" => ViewKind::Elevation { side: Side::Right },
            "plan_3d" => ViewKind::PlanFrom3d { cut: None },
            "rendered" | "3d" => ViewKind::Rendered { eye: None, target: None, fov: None, shift: None },
            "beauty_shot" => ViewKind::BeautyShot,
            "fixture_list" => ViewKind::FixtureList,
            "section_x" => ViewKind::Section { origin: [0.0; 3], normal: [1.0, 0.0, 0.0] },
            "section_y" => ViewKind::Section { origin: [0.0; 3], normal: [0.0, -1.0, 0.0] },
            other => return Err(CmdError::invalid_args(format!("unknown view `{other}`"))),
        })
    }
}

fn check_scale(s: f64) -> Result<(), CmdError> {
    if (1.0..=2000.0).contains(&s) {
        Ok(())
    } else {
        Err(CmdError::invalid_args("scale is the denominator (50 = 1:50), 1–2000"))
    }
}

fn check_crop(c: &[P2; 2]) -> Result<[P2; 2], CmdError> {
    let min = [c[0][0].min(c[1][0]), c[0][1].min(c[1][1])];
    let max = [c[0][0].max(c[1][0]), c[0][1].max(c[1][1])];
    if max[0] - min[0] < 1.0 || max[1] - min[1] < 1.0 || !min.iter().chain(&max).all(|v| v.is_finite()) {
        return Err(CmdError::invalid_args("crop must be two corners at least 1 mm apart"));
    }
    Ok([min, max])
}

fn tag_ids(doc: &Document, refs: &[String]) -> Result<Vec<Id>, CmdError> {
    refs.iter().map(|r| resolve_tag(doc, r).ok_or_else(|| CmdError::not_found("tag", r))).collect()
}

fn layer_ids(doc: &Document, refs: &[String]) -> Result<Vec<Id>, CmdError> {
    refs.iter().map(|r| resolve_layer(doc, r)).collect()
}

const LINE_CLASSES: [&str; 6] = ["thin", "medium", "thick", "hidden", "centre", "cut"];

fn check_weights(w: &BTreeMap<String, f64>) -> Result<(), CmdError> {
    for (k, v) in w {
        if !LINE_CLASSES.contains(&k.as_str()) {
            return Err(CmdError::invalid_args(format!("unknown line class `{k}`; use {}", LINE_CLASSES.join(", "))));
        }
        if !(0.01..=5.0).contains(v) {
            return Err(CmdError::invalid_args(format!("line weight for {k} must be 0.01–5 mm")));
        }
    }
    Ok(())
}

fn tag_lines(doc: &Document, m: &BTreeMap<String, TagLines>) -> Result<BTreeMap<Id, TagLines>, CmdError> {
    let mut out = BTreeMap::new();
    for (k, v) in m {
        let id = resolve_tag(doc, k).ok_or_else(|| CmdError::not_found("tag", k))?;
        if let Some(c) = &v.class
            && !LINE_CLASSES[..5].contains(&c.as_str())
        {
            return Err(CmdError::invalid_args(format!(
                "unknown line class `{c}`; use {}",
                LINE_CLASSES[..5].join(", ")
            )));
        }
        if let Some(w) = v.weight
            && !(0.01..=5.0).contains(&w)
        {
            return Err(CmdError::invalid_args("tag line weight must be 0.01–5 mm"));
        }
        out.insert(id, v.clone());
    }
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
struct VpCreateArgs {
    /// Sheet id, number or name.
    sheet: String,
    /// What it shows: `plan`, `front`, `back`, `left`, `right`, `section_x`, `section_y`,
    /// `plan_3d`, `rendered`, `beauty_shot`, `fixture_list`, or a full view object such as
    /// `{"type":"section","origin":[0,4000,0],"normal":[0,-1,0]}` or
    /// `{"type":"plan_3d","cut":1500}`.
    view: ViewArg,
    /// For beauty_shot, a PNG or JPEG to embed in the document.
    image_file: Option<PathBuf>,
    /// Scale denominator: 50 = 1:50. Default 50 (fixture lists ignore it).
    #[serde(default = "d50")]
    scale: f64,
    /// Default: named after the view.
    name: Option<String>,
    /// Model mm `[[min_x, min_y], [max_x, max_y]]` in view coordinates (plan: world
    /// x/y; elevations/sections: across and up). Default: fit what is shown.
    crop: Option<[P2; 2]>,
    /// Centre on the paper, mm from the lower left. Default: centre of the space left
    /// of the title block.
    position: Option<P2>,
    /// Tag ids or names left out of this viewport.
    #[serde(default)]
    hidden_tags: Vec<String>,
    /// Layer ids or names left out of this viewport.
    #[serde(default)]
    hidden_layers: Vec<String>,
    /// Label template id or name (plan viewports).
    label_template: Option<String>,
    /// Line class → pen width mm, e.g. `{"thick": 0.7}`.
    #[serde(default)]
    line_weights: BTreeMap<String, f64>,
    /// Tag id or name → how its objects' lines are drawn, e.g.
    /// `{"rigging": {"class": "thick"}, "light": {"weight": 0.5}}`.
    #[serde(default)]
    tag_lines: BTreeMap<String, TagLines>,
    /// Elevations, sections, plan_3d: draw hidden edges dashed. Default false.
    #[serde(default)]
    hidden_lines: bool,
    /// Plan viewports: show only the dimensions with one of these tags (ids
    /// or names). Default: all dimensions.
    #[serde(default)]
    dimension_tags: Vec<String>,
    /// Plan viewports: write named dimensions as "name value". Default false.
    #[serde(default)]
    dimension_names: bool,
}

fn d50() -> f64 {
    50.0
}

fn default_name(doc: &Document, v: &ViewKind) -> String {
    crate::sheet::text::view_name(doc.meta.sheet_language, v)
}

// The same raster may be embedded on several sheets or used as an underlay.
fn release_shot(doc: &mut Document, hash: &str) {
    if doc.sheets.values().flat_map(|s| &s.viewports).any(|v| v.shot_asset.as_deref() == Some(hash))
        || doc.objects.values().any(|o| super::clipboard::object_assets(o).iter().any(|h| h == hash))
        || doc.fixture_types.values().any(|t| t.asset == hash)
    {
        return;
    }
    doc.assets.remove(hash);
}

fn shot_asset(
    path: Option<PathBuf>,
    view: ViewKind,
    existing: Option<&str>,
) -> Result<Option<crate::asset::Asset>, CmdError> {
    let Some(path) = path else {
        if view == ViewKind::BeautyShot && existing.is_none() {
            return Err(CmdError::invalid_args("beauty_shot requires image_file"));
        }
        return Ok(None);
    };
    if view != ViewKind::BeautyShot {
        return Err(CmdError::invalid_args("image_file requires beauty_shot"));
    }
    let data = std::fs::read(&path).map_err(|e| CmdError::io(e.to_string()))?;
    let ext = match image::guess_format(&data) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        _ => return Err(CmdError::invalid_args("Choose a PNG or JPEG image")),
    };
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&data))
        .with_guessed_format()
        .map_err(|e| CmdError::io(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    reader.decode().map_err(|e| CmdError::invalid_args(e.to_string()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("Beauty shot");
    Ok(Some(crate::asset::Asset::new(name, ext, data)))
}

fn vp_create(ctx: &mut Ctx, a: VpCreateArgs) -> CmdResult {
    let doc = ctx.doc();
    let sid = resolve_sheet(doc, &a.sheet)?;
    let view = a.view.resolve()?;
    let shot = shot_asset(a.image_file, view, None)?;
    check_scale(a.scale)?;
    check_weights(&a.line_weights)?;
    let tag_lines = tag_lines(doc, &a.tag_lines)?;
    let crop = a.crop.as_ref().map(check_crop).transpose()?;
    let hidden_tags = tag_ids(doc, &a.hidden_tags)?;
    let hidden_layers = layer_ids(doc, &a.hidden_layers)?;
    let dimension_tags = tag_ids(doc, &a.dimension_tags)?;
    let label_template = a.label_template.as_deref().map(|r| resolve_label(doc, r)).transpose()?;
    let sheet = &doc.sheets[&sid];
    let [w, h] = sheet.size();
    let position = a.position.unwrap_or([(w - 190.0).max(w / 2.0) / 2.0 + 5.0, h / 2.0 + 10.0]);
    let vp = Viewport {
        id: Uuid::new_v4(),
        name: a.name.unwrap_or_else(|| default_name(doc, &view)),
        view,
        shot_asset: shot.as_ref().map(|a| a.hash.clone()),
        scale: a.scale,
        crop,
        position,
        hidden_tags,
        hidden_layers,
        line_weights: a.line_weights,
        hidden_lines: a.hidden_lines,
        tag_lines,
        label_template,
        label_offsets: BTreeMap::new(),
        show_title: true,
        scale_bar: !matches!(view, ViewKind::FixtureList | ViewKind::Rendered { .. } | ViewKind::BeautyShot),
        sketch_dimensions: true,
        reference_dimensions: true,
        dimension_tags,
        dimension_names: a.dimension_names,
        underlays: false,
    };
    let id = vp.id;
    if let Some(asset) = shot {
        ctx.doc_mut().assets.entry(asset.hash.clone()).or_insert(asset);
    }
    ctx.doc_mut().sheets.get_mut(&sid).expect("resolved").viewports.push(vp);
    Ok(json!({ "id": id }))
}

/// A crop grown or shrunk by `f` around its centre (the frame on paper stays when the
/// scale denominator changes by the same factor).
fn rescale_crop([lo, hi]: [P2; 2], f: f64) -> [P2; 2] {
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let h = [(hi[0] - lo[0]) / 2.0 * f, (hi[1] - lo[1]) / 2.0 * f];
    [[c[0] - h[0], c[1] - h[1]], [c[0] + h[0], c[1] + h[1]]]
}

#[derive(Deserialize, JsonSchema)]
struct VpUpdateArgs {
    viewport: Id,
    name: Option<String>,
    view: Option<ViewArg>,
    /// Replace the embedded beauty shot, preserving the paper frame.
    image_file: Option<PathBuf>,
    /// Scale denominator. A cropped viewport keeps its frame on the paper: the crop
    /// shrinks or grows around its centre (1:100 → 1:50 shows half as much, twice as
    /// big). A fitted viewport (no crop) keeps fitting, so its frame changes with the
    /// scale; pass its current crop along to keep the frame (the GUI does).
    scale: Option<f64>,
    /// New crop, model mm; `null` keeps it (rescaled with `scale`). Use `fit: true` to go
    /// back to fitting.
    crop: Option<[P2; 2]>,
    /// Drop the crop and fit everything shown.
    #[serde(default)]
    fit: bool,
    /// Centre on the paper, mm.
    position: Option<P2>,
    /// Move by this on the paper, mm.
    by: Option<P2>,
    /// Replace the hidden tags (ids or names).
    hidden_tags: Option<Vec<String>>,
    hidden_layers: Option<Vec<String>>,
    /// Plan viewports: show only dimensions with one of these tags (ids or
    /// names); empty = all.
    dimension_tags: Option<Vec<String>>,
    /// Plan viewports: write named dimensions as "name value".
    dimension_names: Option<bool>,
    /// Label template id or name; empty string = no labels.
    label_template: Option<String>,
    /// Line class → pen width mm; replaces the map (empty map = defaults).
    line_weights: Option<BTreeMap<String, f64>>,
    /// Tag id or name → `{class?, weight?}`; replaces the map (empty = none).
    tag_lines: Option<BTreeMap<String, TagLines>>,
    /// Draw hidden edges dashed (elevations, sections, plan_3d).
    hidden_lines: Option<bool>,
    show_title: Option<bool>,
    scale_bar: Option<bool>,
    /// Plan viewports: draw the sketches' dimensions (driving and reference).
    sketch_dimensions: Option<bool>,
    /// Plan viewports: draw reference dimensions between objects.
    reference_dimensions: Option<bool>,
    /// Plan viewports: draw underlays.
    underlays: Option<bool>,
    /// Forget all hand-dragged label positions of this viewport.
    #[serde(default)]
    reset_labels: bool,
    /// Move the viewport to the front (drawn last).
    #[serde(default)]
    to_front: bool,
}

fn vp_update(ctx: &mut Ctx, a: VpUpdateArgs) -> CmdResult {
    let doc = ctx.doc();
    let sheet = doc.sheet_of_viewport(a.viewport).ok_or_else(|| CmdError::not_found("viewport", a.viewport))?.id;
    let view = a.view.map(ViewArg::resolve).transpose()?;
    let old = doc.sheets[&sheet].viewport(a.viewport).expect("found");
    let shot = shot_asset(a.image_file, view.unwrap_or(old.view), old.shot_asset.as_deref())?;
    let previous = old.shot_asset.clone();
    if let Some(s) = a.scale {
        check_scale(s)?;
    }
    if let Some(w) = &a.line_weights {
        check_weights(w)?;
    }
    let tag_lines = a.tag_lines.as_ref().map(|t| tag_lines(doc, t)).transpose()?;
    let crop = a.crop.as_ref().map(check_crop).transpose()?;
    let tags = a.hidden_tags.as_deref().map(|t| tag_ids(doc, t)).transpose()?;
    let layers = a.hidden_layers.as_deref().map(|t| layer_ids(doc, t)).transpose()?;
    let dim_tags = a.dimension_tags.as_deref().map(|t| tag_ids(doc, t)).transpose()?;
    let label = match a.label_template.as_deref() {
        None => None,
        Some("") => Some(None),
        Some(r) => Some(Some(resolve_label(doc, r)?)),
    };
    let doc = ctx.doc_mut();
    let hash = shot.map(|asset| {
        let key = asset.hash.clone();
        doc.assets.entry(key.clone()).or_insert(asset);
        key
    });
    if a.to_front {
        let s = doc.sheets.get_mut(&sheet).expect("found");
        let i = s.viewports.iter().position(|v| v.id == a.viewport).expect("found");
        let v = s.viewports.remove(i);
        s.viewports.push(v);
    }
    let v = viewport_mut(doc, a.viewport)?;
    if let Some(x) = a.name {
        v.name = x;
    }
    if let Some(x) = view {
        v.view = x;
        if x != ViewKind::BeautyShot {
            v.shot_asset = None;
        }
    }
    if let Some(hash) = hash {
        v.shot_asset = Some(hash);
        v.scale_bar = false;
    }
    if let Some(x) = a.scale {
        if let Some([lo, hi]) = v.crop
            && crop.is_none()
            && !a.fit
            && v.scale > 0.0
        {
            v.crop = Some(rescale_crop([lo, hi], x / v.scale));
        }
        v.scale = x;
    }
    if a.fit {
        v.crop = None;
    }
    if let Some(c) = crop {
        v.crop = Some(c);
    }
    if let Some(p) = a.position {
        v.position = p;
    }
    if let Some(d) = a.by {
        v.position = [v.position[0] + d[0], v.position[1] + d[1]];
    }
    if let Some(t) = tags {
        v.hidden_tags = t;
    }
    if let Some(l) = layers {
        v.hidden_layers = l;
    }
    if let Some(t) = dim_tags {
        v.dimension_tags = t;
    }
    if let Some(b) = a.dimension_names {
        v.dimension_names = b;
    }
    if let Some(l) = label {
        v.label_template = l;
    }
    if let Some(w) = a.line_weights {
        v.line_weights = w;
    }
    if let Some(t) = tag_lines {
        v.tag_lines = t;
    }
    if let Some(b) = a.hidden_lines {
        v.hidden_lines = b;
    }
    if let Some(b) = a.show_title {
        v.show_title = b;
    }
    if let Some(b) = a.scale_bar {
        v.scale_bar = b;
    }
    if let Some(b) = a.sketch_dimensions {
        v.sketch_dimensions = b;
    }
    if let Some(b) = a.reference_dimensions {
        v.reference_dimensions = b;
    }
    if let Some(b) = a.underlays {
        v.underlays = b;
    }
    if a.reset_labels {
        v.label_offsets.clear();
    }
    let result = json!(v);
    if previous != v.shot_asset
        && let Some(hash) = previous
    {
        release_shot(doc, &hash);
    }
    Ok(result)
}

#[derive(Deserialize, JsonSchema)]
struct VpRef {
    viewport: Id,
}

fn vp_delete(ctx: &mut Ctx, a: VpRef) -> CmdResult {
    let sheet = ctx.doc().sheet_of_viewport(a.viewport).ok_or_else(|| CmdError::not_found("viewport", a.viewport))?.id;
    let doc = ctx.doc_mut();
    let viewports = &mut doc.sheets.get_mut(&sheet).expect("found").viewports;
    let index = viewports.iter().position(|v| v.id == a.viewport).expect("found");
    if let Some(hash) = viewports.remove(index).shot_asset {
        release_shot(doc, &hash);
    }
    Ok(json!({}))
}

// ---- label templates ----

fn label_list(ctx: &mut Ctx, _: NoArgs) -> CmdResult {
    let mut v: Vec<_> = ctx.doc().label_templates.values().cloned().collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(json!(v))
}

const LABEL_FIELDS: [&str; 13] =
    ["fid", "cid", "address", "mode", "gel", "circuit", "focus", "note", "name", "type", "weight", "footprint", "zoom"];

fn check_fields(fields: &[LabelField]) -> Result<(), CmdError> {
    for f in fields {
        if !(LABEL_FIELDS.contains(&f.field.as_str()) || f.field.strip_prefix("attr:").is_some_and(|k| !k.is_empty())) {
            return Err(CmdError::invalid_args(format!(
                "unknown label field `{}`; use {} or attr:<key>",
                f.field,
                LABEL_FIELDS.join(", ")
            )));
        }
        if !(0.5..=20.0).contains(&f.size) {
            return Err(CmdError::invalid_args("label text size must be 0.5–20 mm"));
        }
        if !f.anchor.iter().all(|v| v.is_finite()) {
            return Err(CmdError::invalid_args("label anchor must be finite"));
        }
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct LabelCreateArgs {
    name: String,
    /// `anchored_upright` (default), `sheet_fixed` or `follow`.
    #[serde(default)]
    rotation: LabelRotation,
    /// Fields. Default: FID boxed on the fixture, gel in front, address behind.
    fields: Option<Vec<LabelField>>,
    /// Gap between anchor and text, paper mm. Default 0.8.
    gap: Option<f64>,
}

fn label_create(ctx: &mut Ctx, a: LabelCreateArgs) -> CmdResult {
    let name = a.name.trim().to_owned();
    if name.is_empty() {
        return Err(CmdError::invalid_args("label template name is empty"));
    }
    if ctx.doc().label_templates.values().any(|t| t.name == name) {
        return Err(CmdError::invalid(format!("a label template named `{name}` exists")));
    }
    let fields = a.fields.unwrap_or_else(default_label_fields);
    check_fields(&fields)?;
    let t = LabelTemplate {
        id: Uuid::new_v4(),
        name,
        rotation: a.rotation,
        fields,
        gap: a.gap.unwrap_or(0.8).clamp(0.0, 20.0),
    };
    let id = t.id;
    ctx.doc_mut().label_templates.insert(id, t);
    Ok(json!({ "id": id }))
}

#[derive(Deserialize, JsonSchema)]
struct LabelUpdateArgs {
    /// Template id or name.
    template: String,
    name: Option<String>,
    rotation: Option<LabelRotation>,
    /// Replaces all fields.
    fields: Option<Vec<LabelField>>,
    gap: Option<f64>,
}

fn label_update(ctx: &mut Ctx, a: LabelUpdateArgs) -> CmdResult {
    let doc = ctx.doc();
    let id = resolve_label(doc, &a.template)?;
    if let Some(n) = &a.name
        && doc.label_templates.values().any(|t| t.id != id && &t.name == n)
    {
        return Err(CmdError::invalid(format!("a label template named `{n}` exists")));
    }
    if let Some(f) = &a.fields {
        check_fields(f)?;
    }
    let t = ctx.doc_mut().label_templates.get_mut(&id).expect("resolved");
    if let Some(v) = a.name {
        t.name = v;
    }
    if let Some(v) = a.rotation {
        t.rotation = v;
    }
    if let Some(v) = a.fields {
        t.fields = v;
    }
    if let Some(v) = a.gap {
        t.gap = v.clamp(0.0, 20.0);
    }
    Ok(json!(t))
}

#[derive(Deserialize, JsonSchema)]
struct LabelRef {
    /// Template id or name.
    template: String,
}

fn label_delete(ctx: &mut Ctx, a: LabelRef) -> CmdResult {
    let id = resolve_label(ctx.doc(), &a.template)?;
    let doc = ctx.doc_mut();
    doc.label_templates.remove(&id);
    doc.edit_viewports(|v| {
        if v.label_template == Some(id) {
            v.label_template = None;
        }
    });
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct LabelMoveArgs {
    viewport: Id,
    fixture: Id,
    /// Offset from where the template puts the label, paper mm (x right, y up).
    /// Missing or `null` = back to automatic placement.
    offset: Option<P2>,
    /// Add to the current offset instead of replacing it.
    #[serde(default)]
    relative: bool,
}

fn label_move(ctx: &mut Ctx, a: LabelMoveArgs) -> CmdResult {
    let sheet = ctx.doc().sheet_of_viewport(a.viewport).ok_or_else(|| CmdError::not_found("viewport", a.viewport))?;
    ensure_exists(&sheet.design(ctx.doc()), &[a.fixture])?;
    let v = viewport_mut(ctx.doc_mut(), a.viewport)?;
    match a.offset {
        None => {
            v.label_offsets.remove(&a.fixture);
        }
        Some(o) if a.relative => {
            let cur = v.label_offsets.get(&a.fixture).copied().unwrap_or_default();
            v.label_offsets.insert(a.fixture, [cur[0] + o[0], cur[1] + o[1]]);
        }
        Some(o) => {
            v.label_offsets.insert(a.fixture, o);
        }
    }
    Ok(json!({ "offset": v.label_offsets.get(&a.fixture) }))
}

// ---- title blocks ----

fn tb_list(ctx: &mut Ctx, _: NoArgs) -> CmdResult {
    let mut v: Vec<Value> = TitleBlock::builtins().iter().map(|t| json!(t)).collect();
    let mut own: Vec<_> = ctx.doc().title_blocks.values().cloned().collect();
    own.sort_by(|a, b| a.name.cmp(&b.name));
    v.extend(own.into_iter().map(|t| json!(t)));
    Ok(json!(v))
}

fn check_tb(width: f64, height: f64, items: &[TitleItem]) -> Result<(), CmdError> {
    if !(10.0..=1000.0).contains(&width) || !(5.0..=1000.0).contains(&height) {
        return Err(CmdError::invalid_args("title block width 10–1000 mm, height 5–1000 mm"));
    }
    if items.len() > 500 {
        return Err(CmdError::invalid_args("at most 500 title block items"));
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct TbCreateArgs {
    name: String,
    /// Copy this template (id or name, `compact` or `generic`); default the compact
    /// one.
    from: Option<String>,
    /// mm; default from the copied template.
    width: Option<f64>,
    height: Option<f64>,
    /// Replace the items.
    items: Option<Vec<TitleItem>>,
    /// Sheet border with grid reference zones; default from the copied template.
    zones: Option<bool>,
}

fn tb_create(ctx: &mut Ctx, a: TbCreateArgs) -> CmdResult {
    let doc = ctx.doc();
    let name = a.name.trim().to_owned();
    if name.is_empty() || TitleBlock::builtins().iter().any(|t| t.name.eq_ignore_ascii_case(&name)) {
        return Err(CmdError::invalid_args("give the title block a name other than Compact or Generic"));
    }
    if doc.title_blocks.values().any(|t| t.name == name) {
        return Err(CmdError::invalid(format!("a title block named `{name}` exists")));
    }
    let base = match a.from.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None | Some("compact") => TitleBlock::compact(),
        Some("generic") => TitleBlock::generic(),
        Some(_) => {
            let id = resolve_title_block(doc, a.from.as_deref().unwrap_or_default())?;
            doc.title_blocks.get(&id).cloned().or_else(|| TitleBlock::builtin(id)).expect("resolved")
        }
    };
    let t = TitleBlock {
        id: Uuid::new_v4(),
        name,
        width: a.width.unwrap_or(base.width),
        height: a.height.unwrap_or(base.height),
        items: a.items.unwrap_or(base.items),
        zones: a.zones.unwrap_or(base.zones),
    };
    check_tb(t.width, t.height, &t.items)?;
    let id = t.id;
    ctx.doc_mut().title_blocks.insert(id, t);
    Ok(json!({ "id": id }))
}

#[derive(Deserialize, JsonSchema)]
struct TbUpdateArgs {
    /// Template id or name.
    template: String,
    name: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    items: Option<Vec<TitleItem>>,
    /// Sheet border with grid reference zones.
    zones: Option<bool>,
}

fn tb_update(ctx: &mut Ctx, a: TbUpdateArgs) -> CmdResult {
    let id = resolve_title_block(ctx.doc(), &a.template)?;
    let Some(mut t) = ctx.doc().title_blocks.get(&id).cloned() else {
        return Err(CmdError::invalid("built-in title blocks cannot change; copy one with titleblock.create"));
    };
    if let Some(v) = a.name {
        t.name = v;
    }
    if let Some(v) = a.width {
        t.width = v;
    }
    if let Some(v) = a.height {
        t.height = v;
    }
    if let Some(v) = a.items {
        t.items = v;
    }
    if let Some(v) = a.zones {
        t.zones = v;
    }
    check_tb(t.width, t.height, &t.items)?;
    ctx.doc_mut().title_blocks.insert(id, t.clone());
    Ok(json!(t))
}

#[derive(Deserialize, JsonSchema)]
struct TbRef {
    /// Template id or name.
    template: String,
}

fn tb_delete(ctx: &mut Ctx, a: TbRef) -> CmdResult {
    let id = resolve_title_block(ctx.doc(), &a.template)?;
    if !ctx.doc().title_blocks.contains_key(&id) {
        return Err(CmdError::invalid("built-in title blocks cannot be deleted"));
    }
    let doc = ctx.doc_mut();
    doc.title_blocks.remove(&id);
    let ids: Vec<Id> = doc.sheets.values().filter(|s| s.title_block == Some(id)).map(|s| s.id).collect();
    for s in ids {
        doc.sheets.get_mut(&s).expect("listed").title_block = None;
    }
    Ok(json!({}))
}

// ---- attributes ----

#[derive(Deserialize, JsonSchema)]
struct AttrArgs {
    ids: Vec<Id>,
    /// key → value. Keys labels know: `gel`, `circuit`, `focus`, `note`; any other key
    /// works with `attr:<key>`. An empty value removes the key.
    attrs: BTreeMap<String, String>,
}

fn set_attrs(ctx: &mut Ctx, a: AttrArgs) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    if a.attrs.keys().any(|k| k.trim().is_empty()) {
        return Err(CmdError::invalid_args("attribute keys must not be empty"));
    }
    let doc = ctx.doc_mut();
    for id in &a.ids {
        let o = doc.objects.get_mut(id).expect("checked");
        for (k, v) in &a.attrs {
            if v.is_empty() {
                o.attrs.remove(k);
            } else {
                o.attrs.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(json!({ "changed": a.ids.len() }))
}
