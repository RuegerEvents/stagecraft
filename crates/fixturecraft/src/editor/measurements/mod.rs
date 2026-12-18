//! Chat and the native editor exchange measurements only. Images, drawings
//! and source notes never need to be embedded in the exported fixture.
pub(super) mod head;
mod panel;
use super::{description, transform, xml};
use crate::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stagecraft_gdtf::Gdtf;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize)]
struct Target {
    key: String,
    label: String,
    mm: f64,
    #[serde(skip)]
    attr: Option<(usize, &'static str)>,
    signed: bool,
    #[serde(skip)]
    file_mesh: bool,
}
impl Target {
    fn linked(key: &str, label: &str, mm: f64) -> Self {
        Self { key: key.into(), label: label.into(), mm, attr: None, signed: false, file_mesh: false }
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Basis {
    Manual,
    Drawing,
    Measured,
    Estimate,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Measurement {
    key: String,
    mm: f64,
    basis: Basis,
    source: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    submitted_mm: Option<f64>,
    #[serde(default = "enabled")]
    enabled: bool,
}
fn enabled() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    revision: u64,
    measurements: Vec<Measurement>,
}
#[derive(Clone)]
pub(crate) struct Review {
    id: u64,
    revision: u64,
    targets: Vec<Target>,
    measurements: Vec<Measurement>,
    linked: bool,
    candidate: Option<Session>,
    warnings: Vec<String>,
    error: Option<String>,
    compare: bool,
    search: String,
    drawings: Option<(u64, [panel::Elevation; 2])>,
    dismiss: bool,
}

fn targets(source: &str) -> Result<(bool, Vec<Target>), String> {
    if let Some((_, targets)) = head::detect(source) {
        return Ok((true, targets));
    }
    let doc = xml::parse(source)?;
    let mut targets = vec![];
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();
    for (id, n) in doc.descendants().filter(roxmltree::Node::is_element).enumerate() {
        let Some(name) = n.attribute("Name").filter(|s| !s.is_empty()) else { continue };
        let model = n.has_tag_name("Model") && n.parent_element().is_some_and(|p| p.has_tag_name("Models"));
        let prefix = if model {
            "model"
        } else if transform::geometry(n.tag_name().name()) && n.ancestors().any(|a| a.has_tag_name("Geometries")) {
            "geometry"
        } else {
            continue;
        };
        let mut add = |suffix: &str, label: &str, attr: &'static str, mm: f64| {
            let key = format!("{prefix}:{name}:{suffix}");
            if !seen.insert(key.clone()) {
                duplicates.insert(key.clone());
            }
            targets.push(Target {
                key,
                label: format!("{name} · {label}"),
                mm: (mm * 1000.).round() / 1000.,
                attr: Some((id, attr)),
                signed: attr == "Position",
                file_mesh: model && n.attribute("File").is_some_and(|v| !v.is_empty()),
            });
        };
        let number = |key: &str| {
            n.attribute(key)
                .and_then(|v| v.trim().replace(',', ".").parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or_default()
        };
        if model {
            for (key, attr) in [("width", "Length"), ("depth", "Width"), ("height", "Height")] {
                add(key, key, attr, number(attr) * 1000.);
            }
        } else {
            if let Some(m) = position(n) {
                for (key, mm) in ["x", "y", "z"].into_iter().zip(m.w_axis.truncate().to_array()) {
                    add(key, &format!("local {}", key.to_uppercase()), "Position", mm as f64 * 1000.);
                }
            }
            if n.has_tag_name("Beam") {
                add("lens_diameter", "beam diameter", "BeamRadius", number("BeamRadius") * 2000.);
            }
        }
    }
    targets.retain(|t| !duplicates.contains(&t.key));
    Ok((false, targets))
}

fn position(n: roxmltree::Node<'_, '_>) -> Option<glam::Mat4> {
    n.attribute("Position")
        .filter(|s| !s.trim().is_empty())
        .map_or(Some(glam::Mat4::IDENTITY), stagecraft_gdtf::parse_matrix)
}

fn generic(source: &str, changes: &[(&Target, f64)]) -> Result<(String, Vec<String>), String> {
    let doc = xml::parse(source)?;
    let nodes: Vec<_> = doc.descendants().filter(roxmltree::Node::is_element).collect();
    let mut edits = BTreeMap::<usize, xml::Fields>::new();
    let mut poses = HashMap::new();
    let mut warnings = vec![];
    for &(t, mm) in changes {
        let (id, attr) = t.attr.ok_or("Missing measurement target")?;
        if attr == "Position" {
            let m = poses.entry(id).or_insert(position(nodes[id]).ok_or("Invalid position")?);
            let axis = match t.key.rsplit(':').next() {
                Some("x") => 0,
                Some("y") => 1,
                _ => 2,
            };
            m.w_axis[axis] = (mm / 1000.) as f32;
            edits.entry(id).or_default().insert(attr.into(), transform::matrix_text(*m));
        } else {
            edits
                .entry(id)
                .or_default()
                .insert(attr.into(), (mm / if attr == "BeamRadius" { 2000. } else { 1000. }).to_string());
        }
    }
    if changes.iter().any(|(t, _)| t.file_mesh) {
        warnings.push(
            "Imported meshes may retain their original scale. Check the preview and the model dimensions.".into(),
        );
    }
    let mut patches = vec![];
    for (id, fields) in edits {
        patches.extend(xml::attrs(nodes[id], source, &fields)?);
    }
    Ok((xml::splice(source, patches), warnings))
}

fn next_id() -> u64 {
    // Stay exactly representable in JSON clients using double precision.
    uuid::Uuid::new_v4().as_u128() as u64 & ((1 << 52) - 1)
}

impl Review {
    fn new(s: &Session, measurements: Vec<Measurement>) -> Result<Self, String> {
        let (linked, targets) = targets(description(&s.file)?)?;
        let mut draft = Self {
            id: next_id(),
            revision: s.revision,
            targets,
            measurements,
            linked,
            candidate: None,
            warnings: vec![],
            error: None,
            compare: false,
            search: String::new(),
            drawings: None,
            dismiss: false,
        };
        let keys: HashSet<_> = draft.measurements.iter().map(|m| m.key.as_str()).collect();
        if !draft.linked {
            draft.targets.sort_by_key(|t| !keys.contains(t.key.as_str()));
        }
        draft.rebuild(s)?;
        Ok(draft)
    }
    fn rebuild(&mut self, s: &Session) -> Result<(), String> {
        self.id = next_id();
        self.candidate = None;
        self.warnings.clear();
        if self.revision != s.revision {
            return Err("Fixture changed. Start a new review.".into());
        }
        let mut changes = vec![];
        let mut seen = HashSet::new();
        let indices: HashMap<_, _> = self.targets.iter().enumerate().map(|(i, t)| (t.key.as_str(), i)).collect();
        let mut values: Vec<_> = self.targets.iter().map(|t| t.mm).collect();
        for m in &self.measurements {
            let &index =
                indices.get(m.key.as_str()).ok_or_else(|| format!("Unknown or ambiguous measurement: {}", m.key))?;
            let target = &self.targets[index];
            if !seen.insert(&m.key) {
                return Err(format!("Duplicate measurement: {}", m.key));
            }
            if m.source.trim().is_empty() || m.source.len() > 512 {
                return Err("Give a short source or reason for each value.".into());
            }
            if !m.enabled {
                continue;
            }
            if !m.mm.is_finite() || m.mm.abs() > 1_000_000. || (!target.signed && m.mm <= 0.) {
                return Err(format!("Invalid dimension for {}", target.label));
            }
            if target.mm != m.mm {
                changes.push((target, m.mm));
            }
            values[index] = m.mm;
        }
        if changes.is_empty() {
            return Ok(());
        }
        let source = description(&s.file)?;
        let (text, warnings) = if self.linked {
            let (range, _) = head::detect(source).ok_or("The measured head template changed.")?;
            let (block, warnings) = head::update(&values)?;
            (xml::splice(source, vec![(range, block)]), warnings)
        } else {
            generic(source, &changes)?
        };
        self.warnings = warnings;
        xml::parse(&text)?;
        let file = Gdtf::from_archive(s.file.archive.with_description(text.into_bytes()), vec![])
            .map_err(|e| e.to_string())?;
        let mut candidate = Session::for_mode(Arc::new(file), &s.mode)?;
        candidate.revision = (1 << 62) | self.id;
        self.candidate = Some(candidate);
        Ok(())
    }
    fn summary(&self) -> Value {
        json!({"id":self.id,"measurements":self.measurements,"warnings":self.warnings,"error":self.error,
            "can_apply":self.candidate.is_some(),"size_mm":self.candidate.as_ref().and_then(bounds)})
    }
}
fn bounds(s: &Session) -> Option<[f32; 3]> {
    s.runtime.mesh.flatten().bounds().map(|(lo, hi)| (hi - lo).to_array())
}
impl Session {
    pub(crate) fn begin_measurements(&mut self) -> Result<(), String> {
        self.ensure_no_review()?;
        self.review = Some(Box::new(Review::new(self, vec![])?));
        Ok(())
    }
    pub(crate) fn ensure_no_review(&self) -> Result<(), String> {
        if self.review.is_some() { Err("Apply or discard the measurement proposal first.".into()) } else { Ok(()) }
    }
    fn accept_model(&mut self, id: u64) -> Result<(), String> {
        let review = self.review.as_ref().ok_or("No pending proposal")?;
        if review.revision != self.revision || review.id != id {
            return Err("The proposal changed. Inspect it again.".into());
        }
        let candidate = review.candidate.as_ref().ok_or("No valid changes to apply")?;
        let before = self.snapshot()?;
        let xml = description(&candidate.file)?.to_owned();
        self.apply_xml(&xml, &before.mode, &before.frame, self.revision + 1)?;
        self.history.as_mut().unwrap().push(before);
        self.review = None;
        Ok(())
    }
    pub(super) fn model_command(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "fixture_model_inspect" => {}
            "fixture_model_propose" => {
                if self.review.as_ref().is_some_and(|r| !r.measurements.is_empty()) {
                    return Err("Review the current measurements before submitting a new proposal.".into());
                }
                let Proposal { revision, measurements } =
                    serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                if revision != self.revision {
                    return Err("Stale fixture revision. Inspect the model again.".into());
                }
                if measurements.iter().any(|m| m.basis == Basis::Manual) {
                    return Err("Specify drawing, measured or estimate as basis.".into());
                }
                if measurements.is_empty() {
                    return Err("Supply at least one measurement.".into());
                }
                self.review = Some(Box::new(Review::new(self, measurements)?));
            }
            "fixture_model_apply" | "fixture_model_discard" => {
                let id = args["id"].as_u64().ok_or("Missing proposal id")?;
                if self.review.as_ref().is_none_or(|r| r.id != id) {
                    return Err("Unknown or outdated proposal id".into());
                }
                if name == "fixture_model_apply" {
                    self.accept_model(id)?;
                } else {
                    self.review = None;
                }
            }
            _ => return Err(format!("Unknown command {name}")),
        }
        let mut result = json!({"revision":self.revision,"dirty":self.dirty(),"size_mm":bounds(self),
            "proposal":self.review.as_ref().map(|r|r.summary())});
        if name == "fixture_model_inspect" {
            let (linked, mut targets) = targets(description(&self.file)?)?;
            if let Some(filter) = args["filter"].as_str() {
                let filter = filter.to_lowercase();
                targets.retain(|t| t.key.to_lowercase().contains(&filter) || t.label.to_lowercase().contains(&filter));
            }
            result["linked_head"] = linked.into();
            result["targets"] = json!(targets);
        }
        Ok(result)
    }
}
