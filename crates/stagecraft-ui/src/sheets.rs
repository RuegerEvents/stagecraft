//! The Sheets mode: white paper with the composed sheet, the sheet list, and the
//! inspector parts for sheets, viewports, title block fields and label templates.
//!
//! The page comes from `stagecraft_sheet::compose`, cached until the document changes.
//! Clicking a viewport selects it; dragging moves it, its corner handles change the
//! crop (the scale stays), dragging a label moves that fixture's label in this
//! viewport (`label.move`). Double-click opens the viewport editor. Every change is a
//! command on release.

pub(crate) mod beauty;
use egui::epaint::{Mesh, TextShape, Vertex, WHITE_UV};
use egui::{
    Align2, Color32, Event, MouseWheelUnit, Painter, PointerButton, Pos2, Rect, RichText, Shape, Stroke, Ui, vec2,
};
use serde_json::{Value, json};
use stagecraft_core::model::P2;
use stagecraft_core::sheet::{LabelField, LabelRotation, Orientation, Paper, Side, TitleBlock, ViewKind, Viewport};
use stagecraft_core::units::{DimFormat, Language};
use stagecraft_core::{Document, Id};
use stagecraft_sheet::prim::{ImageData, Page, Pen, Prim, Rgb};
use std::sync::Arc;

use crate::app::Studio;
use crate::i18n::{t, tf};
use crate::lengths::fmt_number;
use crate::listview::{self, Col};
use crate::theme;
use crate::widgets::{self, Icon, button, edit_field, icon_button};
use crate::zoom;

/// The paper view: paper mm at the canvas centre and screen points per mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaperCam {
    pub center: P2,
    pub scale: f64,
    pub rect: Rect,
}

impl Default for PaperCam {
    fn default() -> Self {
        Self { center: [210.0, 148.5], scale: 2.0, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) }
    }
}

impl PaperCam {
    pub fn to_screen(&self, p: P2) -> Pos2 {
        let c = self.rect.center();
        Pos2::new(
            c.x + ((p[0] - self.center[0]) * self.scale) as f32,
            c.y - ((p[1] - self.center[1]) * self.scale) as f32,
        )
    }

    pub fn to_paper(&self, s: Pos2) -> P2 {
        let c = self.rect.center();
        [self.center[0] + (s.x - c.x) as f64 / self.scale, self.center[1] - (s.y - c.y) as f64 / self.scale]
    }

    fn fit(&mut self, size: P2) {
        let w = (self.rect.width() as f64 - 40.0).max(50.0);
        let h = (self.rect.height() as f64 - 40.0).max(50.0);
        self.scale = (w / size[0]).min(h / size[1]).clamp(0.2, 40.0);
        self.center = [size[0] / 2.0, size[1] / 2.0];
    }
}

/// A press on the paper that may become a drag.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetDrag {
    Move {
        viewport: Id,
        from: P2,
    },
    /// Dragging corner `corner` (0 lower left, 1 lower right, 2 upper right, 3 upper left).
    Resize {
        viewport: Id,
        corner: usize,
        from: P2,
    },
    Label {
        viewport: Id,
        fixture: Id,
        from: P2,
    },
    Pan,
}

/// A viewport drawn where a drag puts it, from the page already composed: moved
/// (everything shifted) or re-cropped (same content, new clip). Shown while dragging and
/// after the drop until the page composed with the change arrives, so the frame never
/// jumps back.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub viewport: Id,
    /// The new frame, paper mm.
    pub min: P2,
    pub max: P2,
    /// Moved (content goes along) rather than cropped (content stays on the paper).
    pub moved: bool,
    /// After the drop: the journal length of the change; the preview goes once the page
    /// is that new.
    pub until: Option<usize>,
}

pub struct SheetsState {
    pub(crate) beauty: Option<beauty::Job>,
    /// The sheet shown; `None` = the first one.
    pub current: Option<Id>,
    /// The selected viewport.
    pub viewport: Option<Id>,
    pub cam: PaperCam,
    pub fit_pending: bool,
    pub drag: Option<SheetDrag>,
    /// The viewport editor window (double-click on a viewport).
    pub editor: bool,
    /// The label template open in the template editor.
    pub template: Option<Id>,
    /// The drag preview (see [`Live`]).
    pub live: Option<Live>,
    cache: Option<((usize, Id), Arc<Composed>)>,
    /// A page being composed on a worker thread (hidden lines can take a moment).
    pending: Option<((usize, Id), PageRx)>,
}

type PageRx = std::sync::mpsc::Receiver<Option<Composed>>;

/// A composed page with what painting it needs that does not depend on the view, in
/// paper mm: fill triangles, text runs, bounds. Made once per page (on the compose
/// worker); a frame only maps it to the screen, so panning and zooming stay cheap.
/// Derefs to the [`Page`].
pub struct Composed {
    page: Page,
    prep: Vec<Prep>,
}

impl Composed {
    pub fn new(page: Page) -> Self {
        let prep = prepare(&page.prims);
        Self { page, prep }
    }
}

impl std::ops::Deref for Composed {
    type Target = Page;
    fn deref(&self) -> &Page {
        &self.page
    }
}

/// What [`paint`] needs of one primitive besides the primitive, aligned with it.
enum Prep {
    Path {
        /// Points and triangles of the fill.
        fill: Option<(Vec<P2>, Vec<[usize; 3]>)>,
        bounds: (P2, P2),
    },
    /// Runs of the text: baseline start, text, cap height (mm).
    Text(Vec<(P2, String, f64)>),
    Clip(Vec<Prep>),
    Other,
}

fn prepare(prims: &[Prim]) -> Vec<Prep> {
    prims
        .iter()
        .map(|p| match p {
            Prim::Path { rings, fill, .. } => {
                let fill = fill.filter(|_| !rings.is_empty() && rings[0].len() >= 3).map(|_| triangles(rings));
                let mut b = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for q in rings.iter().flatten() {
                    b = ([b.0[0].min(q[0]), b.0[1].min(q[1])], [b.1[0].max(q[0]), b.1[1].max(q[1])]);
                }
                Prep::Path { fill, bounds: b }
            }
            Prim::Text { pos, text, size, angle, h, v, bold, .. } => {
                Prep::Text(stagecraft_sheet::render::text_runs(*pos, text, *size, *angle, *h, *v, *bold))
            }
            Prim::Clip { prims, .. } => Prep::Clip(prepare(prims)),
            _ => Prep::Other,
        })
        .collect()
}

impl Default for SheetsState {
    fn default() -> Self {
        Self {
            beauty: None,
            current: None,
            viewport: None,
            cam: PaperCam::default(),
            fit_pending: true,
            drag: None,
            editor: false,
            template: None,
            live: None,
            cache: None,
            pending: None,
        }
    }
}

/// The sheet shown: the chosen one if it exists, else the first.
pub fn current(doc: &Document, st: &SheetsState) -> Option<Id> {
    st.current.filter(|id| doc.sheets.contains_key(id)).or_else(|| doc.sheets_sorted().first().map(|s| s.id))
}

/// The composed page of the current sheet, recomposed when the document changed.
///
/// Composing runs on a worker thread with a snapshot of the document. While it runs
/// the previous page stays on screen (`busy` is set so the caller keeps repainting);
/// only the very first page of a session, or of another sheet, is waited for.
pub fn page(s: &mut Studio) -> Option<Arc<Composed>> {
    page_busy(s).0
}

/// Whether a page is being composed (or none has been yet).
pub fn is_composing(s: &Studio) -> bool {
    s.ui.sheets.pending.is_some() || s.ui.sheets.cache.is_none()
}

fn page_busy(s: &mut Studio) -> (Option<Arc<Composed>>, bool) {
    let Some(id) = current(s.engine.doc(), &s.ui.sheets) else { return (None, false) };
    let key = (s.engine.journal().len(), id);
    if let Some((k, p)) = &s.ui.sheets.cache
        && *k == key
    {
        return (Some(p.clone()), false);
    }
    if s.ui.sheets.pending.as_ref().is_none_or(|(k, _)| *k != key) {
        // 3D images need the GPU, which lives on this thread.
        s.render_sheet_images(Some(id));
        let doc = s.engine.doc().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(stagecraft_sheet::pages(&doc, &[id]).into_iter().next().map(Composed::new));
        });
        s.ui.sheets.pending = Some((key, rx));
    }
    let stale = s.ui.sheets.cache.as_ref().filter(|(k, _)| k.1 == id).map(|(_, p)| p.clone());
    let (_, rx) = s.ui.sheets.pending.as_ref().expect("set above");
    let wait = if stale.is_some() { std::time::Duration::from_millis(30) } else { std::time::Duration::from_secs(600) };
    let got = match rx.recv_timeout(wait) {
        Ok(p) => Some(p),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
        // The worker died (a bug); keep the old page rather than spin.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Some(None),
    };
    match got {
        Some(p) => {
            let p = p.map(Arc::new);
            s.ui.sheets.pending = None;
            if let Some(p) = &p {
                s.ui.sheets.cache = Some((key, p.clone()));
            }
            (p.or(stale), false)
        }
        None => (stale, true),
    }
}

fn colour(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

fn stroke(cam: &PaperCam, p: &Pen) -> Stroke {
    Stroke::new(((p.width * cam.scale) as f32).max(0.6), colour(p.color))
}

/// A fill's points and triangles (even-odd: inner rings are holes).
fn triangles(rings: &[Vec<P2>]) -> (Vec<P2>, Vec<[usize; 3]>) {
    if rings.len() == 1 {
        (rings[0].clone(), stagecraft_geom::math::triangulate(&rings[0]))
    } else {
        let poly = stagecraft_geom::section::CutPolygon { outer: rings[0].clone(), holes: rings[1..].to_vec() };
        stagecraft_geom::section::triangulate(&poly)
    }
}

fn fill_mesh(painter: &Painter, cam: &PaperCam, (pts, tris): &(Vec<P2>, Vec<[usize; 3]>), fill: Color32) {
    if pts.len() < 3 {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.vertices.reserve(pts.len());
    for p in pts {
        mesh.vertices.push(Vertex { pos: cam.to_screen(*p), uv: WHITE_UV, color: fill });
    }
    for t in tris {
        mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
    }
    painter.add(Shape::mesh(mesh));
}

/// A texture for a sheet image (rendered 3D view, logo), cached by the identity of
/// its bytes, which stay shared while the image is unchanged.
/// The image as RGBA, scaled down to fit a texture side of `max` pixels.
pub fn fit_texture(d: image::DynamicImage, max: u32) -> image::RgbaImage {
    if d.width() <= max && d.height() <= max {
        return d.to_rgba8();
    }
    d.resize(max, max, image::imageops::FilterType::Triangle).to_rgba8()
}

pub(crate) fn texture(ctx: &egui::Context, data: &ImageData) -> Option<egui::TextureHandle> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    // Per context (a texture belongs to its context; tests build several).
    type Cache = Arc<Mutex<HashMap<usize, egui::TextureHandle>>>;
    let cache: Cache = ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(egui::Id::unique("sheet_textures")).clone());
    // Pointer plus a sample of the bytes: a freed image's address may be reused.
    let bytes: &[u8] = match data {
        ImageData::Encoded(b) => b,
        ImageData::Rgba { pixels, .. } => pixels,
    };
    let mut key = bytes.as_ptr() as usize ^ bytes.len().rotate_left(32);
    let step = (bytes.len() / 64).max(1);
    for (i, b) in bytes.iter().step_by(step).enumerate() {
        key = key.wrapping_mul(31).wrapping_add(*b as usize ^ i);
    }
    let mut guard = cache.lock().ok()?;
    let cache = &mut *guard;
    if let Some(t) = cache.get(&key) {
        return Some(t.clone());
    }
    let img = match data {
        ImageData::Rgba { width, height, pixels } => {
            egui::ColorImage::from_rgba_unmultiplied([*width as usize, *height as usize], pixels)
        }
        ImageData::Encoded(bytes) => {
            let d = fit_texture(image::load_from_memory(bytes).ok()?, ctx.input(|i| i.max_texture_side) as u32);
            egui::ColorImage::from_rgba_unmultiplied([d.width() as usize, d.height() as usize], d.as_raw())
        }
    };
    if cache.len() > 32 {
        cache.clear();
    }
    let t = ctx.load_texture(format!("sheet-image-{key}"), img, egui::TextureOptions::LINEAR);
    cache.insert(key, t.clone());
    Some(t)
}

/// A texture stretched over a screen quad: lower left, lower right, upper right, upper
/// left corner of the picture.
pub fn image_quad(painter: &Painter, tex: egui::TextureId, c: [egui::Pos2; 4], opacity: f32) {
    let tint = Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8);
    let mut mesh = egui::epaint::Mesh::with_texture(tex);
    for (p, uv) in c.iter().zip([[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]) {
        mesh.vertices.push(egui::epaint::Vertex { pos: *p, uv: egui::pos2(uv[0], uv[1]), color: tint });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Draw a page; the viewport of `live` where the drag puts it.
pub fn paint_page(painter: &Painter, cam: &PaperCam, page: &Composed, live: Option<&Live>) {
    let (prims, prep) = (&page.page.prims[..], &page.prep[..]);
    let found = live.and_then(|l| page.viewports.iter().find(|h| h.id == l.viewport).map(|h| (l, h)));
    let Some((l, h)) = found else {
        paint(painter, cam, prims, prep);
        return;
    };
    let [a, b] = h.prims;
    if a >= b || b > prims.len() {
        paint(painter, cam, prims, prep);
        return;
    }
    paint(painter, cam, &prims[..a], &prep[..a]);
    paint(painter, cam, &prims[b..], &prep[b..]);
    // Moving the content by `off` on the paper = looking from `-off`.
    let off = [l.min[0] - h.min[0], l.min[1] - h.min[1]];
    let shifted = PaperCam { center: [cam.center[0] - off[0], cam.center[1] - off[1]], ..*cam };
    match (&prims[a], &prep[a], l.moved) {
        (Prim::Clip { prims: inner, .. }, Prep::Clip(inner_prep), false) => {
            // Cropped: the content stays on the paper, only the clip changes; the title
            // goes with the frame's lower left corner.
            let r = Rect::from_two_pos(cam.to_screen(l.min), cam.to_screen(l.max));
            let clipped = painter.with_clip_rect(r.intersect(painter.clip_rect()));
            if inner.iter().any(|p| matches!(p, Prim::Image { .. })) {
                // A rendered view only has the old frame's picture until the new one.
                clipped.rect_filled(r, 0.0, Color32::from_gray(238));
            }
            paint(&clipped, cam, inner, inner_prep);
            paint(painter, &shifted, &prims[a + 1..b], &prep[a + 1..b]);
        }
        _ => paint(painter, &shifted, &prims[a..b], &prep[a..b]),
    }
}

/// Draw composed primitives (paper mm) on screen, prepared now (for a few; a page keeps
/// its preparation, see [`Composed`]).
pub fn paint_prims(painter: &Painter, cam: &PaperCam, prims: &[Prim]) {
    paint(painter, cam, prims, &prepare(prims));
}

/// Whether the paper box `min`–`max`, widened by `pad` points, reaches the clip.
fn box_shows(painter: &Painter, cam: &PaperCam, (min, max): (P2, P2), pad: f32) -> bool {
    min[0] <= max[0]
        && Rect::from_two_pos(cam.to_screen(min), cam.to_screen(max)).expand(pad).intersects(painter.clip_rect())
}

/// Draw primitives with their preparation (the same length): only what reaches the clip,
/// text through [`zoom::galley`] (few glyph sizes while zooming, capped raster size).
fn paint(painter: &Painter, cam: &PaperCam, prims: &[Prim], prep: &[Prep]) {
    let zooming = zoom::zooming(painter.ctx());
    for (p, pr) in prims.iter().zip(prep) {
        match (p, pr) {
            (Prim::Path { rings, closed, pen, fill }, Prep::Path { fill: tris, bounds }) => {
                let pad = pen.as_ref().map_or(0.0, |p| (p.width * cam.scale) as f32 + 1.0);
                if !box_shows(painter, cam, *bounds, pad) {
                    continue;
                }
                if let (Some(f), Some(tris)) = (fill, tris) {
                    fill_mesh(painter, cam, tris, colour(*f));
                }
                let Some(pen) = pen else { continue };
                let st = stroke(cam, pen);
                for r in rings {
                    let mut pts: Vec<Pos2> = r.iter().map(|q| cam.to_screen(*q)).collect();
                    if *closed && pts.len() > 2 {
                        pts.push(pts[0]);
                    }
                    match &pen.dash {
                        Some(d) if d.len() >= 2 => {
                            let on = (d[0] * cam.scale).max(1.0) as f32;
                            let off = (d[1] * cam.scale).max(1.0) as f32;
                            painter.extend(Shape::dashed_line(&pts, st, on, off));
                        }
                        _ => {
                            painter.add(Shape::line(pts, st));
                        }
                    }
                }
            }
            (Prim::Circle { center, radius, pen, fill }, _) => {
                let bounds = ([center[0] - radius, center[1] - radius], [center[0] + radius, center[1] + radius]);
                let pad = pen.as_ref().map_or(0.0, |p| (p.width * cam.scale) as f32 + 1.0);
                if !box_shows(painter, cam, bounds, pad) {
                    continue;
                }
                let c = cam.to_screen(*center);
                let r = (*radius * cam.scale) as f32;
                painter.circle(
                    c,
                    r,
                    fill.map_or(Color32::TRANSPARENT, colour),
                    pen.as_ref().map_or(Stroke::NONE, |p| stroke(cam, p)),
                );
            }
            (Prim::Text { size, angle, bold, color, .. }, Prep::Text(runs)) => {
                let px = (*size * cam.scale) as f32;
                if px < 1.6 {
                    continue;
                }
                // The sheet font (Arimo) at its em size; runs put superscript digits
                // smaller and raised, as in the PDF.
                let a = -(angle.to_radians()) as f32;
                let up = vec2(a.sin(), -a.cos());
                for (o, run, size) in runs {
                    let font_size = (stagecraft_sheet::fonts::em(*size) * cam.scale) as f32;
                    let base = cam.to_screen(*o);
                    if !zoom::text_may_show(painter.clip_rect(), base, run, font_size) {
                        continue;
                    }
                    let galley = zoom::galley(painter, run.clone(), font_size, colour(*color), zooming, |s| {
                        theme::sheet_font(s, *bold)
                    });
                    let asc = font_size * stagecraft_sheet::fonts::ascent_ratio() as f32;
                    let top_left = base + up * asc;
                    painter.add(Shape::Text(TextShape::new(top_left, galley, colour(*color)).with_angle(a)));
                }
            }
            (Prim::Image { min, max, angle, opacity, data }, _) => {
                let (w, h) = (max[0] - min[0], max[1] - min[1]);
                let (sn, cs) = angle.to_radians().sin_cos();
                let at = |u: f64, v: f64| cam.to_screen([min[0] + u * cs - v * sn, min[1] + u * sn + v * cs]);
                let corners = [at(0.0, 0.0), at(w, 0.0), at(w, h), at(0.0, h)];
                if !Rect::from_points(&corners).intersects(painter.clip_rect()) {
                    continue;
                }
                match texture(painter.ctx(), data) {
                    Some(t) => image_quad(painter, t.id(), corners, *opacity as f32),
                    None => {
                        let r = Rect::from_two_pos(cam.to_screen(*min), cam.to_screen(*max));
                        painter.rect_filled(r, 0.0, Color32::from_gray(232));
                    }
                }
            }
            (Prim::Clip { min, max, prims }, Prep::Clip(prep)) => {
                let r = Rect::from_two_pos(cam.to_screen(*min), cam.to_screen(*max)).intersect(painter.clip_rect());
                if r.is_positive() {
                    paint(&painter.with_clip_rect(r), cam, prims, prep);
                }
            }
            // A preparation that does not match its primitive (cannot happen: both come
            // from the same list).
            _ => {}
        }
    }
}

/// Scroll and pinch like the plan ([`zoom::zoom_factor`]): wheels, pinch and ⌘-scroll
/// zoom at the pointer, trackpad scrolling pans; middle, Space or background drags pan.
fn navigate(ui: &Ui, resp: &egui::Response, cam: &mut PaperCam, panning: bool) {
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let before = cam.scale;
    if pointer.is_some_and(|p| cam.rect.contains(p)) {
        let events = ui.input(|i| i.events.clone());
        let at = pointer.unwrap_or(cam.rect.center());
        for e in &events {
            if let Event::MouseWheel { unit: MouseWheelUnit::Point, delta, modifiers, .. } = e
                && !(modifiers.command || modifiers.ctrl)
            {
                cam.center = [cam.center[0] - delta.x as f64 / cam.scale, cam.center[1] + delta.y as f64 / cam.scale];
            }
        }
        let zoom = zoom::zoom_factor(&events);
        if zoom != 1.0 {
            let before = cam.to_paper(at);
            cam.scale = (cam.scale * zoom).clamp(0.2, 40.0);
            let after = cam.to_paper(at);
            cam.center = [cam.center[0] + before[0] - after[0], cam.center[1] + before[1] - after[1]];
        }
    }
    let space = ui.input(|i| i.key_down(egui::Key::Space));
    if resp.dragged_by(PointerButton::Middle) || panning || (space && resp.dragged_by(PointerButton::Primary)) {
        let d = resp.drag_delta();
        cam.center = [cam.center[0] - d.x as f64 / cam.scale, cam.center[1] + d.y as f64 / cam.scale];
    }
    zoom::note_zoom(ui.ctx(), before != cam.scale);
}

fn corners(min: P2, max: P2) -> [P2; 4] {
    [min, [max[0], min[1]], max, [min[0], max[1]]]
}

/// The rectangle a drag would give the viewport, paper mm.
fn dragged_rect(drag: &SheetDrag, min: P2, max: P2, to: P2) -> (P2, P2) {
    match drag {
        SheetDrag::Move { from, .. } => {
            let d = [to[0] - from[0], to[1] - from[1]];
            ([min[0] + d[0], min[1] + d[1]], [max[0] + d[0], max[1] + d[1]])
        }
        SheetDrag::Resize { corner, .. } => {
            let c = corners(min, max);
            let opposite = c[(corner + 2) % 4];
            ([opposite[0].min(to[0]), opposite[1].min(to[1])], [opposite[0].max(to[0]), opposite[1].max(to[1])])
        }
        _ => (min, max),
    }
}

pub fn show(ui: &mut Ui, s: &mut Studio) {
    let (rect, resp) = crate::framework::canvas_widget(ui, true);
    widgets::name(&resp, egui::Role::Unknown, "Sheet canvas");
    let dark = ui.visuals().dark_mode;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, if dark { Color32::from_gray(0x2a) } else { Color32::from_gray(0xd9) });
    s.ui.sheets.cam.rect = rect;
    let (page, busy) = page_busy(s);
    // The preview after a drop goes once the page shows the change.
    if !busy
        && let Some(Live { until: Some(k), .. }) = &s.ui.sheets.live
        && s.ui.sheets.cache.as_ref().is_none_or(|((n, _), _)| n >= k)
    {
        s.ui.sheets.live = None;
    }
    if busy {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
    }
    let Some(page) = page else {
        painter.text(rect.center(), Align2::CENTER_CENTER, t("sheets.none"), theme::proportional(15.0), Color32::GRAY);
        return;
    };
    if s.ui.sheets.fit_pending {
        s.ui.sheets.cam.fit(page.size);
        s.ui.sheets.fit_pending = false;
    }
    let panning = matches!(s.ui.sheets.drag, Some(SheetDrag::Pan));
    navigate(ui, &resp, &mut s.ui.sheets.cam, panning);
    let cam = s.ui.sheets.cam;

    // Paper with a shadow; it stays white in both themes.
    let paper = Rect::from_two_pos(cam.to_screen([0.0, 0.0]), cam.to_screen(page.size));
    painter.rect_filled(paper.translate(vec2(3.0, 4.0)), 0.0, Color32::from_black_alpha(60));
    painter.rect_filled(paper, 0.0, Color32::WHITE);
    // While a viewport is dragged: the view where it goes, live (from the composed page:
    // moved, or re-clipped for a crop), full quality once the new page is composed.
    let drag_live = match (&s.ui.sheets.drag, ui.input(|i| i.pointer.hover_pos()).map(|p| cam.to_paper(p))) {
        (Some(d @ (SheetDrag::Move { viewport, .. } | SheetDrag::Resize { viewport, .. })), Some(p)) => {
            page.viewports.iter().find(|h| h.id == *viewport).map(|h| {
                let (min, max) = dragged_rect(d, h.min, h.max, p);
                Live { viewport: *viewport, min, max, moved: matches!(d, SheetDrag::Move { .. }), until: None }
            })
        }
        _ => None,
    };
    if drag_live.is_some() {
        s.ui.sheets.live = drag_live;
    }
    let live = s.ui.sheets.live.clone();
    paint_page(&painter.with_clip_rect(paper.intersect(rect)), &cam, &page, live.as_ref());

    let sel = s.ui.sheets.viewport.filter(|v| page.viewports.iter().any(|h| h.id == *v));
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let at = pointer.map(|p| cam.to_paper(p));
    let handle_px = 5.0;
    let accent = theme::palette(dark).selected;
    let hit_viewport = |p: P2| {
        page.viewports
            .iter()
            .rev()
            .find(|h| p[0] >= h.min[0] && p[0] <= h.max[0] && p[1] >= h.min[1] && p[1] <= h.max[1])
            .map(|h| h.id)
    };
    let hit_label = |p: P2| {
        page.labels
            .iter()
            .rev()
            .find(|h| p[0] >= h.min[0] && p[0] <= h.max[0] && p[1] >= h.min[1] && p[1] <= h.max[1])
            .cloned()
    };
    let hit_handle = |p: Pos2| -> Option<usize> {
        let h = page.viewports.iter().find(|h| Some(h.id) == sel)?;
        corners(h.min, h.max).iter().position(|c| cam.to_screen(*c).distance(p) <= handle_px + 3.0)
    };

    // Hover feedback.
    if s.ui.sheets.drag.is_none()
        && let (Some(p), Some(sp)) = (at, pointer)
        && rect.contains(sp)
    {
        if let Some(l) = hit_label(p) {
            let r = Rect::from_two_pos(cam.to_screen(l.min), cam.to_screen(l.max)).expand(1.5);
            painter.rect_stroke(r, 1.0, Stroke::new(1.0, accent.gamma_multiply(0.7)), egui::StrokeKind::Outside);
        } else if let Some(v) = hit_viewport(p)
            && Some(v) != sel
            && let Some(h) = page.viewports.iter().find(|h| h.id == v)
        {
            let r = Rect::from_two_pos(cam.to_screen(h.min), cam.to_screen(h.max));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent.gamma_multiply(0.5)), egui::StrokeKind::Outside);
        }
    }

    // Press: decide what the drag does.
    // Measure drags from where the button went down, not from where egui saw a drag.
    let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(sp) = origin
    {
        let p = cam.to_paper(sp);
        let space = ui.input(|i| i.key_down(egui::Key::Space));
        s.ui.sheets.drag = if space {
            Some(SheetDrag::Pan)
        } else if let (Some(v), Some(corner)) = (sel, hit_handle(sp)) {
            Some(SheetDrag::Resize { viewport: v, corner, from: p })
        } else if let Some(l) = hit_label(p) {
            s.ui.sheets.viewport = Some(l.viewport);
            Some(SheetDrag::Label { viewport: l.viewport, fixture: l.fixture, from: p })
        } else if let Some(v) = hit_viewport(p) {
            s.ui.sheets.viewport = Some(v);
            Some(SheetDrag::Move { viewport: v, from: p })
        } else {
            Some(SheetDrag::Pan)
        };
    }
    if resp.clicked() {
        s.ui.sheets.viewport = at.and_then(hit_viewport);
    }
    if resp.double_clicked() && at.and_then(hit_viewport).is_some() {
        s.ui.sheets.viewport = at.and_then(hit_viewport);
        s.ui.sheets.editor = true;
    }

    // While dragging: a ghost of the result.
    let drag = s.ui.sheets.drag.clone();
    if let (Some(d), Some(p)) = (&drag, at) {
        match d {
            SheetDrag::Move { viewport, .. } | SheetDrag::Resize { viewport, .. } => {
                if let Some(h) = page.viewports.iter().find(|h| h.id == *viewport) {
                    let (a, b) = dragged_rect(d, h.min, h.max, p);
                    let r = Rect::from_two_pos(cam.to_screen(a), cam.to_screen(b));
                    painter.rect_stroke(r, 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Middle);
                }
            }
            SheetDrag::Label { viewport, fixture, from } => {
                if let Some(l) = page.labels.iter().find(|l| l.viewport == *viewport && l.fixture == *fixture) {
                    let dd = [p[0] - from[0], p[1] - from[1]];
                    let r = Rect::from_two_pos(
                        cam.to_screen([l.min[0] + dd[0], l.min[1] + dd[1]]),
                        cam.to_screen([l.max[0] + dd[0], l.max[1] + dd[1]]),
                    );
                    painter.rect_stroke(r, 1.0, Stroke::new(1.5, accent), egui::StrokeKind::Outside);
                }
            }
            SheetDrag::Pan => {}
        }
    }
    if resp.drag_stopped() {
        if let (Some(d), Some(p)) = (drag, at) {
            finish_drag(s, &page, d, p);
        }
        s.ui.sheets.drag = None;
        // Keep showing the dropped viewport until the page with the change arrives.
        let n = s.engine.journal().len();
        if let Some(l) = &mut s.ui.sheets.live {
            l.until = Some(n);
        }
        ui.ctx().request_repaint();
    }

    // The selected viewport: outline and corner handles.
    if let Some(h) = page.viewports.iter().find(|h| Some(h.id) == s.ui.sheets.viewport) {
        let (min, max) = match s.ui.sheets.live.as_ref().filter(|l| l.viewport == h.id) {
            Some(l) => (l.min, l.max),
            None => (h.min, h.max),
        };
        let h = stagecraft_sheet::prim::ViewportHit { id: h.id, min, max, prims: h.prims };
        let r = Rect::from_two_pos(cam.to_screen(h.min), cam.to_screen(h.max));
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Outside);
        for c in corners(h.min, h.max) {
            let q = cam.to_screen(c);
            painter.rect(
                Rect::from_center_size(q, vec2(handle_px * 2.0, handle_px * 2.0)),
                1.0,
                Color32::WHITE,
                Stroke::new(1.5, accent),
                egui::StrokeKind::Middle,
            );
        }
    }
    if s.ui.sheets.editor {
        viewport_window(ui.ctx(), s);
    }
}

fn finish_drag(s: &mut Studio, page: &Composed, d: SheetDrag, to: P2) {
    match d {
        SheetDrag::Move { viewport, from } => {
            let by = [to[0] - from[0], to[1] - from[1]];
            if by[0].abs() + by[1].abs() > 0.2 {
                let _ = s.run("viewport.update", json!({ "viewport": viewport, "by": by }));
            }
        }
        SheetDrag::Resize { viewport, corner, from } => {
            let Some(h) = page.viewports.iter().find(|h| h.id == viewport) else { return };
            let doc = s.engine.doc();
            let Some(sheet) = doc.sheet_of_viewport(viewport) else { return };
            let design = sheet.design(doc);
            let Some(vp) = sheet.viewport(viewport).cloned() else {
                return;
            };
            if matches!(vp.view, ViewKind::FixtureList) || (to[0] - from[0]).abs() + (to[1] - from[1]).abs() < 0.2 {
                return;
            }
            let Some(m) = stagecraft_sheet::compose::plan_mapping(&design, &vp, stagecraft_sheet::default_source())
            else {
                return;
            };
            let (a, b) = dragged_rect(&SheetDrag::Resize { viewport, corner, from }, h.min, h.max, to);
            if b[0] - a[0] < 5.0 || b[1] - a[1] < 5.0 {
                return;
            }
            let crop = [m.to_view(a), m.to_view(b)];
            let position = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let _ = s.run("viewport.update", json!({ "viewport": viewport, "crop": crop, "position": position }));
        }
        SheetDrag::Label { viewport, fixture, from } => {
            let by = [to[0] - from[0], to[1] - from[1]];
            if by[0].abs() + by[1].abs() > 0.2 {
                let _ = s.run(
                    "label.move",
                    json!({ "viewport": viewport, "fixture": fixture, "offset": by, "relative": true }),
                );
            }
        }
        SheetDrag::Pan => {}
    }
}

// ---- the left panel ----

pub fn list_panel(ui: &mut Ui, s: &mut Studio) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, Icon::Plus, "New sheet").on_hover_text(t("sheets.new")).clicked() {
                new_sheet(s);
            }
        });
    });
    let doc = s.engine.doc().clone();
    let cur = current(&doc, &s.ui.sheets);
    if doc.sheets.is_empty() {
        ui.label(RichText::new(t("sheets.none")).weak());
        if button(ui, t("sheets.new"), "Create sheet").clicked() {
            new_sheet(s);
        }
    }
    if !doc.sheets.is_empty() {
        let cols = [
            Col::fixed(t("sheets.col_number"), 54.0),
            Col::fill(t("sheets.col_name")),
            Col::number(t("sheets.col_viewports"), 34.0),
            Col::fixed(t("sheets.col_paper"), 50.0),
        ];
        listview::header(ui, &cols);
        for sh in doc.sheets_sorted() {
            let on = cur == Some(sh.id);
            let (r, cells, ink) = listview::row(ui, &cols, on, &format!("Sheet {}", sh.number));
            listview::cell(ui, cells[0], &sh.number, ink, false);
            listview::cell(ui, cells[1], &sh.name, ink, false);
            listview::cell_dim(ui, cells[2], &sh.viewports.len().to_string(), ink, on, true);
            let paper =
                format!("{} {}", sh.paper.name(), if sh.orientation == Orientation::Portrait { "▯" } else { "▭" });
            listview::cell_dim(ui, cells[3], &paper, ink, on, false);
            if r.clicked() {
                let _ = s.run("ui.sheet", json!({ "sheet": sh.id }));
                // The sheet itself in the Inspector (its title block fields), not a viewport.
                s.ui.sheets.viewport = None;
            }
        }
    }
    let Some(cur) = cur else { return };
    // "Viewports" with a + whose menu adds each kind of view.
    ui.add_space(4.0);
    widgets::rule(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(t("sheets.viewports")).font(theme::bold(12.0)).color(theme::of(ui).text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = icon_button(ui, Icon::Plus, "Add viewport").on_hover_text(t("sheets.add_viewport"));
            egui::Popup::menu(&r).show(|ui| {
                for (key, view) in [
                    ("sheets.view.plan", "plan"),
                    ("sheets.view.plan_3d", "plan_3d"),
                    ("sheets.view.front", "front"),
                    ("sheets.view.side", "left"),
                    ("sheets.view.section", "section_y"),
                    ("sheets.view.rendered", "rendered"),
                    ("sheets.beauty.add", "beauty_shot"),
                    ("sheets.view.list", "fixture_list"),
                ] {
                    let b = ui.button(t(key));
                    widgets::name(&b, egui::Role::Button, format!("Add viewport {view}"));
                    if b.clicked() {
                        if view == "beauty_shot" {
                            s.ui.file_request = Some(crate::state::FileRequest::BeautyShot(cur, None));
                        } else {
                            add_viewport(s, &doc, cur, view);
                        }
                        ui.close();
                    }
                }
            });
        });
    });
    ui.add_space(3.0);
    let cols = [
        Col::fill(t("sheets.col_name")),
        Col::fixed(t("sheets.col_view"), 86.0),
        Col::number(t("sheets.col_scale"), 52.0),
    ];
    listview::header(ui, &cols);
    if doc.sheets[&cur].viewports.is_empty() {
        listview::empty(ui, t("sheets.no_viewports"));
    }
    for vp in &doc.sheets[&cur].viewports {
        let on = s.ui.sheets.viewport == Some(vp.id);
        let (r, cells, ink) = listview::row(ui, &cols, on, &format!("Viewport {}", vp.name));
        listview::cell(ui, cells[0], &vp.name, ink, false);
        listview::cell_dim(ui, cells[1], t(view_key(&vp.view)), ink, on, false);
        let scale = match vp.view {
            ViewKind::BeautyShot | ViewKind::FixtureList | ViewKind::Rendered { .. } => "–".to_owned(),
            _ => format!("1:{}", vp.scale),
        };
        listview::cell_dim(ui, cells[2], &scale, ink, on, true);
        if r.clicked() {
            s.ui.sheets.viewport = Some(vp.id);
        }
        if r.double_clicked() {
            s.ui.sheets.viewport = Some(vp.id);
            s.ui.sheets.editor = true;
        }
    }
}

/// The catalog key naming a viewport's kind of view.
fn view_key(v: &ViewKind) -> &'static str {
    match v {
        ViewKind::Plan => "sheets.view.plan",
        ViewKind::PlanFrom3d { .. } => "sheets.view.plan_3d",
        ViewKind::Elevation { side: Side::Front } => "sheets.view.front",
        ViewKind::Elevation { side: Side::Back } => "sheets.view.back",
        ViewKind::Elevation { side: Side::Left } => "sheets.view.side",
        ViewKind::Elevation { side: Side::Right } => "sheets.view.side_right",
        ViewKind::Section { .. } => "sheets.view.section",
        ViewKind::BeautyShot => "sheets.view.beauty",
        ViewKind::Rendered { .. } => "sheets.view.rendered",
        ViewKind::FixtureList => "sheets.view.list",
    }
}

/// A new viewport of `view` on sheet `sheet`, picked for the Inspector.
fn add_viewport(s: &mut Studio, doc: &Document, sheet: Id, view: &str) {
    let [w, h] = doc.sheets[&sheet].size();
    let scale = if matches!(view, "plan" | "plan_3d" | "front" | "left" | "section_y") { 100 } else { 50 };
    let label = doc.label_templates.values().next().map(|t| t.id);
    // New viewports take the next free quarter of the paper (clockwise from top
    // left, clear of the title block), so a few added in a row do not stack.
    let slots = [[0.27, 0.66], [0.68, 0.66], [0.27, 0.3], [0.55, 0.3]];
    let [fx, fy] = slots[doc.sheets[&sheet].viewports.len() % slots.len()];
    let mut args = json!({ "sheet": sheet, "view": view, "scale": scale, "position": [w * fx, h * fy] });
    if matches!(view, "plan" | "plan_3d")
        && let Some(l) = label
    {
        args["label_template"] = json!(l);
    }
    if let Ok(v) = s.run("viewport.create", args) {
        s.ui.sheets.viewport = v["id"].as_str().and_then(|x| x.parse().ok());
    }
}

pub(crate) fn new_sheet(s: &mut Studio) {
    if let Ok(v) = s.run("sheet.create", json!({})) {
        let id = v["id"].clone();
        let _ = s.run("ui.sheet", json!({ "sheet": id }));
    }
}

// ---- inspector ----

/// The inspector in Sheets mode: the selected viewport, else the sheet with its title
/// block fields; label templates below.
pub fn inspector(ui: &mut Ui, s: &mut Studio) {
    let doc = s.engine.doc().clone();
    let Some(cur) = current(&doc, &s.ui.sheets) else {
        ui.label(RichText::new(t("sheets.none")).weak());
        return;
    };
    let vp = s.ui.sheets.viewport.and_then(|v| doc.sheets[&cur].viewport(v)).cloned();
    match vp {
        Some(vp) => {
            crate::widgets::section(ui, tf("sheets.viewport_title", &[("name", &vp.name)]));
            viewport_fields(ui, s, &doc, &vp, "insp");
        }
        None => sheet_fields(ui, s, &doc, cur),
    }
    ui.add_space(8.0);
    ui.separator();
    label_templates(ui, s, &doc);
}

fn viewport_window(ctx: &egui::Context, s: &mut Studio) {
    let doc = s.engine.doc().clone();
    let Some(vp) =
        s.ui.sheets
            .viewport
            .and_then(|v| doc.sheet_of_viewport(v))
            .and_then(|sh| sh.viewport(s.ui.sheets.viewport?))
            .cloned()
    else {
        s.ui.sheets.editor = false;
        return;
    };
    let open = crate::dialog_ui::floating(
        ctx,
        "viewport_editor",
        &tf("sheets.viewport_title", &[("name", &vp.name)]),
        "sheet",
        "Viewport",
        360.,
        |ui| viewport_fields(ui, s, &doc, &vp, "win"),
    );
    if !open {
        s.ui.sheets.editor = false;
    }
}

const SCALES: [f64; 12] = [10.0, 20.0, 25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 500.0, 1000.0];
const PENS: [f64; 7] = [0.13, 0.18, 0.25, 0.35, 0.5, 0.7, 1.0];

/// Per tag: line class and pen of its objects in this viewport (`viewport.update
/// {tag_lines}`).
fn tag_line_fields(ui: &mut Ui, s: &mut Studio, doc: &Document, vp: &Viewport, salt: &str) {
    let set = |s: &mut Studio, tag: Id, f: &dyn Fn(&mut stagecraft_core::sheet::TagLines)| {
        let mut m: std::collections::BTreeMap<String, stagecraft_core::sheet::TagLines> =
            vp.tag_lines.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        let e = m.entry(tag.to_string()).or_default();
        f(e);
        if e.class.is_none() && e.weight.is_none() {
            m.remove(&tag.to_string());
        }
        let _ = s.run("viewport.update", json!({ "viewport": vp.id, "tag_lines": m }));
    };
    egui::Grid::new(("vp_tags", salt)).num_columns(3).show(ui, |ui| {
        for tag in doc.tags.values() {
            let cur = vp.tag_lines.get(&tag.id).cloned().unwrap_or_default();
            ui.label(&tag.name);
            let text = cur
                .class
                .as_deref()
                .map_or_else(|| t("sheets.tag_default").to_owned(), |c| t(&format!("sheets.class.{c}")).to_owned());
            let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("tag_class", salt, tag.id))
                .selected_text(text)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(cur.class.is_none(), t("sheets.tag_default")).clicked() {
                        set(s, tag.id, &|e| e.class = None);
                    }
                    for c in ["thin", "medium", "thick", "hidden", "centre"] {
                        if ui
                            .selectable_label(cur.class.as_deref() == Some(c), t(&format!("sheets.class.{c}")))
                            .clicked()
                        {
                            set(s, tag.id, &|e| e.class = Some(c.to_owned()));
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, format!("Tag class {}", tag.name));
            let text = cur.weight.map_or_else(|| t("sheets.tag_default").to_owned(), |w| format!("{w} mm"));
            let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("tag_pen", salt, tag.id))
                .selected_text(text)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(cur.weight.is_none(), t("sheets.tag_default")).clicked() {
                        set(s, tag.id, &|e| e.weight = None);
                    }
                    for p in PENS {
                        if ui.selectable_label(cur.weight == Some(p), format!("{p} mm")).clicked() {
                            set(s, tag.id, &|e| e.weight = Some(p));
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, format!("Tag pen {}", tag.name));
            ui.end_row();
        }
    });
}

fn view_label(v: &ViewKind) -> String {
    match v {
        ViewKind::Plan => t("sheets.view.plan").into(),
        ViewKind::Elevation { side } => match side {
            Side::Front => t("sheets.view.front").into(),
            Side::Back => t("sheets.view.back").into(),
            Side::Left => t("sheets.view.side").into(),
            Side::Right => t("sheets.view.side_right").into(),
        },
        ViewKind::Section { .. } => t("sheets.view.section").into(),
        ViewKind::PlanFrom3d { .. } => t("sheets.view.plan_3d").into(),
        ViewKind::BeautyShot => t("sheets.view.beauty").into(),
        ViewKind::Rendered { .. } => t("sheets.view.rendered").into(),
        ViewKind::FixtureList => t("sheets.view.list").into(),
    }
}

/// A new scale for a viewport that keeps its frame on the paper and zooms around the
/// crop's centre. `viewport.update` rescales a crop itself; a fitted viewport first gets
/// the crop it fits to, so its frame stays too (rendered views keep a fixed frame anyway).
pub fn set_scale(s: &mut Studio, vp: &Viewport, scale: f64) {
    let current = s.engine.doc();
    let design = current.sheet_of_viewport(vp.id).map(|sh| sh.design(current));
    let mut args = json!({ "viewport": vp.id, "scale": scale });
    if vp.crop.is_none()
        && !matches!(vp.view, ViewKind::Rendered { .. } | ViewKind::FixtureList)
        && vp.scale > 0.0
        && let Some([lo, hi]) = stagecraft_sheet::compose::effective_crop(
            design.as_deref().unwrap_or(current),
            vp,
            stagecraft_sheet::default_source(),
        )
    {
        let f = scale / vp.scale;
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let h = [(hi[0] - lo[0]) / 2.0 * f, (hi[1] - lo[1]) / 2.0 * f];
        args["crop"] = json!([[c[0] - h[0], c[1] - h[1]], [c[0] + h[0], c[1] + h[1]]]);
    }
    let _ = s.run("viewport.update", args);
}

fn viewport_fields(ui: &mut Ui, s: &mut Studio, doc: &Document, vp: &Viewport, salt: &str) {
    let up = |s: &mut Studio, args: Value| {
        let mut a = args;
        a["viewport"] = json!(vp.id);
        let _ = s.run("viewport.update", a);
    };
    egui::Grid::new(("vp_grid", salt)).num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
        crate::widgets::prop_label(ui, t("inspector.name"));
        if let Some(v) =
            edit_field(ui, egui::Id::unique(("vp_name", salt, vp.id)), &vp.name, f32::INFINITY, "Viewport name")
        {
            up(s, json!({ "name": v }));
        }
        ui.end_row();

        crate::widgets::prop_label(ui, t("sheets.view"));
        let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("vp_view", salt))
            .selected_text(view_label(&vp.view))
            .show_ui(ui, |ui| {
                for name in [
                    "plan",
                    "plan_3d",
                    "front",
                    "back",
                    "left",
                    "right",
                    "section_y",
                    "section_x",
                    "rendered",
                    "fixture_list",
                ] {
                    let label = match name {
                        "plan_3d" => t("sheets.view.plan_3d").to_owned(),
                        "section_y" => t("sheets.view.section_across").to_owned(),
                        "section_x" => t("sheets.view.section_along").to_owned(),
                        "right" => t("sheets.view.side_right").to_owned(),
                        "back" => t("sheets.view.back").to_owned(),
                        "left" => t("sheets.view.side").to_owned(),
                        "front" => t("sheets.view.front").to_owned(),
                        "plan" => t("sheets.view.plan").to_owned(),
                        "rendered" => t("sheets.view.rendered").to_owned(),
                        _ => t("sheets.view.list").to_owned(),
                    };
                    if ui.selectable_label(false, label).clicked() {
                        up(s, json!({ "view": name, "fit": true }));
                    }
                }
            });
        widgets::name(&r.response, egui::Role::ComboBox, "Viewport view");
        ui.end_row();

        if let ViewKind::Section { origin, normal } = vp.view {
            let u = crate::lengths::of(s);
            crate::widgets::prop_label(ui, tf("sheets.cut_at", &[("unit", &u.label())]));
            let off = origin[0] * normal[0] + origin[1] * normal[1] + origin[2] * normal[2];
            if let Some(v) = edit_field(
                ui,
                egui::Id::unique(("vp_cut", salt, vp.id)),
                &u.field(off.abs()),
                f32::INFINITY,
                "Cut position",
            ) {
                match u.parse(&v) {
                    Some(mm) => {
                        let sign = if off < 0.0 { -1.0 } else { 1.0 };
                        let o = normal.map(|c| c * mm * sign);
                        up(s, json!({ "view": { "type": "section", "origin": o, "normal": normal } }));
                    }
                    None => s.ui.error(tf("status.bad_number", &[("text", &v)])),
                }
            }
            ui.end_row();
        }

        if let ViewKind::Rendered { eye, target, fov, shift } = vp.view {
            use crate::view3d::camera::{DEFAULT_FOV, focal_length, fov_of_focal};
            let view = |eye, target, fov, shift| json!({ "view": ViewKind::Rendered { eye, target, fov, shift } });
            crate::widgets::prop_label(ui, t("sheets.camera"));
            let take = button(ui, t("sheets.camera_take"), "Use 3D view camera");
            if take.on_hover_text(t("sheets.camera_take_hint")).clicked() {
                let cam = s.ui.view3d.camera;
                up(s, view(Some(cam.eye().to_array()), Some(cam.target.to_array()), Some(cam.fov), None));
            }
            ui.end_row();
            crate::widgets::prop_label(ui, format!("{} (mm)", t("view3d.focal")));
            let now = format!("{:.0}", focal_length(fov.unwrap_or(DEFAULT_FOV)));
            let id = egui::Id::unique(("vp_focal", salt, vp.id));
            if let Some(v) = edit_field(ui, id, &now, f32::INFINITY, "Viewport focal length") {
                match v.trim().trim_end_matches("mm").trim().replace(',', ".").parse::<f64>() {
                    Ok(mm) if mm > 0.0 => up(s, view(eye, target, Some(fov_of_focal(mm)), shift)),
                    _ => s.ui.error(tf("status.bad_number", &[("text", &v)])),
                }
            }
            ui.end_row();
        }

        if !matches!(vp.view, ViewKind::FixtureList | ViewKind::BeautyShot) {
            crate::widgets::prop_label(ui, t("sheets.scale"));
            let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("vp_scale", salt))
                .selected_text(format!("1:{}", vp.scale))
                .show_ui(ui, |ui| {
                    for sc in SCALES {
                        if ui.selectable_label(vp.scale == sc, format!("1:{sc}")).clicked() {
                            set_scale(s, vp, sc);
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, "Viewport scale");
            ui.end_row();

            crate::widgets::prop_label(ui, t("sheets.crop"));
            ui.horizontal(|ui| {
                let text = match vp.crop {
                    Some(c) => {
                        let u = crate::lengths::of(s);
                        format!("{} × {}", u.field(c[1][0] - c[0][0]), u.field_with_unit(c[1][1] - c[0][1]))
                    }
                    None => t("sheets.crop_fit").to_owned(),
                };
                ui.label(text);
                if vp.crop.is_some() && button(ui, t("sheets.fit"), "Fit viewport").clicked() {
                    up(s, json!({ "fit": true }));
                }
            });
            ui.end_row();
        }

        if vp.view == ViewKind::Plan {
            crate::widgets::prop_label(ui, t("sheets.labels"));
            let cur = vp
                .label_template
                .and_then(|l| doc.label_templates.get(&l))
                .map_or(t("sheets.no_labels").to_owned(), |l| l.name.clone());
            let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("vp_labels", salt))
                .selected_text(cur)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(vp.label_template.is_none(), t("sheets.no_labels")).clicked() {
                        up(s, json!({ "label_template": "" }));
                    }
                    for lt in doc.label_templates.values() {
                        if ui.selectable_label(vp.label_template == Some(lt.id), &lt.name).clicked() {
                            up(s, json!({ "label_template": lt.id }));
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, "Viewport labels");
            ui.end_row();
        }

        let mut title = vp.show_title;
        crate::widgets::prop_label(ui, t("sheets.title"));
        if ui.checkbox(&mut title, "").accessible_name("Viewport title").changed() {
            up(s, json!({ "show_title": title }));
        }
        ui.end_row();
        if !matches!(vp.view, ViewKind::FixtureList | ViewKind::BeautyShot) {
            let mut bar = vp.scale_bar;
            crate::widgets::prop_label(ui, t("sheets.scale_bar"));
            if ui.checkbox(&mut bar, "").accessible_name("Viewport scale bar").changed() {
                up(s, json!({ "scale_bar": bar }));
            }
            ui.end_row();
        }
        if matches!(vp.view, ViewKind::Plan | ViewKind::PlanFrom3d { .. }) {
            for (key, field, on) in [
                ("sheets.sketch_dimensions", "sketch_dimensions", vp.sketch_dimensions),
                ("sheets.reference_dimensions", "reference_dimensions", vp.reference_dimensions),
                ("sheets.dimension_names", "dimension_names", vp.dimension_names),
            ] {
                let mut v = on;
                crate::widgets::prop_label(ui, t(key));
                let r = ui.checkbox(&mut v, "");
                crate::widgets::name(&r, egui::Role::CheckBox, t(key));
                if r.changed() {
                    up(s, json!({ field: v }));
                }
                ui.end_row();
            }
        }
    });

    if vp.view == ViewKind::BeautyShot {
        if button(ui, t("sheets.beauty.replace"), "Replace beauty shot").clicked()
            && let Some(sh) = doc.sheet_of_viewport(vp.id)
        {
            s.ui.file_request = Some(crate::state::FileRequest::BeautyShot(sh.id, Some(vp.id)));
        }
        ui.weak(t("sheets.beauty.embedded"));
    }
    if vp.view != ViewKind::BeautyShot && !doc.tags.is_empty() {
        ui.add_space(4.0);
        crate::widgets::section(ui, t("sheets.shown_tags"));
        ui.horizontal_wrapped(|ui| {
            for tag in doc.tags.values() {
                let mut shown = !vp.hidden_tags.contains(&tag.id);
                let r = ui.checkbox(&mut shown, &tag.name);
                widgets::name(&r, egui::Role::CheckBox, format!("Viewport tag {}", tag.name));
                if r.changed() {
                    let mut hidden: Vec<Id> = vp.hidden_tags.clone();
                    if shown {
                        hidden.retain(|x| *x != tag.id);
                    } else {
                        hidden.push(tag.id);
                    }
                    up(s, json!({ "hidden_tags": hidden }));
                }
            }
        });
    }
    if !doc.tags.is_empty() && matches!(vp.view, ViewKind::Plan | ViewKind::PlanFrom3d { .. }) {
        crate::widgets::section(ui, t("sheets.dimension_tags"));
        ui.horizontal_wrapped(|ui| {
            for tag in doc.tags.values() {
                let mut on = vp.dimension_tags.contains(&tag.id);
                let r = ui.checkbox(&mut on, &tag.name);
                widgets::name(&r, egui::Role::CheckBox, format!("Viewport dimension tag {}", tag.name));
                if r.changed() {
                    let mut tags: Vec<Id> = vp.dimension_tags.clone();
                    if on {
                        tags.push(tag.id);
                    } else {
                        tags.retain(|x| *x != tag.id);
                    }
                    up(s, json!({ "dimension_tags": tags }));
                }
            }
        });
    }
    if vp.view != ViewKind::BeautyShot && doc.layers.len() > 1 {
        crate::widgets::section(ui, t("sheets.shown_layers"));
        ui.horizontal_wrapped(|ui| {
            for l in doc.layers_sorted() {
                let mut shown = !vp.hidden_layers.contains(&l.id);
                if ui.checkbox(&mut shown, &l.name).changed() {
                    let mut hidden: Vec<Id> = vp.hidden_layers.clone();
                    if shown {
                        hidden.retain(|x| *x != l.id);
                    } else {
                        hidden.push(l.id);
                    }
                    up(s, json!({ "hidden_layers": hidden }));
                }
            }
        });
    }
    if stagecraft_sheet::compose::is_vector_3d(&vp.view) {
        let mut hidden = vp.hidden_lines;
        let r = ui.checkbox(&mut hidden, t("sheets.hidden_lines"));
        widgets::name(&r, egui::Role::CheckBox, "Hidden lines");
        if r.changed() {
            up(s, json!({ "hidden_lines": hidden }));
        }
        if let ViewKind::PlanFrom3d { cut } = vp.view {
            ui.horizontal(|ui| {
                let u = crate::lengths::of(s);
                crate::widgets::prop_label(ui, crate::lengths::label(&u, t("sheets.cut_height")));
                let text = cut.map(|c| u.field(c)).unwrap_or_default();
                if let Some(v) =
                    edit_field(ui, egui::Id::unique(("vp_cut_z", salt, vp.id)), &text, f32::INFINITY, "Cut height")
                {
                    let cut = if v.trim().is_empty() { None } else { u.parse(&v) };
                    if cut.is_none() && !v.trim().is_empty() {
                        s.ui.error(tf("status.bad_number", &[("text", &v)]));
                    } else {
                        up(s, json!({ "view": { "type": "plan_3d", "cut": cut } }));
                    }
                }
            });
        }
    }
    if vp.view == ViewKind::Plan || stagecraft_sheet::compose::is_vector_3d(&vp.view) {
        ui.collapsing(t("sheets.line_weights"), |ui| {
            egui::Grid::new(("vp_pens", salt)).num_columns(2).show(ui, |ui| {
                for class in ["thin", "medium", "thick", "hidden", "centre", "cut"] {
                    crate::widgets::prop_label(ui, t(&format!("sheets.class.{class}")));
                    let cur = stagecraft_sheet::compose::weight(vp, class);
                    let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("pen", salt, class))
                        .selected_text(format!("{cur} mm"))
                        .show_ui(ui, |ui| {
                            for p in PENS {
                                if ui.selectable_label(cur == p, format!("{p} mm")).clicked() {
                                    let mut w = vp.line_weights.clone();
                                    w.insert(class.to_owned(), p);
                                    up(s, json!({ "line_weights": w }));
                                }
                            }
                        });
                    widgets::name(&r.response, egui::Role::ComboBox, format!("Pen {class}"));
                    ui.end_row();
                }
            });
        });
    }
    if (vp.view == ViewKind::Plan || stagecraft_sheet::compose::is_vector_3d(&vp.view)) && !doc.tags.is_empty() {
        ui.collapsing(t("sheets.tag_lines"), |ui| tag_line_fields(ui, s, doc, vp, salt));
    }
    ui.horizontal(|ui| {
        if !vp.label_offsets.is_empty() && button(ui, t("sheets.reset_labels"), "Reset labels").clicked() {
            up(s, json!({ "reset_labels": true }));
        }
        if button(ui, t("sheets.to_front"), "Bring to front").clicked() {
            up(s, json!({ "to_front": true }));
        }
        if button(ui, t("sheets.delete_viewport"), "Delete viewport").clicked() {
            let _ = s.run("viewport.delete", json!({ "viewport": vp.id }));
            s.ui.sheets.viewport = None;
            s.ui.sheets.editor = false;
        }
    });
}

fn sheet_fields(ui: &mut Ui, s: &mut Studio, doc: &Document, id: Id) {
    let sh = doc.sheets[&id].clone();
    crate::widgets::section(ui, tf("sheets.sheet_title", &[("number", &sh.number)]));
    let up = |s: &mut Studio, args: Value| {
        let mut a = args;
        a["sheet"] = json!(id);
        let _ = s.run("sheet.update", a);
    };
    egui::Grid::new("sheet_grid").num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
        if !doc.variants.combinations.is_empty() || sh.combination.is_some() {
            crate::widgets::prop_label(ui, t("sheet.combination"));
            let current = t("sheet.current_design");
            let r = crate::widgets::combo_w(ui.available_width() - 8., ("sheet_combination", id))
                .selected_text(sh.combination.as_deref().unwrap_or(current))
                .show_ui(ui, |ui| {
                    if ui.selectable_label(sh.combination.is_none(), current).clicked() {
                        up(s, json!({"combination":""}));
                    }
                    for name in doc.variants.combinations.keys() {
                        if ui.selectable_label(sh.combination.as_ref() == Some(name), name).clicked() {
                            up(s, json!({"combination":name}));
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, "Sheet combination");
            ui.end_row();
        }
        crate::widgets::prop_label(ui, t("inspector.name"));
        if let Some(v) = edit_field(ui, egui::Id::unique(("sheet_name", id)), &sh.name, f32::INFINITY, "Sheet name") {
            up(s, json!({ "name": v }));
        }
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.number"));
        if let Some(v) =
            edit_field(ui, egui::Id::unique(("sheet_number", id)), &sh.number, f32::INFINITY, "Sheet number")
        {
            up(s, json!({ "number": v }));
        }
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.paper"));
        let r = crate::widgets::combo_w(ui.available_width() - 8.0, "sheet_paper")
            .selected_text(sh.paper.name())
            .show_ui(ui, |ui| {
                for (p, name) in
                    [(Paper::A4, "a4"), (Paper::A3, "a3"), (Paper::A2, "a2"), (Paper::A1, "a1"), (Paper::A0, "a0")]
                {
                    if ui.selectable_label(sh.paper == p, p.name()).clicked() {
                        up(s, json!({ "paper": name }));
                    }
                }
            });
        widgets::name(&r.response, egui::Role::ComboBox, "Sheet paper");
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.orientation"));
        ui.horizontal(|ui| {
            for (o, key) in [(Orientation::Landscape, "sheets.landscape"), (Orientation::Portrait, "sheets.portrait")] {
                if ui.radio(sh.orientation == o, t(key)).clicked() && sh.orientation != o {
                    up(s, json!({ "orientation": o }));
                    s.ui.sheets.fit_pending = true;
                }
            }
        });
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.title_block"));
        let current = TitleBlock::for_sheet(doc, &sh);
        let cur = if !sh.show_title_block { t("sheets.none_block").to_owned() } else { current.name.clone() };
        let r = crate::widgets::combo_w(ui.available_width() - 8.0, "sheet_tb").selected_text(cur).show_ui(ui, |ui| {
            for (tb, arg) in TitleBlock::builtins().into_iter().zip(["compact", "generic"]) {
                if ui.selectable_label(sh.show_title_block && current.id == tb.id, &tb.name).clicked() {
                    up(s, json!({ "title_block": arg }));
                }
            }
            for tb in doc.title_blocks.values() {
                if ui.selectable_label(sh.title_block == Some(tb.id), &tb.name).clicked() {
                    up(s, json!({ "title_block": tb.id }));
                }
            }
            if ui.selectable_label(!sh.show_title_block, t("sheets.none_block")).clicked() {
                up(s, json!({ "title_block": "none" }));
            }
        });
        widgets::name(&r.response, egui::Role::ComboBox, "Sheet title block");
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.loads"));
        let mut loads = sh.loads;
        if ui.checkbox(&mut loads, "").accessible_name("Sheet load labels").on_hover_text(t("toggle.loads")).changed() {
            up(s, json!({"loads":loads}));
        }
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.legend"));
        let mut legend = sh.show_legend;
        if ui.checkbox(&mut legend, "").accessible_name("Sheet legend").changed() {
            up(s, json!({ "legend": legend }));
        }
        ui.end_row();
    });
    ui.horizontal(|ui| {
        if button(ui, t("sheets.export_pdf"), "Export PDF").clicked() {
            s.ui.file_request = Some(crate::state::FileRequest::ExportPdf);
        }
        if button(ui, t("sheets.delete_sheet"), "Delete sheet").clicked() {
            let _ = s.run("sheet.delete", json!({ "sheet": id }));
            s.ui.sheets.fit_pending = true;
        }
    });

    crate::widgets::section(ui, t("sheets.title_fields"));
    let meta = doc.meta.clone();
    egui::Grid::new("sheet_meta").num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
        for (key, field, v) in meta_texts(&meta) {
            crate::widgets::prop_label(ui, t(key));
            if let Some(v) = edit_field(
                ui,
                egui::Id::unique(("sheet_meta", field)),
                &v,
                f32::INFINITY,
                &format!("Title block {field}"),
            ) {
                let _ = s.run("doc.set_meta", json!({ field: meta_value(field, v) }));
            }
            ui.end_row();
        }
        sheet_text_rows(ui, s, "Sheets");
        crate::widgets::prop_label(ui, t("meta.logo"));
        ui.horizontal(|ui| {
            if button(ui, t("sheets.choose_logo"), "Choose logo").clicked() {
                s.ui.file_request = Some(crate::state::FileRequest::Logo);
            }
            if meta.logo.is_some() && button(ui, t("sheets.remove_logo"), "Remove logo").clicked() {
                let _ = s.run("doc.set_meta", json!({ "logo_file": "" }));
            }
        });
        ui.end_row();
    });
}

/// The document's text fields for title blocks: (i18n key, `doc.set_meta` field,
/// value as edited; the venue address shows its lines joined by " / ").
pub fn meta_texts(m: &stagecraft_core::model::Meta) -> Vec<(&'static str, &'static str, String)> {
    vec![
        ("meta.project", "project", m.project.clone()),
        ("meta.producer", "producer", m.producer.clone()),
        ("meta.venue", "venue", m.venue.clone()),
        ("meta.venue_address", "venue_address", m.venue_address.replace('\n', " / ")),
        ("meta.production_dates", "production_dates", m.production_dates.clone()),
        ("meta.drawn_by", "drawn_by", m.drawn_by.clone()),
        ("meta.company", "company", m.company.clone()),
        ("meta.website", "website", m.website.clone()),
        ("meta.date", "date", m.date.clone()),
        ("meta.revision", "revision", m.revision.clone()),
        ("meta.status", "status", m.status.clone()),
    ]
}

/// An edited field back into what `doc.set_meta` takes (address lines from " / ").
pub fn meta_value(field: &str, v: String) -> String {
    if field == "venue_address" { v.split(" / ").map(str::trim).collect::<Vec<_>>().join("\n") } else { v }
}

/// Grid rows for sheet language, dimension format and decimal separator.
pub fn sheet_text_rows(ui: &mut Ui, s: &mut Studio, who: &str) {
    let meta = s.engine.doc().meta.clone();
    crate::widgets::prop_label(ui, t("meta.sheet_language"));
    let r = crate::widgets::combo_w(ui.available_width() - 8.0, (who, "sheet_language"))
        .selected_text(meta.sheet_language.name())
        .show_ui(ui, |ui| {
            for l in Language::ALL {
                if ui.selectable_label(meta.sheet_language == l, l.name()).clicked() {
                    let _ = s.run("doc.set_meta", json!({ "sheet_language": l }));
                }
            }
        });
    widgets::name(&r.response, egui::Role::ComboBox, format!("{who} sheet language"));
    ui.end_row();
    crate::widgets::prop_label(ui, t("meta.dimension_format"));
    let key = |f: DimFormat| format!("meta.dim.{}", f.code());
    let r = crate::widgets::combo_w(ui.available_width() - 8.0, (who, "dimension_format"))
        .selected_text(t(&key(meta.dimension_format)))
        .show_ui(ui, |ui| {
            for f in DimFormat::ALL {
                if ui.selectable_label(meta.dimension_format == f, t(&key(f))).clicked() {
                    let _ = s.run("doc.set_meta", json!({ "dimension_format": f }));
                }
            }
        });
    widgets::name(&r.response, egui::Role::ComboBox, format!("{who} dimension format"));
    ui.end_row();
    crate::widgets::prop_label(ui, t("meta.decimal_separator"));
    let options =
        [(None, "auto", "meta.sep.auto"), (Some('.'), ".", "meta.sep.point"), (Some(','), ",", "meta.sep.comma")];
    let shown = options.iter().find(|o| o.0 == meta.decimal_separator).map_or("meta.sep.auto", |o| o.2);
    let r = crate::widgets::combo_w(ui.available_width() - 8.0, (who, "decimal_separator"))
        .selected_text(t(shown))
        .show_ui(ui, |ui| {
            for (v, arg, label) in options {
                if ui.selectable_label(meta.decimal_separator == v, t(label)).clicked() {
                    let _ = s.run("doc.set_meta", json!({ "decimal_separator": arg }));
                }
            }
        });
    widgets::name(&r.response, egui::Role::ComboBox, format!("{who} decimal separator"));
    ui.end_row();
}

const FIELDS: [&str; 13] =
    ["fid", "cid", "address", "mode", "gel", "circuit", "focus", "note", "name", "type", "weight", "footprint", "zoom"];

fn label_templates(ui: &mut Ui, s: &mut Studio, doc: &Document) {
    crate::widgets::rule(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(t("sheets.label_templates")).font(crate::theme::bold(12.0)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, Icon::Plus, "New label template").on_hover_text(t("sheets.new_template")).clicked() {
                let mut n = doc.label_templates.len() + 1;
                let mut name = tf("sheets.template_name", &[("n", &n)]);
                while doc.label_templates.values().any(|x| x.name == name) {
                    n += 1;
                    name = tf("sheets.template_name", &[("n", &n)]);
                }
                if let Ok(v) = s.run("label.create", json!({ "name": name })) {
                    s.ui.sheets.template = v["id"].as_str().and_then(|x| x.parse().ok());
                }
            }
        });
    });
    let cur =
        s.ui.sheets
            .template
            .filter(|x| doc.label_templates.contains_key(x))
            .or_else(|| doc.label_templates.keys().next().copied());
    let Some(cur) = cur else {
        ui.label(RichText::new(t("sheets.no_templates")).weak());
        return;
    };
    let lt = doc.label_templates[&cur].clone();
    let r = crate::widgets::combo_w(ui.available_width() - 8.0, "lt_pick").selected_text(&lt.name).show_ui(ui, |ui| {
        for x in doc.label_templates.values() {
            if ui.selectable_label(x.id == cur, &x.name).clicked() {
                s.ui.sheets.template = Some(x.id);
            }
        }
    });
    widgets::name(&r.response, egui::Role::ComboBox, "Label template");
    let up = |s: &mut Studio, args: Value| {
        let mut a = args;
        a["template"] = json!(cur);
        let _ = s.run("label.update", a);
    };
    egui::Grid::new("lt_grid").num_columns(2).spacing([6.0, 3.0]).show(ui, |ui| {
        crate::widgets::prop_label(ui, t("inspector.name"));
        if let Some(v) = edit_field(ui, egui::Id::unique(("lt_name", cur)), &lt.name, f32::INFINITY, "Template name") {
            up(s, json!({ "name": v }));
        }
        ui.end_row();
        crate::widgets::prop_label(ui, t("sheets.rotation"));
        ui.vertical(|ui| {
            for (r, key) in [
                (LabelRotation::AnchoredUpright, "sheets.rot.anchored"),
                (LabelRotation::SheetFixed, "sheets.rot.fixed"),
                (LabelRotation::Follow, "sheets.rot.follow"),
            ] {
                let resp = ui.radio(lt.rotation == r, t(key));
                widgets::name(&resp, egui::Role::RadioButton, format!("Label rotation {r:?}"));
                if resp.clicked() && lt.rotation != r {
                    up(s, json!({ "rotation": r }));
                }
            }
        });
        ui.end_row();
    });
    ui.label(RichText::new(t("sheets.fields")).small().weak());
    let mut fields = lt.fields.clone();
    let mut changed = false;
    let mut remove = None;
    egui::Grid::new("lt_fields").num_columns(6).spacing([4.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new(t("sheets.field")).small());
        ui.label(RichText::new("x").small());
        ui.label(RichText::new("y").small());
        ui.label(RichText::new(t("sheets.size")).small());
        ui.label(RichText::new(t("sheets.box")).small());
        crate::widgets::prop_label(ui, "");
        ui.end_row();
        for (i, f) in fields.iter_mut().enumerate() {
            let r = crate::widgets::combo_w(ui.available_width() - 8.0, ("lt_field", cur, i))
                .width(70.0)
                .selected_text(&f.field)
                .show_ui(ui, |ui| {
                    for name in FIELDS {
                        if ui.selectable_label(f.field == name, name).clicked() && f.field != name {
                            f.field = name.into();
                            changed = true;
                        }
                    }
                });
            widgets::name(&r.response, egui::Role::ComboBox, format!("Label field {i}"));
            for (axis, salt) in [(0usize, "x"), (1, "y")] {
                if let Some(v) = edit_field(
                    ui,
                    egui::Id::unique(("lt_anchor", cur, i, salt)),
                    &fmt_number(f.anchor[axis]),
                    42.0,
                    &format!("Field {i} {salt}"),
                ) && let Some(mm) = stagecraft_core::units::Units::default().parse(&v)
                {
                    f.anchor[axis] = mm;
                    changed = true;
                }
            }
            if let Some(v) = edit_field(
                ui,
                egui::Id::unique(("lt_size", cur, i)),
                &format!("{}", f.size),
                32.0,
                &format!("Field {i} size"),
            ) && let Ok(x) = v.trim().parse::<f64>()
            {
                f.size = x;
                changed = true;
            }
            if ui.checkbox(&mut f.boxed, "").accessible_name(format!("Label field {i} boxed")).changed() {
                changed = true;
            }
            if icon_button(ui, Icon::Close, &format!("Remove field {i}")).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        fields.remove(i);
        changed = true;
    }
    if button(ui, t("sheets.add_field"), "Add label field").clicked() {
        fields.push(LabelField {
            field: "note".into(),
            anchor: [0.0, -300.0],
            size: 1.6,
            boxed: false,
            bold: false,
            prefix: String::new(),
        });
        changed = true;
    }
    if changed {
        up(s, json!({ "fields": fields }));
    }
    ui.horizontal(|ui| {
        let on = s.ui.plan_labels == Some(cur);
        let text = if on { t("sheets.plan_labels_off") } else { t("sheets.plan_labels_on") };
        if button(ui, text, "Labels in plan").clicked() {
            let v = if on { Value::Null } else { json!(cur) };
            let _ = s.run("ui.set_label_template", json!({ "template": v }));
        }
        if button(ui, t("sheets.delete_template"), "Delete label template").clicked() {
            let _ = s.run("label.delete", json!({ "template": cur }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use stagecraft_sheet::prim::{HAlign, VAlign};

    fn page() -> Page {
        let square = vec![[10.0, 10.0], [60.0, 10.0], [60.0, 60.0], [10.0, 60.0]];
        let path =
            Prim::Path { rings: vec![square], closed: true, pen: Some(Pen::solid(0.35)), fill: Some(Rgb(200, 0, 0)) };
        let text = Prim::Text {
            pos: [20.0, 30.0],
            text: "Bühne 1²".into(),
            size: 3.5,
            angle: 0.0,
            h: HAlign::Left,
            v: VAlign::Baseline,
            bold: false,
            color: Rgb::BLACK,
        };
        let clip = Prim::Clip { min: [0.0, 0.0], max: [100.0, 100.0], prims: vec![path.clone(), text.clone()] };
        Page { size: [420.0, 297.0], prims: vec![path, text, clip], viewports: Vec::new(), labels: Vec::new() }
    }

    fn aligned(prims: &[Prim], prep: &[Prep]) -> bool {
        prims.len() == prep.len()
            && prims.iter().zip(prep).all(|(p, q)| match (p, q) {
                (Prim::Path { .. }, Prep::Path { fill, .. }) => fill.as_ref().is_some_and(|(_, t)| t.len() == 2),
                (Prim::Text { .. }, Prep::Text(runs)) => runs.len() == 2,
                (Prim::Clip { prims, .. }, Prep::Clip(prep)) => aligned(prims, prep),
                _ => false,
            })
    }

    /// Shapes painted for the page with the paper's point `center` in the middle.
    fn shapes(c: &Composed, center: P2, scale: f64, zooming: bool) -> usize {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            if zooming {
                zoom::note_zoom(ui.ctx(), true);
            }
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
            let painter = ui.painter_at(rect);
            let cam = PaperCam { center, scale, rect };
            paint_page(&painter, &cam, c, None);
        });
        out.textures_delta.clear();
        out.shapes.len()
    }

    #[test]
    fn a_composed_page_is_prepared_once_and_painted_from_that() {
        let c = Composed::new(page());
        assert!(aligned(&c.prims, &c.prep), "fill triangles and text runs for every primitive");
        // On screen: fill, outline, two text runs, twice.
        let near = shapes(&c, [35.0, 35.0], 4.0, false);
        assert!(near >= 8, "{near} shapes");
        // Zooming gives the same shapes (glyphs from another size, scaled).
        assert_eq!(shapes(&c, [35.0, 35.0], 4.3, true), near);
        // Far away on the paper nothing reaches the screen, so nothing is painted.
        assert_eq!(shapes(&c, [400.0, 280.0], 40.0, false), 0);
    }
}
