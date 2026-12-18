//! Geometry edits are local to the authored (pre-DMX) frame. Moving a joint
//! independently of its payload counter-transforms its immediate children.
use super::xml::{self, Fields};
use crate::Session;
use glam::{Mat4, Vec3};
use roxmltree::Node;
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];
    pub fn unit(self) -> Vec3 {
        [Vec3::X, Vec3::Y, Vec3::Z][self as usize]
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transform {
    pub node: usize,
    pub revision: Option<u64>,
    pub axis: Axis,
    pub move_mm: Option<f32>,
    pub rotate_deg: Option<f32>,
    #[serde(default)]
    pub pivot: bool,
}

impl Transform {
    pub fn delta(self) -> Result<Mat4, String> {
        match (self.move_mm, self.rotate_deg) {
            (Some(mm), None) if mm.is_finite() => Ok(Mat4::from_translation(self.axis.unit() * mm)),
            (None, Some(deg)) if deg.is_finite() => Ok(Mat4::from_axis_angle(self.axis.unit(), deg.to_radians())),
            _ => Err("Specify exactly one finite move_mm or rotate_deg value.".into()),
        }
    }
}

pub(super) fn geometry(tag: &str) -> bool {
    matches!(
        tag,
        "Geometry"
            | "Beam"
            | "Axis"
            | "GeometryReference"
            | "FilterBeam"
            | "FilterColor"
            | "FilterGobo"
            | "FilterShaper"
            | "MediaServerLayer"
            | "MediaServerCamera"
            | "MediaServerMaster"
            | "Display"
            | "Laser"
            | "WiringObject"
            | "Inventory"
            | "Structure"
            | "Support"
            | "Magnet"
    )
}

pub(super) fn matrix_text(m: Mat4) -> String {
    m.transpose().to_cols_array_2d().iter().map(|[a, b, c, d]| format!("{{{a},{b},{c},{d}}}")).collect()
}

fn local(n: Node<'_, '_>) -> Result<Mat4, String> {
    match n.attribute("Position").filter(|p| !p.trim().is_empty()) {
        Some(value) => stagecraft_gdtf::parse_matrix(value).ok_or_else(|| "Repair the invalid position first.".into()),
        None => Ok(Mat4::IDENTITY),
    }
}

fn patch(source: &str, node: usize, pivot: bool, mut delta: Mat4) -> Result<String, String> {
    let doc = xml::parse(source)?;
    let n = doc.descendants().filter(Node::is_element).nth(node).ok_or("Unknown geometry node")?;
    if !geometry(n.tag_name().name()) || !n.ancestors().any(|a| a.has_tag_name("Geometries")) {
        return Err("Select a geometry node.".into());
    }
    if pivot && !n.has_tag_name("Axis") {
        return Err("Only an Axis has an editable joint.".into());
    }
    if !delta.is_finite() || delta.determinant().abs() < 1e-8 {
        return Err("Invalid or singular transform.".into());
    }
    if delta == Mat4::IDENTITY {
        return Ok(source.into());
    }
    delta.w_axis = (delta.w_axis.truncate() * 0.001).extend(1.);
    let position = |m| Fields::from([("Position".into(), matrix_text(m))]);
    let mut edits = xml::attrs(n, source, &position(local(n)? * delta))?;
    if pivot {
        if n.parent_element().is_some_and(|p| p.has_tag_name("Geometries"))
            && doc
                .descendants()
                .any(|r| r.has_tag_name("GeometryReference") && r.attribute("Geometry") == n.attribute("Name"))
        {
            return Err("A referenced root uses each instance's origin. Edit its references individually.".into());
        }
        let inverse = delta.inverse();
        for child in n.children().filter(Node::is_element) {
            if child.tag_name().namespace() != n.tag_name().namespace() || !geometry(child.tag_name().name()) {
                return Err("Cannot safely offset an unknown joint child.".into());
            }
            edits.extend(xml::attrs(child, source, &position(inverse * local(child)?))?);
        }
        // A model directly on the Axis has no independent transform. Put it
        // on a compensating child once, keeping the Axis name and DMX links.
        if let Some(model) = n.attribute_node("Model").filter(|a| !a.value().is_empty()) {
            let base = format!("{} housing", n.attribute("Name").unwrap_or("Axis"));
            let mut name = base.clone();
            let mut suffix = 2;
            while doc.descendants().any(|r| r.attribute("Name") == Some(&name)) {
                name = format!("{base} {suffix}");
                suffix += 1;
            }
            let mut fields = position(inverse);
            fields.insert("Name".into(), name);
            fields.insert("Model".into(), model.value().into());
            let housing = xml::new_element("Geometry", &fields)?;
            edits.push((model.range(), String::new()));
            let range = n.range();
            let raw = &source[range.clone()];
            if raw.ends_with("/>") {
                edits.push((range.end - 2..range.end, format!(">{housing}</Axis>")));
            } else {
                let end = range.start + raw.rfind("</").ok_or("Missing Axis end tag")?;
                edits.push((end..end, housing));
            }
        }
    }
    Ok(xml::splice(source, edits))
}

impl Session {
    pub(super) fn transform(&mut self, op: Transform) -> Result<(), String> {
        self.transform_local(op.node, op.revision, op.pivot, op.delta()?)
    }

    pub(super) fn transform_local(
        &mut self,
        node: usize,
        revision: Option<u64>,
        pivot: bool,
        delta: Mat4,
    ) -> Result<(), String> {
        if revision.is_some_and(|r| r != self.revision) {
            return Err("The fixture changed. Retry the transform.".into());
        }
        let before = self.snapshot()?;
        let source = patch(&before.xml, node, pivot, delta)?;
        if source != before.xml.as_ref() {
            self.apply_xml(&source, &before.mode, &before.frame, self.revision + 1)?;
            self.history.as_mut().unwrap().push(before);
        }
        Ok(())
    }
}
