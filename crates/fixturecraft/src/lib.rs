//! FixtureCraft — native single-device GDTF bench.
mod editor;
pub mod project;
pub mod ui;
mod validation;

use std::path::Path;
use std::sync::Arc;

use fixture_runtime::{Runtime, State};
use serde_json::{Value, json};
use stagecraft_gdtf::{Aim, Gdtf};

const DEMO: &[u8] = include_bytes!("../../../testdata/gdtf/FixtureCraft@Bench Spot.gdtf");

#[derive(Clone)]
pub struct Session {
    pub file: Arc<Gdtf>,
    pub mode: String,
    pub runtime: Arc<Runtime>,
    pub frame: Vec<Vec<u8>>,
    revision: u64,
    history: Option<Box<editor::History>>,
    pub(crate) review: Option<Box<editor::measurements::Review>>,
    pub preview: lighting_renderer::Settings,
}

impl Session {
    pub fn demo() -> Self {
        Self::load(DEMO).expect("bundled fixture")
    }

    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let file = Gdtf::from_bytes(bytes).map_err(|e| e.to_string())?;
        let mode = file.fixture.modes.first().ok_or("Fixture has no DMX modes")?.name.clone();
        let mut session = Self::for_mode(Arc::new(file), &mode)?;
        session.history = Some(Box::new(editor::History::new(bytes, session.file.clone())));
        Ok(session)
    }

    pub fn for_mode(file: Arc<Gdtf>, mode: &str) -> Result<Self, String> {
        let mode = mode.to_owned();
        let runtime = Arc::new(Runtime::new(&file, &mode)?);
        let frame = runtime.defaults();
        Ok(Self {
            file,
            mode,
            runtime,
            frame,
            revision: 0,
            history: None,
            review: None,
            preview: lighting_renderer::Settings::default(),
        })
    }

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let mut next = Self::load(&data)?;
        next.revision = self.revision + 1;
        next.preview = self.preview;
        *self = next;
        Ok(())
    }

    pub fn select(&mut self, mode: &str) -> Result<(), String> {
        self.ensure_no_review()?;
        self.runtime = Arc::new(Runtime::new(&self.file, mode)?);
        self.mode = mode.to_owned();
        self.frame = self.runtime.defaults();
        self.revision += 1;
        Ok(())
    }

    pub fn set(&mut self, index: usize, value: u32) -> Result<(), String> {
        self.runtime.channels.get(index).ok_or("Unknown channel")?.write(&mut self.frame, value)
    }

    pub fn breaks(&self) -> Vec<&[u8]> {
        self.frame.iter().map(Vec::as_slice).collect()
    }

    pub fn state(&self) -> State {
        self.state_aimed(Aim::default())
    }

    /// The state with the axes DMX does not move turned by hand.
    pub fn state_aimed(&self, aim: Aim) -> State {
        self.runtime.evaluate_aimed(&self.breaks(), aim).expect("complete frame")
    }

    /// Set the pan and tilt levels to these angles.
    pub fn point(&mut self, aim: Aim) {
        self.runtime.point(&mut self.frame, aim);
    }

    pub fn execute(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        if matches!(
            name,
            "fixture_edit" | "fixture_undo" | "fixture_redo" | "fixture_transform" | "fixture_open" | "fixture_new"
        ) {
            self.ensure_no_review()?;
        }
        match name {
            "fixture_preview" => update_preview(&mut self.preview, args)?,
            "fixture_open" | "fixture_new" => {
                self.edit_command(name, args)?;
            }
            "fixture_mode" => self.select(args["mode"].as_str().ok_or("Missing mode")?)?,
            "fixture_set" => {
                let index = args["channel"].as_u64().and_then(|i| usize::try_from(i).ok()).ok_or("Invalid channel")?;
                let value = args["value"].as_u64().and_then(|v| u32::try_from(v).ok()).ok_or("Invalid value")?;
                self.set(index, value)?;
            }
            "fixture_defaults" => self.frame = self.runtime.defaults(),
            "fixture_inspect" => (),
            _ => return self.edit_command(name, args),
        }
        let state = self.state();
        let frame = self.breaks();
        let channels: Vec<_> = self
            .runtime
            .channels
            .iter()
            .enumerate()
            .map(|(i, ch)| {
                json!({
                    "channel":i,"attribute":ch.patch.attribute,"geometry":ch.patch.geometry,
                    "break":ch.patch.dmx_break,"slots":ch.patch.offsets,"max":ch.max,
                    "value":ch.read(&frame).unwrap(),"physical":state.channels[i],"wheel_slot":ch.slot_name(ch.read(&frame).unwrap())
                })
            })
            .collect();
        let beams: Vec<_> = state
            .beams
            .iter()
            .map(|b| {
                json!({
                    "origin_mm":b.origin.to_array(),"direction":b.direction.to_array(),
                    "intensity":b.intensity,"angle_deg":b.angle_deg,"color_rgb":b.color.to_array(),
                    "iris":b.iris,"strobe_hz":b.strobe.hz,"strobe":(b.strobe.hz > 0.).then(|| b.strobe.pattern.label()),"gobo":b.gobo.is_some() || b.gobo2.is_some() || b.wheels.iter().any(Option::is_some),
                    "wheel_speed_deg_s":b.wheels.each_ref().map(|w|w.as_ref().map(|v|v.speed_dps)),
                    "frost":b.frost,"focus_m":b.focus_mm.map(|d| d / 1000.),"prism_facets":b.prism.as_ref().map_or(0,|p|p.len()),
                    "optics": (["gobo1","gobo2","prism"]).into_iter().zip(b.rotation).map(|(name,r)|json!({
                        "name":name,"angle_deg":r.angle_deg,"speed_deg_s":r.speed_dps
                    })).collect::<Vec<_>>()
                })
            })
            .collect();
        Ok(
            json!({"revision":self.revision,"dirty":self.dirty(),"manufacturer":self.file.fixture.manufacturer,"name":self.file.fixture.name,
        "mode":self.mode,"modes":self.file.fixture.modes.iter().map(|m|&m.name).collect::<Vec<_>>(),
        "channels":channels,"beams":beams,"warnings":self.runtime.warnings,"preview":preview_json(&self.preview)}),
        )
    }
}

pub fn preview_json(settings: &lighting_renderer::Settings) -> Value {
    json!({"mode":preview_mode_name(settings.mode),"haze":settings.haze,"wisps":settings.wisps,
           "exposure_ev":settings.exposure_ev,"turbulence":settings.turbulence,"speed":settings.speed,"glare":settings.glare,"bloom":settings.glare,"flare":settings.flare,"fill":settings.fill,
           "shadows":settings.shadows,"reflections":settings.reflections,"roughness":settings.roughness,"ambient":settings.ambient})
}

pub fn update_preview(preview: &mut lighting_renderer::Settings, args: &Value) -> Result<(), String> {
    let object = args.as_object().ok_or("Preview arguments must be an object")?;
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "exposure_ev"
                | "mode"
                | "haze"
                | "wisps"
                | "turbulence"
                | "speed"
                | "glare"
                | "bloom"
                | "fill"
                | "flare"
                | "shadows"
                | "reflections"
                | "roughness"
                | "ambient"
        ) {
            return Err(format!("Unknown preview argument {key}"));
        }
    }
    let mut next = *preview;
    if let Some(value) = object.get("exposure_ev") {
        next.exposure_ev =
            value.as_f64().filter(|v| (-4.0..=4.0).contains(v)).ok_or("Exposure must be between -4 and 4 EV")? as f32;
    }
    if let Some(value) = object.get("shadows") {
        next.shadows = value.as_bool().ok_or("Invalid preview shadows")?;
    }
    if let Some(value) = object.get("mode") {
        next.mode = match value.as_str().ok_or("Invalid preview mode")? {
            "focus" => lighting_renderer::Mode::Focus,
            "live" => lighting_renderer::Mode::Live,
            "studio" => lighting_renderer::Mode::Studio,
            _ => return Err("Invalid preview mode".into()),
        };
    }
    if let (Some(a), Some(b)) = (object.get("glare"), object.get("bloom"))
        && a.as_f64() != b.as_f64()
    {
        return Err("Use bloom or its legacy alias glare with the same value.".into());
    }
    for (key, slot) in [
        ("haze", &mut next.haze),
        ("wisps", &mut next.wisps),
        ("turbulence", &mut next.turbulence),
        ("speed", &mut next.speed),
        (if object.contains_key("bloom") { "bloom" } else { "glare" }, &mut next.glare),
        ("flare", &mut next.flare),
        ("fill", &mut next.fill),
        ("reflections", &mut next.reflections),
        ("roughness", &mut next.roughness),
        ("ambient", &mut next.ambient),
    ] {
        if let Some(value) = object.get(key) {
            let value = value.as_f64().ok_or_else(|| format!("Invalid preview {key}"))?;
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(format!("Preview {key} must be between 0 and 1"));
            }
            *slot = value as f32;
        }
    }
    *preview = next;
    Ok(())
}

pub fn preview_mode_name(mode: lighting_renderer::Mode) -> &'static str {
    match mode {
        lighting_renderer::Mode::Focus => "focus",
        lighting_renderer::Mode::Live => "live",
        lighting_renderer::Mode::Studio => "studio",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_and_faders_agree() {
        let mut s = Session::demo();
        assert_eq!(s.frame[0], [128, 0, 128, 0, 255, 255]);
        s.set(3, 7).unwrap();
        assert_eq!(s.state().beams[0].intensity, 0.);
        let response = s.execute("fixture_set", &json!({"channel":3,"value":8})).unwrap();
        assert_eq!(response["beams"][0]["intensity"], 1.);
        assert_eq!(s.state().beams[0].intensity, 1.);
        assert!(s.set(3, 256).is_err());
        assert!(s.select("bad mode").is_err());
        assert_eq!(s.frame[0][5], 8);
        s.select("Basic").unwrap();
        assert_eq!(s.frame[0], [128, 128, 255, 255]);
    }
}
