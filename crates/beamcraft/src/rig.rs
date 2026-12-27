//! An MVR scene keeps its world matrices and original patch. Fixture types and
//! scenery are shared, while local channel edits belong to one instance only.
use crate::material::{Kind, Pictures};
use fixturecraft::Session as Device;
use glam::{Mat4, Vec3};
use lighting_renderer::{Mode, Settings};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stagecraft_gdtf::{Aim, Gdtf, Mesh, models};
use stagecraft_mvr::{self as mvr, DmxAddress, Matrix, ObjectKind, Uuid};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use crate::demo;

pub struct Unit {
    pub uuid: Uuid,
    pub name: String,
    pub fid: String,
    pub layer: String,
    pub patch: Vec<DmxAddress>,
    pub world: Mat4,
    pub manual_zoom: Option<mvr::optics::ManualZoom>,
    /// Pan and tilt from the plan: fixed for lamps turned by hand, the starting levels
    /// for moving heads.
    pub aim: Aim,
    pub hidden: bool,
    // Source identity stays fixed when a user overrides the mode in BeamCraft.
    pub profile: Option<([u8; 32], String)>,
    pub device: Option<Device>,
    pub live: Option<Device>,
    pub issue: Option<String>,
}

impl Unit {
    /// A physical lens setting belongs to the rig, independent of the desk
    /// frame, live input and look playback. Keep flux unchanged: the renderer
    /// distributes it over the new beam footprint.
    pub fn state(&self) -> Option<fixture_runtime::State> {
        let mut state = self.live.as_ref().or(self.device.as_ref())?.state_aimed(self.aim);
        if let Some(zoom) = self.manual_zoom {
            for beam in &mut state.beams {
                beam.angle_deg = zoom.beam as f32;
                beam.field_deg = zoom.field() as f32;
            }
        }
        Some(state)
    }

    pub fn address(&self) -> String {
        if self.patch.is_empty() {
            return "Unpatched".into();
        }
        self.patch.iter().map(|a| format!("{}.{:03}", a.universe(), a.address())).collect::<Vec<_>>().join(" / ")
    }

    fn summary(&self) -> Value {
        let patch: Vec<_> = self
            .patch
            .iter()
            .map(|a| json!({"break":a.dmx_break,"universe":a.universe(),"address":a.address()}))
            .collect();
        json!({"uuid":self.uuid.to_string(),"fid":self.fid,"name":self.name,"layer":self.layer,
            "manual_zoom_deg":self.manual_zoom.map(|z|z.beam),"patch":patch,"world_mm":self.world.to_cols_array(),"mode":self.device.as_ref().map(|d|&d.mode),"issue":self.issue})
    }
}

pub struct Scenery {
    pub surface: crate::material::Surface,
    pub paint: Vec<lighting_renderer::Paint>,
    pub mesh: Mesh,
    pub placements: Vec<Mat4>,
}

/// The largest coplanar horizontal area below the middle of the scene.
/// Count in world space so repeated, rotated and tiled platforms contribute
/// to the same plane. Ignore vertical faces and downward-facing undersides.
fn deck_height(scenery: &[Scenery], max_z: f32) -> Option<f32> {
    let mut areas = std::collections::BTreeMap::<i32, f64>::new();
    for model in scenery {
        for placement in &model.placements {
            for triangle in model.mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] =
                    triangle.map(|i| placement.transform_point3(Vec3::from_array(model.mesh.positions[i as usize])));
                if a.z > max_z || (a.z - b.z).abs() > 0.5 || (a.z - c.z).abs() > 0.5 {
                    continue;
                }
                let area = (b - a).cross(c - a).z * 0.5;
                if area > 0. && area.is_finite() {
                    *areas.entry(a.z.round() as i32).or_default() += area as f64;
                }
            }
        }
    }
    areas.into_iter().filter(|(_, area)| *area >= 250_000.).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(z, _)| z as f32)
}

pub struct Session {
    pub source: mvr::Mvr,
    pub hidden: HashSet<Uuid>,
    pub show: crate::show::Show,
    pub video: crate::video::Job,
    pub title: String,
    pub units: Vec<Unit>,
    pub selected: Option<usize>,
    pub scenery: Vec<Scenery>,
    pub pictures: Pictures,
    pub warnings: Vec<String>,
    pub preview: Settings,
    pub input: crate::input::Input,
    pub revision: u64,
    pub linked: Option<u64>,
    pub initial_camera: Option<mvr::link::Camera>,
    pub focus_requested: bool,
    pub stage_requested: bool,
    pub low: Vec3,
    pub high: Vec3,
    pub floor: f32,
    pub deck: Option<f32>,
}

fn matrix(m: &Matrix) -> Mat4 {
    let [x, y, z, t] = [m.u, m.v, m.w, m.o].map(|v| Vec3::from_array(v.map(|n| n as f32)));
    Mat4::from_cols(x.extend(0.), y.extend(0.), z.extend(0.), t.extend(1.))
}

fn read_model(
    name: &str,
    data: &[u8],
    kind: Kind,
    res: &mvr::Resources,
    pictures: &mut Pictures,
) -> Result<(Mesh, Vec<lighting_renderer::Paint>), String> {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let (mut raw, surfaces) = match ext.as_str() {
        "glb" | "gltf" => models::gltf::load_scene(data)?,
        "3ds" => (models::three_ds::load(data)?, vec![]),
        _ => return Err(format!("Unsupported geometry: {name}")),
    };
    if ext != "3ds" {
        raw.transform(Mat4::from_scale(Vec3::splat(1000.)));
    }
    if raw.indices.is_empty() {
        return Err(format!("No triangles in {name}"));
    }
    let paint = pictures.paint(kind, res, &raw, surfaces);
    Ok((raw.into_mesh(name), paint))
}

impl Session {
    pub fn optics_demo() -> Self {
        let mut rig = Self::import("Optics demo".into(), demo::build(true));
        demo::light(&mut rig);
        rig.selected = Some(2);
        rig.preview.mode = Mode::Studio;
        for (i, u) in rig.units[..6].iter_mut().enumerate() {
            let d = u.device.as_mut().unwrap();
            let frame = &mut d.frame[0];
            // Warm and cool washes flank two pairs of projected gobos.
            frame[13] = [90, 16, 0, 0, 16, 90][i];
            frame[14] = [225, 255, 255, 255, 255, 225][i];
            frame[17] = [0, 246, 190, 190, 190, 0][i];
            frame[19] = [128, 164, 97, 162, 94, 128][i];
            frame[20] = [0, 0, 70, 150, 0, 0][i];
            frame[21] = [128, 128, 140, 116, 128, 128][i];
            frame[22] = [185, 0, 0, 0, 0, 185][i];
            frame[23] = [8, 108, 128, 128, 146, 238][i];
            // Sharp on the deck, about 5 m below.
            frame[24] = 86;
            if i == 0 || i == 5 {
                frame[6..10].copy_from_slice(&[0, 0, 0, 200]);
            }
        }
        rig
    }

    pub fn demo() -> Self {
        let mut rig = Self::import("Demo stage".into(), demo::scene());
        demo::light(&mut rig);
        rig
    }

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let mut next = if crate::show::is_project(path) {
            Self::load_project(path)?
        } else {
            let file = mvr::read_mvr_file(path).map_err(|e| e.to_string())?;
            if file.mvr.scene.layers.is_empty() {
                return Err("No MVR layers found".into());
            }
            let mut next = Self::import(path.file_name().unwrap_or_default().to_string_lossy().into_owned(), file);
            next.preview = self.preview;
            next
        };
        next.video = std::mem::take(&mut self.video);
        next.input.set_path(path);
        next.revision = self.revision + 1;
        let linked = self.linked.is_some();
        *self = next;
        if linked {
            crate::link::detach();
        }
        Ok(())
    }

    fn import(title: String, file: mvr::Import) -> Self {
        Self::import_visible(title, file, &HashSet::new())
    }

    pub fn import_visible(title: String, file: mvr::Import, hidden: &HashSet<Uuid>) -> Self {
        let mut warnings: Vec<_> = file.warnings.iter().map(ToString::to_string).collect();
        let mvr::Mvr { scene, resources, header } = file.mvr;
        let zooms = scene.manual_zooms();
        let aims = scene.aims();
        let mut types = HashMap::new();
        let mut profiles = HashMap::new();
        let mut units = Vec::new();
        let mut animated = HashSet::new();
        let mut low = Vec3::splat(f32::INFINITY);
        let mut high = -low;
        let mut include = |p: Vec3| {
            if p.is_finite() {
                low = low.min(p);
                high = high.max(p);
            }
        };
        for (layer, o) in scene.objects() {
            if o.kind != ObjectKind::Fixture {
                continue;
            }
            let world = matrix(&o.world);
            let invisible = hidden.contains(&o.uuid);
            if !invisible {
                include(world.w_axis.truncate());
            }
            let mut profile = None;
            let mut issue = None;
            let result = (|| -> Result<Device, String> {
                let spec = o.gdtf_spec.as_deref().filter(|n| !n.trim().is_empty()).ok_or("No GDTF specified")?;
                let key = resources.resolve_gdtf(spec).ok_or_else(|| format!("Missing GDTF {spec}"))?;
                let (hash, g) = types
                    .entry(key)
                    .or_insert_with(|| {
                        let bytes = resources.get(key).unwrap();
                        Gdtf::from_bytes(bytes)
                            .map(|file| (<[u8; 32]>::from(Sha256::digest(bytes)), Arc::new(file)))
                            .map_err(|e| e.to_string())
                    })
                    .clone()?;
                let wanted = o.gdtf_mode.as_deref().unwrap_or_default();
                let mode = g
                    .fixture
                    .mode(wanted)
                    .or_else(|| g.fixture.modes.iter().find(|m| m.name.trim().eq_ignore_ascii_case(wanted.trim())))
                    .or_else(|| {
                        issue = Some(format!("Mode '{wanted}' missing. Using first mode for preview."));
                        g.fixture.modes.first()
                    })
                    .ok_or("No modes in GDTF")?;
                let mode = mode.name.clone();
                profile = Some((hash, mode.clone()));
                profiles.entry((key, mode.clone())).or_insert_with(|| Device::for_mode(g, &mode)).clone()
            })();
            let aim = aims.get(&o.uuid).map(|&[pan_deg, tilt_deg]| Aim { pan_deg, tilt_deg });
            let device = match result {
                Ok(mut d) => {
                    if let Some(aim) = aim {
                        d.point(aim);
                    }
                    if d.runtime.mesh.parts.iter().any(|part| part.mesh.is_some()) {
                        animated.insert(o.uuid);
                    }
                    Some(d)
                }
                Err(e) => {
                    issue = Some(e);
                    None
                }
            };
            if let Some(msg) = &issue {
                warnings.push(format!("{}: {msg}", o.name));
            }
            let fid = if o.fixture_id.is_empty() && o.fixture_id_numeric > 0 {
                o.fixture_id_numeric.to_string()
            } else {
                o.fixture_id.clone()
            };
            let mut patch = o.addresses.clone();
            patch.sort_by_key(|a| a.dmx_break);
            units.push(Unit {
                manual_zoom: zooms.get(&o.uuid).copied(),
                aim: aim.unwrap_or_default(),
                uuid: o.uuid,
                name: o.name.clone(),
                layer: layer.name.clone(),
                fid,
                patch,
                world,
                hidden: invisible,
                profile,
                device,
                live: None,
                issue,
            });
        }
        let classes: HashMap<_, _> = scene.aux.classes.iter().map(|c| (c.uuid, c.name.as_str())).collect();
        let finishes: HashMap<_, _> = scene
            .objects()
            .into_iter()
            .map(|(layer, o)| {
                let class = o.classing.and_then(|id| classes.get(&id).copied()).unwrap_or_default();
                (o.uuid, Kind::classify(o.kind, &o.name, class, &layer.name))
            })
            .collect();
        let mut pictures = Pictures::default();
        // Drafting grids can extend many metres below the venue. Keep
        // their geometry, but use physical layers to locate the ground.
        let grids: HashSet<_> = scene
            .objects()
            .into_iter()
            .filter(|(l, _)| l.name.trim().eq_ignore_ascii_case("grid"))
            .map(|(_, o)| o.uuid)
            .collect();
        let names: HashMap<_, _> =
            scene.objects().into_iter().map(|(layer, o)| (o.uuid, format!("{} · {}", layer.name, o.name))).collect();
        let mut labels = HashMap::new();
        let mut placed = HashMap::<(&str, Kind, bool), Vec<Mat4>>::new();
        for geo in scene.geometry_instances() {
            if hidden.contains(&geo.object) || animated.contains(&geo.object) {
                continue;
            }
            if let Some(key) = resources.resolve(&geo.file_name) {
                let group = (key, finishes.get(&geo.object).copied().unwrap_or_default(), grids.contains(&geo.object));
                labels
                    .entry(group)
                    .or_insert_with(|| names.get(&geo.object).cloned().unwrap_or_else(|| key.to_string()));
                placed.entry(group).or_default().push(matrix(&geo.world));
            } else {
                warnings.push(format!("Missing model {}", geo.file_name));
            }
        }
        let mut scenery = Vec::new();
        let mut physical_floor = f32::INFINITY;
        for ((name, kind, grid), placements) in placed {
            match read_model(name, resources.get(name).unwrap(), kind, &resources, &mut pictures) {
                Ok((mesh, paint)) => {
                    if let Some((lo, hi)) = mesh.bounds() {
                        for world in &placements {
                            for x in [lo.x, hi.x] {
                                for y in [lo.y, hi.y] {
                                    for z in [lo.z, hi.z] {
                                        let corner = world.transform_point3(Vec3::new(x, y, z));
                                        if !grid {
                                            physical_floor = physical_floor.min(corner.z);
                                        }
                                        include(corner);
                                    }
                                }
                            }
                        }
                    }
                    let surface = crate::material::Surface {
                        key: format!("{kind:?}/{grid}/{name}"),
                        name: labels.remove(&(name, kind, grid)).unwrap_or_default(),
                        ..Default::default()
                    };
                    scenery.push(Scenery { surface, mesh, paint, placements });
                }
                Err(e) => warnings.push(format!("{name}: {e}")),
            }
        }
        scenery.sort_by(|a, b| (&a.surface.name, &a.surface.key).cmp(&(&b.surface.name, &b.surface.key)));
        if !low.is_finite() {
            low = Vec3::ZERO;
            high = Vec3::splat(1000.);
        }
        let floor =
            if scenery.is_empty() && high.z - low.z < 1000. { (low.z - 4000.).min(0.) } else { low.z.min(0.) - 2. };
        let floor = if !grids.is_empty() && physical_floor.is_finite() {
            let lamp_min = units.iter().filter(|u| !u.hidden).map(|u| u.world.w_axis.z).fold(physical_floor, f32::min);
            lamp_min.min(0.) - 2.
        } else {
            floor
        };
        low.z = low.z.min(floor);
        let deck = deck_height(&scenery, (floor + high.z) * 0.5);
        let selected = units.iter().position(|u| u.device.is_some()).or_else(|| (!units.is_empty()).then_some(0));
        Self {
            video: Default::default(),
            show: crate::show::Show { fog: crate::stage::Fog::detect(&units), travel: 2., ..Default::default() },
            source: mvr::Mvr { scene, resources, header },
            hidden: hidden.clone(),
            input: crate::input::Input::new(&units),
            title,
            units,
            scenery,
            pictures,
            selected,
            warnings,
            low,
            high,
            floor,
            deck,
            revision: 0,
            linked: None,
            initial_camera: None,
            focus_requested: false,
            stage_requested: false,
            preview: Settings::default(),
        }
    }

    /// Supply a missing definition for this session only. Never change the MVR or its patch.
    pub fn attach(&mut self, uuid: Uuid, path: &Path, mode: Option<&str>) -> Result<(), String> {
        let unit = self.units.iter_mut().find(|u| u.uuid == uuid).ok_or("Unknown fixture")?;
        if unit.device.is_some() {
            return Err("This fixture already has a profile".into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let mut d = Device::load(&bytes)?;
        if let Some(mode) = mode {
            d.select(mode)?;
        }
        self.show.dirty = true;
        self.show.attachments.insert(uuid, bytes);
        unit.device = Some(d);
        unit.issue = Some("Local profile for this preview only".into());
        self.revision += 1;
        Ok(())
    }

    pub fn set_mode(&mut self, index: usize, mode: &str) -> Result<(), String> {
        self.set_modes(&[index], mode)
    }

    pub fn set_modes(&mut self, indices: &[usize], mode: &str) -> Result<(), String> {
        // Compile all replacements before touching a single live frame.
        let mut changes = Vec::new();
        for &index in indices {
            let unit = self.units.get(index).ok_or("No fixture selected")?;
            if unit.live.is_some() {
                return Err("Stop DMX input before changing the mode".into());
            }
            let d = unit.device.as_ref().ok_or("Missing fixture profile")?;
            if d.mode == mode {
                continue;
            }
            let mut next = d.clone();
            next.select(mode)?;
            changes.push((index, next));
        }
        if changes.is_empty() {
            return Ok(());
        }
        for (index, d) in changes {
            self.units[index].device = Some(d);
            self.units[index].issue =
                Some("Local mode override. Check the original patch before using this mode.".into());
        }
        self.show.looks.cancel();
        self.show.dirty = true;
        self.revision += 1;
        Ok(())
    }

    pub fn execute(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.input.sync(&mut self.units);
        self.tick();
        if matches!(name, "dmx_start" | "fixture_set" | "fixture_defaults" | "fixture_mode") {
            self.show.looks.cancel();
        }
        match name {
            "dmx_start" => {
                let config =
                    serde_json::from_value(args.clone()).map_err(|e| format!("Invalid DMX configuration: {e}"))?;
                self.input.start(config, &mut self.units)?;
                return Ok(self.input.status(None));
            }
            "dmx_stop" => {
                self.input.stop(&mut self.units);
                return Ok(self.input.status(None));
            }
            "dmx_status" => {
                let universe = args
                    .get("universe")
                    .map(|v| {
                        v.as_u64().and_then(|i| u32::try_from(i).ok()).filter(|&i| i > 0).ok_or("Invalid universe")
                    })
                    .transpose()?;
                return Ok(self.input.status(universe));
            }
            "rig_open" => self.open(Path::new(args["path"].as_str().ok_or("Missing path")?))?,
            "rig_inspect" => (),
            "rig_materials" => {
                return Ok(json!({"materials":self.scenery.iter().map(Scenery::summary).collect::<Vec<_>>()}));
            }
            "rig_set_material" => {
                let key = args["key"].as_str().ok_or("Missing material key")?;
                let model = self.scenery.iter_mut().find(|m| m.surface.key == key).ok_or("Unknown material key")?;
                let value = model.update(args)?;
                self.show.dirty = true;
                return Ok(value);
            }
            "fixture_attach" => {
                let i = self.selected.ok_or("No fixture selected")?;
                self.attach(
                    self.units[i].uuid,
                    Path::new(args["path"].as_str().ok_or("Missing path")?),
                    args["mode"].as_str(),
                )?;
                return Ok(self.units[i].summary());
            }
            "rig_select" => {
                let uuid =
                    args["uuid"].as_str().ok_or("Missing fixture UUID")?.parse::<Uuid>().map_err(|e| e.to_string())?;
                let i = self.units.iter().position(|u| u.uuid == uuid).ok_or("Unknown fixture")?;
                self.selected = Some(i);
                return Ok(self.units[i].summary());
            }
            "fixture_mode" => {
                let i = self.selected.ok_or("No fixture selected")?;
                self.set_mode(i, args["mode"].as_str().ok_or("Missing mode")?)?;
                return Ok(self.units[i].summary());
            }
            "rig_frame_stage" => {
                self.show.current = Some(crate::show::pose(&crate::ui::stage_view(self, 16. / 9.)));
                self.show.flight = None;
                self.show.apply_camera = false;
                self.stage_requested = true;
                return Ok(json!({"requested":true}));
            }
            "fixture_preview" => {
                fixturecraft::update_preview(&mut self.preview, args)?;
                self.show.dirty = true;
            }
            "fixture_defaults" | "fixture_set" | "fixture_inspect" => {
                let unit = &mut self.units[self.selected.ok_or("No fixture selected")?];
                if unit.live.is_some() && name != "fixture_inspect" {
                    return Err("Stop DMX input before editing local levels".into());
                }
                let device = unit.live.as_mut().or(unit.device.as_mut()).ok_or("No usable profile for this fixture")?;
                device.preview = self.preview;
                let mut out = device.execute(name, args)?;
                self.show.dirty |= name != "fixture_inspect";
                for (value, b) in out["beams"].as_array_mut().unwrap().iter_mut().zip(unit.state().unwrap().beams) {
                    value["angle_deg"] = json!(b.angle_deg);
                    value["field_deg"] = json!(b.field_deg);
                    value["flux_lm"] = json!(b.flux_lm);
                    value["world_origin_mm"] = json!(unit.world.transform_point3(b.origin).to_array());
                    value["world_direction"] =
                        json!(unit.world.transform_vector3(b.direction).normalize_or_zero().to_array());
                }
                out["fixture"] = unit.summary();
                out["network_controlled"] = json!(unit.live.is_some());
                return Ok(out);
            }
            _ => return self.show_command(name, args),
        }
        Ok(json!({"name":self.title,"selected":self.selected.map(|i|self.units[i].uuid.to_string()),
            "fixtures":self.units.iter().map(Unit::summary).collect::<Vec<_>>(),
            "textures":self.pictures.pixels.len(),"models":self.scenery.iter().map(|m|m.placements.len()).sum::<usize>(),
            "warnings":self.warnings,"preview":fixturecraft::preview_json(&self.preview)}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_instances_have_separate_levels_and_shared_profiles() {
        let mut rig = Session::demo();
        assert_eq!(rig.units.len(), 8);
        assert_eq!(rig.scenery.len(), 2);
        assert_eq!(rig.deck, Some(450.));
        assert!(rig.warnings.is_empty(), "{:?}", rig.warnings);
        assert_eq!(rig.units[6].address(), "1.121 / 2.001");
        let (a, b) = (rig.units[0].device.as_ref().unwrap(), rig.units[1].device.as_ref().unwrap());
        assert!(Arc::ptr_eq(&a.runtime, &b.runtime));
        let id = rig.units[1].uuid.to_string();
        rig.execute("rig_select", &json!({"uuid":id})).unwrap();
        rig.execute("fixture_set", &json!({"channel":2,"value":0})).unwrap();
        assert_eq!(rig.units[0].device.as_ref().unwrap().state().beams[0].intensity, 1.);
        assert_eq!(rig.units[1].device.as_ref().unwrap().state().beams[0].intensity, 0.);
        assert!(rig.open(Path::new("not-a-rig.mvr")).is_err());
        assert_eq!(rig.selected, Some(1));
    }

    #[test]
    fn material_updates_are_local_and_atomic() {
        let mut rig = Session::demo();
        let all = rig.execute("rig_materials", &json!({})).unwrap();
        let key = &all["materials"][0]["key"];
        let revision = rig.revision;
        let cmd = "rig_set_material";
        rig.execute(cmd, &json!({"key":key,"metallic":0.4,"color":[11,22,33]})).unwrap();
        let updated = rig.execute(cmd, &json!({"key":key,"roughness":0.1})).unwrap();
        assert_eq!(updated["override"]["color"], json!([11, 22, 33]));
        for invalid in [
            json!({"key":key,"reset":true,"roughness":1.1}),
            json!({"key":key,"color":[256,2,3]}),
            json!({"key":"missing","texture":false}),
        ] {
            assert!(rig.execute(cmd, &invalid).is_err());
        }
        assert_eq!(rig.execute("rig_materials", &json!({})).unwrap()["materials"][0], updated);
        rig.execute(cmd, &json!({"key":key,"reset":true})).unwrap();
        assert_eq!(rig.execute("rig_materials", &json!({})).unwrap(), all);
        assert_eq!(rig.revision, revision);
    }

    #[test]
    fn absent_profile_keeps_patch_and_reports_issue() {
        let mut file = demo::scene();
        file.mvr.scene.layers[0].children[2].gdtf_spec = Some("missing".into());
        let mut rig = Session::import("Partial".into(), file);
        assert!(rig.units[0].device.is_none());
        assert!(rig.units[0].issue.is_some());
        assert_eq!(rig.units[0].address(), "1.001");
        assert_eq!(rig.selected, Some(1));
        let id = rig.units[0].uuid;
        rig.attach(id, Path::new("../../testdata/gdtf/FixtureCraft@Bench Spot.gdtf"), Some("Basic")).unwrap();
        assert_eq!(rig.units[0].device.as_ref().unwrap().mode, "Basic");
        assert_eq!(rig.units[0].address(), "1.001");
    }

    #[test]
    #[ignore = "local MVR corpus"]
    fn local_rigs() {
        fn visit(dir: &Path, counts: &mut [usize; 8]) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, counts);
                    continue;
                }
                if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("mvr")) {
                    continue;
                }
                let import = mvr::read_mvr_file(&path).unwrap();
                let originals: Vec<_> = import
                    .mvr
                    .scene
                    .objects_of(ObjectKind::Fixture)
                    .map(|o| (o.uuid, matrix(&o.world), o.addresses.clone()))
                    .collect();
                let rig = Session::import(String::new(), import);
                assert_eq!(originals.len(), rig.units.len());
                for ((uuid, world, mut patch), unit) in originals.into_iter().zip(&rig.units) {
                    patch.sort_by_key(|a| a.dmx_break);
                    assert!(uuid == unit.uuid && world == unit.world && patch == unit.patch);
                    if let Some(device) = &unit.device {
                        let state = device.state();
                        assert!(state.transforms.iter().all(Mat4::is_finite));
                        counts[2] += 1;
                        counts[3] += state.beams.len();
                        counts[7] += usize::from(unit.issue.is_some());
                    } else if unit
                        .issue
                        .as_deref()
                        .is_some_and(|e| e.starts_with("Missing GDTF") || e.starts_with("No GDTF"))
                    {
                        counts[5] += 1;
                    } else {
                        counts[6] += 1;
                    }
                }
                counts[0] += 1;
                counts[1] += rig.units.len();
                counts[4] += rig.scenery.iter().map(|m| m.placements.len()).sum::<usize>();
            }
        }
        let mut counts = [0; 8];
        visit(Path::new("../../testdata/private"), &mut counts);
        println!(
            "files, fixtures, compiled, beams, placed meshes, missing profiles, other errors, fallback modes: {counts:?}"
        );
    }
}

#[cfg(test)]
mod finish_tests {
    use super::*;
    #[test]
    fn generated_glb_imports_the_actual_model_finish() {
        for rgb in [[183, 124, 80], [250, 250, 248], [255, 255, 255], [0, 0, 0]] {
            let glb = mvr::glb::write_colored_glb(
                &[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                &[],
                &[0, 1, 2],
                &[(3, mvr::glb::Finish { material: None, color: Some(rgb) })],
            );
            let (_, paint) =
                read_model("model.glb", &glb, Kind::Wall, &mvr::Resources::default(), &mut Pictures::default())
                    .unwrap();
            let color = Color32::from(egui::Rgba::from_rgb(paint[0].color[0], paint[0].color[1], paint[0].color[2]));
            assert_eq!([color.r(), color.g(), color.b()], rgb);
        }
    }
    use egui::Color32;
}
