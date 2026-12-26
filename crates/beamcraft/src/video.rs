//! One offline job per session. A packed snapshot isolates the rig, clock,
//! local faders and media from subsequent UI and network activity.
use crate::{
    Session,
    encoder::Encoder,
    input::apply_take,
    show::interpolate,
    take::Player,
    ui::export::{Capture, Quality, dimensions},
};
use serde_json::{Value, json};
use std::{
    io::Cursor,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Job {
    progress: Option<Arc<Progress>>,
    worker: Option<JoinHandle<()>>,
    estimate: Option<Arc<Estimate>>,
}

struct Progress {
    path: String,
    total: u32,
    frames: AtomicU32,
    cancel: AtomicBool,
    /// Set with the first finished frame, so that setup does not count.
    begin: Mutex<Option<Instant>>,
    result: Mutex<Option<Result<(), String>>>,
}

impl Progress {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    fn remaining(&self) -> Option<f64> {
        let done = self.frames.load(Ordering::Relaxed);
        let elapsed = (*self.begin.lock().unwrap())?.elapsed().as_secs_f64();
        (done > 5 && elapsed > 1.).then(|| elapsed / f64::from(done - 1) * f64::from(self.total - done))
    }
}

/// Time per frame, measured on a few frames of the clip.
struct Estimate {
    settings: Value,
    cancel: AtomicBool,
    result: Mutex<Option<Result<f64, String>>>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.progress.as_ref().is_some_and(|p| p.result.lock().unwrap().is_none())
    }
    pub fn cancel(&self) {
        if let Some(p) = &self.progress
            && p.result.lock().unwrap().is_none()
        {
            p.cancel.store(true, Ordering::Relaxed);
        }
    }
    pub fn status(&self) -> Value {
        let mut out = json!({"state":"idle"});
        if let Some(p) = &self.progress {
            let result = p.result.lock().unwrap();
            let state = match &*result {
                Some(Ok(())) => "completed",
                Some(Err(_)) if p.cancelled() => "cancelled",
                Some(Err(_)) => "failed",
                None if p.cancelled() => "cancelling",
                None => "running",
            };
            let error = result.as_ref().and_then(|r| r.as_ref().err()).filter(|_| state == "failed");
            out = json!({"state":state,"path":p.path,"frames":p.frames.load(Ordering::Relaxed),"total":p.total,
                "remaining_s":p.remaining().filter(|_| state == "running"),"error":error});
        }
        if let Some(e) = &self.estimate {
            let frames = e.settings["frames"].as_f64().unwrap_or(0.);
            out["estimate"] = match &*e.result.lock().unwrap() {
                None => json!({"state":"measuring"}),
                Some(Ok(per_frame)) => {
                    json!({"state":"ready","seconds":per_frame * frames,"seconds_per_frame":per_frame})
                }
                Some(Err(e)) => json!({"state":"failed","error":e}),
            };
        }
        out
    }
    pub fn drop_estimate(&mut self) {
        if let Some(e) = self.estimate.take() {
            e.cancel.store(true, Ordering::Relaxed);
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.drop_estimate();
        self.cancel();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

struct Clip {
    width: u32,
    height: u32,
    fps: u32,
    total: u32,
    quality: Quality,
    looks: Vec<String>,
    cameras: Vec<String>,
    looping: bool,
    take: Option<String>,
    /// Start within the take, in seconds.
    offset: f64,
    /// Follow the camera recorded with the take.
    moves: bool,
}

impl Clip {
    fn new(s: &Session, args: &Value) -> Result<Self, String> {
        let (width, height) = dimensions(args)?;
        if !(width.is_multiple_of(2) && height.is_multiple_of(2)) {
            return Err("MP4 needs even dimensions".into());
        }
        let fps = args.get("fps").map_or(Some(25), Value::as_u64).filter(|n| (1..=60).contains(n));
        let fps = fps.ok_or("Choose 1–60 fps")? as u32;
        let track = |key: &str, names: Vec<String>| -> Result<Vec<String>, String> {
            let Some(entries) = args.get(key) else { return Ok(vec![]) };
            let entries = entries.as_array().ok_or_else(|| format!("{key} must be an array of names"))?;
            entries
                .iter()
                .map(|n| {
                    let name = n.as_str().ok_or("Expected a track name")?;
                    if !names.iter().any(|k| k == name) {
                        return Err(format!("Unknown entry in {key}: {name}"));
                    }
                    Ok(name.to_owned())
                })
                .collect()
        };
        let looks = track("looks", s.show.looks.names())?;
        let cameras = track("cameras", s.show.cameras.keys().cloned().collect())?;
        let number = |key: &str| match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().map(Some).ok_or_else(|| format!("{key} must be a number of seconds")),
        };
        let (mut length, mut offset, mut moves) = (10., 0., false);
        let take = match args.get("take") {
            None | Some(Value::Null) => None,
            Some(name) => {
                let name = name.as_str().ok_or("take must be a name")?;
                let take = s.show.takes.get(name).ok_or_else(|| format!("Unknown recording: {name}"))?;
                if !looks.is_empty() {
                    return Err("Choose either a recording or looks".into());
                }
                offset = number("start")?.unwrap_or(0.);
                if !(0. ..take.seconds()).contains(&offset) {
                    return Err("Start lies outside the recording".into());
                }
                length = take.seconds() - offset;
                let wanted = args.get("recorded_camera").map_or(Some(true), Value::as_bool);
                moves = wanted.ok_or("recorded_camera must be boolean")? && cameras.is_empty() && take.has_moves();
                Some(name.to_owned())
            }
        };
        let duration = number("duration")?.unwrap_or(length);
        if !(duration > 0. && duration <= crate::take::MAX_SECONDS) {
            return Err("Choose a positive duration up to 3600 seconds".into());
        }
        Ok(Self {
            width,
            height,
            fps,
            total: (duration * fps as f64).round().max(1.) as u32,
            quality: Quality::parse(args, Quality::Maximum)?,
            looks,
            cameras,
            looping: args.get("loop").map_or(Some(false), Value::as_bool).ok_or("loop must be boolean")?,
            take,
            offset,
            moves,
        })
    }

    fn player(&self, s: &Session) -> Option<Player> {
        self.take.as_ref().and_then(|name| s.show.takes.get(name)).map(|t| Player::new(t.clone()))
    }

    /// Set levels and camera for a frame. The clock is up to the caller.
    fn place(&self, s: &mut Session, player: &mut Option<Player>, i: u32) -> Result<(), String> {
        let at = self.offset + i as f64 / self.fps as f64;
        if let Some(player) = player {
            player.seek(at);
            apply_take(player, &mut s.units);
            if self.moves {
                s.show.current = player.take.camera(at);
            }
        }
        if let Some((a, b, t)) = segment(i, self.total, self.looks.len(), self.looping) {
            s.show.looks.sample(&mut s.units, &self.looks[a], &self.looks[b], t)?;
        }
        if let Some((a, b, t)) = segment(i, self.total, self.cameras.len(), self.looping) {
            let pose = |j: usize| s.show.cameras[&self.cameras[j]].pose;
            s.show.current = Some(interpolate(pose(a), pose(b), t));
        }
        Ok(())
    }

    fn encode(self, packed: Vec<u8>, mut encoder: Encoder, p: &Progress) -> Result<(), String> {
        let mut s = Session::unpack(Cursor::new(packed), "Video".into())?;
        let mut player = self.player(&s);
        let mut capture = Capture::new(&s, self.width, self.height, self.quality)?;
        let (start, phase) = (s.show.time, s.show.phase);
        std::thread::scope(|scope| {
            // Compress one frame while the next one renders.
            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(2);
            let writer = scope.spawn(move || {
                for frame in rx {
                    encoder.frame(&frame)?;
                }
                Ok::<_, String>(encoder)
            });
            let mut render = || {
                for i in 0..self.total {
                    if p.cancelled() {
                        return Err("Cancelled".to_owned());
                    }
                    self.place(&mut s, &mut player, i)?;
                    let elapsed = i as f64 / self.fps as f64;
                    s.show.time = start + elapsed;
                    s.show.phase = phase + elapsed as f32 * s.preview.speed * 2.;
                    if i > 0 {
                        s.show.fog.advance(&s.units, 1. / self.fps as f32);
                    }
                    let frame = capture.frame(&s, || p.cancelled())?;
                    // A closed channel means the encoder failed. Its error follows below.
                    if tx.send(frame).is_err() {
                        break;
                    }
                    p.begin.lock().unwrap().get_or_insert_with(Instant::now);
                    p.frames.store(i + 1, Ordering::Relaxed);
                }
                Ok(())
            };
            let rendered = render();
            drop(tx);
            let encoder = writer.join().unwrap_or_else(|_| Err("The encoder stopped unexpectedly".into()))?;
            rendered?;
            if p.cancelled() {
                return Err("Cancelled".into());
            }
            encoder.finish()
        })
    }

    /// Render a few frames spread over the clip, for four seconds at most
    /// beyond the first.
    fn measure(&self, packed: Vec<u8>, cancelled: impl Fn() -> bool) -> Result<f64, String> {
        let mut s = Session::unpack(Cursor::new(packed), "Estimate".into())?;
        let mut player = self.player(&s);
        let mut capture = Capture::new(&s, self.width, self.height, self.quality)?;
        let begin = Instant::now();
        let mut times = Vec::new();
        for share in [0.5, 0.2, 0.8, 0.35, 0.65, 0.1, 0.9, 0.05] {
            let i = (share * f64::from(self.total - 1)) as u32;
            // The first frame at a place also builds shadow maps and pipelines.
            for repeat in 0..3 {
                self.place(&mut s, &mut player, (i + repeat).min(self.total - 1))?;
                let start = Instant::now();
                capture.frame(&s, &cancelled)?;
                if repeat > 0 || self.quality != Quality::Preview {
                    times.push(start.elapsed().as_secs_f64());
                }
                if !times.is_empty() && begin.elapsed() > Duration::from_secs(4) {
                    return Ok(times.iter().sum::<f64>() / times.len() as f64);
                }
            }
        }
        Ok(times.iter().sum::<f64>() / times.len() as f64)
    }
}

/// Measure how long an export with these options would take. The result
/// appears in the status. Asking again with the same options keeps it.
pub fn estimate(s: &mut Session, args: &Value) -> Result<Value, String> {
    let clip = Clip::new(s, args)?;
    let mut settings = json!([
        clip.width,
        clip.height,
        clip.quality.samples(),
        clip.take,
        clip.looks,
        clip.cameras,
        clip.moves,
        clip.looping,
        s.revision,
        format!("{:?}", s.preview.mode)
    ]);
    settings = json!({"key":settings,"frames":clip.total});
    if s.video.running() {
        return Err("Wait for the export to finish".into());
    }
    let same = s.video.estimate.as_ref().is_some_and(|e| e.settings["key"] == settings["key"]);
    if same && let Some(old) = s.video.estimate.take() {
        // Only the number of frames changed.
        if old.settings == settings {
            s.video.estimate = Some(old);
        } else if let Some(Ok(per_frame)) = &*old.result.lock().unwrap() {
            let result = Mutex::new(Some(Ok(*per_frame)));
            s.video.estimate = Some(Arc::new(Estimate { settings, cancel: AtomicBool::new(false), result }));
        } else {
            old.cancel.store(true, Ordering::Relaxed);
            return start_estimate(s, clip, settings);
        }
        return Ok(s.video.status());
    }
    start_estimate(s, clip, settings)
}

fn start_estimate(s: &mut Session, clip: Clip, settings: Value) -> Result<Value, String> {
    let packed = s.packed()?;
    s.video.drop_estimate();
    let estimate = Arc::new(Estimate { settings, cancel: AtomicBool::new(false), result: Mutex::new(None) });
    let e = estimate.clone();
    std::thread::Builder::new()
        .name("BeamCraft estimate".into())
        .spawn(move || {
            let result = clip.measure(packed, || e.cancel.load(Ordering::Relaxed));
            *e.result.lock().unwrap() = Some(result);
        })
        .map_err(|e| e.to_string())?;
    s.video.estimate = Some(estimate);
    Ok(s.video.status())
}

pub fn start(s: &mut Session, path: &Path, args: &Value, overwrite: bool) -> Result<Value, String> {
    if s.video.running() {
        return Err("A video export is already running".into());
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        return Err("Choose an .mp4 filename".into());
    }
    let clip = Clip::new(s, args)?;
    let packed = s.packed()?;
    let encoder = Encoder::new(path, clip.width, clip.height, clip.fps, overwrite)?;
    s.video.drop_estimate();
    let progress = Arc::new(Progress {
        path: path.display().to_string(),
        total: clip.total,
        frames: AtomicU32::new(0),
        cancel: AtomicBool::new(false),
        begin: Mutex::new(None),
        result: Mutex::new(None),
    });
    let p = progress.clone();
    let worker = std::thread::Builder::new()
        .name("BeamCraft export".into())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| clip.encode(packed, encoder, &p)))
                .unwrap_or_else(|_| Err("The renderer stopped unexpectedly".into()));
            *p.result.lock().unwrap() = Some(outcome);
        })
        .map_err(|e| e.to_string())?;
    s.video = Job { progress: Some(progress), worker: Some(worker), estimate: None };
    Ok(s.video.status())
}

// A loop omits its duplicate endpoint. A one-way move lands on the final
// keyframe even at low frame rates. Each track has its own key count.
fn segment(i: u32, frames: u32, n: usize, repeat: bool) -> Option<(usize, usize, f64)> {
    if n == 0 {
        return None;
    }
    let t = if repeat {
        i as f64 * n as f64 / frames as f64
    } else {
        i as f64 * (n - 1) as f64 / (frames - 1).max(1) as f64
    };
    let j = t.floor() as usize;
    Some((j, if repeat { (j + 1) % n } else { (j + 1).min(n - 1) }, t.fract()))
}
#[test]
fn timeline_has_exact_endpoints_and_wraps() {
    assert_eq!(segment(0, 1, 0, false), None);
    assert_eq!(segment(0, 1, 1, true), Some((0, 0, 0.)));
    assert_eq!(segment(4, 5, 3, false), Some((2, 2, 0.)));
    assert_eq!(segment(3, 4, 2, true), Some((1, 0, 0.5)));
    assert_eq!(segment(499, 500, 500, true), Some((499, 0, 0.)));
}

#[test]
fn invalid_options_never_start_an_encoder() {
    let dir = tempfile::tempdir().unwrap();
    let mut scene = Session::demo();
    let path = dir.path().join("clip.mp4");
    for options in [
        json!({"width":641}),
        json!({"height":65}),
        json!({"duration":0}),
        json!({"fps":61}),
        json!({"quality":"quick"}),
        json!({"looks":["Missing"]}),
        json!({"cameras":["Missing"]}),
        json!({"loop":123}),
        json!({"width":4096,"height":4096}),
    ] {
        assert!(start(&mut scene, &path, &options, false).is_err());
    }
    assert!(start(&mut scene, &dir.path().join("clip.png"), &json!({}), false).is_err());
    assert_eq!(scene.video.status()["state"], "idle");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
#[ignore = "native GPU and FFmpeg with libx264"]
fn render_and_cancel_preserve_originals() {
    use std::time::{Duration, Instant};
    let wait = |s: &Session| {
        let start = Instant::now();
        while s.video.running() {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    let mut scene = Session::demo();
    scene.execute("look_store", &json!({"name":"A"})).unwrap();
    scene.units[0].device.as_mut().unwrap().set(0, 0x0200).unwrap();
    scene.execute("look_store", &json!({"name":"B"})).unwrap();
    let mut args =
        json!({"path":path,"width":320,"height":180,"quality":"offline","fps":4,"duration":1,"looks":["A","B"]});
    scene.execute("render_video", &args).unwrap();
    wait(&scene);
    let status = scene.video.status();
    assert_eq!(status["state"], "completed", "{status}");
    assert_eq!(status["frames"], 4);
    let old = std::fs::read(&path).unwrap();
    assert_eq!(&old[4..8], b"ftyp");
    assert!(scene.execute("render_video", &args).is_err());
    args["overwrite"] = json!(true);
    args["duration"] = json!(30);
    scene.execute("render_video", &args).unwrap();
    assert!(scene.execute("render_video", &args).is_err());
    scene.execute("render_cancel", &json!({})).unwrap();
    wait(&scene);
    assert_eq!(scene.video.status()["state"], "cancelled");
    assert_eq!(std::fs::read(&path).unwrap(), old);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let device = scene.units[0].device.as_ref().unwrap();
    assert_eq!(device.runtime.channels[0].read(&device.breaks()).unwrap(), 0x0200);
}

#[cfg(test)]
fn with_take() -> Session {
    let mut s = Session::demo();
    s.show.takes.insert("Desk".into(), Arc::new(crate::take::tests::dimmer_ramp()));
    s
}

#[test]
fn a_take_sets_length_levels_and_camera() {
    let mut s = with_take();
    let clip = Clip::new(&s, &json!({"take":"Desk","fps":50})).unwrap();
    assert_eq!((clip.total, clip.moves), (50, true));
    let clip = Clip::new(&s, &json!({"take":"Desk","fps":50,"start":0.5,"recorded_camera":false})).unwrap();
    assert_eq!((clip.total, clip.moves), (25, false));
    let clip = Clip { moves: true, ..clip };
    let mut player = clip.player(&s);
    clip.place(&mut s, &mut player, 11).unwrap();
    assert_eq!(s.units[0].live.as_ref().unwrap().frame[0][4], 140);
    assert_ne!(s.units[0].device.as_ref().unwrap().frame[0][4], 140);
    let yaw = s.show.current.unwrap().yaw;
    assert!((0. ..=40.).contains(&yaw));
    s.execute("look_store", &json!({"name":"A"})).unwrap();
    for bad in [
        json!({"take":"Missing"}),
        json!({"take":"Desk","looks":["A"]}),
        json!({"take":"Desk","start":1}),
        json!({"take":"Desk","start":-1}),
        json!({"take":4}),
        json!({"duration":3601}),
    ] {
        assert!(Clip::new(&s, &bad).is_err(), "{bad}");
    }
}

#[test]
fn takes_survive_the_project_file_and_edits() {
    let mut s = with_take();
    s.execute("take_rename", &json!({"name":"Desk","to":"Premiere"})).unwrap();
    assert!(s.execute("take_play", &json!({"name":"Desk"})).is_err());
    assert!(s.execute("take_record", &json!({})).is_err(), "no input to record");
    let mut next = Session::unpack(Cursor::new(s.packed().unwrap()), "Copy".into()).unwrap();
    assert_eq!(next.show.takes, s.show.takes);
    let before = next.units[0].device.as_ref().unwrap().frame.clone();
    next.execute("take_play", &json!({"name":"Premiere"})).unwrap();
    assert!(next.input.running() && next.units[0].live.is_some());
    assert!(next.execute("take_play", &json!({"name":"Premiere"})).is_ok(), "restart while playing");
    next.execute("take_stop", &json!({})).unwrap();
    assert!(!next.input.running() && next.units[0].live.is_none());
    assert_eq!(next.units[0].device.as_ref().unwrap().frame, before);
    next.execute("take_delete", &json!({"name":"Premiere"})).unwrap();
    assert!(next.show.takes.is_empty() && next.show.dirty);
}

#[test]
#[ignore = "native GPU and FFmpeg with libx264"]
fn estimate_and_render_a_take() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("take.mp4");
    let mut s = with_take();
    let mut args = json!({"take":"Desk","width":1280,"height":720,"quality":"preview","fps":60});
    s.execute("render_estimate", &args).unwrap();
    let wait = |s: &Session, done: &dyn Fn(&Value) -> bool| {
        let start = Instant::now();
        loop {
            let status = s.video.status();
            if done(&status) {
                return status;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{status}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let status = wait(&s, &|v| v["estimate"]["state"] != "measuring");
    let expected = status["estimate"]["seconds"].as_f64().unwrap();
    // More frames reuse the measurement.
    args["fps"] = json!(30);
    let half = s.execute("render_estimate", &args).unwrap()["estimate"]["seconds"].as_f64().unwrap();
    assert!((half * 2. - expected).abs() < 1e-9);
    args["fps"] = json!(60);
    args["path"] = json!(path);
    let begin = Instant::now();
    s.execute("render_video", &args).unwrap();
    let status = wait(&s, &|v| v["state"] != "running");
    println!("Estimated {expected:.2} s, took {:.2} s", begin.elapsed().as_secs_f64());
    assert_eq!((status["state"].as_str(), status["frames"].as_u64()), (Some("completed"), Some(60)), "{status}");
    assert!(std::fs::metadata(&path).unwrap().len() > 10_000);
}
