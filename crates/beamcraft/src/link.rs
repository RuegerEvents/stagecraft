//! Dedicated child process transport. Read and prepare each complete scene
//! without holding the render lock. A rejected update leaves the last rig live.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fixturecraft::ui::Orbit;
use glam::Vec3;
use stagecraft_mvr::link::{self, Ack, Camera, Header};

use crate::Session;
use crate::input::{Config, Protocol};

pub fn orbit(cam: Camera, floor: f32) -> Orbit {
    let mut orbit = Orbit {
        center: Vec3::from_array(cam.target.map(|v| v as f32)),
        yaw: cam.yaw.to_radians() as f32,
        pitch: cam.pitch.to_radians() as f32,
        distance: cam.distance as f32,
        fov: cam.fov as f32,
        floor,
    };
    orbit.orbit(egui::Vec2::ZERO);
    orbit
}

fn prepare(header: Header, bytes: &[u8]) -> Result<Session, String> {
    let file = stagecraft_mvr::read_mvr(bytes).map_err(|e| e.to_string())?;
    if file.mvr.scene.layers.is_empty() {
        return Err("No MVR layers in the linked scene".into());
    }
    let mut next = Session::import_visible(header.title, file, &header.hidden.into_iter().collect());
    next.input.set_link_key(&header.key);
    next.warnings.extend(header.warnings);
    next.linked = Some(header.revision);
    next.initial_camera = header.camera;
    next.focus_requested = header.focus;
    Ok(next)
}

/// Carry desk input and local controls forward by fixture UUID. The incoming
/// profile and address always win over an incompatible local channel layout.
fn replace(current: &mut Session, mut next: Session) -> Session {
    let selection = current.selected.map(|i| current.units[i].uuid);
    let default_routes =
        !current.input.running() && current.input.config == Config::for_rig(&current.units, Protocol::Sacn);
    let old: HashMap<_, _> = current.units.iter_mut().map(|u| (u.uuid, u)).collect();
    for unit in &mut next.units {
        if let Some(old) = old.get(&unit.uuid) {
            if old.profile == unit.profile {
                match (&old.device, &mut unit.device) {
                    (Some(before), Some(after)) if before.mode == after.mode => after.frame.clone_from(&before.frame),
                    (Some(before), _) => {
                        unit.device = Some(before.clone());
                        unit.issue = old.issue.clone();
                    }
                    _ => (),
                }
            } else if let (Some(before), Some(after)) = (&old.device, &mut unit.device)
                && !before.file.fixture.fixture_type_id.is_empty()
                && before.file.fixture.fixture_type_id == after.file.fixture.fixture_type_id
                && before.mode == after.mode
            {
                // A/B comparisons use the same raw desk slots, even if a
                // function moved. New slots start at their GDTF defaults.
                for (src, dst) in before.frame.iter().zip(&mut after.frame) {
                    let n = src.len().min(dst.len());
                    dst[..n].copy_from_slice(&src[..n]);
                }
            } else {
                next.warnings.push(format!("{}: profile changed, loaded new defaults", unit.name));
            }
            // A head turned in the plan moves here too; otherwise the desk's levels stay.
            if old.aim != unit.aim
                && let Some(device) = &mut unit.device
            {
                device.point(unit.aim);
            }
        }
    }
    if !default_routes {
        std::mem::swap(&mut next.input, &mut current.input);
        let missing = next.input.config.unmapped(&next.units);
        if !missing.is_empty() {
            next.warnings.push(format!("New universes without an input route: {missing:?}"));
        }
        next.input.sync(&mut next.units);
    }
    next.selected = selection.and_then(|id| next.units.iter().position(|u| u.uuid == id).or(next.selected));
    let finishes: HashMap<_, _> = current.scenery.iter().map(|s| (&s.surface.key, s.surface.change)).collect();
    for model in &mut next.scenery {
        if let Some(edit) = finishes.get(&model.surface.key) {
            model.surface.change = *edit;
        }
    }
    next.video = std::mem::take(&mut current.video);
    next.show = std::mem::take(&mut current.show);
    next.show.looks.cancel();
    next.show.attachments.retain(|id, _| next.units.iter().any(|u| u.uuid == *id && u.profile.is_none()));
    next.show.fog.sources.retain(|src| {
        next.units.iter().any(|u| {
            u.uuid == src.uuid
                && u.device.as_ref().is_some_and(|d| {
                    src.channel < d.runtime.channels.len() && src.fan.is_none_or(|i| i < d.runtime.channels.len())
                })
        })
    });
    next.preview = current.preview;
    next.revision = current.revision + 1;
    next.initial_camera = current.initial_camera.take();
    std::mem::replace(current, next)
}

fn applied(scene: &Session) -> Ack {
    let mut counts = std::collections::BTreeMap::new();
    for unit in &scene.units {
        if let Some((hash, _)) = &unit.profile
            && unit.device.is_some()
        {
            *counts.entry(*hash).or_insert(0) += 1;
        }
    }
    Ack {
        profiles: counts.into_iter().map(|(hash, n)| (hash.iter().map(|v| format!("{v:02x}")).collect(), n)).collect(),
        revision: scene.linked.unwrap_or_default(),
        error: None,
        fixtures: scene.units.len(),
        models: scene.scenery.iter().map(|m| m.placements.len()).sum(),
        warnings: scene.warnings.len(),
    }
}

fn failure(revision: u64, message: String) -> Ack {
    Ack { revision, error: Some(message), fixtures: 0, models: 0, warnings: 0, profiles: Default::default() }
}

pub fn detach() {
    // Revision zero tells the parent to drop the connection immediately.
    let _ = link::write_ack(std::io::stdout().lock(), &failure(0, "Detached".into()));
}

pub fn first() -> Result<Option<Session>, String> {
    let mut input = std::io::stdin().lock();
    while let Some((header, bytes)) = link::read_scene(&mut input).map_err(|e| e.to_string())? {
        let revision = header.revision;
        match prepare(header, &bytes) {
            Ok(scene) => return Ok(Some(scene)),
            Err(error) => {
                link::write_ack(std::io::stdout().lock(), &failure(revision, error)).map_err(|e| e.to_string())?
            }
        }
    }
    Ok(None)
}

pub fn follow(shared: Arc<Mutex<Session>>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut ack = applied(&shared.lock().unwrap());
        while link::write_ack(std::io::stdout().lock(), &ack).is_ok() {
            let (header, bytes) = match link::read_scene(&mut input) {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(e) => {
                    eprintln!("StageCraft link: {e}");
                    break;
                }
            };
            let revision = header.revision;
            match prepare(header, &bytes) {
                Ok(next) => {
                    let mut current = shared.lock().unwrap();
                    if current.linked.is_none() {
                        break;
                    }
                    let old = replace(&mut current, next);
                    ack = applied(&current);
                    drop(current);
                    ctx.request_repaint();
                    drop(old);
                }
                Err(message) => ack = failure(revision, message),
            }
        }
        shared.lock().unwrap().linked = None;
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use stagecraft_mvr::{Matrix, Uuid};

    fn header(revision: u64) -> Header {
        Header {
            revision,
            title: "Plan".into(),
            key: "test".into(),
            focus: false,
            hidden: vec![],
            warnings: vec![],
            camera: None,
        }
    }

    #[test]
    fn lens_changes_reach_render_and_inspection_without_changing_levels() {
        let mut current = Session::demo();
        let id = current.units[0].uuid;
        current.selected = Some(0);
        current.units[0].device.as_mut().unwrap().set(2, 180).unwrap();
        let initial = current.units[0].state().unwrap().beams[0].clone();
        for (beam, field) in [(13., 20.), (60., 75.)] {
            let mut file = demo::scene().mvr;
            let zoom = stagecraft_mvr::optics::ManualZoom::new(beam, [13., 60., 20., 75.]).unwrap();
            file.scene.set_manual_zooms(&[(id, zoom)].into_iter().collect());
            let next = prepare(header(2), &stagecraft_mvr::write_mvr(&file).unwrap()).unwrap();
            replace(&mut current, next);
            let actual = current.units[current.selected.unwrap()].state().unwrap().beams[0].clone();
            assert_eq!((actual.angle_deg, actual.field_deg), (beam as f32, field as f32));
            assert_eq!((actual.intensity, actual.flux_lm), (initial.intensity, initial.flux_lm));
            let out = current.execute("fixture_inspect", &serde_json::json!({})).unwrap();
            assert_eq!(out["beams"][0]["angle_deg"], beam);
        }
    }

    #[test]
    fn heads_start_as_planned_and_follow_the_plan_only_when_it_changes() {
        let send = |current: &mut Session, id, aim: [f64; 2]| {
            let mut file = demo::scene().mvr;
            file.scene.set_aims(&[(id, aim)].into_iter().collect());
            let next = prepare(header(2), &stagecraft_mvr::write_mvr(&file).unwrap()).unwrap();
            replace(current, next);
        };
        let tilt = |s: &Session, id| {
            let unit = s.units.iter().find(|u| u.uuid == id).unwrap();
            let d = unit.state().unwrap().beams[0].direction;
            f64::from(d.y.atan2(-d.z).to_degrees())
        };
        let mut current = Session::demo();
        let id = current.units[0].uuid;
        send(&mut current, id, [0., -40.]);
        assert!((tilt(&current, id) + 40.).abs() < 0.1, "{}", tilt(&current, id));
        let unit = current.units.iter_mut().find(|u| u.uuid == id).unwrap();
        unit.device.as_mut().unwrap().point(stagecraft_gdtf::Aim { pan_deg: 0., tilt_deg: 25. });
        send(&mut current, id, [0., -40.]);
        assert!((tilt(&current, id) - 25.).abs() < 0.1, "the desk's levels stay");
        send(&mut current, id, [0., 60.]);
        assert!((tilt(&current, id) - 60.).abs() < 0.1, "a new aim wins");
    }

    #[test]
    fn pose_visibility_and_local_state_survive_a_reordered_rig() {
        let mut current = Session::demo();
        current.linked = Some(1);
        current.selected = Some(2);
        current.preview.haze = 0.37;
        for m in &mut current.scenery {
            m.surface.change.color = Some([41, 52, 63]);
        }
        current.units[2].device.as_mut().unwrap().set(2, 89).unwrap();
        let id = current.units[2].uuid;
        let mut file = demo::scene().mvr;
        let objects = &mut file.scene.layers[0].children;
        let lamp = objects.iter_mut().find(|o| o.uuid == id).unwrap();
        lamp.matrix = Matrix::translation(400., 0., 6220.);
        lamp.addresses[0].absolute = 1537;
        objects.reverse();
        let mut message = header(2);
        message.hidden = vec![id, Uuid::from_u128(2)];
        let next = prepare(message, &stagecraft_mvr::write_mvr(&file).unwrap()).unwrap();
        replace(&mut current, next);
        let unit = &current.units[current.selected.unwrap()];
        assert_eq!(unit.uuid, id);
        assert!(unit.hidden);
        assert_eq!(unit.world.w_axis.z, 6220.);
        assert_eq!(unit.device.as_ref().unwrap().frame[0][4], 89);
        assert_eq!(current.preview.haze, 0.37);
        assert!(current.input.config.routes.iter().any(|r| r.rig == 4));
        assert_eq!(current.scenery.len(), 1);
        assert_eq!(current.scenery[0].surface.change.color, Some([41, 52, 63]));
        assert_eq!(current.linked, Some(2));
        assert!(prepare(header(3), b"invalid").is_err());
    }

    #[test]
    fn same_type_revisions_preserve_look_per_uuid_and_break() {
        let mut scene = Session::demo();
        scene.units[0].device.as_mut().unwrap().set(2, 89).unwrap();
        scene.units[6].device.as_mut().unwrap().frame[1][11] = 27;
        scene.selected = Some(6);
        scene.preview.exposure_ev = -1.5;
        let mut next = Session::demo();
        for u in &mut next.units {
            u.profile.as_mut().unwrap().0 = [2; 32];
        }
        next.units.reverse();
        replace(&mut scene, next);
        assert_eq!(scene.units[7].device.as_ref().unwrap().frame[0][4], 89);
        assert_eq!(scene.units[1].device.as_ref().unwrap().frame[1][11], 27);
        assert_eq!(scene.selected, Some(1));
        assert_eq!(scene.preview.exposure_ev, -1.5);
        assert_eq!(applied(&scene).profiles[&"02".repeat(32)], 8);
    }

    #[test]
    fn changed_profile_uses_fresh_channel_layout() {
        let mut current = Session::demo();
        let mut file = demo::scene().mvr;
        let name = file.scene.layers[0].children[2].gdtf_spec.as_ref().unwrap().clone();
        file.resources.insert(name, include_bytes!("../../../testdata/gdtf/FixtureCraft@Bench Spot.gdtf").to_vec());
        let next = prepare(header(2), &stagecraft_mvr::write_mvr(&file).unwrap()).unwrap();
        replace(&mut current, next);
        assert_eq!(current.units[0].device.as_ref().unwrap().frame[0].len(), 6);
        assert!(current.warnings.iter().any(|s| s.contains("profile changed")));
    }

    #[test]
    fn camera_transfers_vertical_fov_and_world_space() {
        let cam = Camera { target: [500., 300., 2000.], distance: 10000., yaw: -90., pitch: 0., fov: 51. };
        let projected = orbit(cam, -300.).camera();
        assert_eq!(projected.fov, 51.);
        assert!(projected.eye.distance(Vec3::new(500., -9700., 2000.)) < 0.01);
    }

    #[test]
    #[ignore = "requires UDP loopback"]
    fn repatch_while_receiving() {
        use crate::input::packets;
        use std::{
            net::{Ipv4Addr, UdpSocket},
            time::{Duration, Instant},
        };
        let mut rig = Session::demo();
        rig.linked = Some(1);
        let ip = Ipv4Addr::LOCALHOST;
        rig.execute(
            "dmx_start",
            &serde_json::json!({"interface":ip,"routes":[
                {"protocol":"artnet","wire":0,"rig":1},{"protocol":"sacn","wire":101,"rig":2}
            ]}),
        )
        .unwrap();
        let (art_port, sacn_port) = rig.input.test_ports();
        let udp = UdpSocket::bind((ip, 0)).unwrap();
        let mut frame = [0; 512];
        frame[4] = 13;
        frame[44] = 89;
        udp.send_to(&packets::artnet(0, 1, &frame), (ip, art_port)).unwrap();
        udp.send_to(&packets::sacn(101, 1, 1, 100, 0, &[143; 48]), (ip, sacn_port)).unwrap();
        let start = Instant::now();
        loop {
            rig.input.sync(&mut rig.units);
            if rig.input.snapshot.universes.values().all(|l| l.frames == 1) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut next = Session::demo();
        next.units[0].patch[0].absolute = 41;
        next.units[0].profile.as_mut().unwrap().0 = [1; 32];
        next.units[6].profile.as_mut().unwrap().0 = [2; 32];
        next.linked = Some(2);
        replace(&mut rig, next);
        assert!(rig.input.running());
        assert_eq!(rig.units[0].live.as_ref().unwrap().frame[0][4], 89);
        assert_eq!(rig.units[6].live.as_ref().unwrap().frame[1], [143; 24]);
        frame[44] = 203;
        udp.send_to(&packets::artnet(0, 2, &frame), (ip, art_port)).unwrap();
        while rig.units[0].live.as_ref().unwrap().frame[0][4] != 203 {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(5));
            rig.input.sync(&mut rig.units);
        }
    }
}
