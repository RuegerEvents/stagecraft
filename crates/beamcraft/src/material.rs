//! Map MVR classification and glTF materials to preview surfaces.
//! Image references are resolved solely inside this archive.
use lighting_renderer::{Paint, TEXTURE_SIDE};
use stagecraft_gdtf::models::gltf::Surface as Imported;
use stagecraft_mvr::{ObjectKind, Resources};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Generic,
    Deck,
    Wall,
    Fabric,
    Steel,
    Timber,
}

impl Kind {
    pub fn classify(kind: ObjectKind, object: &str, class: &str, layer: &str) -> Self {
        if kind == ObjectKind::Truss {
            return Self::Steel;
        }
        for text in [object, class, layer] {
            let lower = text.to_lowercase();
            let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
            if has(&["curtain", "drape", "vorhang", "velvet", "molton", "masking", "gaze", "schal"]) {
                return Self::Fabric;
            }
            if has(&["truss", "traverse", "rohr", "metal", "steel", "geländer", "alu "]) {
                return Self::Steel;
            }
            if has(&["holz", "timber", "oak", "wood", "parkett", "parquet", "treppe", "stair"]) {
                return Self::Timber;
            }
            if has(&["wall", "wand", "wände", "ceiling", "dach", "decke", "plaster", "concrete"]) {
                return Self::Wall;
            }
            if has(&["stage deck", "deck", "bühne", "floor", "stage floor", "podest", "platform", "boden"]) {
                return Self::Deck;
            }
        }
        Self::Generic
    }

    /// The material StageCraft names in its models (`stagecraft_mvr::glb::Finish`). It knows
    /// better than a guess from the object's name, and an object can have several.
    fn named(name: &str) -> Option<Self> {
        match name.strip_prefix("stagecraft ")?.split(' ').next()? {
            "timber" => Some(Self::Timber),
            "metal" => Some(Self::Steel),
            "cloth" => Some(Self::Fabric),
            _ => None,
        }
    }

    fn paint(self, src: Option<&Imported>, layer: Option<usize>) -> Paint {
        let name = src.map(|m| m.name.to_lowercase()).unwrap_or_default();
        let named = Self::named(&name);
        let kind = named.unwrap_or(self);
        let (base, roughness, metal, grain) = match kind {
            Self::Generic => ([0.35, 0.36, 0.38], 0.72, 0., 0.),
            Self::Deck => ([0.22, 0.23, 0.25], 0.48, 0., 1.),
            Self::Wall => ([0.55, 0.53, 0.50], 0.91, 0., 2.),
            Self::Fabric => ([0.05, 0.048, 0.065], 0.98, 0., 3.),
            Self::Steel => ([0.46, 0.49, 0.54], 0.30, 0.92, 4.),
            Self::Timber => ([0.42, 0.235, 0.112], 0.56, 0., 5.),
        };
        let mut p = Paint { color: base, roughness, metal, grain, layer: layer.map_or(-1., |i| i as f32), uv: [0.; 2] };
        if let Some(m) = src {
            let [r, g, b, _] = m.color;
            if named.is_some() {
                // The kind says how it shines.
            } else if (name.contains("metal") || name.contains("slvr")) && self != Self::Fabric {
                p.metal = 0.85;
                p.roughness = 0.33;
            } else if !name.is_empty() && name != "material" && name != "vwdefaultmaterial" && layer.is_none() {
                p.metal = m.metallic;
                p.roughness = m.roughness;
            }
            if layer.is_some() || name.starts_with("stagecraft ") && name.ends_with("finish") {
                p.color = [r, g, b];
            } else if name != "vwdefaultmaterial" && ([r, g, b] != [1.; 3] || kind == Self::Generic && !name.is_empty())
            {
                p.color = [r, g, b].map(|c| c.clamp(0.018, 1.));
            }
        }
        p
    }
}

#[derive(Default)]
pub struct Pictures {
    pub pixels: Vec<Vec<u8>>,
    found: HashMap<String, Option<usize>>,
}

impl Pictures {
    fn load(&mut self, res: &Resources, uri: &str) -> Option<usize> {
        if let Some(index) = self.found.get(uri) {
            return *index;
        }
        let index = (|| {
            if self.pixels.len() >= 64 {
                return None;
            }
            let key = res.resolve(uri).or_else(|| res.resolve(&uri.replace("%20", " ")))?;
            let data = res.get(key)?;
            let mut reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(128 << 20);
            reader.limits(limits);
            let image =
                reader.decode().ok()?.resize_exact(TEXTURE_SIDE, TEXTURE_SIDE, image::imageops::FilterType::Triangle);
            self.pixels.push(image.into_rgba8().into_raw());
            Some(self.pixels.len() - 1)
        })();
        self.found.insert(uri.to_string(), index);
        index
    }

    pub fn paint(
        &mut self,
        kind: Kind,
        res: &Resources,
        raw: &stagecraft_gdtf::models::RawMesh,
        surfaces: Vec<Imported>,
    ) -> Vec<Paint> {
        let mut vertices = vec![kind.paint(None, None); raw.positions.len()];
        for surface in surfaces {
            let image = surface
                .image
                .as_ref()
                .filter(|_| surface.uv.len() == surface.vertices.len())
                .and_then(|uri| self.load(res, uri));
            let paint = kind.paint(Some(&surface), image);
            for (i, index) in surface.vertices.enumerate() {
                vertices[index] = Paint { uv: surface.uv.get(i).copied().unwrap_or_default(), ..paint };
            }
        }
        if raw.normals.as_ref().is_some_and(|n| n.len() == raw.positions.len()) {
            vertices
        } else {
            raw.indices.iter().map(|&i| vertices[i as usize]).collect()
        }
    }
}

use crate::rig::Scenery;
use lighting_renderer::Finish;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Surface {
    pub key: String,
    pub name: String,
    pub change: Edit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub color: Option<[u8; 3]>,
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    pub texture: Option<bool>,
}

fn linear(c: u8) -> f32 {
    let x = f32::from(c) / 255.;
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}
fn srgb(x: f32) -> u8 {
    let v = if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1. / 2.4) - 0.055 };
    (v * 255.).round() as u8
}
impl Edit {
    pub fn finish(self) -> Finish {
        Finish {
            color: self.color.map(|c| glam::Vec3::from_array(c.map(linear))),
            roughness: self.roughness,
            metallic: self.metallic,
            hide_texture: self.texture == Some(false),
        }
    }
}

impl Scenery {
    pub fn summary(&self) -> Value {
        let p = self.paint.first().copied().unwrap_or_default();
        json!({"key":self.surface.key,"name":self.surface.name,"instances":self.placements.len(),
            "textured":self.paint.iter().any(|p|p.layer>=0.),
            "first_surface":{"color":p.color.map(srgb),"roughness":p.roughness,"metallic":p.metal},
            "override":self.surface.change})
    }
    pub fn update(&mut self, values: &Value) -> Result<Value, String> {
        let mut fields = values.as_object().ok_or("Expected material properties")?.clone();
        fields.remove("key");
        let reset =
            fields.remove("reset").map(|v| v.as_bool().ok_or("Expected a boolean reset")).transpose()?.unwrap_or(false);
        let edit: Edit = serde_json::from_value(fields.into()).map_err(|e| e.to_string())?;
        if [edit.metallic, edit.roughness].into_iter().flatten().any(|x| !(0.0..=1.0).contains(&x)) {
            return Err("Metallic and roughness must be between 0 and 1.".into());
        }
        let old = if reset { Edit::default() } else { self.surface.change };
        self.surface.change = Edit {
            color: edit.color.or(old.color),
            roughness: edit.roughness.or(old.roughness),
            metallic: edit.metallic.or(old.metallic),
            texture: edit.texture.or(old.texture),
        };
        Ok(self.summary())
    }
}

pub fn controls(ui: &mut egui::Ui, scenery: &mut [Scenery], selected: &mut Option<usize>, open: bool) {
    if scenery.is_empty() {
        return;
    }
    egui::CollapsingHeader::new("Materials").open(open.then_some(true)).show(ui, |ui| {
        let label = ui.label("Shift-click scenery to pick a model.");
        *selected = selected.filter(|i| *i < scenery.len());
        egui::ComboBox::from_id_salt("surface model")
            .width(ui.available_width())
            .selected_text(
                selected.map_or_else(
                    || "Select a model…".to_owned(),
                    |i| format!("{} · {}", i + 1, scenery[i].surface.name),
                ),
            )
            .truncate()
            .show_ui(ui, |ui| {
                for (i, m) in scenery.iter().enumerate() {
                    ui.selectable_value(selected, Some(i), format!("{} · {}", i + 1, m.surface.name));
                }
            })
            .response
            .labelled_by(label.id);
        let Some(index) = *selected else { return };
        let model = &mut scenery[index];
        let first = model.paint.first().copied().unwrap_or_default();
        let change = &mut model.surface.change;
        if model.placements.len() > 1 {
            ui.label(format!("Changes affect all {} instances.", model.placements.len()));
        }
        ui.horizontal(|ui| {
            let mut rgb = change.color.unwrap_or_else(|| first.color.map(srgb));
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                change.color = Some(rgb);
            }
            ui.label("Base color");
            if model.paint.iter().any(|p| p.layer >= 0.) {
                let mut texture = change.texture.unwrap_or(true);
                if ui.checkbox(&mut texture, "Texture").changed() {
                    change.texture = Some(texture);
                }
            }
        });
        for (field, label, original) in
            [(&mut change.roughness, "Roughness", first.roughness), (&mut change.metallic, "Metallic", first.metal)]
        {
            let mut v = field.unwrap_or(original);
            if ui.add(egui::Slider::new(&mut v, 0.0..=1.0).fixed_decimals(2).text(label)).changed() {
                *field = Some(v);
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (name, color, roughness, metallic) in [
                ("Velvet", [64, 8, 19], 0.97, 0.),
                ("Oak", [174, 117, 73], 0.56, 0.),
                ("Steel", [174, 183, 195], 0.29, 0.93),
                ("Black deck", [54, 55, 61], 0.52, 0.),
            ] {
                if ui.button(name).clicked() {
                    *change = Edit {
                        color: Some(color),
                        roughness: Some(roughness),
                        metallic: Some(metallic),
                        texture: Some(false),
                    };
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(*change != Edit::default(), egui::Button::new("Restore original")).clicked() {
                *change = Edit::default();
            }
            ui.weak("Preview only");
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    #[test]
    fn object_specific_finishes_override_layer_defaults() {
        let class = |name, layer| Kind::classify(ObjectKind::SceneObject, name, "", layer);
        assert_eq!(class("Vorhang", "Bühnendecke"), Kind::Fabric);
        assert_eq!(class("Geometrie", "Wände"), Kind::Wall);
        assert_eq!(class("Stair", "Floor"), Kind::Timber);
        assert_eq!(Kind::classify(ObjectKind::Truss, "", "", "Bühne"), Kind::Steel);
        assert!(Kind::Steel.paint(None, None).roughness < Kind::Fabric.paint(None, None).roughness);
    }

    #[test]
    fn uv_coordinates_follow_unwelded_faces_and_shared_images() {
        use image::ImageEncoder;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[180, 40, 25, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut res = Resources::default();
        res.insert("oak wood.png".to_string(), png);
        let mut pics = Pictures::default();
        let raw = stagecraft_gdtf::models::RawMesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            indices: vec![1, 2, 0],
            ..Default::default()
        };
        let surface = || Imported {
            vertices: 0..3,
            color: [1.; 4],
            name: "wood".into(),
            metallic: 0.,
            roughness: 0.6,
            image: Some("oak%20wood.png".into()),
            uv: vec![[0., 0.], [1., 0.], [0., 1.]],
        };
        for _ in 0..2 {
            let paint = pics.paint(Kind::Timber, &res, &raw, vec![surface()]);
            assert_eq!(paint[0].uv, [1., 0.]);
            assert_eq!(paint[1].uv, [0., 1.]);
            assert_eq!(paint[0].layer, 0.);
        }
        assert_eq!(pics.pixels.len(), 1);
        assert!(pics.load(&res, "missing.png").is_none());
    }
}
