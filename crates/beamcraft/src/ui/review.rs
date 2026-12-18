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
                a.view(ui, &mut s.lock().unwrap())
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
                a.view(ui, &mut s.lock().unwrap())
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
                a.view(ui, &mut s.lock().unwrap())
            },
            app,
        );
    h.step();
    let mut shot = |label: &str, mode: Mode, index: u8, prism: u8, frost: u8| {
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
    shot("Optics", Mode::Studio, 0, 0, 0);
    for mode in [Mode::Focus, Mode::Live, Mode::Studio] {
        let indexed = shot(&format!("{mode:?}-indexed"), mode, 0, 0, 0);
        let turned = shot(&format!("{mode:?}-turned"), mode, 32, 0, 0);
        let split = shot(&format!("{mode:?}-split"), mode, 32, 180, 0);
        let soft = shot(&format!("{mode:?}-soft"), mode, 32, 180, 255);
        let wheel = shot(&format!("{mode:?}-wheel"), mode, 0, 0, 0);
        let delta = |a: &image::RgbaImage, b: &image::RgbaImage| {
            a.pixels().zip(b.pixels()).filter(|(x, y)| x[0].abs_diff(y[0]) > 25).count()
        };
        assert!(delta(&indexed, &wheel) > 200, "{mode:?} wheel did not change");
        assert!(delta(&indexed, &turned) > 200, "{mode:?} gobo failed to turn");
        assert!(delta(&turned, &split) > 500, "{mode:?} prism did not split");
        assert!(delta(&split, &soft) > 500, "{mode:?} frost had no effect");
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
                a.view(ui, &mut s.lock().unwrap())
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
    scene.execute("look_store", &json!({"name":"Opening"})).unwrap();
    scene.execute("camera_store", &json!({"name":"Centre"})).unwrap();
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let session = Arc::new(Mutex::new(scene));
    let app = App::new(egui::Context::default(), rs, session.clone());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(fixturecraft::ui::setup)
        .with_size(egui::vec2(1380., 850.))
        .renderer(renderer)
        .build_ui_state(|ui, a: &mut App| a.show(ui), app);
    h.run();
    for (tab, name) in [("Looks", "Opening"), ("Views", "Centre"), ("Stage", "Person")] {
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
}
