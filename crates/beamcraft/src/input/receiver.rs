//! One socket worker per protocol. The renderer takes a snapshot of the
//! latest selected frames, never a backlog of old UDP datagrams.
use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::take::Recorder;

use super::{Config, Preview, Protocol, Route, Snapshot, Universe, wire};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Identity {
    Ip(Ipv4Addr),
    Cid([u8; 16]),
}

#[derive(Clone)]
pub(crate) struct Source {
    pub ip: Ipv4Addr,
    pub cid: Option<[u8; 16]>,
    pub name: String,
    pub preview: bool,
    pub priority: u8,
    pub sequence: u8,
    pub last: Instant,
    pub rate: f32,
    pub slots: usize,
    pub levels: [u8; 512],
}

impl Source {
    fn id(&self) -> Identity {
        self.cid.map_or(Identity::Ip(self.ip), Identity::Cid)
    }
}

struct Line {
    route: Route,
    sources: Vec<Source>,
    // Retain the last accepted image even if the source disappears between UI frames.
    held: Option<Source>,
    frames: u64,
    filtered: u64,
    reordered: u64,
}

impl Line {
    fn select(&mut self, now: Instant) {
        let timeout = self.route.protocol.timeout();
        self.sources.retain(|s| now.saturating_duration_since(s.last) < timeout);
        let current = self.held.as_ref().map(Source::id);
        // Keep the incumbent on ties. Do not mix independent desks byte by
        // byte (that could synthesize nonsensical pan/tilt and wheel values).
        if let Some(best) = self.sources.iter().max_by_key(|s| (s.priority, current == Some(s.id()))) {
            self.held = Some(best.clone());
        }
    }

    fn ingest(&mut self, p: &wire::Packet<'_>, ip: Ipv4Addr, preview: Preview, now: Instant) {
        if self.route.source.is_some_and(|pin| pin != ip)
            || (p.cid.is_some()
                && !p.terminated
                && matches!((preview, p.preview), (Preview::Ignore, true) | (Preview::Only, false)))
        {
            self.filtered += 1;
            return;
        }
        self.select(now);
        let id = p.cid.map_or(Identity::Ip(ip), Identity::Cid);
        let existing = self.sources.iter().position(|s| s.id() == id);
        if p.terminated {
            if let Some(i) = existing {
                self.sources.remove(i);
                self.select(now);
            }
            return;
        }
        let source = if let Some(i) = existing {
            let previous = &mut self.sources[i];
            let delta = p.sequence.wrapping_sub(previous.sequence) as i8;
            let old = match self.route.protocol {
                Protocol::Sacn => (-19..=0).contains(&delta),
                Protocol::ArtNet => {
                    p.sequence != 0
                        && previous.sequence != 0
                        && delta <= 0
                        && now.duration_since(previous.last) < Duration::from_secs(1)
                }
            };
            if old {
                self.reordered += 1;
                return;
            }
            let elapsed = now.saturating_duration_since(previous.last).as_secs_f32();
            if elapsed > 0. {
                // Smooth inter-arrival times before taking the reciprocal so
                // two datagrams read back-to-back cannot inflate the rate.
                previous.rate =
                    if previous.rate == 0. { elapsed.recip() } else { (0.8 / previous.rate + 0.2 * elapsed).recip() };
            }
            previous
        } else {
            // Bound memory even on a noisy network with constantly changing CIDs.
            if self.sources.len() >= 32 {
                self.filtered += 1;
                return;
            }
            self.sources.push(Source {
                ip,
                cid: p.cid,
                name: String::new(),
                priority: 0,
                preview: false,
                sequence: 0,
                last: now,
                rate: 0.,
                slots: 0,
                levels: [0; 512],
            });
            self.sources.last_mut().unwrap()
        };
        source.ip = ip;
        if source.name.as_bytes() != p.name {
            source.name = String::from_utf8_lossy(p.name).into_owned();
        }
        source.priority = p.priority;
        source.preview = p.preview;
        source.sequence = p.sequence;
        source.last = now;
        source.slots = p.slots.len();
        source.levels[..p.slots.len()].copy_from_slice(p.slots);
        source.levels[p.slots.len()..].fill(0);
        self.frames += 1;
        self.select(now);
    }

    fn snapshot(&mut self, now: Instant) -> Universe {
        self.select(now);
        Universe {
            source: self.held.clone(),
            active: self.sources.iter().map(|s| (s.ip, s.priority)).collect(),
            frames: self.frames,
            filtered: self.filtered,
            reordered: self.reordered,
        }
    }
}

pub(super) struct Store {
    preview: Preview,
    lines: BTreeMap<(Protocol, u16), Vec<Line>>,
    ignored: u64,
    unmapped: u64,
    error: Option<String>,
    pub(super) recorder: Option<Recorder>,
}

impl Store {
    pub(super) fn new(config: &Config) -> Self {
        let mut lines = BTreeMap::<_, Vec<_>>::new();
        for route in &config.routes {
            lines.entry((route.protocol, route.wire)).or_default().push(Line {
                route: route.clone(),
                sources: Vec::new(),
                held: None,
                frames: 0,
                filtered: 0,
                reordered: 0,
            });
        }
        Self { preview: config.preview, lines, ignored: 0, unmapped: 0, error: None, recorder: None }
    }

    pub(super) fn ingest(&mut self, protocol: Protocol, bytes: &[u8], ip: Ipv4Addr, now: Instant) {
        let Some(packet) = wire::parse(protocol, bytes) else {
            self.ignored += 1;
            return;
        };
        let Some(lines) = self.lines.get_mut(&(protocol, packet.wire)) else {
            self.unmapped += 1;
            return;
        };
        for line in lines {
            line.ingest(&packet, ip, self.preview, now);
            if let (Some(recorder), Some(source)) = (&mut self.recorder, &line.held) {
                recorder.levels(line.route.rig, &source.levels, now);
            }
        }
    }

    /// Start with the levels already on stage.
    pub(super) fn record(&mut self, now: Instant) {
        let mut recorder = Recorder::new(now);
        for line in self.lines.values().flatten() {
            if let Some(source) = &line.held {
                recorder.levels(line.route.rig, &source.levels, now);
            }
        }
        self.recorder = Some(recorder);
    }

    pub(super) fn snapshot(&mut self, now: Instant) -> Snapshot {
        Snapshot {
            universes: self.lines.values_mut().flatten().map(|l| (l.route.rig, l.snapshot(now))).collect(),
            ignored: self.ignored,
            unmapped: self.unmapped,
            error: self.error.clone(),
        }
    }
}

pub(super) struct Receiver {
    store: Arc<Mutex<Store>>,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    #[cfg(test)]
    pub(super) ports: BTreeMap<Protocol, u16>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

impl Receiver {
    pub(super) fn snapshot(&self) -> Snapshot {
        self.store.lock().unwrap().snapshot(Instant::now())
    }

    pub(super) fn record(&self) {
        self.store.lock().unwrap().record(Instant::now());
    }

    pub(super) fn with_recorder<T>(&self, f: impl FnOnce(&mut Option<Recorder>) -> T) -> T {
        f(&mut self.store.lock().unwrap().recorder)
    }

    pub(super) fn start(config: &Config) -> Result<Self, String> {
        let mut receiver = Self {
            store: Arc::new(Mutex::new(Store::new(config))),
            stop: Arc::new(AtomicBool::new(false)),
            workers: vec![],
            #[cfg(test)]
            ports: BTreeMap::new(),
        };
        for protocol in [Protocol::ArtNet, Protocol::Sacn] {
            if !config.routes.iter().any(|r| r.protocol == protocol) {
                continue;
            }
            // Isolate integration tests from local consoles and visualizers.
            let port = if cfg!(test) { 0 } else { protocol.input_port(config.interface) };
            let socket = listen(config, protocol, port)
                .map_err(|e| format!("{} on {}:{}: {e}", protocol.label(), config.interface, port))?;
            #[cfg(test)]
            receiver.ports.insert(protocol, socket.local_addr().unwrap().port());
            let store = receiver.store.clone();
            let stop = receiver.stop.clone();
            let worker = thread::Builder::new()
                .name(format!("beamcraft-{}", protocol.label()))
                .spawn(move || {
                    let mut packet = [0u8; 65536];
                    while !stop.load(Ordering::Relaxed) {
                        match socket.recv_from(&mut packet) {
                            Ok((n, SocketAddr::V4(peer))) => {
                                store.lock().unwrap().ingest(protocol, &packet[..n], *peer.ip(), Instant::now())
                            }
                            Ok(_) => (),
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                                ) =>
                            {
                                continue;
                            }
                            Err(e) => {
                                store.lock().unwrap().error = Some(format!("{} receive failed: {e}", protocol.label()));
                                break;
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
            receiver.workers.push(worker);
        }
        Ok(receiver)
    }
}

pub(super) fn group(wire: u16) -> Ipv4Addr {
    let [hi, lo] = wire.to_be_bytes();
    Ipv4Addr::new(239, 255, hi, lo)
}

fn listen(config: &Config, protocol: Protocol, port: u16) -> io::Result<UdpSocket> {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.set_reuse_address(true)?;
    #[cfg(target_vendor = "apple")]
    socket.set_reuse_port(true)?;
    #[cfg(target_os = "linux")]
    socket.set_multicast_all_v4(false)?;
    // Multicast and subnet broadcast require a wildcard bind. On macOS
    // and Linux, scope the receiving socket itself to the chosen adapter.
    if !config.interface.is_unspecified() {
        let adapter = if_addrs::get_if_addrs()?
            .into_iter()
            .find(|i| i.ip() == config.interface)
            .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "Interface no longer available"))?;
        #[cfg(target_vendor = "apple")]
        socket.bind_device_by_index_v4(Some(
            adapter
                .index
                .and_then(std::num::NonZeroU32::new)
                .ok_or_else(|| io::Error::other("Unknown interface index"))?,
        ))?;
        #[cfg(target_os = "linux")]
        socket.bind_device(Some(adapter.name.as_bytes()))?;
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        let _ = adapter;
    }
    let bind_ip =
        if protocol == Protocol::ArtNet && config.interface.is_loopback() && port != protocol.port() && port != 0 {
            config.interface
        } else {
            Ipv4Addr::UNSPECIFIED
        };
    socket.bind(&SocketAddr::from((bind_ip, port)).into())?;
    let socket = UdpSocket::from(socket);
    socket.set_read_timeout(Some(Duration::from_millis(30)))?;
    if protocol == Protocol::Sacn {
        let mut joined = std::collections::BTreeSet::new();
        for route in &config.routes {
            if route.protocol == protocol && joined.insert(route.wire) {
                socket
                    .join_multicast_v4(&group(route.wire), &config.interface)
                    .map_err(|e| io::Error::new(e.kind(), format!("Cannot join sACN {}: {e}", route.wire)))?;
            }
        }
    }
    Ok(socket)
}
