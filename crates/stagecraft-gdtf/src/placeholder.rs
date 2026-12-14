//! Writes a minimal GDTF for a fixture that has no GDTF yet (a placeholder): one
//! box-shaped body hanging below the hanging point with a beam at its bottom, the
//! physical data and DMX modes with a channel count. Channel 1 is the dimmer; the
//! others are numbered custom attributes (`Channel2` …), so consoles and MVR
//! viewers read the file like any other GDTF until the real one replaces it.
//!
//! The output depends only on [`Placeholder`] (fixed zip timestamps), so the same
//! input gives the same bytes and the same asset hash.

use std::fmt::Write as _;
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

/// What a placeholder GDTF describes.
#[derive(Debug, Clone, PartialEq)]
pub struct Placeholder {
    pub manufacturer: String,
    pub name: String,
    pub long_name: String,
    pub description: String,
    /// GDTF `FixtureTypeID`, a GUID.
    pub fixture_type_id: String,
    /// Body length (x), width (y) and height (z), metres.
    pub size_m: [f32; 3],
    pub weight_kg: Option<f32>,
    pub power_w: Option<f32>,
    /// Beam angle, degrees; the field angle is 1.4 times it.
    pub beam_angle: f32,
    /// DMX modes: name and channel count (≥ 1), all on break 1.
    pub modes: Vec<(String, u32)>,
}

/// The `.gdtf` archive (zip with `description.xml`).
pub fn write(p: &Placeholder) -> Vec<u8> {
    let xml = description_xml(p);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);
    zip.start_file("description.xml", opts).expect("zip in memory");
    zip.write_all(xml.as_bytes()).expect("zip in memory");
    zip.finish().expect("zip in memory").into_inner()
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// A GDTF matrix that only translates along z (metres).
fn down(z: f32) -> String {
    format!("{{1,0,0,0}}{{0,1,0,0}}{{0,0,1,{z}}}{{0,0,0,1}}")
}

fn short_name(name: &str) -> String {
    let s: String = name.chars().filter(|c| c.is_alphanumeric()).take(8).collect();
    if s.is_empty() { "PH".into() } else { s }
}

/// The `description.xml` of a placeholder.
pub fn description_xml(p: &Placeholder) -> String {
    let [l, w, h] = p.size_m.map(|v| v.max(0.001));
    let lens = (l.min(w) * 0.6).max(0.01);
    let beam = p.beam_angle.clamp(0.5, 179.0);
    let field = (beam * 1.4).min(179.0);
    let most = p.modes.iter().map(|m| m.1).max().unwrap_or(1).max(1);

    let mut attrs = String::from(
        r#"<Attribute Name="Dimmer" Pretty="Dim" Feature="Dimmer.Dimmer" PhysicalUnit="LuminousIntensity"/>"#,
    );
    for n in 2..=most {
        let _ = write!(attrs, r#"<Attribute Name="Channel{n}" Pretty="Ch{n}" Feature="Control.Control"/>"#);
    }

    let mut modes = String::new();
    for (name, count) in &p.modes {
        let _ = write!(modes, r#"<DMXMode Name="{}" Geometry="Body"><DMXChannels>"#, esc(name));
        for n in 1..=(*count).max(1) {
            let (geo, attr) = if n == 1 { ("Beam", "Dimmer".to_string()) } else { ("Body", format!("Channel{n}")) };
            let _ = write!(
                modes,
                r#"<DMXChannel DMXBreak="1" Offset="{n}" InitialFunction="{geo}_{attr}.{attr}.{attr} 1" Highlight="None" Geometry="{geo}"><LogicalChannel Attribute="{attr}" Snap="No" Master="None" MibFade="0" DMXChangeTimeLimit="0"><ChannelFunction Name="{attr} 1" Attribute="{attr}" OriginalAttribute="" DMXFrom="0/1" Default="0/1" PhysicalFrom="0" PhysicalTo="1" RealFade="0" RealAcceleration="0"/></LogicalChannel></DMXChannel>"#
            );
        }
        modes.push_str("</DMXChannels><Relations/><FTMacros/></DMXMode>");
    }

    let mut props = String::new();
    if let Some(kg) = p.weight_kg {
        let _ = write!(props, r#"<Weight Value="{kg}"/>"#);
    }
    if let Some(w) = p.power_w {
        let _ = write!(
            props,
            r#"<PowerConsumption Value="{w}" PowerFactor="1" Connector="Power" VoltageLow="100" VoltageHigh="240" FrequencyLow="50" FrequencyHigh="60"/>"#
        );
    }
    // Without a value the beam carries no PowerConsumption: readers then report
    // "unknown" instead of 0 W.
    let power = p.power_w.map(|w| format!(r#" PowerConsumption="{w}""#)).unwrap_or_default();

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<GDTF DataVersion="1.2">
  <FixtureType Name="{name}" ShortName="{short}" LongName="{long}" Manufacturer="{maker}" Description="{desc}" FixtureTypeID="{id}" Thumbnail="" RefFT="" CanHaveChildren="Yes">
    <AttributeDefinitions>
      <ActivationGroups/>
      <FeatureGroups>
        <FeatureGroup Name="Dimmer" Pretty="Dimmer"><Feature Name="Dimmer"/></FeatureGroup>
        <FeatureGroup Name="Control" Pretty="Control"><Feature Name="Control"/></FeatureGroup>
      </FeatureGroups>
      <Attributes>{attrs}</Attributes>
    </AttributeDefinitions>
    <Wheels/>
    <PhysicalDescriptions><Properties>{props}</Properties></PhysicalDescriptions>
    <Models>
      <Model Name="Body" Length="{l}" Width="{w}" Height="{h}" PrimitiveType="Cube"/>
      <Model Name="Lens" Length="{lens}" Width="{lens}" Height="0.002" PrimitiveType="Cylinder"/>
    </Models>
    <Geometries>
      <Geometry Name="Body" Model="Body" Position="{body}">
        <Beam Name="Beam" Model="Lens" Position="{beam_at}" LampType="LED"{power} LuminousFlux="10000" ColorTemperature="6000" BeamAngle="{beam}" FieldAngle="{field}" BeamRadius="{radius}" BeamType="Spot" ColorRenderingIndex="100"/>
      </Geometry>
    </Geometries>
    <DMXModes>{modes}</DMXModes>
    <Revisions><Revision Text="Placeholder generated by StageCraft; replace with the manufacturer's GDTF" Date="2026-01-01T00:00:00" UserID="0"/></Revisions>
    <FTPresets/>
    <Protocols/>
  </FixtureType>
</GDTF>
"#,
        name = esc(&p.name),
        short = esc(&short_name(&p.name)),
        long = esc(&p.long_name),
        maker = esc(&p.manufacturer),
        desc = esc(&p.description),
        id = esc(&p.fixture_type_id),
        body = down(-h / 2.0),
        beam_at = down(-h / 2.0),
        radius = lens / 2.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gdtf, Lod};

    fn spec() -> Placeholder {
        Placeholder {
            manufacturer: "Astera".into(),
            name: "QuikSpot".into(),
            long_name: "Astera QuikSpot <placeholder>".into(),
            description: "test".into(),
            fixture_type_id: "8f4c0d2a-0000-4000-8000-000000000001".into(),
            size_m: [0.12, 0.12, 0.25],
            weight_kg: Some(1.5),
            power_w: Some(60.0),
            beam_angle: 20.0,
            modes: vec![("1ch".into(), 1), ("8ch".into(), 8)],
        }
    }

    #[test]
    fn reads_back_with_modes_size_and_physical_data() {
        let bytes = write(&spec());
        let g = Gdtf::from_bytes(&bytes).expect("parses");
        assert_eq!(g.fixture.manufacturer, "Astera");
        assert_eq!(g.fixture.name, "QuikSpot");
        assert_eq!(g.fixture.long_name, "Astera QuikSpot <placeholder>");
        assert_eq!(g.fixture.physical.weight_kg, Some(1.5));
        assert_eq!(g.fixture.power_w(), Some(60.0));
        let modes = g.resolve_modes();
        assert_eq!(modes.len(), 2);
        assert_eq!(modes[0].footprint.iter().collect::<Vec<_>>(), vec![(&1, &1)]);
        assert_eq!(modes[1].footprint.iter().collect::<Vec<_>>(), vec![(&1, &8)]);
        assert_eq!(modes[1].channels.len(), 8);
        assert_eq!(modes[0].channels[0].attribute, "Dimmer");
        let mesh = g.mesh(None, Lod::Default);
        let (lo, hi) = mesh.flatten().bounds().expect("has geometry");
        let d = hi - lo;
        assert!((d.x - 120.0).abs() < 1.0 && (d.y - 120.0).abs() < 1.0, "{d:?}");
        assert!((hi.z).abs() < 1.0, "hangs from the origin: {hi:?}");
        assert!((lo.z + 252.0).abs() < 2.0, "body plus lens below: {lo:?}");
        assert_eq!(mesh.beams().len(), 1);
        assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    }

    #[test]
    fn same_input_same_bytes() {
        assert_eq!(write(&spec()), write(&spec()));
    }
}
