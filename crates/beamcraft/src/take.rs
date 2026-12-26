//! A recorded stretch of network input. Only changed slots are kept, stamped
//! when the packet arrived, so a take does not depend on the preview's frame rate.
use crate::show::{mix, validate};
use stagecraft_mvr::link::Camera;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

pub type Levels = [u8; 512];
/// Recording stops by itself at either limit.
const MAX_BYTES: usize = 192 << 20;
pub const MAX_SECONDS: f64 = 3600.;
const MAGIC: &[u8; 8] = b"BCTAKE01";

#[derive(Clone, Debug, PartialEq)]
struct Change {
    ms: u32,
    universe: u32,
    start: u16,
    levels: Box<[u8]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Take {
    ms: u32,
    changes: Vec<Change>,
    camera: Vec<(u32, Camera)>,
}

impl Take {
    pub fn seconds(&self) -> f64 {
        f64::from(self.ms) / 1000.
    }

    pub fn universes(&self) -> usize {
        self.changes.iter().map(|c| c.universe).collect::<std::collections::BTreeSet<_>>().len()
    }

    /// Whether the camera moved while recording.
    pub fn has_moves(&self) -> bool {
        self.camera.len() > 1
    }

    /// Camera at a time in seconds, straight between the recorded frames.
    pub fn camera(&self, seconds: f64) -> Option<Camera> {
        let ms = seconds * 1000.;
        let next = self.camera.partition_point(|(at, _)| f64::from(*at) <= ms);
        let Some(&(a, from)) = next.checked_sub(1).and_then(|i| self.camera.get(i)) else {
            return self.camera.first().map(|c| c.1);
        };
        let Some(&(b, to)) = self.camera.get(next) else { return Some(from) };
        Some(mix(from, to, (ms - f64::from(a)) / f64::from(b - a)))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for n in [self.ms, self.changes.len() as u32, self.camera.len() as u32] {
            out.extend(n.to_le_bytes());
        }
        for c in &self.changes {
            out.extend(c.ms.to_le_bytes());
            out.extend(c.universe.to_le_bytes());
            out.extend(c.start.to_le_bytes());
            out.extend((c.levels.len() as u16).to_le_bytes());
            out.extend(&c.levels);
        }
        for (ms, c) in &self.camera {
            out.extend(ms.to_le_bytes());
            for v in c.target.into_iter().chain([c.yaw, c.pitch, c.distance, c.fov]) {
                out.extend(v.to_le_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut rest = bytes.strip_prefix(MAGIC).ok_or("Unknown recording format")?;
        Self::read(&mut rest).filter(|_| rest.is_empty()).ok_or_else(|| "Damaged recording".into())
    }

    fn read(rest: &mut &[u8]) -> Option<Self> {
        fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
            let (head, tail) = rest.split_first_chunk::<N>()?;
            *rest = tail;
            Some(*head)
        }
        let long = |rest: &mut &[u8]| take(rest).map(u32::from_le_bytes);
        let short = |rest: &mut &[u8]| take(rest).map(u16::from_le_bytes);
        let (ms, changes, moves) = (long(rest)?, long(rest)?, long(rest)?);
        let mut out = Self { ms, ..Self::default() };
        for _ in 0..changes {
            let (ms, universe, start, len) = (long(rest)?, long(rest)?, short(rest)?, short(rest)?);
            let (levels, tail) = rest.split_at_checked(len as usize)?;
            *rest = tail;
            let ordered = out.changes.last().is_none_or(|c| c.ms <= ms) && ms <= out.ms;
            if !ordered || universe == 0 || len == 0 || start as usize + len as usize > 512 {
                return None;
            }
            out.changes.push(Change { ms, universe, start, levels: levels.into() });
        }
        for _ in 0..moves {
            let ms = long(rest)?;
            let mut v = [0.; 7];
            for n in &mut v {
                *n = f64::from_le_bytes(take(rest)?);
            }
            let [x, y, z, yaw, pitch, distance, fov] = v;
            let pose = validate(Camera { target: [x, y, z], yaw, pitch, distance, fov }).ok()?;
            if out.camera.last().is_some_and(|c| c.0 >= ms) {
                return None;
            }
            out.camera.push((ms, pose));
        }
        Some(out)
    }
}

/// Collects a take on the receiver's clock.
pub struct Recorder {
    start: Instant,
    take: Take,
    last: BTreeMap<u32, Levels>,
    bytes: usize,
    full: bool,
}

impl Recorder {
    pub fn new(now: Instant) -> Self {
        Self { start: now, take: Take::default(), last: BTreeMap::new(), bytes: 0, full: false }
    }

    fn ms(&self, now: Instant) -> u32 {
        now.saturating_duration_since(self.start).as_millis().min(u128::from(u32::MAX)) as u32
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.start)
    }

    pub fn full(&self, now: Instant) -> bool {
        self.full || self.elapsed(now).as_secs_f64() >= MAX_SECONDS
    }

    pub fn levels(&mut self, universe: u32, levels: &Levels, now: Instant) {
        let first = !self.last.contains_key(&universe);
        let last = self.last.entry(universe).or_insert([0; 512]);
        let differs = |i: &usize| last[*i] != levels[*i];
        // A universe that starts dark still has to replace the local levels.
        let (a, b) = if first {
            (0, 511)
        } else {
            let Some(a) = (0..512).find(differs) else { return };
            (a, (a..512).rfind(differs).unwrap_or(a))
        };
        self.bytes += b - a + 1 + size_of::<Change>();
        if self.bytes > MAX_BYTES {
            self.full = true;
            return;
        }
        *last = *levels;
        // Packets of two sockets may be stamped a moment out of order.
        let ms = self.ms(now).max(self.take.changes.last().map_or(0, |c| c.ms));
        self.take.changes.push(Change { ms, universe, start: a as u16, levels: levels[a..=b].into() });
    }

    pub fn camera(&mut self, pose: Camera, now: Instant) {
        let ms = self.ms(now);
        if let Some(&(at, last)) = self.take.camera.last() {
            if last == pose || at >= ms {
                return;
            }
            // Hold a resting camera until just before it moves again.
            if ms - at > 100 {
                self.take.camera.push((ms - 16, last));
            }
        }
        self.take.camera.push((ms, pose));
    }

    pub fn finish(mut self, now: Instant) -> Take {
        let end = self.take.changes.last().map_or(0, |c| c.ms).max(self.take.camera.last().map_or(0, |c| c.0));
        self.take.ms = self.ms(now).max(end);
        self.take
    }
}

/// Steps through a take. Moving backwards starts over.
pub struct Player {
    pub take: Arc<Take>,
    next: usize,
    levels: BTreeMap<u32, Levels>,
}

impl Player {
    pub fn new(take: Arc<Take>) -> Self {
        Self { take, next: 0, levels: BTreeMap::new() }
    }

    pub fn seek(&mut self, seconds: f64) {
        let ms = seconds * 1000.;
        if self.next > 0 && f64::from(self.take.changes[self.next - 1].ms) > ms {
            self.next = 0;
            self.levels.clear();
        }
        while let Some(c) = self.take.changes.get(self.next).filter(|c| f64::from(c.ms) <= ms) {
            let start = c.start as usize;
            self.levels.entry(c.universe).or_insert([0; 512])[start..start + c.levels.len()].copy_from_slice(&c.levels);
            self.next += 1;
        }
    }

    pub fn universe(&self, n: u32) -> Option<&Levels> {
        self.levels.get(&n)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn pose(yaw: f64) -> Camera {
        Camera { target: [0.; 3], yaw, pitch: 5., distance: 9000., fov: 40. }
    }

    fn sample() -> Take {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut r = Recorder::new(t);
        r.levels(2, &[0; 512], at(10));
        let mut frame = [0; 512];
        frame[4] = 200;
        frame[9] = 7;
        r.levels(2, &frame, at(50));
        r.levels(2, &frame, at(75));
        r.levels(1, &[255; 512], at(75));
        frame[4] = 0;
        r.levels(2, &frame, at(1000));
        r.camera(pose(0.), at(0));
        r.camera(pose(0.), at(900));
        r.camera(pose(10.), at(1016));
        r.finish(at(2000))
    }

    #[test]
    fn only_changes_are_kept_and_replayed_in_any_order() {
        let take = sample();
        assert_eq!((take.seconds(), take.universes(), take.changes.len()), (2., 2, 4));
        assert_eq!(take.changes[1].levels.len(), 6);
        let mut p = Player::new(Arc::new(take));
        p.seek(0.);
        assert!(p.universe(2).is_none());
        for (t, expected) in [(0.06, 200), (1.5, 0), (0.5, 200), (0.02, 0)] {
            p.seek(t);
            assert_eq!(p.universe(2).unwrap()[4], expected, "{t} s");
        }
        assert!(p.universe(1).is_none());
    }

    /// A second of DMX on the first universe of the demo rig, for other modules.
    pub(crate) fn dimmer_ramp() -> Take {
        let t = Instant::now();
        let mut r = Recorder::new(t);
        for i in 0..=10u8 {
            let mut frame = [0; 512];
            frame[4] = i * 20;
            frame[5] = 255;
            r.levels(1, &frame, t + Duration::from_millis(u64::from(i) * 100));
        }
        r.camera(pose(0.), t);
        r.camera(pose(40.), t + Duration::from_millis(1000));
        r.finish(t + Duration::from_millis(1000))
    }

    #[test]
    fn camera_rests_before_it_moves() {
        let take = sample();
        assert!(take.has_moves());
        assert_eq!(take.camera(0.9).unwrap().yaw, 0.);
        assert!((take.camera(1.008).unwrap().yaw - 5.).abs() < 1e-6);
        assert_eq!(take.camera(5.).unwrap().yaw, 10.);
    }

    #[test]
    fn archive_round_trip_and_damage() {
        let take = sample();
        let bytes = take.encode();
        assert_eq!(Take::decode(&bytes).unwrap(), take);
        for n in 0..bytes.len() {
            assert!(Take::decode(&bytes[..n]).is_err(), "{n} bytes");
        }
        let mut bad = bytes.clone();
        // Universe zero does not exist.
        bad[24..28].fill(0);
        assert!(Take::decode(&bad).is_err());
    }
}
