//! One offline job per session. A packed snapshot isolates the rig, clock,
//! local faders and media from subsequent UI and network activity.
use crate::{
    Session,
    encoder::Encoder,
    show::interpolate,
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
};

#[derive(Default)]
pub struct Job {
    progress: Option<Arc<Progress>>,
    worker: Option<JoinHandle<()>>,
}

struct Progress {
    path: String,
    total: u32,
    frames: AtomicU32,
    cancel: AtomicBool,
    result: Mutex<Option<Result<(), String>>>,
}

impl Progress {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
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
        let Some(p) = &self.progress else { return json!({"state":"idle"}) };
        let result = p.result.lock().unwrap();
        let state = match &*result {
            Some(Ok(())) => "completed",
            Some(Err(_)) if p.cancelled() => "cancelled",
            Some(Err(_)) => "failed",
            None if p.cancelled() => "cancelling",
            None => "running",
        };
        let error = result.as_ref().and_then(|r| r.as_ref().err()).filter(|_| state == "failed");
        json!({"state":state,"path":p.path,"frames":p.frames.load(Ordering::Relaxed),"total":p.total,"error":error})
    }
}
impl Drop for Job {
    fn drop(&mut self) {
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
    quality: Quality,
    looks: Vec<String>,
    cameras: Vec<String>,
    looping: bool,
}

pub fn start(s: &mut Session, path: &Path, args: &Value, overwrite: bool) -> Result<Value, String> {
    if s.video.running() {
        return Err("A video export is already running".into());
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        return Err("Choose an .mp4 filename".into());
    }
    let (width, height) = dimensions(args)?;
    if !(width.is_multiple_of(2) && height.is_multiple_of(2)) {
        return Err("MP4 needs even dimensions".into());
    }
    let fps =
        args.get("fps").map_or(Some(25), Value::as_u64).filter(|n| (1..=60).contains(n)).ok_or("Choose 1–60 fps")?
            as u32;
    let duration = args
        .get("duration")
        .map_or(Some(10.), Value::as_f64)
        .filter(|&v| v > 0. && v <= 600.)
        .ok_or("Choose a positive duration up to 600 seconds")?;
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
    let clip = Clip {
        width,
        height,
        fps,
        quality: Quality::parse(args, Quality::Maximum)?,
        looks: track("looks", s.show.looks.names())?,
        cameras: track("cameras", s.show.cameras.keys().cloned().collect())?,
        looping: args.get("loop").map_or(Some(false), Value::as_bool).ok_or("loop must be boolean")?,
    };
    let packed = s.packed()?;
    let encoder = Encoder::new(path, width, height, fps, overwrite)?;
    let progress = Arc::new(Progress {
        path: path.display().to_string(),
        total: (duration * fps as f64).round().max(1.) as u32,
        frames: AtomicU32::new(0),
        cancel: AtomicBool::new(false),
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
    s.video = Job { progress: Some(progress), worker: Some(worker) };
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
impl Clip {
    fn encode(self, packed: Vec<u8>, mut encoder: Encoder, p: &Progress) -> Result<(), String> {
        let mut s = Session::unpack(Cursor::new(packed), "Video".into())?;
        let mut capture = Capture::new(&s, self.width, self.height, self.quality)?;
        let (start, phase) = (s.show.time, s.show.phase);
        for i in 0..p.total {
            if p.cancelled() {
                return Err("Cancelled".into());
            }
            if let Some((a, b, t)) = segment(i, p.total, self.looks.len(), self.looping) {
                s.show.looks.sample(&mut s.units, &self.looks[a], &self.looks[b], t)?;
            }
            if let Some((a, b, t)) = segment(i, p.total, self.cameras.len(), self.looping) {
                let pose = |j: usize| s.show.cameras[&self.cameras[j]].pose;
                s.show.current = Some(interpolate(pose(a), pose(b), t));
            }
            let elapsed = i as f64 / self.fps as f64;
            s.show.time = start + elapsed;
            s.show.phase = phase + elapsed as f32 * s.preview.speed * 2.;
            if i > 0 {
                s.show.fog.advance(&s.units, 1. / self.fps as f32);
            }
            let frame = capture.frame(&s, || p.cancelled())?;
            encoder.frame(&frame)?;
            p.frames.store(i + 1, Ordering::Relaxed);
        }
        if p.cancelled() {
            return Err("Cancelled".into());
        }
        encoder.finish()
    }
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
