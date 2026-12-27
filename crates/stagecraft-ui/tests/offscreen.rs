//! 3D images for `rendered` sheet viewports, rendered without a window.
//! Skips when the machine has no GPU adapter.

use serde_json::json;
use stagecraft_core::sheet::ViewKind;
use stagecraft_sheet::ImageData;
use stagecraft_ui::view3d::offscreen::Offscreen;

#[test]
fn rendered_viewports_get_images_and_are_cached() {
    let Some(mut off) = Offscreen::headless() else {
        eprintln!("skipped: no GPU");
        return;
    };
    let mut e = stagecraft_ui::demo::engine();
    if let Ok(path) = std::env::var("STAGECRAFT_DEMO_FILE") {
        e.execute("doc.save", json!({ "path": path })).unwrap();
    }
    let doc = e.doc().clone();
    let vp = doc
        .sheets
        .values()
        .flat_map(|s| s.viewports.clone())
        .find(|v| matches!(v.view, ViewKind::Rendered { .. }))
        .unwrap();
    let img = off.render(&doc, &vp).expect("an image");
    let ImageData::Rgba { width, height, pixels } = &img else { panic!("rgba") };
    // 180 × 120 mm at 200 dpi, as cropped: 160 × 110 mm.
    assert_eq!((*width, *height), (1260, 866));
    // Not blank: the model is drawn on white.
    let dark = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] < 200).count();
    assert!(dark > 10_000, "{dark} dark pixels");
    assert_eq!(off.renders, 1);
    off.render(&doc, &vp).unwrap();
    assert_eq!(off.renders, 1, "unchanged document: cached");
    // A sheet edit does not touch the model; moving an object does.
    let sheet = doc.sheets.values().next().unwrap().id;
    e.execute("sheet.update", json!({ "sheet": sheet, "name": "Renamed" })).unwrap();
    off.render(e.doc(), &vp).unwrap();
    assert_eq!(off.renders, 1);
    let any = e.doc().objects.values().find(|o| o.parent.is_none()).unwrap().id;
    e.execute("object.move", json!({ "ids": [any], "delta": [100, 0, 0] })).unwrap();
    off.render(e.doc(), &vp).unwrap();
    assert_eq!(off.renders, 2);
}

#[test]
fn viewports_that_hide_different_things_do_not_share_a_mesh() {
    let (Some(mut both), Some(mut alone)) = (Offscreen::headless(), Offscreen::headless()) else {
        eprintln!("skipped: no GPU");
        return;
    };
    let mut e = stagecraft_core::Engine::new();
    for (x, tag) in [(0, "a"), (3000, "b")] {
        e.execute("platform.create", json!({ "position": [x, 0, 0], "tags": [tag] })).unwrap();
    }
    e.execute("sheet.create", json!({ "number": "1" })).unwrap();
    let mut add = |hidden: &str| {
        let view = json!({ "type": "rendered", "eye": [1500, -9000, 5000], "target": [1500, 0, 0] });
        e.execute("viewport.create", json!({ "sheet": "1", "view": view, "hidden_tags": [hidden] })).unwrap();
    };
    add("a");
    add("b");
    let doc = e.doc();
    let vps = &doc.sheets.values().next().unwrap().viewports;
    let pixels = |i: ImageData| match i {
        ImageData::Rgba { pixels, .. } => pixels,
        _ => panic!("rgba"),
    };
    let first = pixels(both.render(doc, &vps[0]).unwrap());
    let second = pixels(both.render(doc, &vps[1]).unwrap());
    assert!(first != second, "the second viewport shows the other platform");
    assert!(second == pixels(alone.render(doc, &vps[1]).unwrap()), "as if it were rendered on its own");
}

#[test]
fn a_rendered_viewport_takes_a_focal_length_and_a_lens_shift() {
    let Some(mut off) = Offscreen::headless() else {
        eprintln!("skipped: no GPU");
        return;
    };
    let mut e = stagecraft_core::Engine::new();
    e.execute("platform.create", json!({ "position": [0, 0, 0] })).unwrap();
    e.execute("sheet.create", json!({ "number": "1" })).unwrap();
    // Dark pixels: how many, and their mean row from the top (0–1).
    let mut shot = |extra: serde_json::Value| {
        let mut view = json!({ "type": "rendered", "eye": [0, -9000, 1000], "target": [0, 0, 1000] });
        view.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let v = e.execute("viewport.create", json!({ "sheet": "1", "view": view })).unwrap();
        let id: stagecraft_core::Id = v["id"].as_str().unwrap().parse().unwrap();
        let vp = e.doc().sheets.values().next().unwrap().viewport(id).unwrap().clone();
        let ImageData::Rgba { width, height, pixels } = off.render(e.doc(), &vp).unwrap() else { panic!("rgba") };
        let rows: Vec<_> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] < 200)
            .map(|(i, _)| (i as u32 / width) as f64 / height as f64)
            .collect();
        (rows.len() as f64, rows.iter().sum::<f64>() / rows.len() as f64)
    };
    let normal = shot(json!({}));
    let same = shot(json!({ "fov": 40 }));
    let wide = shot(json!({ "fov": 80 }));
    let shifted = shot(json!({ "shift": [0, -0.2] }));
    assert_eq!(normal, same, "40 degrees is the default");
    assert!(wide.0 < normal.0 / 3.0, "{wide:?} {normal:?}");
    assert!((normal.1 - shifted.1 - 0.2).abs() < 0.01, "{shifted:?} {normal:?}");
    for bad in [json!({ "fov": 5 }), json!({ "shift": [0, 3] })] {
        let mut view = json!({ "type": "rendered" });
        view.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(e.execute("viewport.create", json!({ "sheet": "1", "view": view })).is_err(), "{bad}");
    }
}
