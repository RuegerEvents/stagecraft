//! UI state: everything the GUI remembers that is not the document. `ui.*` commands
//! read and change it, so an AI can see and steer the running app.

use std::collections::BTreeSet;
use std::path::PathBuf;

use egui::{Pos2, Rect, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};
use stagecraft_core::Id;
use stagecraft_core::model::P2;
use stagecraft_geom::Bounds;
use stagecraft_geom::snap::{SnapSettings, Snapped};

use crate::palette::PaletteState;
use crate::table::TableState;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    #[default]
    Select,
    Move,
    Rotate,
    Floor,
    Wall,
    /// Dimensions between points: driving in a sketch, reference between objects.
    Dimension,
    /// Two points on an underlay and their real distance: scales the underlay.
    Calibrate,
    Truss,
    Fixture,
    /// A run of truss along clicked points, corners at the bends.
    Run,
    Batten,
    Curtain,
    Proscenium,
    /// A wing set (legs and borders) from the first wing.
    Wings,
    Platform,
    Support,
    Hoist,
    Ceiling,
    /// A building beam between two points; things hang on it like on truss.
    Beam,
    Stair,
    Railing,
}

impl Tool {
    /// Drawing tools, then stage objects (the toolbar's two groups).
    pub const DRAW: [Tool; 9] = [
        Tool::Select,
        Tool::Move,
        Tool::Rotate,
        Tool::Floor,
        Tool::Wall,
        Tool::Dimension,
        Tool::Calibrate,
        Tool::Truss,
        Tool::Fixture,
    ];
    pub const STAGE: [Tool; 12] = [
        Tool::Run,
        Tool::Batten,
        Tool::Curtain,
        Tool::Proscenium,
        Tool::Wings,
        Tool::Platform,
        Tool::Support,
        Tool::Hoist,
        Tool::Ceiling,
        Tool::Beam,
        Tool::Stair,
        Tool::Railing,
    ];
    pub const ALL: [Tool; 21] = [
        Tool::Select,
        Tool::Move,
        Tool::Rotate,
        Tool::Floor,
        Tool::Wall,
        Tool::Dimension,
        Tool::Calibrate,
        Tool::Truss,
        Tool::Fixture,
        Tool::Run,
        Tool::Batten,
        Tool::Curtain,
        Tool::Proscenium,
        Tool::Wings,
        Tool::Platform,
        Tool::Support,
        Tool::Hoist,
        Tool::Ceiling,
        Tool::Beam,
        Tool::Stair,
        Tool::Railing,
    ];

    /// Catalog key of the tool's name.
    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "tool.select",
            Tool::Move => "tool.move",
            Tool::Rotate => "tool.rotate",
            Tool::Floor => "tool.floor",
            Tool::Wall => "tool.wall",
            Tool::Dimension => "tool.dimension",
            Tool::Calibrate => "tool.calibrate",
            Tool::Truss => "tool.truss",
            Tool::Fixture => "tool.fixture",
            Tool::Run => "tool.run",
            Tool::Batten => "tool.batten",
            Tool::Curtain => "tool.curtain",
            Tool::Proscenium => "tool.proscenium",
            Tool::Wings => "tool.wings",
            Tool::Platform => "tool.platform",
            Tool::Support => "tool.support",
            Tool::Hoist => "tool.hoist",
            Tool::Ceiling => "tool.ceiling",
            Tool::Beam => "tool.beam",
            Tool::Stair => "tool.stair",
            Tool::Railing => "tool.railing",
        }
    }

    /// Single-key shortcut, if the tool has one.
    pub fn shortcut(self) -> Option<egui::Key> {
        use egui::Key;
        Some(match self {
            Tool::Select => Key::V,
            Tool::Move => Key::M,
            Tool::Rotate => Key::R,
            Tool::Floor => Key::F,
            Tool::Wall => Key::W,
            Tool::Dimension => Key::D,
            Tool::Calibrate => Key::K,
            Tool::Truss => Key::T,
            Tool::Fixture => Key::L,
            Tool::Run => Key::U,
            Tool::Batten => Key::B,
            Tool::Curtain => Key::C,
            Tool::Platform => Key::P,
            Tool::Hoist => Key::H,
            Tool::Proscenium
            | Tool::Wings
            | Tool::Support
            | Tool::Ceiling
            | Tool::Beam
            | Tool::Stair
            | Tool::Railing => return None,
        })
    }

    /// Tools that take typed lengths after their first point.
    pub fn draws(self) -> bool {
        matches!(
            self,
            Tool::Move
                | Tool::Rotate
                | Tool::Calibrate
                | Tool::Floor
                | Tool::Wall
                | Tool::Truss
                | Tool::Run
                | Tool::Curtain
                | Tool::Ceiling
                | Tool::Beam
                | Tool::Railing
        )
    }
}

/// How many tool buttons the tool palette puts in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolColumns {
    /// As many as fit the panel's width.
    #[default]
    Auto,
    /// Two per row, the panel as narrow as that needs.
    Two,
    /// One per row; section titles become rules.
    One,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThemePref {
    /// Follow macOS.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// Top view of the layers (2D).
    #[default]
    Plan,
    /// The 3D model.
    #[serde(rename = "3d")]
    ThreeD,
    /// Plan on the left, 3D on the right.
    Split,
    /// Drawing sheets: white paper with viewports, title block and labels.
    Sheets,
}

impl View {
    pub fn shows_plan(self) -> bool {
        matches!(self, View::Plan | View::Split)
    }

    pub fn shows_3d(self) -> bool {
        matches!(self, View::ThreeD | View::Split)
    }
}

/// The window's panels (`crate::dock`). `canvas` is the plan/3D/sheets centre and
/// cannot close.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    Canvas,
    Layers,
    Tags,
    Variants,
    /// The sheet list (Sheets mode).
    Sheets,
    /// Fixture types of the document.
    Library,
    /// GDTF Share search and downloads.
    Share,
    Inspector,
    Table,
    /// The guided tour "Build a basic stage".
    Tutorial,
    /// The tool palette.
    Tools,
}

/// The plan camera: world mm at the centre of the canvas and pixels per mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub center: P2,
    /// Screen points per mm.
    pub scale: f64,
    /// Where the canvas was drawn last frame.
    pub rect: Rect,
}

impl Default for Camera {
    fn default() -> Self {
        Self { center: [0.0, 0.0], scale: 0.05, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) }
    }
}

pub const MIN_SCALE: f64 = 0.0005;
pub const MAX_SCALE: f64 = 20.0;

impl Camera {
    /// World mm (y up) to screen points (y down).
    pub fn to_screen(&self, p: P2) -> Pos2 {
        let c = self.rect.center();
        pos2(c.x + ((p[0] - self.center[0]) * self.scale) as f32, c.y - ((p[1] - self.center[1]) * self.scale) as f32)
    }

    pub fn to_world(&self, s: Pos2) -> P2 {
        let c = self.rect.center();
        [self.center[0] + (s.x - c.x) as f64 / self.scale, self.center[1] - (s.y - c.y) as f64 / self.scale]
    }

    /// Zoom by `factor`, keeping the world point under `at` where it is.
    pub fn zoom_at(&mut self, at: Pos2, factor: f64) {
        let before = self.to_world(at);
        self.scale = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let after = self.to_world(at);
        self.center = [self.center[0] + before[0] - after[0], self.center[1] + before[1] - after[1]];
    }

    /// Move the view by a screen offset (content follows the pointer).
    pub fn pan_screen(&mut self, d: Vec2) {
        self.center = [self.center[0] - d.x as f64 / self.scale, self.center[1] + d.y as f64 / self.scale];
    }

    /// Show `b` with a margin. An empty box shows 20 × 15 m around the origin.
    pub fn fit(&mut self, b: Bounds) {
        let b = if b.is_empty() { Bounds::from_points([-10_000.0, -7_500.0], [10_000.0, 7_500.0]) } else { b };
        let size = b.size();
        let w = (self.rect.width() as f64 * 0.9).max(10.0);
        let h = (self.rect.height() as f64 * 0.9).max(10.0);
        let sx = if size[0] > 1.0 { w / size[0] } else { MAX_SCALE };
        let sy = if size[1] > 1.0 { h / size[1] } else { MAX_SCALE };
        self.scale = sx.min(sy).clamp(MIN_SCALE, 1.0);
        self.center = b.center();
    }
}

/// Which box of the heads-up dimension input takes the keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DimField {
    #[default]
    Length,
    Angle,
}

/// What the user is typing while drawing (the heads-up boxes next to the rubber band):
/// "4.5", Tab, "30", Enter. A box whose text parses locks its quantity; the other one
/// follows the pointer. See `hud.rs`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DimInput {
    pub length: String,
    pub angle: String,
    /// The box that takes the keys; Tab switches.
    pub field: DimField,
    /// The next key replaces the box's text (after Tab into a box with a value).
    pub replace: bool,
    /// The project unit the length is read in (set by the keyboard handling each frame).
    #[serde(skip)]
    pub units: stagecraft_core::units::Units,
}

impl DimInput {
    /// A typed length in mm, if the length box holds one (> 0).
    pub fn length_mm(&self) -> Option<f64> {
        self.units.parse(&self.length).filter(|l| *l > 0.0)
    }

    /// A typed angle in degrees, if the angle box holds one.
    pub fn angle_deg(&self) -> Option<f64> {
        if self.angle.trim().is_empty() { None } else { crate::tools::parse_angle(&self.angle) }
    }

    /// Nothing typed in either box.
    pub fn is_empty(&self) -> bool {
        self.length.trim().is_empty() && self.angle.trim().is_empty()
    }

    /// The text of the box that takes keys.
    pub fn text_mut(&mut self) -> &mut String {
        match self.field {
            DimField::Length => &mut self.length,
            DimField::Angle => &mut self.angle,
        }
    }
}

/// A press on the canvas that may become a drag.
#[derive(Clone, Debug, PartialEq)]
pub enum Drag {
    /// Box selection from this world point.
    Box { from: P2 },
    /// Moving the selection; `from` is the snapped grab point.
    Move { from: P2, ids: Vec<Id> },
    /// Dragging a sketch point; the sketch is solved for every frame's preview.
    SketchPoint { layer: Id, point: stagecraft_core::sketch::PointId },
    /// Moving a dimension's label from this world point.
    Label { source: stagecraft_geom::dims::DimSource, from: P2 },
}

/// How one segment of a wall or floor was drawn: Shift and typed length become
/// constraints in the sketch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SegHint {
    pub axis_lock: bool,
    pub length: Option<f64>,
}

/// The drawing gesture in progress.
#[derive(Clone, Debug, Default)]
pub struct Gesture {
    /// Points clicked so far (wall/floor vertices, truss start, move base, rotate pivot
    /// and reference).
    pub points: Vec<P2>,
    pub dim: Option<DimInput>,
    /// Per segment of `points` (segment i ends at point i + 1): Shift, typed length.
    pub segs: Vec<SegHint>,
    /// Shift held in the last frame.
    pub shift: bool,
    /// The dimension tool's picks so far.
    pub picks: Vec<crate::sketch_ui::Pick>,
    /// The snapped pointer, world mm.
    pub cursor: Option<Snapped>,
    pub drag: Option<Drag>,
}

/// A screenshot asked for by `ui.screenshot`; written when the frame arrives.
pub struct PendingShot {
    pub path: PathBuf,
    pub reply: Option<stagecraft_control::Call>,
}

/// Options of the drawing tools. Heights are above the active layer (its elevation is the
/// datum), as everywhere in the UI. Saved per user (`dock::Prefs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolOptions {
    pub truss_profile: String,
    /// Height of new truss above the layer, mm.
    pub truss_height: f64,
    pub wall_height: f64,
    pub wall_thickness: f64,
    /// Bottom of new walls above the layer, mm.
    pub wall_base: f64,
    /// Top surface of new floors above the layer, mm.
    pub floor_z: f64,
    pub floor_thickness: f64,
    /// Trim height of new battens, mm.
    pub batten_trim: f64,
    pub batten_length: f64,
    /// Top edge of new curtains not hung on a batten, mm.
    pub curtain_trim: f64,
    pub curtain_height: f64,
    pub proscenium_width: f64,
    pub proscenium_height: f64,
    pub wing_count: u32,
    pub wing_spacing: f64,
    pub wing_opening: f64,
    /// `2x1` style, metres.
    pub platform_preset: String,
    pub platform_height: f64,
    /// Catalogue system; empty = none.
    pub platform_system: String,
    /// Support catalogue entry.
    pub support_preset: String,
    pub hoist_height: f64,
    pub ceiling_height: f64,
    /// Cross-section of new beams and the height of their axis, mm.
    pub beam_width: f64,
    pub beam_height: f64,
    pub beam_level: f64,
    pub stair_width: f64,
    pub stair_rise: f64,
    pub railing_height: f64,
    /// Library key of the type the fixture tool places; empty = generic fixture.
    pub fixture_type: String,
    pub fixture_mode: String,
}

impl ToolOptions {
    /// Width of the truss profile new truss gets, mm.
    pub fn truss_profile_width(&self) -> f64 {
        stagecraft_geom::truss_profile_or_fallback(&self.truss_profile).width
    }
}

impl Default for ToolOptions {
    fn default() -> Self {
        Self {
            truss_profile: "F34".into(),
            truss_height: 6000.0,
            wall_height: 3000.0,
            wall_thickness: 150.0,
            wall_base: 0.0,
            floor_z: 0.0,
            floor_thickness: 20.0,
            batten_trim: 8000.0,
            batten_length: 14000.0,
            curtain_trim: 8000.0,
            curtain_height: 7000.0,
            proscenium_width: 10000.0,
            proscenium_height: 6000.0,
            wing_count: 3,
            wing_spacing: 2000.0,
            wing_opening: 10000.0,
            platform_preset: "2x1".into(),
            platform_height: 400.0,
            platform_system: String::new(),
            support_preset: "Base plate 600".into(),
            hoist_height: 9000.0,
            ceiling_height: 9000.0,
            beam_width: 200.0,
            beam_height: 300.0,
            beam_level: 6000.0,
            stair_width: 1200.0,
            stair_rise: 3000.0,
            railing_height: 1000.0,
            fixture_type: String::new(),
            fixture_mode: String::new(),
        }
    }
}

pub struct UiState {
    pub(crate) beamcraft: Option<crate::beamcraft::Link>,
    pub(crate) fixturecraft: Option<crate::fixturecraft::Link>,
    pub tool: Tool,
    pub view: View,
    pub camera: Camera,
    /// Camera, section and mesh cache of the 3D view.
    pub view3d: crate::view3d::View3d,
    /// Fit the drawing on the next frame (after the canvas knows its size).
    pub fit_pending: bool,
    pub theme: ThemePref,
    /// Where the panels are (docks, tabs, floating windows); saved per user.
    pub layout: craft_behavior::dock::Workspace<PanelKind>,
    pub hidden_tags: BTreeSet<Id>,
    /// New objects without a parent go here.
    pub active_layer: Option<Id>,
    pub loads: bool,
    pub snap: SnapSettings,
    pub options: ToolOptions,
    pub gesture: Gesture,
    pub palette: PaletteState,
    /// Commands run from the palette, newest first (keys of `command_meta::Meta::key_str`);
    /// saved per user.
    pub recent: Vec<String>,
    /// Documents opened or saved, newest first, at most [`RECENT_FILES`]; saved per user.
    /// File > Open Recent lists them.
    pub recent_files: Vec<PathBuf>,
    /// Files to open or import on the next frame (`ui.open_files`, a drop on the window,
    /// the Finder or the Dock through `craft-desktop`); `Studio::open_paths` sorts them.
    pub open_queue: Vec<PathBuf>,
    /// What Edit > Copy took (`object.copy`'s clip), for Edit > Paste; in memory only.
    pub clipboard: Option<serde_json::Value>,
    /// Times this clip was pasted: each paste lands one step further off.
    pub pastes: u32,
    /// The Settings window (app preferences) is open (`app_settings.rs`).
    pub app_settings: bool,
    /// The Keyboard Shortcuts window is open (`app_settings.rs`).
    pub shortcuts_window: bool,
    pub table: TableState,
    /// The library panel: GDTF Share search and downloads.
    pub library: crate::library::LibraryState,
    /// Last message for the status bar; `true` = error.
    pub status: Option<(String, bool)>,
    /// The Sheets mode: current sheet, selected viewport, paper camera.
    pub sheets: crate::sheets::SheetsState,
    /// Label template the plan canvas draws fixture labels with (`None` = FIDs only).
    pub plan_labels: Option<Id>,
    /// The plan canvas's primitives per object (`canvas::PlanCache`).
    pub plan: crate::canvas::PlanCache,
    pub shots: Vec<PendingShot>,
    /// Set by the File menu; `Studio::file_dialogs` queues the dialog, which shows after the
    /// frame and is answered on a later one.
    pub file_request: Option<FileRequest>,
    /// Native file and message dialogs (off in headless tests).
    pub native_dialogs: bool,
    /// The menus are the macOS menu bar, so the window draws no menu row.
    pub native_menu: bool,
    /// macOS full-size content view: the window draws the 28 pt title row the window
    /// buttons sit in (`chrome::title_row`).
    pub inset_title_bar: bool,
    /// The user agreed to quit without saving.
    pub quit_confirmed: bool,
    /// Sketch overlay, dimension selection and editing, drag preview.
    pub sketch: crate::sketch_ui::SketchUi,
    /// The guided tour.
    pub tutorial: crate::tutorial::Tutorial,
    /// The first-run "Build a basic stage?" offer is open (`onboarding.rs`).
    pub tutorial_offer: bool,
    /// The Project Settings window is open (`settings.rs`).
    pub project_settings: bool,
    /// Tool palette buttons per row (saved per user).
    pub tool_columns: ToolColumns,
    /// Tool palette sections the user folded (catalog keys).
    pub collapsed_sections: BTreeSet<String>,
    /// The view the Model tab goes back to from the Sheets mode.
    pub model_view: View,
    /// The grid the status bar's grid toggle turns back on, mm.
    pub grid_step: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileRequest {
    /// New document (asks before discarding changes).
    New,
    Open,
    /// Open this file (Open Recent, a drop, the Finder); asks before discarding changes.
    OpenPath(PathBuf),
    /// File > Close: an empty document in its place (asks before discarding changes).
    Close,
    /// Read the file again, dropping the changes (asks first).
    Revert,
    /// Write the sheet in front (or the first) as SVG.
    ExportSvg,
    SaveAs,
    /// Export every sheet as one PDF.
    ExportPdf,
    BeautyShot(Id, Option<Id>),
    /// Pick a logo for the title block.
    Logo,
    /// Import `.gdtf` files into the library.
    ImportGdtf,
    /// Import an `.mvr` file into the document.
    ImportMvr,
    /// Write the document as `.mvr`.
    ImportSet(String),
    ExportSet(String),
    ExportMaterials(bool),
    ExportMvr,
    /// Import a 3D model (`dialogs::MODEL_EXTENSIONS`).
    ImportModel,
    /// An image, PDF, SVG or DXF under the plan.
    ImportUnderlay,
    /// Quit (asks first with unsaved changes).
    Quit,
}

/// How many files File > Open Recent keeps.
pub const RECENT_FILES: usize = 12;

impl Default for UiState {
    fn default() -> Self {
        Self {
            tool: Tool::Select,
            view: View::Plan,
            camera: Camera::default(),
            view3d: Default::default(),
            beamcraft: None,
            fixturecraft: None,
            fit_pending: true,
            theme: ThemePref::System,
            layout: crate::dock::default_workspace(),
            hidden_tags: BTreeSet::new(),
            active_layer: None,
            loads: false,
            snap: SnapSettings::default(),
            options: ToolOptions::default(),
            gesture: Gesture::default(),
            palette: PaletteState::default(),
            recent: Vec::new(),
            recent_files: Vec::new(),
            open_queue: Vec::new(),
            clipboard: None,
            pastes: 0,
            app_settings: false,
            shortcuts_window: false,
            table: TableState::default(),
            library: Default::default(),
            status: None,
            sheets: Default::default(),
            plan_labels: None,
            plan: Default::default(),
            shots: Vec::new(),
            file_request: None,
            native_dialogs: false,
            native_menu: false,
            inset_title_bar: false,
            quit_confirmed: false,
            sketch: Default::default(),
            tutorial: Default::default(),
            tutorial_offer: false,
            project_settings: false,
            tool_columns: ToolColumns::Auto,
            collapsed_sections: BTreeSet::new(),
            model_view: View::Plan,
            grid_step: 100.0,
        }
    }
}

impl UiState {
    pub fn set_tool(&mut self, tool: Tool) {
        self.library.designs.pending = None;
        self.tool = tool;
        self.gesture = Gesture::default();
    }

    /// Put a file first in the recent files (and the system's: Dock menu, Recent Items).
    pub fn remember_file(&mut self, path: &std::path::Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent_files.retain(|p| p != &path);
        self.recent_files.insert(0, path.clone());
        self.recent_files.truncate(RECENT_FILES);
        crate::macos::note_recent(&path);
    }

    pub fn info(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), false));
    }

    pub fn error(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), true));
    }
}
