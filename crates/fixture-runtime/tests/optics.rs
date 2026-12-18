use fixture_runtime::Runtime;
use glam::Vec3;
use stagecraft_gdtf::Gdtf;

fn spectrum() -> Runtime {
    let g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/BeamCraft@Spectrum.gdtf")).unwrap();
    let rt = Runtime::new(&g, "Standard").unwrap();
    assert!(rt.warnings.is_empty(), "{:?}", rt.warnings);
    rt
}

#[test]
fn additive_white_subtractive_and_zoom() {
    let rt = spectrum();
    let mut frame = rt.defaults().remove(0);
    assert_eq!(frame.len(), 18);
    frame[6..10].copy_from_slice(&[0, 0, 0, 255]);
    frame[10..13].copy_from_slice(&[255, 0, 255]);
    frame[13] = 255;
    let state = rt.evaluate(&[&frame]).unwrap();
    assert_eq!(state.beams[0].color, Vec3::Y);
    assert_eq!(state.beams[0].angle_deg, 42.);
    frame[6..13].copy_from_slice(&[255, 0, 0, 0, 0, 0, 0]);
    frame[13] = 0;
    let state = rt.evaluate(&[&frame]).unwrap();
    assert_eq!(state.beams[0].color, Vec3::X);
    assert_eq!(state.beams[0].angle_deg, 10.);
}

#[test]
fn optics_follow_real_wheel_sets_and_media() {
    let rt = spectrum();
    let mut frame = rt.defaults().remove(0);
    frame[9] = 255;
    for (dmx, name) in [(0, "Open"), (84, "Open"), (85, "Red"), (169, "Red"), (170, "Blue"), (255, "Blue")] {
        frame[16] = dmx;
        frame[17] = dmx;
        assert_eq!(rt.channels[14].slot_name(dmx.into()), Some(name));
        let state = rt.evaluate(&[&frame]).unwrap();
        let b = &state.beams[0];
        if dmx < 85 {
            assert!(b.gobo.is_none());
            assert_eq!(b.color, Vec3::ONE);
        } else {
            assert_eq!(b.color.z > b.color.x, dmx >= 170);
            let mask = b.gobo.as_ref().unwrap();
            assert!(mask.contains(&255) && mask.contains(&0));
        }
    }
}

#[test]
fn strobe_is_clocked_and_iris_can_close() {
    let rt = spectrum();
    let mut frame = rt.defaults().remove(0);
    frame[15] = 255;
    let b = &rt.evaluate(&[&frame]).unwrap().beams[0];
    assert_eq!(b.strobe_hz, 20.);
    assert_eq!(b.level_at(0.01), 1.);
    assert_eq!(b.level_at(0.04), 0.);
    assert_eq!(b.level_at(0.06), 1.);
    frame[14] = 0;
    assert_eq!(rt.evaluate(&[&frame]).unwrap().beams[0].level_at(0.), 0.);
}

#[test]
fn pixels_follow_their_own_break_and_master() {
    let g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/StageCraft Demo@Pixel Bar 8.gdtf")).unwrap();
    let rt = Runtime::new(&g, "Split").unwrap();
    let mut pixels = [0; 24];
    pixels[0] = 255;
    pixels[23] = 255;
    let state = rt.evaluate(&[&[128, 255], &pixels]).unwrap();
    assert_eq!(state.beams.len(), 8);
    assert_eq!(state.beams[0].color, Vec3::X);
    assert_eq!(state.beams[1].color, Vec3::ZERO);
    assert_eq!(state.beams[7].color, Vec3::Z);
    assert!((state.beams[7].intensity - 128. / 255.).abs() < 0.001);
}

#[test]
fn prism_rotation_frost_and_temperature_follow_dmx() {
    let g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/BeamCraft@Spectrum.gdtf")).unwrap();
    let rt = Runtime::new(&g, "Optics").unwrap();
    assert!(rt.warnings.is_empty(), "{:?}", rt.warnings);
    let mut frame = rt.defaults().remove(0);
    assert_eq!(frame.len(), 24);
    let beam = |raw: &[u8]| rt.evaluate(&[raw]).unwrap().beams.remove(0);
    let start = beam(&frame);
    assert!(!start.animated() && start.prism.is_none() && start.frost == 0.);
    frame[6..10].copy_from_slice(&[0, 0, 0, 255]);
    frame[17..].copy_from_slice(&[200, 85, 255, 64, 0, 255, 0]);
    let b = beam(&frame);
    assert!(b.animated() && b.gobo.is_some() && b.frost == 1.);
    assert_eq!(b.rotation[0].angle_deg, 120.);
    assert_eq!(b.rotation[0].speed_dps, 180.);
    assert_eq!(b.rotation[2].speed_dps, -180.);
    assert!(b.color.x > b.color.z);
    assert_eq!(b.prism.unwrap().len(), 3);
    frame[20] = 128;
    frame[23] = 255;
    let cool = beam(&frame);
    assert!(cool.color.z > cool.color.x);
    let facets = cool.prism.unwrap();
    frame[17] = 255;
    let spin = beam(&frame);
    let wheel = spin.wheels[0].as_ref().unwrap();
    assert!(spin.animated() && wheel.masks[0].is_none());
    assert_eq!(wheel.speed_dps, 120.);
    assert!(wheel.masks[1].is_some() && wheel.masks[2].is_some());
    assert_eq!(facets.len(), 6);
    assert!((facets[0].offset.x - 1.55).abs() < 0.001);
    assert!((facets[1].rotation.to_degrees() - 60.).abs() < 0.01);
    assert!(facets.iter().map(|f| f.offset).sum::<glam::Vec2>().length() < 0.001);
}
