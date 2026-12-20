//! Named snapshots of the simulated fixture levels.

use crate::rig::Unit;
use fixturecraft::Session as Device;
use serde::{Deserialize, Serialize};
use stagecraft_mvr::Uuid;
use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

type Frame = Vec<Vec<u8>>;

#[derive(Default, Serialize, Deserialize)]
pub struct Looks {
    looks: BTreeMap<String, Look>,
    #[serde(skip)]
    fade: Option<Fade>,
    // Two named cues may intentionally have identical levels.
    #[serde(skip)]
    preferred: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Look {
    fixtures: BTreeMap<Uuid, Levels>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Levels {
    mode: String,
    fixture_type: String,
    profile_hash: Option<[u8; 32]>,
    frame: Frame,
}

struct Fade {
    start: Instant,
    duration: Duration,
    look: Look,
    from: BTreeMap<Uuid, Frame>,
}

impl Looks {
    pub fn store(&mut self, name: &str, units: &[Unit]) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a look name".into());
        }
        let mut fixtures = BTreeMap::new();
        for unit in units {
            let Some(device) = unit.live.as_ref().or(unit.device.as_ref()) else { continue };
            let levels = Levels {
                mode: device.mode.clone(),
                fixture_type: device.file.fixture.fixture_type_id.clone(),
                profile_hash: unit.profile.as_ref().map(|(hash, _)| *hash),
                frame: device.frame.clone(),
            };
            if fixtures.insert(unit.uuid, levels).is_some() {
                return Err(format!("Duplicate fixture UUID {}", unit.uuid));
            }
        }
        if fixtures.is_empty() {
            return Err("No fixture levels to store".into());
        }
        self.looks.insert(name.to_owned(), Look { fixtures });
        self.preferred = Some(name.to_owned());
        Ok(())
    }

    pub fn recall(&mut self, name: &str, units: &mut [Unit], seconds: f32) -> Result<(), String> {
        let duration = Duration::try_from_secs_f32(seconds).map_err(|_| "Invalid fade duration")?;
        let look = self.looks.get(name.trim()).ok_or("Unknown look")?;
        let targets = look.resolve(units)?;
        self.preferred = Some(name.trim().to_owned());
        if duration.is_zero() {
            let frames = targets.iter().map(|(index, levels)| (*index, levels.frame.clone())).collect();
            apply(units, frames);
            self.cancel();
        } else {
            let from = targets
                .iter()
                .map(|(index, _)| {
                    let unit = &units[*index];
                    (unit.uuid, unit.device.as_ref().unwrap().frame.clone())
                })
                .collect();
            self.fade = Some(Fade { start: Instant::now(), duration, look: look.clone(), from });
        }
        Ok(())
    }

    /// Sample absolute timeline positions without advancing a wall-clock fade.
    pub fn sample(&self, units: &mut [Unit], from: &str, to: &str, fraction: f64) -> Result<(), String> {
        let a = self.looks.get(from).ok_or("Unknown starting look")?;
        let b = self.looks.get(to).ok_or("Unknown ending look")?;
        a.resolve(units)?;
        let mut frames = Vec::new();
        for (i, dest) in b.resolve(units)? {
            let unit = &units[i];
            let src = a.fixtures.get(&unit.uuid).ok_or("Tracks require matching fixture sets")?;
            frames.push((i, interpolate(unit.device.as_ref().unwrap(), &src.frame, &dest.frame, fraction)?));
        }
        apply(units, frames);
        Ok(())
    }

    pub fn names(&self) -> Vec<String> {
        self.looks.keys().cloned().collect()
    }

    /// Highlight the destination during a fade and clear it after manual changes.
    pub fn current(&self, units: &[Unit]) -> Option<&str> {
        let local: Vec<_> = units.iter().filter_map(|u| Some((u, u.device.as_ref()?))).collect();
        let preferred = self.preferred.as_ref().and_then(|n| self.looks.get_key_value(n));
        preferred
            .into_iter()
            .chain(self.looks.iter().filter(|(name, _)| Some(*name) != self.preferred.as_ref()))
            .find_map(|(name, look)| {
                let matches = if let Some(fade) = &self.fade {
                    fade.look == *look
                } else {
                    !local.is_empty()
                        && local.len() == look.fixtures.len()
                        && local.iter().all(|(u, d)| {
                            look.fixtures.get(&u.uuid).is_some_and(|l| {
                                l.frame == d.frame
                                    && l.mode == d.mode
                                    && l.fixture_type == d.file.fixture.fixture_type_id
                                    && l.profile_hash == u.profile.as_ref().map(|(hash, _)| *hash)
                            })
                        })
                };
                matches.then_some(name.as_str())
            })
    }

    pub fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() || new.len() > 180 {
            return Err("Choose a short nonempty name".into());
        }
        if self.looks.contains_key(new) {
            return Err("A look with this name already exists".into());
        }
        let look = self.looks.remove(old).ok_or("Unknown look")?;
        self.looks.insert(new.into(), look);
        if self.preferred.as_deref() == Some(old) {
            self.preferred = Some(new.into());
        }
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        self.looks.remove(name.trim()).ok_or("Unknown look")?;
        if self.preferred.as_deref() == Some(name.trim()) {
            self.preferred = None;
        }
        Ok(())
    }

    pub fn tick(&mut self, units: &mut [Unit]) -> bool {
        self.tick_at(units, Instant::now())
    }

    pub fn cancel(&mut self) {
        self.fade = None;
    }

    fn tick_at(&mut self, units: &mut [Unit], now: Instant) -> bool {
        let Some(fade) = &self.fade else { return false };
        let fraction = now.saturating_duration_since(fade.start).as_secs_f64() / fade.duration.as_secs_f64();
        let Ok(frames) = fade.frames(units, fraction) else {
            self.cancel();
            return false;
        };
        apply(units, frames);
        if fraction >= 1. {
            self.cancel();
        }
        true
    }
}

impl Look {
    fn resolve(&self, units: &[Unit]) -> Result<Vec<(usize, &Levels)>, String> {
        let mut indexes = HashMap::new();
        for (index, unit) in units.iter().enumerate() {
            if unit.live.is_some() {
                return Err("Stop DMX input before recalling a look".into());
            }
            if indexes.insert(unit.uuid, index).is_some() && self.fixtures.contains_key(&unit.uuid) {
                return Err(format!("Duplicate fixture UUID {}", unit.uuid));
            }
        }
        self.fixtures
            .iter()
            .map(|(uuid, levels)| {
                let &index = indexes.get(uuid).ok_or_else(|| format!("Fixture {uuid} is absent from the rig"))?;
                let unit = &units[index];
                let device = unit.device.as_ref().ok_or_else(|| format!("{} has no fixture profile", unit.name))?;
                if levels.mode != device.mode
                    || levels.fixture_type != device.file.fixture.fixture_type_id
                    || levels.profile_hash != unit.profile.as_ref().map(|(hash, _)| *hash)
                    || !levels.frame.iter().map(Vec::len).eq(device.frame.iter().map(Vec::len))
                {
                    return Err(format!("Fixture profile or mode has changed for {}", unit.name));
                }
                Ok((index, levels))
            })
            .collect()
    }
}

impl Fade {
    fn frames(&self, units: &[Unit], fraction: f64) -> Result<Vec<(usize, Frame)>, String> {
        self.look
            .resolve(units)?
            .into_iter()
            .map(|(index, levels)| {
                let unit = &units[index];
                let frame = if fraction >= 1. {
                    levels.frame.clone()
                } else {
                    interpolate(unit.device.as_ref().unwrap(), &self.from[&unit.uuid], &levels.frame, fraction)?
                };
                Ok((index, frame))
            })
            .collect()
    }
}

fn apply(units: &mut [Unit], frames: Vec<(usize, Frame)>) {
    for (index, frame) in frames {
        units[index].device.as_mut().unwrap().frame = frame;
    }
}

fn interpolate(device: &Device, from: &Frame, to: &Frame, fraction: f64) -> Result<Frame, String> {
    let lerp = |a: u32, b: u32| (f64::from(a) + (f64::from(b) - f64::from(a)) * fraction).round() as u32;
    let mut frame: Frame = from
        .iter()
        .zip(to)
        .map(|(a, b)| a.iter().zip(b).map(|(&a, &b)| lerp(a.into(), b.into()) as u8).collect())
        .collect();
    let from: Vec<_> = from.iter().map(Vec::as_slice).collect();
    let to: Vec<_> = to.iter().map(Vec::as_slice).collect();
    for channel in device.runtime.channels.iter().filter(|channel| channel.patch.offsets.len() > 1) {
        channel.write(&mut frame, lerp(channel.read(&from)?, channel.read(&to)?))?;
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    #[test]
    fn restores_all_breaks_by_uuid_after_serialization() {
        let mut rig = Session::demo();
        let device = rig.units[6].device.as_mut().unwrap();
        assert_eq!(device.frame.len(), 2);
        device.frame[1][0] = 217;
        let expected = device.frame.clone();
        let uuid = rig.units[6].uuid;
        let mut looks = Looks::default();
        looks.store("Warm", &rig.units).unwrap();
        looks.store("Blackout", &rig.units).unwrap();
        let mut looks: Looks = serde_json::from_slice(&serde_json::to_vec(&looks).unwrap()).unwrap();
        assert_eq!(looks.names(), vec!["Blackout", "Warm"]);
        rig.units[6].device.as_mut().unwrap().frame[1][0] = 0;
        rig.units.reverse();
        looks.recall("Warm", &mut rig.units, 0.).unwrap();
        let device = rig.units.iter().find(|unit| unit.uuid == uuid).unwrap().device.as_ref().unwrap();
        assert_eq!(device.frame, expected);
        looks.remove("Blackout").unwrap();
        assert_eq!(looks.names(), vec!["Warm"]);
    }

    #[test]
    fn recalls_live_snapshot_only_after_dmx_input_stops() {
        let mut rig = Session::demo();
        let mut looks = Looks::default();
        let unit = &mut rig.units[0];
        let mut live = unit.device.as_ref().unwrap().clone();
        live.set(0, 0x1234).unwrap();
        unit.live = Some(live);
        looks.store("Live", &rig.units).unwrap();
        assert!(looks.recall("Live", &mut rig.units, 0.).is_err());
        rig.units[0].live = None;
        looks.recall("Live", &mut rig.units, 0.).unwrap();
        let device = rig.units[0].device.as_ref().unwrap();
        assert_eq!(device.runtime.channels[0].read(&device.breaks()).unwrap(), 0x1234);
    }

    #[test]
    fn offline_samples_are_absolute_and_use_fine_channels() {
        let mut rig = Session::demo();
        let mut looks = Looks::default();
        for (name, level) in [("A", 0x00ff), ("B", 0x0200)] {
            rig.units[0].device.as_mut().unwrap().set(0, level).unwrap();
            looks.store(name, &rig.units).unwrap();
        }
        for (time, expected) in [(0.5, 0x0180), (1., 0x0200), (0., 0xff), (0.5, 0x0180)] {
            looks.sample(&mut rig.units, "A", "B", time).unwrap();
            let device = rig.units[0].device.as_ref().unwrap();
            assert_eq!(device.runtime.channels[0].read(&device.breaks()).unwrap(), expected);
        }
    }

    #[test]
    fn fades_coarse_and_fine_as_one_value() {
        let mut rig = Session::demo();
        let mut looks = Looks::default();
        rig.units[0].device.as_mut().unwrap().set(0, 0x0200).unwrap();
        looks.store("Target", &rig.units).unwrap();
        rig.units[0].device.as_mut().unwrap().set(0, 0x00ff).unwrap();
        looks.recall("Target", &mut rig.units, 2.).unwrap();
        let start = looks.fade.as_ref().unwrap().start;
        assert!(looks.tick_at(&mut rig.units, start + Duration::from_secs(1)));
        let device = rig.units[0].device.as_ref().unwrap();
        assert_eq!(device.runtime.channels[0].read(&device.breaks()).unwrap(), 0x0180);
        assert!(looks.tick_at(&mut rig.units, start + Duration::from_secs(2)));
        let device = rig.units[0].device.as_ref().unwrap();
        assert_eq!(device.runtime.channels[0].read(&device.breaks()).unwrap(), 0x0200);
        assert!(!looks.tick(&mut rig.units));
    }

    #[test]
    fn rejects_mode_mismatch_atomically_and_cancels_stale_fade() {
        let mut rig = Session::demo();
        let mut looks = Looks::default();
        looks.store("Target", &rig.units).unwrap();
        rig.units[0].device.as_mut().unwrap().set(0, 0).unwrap();
        let expected = rig.units[0].device.as_ref().unwrap().frame.clone();
        looks.recall("Target", &mut rig.units, 2.).unwrap();
        rig.units[1].device.as_mut().unwrap().mode = "Other".into();
        assert!(looks.recall("Target", &mut rig.units, 0.).is_err());
        let start = looks.fade.as_ref().unwrap().start;
        assert!(!looks.tick_at(&mut rig.units, start + Duration::from_secs(1)));
        assert!(looks.fade.is_none());
        assert_eq!(rig.units[0].device.as_ref().unwrap().frame, expected);
    }
}
