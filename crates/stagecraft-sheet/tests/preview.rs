//! The Quick Look preview saved into `.stagecraft` files.

use std::io::Read;
use std::sync::Arc;

use serde_json::{Value, json};
use stagecraft_core::Engine;
use stagecraft_core::file::{PREVIEW_ENTRY, THUMBNAIL_ENTRY};
use stagecraft_sheet::ImageData;
use stagecraft_sheet::preview;

fn run(e: &mut Engine, name: &str, args: Value) -> Value {
    e.execute(name, args).unwrap_or_else(|err| panic!("{name} failed: {err}"))
}

fn stage() -> Engine {
    stagecraft_sheet::install();
    let mut e = Engine::new();
    run(&mut e, "floor.create", json!({ "outline": [[-6000, 0], [6000, 0], [6000, 8000], [-6000, 8000]] }));
    run(&mut e, "platform.create", json!({ "position": [0, 5000, 0], "width": 4000, "depth": 2000, "height": 600 }));
    e
}

/// Entry `name` of the zip at `path`, and whether it is stored uncompressed.
fn entry(path: &std::path::Path, name: &str) -> Option<(Vec<u8>, bool)> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut f = z.by_name(name).ok()?;
    let stored = f.compression() == zip::CompressionMethod::Stored;
    let mut v = Vec::new();
    f.read_to_end(&mut v).unwrap();
    Some((v, stored))
}

fn pdf_pages(bytes: &[u8]) -> usize {
    lopdf::Document::load_mem(bytes).unwrap().get_pages().len()
}

#[test]
fn a_save_embeds_the_plan_as_an_uncompressed_pdf_that_loading_ignores() {
    let mut e = stage();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("show.stagecraft");
    run(&mut e, "doc.save", json!({ "path": path }));
    let (pdf, stored) = entry(&path, PREVIEW_ENTRY).expect("preview.pdf in the file");
    assert!(stored, "Quick Look reads the entry without inflating");
    assert_eq!(pdf_pages(&pdf), 1, "no GPU here: the plan only");
    assert!(entry(&path, THUMBNAIL_ENTRY).is_none());
    let back = stagecraft_core::file::load(&path).unwrap();
    assert_eq!(back.objects.len(), e.doc().objects.len());
}

#[test]
fn an_autosave_has_no_preview() {
    let e = stage();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auto.stagecraft");
    stagecraft_core::file::save_with(e.doc(), &path, None).unwrap();
    assert!(entry(&path, PREVIEW_ENTRY).is_none());
}

#[test]
fn with_a_renderer_the_preview_has_a_3d_page_and_a_cropped_thumbnail() {
    let e = stage();
    // A white image with a dark square in the middle stands in for the GPU.
    let render: Arc<preview::Render> = Arc::new(|_, _| {
        let (w, h) = (2000u32, 1500u32);
        let mut px = vec![255u8; (w * h * 4) as usize];
        for y in 600..900 {
            for x in 800..1200 {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 3].copy_from_slice(&[40, 40, 40]);
            }
        }
        Some(ImageData::Rgba { width: w, height: h, pixels: Arc::new(px) })
    });
    let p = preview::make(e.doc(), Some(render.as_ref())).expect("a preview");
    assert_eq!(pdf_pages(&p.pdf), 2);
    let png = p.thumbnail.expect("a thumbnail");
    let d = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
    let (w, h) = (d.info().width, d.info().height);
    // The 400 × 300 square plus 4 % margin, not the white around it.
    assert!((410..=440).contains(&w) && (310..=340).contains(&h), "{w} × {h}");
}
