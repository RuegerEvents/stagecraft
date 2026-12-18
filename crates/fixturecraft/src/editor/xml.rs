//! Edit ranges in the original UTF-8 document. Serialising the preview model
//! would drop extensions, comments, namespaces and attributes we do not read.
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;

pub type Fields = BTreeMap<String, String>;
#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub node: usize,
    #[serde(default)]
    pub action: Action,
    #[serde(default)]
    pub attributes: Fields,
    pub tag: Option<String>,
    pub revision: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    #[default]
    Set,
    Duplicate,
    Remove,
    Add,
}

#[derive(Serialize, Debug)]
pub struct Row {
    pub id: usize,
    pub parent: Option<usize>,
    pub depth: usize,
    pub tag: String,
    pub attributes: Fields,
    pub label: String,
}
impl Row {
    pub fn attr(&self, key: &str) -> &str {
        self.attributes.get(key).map_or("", String::as_str)
    }
}

pub fn parse(xml: &str) -> Result<Document<'_>, String> {
    let options = roxmltree::ParsingOptions { nodes_limit: 1_000_000, ..Default::default() };
    Document::parse_with_options(xml.trim_end_matches(['\0', ' ', '\t', '\n', '\r']), options)
        .map_err(|e| format!("Cannot edit XML: {e}"))
}

pub fn rows(xml: &str) -> Result<Vec<Row>, String> {
    let doc = parse(xml)?;
    let mut ancestors = Vec::new();
    let mut rows = vec![];
    for (id, n) in doc.descendants().filter(Node::is_element).enumerate() {
        let depth = n.ancestors().skip(1).filter(Node::is_element).count();
        ancestors.truncate(depth);
        let tag = n.tag_name().name();
        let name = n.attribute("Name").unwrap_or("");
        let label = match tag {
            "DMXChannel" => format!(
                "{}  ·  {}",
                n.attribute("Offset").unwrap_or("Virtual"),
                n.children()
                    .find(|c| c.has_tag_name("LogicalChannel"))
                    .and_then(|c| c.attribute("Attribute"))
                    .unwrap_or("Channel")
            ),
            "LogicalChannel" => n.attribute("Attribute").unwrap_or(tag).into(),
            "ChannelFunction" | "ChannelSet" => format!("{}  {}", n.attribute("DMXFrom").unwrap_or("0"), name),
            "FixtureType" => "Fixture".into(),
            "DMXModes" => "DMX modes".into(),
            "DMXChannels" => "Channels".into(),
            "Geometries" => "Geometry tree".into(),
            _ if !name.is_empty() => name.to_owned(),
            _ => tag.into(),
        };
        rows.push(Row {
            id,
            parent: ancestors.last().copied(),
            depth,
            tag: tag.into(),
            label,
            attributes: n
                .attributes()
                .filter(|a| a.namespace().is_none())
                .map(|a| (a.name().to_owned(), a.value().to_owned()))
                .collect(),
        });
        ancestors.push(id);
    }
    Ok(rows)
}

pub fn children(parent: &str) -> &'static [&'static str] {
    match parent {
        "DMXModes" => &["DMXMode"],
        "DMXChannels" => &["DMXChannel"],
        "DMXChannel" => &["LogicalChannel"],
        "LogicalChannel" => &["ChannelFunction"],
        "ChannelFunction" => &["ChannelSet"],
        "Models" => &["Model"],
        "Geometries" | "Geometry" | "Axis" | "Beam" => &["Geometry", "Axis", "Beam", "GeometryReference"],
        "GeometryReference" => &["Break"],
        "Wheels" => &["Wheel"],
        "Wheel" => &["Slot"],
        "Attributes" => &["Attribute"],
        "Properties" => &["Weight", "PowerConsumption"],
        "Revisions" => &["Revision"],
        _ => &[],
    }
}

pub fn fields(tag: &str) -> &'static [&'static str] {
    match tag {
        "FixtureType" => {
            &["Manufacturer", "Name", "ShortName", "LongName", "Description", "Thumbnail", "FixtureTypeID"]
        }
        "Model" => &["Name", "Length", "Width", "Height", "PrimitiveType", "File"],
        "Geometry" | "Axis" => &["Name", "Position", "Model"],
        "Beam" => &[
            "Name",
            "Position",
            "Model",
            "LampType",
            "BeamType",
            "LuminousFlux",
            "BeamAngle",
            "FieldAngle",
            "BeamRadius",
            "ColorTemperature",
            "PowerConsumption",
        ],
        "GeometryReference" => &["Name", "Geometry", "Position", "Model"],
        "Break" => &["DMXBreak", "DMXOffset"],
        "DMXMode" => &["Name", "Geometry", "Description"],
        "DMXChannel" => &["DMXBreak", "Offset", "Geometry", "InitialFunction", "Highlight"],
        "LogicalChannel" => &["Attribute", "Snap", "Master"],
        "ChannelFunction" => &[
            "Name",
            "Attribute",
            "DMXFrom",
            "Default",
            "PhysicalFrom",
            "PhysicalTo",
            "Wheel",
            "RealFade",
            "RealAcceleration",
        ],
        "ChannelSet" => &["Name", "DMXFrom", "PhysicalFrom", "PhysicalTo", "WheelSlotIndex"],
        "Slot" => &["Name", "Color", "MediaFileName"],
        "Wheel" => &["Name"],
        "Attribute" => &["Name", "Pretty", "Feature", "PhysicalUnit"],
        "Revision" => &["Text", "Date", "UserID", "ModifiedBy"],
        "Weight" | "PowerConsumption" => &["Value"],
        _ => &[],
    }
}

pub(super) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;")
}

fn check(tag: &str, key: &str, value: &str) -> Result<(), String> {
    let number = || value.parse::<f32>().ok().filter(|v| v.is_finite());
    let slot = |s: &str| s.trim().parse::<u16>().is_ok_and(|v| (1..=512).contains(&v));
    let valid = match key {
        "Name" | "Manufacturer" | "Attribute" | "Geometry" => !value.trim().is_empty(),
        "Offset" => value.eq_ignore_ascii_case("None") || (value.split(',').count() <= 4 && value.split(',').all(slot)),
        "DMXBreak" => slot(value) || (tag == "DMXChannel" && value == "Overwrite"),
        "DMXOffset" => slot(value),
        "WheelSlotIndex" => value.parse::<u32>().is_ok_and(|n| n > 0),
        "DMXFrom" | "Default" | "Highlight" => {
            fixture_runtime::dmx(value, 4).is_some() || (key == "Highlight" && value == "None")
        }
        "PhysicalFrom" | "PhysicalTo" => number().is_some(),
        "BeamAngle" | "FieldAngle" => number().is_some_and(|v| v > 0. && v <= 180.),
        "Length" | "Width" | "Height" | "BeamRadius" | "PowerConsumption" | "ColorTemperature" | "LuminousFlux"
        | "RealFade" | "RealAcceleration" => number().is_some_and(|v| v >= 0.),
        "Position" => stagecraft_gdtf::parse_matrix(value).is_some(),
        "FixtureTypeID" => uuid::Uuid::parse_str(value).is_ok(),
        "Color" => {
            value.trim_matches(['{', '}']).split(',').count() == 3
                && value.trim_matches(['{', '}']).split(',').all(|c| c.trim().parse::<f32>().is_ok_and(f32::is_finite))
        }
        "Value" if matches!(tag, "PowerConsumption" | "Weight") => number().is_some_and(|v| v >= 0.),
        _ => true,
    };
    if valid { Ok(()) } else { Err(format!("Invalid {key} for {tag}")) }
}

pub(super) fn attrs(n: Node<'_, '_>, xml: &str, changes: &Fields) -> Result<Vec<(Range<usize>, String)>, String> {
    let mut result = vec![];
    let mut extra = String::new();
    for (key, value) in changes {
        let tag = n.tag_name().name();
        let attribute = n.attribute_node(key.as_str());
        if attribute.is_none()
            && !fields(tag).contains(&key.as_str())
            && !(key == "Position"
                && n.ancestors().any(|a| a.has_tag_name("Geometries"))
                && super::transform::geometry(tag))
        {
            return Err(format!("Unknown {tag} field {key}"));
        }
        if attribute.as_ref().is_some_and(|a| a.value() == value) {
            continue;
        }
        check(tag, key, value)?;
        if let Some(a) = attribute {
            let range = a.range_value();
            if !xml.is_char_boundary(range.start) || !xml.is_char_boundary(range.end) {
                return Err("Invalid XML attribute boundary".into());
            }
            result.push((range, escape(value)));
        } else {
            extra.push_str(&format!(" {key}=\"{}\"", escape(value)));
        }
    }
    if !extra.is_empty() {
        let offset =
            n.range().start + xml[n.range()].find([' ', '\t', '\r', '\n', '/', '>']).ok_or("Malformed start tag")?;
        result.push((offset..offset, extra));
    }
    Ok(result)
}

pub(super) fn splice(xml: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| r.start);
    let mut out = String::new();
    let mut start = 0;
    for (r, value) in edits {
        out.push_str(&xml[start..r.start]);
        out.push_str(&value);
        start = r.end;
    }
    out.push_str(&xml[start..]);
    out
}

pub(super) fn new_element(tag: &str, fields_in: &Fields) -> Result<String, String> {
    let mut attributes = String::new();
    for (key, value) in fields_in {
        if tag == "DMXChannel" && key == "Attribute" {
            continue;
        }
        if !fields(tag).contains(&key.as_str()) {
            return Err(format!("Unknown {tag} field {key}"));
        }
        check(tag, key, value)?;
        attributes.push_str(&format!(" {key}=\"{}\"", escape(value)));
    }
    let body = match tag {
        "DMXMode" => "<DMXChannels/>".to_string(),
        "DMXChannel" => {
            let attr = fields_in.get("Attribute").ok_or("Choose a channel attribute")?;
            let geometry = fields_in.get("Geometry").ok_or("Choose a channel geometry")?;
            if !fields_in.contains_key("InitialFunction") {
                let link = escape(&format!("{geometry}_{attr}.{attr}.{attr} 1"));
                attributes.push_str(&format!(r#" InitialFunction="{link}""#));
            }
            new_element("LogicalChannel", &Fields::from([("Attribute".into(), attr.clone())]))?
        }
        "LogicalChannel" => {
            let attr = escape(fields_in.get("Attribute").ok_or("Choose a logical channel attribute")?);
            let (low, high, default) = match attr.as_str() {
                "Pan" => (-270, 270, 128),
                "Tilt" => (-135, 135, 128),
                "Dimmer" => (0, 1, 255),
                _ => (0, 1, 0),
            };
            format!(
                r#"<ChannelFunction Name="{attr} 1" Attribute="{attr}" DMXFrom="0/1" Default="{default}/1" PhysicalFrom="{low}" PhysicalTo="{high}"/>"#
            )
        }
        _ => String::new(),
    };
    Ok(if body.is_empty() { format!("<{tag}{attributes}/>") } else { format!("<{tag}{attributes}>{body}</{tag}>") })
}

// A DMX channel is identified by its geometry and first logical attribute.
// Change only exact path components, keeping unrelated names and extensions.
fn renamed_attribute(channel: Node<'_, '_>, old: &str, new: &str, link: &str) -> Option<String> {
    let geometry = channel.attribute("Geometry")?;
    let (id, rest) = link.split_once('.')?;
    let (attribute, function) = rest.split_once('.')?;
    let id = if id == format!("{geometry}_{old}") { format!("{geometry}_{new}") } else { id.into() };
    let attribute = if attribute == old { new } else { attribute };
    let updated = format!("{id}.{attribute}.{function}");
    (updated != link).then_some(updated)
}

fn channel_links(n: Node<'_, '_>, changes: &Fields, edits: &mut Vec<(Range<usize>, String)>) {
    if n.has_tag_name("DMXChannel")
        && !changes.contains_key("InitialFunction")
        && let (Some(geometry), Some(old), Some(link)) =
            (changes.get("Geometry"), n.attribute("Geometry"), n.attribute_node("InitialFunction"))
        && let Some(suffix) = link.value().strip_prefix(&format!("{old}_"))
    {
        edits.push((link.range_value(), escape(&format!("{geometry}_{suffix}"))));
    }
    if n.has_tag_name("LogicalChannel")
        && let (Some(old), Some(new), Some(channel)) =
            (n.attribute("Attribute"), changes.get("Attribute"), n.parent_element())
    {
        if let Some(link) = channel.attribute_node("InitialFunction")
            && let Some(updated) = renamed_attribute(channel, old, new, link.value())
        {
            edits.push((link.range_value(), escape(&updated)));
        }
        for f in n.children().filter(|c| c.has_tag_name("ChannelFunction")) {
            if let Some(a) = f.attribute_node("Attribute")
                && a.value() == old
            {
                edits.push((a.range_value(), escape(new)));
            }
        }
    }
}

pub fn change(xml: &str, op: &Edit) -> Result<(String, usize), String> {
    let doc = parse(xml)?;
    let n = doc.descendants().filter(Node::is_element).nth(op.node).ok_or("Unknown element. Refresh the tree.")?;
    let tag = n.tag_name().name();
    let range = n.range();
    let parent = n.parent_element().map(|p| p.tag_name().name()).unwrap_or_default();
    let next = op.node + n.descendants().filter(Node::is_element).count();
    match op.action {
        Action::Set => {
            let mut edits = attrs(n, xml, &op.attributes)?;
            channel_links(n, &op.attributes, &mut edits);
            if let (Some(old), Some(new)) = (n.attribute("Name"), op.attributes.get("Name"))
                && !old.is_empty()
                && old != new
            {
                // Rename common GDTF links at the same time as their target.
                let geometry = n.ancestors().any(|a| a.has_tag_name("Geometries"));
                for other in doc.descendants().filter(Node::is_element) {
                    if other.tag_name().namespace() != n.tag_name().namespace() {
                        continue;
                    }
                    let target = other.tag_name().name();
                    for attr in other.attributes().filter(|a| a.namespace().is_none()) {
                        let key = attr.name();
                        let value = attr.value();
                        if other == n && op.attributes.contains_key(key) {
                            continue;
                        }
                        let replacement = match key {
                            "Geometry"
                                if geometry
                                    && matches!(target, "DMXMode" | "DMXChannel" | "GeometryReference")
                                    && value == old =>
                            {
                                Some(new.clone())
                            }
                            "Model"
                                if tag == "Model"
                                    && other.ancestors().any(|a| a.has_tag_name("Geometries"))
                                    && value == old =>
                            {
                                Some(new.clone())
                            }
                            "Wheel" if tag == "Wheel" && target == "ChannelFunction" && value == old => {
                                Some(new.clone())
                            }
                            "Attribute"
                                if tag == "Attribute"
                                    && matches!(target, "ChannelFunction" | "LogicalChannel")
                                    && value == old =>
                            {
                                Some(new.clone())
                            }
                            "InitialFunction" if target == "DMXChannel" && tag == "Attribute" => {
                                renamed_attribute(other, old, new, value)
                            }
                            "InitialFunction"
                                if geometry
                                    && target == "DMXChannel"
                                    && other.attribute("Geometry") == Some(old)
                                    && value.starts_with(&format!("{old}_")) =>
                            {
                                Some(format!("{new}{}", &value[old.len()..]))
                            }
                            "InitialFunction"
                                if tag == "ChannelFunction"
                                    && target == "DMXChannel"
                                    && n.ancestors().any(|a| a == other)
                                    && value
                                        .split_once('.')
                                        .and_then(|(_, rest)| rest.split_once('.'))
                                        .map(|(attr, _)| attr)
                                        == n.parent_element().and_then(|p| p.attribute("Attribute"))
                                    && value.rsplit_once('.').is_some_and(|(_, last)| last == old) =>
                            {
                                Some(format!("{}.{new}", value.rsplit_once('.').unwrap().0))
                            }
                            _ => None,
                        };
                        if let Some(value) = replacement {
                            edits.push((attr.range_value(), escape(&value)));
                        }
                    }
                }
            }
            Ok((splice(xml, edits), op.node))
        }
        Action::Duplicate | Action::Remove => {
            if !children(parent).contains(&tag) {
                return Err(format!("Cannot duplicate or remove {tag} here"));
            }
            if op.action == Action::Remove {
                return Ok((splice(xml, vec![(range, String::new())]), op.node.saturating_sub(1)));
            }
            let mut changes = op.attributes.clone();
            if let Some(name) = n.attribute("Name") {
                changes.entry("Name".into()).or_insert_with(|| format!("{name} copy"));
            }
            let mut edits = attrs(n, xml, &changes)?;
            if tag == "DMXChannel" {
                channel_links(n, &changes, &mut edits);
            }
            for (r, _) in &mut edits {
                r.start -= range.start;
                r.end -= range.start
            }
            let copy = splice(&xml[range.clone()], edits);
            Ok((splice(xml, vec![(range.end..range.end, copy)]), next))
        }
        Action::Add => {
            let child = op.tag.as_deref().ok_or("Missing child tag")?;
            if tag == "FixtureType" && child == "Wheel" && !n.children().any(|c| c.has_tag_name("Wheels")) {
                let wheel = new_element(child, &op.attributes)?;
                let offset = n
                    .children()
                    .find(|c| c.has_tag_name("AttributeDefinitions"))
                    .map(|a| a.range().end)
                    .or_else(|| n.children().find(Node::is_element).map(|a| a.range().start))
                    .ok_or("Missing fixture content")?;
                let index = doc.descendants().filter(Node::is_element).take_while(|a| a.range().start < offset).count();
                return Ok((splice(xml, vec![(offset..offset, format!("<Wheels>{wheel}</Wheels>"))]), index + 1));
            }
            if !children(tag).contains(&child) {
                return Err(format!("Cannot add {child} under {tag}"));
            }
            let new = new_element(child, &op.attributes)?;
            let raw = &xml[range.clone()];
            let patch = if raw.ends_with("/>") {
                (range.end - 2..range.end, format!(">{new}</{tag}>"))
            } else {
                let end = range.start + raw.rfind("</").ok_or("Missing closing tag")?;
                (end..end, new)
            };
            Ok((splice(xml, vec![patch]), next))
        }
    }
}
