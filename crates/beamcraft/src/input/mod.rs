//! BeamCraft network input. Socket workers never own the rig or lock the UI.
#[cfg(test)]
pub(crate) mod packets;
pub mod panel;
mod receiver;
#[cfg(test)]
mod tests;
mod wire;

use crate::{
    rig::Unit,
    take::{Levels, Player, Take},
};
use receiver::{Receiver, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    ArtNet,
    Sacn,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::ArtNet => "Art-Net",
            Self::Sacn => "sACN",
        }
    }
    pub fn port(self) -> u16 {
        match self {
            Self::ArtNet => 6454,
            Self::Sacn => 5568,
        }
    }
    // A second local visualizer may own the standard Art-Net socket.
    // The override is process-local and cannot change a desk-facing route.
    pub fn input_port(self, interface: Ipv4Addr) -> u16 {
        if self == Self::ArtNet
            && interface.is_loopback()
            && let Some(p) = std::env::var("BEAMCRAFT_LOOPBACK_ARTNET_PORT")
                .ok()
                .and_then(|v| v.parse::<u16>().ok())
                .filter(|&p| p >= 1024 && p != 5568)
        {
            return p;
        }
        self.port()
    }
    pub fn range(self) -> std::ops::RangeInclusive<u16> {
        match self {
            Self::ArtNet => 0..=32767,
            Self::Sacn => 1..=63999,
        }
    }
    fn timeout(self) -> Duration {
        match self {
            Self::ArtNet => Duration::from_secs(5),
            Self::Sacn => Duration::from_millis(2500),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preview {
    #[default]
    Ignore,
    Include,
    Only,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub protocol: Protocol,
    pub wire: u16,
    pub rig: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Ipv4Addr>,
}

impl Route {
    pub fn new(protocol: Protocol, rig: u32) -> Self {
        let wire = rig.saturating_sub(u32::from(protocol == Protocol::ArtNet)).try_into().unwrap_or(u16::MAX);
        Self { protocol, rig, wire, source: None }
    }
}

fn any() -> Ipv4Addr {
    Ipv4Addr::UNSPECIFIED
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "any")]
    pub interface: Ipv4Addr,
    #[serde(default)]
    pub preview: Preview,
    pub routes: Vec<Route>,
}

impl Config {
    pub fn for_rig(units: &[Unit], protocol: Protocol) -> Self {
        let universes: BTreeSet<_> =
            units.iter().flat_map(|u| &u.patch).filter(|a| a.absolute > 0).map(|a| a.universe()).collect();
        Self {
            interface: any(),
            preview: Preview::Ignore,
            routes: universes.into_iter().map(|u| Route::new(protocol, u)).collect(),
        }
    }

    pub fn unmapped(&self, units: &[Unit]) -> BTreeSet<u32> {
        let mut used: BTreeSet<_> =
            units.iter().flat_map(|u| &u.patch).filter(|a| a.absolute > 0).map(|a| a.universe()).collect();
        for r in &self.routes {
            used.remove(&r.rig);
        }
        used
    }

    fn validate(&self) -> Result<(), String> {
        if self.routes.is_empty() {
            return Err("Add a universe route first".into());
        }
        let mut seen = BTreeSet::new();
        for r in &self.routes {
            if r.rig == 0 || !seen.insert(r.rig) {
                return Err(format!("Rig universe {} must be positive and mapped only once", r.rig));
            }
            if !r.protocol.range().contains(&r.wire) {
                return Err(format!("Invalid {} universe {}", r.protocol.label(), r.wire));
            }
            if r.source.is_some_and(|ip| ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()) {
                return Err("Source must be a sender IPv4 address".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Universe {
    pub source: Option<Source>,
    pub active: Vec<(Ipv4Addr, u8)>,
    pub frames: u64,
    pub filtered: u64,
    pub reordered: u64,
}
impl Universe {
    pub fn state(&self) -> &'static str {
        if self.source.is_none() {
            "waiting"
        } else if self.active.is_empty() {
            "lost"
        } else {
            "receiving"
        }
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub universes: BTreeMap<u32, Universe>,
    pub ignored: u64,
    pub unmapped: u64,
    pub error: Option<String>,
}

impl Snapshot {
    /// None without a route, Some(None) before the first frame.
    fn levels(&self, universe: u32) -> Option<Option<&Levels>> {
        Some(self.universes.get(&universe)?.source.as_ref().map(|s| &s.levels))
    }
}

pub fn interfaces() -> Result<Vec<(String, Ipv4Addr)>, String> {
    let mut list = Vec::new();
    for nic in if_addrs::get_if_addrs().map_err(|e| e.to_string())? {
        if let IpAddr::V4(ip) = nic.ip() {
            list.push((nic.name, ip));
        }
    }
    list.sort();
    list.dedup();
    Ok(list)
}

pub struct Input {
    pub config: Config,
    pub snapshot: Snapshot,
    receiver: Option<Receiver>,
    playback: Option<Playback>,
    /// A take that ended, waiting for the show to store it.
    pub finished: Option<Take>,
    key: String,
}

/// A recorded take in place of the network.
struct Playback {
    name: String,
    start: Instant,
    player: Player,
    /// Follow the recorded camera until the operator takes over.
    follow: bool,
}

impl Input {
    #[cfg(test)]
    pub(crate) fn test_ports(&self) -> (u16, u16) {
        let ports = &self.receiver.as_ref().unwrap().ports;
        (ports[&Protocol::ArtNet], ports[&Protocol::Sacn])
    }

    pub fn new(units: &[Unit]) -> Self {
        Self {
            config: Config::for_rig(units, Protocol::Sacn),
            snapshot: Snapshot::default(),
            receiver: None,
            playback: None,
            finished: None,
            key: "demo".into(),
        }
    }

    pub fn set_path(&mut self, path: &Path) {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        self.key = format!("{:x}", Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
    }

    pub fn set_link_key(&mut self, key: &str) {
        self.key = format!("stagecraft-{:x}", Sha256::digest(key.as_bytes()));
    }

    fn settings_file(&self) -> Result<std::path::PathBuf, String> {
        let root = dirs::config_local_dir().ok_or("No local settings directory")?;
        Ok(root.join("BeamCraft").join("input").join(format!("{}.json", self.key)))
    }

    pub fn save(&self) -> Result<(), String> {
        self.config.validate()?;
        let path = self.settings_file()?;
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(path, serde_json::to_vec_pretty(&self.config).unwrap()).map_err(|e| e.to_string())
    }

    pub fn recall(&mut self) -> Result<(), String> {
        if self.running() {
            return Err("Stop input before loading a setup".into());
        }
        let data = std::fs::read(self.settings_file()?).map_err(|e| e.to_string())?;
        let config: Config = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        config.validate()?;
        self.config = config;
        Ok(())
    }

    /// The rig follows the network or a take. Local controls are locked.
    pub fn running(&self) -> bool {
        self.receiver.is_some() || self.playback.is_some()
    }

    pub fn receiving(&self) -> bool {
        self.receiver.is_some()
    }

    pub fn record(&mut self) -> Result<(), String> {
        if self.recording().is_some() {
            return Err("Already recording".into());
        }
        self.receiver.as_ref().ok_or("Start DMX input before recording")?.record();
        Ok(())
    }

    pub fn recording(&self) -> Option<Duration> {
        self.receiver.as_ref()?.with_recorder(|r| Some(r.as_ref()?.elapsed(Instant::now())))
    }

    pub fn finish_recording(&mut self) -> bool {
        let now = Instant::now();
        let take = self.receiver.as_ref().and_then(|r| r.with_recorder(Option::take)).map(|r| r.finish(now));
        let done = take.is_some();
        self.finished = take.or(self.finished.take());
        done
    }

    /// Note the camera while recording.
    pub fn record_camera(&self, pose: stagecraft_mvr::link::Camera) {
        if let Some(r) = &self.receiver {
            r.with_recorder(|r| {
                if let Some(r) = r {
                    r.camera(pose, Instant::now());
                }
            });
        }
    }

    pub fn play(&mut self, name: &str, take: Arc<Take>, units: &mut [Unit]) -> Result<(), String> {
        if self.receiving() {
            return Err("Stop DMX input before playing a recording".into());
        }
        self.stop(units);
        let start = Instant::now();
        self.playback = Some(Playback { name: name.into(), start, player: Player::new(take), follow: true });
        self.sync(units);
        Ok(())
    }

    /// Name, position and length in seconds.
    pub fn playing(&self) -> Option<(&str, f64, f64)> {
        let p = self.playback.as_ref()?;
        Some((&p.name, p.start.elapsed().as_secs_f64(), p.player.take.seconds()))
    }

    pub fn playback_camera(&self) -> Option<stagecraft_mvr::link::Camera> {
        let p = self.playback.as_ref().filter(|p| p.follow && p.player.take.has_moves())?;
        p.player.take.camera(p.start.elapsed().as_secs_f64())
    }

    pub fn release_camera(&mut self) {
        if let Some(p) = &mut self.playback {
            p.follow = false;
        }
    }

    pub fn start(&mut self, config: Config, units: &mut [Unit]) -> Result<(), String> {
        config.validate()?;
        let receiver = Receiver::start(&config)?;
        self.stop(units);
        self.config = config;
        self.receiver = Some(receiver);
        self.sync(units);
        Ok(())
    }
    pub fn stop(&mut self, units: &mut [Unit]) {
        self.finish_recording();
        self.receiver = None;
        self.playback = None;
        self.snapshot = Snapshot::default();
        for u in units {
            u.live = None;
        }
    }
    pub fn sync(&mut self, units: &mut [Unit]) {
        if let Some(r) = &self.receiver {
            self.snapshot = r.snapshot();
            let full = r.with_recorder(|r| r.as_ref().is_some_and(|r| r.full(Instant::now())));
            apply(|n| self.snapshot.levels(n), units);
            if full {
                self.finish_recording();
            }
        } else if let Some(p) = &mut self.playback {
            let at = p.start.elapsed().as_secs_f64();
            if at >= p.player.take.seconds() {
                self.stop(units);
            } else {
                p.player.seek(at);
                apply_take(&p.player, units);
            }
        }
    }

    pub fn status(&self, universe: Option<u32>) -> Value {
        let now = Instant::now();
        let routes: Vec<_> = self
            .config
            .routes
            .iter()
            .map(|route| {
                let mut out = json!(route);
                out["port"] = json!(route.protocol.input_port(self.config.interface));
                out["status"] = json!("stopped");
                if let Some(line) = self.snapshot.universes.get(&route.rig) {
                    out["status"] = json!(line.state());
                    out["frames"] = json!(line.frames);
                    out["filtered"] = json!(line.filtered);
                    out["out_of_order"] = json!(line.reordered);
                    out["sources"] =
                        json!(line.active.iter().map(|(ip, p)| json!({"ip":ip,"priority":p})).collect::<Vec<_>>());
                    if let Some(src) = &line.source {
                        out["sender"] = json!({
                            "ip":src.ip,"name":src.name,"priority":src.priority,
                            "cid":src.cid.map(stagecraft_mvr::Uuid::from_bytes).map(|id|id.to_string()),
                            "sequence":src.sequence,"slots":src.slots,"preview":src.preview,
                            "age_ms":now.saturating_duration_since(src.last).as_millis(),
                            "hz":if line.active.is_empty(){0.}else{src.rate}
                        });
                        if universe == Some(route.rig) {
                            out["levels"] = json!(src.levels.as_slice());
                        }
                    }
                }
                out
            })
            .collect();
        let interfaces: Vec<_> =
            interfaces().unwrap_or_default().into_iter().map(|(name, ip)| json!({"name":name,"ip":ip})).collect();
        json!({
            "running":self.receiving(),"recording_s":self.recording().map(|d|d.as_secs_f64()),
            "playing":self.playing().map(|(name,at,length)|json!({"name":name,"at_s":at,"length_s":length})),"interface":self.config.interface,"preview":self.config.preview,
            "interfaces":interfaces,"routes":routes,"ignored":self.snapshot.ignored,
            "unmapped":self.snapshot.unmapped,"error":self.snapshot.error
        })
    }
}

/// Put the levels of a take on the rig, as live input does.
pub fn apply_take(player: &Player, units: &mut [Unit]) {
    apply(|n| player.universe(n).map(Some), units);
}

// MVR break 0 addresses the first GDTF break. Keep unpatched and unmapped
// bytes at their local values. Never spill into another universe implicitly.
//
// The source gives None for a universe without a route, and Some(None) for
// one that waits for its first frame.
fn apply<'a>(source: impl Fn(u32) -> Option<Option<&'a Levels>>, units: &mut [Unit]) {
    for u in units {
        let Some(device) = u.device.as_ref() else { continue };
        // Some exporters use one-based breaks. Switch only with evidence
        // (a break equal to the count), never shift an isolated second break.
        let base = u32::from(
            !u.patch.iter().any(|a| a.dmx_break == 0)
                && u.patch.iter().any(|a| a.dmx_break as usize == device.frame.len()),
        );
        for address in &u.patch {
            if address.absolute == 0 {
                continue;
            }
            let Some(line) = source(address.universe()) else { continue };
            let index = (address.dmx_break - base) as usize;
            let Some(local) = device.frame.get(index) else { continue };
            if local.is_empty() {
                continue;
            }
            let live = u.live.get_or_insert_with(|| device.clone());
            if let Some(levels) = line {
                let slots = &levels[address.address() as usize - 1..];
                let count = slots.len().min(local.len());
                live.frame[index][..count].copy_from_slice(&slots[..count]);
            }
        }
    }
}
