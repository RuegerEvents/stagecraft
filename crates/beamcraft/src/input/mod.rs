//! BeamCraft network input. Socket workers never own the rig or lock the UI.
#[cfg(test)]
pub(crate) mod packets;
pub mod panel;
mod receiver;
#[cfg(test)]
mod tests;
mod wire;

use crate::rig::Unit;
use receiver::{Receiver, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr},
    path::Path,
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
    key: String,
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

    pub fn running(&self) -> bool {
        self.receiver.is_some()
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
        self.receiver = None;
        self.snapshot = Snapshot::default();
        for u in units {
            u.live = None;
        }
    }
    pub fn sync(&mut self, units: &mut [Unit]) {
        if let Some(r) = &self.receiver {
            self.snapshot = r.snapshot();
            apply(&self.snapshot, units);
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
            "running":self.running(),"interface":self.config.interface,"preview":self.config.preview,
            "interfaces":interfaces,"routes":routes,"ignored":self.snapshot.ignored,
            "unmapped":self.snapshot.unmapped,"error":self.snapshot.error
        })
    }
}

// MVR break 0 addresses the first GDTF break. Keep unpatched and unmapped
// bytes at their local values. Never spill into another universe implicitly.
fn apply(snapshot: &Snapshot, units: &mut [Unit]) {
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
            let Some(line) = snapshot.universes.get(&address.universe()) else { continue };
            let index = (address.dmx_break - base) as usize;
            let Some(local) = device.frame.get(index) else { continue };
            if local.is_empty() {
                continue;
            }
            let live = u.live.get_or_insert_with(|| device.clone());
            if let Some(source) = &line.source {
                let slots = &source.levels[address.address() as usize - 1..];
                let count = slots.len().min(local.len());
                live.frame[index][..count].copy_from_slice(&slots[..count]);
            }
        }
    }
}
