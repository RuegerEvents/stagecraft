//! The Quick Look preview written into every saved `.stagecraft`
//! ([`stagecraft_core::file::Preview`]): a PDF whose first page is the plan (vector,
//! fitted, underlays and title block left out) and whose second page is the 3D view
//! from the front right above, plus a PNG thumbnail of that view.
//!
//! The 3D image needs a GPU, so the caller passes a renderer ([`Render`]); without one
//! the PDF has the plan only and there is no thumbnail.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use stagecraft_core::file::{Preview, PreviewMaker};
use stagecraft_core::model::{Document, ObjectKind};
use stagecraft_core::sheet::{ViewKind, Viewport};
use uuid::Uuid;

use crate::compose::{Inputs, effective_crop, single_view_page};
use crate::prim::{ImageData, P2};

/// Renders a `rendered` viewport of a document to an image (the GUI's offscreen 3D).
pub type Render = dyn Fn(&Document, &Viewport) -> Option<ImageData> + Send + Sync;

/// Long side of a preview page, mm. The 3D image is rendered at 200 dpi of it.
pub const PAGE_LONG: f64 = 260.0;
/// Margin around the plan, mm.
const MARGIN: f64 = 8.0;
/// Longest side of the thumbnail, px (Finder asks for up to 512 pt at 2×).
pub const THUMB_PX: u32 = 1024;

/// A [`PreviewMaker`] with an optional 3D renderer.
pub struct Maker {
    render: Option<Arc<Render>>,
}

impl Maker {
    pub fn plan_only() -> Self {
        Self { render: None }
    }

    pub fn with_render(render: Arc<Render>) -> Self {
        Self { render: Some(render) }
    }
}

impl PreviewMaker for Maker {
    fn make(&self, doc: &Document) -> Option<Preview> {
        make(doc, self.render.as_deref())
    }
}

/// A viewport of `view` with everything at its default.
fn viewport(view: ViewKind, scale: f64, crop: Option<[P2; 2]>, position: P2) -> Viewport {
    Viewport {
        id: Uuid::new_v4(),
        name: String::new(),
        view,
        shot_asset: None,
        scale,
        crop,
        position,
        hidden_tags: Vec::new(),
        hidden_layers: Vec::new(),
        line_weights: BTreeMap::new(),
        hidden_lines: false,
        tag_lines: BTreeMap::new(),
        label_template: None,
        label_offsets: BTreeMap::new(),
        show_title: false,
        scale_bar: false,
        sketch_dimensions: true,
        reference_dimensions: true,
        dimension_tags: Vec::new(),
        dimension_names: false,
        underlays: false,
    }
}

/// Page size for content of aspect `w / h`: the long side [`PAGE_LONG`].
fn page_size(w: f64, h: f64) -> P2 {
    let a = (w / h.max(1e-9)).clamp(0.25, 4.0);
    if a >= 1.0 { [PAGE_LONG, PAGE_LONG / a] } else { [PAGE_LONG * a, PAGE_LONG] }
}

/// The preview of `doc`; `None` if it has nothing to show.
pub fn make(doc: &Document, render: Option<&Render>) -> Option<Preview> {
    let source = crate::default_source();
    let rasters = HashMap::new();
    let inputs = Inputs { source, rasters: &rasters };

    // Plan, fitted to what it shows, on a page of its aspect.
    let probe = viewport(ViewKind::Plan, 1.0, None, [0.0, 0.0]);
    let crop = effective_crop(doc, &probe, source)?;
    let (cw, ch) = (crop[1][0] - crop[0][0], crop[1][1] - crop[0][1]);
    let size = page_size(cw, ch);
    let size = [size[0] + 2.0 * MARGIN, size[1] + 2.0 * MARGIN];
    let scale = (cw / (size[0] - 2.0 * MARGIN)).max(ch / (size[1] - 2.0 * MARGIN)).max(1e-6);
    let plan = viewport(ViewKind::Plan, scale, Some(crop), [size[0] / 2.0, size[1] / 2.0]);
    let mut pages = vec![single_view_page(doc, &plan, size, &inputs)?];

    // 3D from the front right above, without what covers the house or is no geometry.
    let mut thumbnail = None;
    if let Some(render) = render {
        let mut d3 = doc.clone();
        let hide: Vec<_> = d3
            .objects
            .iter()
            .filter(|(_, o)| {
                matches!(o.kind, ObjectKind::Ceiling { .. } | ObjectKind::Underlay { .. } | ObjectKind::Note { .. })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in hide {
            d3.objects.remove(&id);
        }
        let [w, h] = [size[0] - 2.0 * MARGIN, size[1] - 2.0 * MARGIN];
        let vp = viewport(
            ViewKind::Rendered { eye: None, target: None, fov: None, shift: None },
            1.0,
            Some([[-w / 2.0, -h / 2.0], [w / 2.0, h / 2.0]]),
            [size[0] / 2.0, size[1] / 2.0],
        );
        if let Some(img) = render(&d3, &vp) {
            thumbnail = thumbnail_png(&img);
            let rasters = HashMap::from([(vp.id, img)]);
            let inputs = Inputs { source, rasters: &rasters };
            if let Some(p) = single_view_page(&d3, &vp, size, &inputs) {
                pages.push(p);
            }
        }
    }
    let title = if doc.meta.project.is_empty() { "StageCraft".to_owned() } else { doc.meta.project.clone() };
    let pdf = crate::render::pdf(&pages, &title).ok()?;
    Some(Preview { pdf, thumbnail })
}

/// The image scaled down to at most [`THUMB_PX`] (box filter), as PNG.
pub fn thumbnail_png(img: &ImageData) -> Option<Vec<u8>> {
    let ImageData::Rgba { width, height, pixels } = img else {
        return match img {
            ImageData::Encoded(b) if b.starts_with(b"\x89PNG") => Some(b.as_ref().clone()),
            _ => None,
        };
    };
    let (w, h) = (*width as usize, *height as usize);
    // Cut the white around the model (the 3D fit leaves room), keeping a small margin.
    let ink = |x: usize, y: usize| pixels[(y * w + x) * 4..][..3].iter().any(|&c| c < 245);
    let rows: Vec<usize> = (0..h).filter(|&y| (0..w).any(|x| ink(x, y))).collect();
    let cols: Vec<usize> = (0..w).filter(|&x| rows.iter().any(|&y| ink(x, y))).collect();
    let (x0, x1, y0, y1) = match (rows.first(), rows.last(), cols.first(), cols.last()) {
        (Some(&y0), Some(&y1), Some(&x0), Some(&x1)) => {
            let pad = ((x1 - x0).max(y1 - y0) as f64 * 0.04) as usize;
            (x0.saturating_sub(pad), (x1 + pad + 1).min(w), y0.saturating_sub(pad), (y1 + pad + 1).min(h))
        }
        _ => (0, w, 0, h),
    };
    let (cw, ch) = (x1 - x0, y1 - y0);
    let k = (cw.max(ch) as u32).div_ceil(THUMB_PX).max(1) as usize;
    let (tw, th) = (cw / k, ch / k);
    if tw == 0 || th == 0 {
        return None;
    }
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        for x in 0..tw {
            let mut acc = [0u32; 4];
            for dy in 0..k {
                for dx in 0..k {
                    let i = ((y0 + y * k + dy) * w + x0 + x * k + dx) * 4;
                    for c in 0..4 {
                        acc[c] += pixels[i + c] as u32;
                    }
                }
            }
            let o = (y * tw + x) * 4;
            for c in 0..4 {
                out[o + c] = (acc[c] / (k * k) as u32) as u8;
            }
        }
    }
    let mut png = Vec::new();
    {
        let mut e = png::Encoder::new(&mut png, tw as u32, th as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().ok()?;
        wr.write_image_data(&out).ok()?;
    }
    Some(png)
}
