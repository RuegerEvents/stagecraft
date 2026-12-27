use fixture_runtime::Runtime;
use stagecraft_gdtf::Gdtf;

fn bench_fixture() -> Gdtf {
    Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/FixtureCraft@Bench Spot.gdtf")).unwrap()
}

fn full_dmx(pan: u16, tilt: u16, dimmer: u8, shutter: u8) -> [u8; 6] {
    [(pan >> 8) as u8, pan as u8, (tilt >> 8) as u8, tilt as u8, dimmer, shutter]
}

#[test]
fn standard_mode_resolves_channels_and_physical_edges() {
    let g = bench_fixture();
    let rt = Runtime::new(&g, "Standard").unwrap();
    let low = full_dmx(0, 0, 0, 0);
    let state = rt.evaluate(&[&low]).unwrap();
    assert_eq!(state.channels, vec![Some(-270.0), Some(-135.0), Some(0.0), Some(0.0)]);
    assert_eq!(state.beams[0].intensity, 0.0);

    let high = full_dmx(u16::MAX, u16::MAX, u8::MAX, u8::MAX);
    let state = rt.evaluate(&[&high]).unwrap();
    assert_eq!(state.channels, vec![Some(270.0), Some(135.0), Some(1.0), Some(1.0)]);
    assert_eq!(state.beams[0].intensity, 1.0);
}

#[test]
fn fine_bytes_affect_resolved_pan_and_tilt() {
    let g = bench_fixture();
    let rt = Runtime::new(&g, "Standard").unwrap();
    let coarse = full_dmx(0x8000, 0x8000, 255, 255);
    let fine = full_dmx(0x80ff, 0x80ff, 255, 255);
    let a = rt.evaluate(&[&coarse]).unwrap();
    let b = rt.evaluate(&[&fine]).unwrap();
    assert_ne!(a.channels[0], b.channels[0]);
    assert_ne!(a.channels[1], b.channels[1]);
}

#[test]
fn midpoint_beam_points_near_negative_z() {
    let g = bench_fixture();
    let rt = Runtime::new(&g, "Standard").unwrap();
    let mid = full_dmx(0x8000, 0x8000, 255, 255);
    let state = rt.evaluate(&[&mid]).unwrap();
    assert!(state.beams[0].direction.distance(glam::Vec3::NEG_Z) < 0.02);
}

#[test]
fn shutter_open_range_and_closed_range_are_respected() {
    let g = bench_fixture();
    let rt = Runtime::new(&g, "Standard").unwrap();
    for value in 0..=7 {
        let dmx = full_dmx(0x8000, 0x8000, 255, value);
        let state = rt.evaluate(&[&dmx]).unwrap();
        assert_eq!(state.beams[0].intensity, 0.0);
    }
    for value in 8..=u8::MAX {
        let dmx = full_dmx(0x8000, 0x8000, 255, value);
        let state = rt.evaluate(&[&dmx]).unwrap();
        assert_eq!(state.beams[0].intensity, 1.0);
    }
}

#[test]
fn basic_mode_uses_eight_bit_pan_and_tilt() {
    let g = bench_fixture();
    let rt = Runtime::new(&g, "Basic").unwrap();
    let dmx = [255, 0, 255, 255];
    let state = rt.evaluate(&[&dmx]).unwrap();
    assert_eq!(state.channels, vec![Some(270.0), Some(-135.0), Some(1.0), Some(1.0)]);
}

#[test]
fn invalid_input_and_unknown_mode_return_errors() {
    let g = bench_fixture();
    assert!(Runtime::new(&g, "missing mode").is_err());
    let rt = Runtime::new(&g, "Standard").unwrap();
    assert!(rt.evaluate(&[&[0, 0, 0, 0, 0]]).is_err());
}

#[test]
fn reversed_tilt_physical_range_reverses_channel_mapping() {
    let mut g = bench_fixture();
    let function = &mut g.fixture.modes[0].channels[1].logical_channels[0].functions[0];
    std::mem::swap(&mut function.physical_from, &mut function.physical_to);
    let rt = Runtime::new(&g, "Standard").unwrap();
    let state = rt.evaluate(&[&full_dmx(0x8000, 0, 255, 255)]).unwrap();
    assert_eq!(state.channels[1], Some(135.0));
}

#[test]
fn missing_flux_is_shared_by_the_active_instances() {
    let g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/StageCraft Demo@Pixel Bar 8.gdtf")).unwrap();
    let r = Runtime::new(&g, "Split").unwrap();
    let frame = r.defaults();
    let state = r.evaluate(&frame.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    assert_eq!(state.beams.len(), 8);
    assert!((state.beams.iter().map(|b| b.flux_lm).sum::<f32>() - 40. * g.fixture.power_w().unwrap()).abs() < 0.1);
    let g = bench_fixture();
    let r = Runtime::new(&g, "Standard").unwrap();
    assert_eq!(r.evaluate(&[&full_dmx(0, 0, 255, 255)]).unwrap().beams[0].flux_lm, 12000.);
}

#[test]
fn low_power_cells_ignore_placeholder_flux_but_keep_explicit_measurements() {
    fn configure(nodes: &mut [stagecraft_gdtf::Geometry], lumens: f32) {
        for node in nodes {
            if let stagecraft_gdtf::GeometryKind::Beam(b) = &mut node.kind {
                b.power_consumption_w = 10.;
                b.luminous_flux_lm = lumens;
                node.attributes.insert("PowerConsumption".into(), "10".into());
                node.attributes.insert("LuminousFlux".into(), lumens.to_string());
            }
            configure(&mut node.children, lumens);
        }
    }
    let mut g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/StageCraft Demo@Pixel Bar 8.gdtf")).unwrap();
    g.fixture.physical.power_consumption.clear();
    for (declared, expected) in [(10000., 400.), (650., 650.), (1750., 1750. / 8.), (0., 0.)] {
        configure(&mut g.fixture.geometries, declared);
        let r = Runtime::new(&g, "Split").unwrap();
        let frame = r.defaults();
        let state = r.evaluate(&frame.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        assert_eq!(state.beams.len(), 8);
        assert!(state.beams.iter().all(|b| b.flux_lm == expected));
    }
}

#[test]
fn direct_mode_master_resolves_overlapping_pan_functions() {
    let mut g = bench_fixture();
    let mode = g.fixture.modes.iter_mut().find(|m| m.name == "Standard").unwrap();
    let selector = mode.channels.iter().find(|c| c.attribute() == "Dimmer").unwrap().name();
    let pan = mode.channels.iter_mut().find(|c| c.attribute() == "Pan").unwrap();
    let funcs = &mut pan.logical_channels[0].functions;
    let mut f = funcs[0].clone();
    f.mode_master = Some(selector);
    f.mode_from = Some("0/1".into());
    f.mode_to = Some("0/1".into());
    let mut shortcut = f.clone();
    shortcut.physical_to = Some(180.);
    shortcut.mode_from = Some("1/1".into());
    shortcut.mode_to = Some("1/1".into());
    *funcs = vec![f, shortcut];
    let rt = Runtime::new(&g, "Standard").unwrap();
    let angle = |master| rt.evaluate(&[&full_dmx(65535, 0, master, 255)]).unwrap().channels[0];
    assert_eq!(angle(0), Some(270.));
    assert_eq!(angle(1), Some(180.));
    assert_eq!(angle(2), None);
}
