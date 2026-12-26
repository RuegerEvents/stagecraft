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
    assert_eq!(b.strobe.hz, 20.);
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
    assert_eq!(frame.len(), 25);
    let beam = |raw: &[u8]| rt.evaluate(&[raw]).unwrap().beams.remove(0);
    let start = beam(&frame);
    assert!(!start.animated() && start.prism.is_none() && start.frost == 0.);
    frame[6..10].copy_from_slice(&[0, 0, 0, 255]);
    frame[17..].copy_from_slice(&[200, 85, 255, 64, 0, 255, 0, 128]);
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

/// Index of the temperature channel in the Optics mode.
const TEMPERATURE: usize = 21;

/// Name, 8-bit start and physical range of a channel set.
type Set<'a> = (&'a str, u8, Option<(f32, f32)>);

/// The temperature channel of the Optics mode as another attribute.
fn corrected(attribute: &str, from: f32, to: f32, sets: &[Set]) -> Runtime {
    let mut g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/BeamCraft@Spectrum.gdtf")).unwrap();
    let mode = g.fixture.modes.iter_mut().find(|m| m.name == "Optics").unwrap();
    let ch = mode.channels.iter_mut().find(|c| c.attribute() == "CTC").unwrap();
    let logical = &mut ch.logical_channels[0];
    logical.attribute = attribute.into();
    let f = &mut logical.functions[0];
    f.attribute = attribute.into();
    (f.physical_from, f.physical_to) = (Some(from), Some(to));
    f.sets = sets
        .iter()
        .map(|&(name, start, physical)| stagecraft_gdtf::ChannelSet {
            name: name.into(),
            dmx_from: format!("{start}/1"),
            physical_from: physical.map(|p| p.0),
            physical_to: physical.map(|p| p.1),
            wheel_slot_index: None,
        })
        .collect();
    Runtime::new(&g, "Optics").unwrap()
}

fn white(rt: &Runtime, level: u8) -> Vec3 {
    let mut frame = rt.defaults().remove(0);
    frame[6..10].copy_from_slice(&[0, 0, 0, 255]);
    frame[23] = level;
    rt.evaluate(&[&frame]).unwrap().beams[0].color
}

#[test]
fn cto_and_ctb_shift_white_from_the_open_position() {
    let cto = corrected("CTO", 8000., 2700., &[]);
    assert!(cto.warnings.is_empty(), "{:?}", cto.warnings);
    assert_eq!(white(&cto, 0), Vec3::ONE);
    let [half, full] = [128, 255].map(|v| white(&cto, v));
    assert!(1. > half.z && half.z > full.z && half.y > full.y && full.x == 1.);
    let ctb = white(&corrected("CTB", 0., 1., &[]), 255);
    assert!(ctb.z == 1. && ctb.x < 0.8);
    let gel = white(&corrected("CTO", 0., 1., &[]), 255);
    assert!(gel.x == 1. && gel.z < 0.3);
}

#[test]
fn channel_sets_state_their_own_physical_range() {
    let rt = corrected(
        "CTO",
        6500.,
        3000.,
        &[("6500K", 0, Some((6500., 6500.))), ("", 64, None), ("4000K", 128, Some((4000., 4000.)))],
    );
    let k = |raw| {
        let mut frame = rt.defaults().remove(0);
        frame[23] = raw;
        rt.evaluate(&[&frame]).unwrap().channels[TEMPERATURE].unwrap()
    };
    assert_eq!([k(0), k(63), k(128), k(255)], [6500., 6500., 4000., 4000.]);
    assert!((k(100) - (6500. - 3500. * 100. / 255.)).abs() < 0.1);
    assert!(&rt.channels[TEMPERATURE].physical_scale().is_none());
    // A profile may name the temperatures without stating them.
    let named = corrected("CTO", 0., 1., &[("No Function", 0, None), ("2700K", 11, None), ("5600K", 200, None)]);
    assert_eq!(white(&named, 10), Vec3::ONE);
    assert!(white(&named, 11).z < white(&named, 200).z);
}

#[test]
fn tint_follows_labels_or_the_default() {
    let sets = [
        ("No Function", 0, None),
        ("Magenta->Neutral", 11, None),
        ("Neutral", 125, None),
        ("Neutral->Green", 131, None),
    ];
    for rt in [corrected("Tint", 0., 1., &sets), corrected("Tint", 0., 1., &[])] {
        assert_eq!(white(&rt, 128), Vec3::ONE);
        let [magenta, green] = [12, 255].map(|v| white(&rt, v));
        assert!(magenta.y < magenta.x && magenta.y < magenta.z);
        assert!(green.y > green.x && green.y > green.z);
    }
}

#[test]
fn an_open_set_in_the_middle_of_the_shutter_passes_all_light() {
    let rt = corrected("Shutter1", 0., 1., &[("Closed", 0, Some((0., 0.))), ("Open", 32, Some((1., 1.)))]);
    let ch = &rt.channels[TEMPERATURE];
    assert_eq!(ch.shutter_level(true), Some(255));
    assert_eq!(ch.shutter_level(false), Some(0));
    let mut frame = rt.defaults().remove(0);
    frame[23] = 40;
    assert_eq!(rt.evaluate(&[&frame]).unwrap().beams[0].intensity, 1.);
}

#[test]
fn focus_sets_a_distance_and_presets_override_it() {
    let g = Gdtf::from_bytes(include_bytes!("../../../testdata/gdtf/BeamCraft@Spectrum.gdtf")).unwrap();
    assert_eq!(spectrum().evaluate(&[&spectrum().defaults()[0]]).unwrap().beams[0].focus_mm, None);
    let rt = Runtime::new(&g, "Optics").unwrap();
    let metres = |rt: &Runtime, temperature: u8, focus: u8| {
        let mut frame = rt.defaults().remove(0);
        frame[23] = temperature;
        frame[24] = focus;
        rt.evaluate(&[&frame]).unwrap().beams[0].focus_mm.unwrap() / 1000.
    };
    let [near, mid, far] = [0, 128, 255].map(|v| metres(&rt, 0, v));
    assert!((near - 2.).abs() < 0.01 && mid > 7. && mid < 9. && (far - 30.).abs() < 0.01);
    let preset = corrected("Focus1Adjust", 0., 1., &[("Manual", 0, None), ("5 m", 86, None), ("7.5 m", 171, None)]);
    assert!((metres(&preset, 10, 0) - 2.).abs() < 0.01);
    assert_eq!([metres(&preset, 90, 0), metres(&preset, 255, 0)], [5., 7.5]);
    let distance = corrected("Focus1Distance", 1., 52., &[]);
    assert_eq!(metres(&distance, 5, 0), 2.);
}
