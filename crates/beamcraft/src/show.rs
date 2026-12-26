//! Portable rehearsal state. Project archives never start receivers or follow external paths.
use crate::{
    Session,
    looks::Looks,
    media::Clip,
    stage::{self, Fog, Item},
    take::Take,
};
use fixturecraft::ui::Orbit;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stagecraft_mvr::{self as mvr, Uuid, link::Camera};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read, Write},
    path::Path,
    sync::Arc,
    time::Instant,
};

#[derive(Serialize, Deserialize)]
pub struct Shot {
    pub pose: Camera,
    #[serde(skip)]
    pub thumb: Vec<u8>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Show {
    pub looks: Looks,
    pub cameras: BTreeMap<String, Shot>,
    pub current: Option<Camera>,
    pub fog: Fog,
    pub items: Vec<Item>,
    /// Recorded DMX input by name.
    #[serde(skip)]
    pub takes: BTreeMap<String, Arc<Take>>,
    /// Name chosen for the running recording.
    #[serde(skip)]
    pub take_name: Option<String>,
    #[serde(default)]
    pub fade: f32,
    #[serde(default = "default_travel")]
    pub travel: f32,
    #[serde(skip)]
    pub dirty: bool,
    #[serde(skip)]
    pub camera_version: u64,
    pub time: f64,
    pub phase: f32,
    #[serde(skip)]
    pub flight: Option<(Instant, f32, Camera, Camera)>,
    #[serde(skip)]
    pub apply_camera: bool,
    #[serde(skip)]
    pub generation: u64,
    #[serde(skip)]
    pub attachments: BTreeMap<Uuid, Vec<u8>>,
    #[serde(skip)]
    pub last: Option<Instant>,
}

fn default_travel() -> f32 {
    2.
}

pub fn pose(o: &Orbit) -> Camera {
    Camera {
        target: o.center.as_dvec3().to_array(),
        distance: o.distance as f64,
        yaw: o.yaw.to_degrees() as f64,
        pitch: o.pitch.to_degrees() as f64,
        fov: o.fov as f64,
    }
}
pub(crate) fn validate(c: Camera) -> Result<Camera, String> {
    if c.target.iter().any(|x| x.abs() > 1e6 || !x.is_finite())
        || !(10. ..=500000.).contains(&c.distance)
        || !c.yaw.is_finite()
        || c.yaw.abs() > 1e6
        || c.pitch.abs() > 90.
        || !(5. ..=120.).contains(&c.fov)
    {
        return Err("Invalid camera position, angles or field of view".into());
    }
    Ok(c)
}
pub(crate) fn interpolate(a: Camera, b: Camera, t: f64) -> Camera {
    mix(a, b, t * t * (3. - 2. * t))
}
/// Straight blend along the shorter yaw arc.
pub(crate) fn mix(a: Camera, b: Camera, t: f64) -> Camera {
    let mix = |a: f64, b: f64| a + (b - a) * t;
    Camera {
        target: std::array::from_fn(|i| mix(a.target[i], b.target[i])),
        distance: mix(a.distance, b.distance),
        yaw: a.yaw + ((b.yaw - a.yaw + 180.).rem_euclid(360.) - 180.) * t,
        pitch: mix(a.pitch, b.pitch),
        fov: mix(a.fov, b.fov),
    }
}

impl Session {
    pub fn camera(&self) -> Camera {
        self.show.current.or(self.initial_camera).unwrap_or_else(|| pose(&crate::ui::fit(self, 16. / 9.)))
    }
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = self.show.last.replace(now).map_or(0., |p| now.duration_since(p).as_secs_f32());
        self.show.time += dt as f64;
        let mut active = self.show.looks.tick(&mut self.units);
        if let Some((start, duration, from, to)) = self.show.flight {
            let t = now.duration_since(start).as_secs_f32() / duration;
            self.show.current = Some(if t >= 1. {
                self.show.flight = None;
                to
            } else {
                interpolate(from, to, t as f64)
            });
            self.show.apply_camera = true;
            active = true;
        }
        if let Some(pose) = self.input.playback_camera() {
            self.show.current = Some(pose);
            self.show.apply_camera = true;
        } else if self.input.recording().is_some() {
            self.input.record_camera(self.camera());
        }
        self.collect_take();
        active |= self.show.fog.advance(&self.units, dt);
        active
    }
    /// Store a recording that ended, whether by command, limit or stopped input.
    fn collect_take(&mut self) {
        let Some(take) = self.input.finished.take() else { return };
        let name = self.show.take_name.take().unwrap_or_else(|| self.next_take());
        self.show.takes.insert(name, Arc::new(take));
        self.show.dirty = true;
    }

    fn next_take(&self) -> String {
        (1..).map(|n| format!("Take {n}")).find(|n| !self.show.takes.contains_key(n)).unwrap()
    }

    fn take(&self, name: &str) -> Result<Arc<Take>, String> {
        self.show.takes.get(name).cloned().ok_or_else(|| format!("Unknown recording: {name}"))
    }

    pub fn show_command(&mut self, cmd: &str, args: &Value) -> Result<Value, String> {
        let name = args["name"].as_str().unwrap_or("").trim();
        if (cmd.starts_with("look_") || matches!(cmd, "camera_store" | "camera_recall" | "camera_delete"))
            && (name.is_empty() || name.len() > 180)
        {
            return Err("Choose a short nonempty name".into());
        }
        let seconds = args
            .get("seconds")
            .map_or(Some(0.), Value::as_f64)
            .filter(|v| (0. ..=120.).contains(v))
            .ok_or("Time must be 0–120 seconds")? as f32;
        let path = || args["path"].as_str().map(Path::new).ok_or("Missing path");
        let overwrite = args["overwrite"].as_bool().unwrap_or(false);
        match cmd {
            "show_info" => (),
            "show_save" => {
                self.save_project(path()?, overwrite)?;
                self.show.dirty = false;
                return Ok(json!({"saved":path()?}));
            }
            "look_store" => self.show.looks.store(name, &self.units)?,
            "look_recall" => {
                if self.input.running() {
                    return Err("Stop DMX before recalling local levels.".into());
                }
                self.show.looks.recall(name, &mut self.units, seconds)?;
            }
            "look_delete" => self.show.looks.remove(name)?,
            "camera_set" => {
                let c = validate(serde_json::from_value(args.clone()).map_err(|e| e.to_string())?)?;
                self.show.current = Some(c);
                self.show.flight = None;
                self.show.apply_camera = true;
            }
            "camera_store" => {
                let pose = validate(self.camera())?;
                let thumb = crate::ui::export::pixels(self, 240, 135, false)?;
                self.show.cameras.insert(name.into(), Shot { pose, thumb });
                self.show.camera_version += 1;
            }
            "camera_recall" => {
                let to = self.show.cameras.get(name).ok_or("Unknown camera")?.pose;
                let from = self.camera();
                self.show.flight = (seconds > 0.).then(|| (Instant::now(), seconds, from, to));
                self.show.current = Some(if seconds == 0. { to } else { from });
                self.show.apply_camera = true;
            }
            "take_record" => {
                if self.show.takes.contains_key(name) {
                    return Err("A recording with this name already exists".into());
                }
                if name.len() > 180 {
                    return Err("Choose a shorter name".into());
                }
                self.input.record()?;
                self.show.take_name = (!name.is_empty()).then(|| name.into());
            }
            "take_stop" => {
                if self.input.playing().is_some() {
                    self.input.stop(&mut self.units);
                } else if self.input.finish_recording() {
                    self.collect_take();
                } else {
                    return Err("Nothing is recording or playing".into());
                }
            }
            "take_play" => {
                let take = self.take(name)?;
                self.show.looks.cancel();
                self.input.play(name, take, &mut self.units)?;
            }
            "take_rename" => {
                let to = args["to"].as_str().unwrap_or("").trim();
                if to.is_empty() || to.len() > 180 || self.show.takes.contains_key(to) {
                    return Err("Choose a short name that is not in use".into());
                }
                let take = self.take(name)?;
                self.show.takes.remove(name);
                self.show.takes.insert(to.into(), take);
            }
            "take_delete" => {
                self.show.takes.remove(name).ok_or("Unknown recording")?;
            }
            "camera_delete" => {
                self.show.cameras.remove(name).ok_or("Unknown camera")?;
            }
            "render_video" => return crate::video::start(self, path()?, args, overwrite),
            "render_estimate" => return crate::video::estimate(self, args),
            "render_status" => return Ok(self.video.status()),
            "render_cancel" => {
                self.video.cancel();
                return Ok(self.video.status());
            }
            "render_png" if self.video.running() => return Err("Wait for the video export or cancel it first".into()),
            "render_png" => return crate::ui::export::png(self, path()?, args, overwrite),
            "stage_add" => {
                let item = Item::new(args)?;
                self.show.items.push(item);
                if let Err(e) = stage::validate_items(&self.show.items) {
                    self.show.items.pop();
                    return Err(e);
                }
                self.show.generation += 1;
            }
            "stage_update" | "stage_remove" => {
                let i = args["index"]
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .filter(|&i| i < self.show.items.len())
                    .ok_or("Unknown object")?;
                if cmd == "stage_remove" {
                    self.show.items.remove(i);
                    self.show.generation += 1;
                } else {
                    self.show.items[i].update(args)?;
                }
            }
            "fog_set" => self.show.fog.set(args, &self.units)?,
            _ => return Err(format!("Unknown command {cmd}")),
        }
        if matches!(
            cmd,
            "stage_add"
                | "stage_update"
                | "stage_remove"
                | "fog_set"
                | "camera_store"
                | "camera_delete"
                | "look_store"
                | "look_delete"
                | "take_rename"
                | "take_delete"
        ) {
            self.show.dirty = true;
        }
        Ok(json!({"looks":self.show.looks.names(),"cameras":self.show.cameras.keys().collect::<Vec<_>>(),
            "camera":self.camera(),"takes":self.show.takes.iter().map(|(name,t)|json!({"name":name,"seconds":t.seconds(),"universes":t.universes(),"camera_moves":t.has_moves()})).collect::<Vec<_>>(),"stage":stage::item_info(&self.show.items),"fog":self.show.fog,"preview":fixturecraft::preview_json(&self.preview)}))
    }
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    show: Show,
    preview: Value,
    units: BTreeMap<Uuid, (String, Vec<Vec<u8>>)>,
    materials: BTreeMap<String, crate::material::Edit>,
    hidden: Vec<Uuid>,
    attached: Vec<Uuid>,
    media: Vec<(usize, f32)>,
    #[serde(default)]
    takes: Vec<String>,
}
pub fn write(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), String> {
    if overwrite { craft_atomic::atomic_write(path, bytes) } else { craft_atomic::write_new(path, bytes) }
        .map_err(|e| e.to_string())
}
impl Session {
    pub fn save_project(&self, path: &Path, overwrite: bool) -> Result<(), String> {
        if !is_project(path) {
            return Err("Choose a .beamcraft file".into());
        }
        write(path, &self.packed()?, overwrite)
    }
    pub(crate) fn packed(&self) -> Result<Vec<u8>, String> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut remaining = 1024usize << 20;
        let mut add = |name: &str, data: &[u8]| -> Result<(), String> {
            remaining = remaining.checked_sub(data.len()).ok_or("Project exceeds 1 GiB")?;
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .compression_level(Some(1));
            archive.start_file(name, opts).map_err(|e| e.to_string())?;
            archive.write_all(data).map_err(|e| e.to_string())
        };
        let levels: BTreeMap<_, _> = self
            .units
            .iter()
            .filter_map(|u| {
                let d = u.live.as_ref().or(u.device.as_ref())?;
                Some((u.uuid, (&d.mode, &d.frame)))
            })
            .collect();
        let materials: BTreeMap<_, _> = self
            .scenery
            .iter()
            .filter(|m| m.surface.change != Default::default())
            .map(|m| (&m.surface.key, m.surface.change))
            .collect();
        let media: Vec<_> =
            self.show.items.iter().map(|i| i.clip.as_ref().map_or((0, 0.), |c| (c.frames.len(), c.fps))).collect();
        let doc = json!({"version":1,"show":self.show,"preview":fixturecraft::preview_json(&self.preview),"units":levels,
          "materials":materials,"hidden":self.hidden,"media":media,"takes":self.show.takes.keys().collect::<Vec<_>>(),"attached":self.show.attachments.keys().collect::<Vec<_>>()});
        let manifest = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
        if manifest.len() > 64 << 20 {
            return Err("Project metadata exceeds 64 MiB".into());
        }
        add("show.json", &manifest)?;
        let mvr = mvr::write_mvr(&self.source).map_err(|e| e.to_string())?;
        if mvr.len() > 512 << 20 {
            return Err("Embedded MVR exceeds 512 MiB".into());
        }
        add("scene.mvr", &mvr)?;
        for (index, shot) in self.show.cameras.values().enumerate() {
            add(&format!("views/{index}.rgba"), &shot.thumb)?;
        }
        for (index, take) in self.show.takes.values().enumerate() {
            add(&format!("takes/{index}.bin"), &take.encode())?;
        }
        for (uuid, bytes) in &self.show.attachments {
            add(&format!("profiles/{uuid}.gdtf"), bytes)?;
        }
        for (i, item) in self.show.items.iter().enumerate() {
            if let Some(clip) = &item.clip {
                for (j, frame) in clip.frames.iter().enumerate() {
                    add(&format!("media/{i}/{j}.rgba"), frame)?;
                }
            }
        }
        Ok(archive.finish().map_err(|e| e.to_string())?.into_inner())
    }
    pub fn load_project(path: &Path) -> Result<Self, String> {
        Self::unpack(
            std::fs::File::open(path).map_err(|e| e.to_string())?,
            path.file_name().unwrap_or_default().to_string_lossy().into(),
        )
    }
    pub(crate) fn unpack(source: impl Read + std::io::Seek, title: String) -> Result<Self, String> {
        let mut zip = zip::ZipArchive::new(source).map_err(|e| e.to_string())?;
        let mut budget = 1024u64 << 20;
        let mut read = |name: &str, max: u64| -> Result<Vec<u8>, String> {
            let f = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
            let limit = budget.min(max);
            if f.size() > limit {
                return Err("Project entry too large".into());
            }
            let mut data = Vec::new();
            f.take(limit + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
            if data.len() as u64 > limit {
                return Err("Project entry too large".into());
            }
            budget -= data.len() as u64;
            Ok(data)
        };
        let mut doc: Manifest = serde_json::from_slice(&read("show.json", 64 << 20)?).map_err(|e| e.to_string())?;
        if doc.version != 1
            || doc.media.len() != doc.show.items.len()
            || doc.media.iter().any(|(frames, _)| *frames > 144)
            || doc.media.iter().map(|(frames, _)| frames).sum::<usize>() > 512
        {
            return Err("Invalid project version or media list".into());
        }
        let mvr = mvr::read_mvr(&read("scene.mvr", 512 << 20)?).map_err(|e| e.to_string())?;
        if mvr.mvr.scene.layers.is_empty() {
            return Err("Project has no scene".into());
        }
        let mut s = Session::import_visible(title, mvr, &doc.hidden.into_iter().collect::<HashSet<_>>());
        for id in doc.attached {
            let bytes = read(&format!("profiles/{id}.gdtf"), 256 << 20)?;
            let unit =
                s.units.iter_mut().find(|u| u.uuid == id && u.device.is_none()).ok_or("Invalid attached fixture")?;
            unit.device = Some(fixturecraft::Session::load(&bytes)?);
            doc.show.attachments.insert(id, bytes);
        }
        for u in &mut s.units {
            if let Some((mode, frame)) = doc.units.remove(&u.uuid) {
                let d = u.device.as_mut().ok_or("Missing saved fixture")?;
                if mode != d.mode {
                    d.select(&mode)?;
                }
                if !frame.iter().map(Vec::len).eq(d.frame.iter().map(Vec::len)) {
                    return Err("Saved mode does not match fixture".into());
                }
                d.frame = frame;
            }
        }
        if !doc.units.is_empty() {
            return Err("Unmatched fixtures".into());
        }
        for m in &mut s.scenery {
            if let Some(change) = doc.materials.get(&m.surface.key) {
                let mut updates = json!(change);
                updates.as_object_mut().unwrap().retain(|_, v| !v.is_null());
                m.update(&updates)?;
            }
        }
        stage::validate_items(&doc.show.items)?;
        for (i, (item, (frames, fps))) in doc.show.items.iter_mut().zip(doc.media).enumerate() {
            item.validate()?;
            if (item.kind == stage::Kind::Person) != (frames == 0) || frames > 144 {
                return Err("Invalid media length".into());
            }
            if frames > 0 {
                let mut clip = Clip { fps, frames: vec![] };
                for j in 0..frames {
                    clip.frames.push(read(&format!("media/{i}/{j}.rgba"), 1 << 20)?);
                }
                clip.validate()?;
                item.clip = Some(clip);
            }
        }
        if !(0. ..=120.).contains(&doc.show.fade) || !(0. ..=120.).contains(&doc.show.travel) {
            return Err("Invalid transition time".into());
        }
        stage::validate_items(&doc.show.items)?;
        for (index, shot) in doc.show.cameras.values_mut().enumerate() {
            shot.thumb = read(&format!("views/{index}.rgba"), 240 * 135 * 4)?;
            validate(shot.pose)?;
            if shot.thumb.len() != 240 * 135 * 4 {
                return Err("Invalid camera preview".into());
            }
        }
        for (index, name) in doc.takes.into_iter().enumerate() {
            let take = Take::decode(&read(&format!("takes/{index}.bin"), 512 << 20)?)?;
            doc.show.takes.insert(name, Arc::new(take));
        }
        doc.show.fog.set(&json!({}), &s.units)?;
        if let Some(cam) = doc.show.current {
            s.initial_camera = Some(validate(cam)?);
        }
        fixturecraft::update_preview(&mut s.preview, &doc.preview)?;
        s.show = doc.show;
        Ok(s)
    }
}
pub fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("beamcraft"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_camera_arc_and_smooth_endpoints() {
        let a = Camera { yaw: 179., pitch: 0., distance: 1000., fov: 30., target: [0.; 3] };
        let b = Camera { yaw: -179., pitch: 20., distance: 2000., target: [200., 600., 10.], ..a };
        assert_eq!(interpolate(a, b, 0.), a);
        let half = interpolate(a, b, 0.5);
        assert_eq!(half.yaw, 180.);
        assert_eq!(half.target, [100., 300., 5.]);
        assert!(interpolate(a, b, 0.01).pitch < 0.01);
    }

    #[test]
    fn packed_show_reopens_with_levels_views_edits_and_media() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.beamcraft");
        let mut s = Session::demo();
        let key = s.scenery[0].surface.key.clone();
        let level = s.units[0].device.as_ref().unwrap().frame.clone();
        s.execute("look_store", &json!({"name":"A"})).unwrap();
        s.execute("rig_set_material", &json!({"key":key,"color":[32,16,96]})).unwrap();
        s.execute("stage_add", &json!({"kind":"person","position":[12,40,450]})).unwrap();
        let img = dir.path().join("wall.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).save(&img).unwrap();
        s.execute("stage_add", &json!({"kind":"wall","position":[0,2000,450],"path":img})).unwrap();
        s.execute("rig_frame_stage", &json!({})).unwrap();
        let cam = s.camera();
        s.show.cameras.insert("Stage".into(), Shot { pose: cam, thumb: vec![36; 240 * 135 * 4] });
        s.execute("show_save", &json!({"path":file})).unwrap();
        assert!(!s.show.dirty);
        assert!(s.execute("show_save", &json!({"path":file})).is_err());
        std::fs::remove_file(img).unwrap();
        let mut next = Session::load_project(&file).unwrap();
        assert!(!next.input.running());
        assert_eq!(next.show.items.len(), 2);
        assert_eq!(next.show.items[1].clip.as_ref().unwrap().frames[0][0], 255);
        assert_eq!(next.show.cameras["Stage"].thumb[0], 36);
        assert_eq!(next.scenery[0].surface.change.color, Some([32, 16, 96]));
        next.units[0].device.as_mut().unwrap().frame[0][0] ^= 255;
        next.execute("look_recall", &json!({"name":"A"})).unwrap();
        assert_eq!(next.units[0].device.as_ref().unwrap().frame, level);
        let size = std::fs::metadata(&file).unwrap().len();
        std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(size / 2).unwrap();
        assert!(next.open(&file).is_err());
        assert_eq!(next.show.items.len(), 2);
    }
}
