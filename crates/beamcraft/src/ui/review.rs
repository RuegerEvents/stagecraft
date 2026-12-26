//! Reproducible, offline shots and GPU-complete frame times on a local MVR.
use super::*;
use std::path::PathBuf;
use std::time::Instant;

#[test]
#[ignore = "native GPU and optional BEAMCRAFT_RIG"]
fn review_rig() {
    let Some(path) = std::env::var_os("BEAMCRAFT_RIG") else { return };
    let mut rig = Session::demo();
    rig.open(&PathBuf::from(path)).unwrap();
    let dir = std::env::var_os("BEAMCRAFT_SCREENS").map(PathBuf::from);
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let device = rs.device.clone();
    println!("{}, {} fixtures, floor {}, deck {:?}", rs.adapter.get_info().name, rig.units.len(), rig.floor, rig.deck);
    println!("Textures {}. Bounds {:?} to {:?}", rig.pictures.pixels.len(), rig.low, rig.high);
    let mut names = std::collections::BTreeSet::new();
    for u in &rig.units {
        if let Some(d) = &u.device
            && names.insert(d.file.fixture.name.clone())
        {
            let state = d.state();
            println!(
                "{} {} beams, {:.0} lm, first {:?} ",
                d.file.fixture.name,
                state.beams.len(),
                state.beams.iter().map(|b| b.flux_lm * b.intensity).sum::<f32>(),
                state.beams.first().map(|b| (b.angle_deg, b.field_deg, b.color))
            );
        }
    }
    if let Some(path) = std::env::var_os("BEAMCRAFT_LEVELS") {
        let levels: std::collections::BTreeMap<String, std::collections::BTreeMap<usize, u32>> =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for u in &mut rig.units {
            if let Some(d) = &mut u.device
                && let Some(changes) = levels.get(&u.uuid.to_string()).or_else(|| levels.get(&u.fid))
            {
                for (&index, &value) in changes {
                    d.set(index, value).unwrap();
                }
            }
        }
    }
    rig.preview.speed = 0.;
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let rig = Arc::new(Mutex::new(rig));
    let app = App::new(egui::Context::default(), rs, rig.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1936., 1096.))
        .renderer(renderer)
        .build_ui_state(
            |ui, a: &mut App| {
                let s = a.session.clone();
                a.view(ui, &mut s.lock().unwrap(), false)
            },
            app,
        );
    h.step();
    let t = &h.state().texture.as_ref().unwrap().0;
    println!("Viewport {} x {}", t.color.width(), t.color.height());
    let mut capture = |name: &str, mode: Mode, which: &str, pitch: f32, mirror: bool, bench: bool| {
        {
            let mut s = rig.lock().unwrap();
            s.preview.mode = mode;
            s.preview.reflections = if mirror { lighting_renderer::Settings::default().reflections } else { 0. };
            for u in &mut s.units {
                u.hidden = !which.is_empty() && !u.name.contains(which);
            }
            s.revision += 1;
        }
        h.step();
        let orbit = &mut h.state_mut().orbit;
        orbit.pitch = pitch;
        if name.starts_with("Close")
            && let Some(u) = rig.lock().unwrap().units.iter().find(|u| !u.hidden)
        {
            orbit.center = u.world.w_axis.truncate() - Vec3::Z * 120.;
            orbit.distance = 1650.;
        }
        if name == "Inside" {
            orbit.distance *= 0.43;
            orbit.yaw = -1.24;
        }
        if name == "Top" {
            orbit.distance *= 1.24;
        }
        h.state_mut().renderer.phase = 0.;
        h.step();
        if let Some(dir) = &dir {
            h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
        }
        if bench {
            let mut ms = vec![];
            for frame in 0..35 {
                h.state_mut().renderer.phase = frame as f32 * 0.01;
                let start = Instant::now();
                h.step();
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                if frame >= 5 {
                    ms.push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            ms.sort_by(f64::total_cmp);
            println!("{name}: {:.2} ms median, {:.2} ms p95", ms[15], ms[28]);
        }
    };
    if std::env::var_os("BEAMCRAFT_ROOM").is_some() {
        for (name, amount) in [("House", 0.86), ("Stage", 0.32), ("Show", 0.14)] {
            {
                let mut s = rig.lock().unwrap();
                s.preview.mode = Mode::Studio;
                s.preview.ambient = amount;
                if let Ok(settings) = std::env::var("BEAMCRAFT_ROOM_SETTINGS") {
                    fixturecraft::update_preview(&mut s.preview, &serde_json::from_str(&settings).unwrap()).unwrap();
                }
                s.preview.speed = 0.;
                s.selected = None;
            }
            h.state_mut().stage_view = true;
            h.step();
            if name == "Show" {
                let mut times = vec![];
                for index in 0..35 {
                    h.state_mut().renderer.phase = index as f32 * 0.01;
                    let begin = Instant::now();
                    h.step();
                    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    if index >= 5 {
                        times.push(begin.elapsed().as_secs_f64() * 1000.);
                    }
                }
                times.sort_by(f64::total_cmp);
                println!("Room median {:.2} ms, p95 {:.2} ms", times[15], times[28]);
                h.state_mut().renderer.phase = 0.;
                h.step();
            }
            if let Some(dir) = &dir {
                h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
            }
        }
        return;
    }
    capture("Focus", Mode::Focus, "", 0.21, false, true);
    capture("FocusBelow", Mode::Focus, "", -0.34, false, false);
    capture("FocusTitan", Mode::Focus, "Titan Tube", 0.15, false, false);
    capture("FocusBars", Mode::Focus, "T-PIX", 0.21, false, false);
    capture("CloseFocusTube", Mode::Focus, "Titan Tube", -0.65, false, false);
    capture("Studio", Mode::Studio, "", 0.21, true, true);
    capture("Side", Mode::Studio, "", 0.032, true, false);
    capture("Matte", Mode::Studio, "", 0.21, false, false);
    capture("Below", Mode::Studio, "", -0.34, false, false);
    capture("Titan", Mode::Studio, "Titan Tube", 0.15, false, false);
    capture("Spots", Mode::Studio, "Auro", 0.21, false, false);
    capture("Bars", Mode::Studio, "T-PIX", 0.21, false, false);
    capture("Live", Mode::Live, "", 0.21, true, true);
    capture("Top", Mode::Studio, "", 1.26, true, false);
    capture("Inside", Mode::Studio, "", 0.11, true, true);
    capture("CloseTube", Mode::Studio, "Titan Tube", -0.65, false, false);
    capture("CloseStrobe", Mode::Studio, "Strobe ABL", -0.53, false, false);
    capture("CloseBar", Mode::Studio, "T-PIX", -0.37, false, false);
    capture("TitanLive", Mode::Live, "Titan Tube", 0.15, false, false);
    // Every head moves, so no shadow map can be reused.
    capture("Moving", Mode::Studio, "", 0.21, true, false);
    let mut ms = vec![];
    for frame in 0..35 {
        for d in rig.lock().unwrap().units.iter_mut().filter_map(|u| u.device.as_mut()) {
            for i in 0..d.runtime.channels.len() {
                if matches!(d.runtime.channels[i].patch.attribute.as_str(), "Pan" | "Tilt") {
                    let max = d.runtime.channels[i].max;
                    d.set(i, max / 2 + max / 400 * frame).unwrap();
                }
            }
        }
        let start = Instant::now();
        h.step();
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        if frame >= 5 {
            ms.push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    ms.sort_by(f64::total_cmp);
    println!("Moving: {:.2} ms median, {:.2} ms p95", ms[15], ms[28]);
}

#[test]
#[ignore = "native wgpu adapter"]
fn opaque_deck_and_throw() {
    use glam::Mat4;
    use stagecraft_gdtf::{PrimitiveType, models::primitives::primitive};
    let mut scene = Session::demo();
    scene.units.truncate(1);
    scene.units[0].device = Some(fixturecraft::Session::demo());
    scene.selected = None;
    scene.scenery = vec![crate::rig::Scenery {
        surface: Default::default(),
        paint: vec![],
        mesh: primitive(&PrimitiveType::Cube, Vec3::new(12000., 12000., 160.)),
        placements: vec![Mat4::from_translation(Vec3::NEG_Z * 80.)],
    }];
    scene.floor = -162.;
    scene.deck = Some(0.);
    scene.preview.mode = Mode::Studio;
    scene.preview.shadows = false;
    scene.preview.reflections = 0.;
    scene.preview.glare = 0.;
    scene.preview.speed = 0.;
    scene.preview.haze = 0.;
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let session = Arc::new(Mutex::new(scene));
    let app = App::new(egui::Context::default(), rs, session.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(656., 436.))
        .renderer(renderer)
        .build_ui_state(
            |ui, a: &mut App| {
                let s = a.session.clone();
                a.view(ui, &mut s.lock().unwrap(), false)
            },
            app,
        );
    h.step();
    let mut shot = |height: f32, pitch: f32, dimmer: u32, ev: f32| {
        let orbit = &mut h.state_mut().orbit;
        orbit.center = Vec3::ZERO;
        orbit.pitch = pitch;
        orbit.distance = 1900.;
        {
            let mut s = session.lock().unwrap();
            s.preview.exposure_ev = ev;
            s.units[0].world = Mat4::from_translation(Vec3::Z * height);
            s.units[0].device.as_mut().unwrap().set(2, dimmer).unwrap();
        }
        h.step();
        h.render().unwrap()
    };
    let green = |frame: &image::RgbaImage| frame.get_pixel(328, 218)[1];
    for mode in [Mode::Studio, Mode::Live, Mode::Focus] {
        session.lock().unwrap().preview.mode = mode;
        let [near, mid, far] = [3000., 6000., 12000.].map(|z| green(&shot(z, 1., 255, 0.)));
        println!("{mode:?} deck green at 3/6/12 m: {near}, {mid}, {far}");
        assert!(near > mid + 10 && mid > far + 10);
        assert!(green(&shot(6000., 1., 255, -1.)) < mid);
        // Include the entire beam boundary, where the underside used to
        // show bright rings in the gap between the mesh and the grid.
        let on = shot(3000., -0.8, 255, 0.);
        let off = shot(3000., -0.8, 0, 0.);
        assert!(on == off, "{mode:?} light leaked through the underside");
        if mode == Mode::Focus {
            let clear = shot(3000., 1., 255, 0.);
            session.lock().unwrap().preview.haze = 1.;
            assert!(clear == shot(3000., 1., 255, 0.), "Focus must ignore the atmosphere");
        }
    }
    // A material must filter projected light independently of the room setting.
    {
        let mut s = session.lock().unwrap();
        s.preview.ambient = 0.;
        s.preview.haze = 0.;
        s.preview.mode = Mode::Studio;
        let deck = &mut s.scenery[0];
        deck.paint = vec![
            lighting_renderer::Paint { color: [0.5, 0.02, 0.02], ..Default::default() };
            deck.mesh.positions.len()
        ];
        s.revision += 1;
    }
    shot(6000., 1., 255, 0.);
    let painted = shot(6000., 1., 255, 0.);
    let p = painted.get_pixel(328, 218);
    assert!(p[0] > p[1] + 30, "Red deck should tint the white spot: {p:?}");
    let dark = shot(6000., 1., 0, 0.);
    let before = session.lock().unwrap().units[0].device.as_ref().unwrap().frame.clone();
    session.lock().unwrap().execute("fixture_preview", &serde_json::json!({"ambient":0.95})).unwrap();
    let house = shot(6000., 1., 0, 0.);
    assert!(house.get_pixel(328, 218)[0] > dark.get_pixel(328, 218)[0] + 35);
    assert_eq!(session.lock().unwrap().units[0].device.as_ref().unwrap().frame, before);
}

/// The cheaper frames shown in motion must not differ visibly from the view at rest.
#[test]
#[ignore = "native wgpu adapter and optional BEAMCRAFT_RIG"]
fn motion_matches_the_view_at_rest() {
    let mut scene = Session::optics_demo();
    if let Some(path) = std::env::var_os("BEAMCRAFT_RIG") {
        scene.open(&PathBuf::from(path)).unwrap();
        for d in scene.units.iter_mut().filter_map(|u| u.device.as_mut()) {
            for i in 0..d.runtime.channels.len() {
                let ch = &d.runtime.channels[i];
                let level = match ch.patch.attribute.as_str() {
                    "Dimmer" => Some(ch.max),
                    "Shutter1" => ch.shutter_level(true),
                    _ => None,
                };
                if let Some(level) = level {
                    d.set(i, level).unwrap();
                }
            }
        }
    }
    // Stand still, so that both frames show the same moment.
    for d in scene.units.iter_mut().filter_map(|u| u.device.as_mut()) {
        for i in 0..d.runtime.channels.len() {
            let ch = &d.runtime.channels[i];
            let raw = ch.read(&d.breaks()).unwrap();
            let still = if ch.active_attribute(raw).ends_with("WheelSpin") { 0 } else { ch.default };
            if ch.patch.attribute.ends_with("PosRotate") || ch.active_attribute(raw).ends_with("WheelSpin") {
                d.set(i, still).unwrap();
            }
        }
    }
    scene.preview.mode = Mode::Studio;
    scene.preview.speed = 0.;
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let session = Arc::new(Mutex::new(scene));
    let app = App::new(egui::Context::default(), rs, session.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1280., 720.))
        .renderer(renderer)
        .build_ui_state(
            |ui, a: &mut App| {
                let s = a.session.clone();
                a.view(ui, &mut s.lock().unwrap(), false)
            },
            app,
        );
    h.step();
    h.state_mut().orbit.distance *= 0.7;
    h.step();
    assert_eq!(h.state().refinement.count, 0);
    let moving = h.render().unwrap();
    for _ in 0..40 {
        h.step();
    }
    assert_eq!(h.state().refinement.count, export::Quality::Offline.samples());
    let rest = h.render().unwrap();
    if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
        moving.save(PathBuf::from(&dir).join("InMotion.png")).unwrap();
        rest.save(PathBuf::from(&dir).join("AtRest.png")).unwrap();
    }
    let (mut sum, mut visible) = (0u64, 0);
    for (a, b) in moving.pixels().zip(rest.pixels()) {
        let d = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
        sum += u64::from(d);
        visible += u32::from(d > 25);
    }
    let pixels = moving.width() * moving.height();
    let (mean, visible) = (sum as f64 / f64::from(pixels), f64::from(visible) / f64::from(pixels));
    println!("Motion differs by {mean:.2}/255 on average and visibly in {:.2} % of the pixels", visible * 100.);
    assert!(mean < 1.5 && visible < 0.02);
}

#[test]
#[ignore = "native wgpu adapter"]
fn projected_optics() {
    let mut scene = Session::optics_demo();
    scene.preview.speed = 0.;
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let session = Arc::new(Mutex::new(scene));
    let app = App::new(egui::Context::default(), rs, session.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1280., 820.))
        .renderer(renderer)
        .build_ui_state(
            |ui, a: &mut App| {
                let s = a.session.clone();
                a.view(ui, &mut s.lock().unwrap(), false)
            },
            app,
        );
    h.step();
    let mut shot = |label: &str, mode: Mode, index: u8, prism: u8, frost: u8, focus: u8| {
        {
            let mut s = session.lock().unwrap();
            s.preview.mode = mode;
            if label != "Optics" {
                s.preview.haze = 0.;
                s.preview.glare = 0.;
                s.preview.reflections = 0.;
                for (i, u) in s.units.iter_mut().enumerate() {
                    let d = u.device.as_mut().unwrap();
                    if i == 2 {
                        d.frame[0][17] = if label.ends_with("-wheel") { 255 } else { 190 };
                        d.frame[0][18..23].copy_from_slice(&[index, 128, prism, 128, frost]);
                        d.frame[0][24] = focus;
                    } else {
                        u.hidden = true;
                    }
                }
                s.revision += 1;
            }
        }
        h.step();
        if label != "Optics" {
            let orbit = &mut h.state_mut().orbit;
            orbit.pitch = 1.26;
            orbit.distance = 8500.;
            orbit.center = Vec3::new(0., -700., 450.);
            h.step();
        }
        let image = h.render().unwrap();
        if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
            image.save(std::path::Path::new(&dir).join(format!("{label}.png"))).unwrap();
        }
        image
    };
    // The deck is about 5 m from the lens, close to level 86.
    shot("Optics", Mode::Studio, 0, 0, 0, 86);
    for mode in [Mode::Focus, Mode::Live, Mode::Studio] {
        let indexed = shot(&format!("{mode:?}-indexed"), mode, 0, 0, 0, 86);
        let turned = shot(&format!("{mode:?}-turned"), mode, 32, 0, 0, 86);
        let split = shot(&format!("{mode:?}-split"), mode, 32, 180, 0, 86);
        let soft = shot(&format!("{mode:?}-soft"), mode, 32, 180, 255, 86);
        let wheel = shot(&format!("{mode:?}-wheel"), mode, 0, 0, 0, 86);
        let delta = |a: &image::RgbaImage, b: &image::RgbaImage| {
            a.pixels().zip(b.pixels()).filter(|(x, y)| x[0].abs_diff(y[0]) > 25).count()
        };
        assert!(delta(&indexed, &wheel) > 200, "{mode:?} wheel did not change");
        assert!(delta(&indexed, &turned) > 200, "{mode:?} gobo failed to turn");
        assert!(delta(&turned, &split) > 500, "{mode:?} prism did not split");
        assert!(delta(&split, &soft) > 500, "{mode:?} frost had no effect");
        let near = shot(&format!("{mode:?}-near"), mode, 0, 0, 0, 0);
        let far = shot(&format!("{mode:?}-far"), mode, 0, 0, 0, 255);
        for (name, image) in [("near", near), ("far", far)] {
            let changed = delta(&indexed, &image);
            println!("{mode:?} {name} focus changes {changed} pixels");
            assert!(if mode == Mode::Focus { changed == 0 } else { changed > 200 }, "{mode:?} {name} focus");
        }
    }
}

#[test]
#[ignore = "native wgpu adapter"]
fn independent_fill_bloom_flare_and_materials() {
    use serde_json::json;
    let mut scene = Session::demo();
    scene.selected = None;
    scene.preview.speed = 0.;
    let deck = scene.scenery.iter().position(|m| m.surface.name.contains("Deck")).unwrap();
    let key = scene.scenery[deck].surface.key.clone();
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let session = Arc::new(Mutex::new(scene));
    let app = App::new(egui::Context::default(), rs, session.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1040., 684.))
        .renderer(renderer)
        .build_ui_state(
            |ui, a: &mut App| {
                let s = a.session.clone();
                a.view(ui, &mut s.lock().unwrap(), false)
            },
            app,
        );
    h.step();
    let mut shot = |params| {
        session.lock().unwrap().execute("fixture_preview", &params).unwrap();
        h.step();
        h.render().unwrap()
    };
    let delta = |a: &image::RgbaImage, b: &image::RgbaImage| {
        a.pixels().zip(b.pixels()).filter(|(x, y)| (0..3).any(|i| x[i].abs_diff(y[i]) > 4)).count()
    };
    let plain = shot(json!({"mode":"studio","ambient":0.02,"exposure_ev":2.,"bloom":0,"flare":0,"fill":0,"haze":0}));
    let fill = shot(json!({"fill":1}));
    let bloom = shot(json!({"fill":0,"bloom":1}));
    let flare = shot(json!({"bloom":0,"flare":1}));
    for (name, frame) in [("fill", &fill), ("bloom", &bloom), ("flare", &flare)] {
        assert!(delta(&plain, frame) > 40, "{name} missing");
        assert!(frame.pixels().filter(|p| p[0] > 80).count() > 200, "{name} erased the scene");
    }
    assert!(delta(&bloom, &flare) > 100);
    session
        .lock()
        .unwrap()
        .execute("rig_set_material", &json!({"key":key,"color":[15,150,15],"metallic":0.3}))
        .unwrap();
    let changed = shot(json!({"flare":0}));
    assert!(delta(&plain, &changed) > 500);
    session.lock().unwrap().execute("rig_set_material", &json!({"key":key,"reset":true})).unwrap();
    assert!(shot(json!({})) == plain);
    let focus = shot(json!({"mode":"focus"}));
    assert!(shot(json!({"fill":1,"flare":1,"bloom":1})) == focus);
}

#[test]
#[ignore = "native wgpu adapter"]
fn rehearsal_panels() {
    use egui_kittest::kittest::Queryable;
    use serde_json::json;
    let mut scene = Session::demo();
    scene.preview.speed = 0.;
    if let Some(path) = std::env::var_os("BEAMCRAFT_RIG") {
        scene.open(&PathBuf::from(path)).unwrap();
        scene.preview.speed = 0.;
    }
    scene.execute("look_store", &json!({"name":"Opening"})).unwrap();
    scene.execute("camera_store", &json!({"name":"Centre"})).unwrap();
    scene.show.takes.insert("Desk".into(), Arc::new(crate::take::tests::dimmer_ramp()));
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let session = Arc::new(Mutex::new(scene));
    let app = App::new(egui::Context::default(), rs, session.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_max_steps(14)
        .with_size(egui::vec2(1380., 850.))
        .renderer(renderer)
        .build_ui_state(|ui, a: &mut App| a.show(ui), app);
    h.run();
    for (tab, name) in [("Looks", "Opening"), ("Views", "Centre"), ("Stage", "Person"), ("Takes", "Desk")] {
        h.get_by_label(tab).click();
        h.run();
        h.get_by_label(name);
        if tab == "Stage" {
            h.get_by_label("Person").click();
            h.run();
            assert_eq!(session.lock().unwrap().show.items.len(), 1);
        }
        if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
            h.render().unwrap().save(PathBuf::from(dir).join(format!("{tab}.png"))).unwrap();
        }
    }

    let save = |h: &mut egui_kittest::Harness<'_, App>, name: &str| {
        if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
            h.render().unwrap().save(PathBuf::from(dir).join(name)).unwrap();
        }
    };
    // From a take: its length and recorded camera are set, then the time is measured.
    h.get_by_label("Export MP4…").click();
    h.run_steps(4);
    h.get_by_role_and_label(egui::Role::ComboBox, "Camera");
    for _ in 0..400 {
        h.step();
        if session.lock().unwrap().video.status()["estimate"]["state"] == "ready" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.run_steps(3);
    h.get_by_label_contains("Render time: about");
    save(&mut h, "ExportTake.png");
    h.get_by_label("Views").click();
    h.run_steps(4);
    h.get_by_label("Project").click();
    h.run_steps(4);
    save(&mut h, "Menu.png");
    h.get_by_label("Save project…");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    h.state_mut().rehearsal.show_looks();
    h.run_steps(4);
    h.get_by_label("Loop tracks");
    h.get_by_label("Looks (0)").click();
    h.run_steps(20);
    h.get_by_label("Select all").click();
    h.run_steps(4);
    let count = session.lock().unwrap().show.looks.names().len();
    h.get_by_label(&format!("Looks ({count})"));
    save(&mut h, "Export.png");
}

#[test]
#[ignore = "native wgpu adapter"]
fn deck_blocks_unmapped_beams_only_inside_its_footprint() {
    use glam::Mat4;
    use stagecraft_gdtf::{PrimitiveType, models::primitives::primitive};
    let mut scene = Session::demo();
    scene.units.truncate(1);
    let lamp = &mut scene.units[0];
    lamp.world = Mat4::from_translation(Vec3::Z * 5000.);
    lamp.device = Some(fixturecraft::Session::demo());
    lamp.device.as_mut().unwrap().set(2, 255).unwrap();
    scene.floor = 0.;
    scene.deck = Some(2500.);
    scene.preview.shadows = false;
    scene.preview.glare = 0.;
    scene.preview.ambient = 0.;
    scene.preview.fill = 0.;
    scene.preview.haze = 0.;
    scene.preview.reflections = 0.;
    scene.scenery = vec![crate::rig::Scenery {
        surface: Default::default(),
        paint: vec![],
        mesh: primitive(&PrimitiveType::Cube, Vec3::new(2200., 2200., 100.)),
        placements: vec![Mat4::from_translation(Vec3::Z * 2450.)],
    }];
    scene.show.current =
        Some(stagecraft_mvr::link::Camera { target: [0.; 3], yaw: -90., pitch: 18., distance: 5000., fov: 36. });
    let green = |s: &Session| export::pixels(s, 320, 180, false).unwrap()[(90 * 320 + 160) * 4 + 1];
    for mode in [Mode::Live, Mode::Studio, Mode::Focus] {
        scene.preview.mode = mode;
        scene.scenery[0].placements[0].w_axis.x = 0.;
        let blocked = green(&scene);
        scene.scenery[0].placements[0].w_axis.x = 3500.;
        let open = green(&scene);
        assert!(open > blocked.saturating_add(20), "{mode:?}: blocked {blocked}, open {open}");
    }
}

#[test]
#[ignore = "GPU and optional BEAMCRAFT_RIG"]
fn fixture_desk_review() {
    let Some(path) = std::env::var_os("BEAMCRAFT_RIG") else { return };
    let mut rig = Session::demo();
    rig.open(&PathBuf::from(path)).unwrap();
    rig.preview.speed = 0.;
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let rig = Arc::new(Mutex::new(rig));
    let app = App::new(egui::Context::default(), rs, rig.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1440., 900.))
        .renderer(renderer)
        .build_ui_state(|ui, a: &mut App| a.show(ui), app);
    use egui_kittest::kittest::Queryable;
    h.run_steps(4);
    h.get_by_role_and_label(egui::Role::Tab, "Scene").click();
    h.run_steps(4);
    let initial = h.state().view_rect;
    for ev in [-4., -1.5, 0., 4.] {
        rig.lock().unwrap().preview.exposure_ev = ev;
        h.run_steps(3);
        assert_eq!(h.state().view_rect, initial);
    }
    rig.lock().unwrap().preview.exposure_ev = 0.;
    h.get_by_label("Select all").click();
    h.run_steps(3);
    assert!(h.state().selection.multiple());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(rig.lock().unwrap().selected.is_none());
    let mut profiles = std::collections::BTreeSet::new();
    let count = rig.lock().unwrap().units.len();
    for i in 0..count {
        {
            let mut s = rig.lock().unwrap();
            let Some(d) = &s.units[i].device else { continue };
            if !profiles.insert(d.file.fixture.name.clone()) {
                continue;
            }
            println!(
                "{} {:?}",
                d.file.fixture.name,
                d.runtime
                    .channels
                    .iter()
                    .map(|c| (&c.patch.attribute, c.default, c.color_slots().count(), c.shutter_level(true)))
                    .collect::<Vec<_>>()
            );
            s.selected = Some(i);
        }
        h.run_steps(4);
        if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
            h.render().unwrap().save(PathBuf::from(dir).join(format!("desk-{i}.png"))).unwrap();
        }
    }
}

#[test]
#[ignore = "native GPU"]
fn studio_refines_and_restarts_after_camera_and_light_changes() {
    let mut rig = Session::demo();
    if let Some(path) = std::env::var_os("BEAMCRAFT_RIG") {
        rig.open(&PathBuf::from(path)).unwrap();
    }
    rig.preview.speed = 0.;
    rig.preview.mode = Mode::Studio;
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let rig = Arc::new(Mutex::new(rig));
    let app = App::new(egui::Context::default(), rs, rig.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(916., 696.))
        .with_step_dt(1. / 60.)
        .renderer(renderer)
        .build_ui_state(
            |ui, a: &mut App| {
                let s = a.session.clone();
                a.view(ui, &mut s.lock().unwrap(), false);
            },
            app,
        );
    let assert_studio_frame = |app: &App| {
        assert_eq!(app.renderer.settings.mode, Mode::Studio);
        assert_eq!(app.renderer.effects.counts[2..], [0., 0.5], "motion takes the short integration");
        assert_eq!(app.renderer.jitter, glam::Vec2::ZERO);
        assert_eq!(app.refinement.count, 0);
    };
    // Step to the first subpixel sample, then to the finished picture.
    let settle = |h: &mut egui_kittest::Harness<'_, App>| {
        for _ in 0..28 {
            h.step();
            if h.state().refinement.count == 1 {
                assert_eq!(h.state().renderer.effects.counts[2], 1., "a view at rest gets the full integration");
                h.run_steps(8);
                return;
            }
        }
        panic!("the view did not settle");
    };
    h.step();
    assert_studio_frame(h.state());
    settle(&mut h);
    assert_eq!(h.state().refinement.count, 4);
    let image = h.render().unwrap();
    if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
        image.save(PathBuf::from(dir).join("studio-idle.png")).unwrap();
    }
    h.step();
    assert_eq!(image, h.render().unwrap());
    h.hover_at(h.state().view_rect.center());
    h.event(egui::Event::Zoom(1.1));
    h.run_steps(2);
    assert_studio_frame(h.state());
    settle(&mut h);
    assert_eq!(h.state().refinement.count, 4);
    let zoomed = h.render().unwrap();
    assert!(image != zoomed);
    let look = serde_json::json!({"name":"Before edit","seconds":0.0});
    {
        let mut s = rig.lock().unwrap();
        s.execute("look_store", &look).unwrap();
        for unit in &mut s.units {
            if let Some(d) = &mut unit.device {
                for frame in &mut d.frame {
                    frame.fill(0);
                }
            }
        }
    }
    h.step();
    assert_studio_frame(h.state());
    let blackout = h.render().unwrap();
    rig.lock().unwrap().execute("look_recall", &look).unwrap();
    h.step();
    assert_studio_frame(h.state());
    let recalled = h.render().unwrap();
    assert!(recalled != blackout);
    settle(&mut h);
    assert_eq!(h.state().refinement.count, 4);
    let settled = h.render().unwrap();
    if let Some(dir) = std::env::var_os("BEAMCRAFT_SCREENS") {
        recalled.save(PathBuf::from(&dir).join("studio-recall.png")).unwrap();
        settled.save(PathBuf::from(dir).join("studio-settled.png")).unwrap();
    }
    rig.lock().unwrap().preview.mode = Mode::Live;
    h.step();
    assert_eq!(h.state().renderer.settings.mode, Mode::Live);
    assert_eq!(h.state().renderer.effects.counts[2], 0.);
    rig.lock().unwrap().preview.mode = Mode::Focus;
    h.run_steps(18);
    assert_eq!(h.state().refinement.count, 0);
}

#[test]
#[ignore = "native wgpu adapter"]
fn oblique_deck_does_not_shadow_itself_across_a_screen_row() {
    use glam::Mat4;
    use stagecraft_gdtf::{PrimitiveType, models::primitives::primitive};
    let mut scene = Session::demo();
    scene.units.truncate(1);
    scene.units[0].world = Mat4::from_translation(Vec3::Z * 5000.);
    let mut lamp = fixturecraft::Session::demo();
    lamp.set(2, 255).unwrap();
    scene.units[0].device = Some(lamp);
    scene.floor = -200.;
    scene.deck = Some(0.);
    scene.preview = lighting_renderer::Settings {
        mode: Mode::Studio,
        ambient: 0.,
        fill: 0.,
        glare: 0.,
        shadows: false,
        haze: 0.,
        reflections: 0.,
        ..Default::default()
    };
    scene.scenery = vec![crate::rig::Scenery {
        surface: Default::default(),
        paint: vec![],
        mesh: primitive(&PrimitiveType::Cube, Vec3::new(12000., 12000., 160.)),
        placements: vec![Mat4::from_translation(Vec3::NEG_Z * 80.)],
    }];
    // The projected depth gradient crosses 0.2% near the centre of this
    // image. The centre of the beam should remain continuously illuminated.
    scene.show.current =
        Some(stagecraft_mvr::link::Camera { target: [0.; 3], yaw: -84., pitch: 16., distance: 11600., fov: 38. });
    let pixels = export::pixels(&scene, 480, 900, false).unwrap();
    let rows: Vec<_> =
        (443..458).map(|y| (230..250).map(|x| f32::from(pixels[(y * 480 + x) * 4 + 1])).sum::<f32>() / 20.).collect();
    assert!(rows[7] > 20. && rows.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 5.), "{rows:?}");
}

#[test]
#[ignore = "native GPU"]
fn preview_fullscreen_and_export_quality() {
    use egui_kittest::kittest::Queryable;
    let mut scene = Session::demo();
    scene.preview.speed = 0.;
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let app = App::new(egui::Context::default(), rs, Arc::new(Mutex::new(scene)));
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1280., 760.))
        .renderer(renderer)
        .build_ui_state(|ui, a: &mut App| a.show(ui), app);
    h.run_steps(4);
    let rect = h.state().view_rect;
    h.get_by_label("Full screen").click();
    h.run_steps(3);
    assert!(h.state().view_rect.width() > rect.width() + 400.);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(rect, h.state().view_rect);
    h.get_by_label("Project").click();
    h.run_steps(3);
    h.get_by_label("Export PNG…").click();
    h.run_steps(4);
    h.get_by_label("About export quality").click();
    h.run_steps(4);
    h.get_by_label("Export quality");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    for (i, name) in [(0, "Preview"), (1, "Offline"), (2, "Maximum")] {
        h.get_by_role_and_label(egui::Role::ComboBox, "Quality").click();
        h.run_steps(3);
        h.get_by_label(name).click();
        h.run_steps(3);
        assert_eq!(h.state().rehearsal.png_quality, i);
    }
}
