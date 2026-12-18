//! Local additions to the imported stage. All lengths are millimetres.
use crate::{media::Clip, rig::Unit};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stagecraft_mvr::Uuid;
use std::path::Path;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Person,
    Wall,
    Projector,
}

#[derive(Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub position: [f32; 3],
    pub target: [f32; 3],
    pub yaw: f32,
    pub width: f32,
    pub height: f32,
    pub brightness: f32,
    pub name: String,
    #[serde(skip)]
    pub clip: Option<Clip>,
}

impl Item {
    pub fn new(args: &Value) -> Result<Self, String> {
        let kind: Kind = serde_json::from_value(args["kind"].clone()).map_err(|e| e.to_string())?;
        let mut item = Self {
            kind,
            position: serde_json::from_value(args["position"].clone()).map_err(|_| "Expected position [x,y,z]")?,
            target: [0.; 3],
            yaw: 0.,
            width: 4000.,
            height: if kind == Kind::Person { 1800. } else { 2250. },
            brightness: 1.,
            name: "Person".into(),
            clip: None,
        };
        if kind != Kind::Person {
            let path = Path::new(args["path"].as_str().ok_or("Choose a local image or clip")?);
            item.name = path.file_name().unwrap_or_default().to_string_lossy().into();
            item.clip = Some(Clip::load(path)?);
        }
        item.update(args)?;
        Ok(item)
    }
    pub fn update(&mut self, args: &Value) -> Result<(), String> {
        let mut fields = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        for key in ["position", "target", "yaw", "height", "width", "brightness"] {
            if let Some(v) = args.get(key) {
                fields[key] = v.clone();
            }
        }
        let mut next: Self = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        next.validate()?;
        next.clip = self.clip.take();
        *self = next;
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        if !self.position.into_iter().chain(self.target).all(|n| n.abs() <= 1_000_000.)
            || !self.yaw.is_finite()
            || !(10.0..=100_000.).contains(&self.width)
            || !(10.0..=100_000.).contains(&self.height)
            || !(0.0..=5.).contains(&self.brightness)
        {
            return Err("Invalid stage coordinates, size or brightness".into());
        }
        if self.kind == Kind::Projector && Vec3::from(self.target).distance(Vec3::from(self.position)) < 100. {
            return Err("Projector target must be at least 100 mm from the lens".into());
        }
        Ok(())
    }
    pub fn placement(&self) -> Mat4 {
        let scale = if self.kind == Kind::Person {
            Vec3::splat(self.height / 1800.)
        } else {
            Vec3::new(self.width, 1., self.height)
        };
        Mat4::from_translation(self.position.into())
            * Mat4::from_rotation_z(self.yaw.to_radians())
            * Mat4::from_scale(scale)
    }
    pub fn projection(&self, layer: usize) -> [[f32; 4]; 4] {
        let p = Vec3::from(self.position);
        let ray = Vec3::from(self.target) - p;
        let z = ray.normalize_or_zero();
        let x =
            glam::Quat::from_axis_angle(z, self.yaw.to_radians()) * z.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::X);
        let y = x.cross(z);
        let d = ray.length();
        [
            p.extend(layer as f32).to_array(),
            (x * d / self.width).extend(d).to_array(),
            (y * d / self.height).extend(0.).to_array(),
            z.extend(self.brightness).to_array(),
        ]
    }
}

pub fn validate_items(items: &[Item]) -> Result<(), String> {
    if items.iter().filter_map(|item| item.clip.as_ref()).map(|clip| clip.frames.len()).sum::<usize>() > 512 {
        return Err("Decoded media exceeds 512 MiB".into());
    }
    if items.len() > 80
        || items.iter().filter(|i| i.kind == Kind::Projector).count() > 4
        || items.iter().filter(|i| i.kind != Kind::Person).count() > 12
    {
        return Err("A scene supports 80 additions, including 12 media items and up to four projectors".into());
    }
    Ok(())
}

pub fn wall() -> stagecraft_gdtf::Mesh {
    stagecraft_gdtf::Mesh {
        positions: vec![[-0.5, 0., 0.], [0.5, 0., 0.], [0.5, 0., 1.], [-0.5, 0., 1.]],
        normals: vec![[0., -1., 0.]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Fog {
    pub wind: [f32; 3],
    pub sources: Vec<Source>,
    #[serde(skip)]
    elapsed: f32,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Source {
    pub uuid: Uuid,
    pub channel: usize,
    pub fan: Option<usize>,
    #[serde(default = "haze")]
    pub kind: String,
    #[serde(skip)]
    history: [f32; 8],
}
fn haze() -> String {
    "haze".into()
}
impl Fog {
    pub fn detect(units: &[Unit]) -> Self {
        let sources = units
            .iter()
            .filter_map(|u| {
                let channels = &u.device.as_ref()?.runtime.channels;
                let index = |attr: &str| {
                    channels
                        .iter()
                        .position(|c| c.patch.attribute.trim_end_matches(char::is_numeric).eq_ignore_ascii_case(attr))
                };
                let (channel, kind) =
                    index("Fog").map(|i| (i, "fog")).or_else(|| index("Haze").map(|i| (i, "haze")))?;
                Some(Source { uuid: u.uuid, channel, kind: kind.into(), fan: index("Fan"), history: [0.; 8] })
            })
            .take(8)
            .collect();
        Self { sources, ..Default::default() }
    }
    pub fn set(&mut self, args: &Value, units: &[Unit]) -> Result<(), String> {
        let mut next = self.clone();
        if let Some(w) = args.get("wind") {
            next.wind = serde_json::from_value(w.clone()).map_err(|_| "Expected wind [x,y,z]")?;
        }
        if let Some(s) = args.get("sources") {
            next.sources = serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
        }
        if next.sources.len() > 8 || next.wind.iter().any(|v| !v.is_finite() || v.abs() > 10.) {
            return Err("Use up to eight sources and wind within ±10 m/s".into());
        }
        for s in &next.sources {
            let n = units
                .iter()
                .find(|u| u.uuid == s.uuid)
                .and_then(|u| u.device.as_ref())
                .ok_or("Missing fog fixture")?
                .runtime
                .channels
                .len();
            if s.channel >= n || s.fan.is_some_and(|i| i >= n) || !matches!(s.kind.as_str(), "fog" | "haze") {
                return Err("Invalid source type or channel".into());
            }
        }
        *self = next;
        Ok(())
    }
    pub fn advance(&mut self, units: &[Unit], dt: f32) -> bool {
        self.elapsed += dt.clamp(0., 8.);
        let shifts = (self.elapsed / 0.8) as usize;
        self.elapsed %= 0.8;
        let mut active = false;
        for s in &mut self.sources {
            let Some(unit) = units.iter().find(|u| u.uuid == s.uuid && !u.hidden) else { continue };
            let level = output(unit, s.channel);
            // Keep short bursts through the end of their sample interval.
            s.history[0] = s.history[0].max(level);
            for _ in 0..shifts {
                s.history.rotate_right(1);
                s.history[0] = level;
            }
            active |= s.history.iter().any(|x| *x > 0.);
        }
        active
    }
    pub fn effects(&self, units: &[Unit], out: &mut lighting_renderer::Effects) {
        for s in &self.sources {
            let Some(u) = units.iter().find(|u| u.uuid == s.uuid && !u.hidden) else { continue };
            let mut h = s.history;
            h[0] = h[0].max(output(u, s.channel));
            if h.iter().all(|v| *v <= 0.) {
                continue;
            }
            let fan = s.fan.map_or(0.5, |i| output(u, i));
            let fog = s.kind == "fog";
            let axis = if fog { Vec3::Z } else { Vec3::NEG_Y };
            let velocity = u.world.transform_vector3(axis).normalize_or_zero()
                * (if fog { 1.7 } else { 0.42 } + fan * 1.6)
                + Vec3::from(self.wind)
                + Vec3::Z * 0.15;
            let layer = out.counts[1] as usize;
            if layer >= 8 {
                break;
            }
            out.plumes[layer] = [
                u.world.w_axis.truncate().extend(if fog { 0.17 } else { 0.45 }).to_array(),
                velocity.extend(if fog { 0.25 } else { 0.52 }).to_array(),
                h[..4].try_into().unwrap(),
                h[4..].try_into().unwrap(),
            ];
            out.counts[1] += 1.;
        }
        out.drift[3] = self.elapsed;
    }
}
fn output(unit: &Unit, index: usize) -> f32 {
    let Some(d) = unit.live.as_ref().or(unit.device.as_ref()) else { return 0. };
    let Some(ch) = d.runtime.channels.get(index) else { return 0. };
    ch.read(&d.breaks()).unwrap_or_default() as f32 / ch.max as f32
}

pub fn item_info(items: &[Item]) -> Value {
    Value::Array(
        items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut value = json!(item);
                value["index"] = json!(index);
                value["frames"] = json!(item.clip.as_ref().map(|c| c.frames.len()));
                value
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emission_tracks_dmx_and_airflow_then_dissipates() {
        let mut s = crate::Session::demo();
        let id = s.units[6].uuid;
        let mut fog = Fog::default();
        fog.set(&json!({"sources":[{"uuid":id,"channel":0,"kind":"fog"}],"wind":[1,0,0]}), &s.units).unwrap();
        assert!(fog.set(&json!({"wind":[12,1,1]}), &s.units).is_err());
        let mut settings = lighting_renderer::Effects::default();
        s.units[6].device.as_mut().unwrap().set(0, 255).unwrap();
        assert!(fog.advance(&s.units, 1.));
        fog.effects(&s.units, &mut settings);
        assert_eq!(settings.counts[1], 1.);
        assert_eq!(settings.plumes[0][1][0], 1.);
        s.units[6].device.as_mut().unwrap().set(0, 0).unwrap();
        assert!(fog.advance(&s.units, 0.1));
        assert!(!fog.advance(&s.units, 8.));
    }
}
