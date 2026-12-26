use super::*;
use super::{
    packets::{artnet, sacn},
    receiver::Store,
};
use crate::Session;
use std::net::UdpSocket;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const OTHER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

fn mixed() -> Config {
    Config {
        interface: LOCAL,
        preview: Preview::Ignore,
        routes: vec![
            Route::new(Protocol::ArtNet, 1),
            Route { rig: 2, wire: 301, protocol: Protocol::Sacn, source: None },
        ],
    }
}

#[test]
fn rejects_partial_non_dmx_and_invalid_fields() {
    for (protocol, bytes) in
        [(Protocol::Sacn, sacn(63999, 1, 1, 100, 0, &[123; 512])), (Protocol::ArtNet, artnet(32767, 1, &[123; 512]))]
    {
        let parsed = wire::parse(protocol, &bytes).unwrap();
        assert_eq!(parsed.wire, *protocol.range().end());
        assert_eq!(parsed.slots.len(), 512);
        for n in 0..bytes.len() {
            assert!(wire::parse(protocol, &bytes[..n]).is_none());
        }
    }
    let mut frame = artnet(0, 0, &[1, 2]);
    frame[9] = 0x20;
    assert!(wire::parse(Protocol::ArtNet, &frame).is_none());
    assert!(wire::parse(Protocol::Sacn, &sacn(0, 1, 1, 100, 0, &[0])).is_none());
    for i in [4, 16, 21, 38, 43, 115, 117, 118, 124, 125] {
        let mut frame = sacn(1, 1, 1, 100, 0, &[0]);
        frame[i] ^= 1;
        assert!(wire::parse(Protocol::Sacn, &frame).is_none());
    }
}

#[test]
fn map_breaks_and_hold_loss_independently() {
    let mut session = Session::demo();
    let mut store = Store::new(&mixed());
    let now = Instant::now();
    let mut master = [0; 512];
    master[120] = 181;
    master[121] = 255;
    let mut pixels = [0; 24];
    pixels[0] = 255;
    pixels[23] = 255;
    store.ingest(Protocol::ArtNet, &artnet(0, 1, &master), LOCAL, now);
    store.ingest(Protocol::Sacn, &sacn(301, 42, 255, 100, 0, &pixels), LOCAL, now);
    let later = now + Duration::from_secs(3);
    let snap = store.snapshot(later);
    assert_eq!(snap.universes[&1].state(), "receiving");
    assert_eq!(snap.universes[&2].state(), "lost");
    apply(|n| snap.levels(n), &mut session.units);
    let bar = &session.units[6];
    let b = &bar.live.as_ref().unwrap().state().beams;
    assert_eq!(b[0].color, glam::Vec3::X);
    assert_eq!(b[7].color, glam::Vec3::Z);
    assert!((b[0].intensity - 181. / 255.).abs() < 1e-5);
    assert_eq!(bar.device.as_ref().unwrap().frame[0][0], 45);
    store.ingest(Protocol::Sacn, &sacn(301, 42, 0, 100, 0, &[0; 2]), LOCAL, later);
    let snap = store.snapshot(later);
    assert_eq!(snap.universes[&2].state(), "receiving");
    apply(|n| snap.levels(n), &mut session.units);
    assert_eq!(session.units[6].live.as_ref().unwrap().frame[1], [0; 24]);
    assert_eq!(store.snapshot(now + Duration::from_secs(6)).universes[&1].state(), "lost");
}

#[test]
fn priority_ties_preview_termination_and_ordering() {
    let mut store = Store::new(&mixed());
    let t = Instant::now();
    let mut packet = |id, priority, sequence, options, level| {
        store.ingest(Protocol::Sacn, &sacn(301, id, sequence, priority, options, &[level]), LOCAL, t);
        store.snapshot(t).universes[&2].source.as_ref().map(|s| s.levels[0])
    };
    assert_eq!(packet(1, 100, 255, 0x80, 19), None);
    assert_eq!(packet(1, 100, 255, 0, 10), Some(10));
    assert_eq!(packet(1, 100, 0, 0, 31), Some(31));
    assert_eq!(packet(1, 100, 255, 0, 3), Some(31));
    assert_eq!(packet(2, 100, 1, 0, 44), Some(31));
    assert_eq!(packet(2, 130, 2, 0, 52), Some(52));
    assert_eq!(packet(2, 130, 3, 0x40, 0), Some(31));
    assert_eq!(packet(1, 100, 1, 0x40, 0), Some(31));
    assert_eq!(store.snapshot(t).universes[&2].state(), "lost");
    let mut config = mixed();
    config.preview = Preview::Only;
    let mut store = Store::new(&config);
    store.ingest(Protocol::Sacn, &sacn(301, 1, 1, 100, 0, &[0]), LOCAL, t);
    assert_eq!(store.snapshot(t).universes[&2].state(), "waiting");
    store.ingest(Protocol::Sacn, &sacn(301, 1, 2, 100, 0x80, &[0]), LOCAL, t);
    assert!(store.snapshot(t).universes[&2].source.as_ref().unwrap().preview);
}

#[test]
fn artnet_zero_sequence_pin_and_short_packets() {
    let mut config = mixed();
    config.routes[0].source = Some(LOCAL);
    let mut store = Store::new(&config);
    let t = Instant::now();
    for (ip, seq, level) in
        [(OTHER, 1, 9), (LOCAL, 255, 2), (LOCAL, 1, 8), (LOCAL, 1, 19), (LOCAL, 0, 20), (LOCAL, 0, 21)]
    {
        store.ingest(Protocol::ArtNet, &artnet(0, seq, &[level, 0]), ip, t);
    }
    let line = &store.snapshot(t).universes[&1];
    assert_eq!((line.frames, line.filtered, line.reordered), (4, 1, 1));
    let source = line.source.as_ref().unwrap();
    assert_eq!(source.levels[0], 21);
    assert_eq!(source.levels[511], 0);
}

#[test]
fn invalid_config_never_starts_listener() {
    let mut session = Session::demo();
    for args in [
        json!({"routes":[]}),
        json!({"routes":[{"rig":1,"protocol":"artnet","wire":32768}]}),
        json!({"routes":[{"rig":1,"protocol":"sacn","wire":0}]}),
        json!({"routes":[{"rig":1,"protocol":"artnet","wire":0},{"rig":1,"protocol":"sacn","wire":1}]}),
    ] {
        assert!(session.execute("dmx_start", &args).is_err());
    }
    assert!(!session.input.running());
}

#[test]
#[ignore = "requires UDP loopback"]
fn loopback() {
    let mut s = Session::demo();
    let local = s.units[0].device.as_ref().unwrap().frame.clone();
    let args = serde_json::to_value(mixed()).unwrap();
    let start = s.execute("dmx_start", &args).unwrap();
    assert_eq!(start["routes"][0]["status"], "waiting");
    assert!(s.execute("fixture_set", &json!({"channel":2,"value":65})).is_err());
    let (art_port, sacn_port) = s.input.test_ports();
    let udp = UdpSocket::bind((LOCAL, 0)).unwrap();
    socket2::SockRef::from(&udp).set_multicast_if_v4(&LOCAL).unwrap();
    udp.set_multicast_loop_v4(true).unwrap();
    udp.set_multicast_ttl_v4(0).unwrap();
    let mut levels = [0; 512];
    levels[4] = 119;
    levels[5] = 255;
    levels[120] = 255;
    levels[121] = 255;
    udp.send_to(&artnet(0, 0, &levels), (LOCAL, art_port)).unwrap();
    udp.send_to(&sacn(301, 3, 1, 100, 0, &[77; 24]), (LOCAL, sacn_port)).unwrap();
    let wait = |s: &mut Session, value| {
        let start = Instant::now();
        loop {
            s.input.sync(&mut s.units);
            if s.units[6].live.as_ref().unwrap().frame[1][0] == value
                && s.units[0].live.as_ref().unwrap().frame[0][4] == 119
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "missing loopback data, expected {value}: {}",
                s.input.status(None)["routes"]
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut s, 77);
    udp.send_to(&sacn(301, 3, 2, 100, 0, &[88; 24]), (receiver::group(301), sacn_port)).unwrap();
    wait(&mut s, 88);
    let status = s.execute("dmx_status", &json!({"universe":2})).unwrap();
    assert_eq!(status["routes"][1]["levels"][0], 88);
    assert_eq!(s.execute("fixture_inspect", &json!({})).unwrap()["channels"][2]["value"], 119);
    assert!(s.execute("dmx_start", &json!({"routes":[]})).is_err());
    assert!(s.input.running());
    s.execute("dmx_stop", &json!({})).unwrap();
    assert!(s.units.iter().all(|u| u.live.is_none()));
    assert_eq!(s.units[0].device.as_ref().unwrap().frame, local);
    s.execute("dmx_start", &args).unwrap();
    s.execute("dmx_stop", &json!({})).unwrap();
}

#[test]
fn patch_routes_and_sparse_breaks() {
    let mut s = Session::demo();
    let mut config = Config::for_rig(&s.units, Protocol::ArtNet);
    assert_eq!(config.routes, vec![Route::new(Protocol::ArtNet, 1), Route::new(Protocol::ArtNet, 2)]);
    assert_eq!((config.routes[0].wire, config.routes[1].wire), (0, 1));
    config.routes.remove(0);
    assert_eq!(config.unmapped(&s.units), BTreeSet::from([1]));
    let mut store = Store::new(&config);
    let now = Instant::now();
    store.ingest(Protocol::ArtNet, &artnet(1, 1, &[42; 48]), LOCAL, now);
    // Missing first break on one unit, one-based exporter on another.
    s.units[6].patch.remove(0);
    for a in &mut s.units[7].patch {
        a.dmx_break += 1;
    }
    let snap = store.snapshot(now);
    apply(|n| snap.levels(n), &mut s.units);
    for bar in &s.units[6..8] {
        let live = bar.live.as_ref().unwrap();
        assert_eq!(live.frame[0], bar.device.as_ref().unwrap().frame[0]);
        assert_eq!(live.frame[1], [42; 24]);
    }
    assert!(s.units[0].live.is_none());
}

#[test]
fn standby_takes_over_only_when_primary_expires() {
    let mut cfg = mixed();
    cfg.preview = Preview::Include;
    let mut store = Store::new(&cfg);
    let t = Instant::now();
    store.ingest(Protocol::Sacn, &sacn(301, 1, 1, 120, 0, &[99]), LOCAL, t);
    store.ingest(Protocol::Sacn, &sacn(301, 2, 1, 100, 0x80, &[33]), OTHER, t + Duration::from_secs(2));
    let before = store.snapshot(t + Duration::from_millis(2499));
    assert_eq!(before.universes[&2].source.as_ref().unwrap().levels[0], 99);
    assert_eq!(before.universes[&2].active.len(), 2);
    let after = store.snapshot(t + Duration::from_millis(2500));
    assert_eq!(after.universes[&2].source.as_ref().unwrap().levels[0], 33);
    assert_eq!(after.universes[&2].active.len(), 1);
}

#[test]
fn record_starts_with_held_levels_and_uses_rig_universes() {
    let mut store = Store::new(&mixed());
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    store.ingest(Protocol::Sacn, &sacn(301, 42, 1, 100, 0, &[9; 24]), LOCAL, now);
    store.record(at(100));
    store.ingest(Protocol::ArtNet, &artnet(0, 1, &[5; 512]), LOCAL, at(200));
    // A weaker second desk is not on stage and must not be recorded.
    store.ingest(Protocol::Sacn, &sacn(301, 43, 1, 50, 0, &[200; 24]), OTHER, at(250));
    store.ingest(Protocol::ArtNet, &artnet(0, 2, &[6; 512]), LOCAL, at(300));
    let take = store.recorder.take().unwrap().finish(at(1100));
    assert_eq!((take.seconds(), take.universes()), (1., 2));
    let mut p = Player::new(Arc::new(take));
    p.seek(0.);
    assert!(p.universe(1).is_none() && p.universe(2).unwrap()[..25] == [[9; 24].as_slice(), &[0]].concat());
    p.seek(0.15);
    assert_eq!(p.universe(1).unwrap()[511], 5);
    p.seek(0.9);
    assert_eq!((p.universe(1).unwrap()[0], p.universe(2).unwrap()[0]), (6, 9));
}
