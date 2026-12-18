//! A parametric starting point for hanging, single-lens moving heads.
//! Only regenerate a block that still exactly matches our own output.
use super::{Target, xml};
use std::ops::Range;

const KEYS: [(&str, &str); 12] = [
    ("base_width", "Base width"),
    ("base_depth", "Base depth"),
    ("base_height", "Base height"),
    ("yoke_width", "Yoke outside width"),
    ("yoke_depth", "Yoke depth"),
    ("yoke_height", "Yoke height"),
    ("head_width", "Head width"),
    ("head_depth", "Head depth"),
    ("head_height", "Head length incl. lens"),
    ("tilt_drop", "Mount to tilt centre"),
    ("overall_height", "Mount to lens"),
    ("lens_diameter", "Lens diameter"),
];
type Dims = [f64; 12];
const DEFAULT: Dims = [400., 255., 96., 370., 120., 300., 250., 242., 290., 345., 510., 155.];

pub(crate) fn initial(source: &str) -> Result<String, String> {
    let doc = xml::parse(source)?;
    let fixture = doc.root_element().children().find(|c| c.has_tag_name("FixtureType")).ok_or("Missing fixture")?;
    let node = |tag: &str| fixture.children().find(|c| c.has_tag_name(tag)).ok_or("Missing template section");
    let range = node("PhysicalDescriptions")?.range().start..node("Geometries")?.range().end;
    Ok(xml::splice(source, vec![(range, block(DEFAULT))]))
}

pub(super) fn detect(source: &str) -> Option<(Range<usize>, Vec<Target>)> {
    let start = source.find("<Models><!-- FC head 1 ")?;
    let marker = source[start..].strip_prefix("<Models><!-- FC head 1 ")?.split_once(" -->")?.0;
    let dims: Dims = serde_json::from_str(marker).ok()?;
    let expected = block(dims);
    if !source[start..].starts_with(&expected) {
        return None;
    }
    let targets = KEYS.iter().zip(dims).map(|(&(key, label), mm)| Target::linked(key, label, mm)).collect();
    Some((start..start + expected.len(), targets))
}

pub(super) fn update(values: &[f64]) -> Result<(String, Vec<String>), String> {
    let dims: Dims = values.try_into().map_err(|_| "Incomplete measured head")?;
    let [_, _, base, yoke, _, fork, w, d, h, tilt, total, lens] = dims;
    if total <= base + h || tilt <= total - h || tilt >= total || tilt > base + fork {
        return Err(
            "Place the tilt centre inside the head and within reach of the yoke. Check both distances from the mount."
                .into(),
        );
    }
    if h <= 4. || lens > w.min(d) {
        return Err("The head must fit the lens diameter and be more than 4 mm high.".into());
    }
    let mut notes = vec![];
    if w >= yoke {
        notes.push("Head overlaps the template arms. Check the outside yoke width.".into());
    }
    if total - h < base + fork * 0.15 {
        notes.push("Head overlaps the top of the yoke in the neutral pose.".into());
    }
    if base + fork > total {
        notes.push("Yoke extends below the lens. Mount to lens is not the overall height.".into());
    }
    Ok((block(dims), notes))
}

fn block(dims: Dims) -> String {
    let [bw, bd, bh, yw, yd, yh, hw, hd, hh, tilt, total, lens] = dims;
    let pos = |z: f64| format!("{{1,0,0,0}}{{0,1,0,0}}{{0,0,1,{}}}{{0,0,0,1}}", z / 1000.);
    let mut out = format!("<Models><!-- FC head 1 {} -->", serde_json::to_string(&dims).unwrap());
    let barrel = (hh - 2.) * 0.24;
    let arm = (0.12 * yw).min(((yw - hw) * 0.38).max(1.));
    let bridge = yh * 0.15;
    let bearing = (yd * 0.72).min(2. * (bh + yh - tilt).max(0.)).min(0.35 * hh);
    let shaft = ((yw - hw * 0.8) * 0.5).max(1.);
    for (name, kind, x, y, z) in [
        ("Base", "Base1_1", bw, bd, bh),
        ("Bridge", "Cube", yw, yd, bridge),
        ("Arm", "Cube", arm, yd, yh - bridge),
        ("Bearing", "Cylinder", bearing.max(1.), bearing.max(1.), shaft),
        ("Housing", "Head", hw, hd, hh - 2. - barrel),
        ("Barrel", "Cylinder", (hw * 0.84).max(lens), (hd * 0.84).max(lens), barrel),
        ("Lens", "Cylinder", lens, lens, 2.),
    ] {
        out.push_str(&format!(
            r#"<Model Name="{name}" PrimitiveType="{kind}" Length="{}" Width="{}" Height="{}"/>"#,
            x / 1000.,
            y / 1000.,
            z / 1000.
        ));
    }
    let front = tilt - total;
    out.push_str(&format!(r#"</Models><Geometries><Geometry Name="Base" Model="Base" Position="{}"><Axis Name="Yoke" Position="{}"><Geometry Name="Bridge" Model="Bridge" Position="{}"/>"#,pos(0.),pos(-bh),pos(-bridge/2.)));
    for (side, sign) in [("Left", -1.), ("Right", 1.)] {
        let x = sign * (yw - arm) / 2000.;
        let z = -(yh + bridge) / 2000.;
        let arm_pos = format!("{{1,0,0,{x}}}{{0,1,0,0}}{{0,0,1,{z}}}{{0,0,0,1}}");
        let x = sign * (yw - shaft) / 2000.;
        let z = (bh - tilt) / 1000.;
        let pin_pos = format!("{{0,0,1,{x}}}{{0,1,0,0}}{{-1,0,0,{z}}}{{0,0,0,1}}");
        out.push_str(&format!(r#"<Geometry Name="{side}Arm" Model="Arm" Position="{arm_pos}"/><Geometry Name="{side}Bearing" Model="Bearing" Position="{pin_pos}"/>"#));
    }
    out.push_str(&format!(r#"<Axis Name="Head" Position="{}"><Geometry Name="Housing" Model="Housing" Position="{}"/><Geometry Name="Barrel" Model="Barrel" Position="{}"/><Beam Name="Beam" Model="Lens" Position="{}" BeamRadius="{}" LampType="LED" BeamType="Spot" BeamAngle="16" FieldAngle="22" LuminousFlux="12000"/></Axis></Axis></Geometry></Geometries>"#,
        pos(bh-tilt),pos(front+(hh+barrel+2.)/2.),pos(front+2.+barrel/2.),pos(front+1.),lens/2000.));
    out
}
