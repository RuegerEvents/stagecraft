//! Manual optics travel as StageCraft MVR UserData. The shared GDTF and
//! patch stay identical for fixtures at different positions of the lens.
use crate::{Scene, Uuid, xml::Element};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManualZoom {
    pub beam: f64,
    /// Beam and field angles at the narrow and wide stops, in degrees.
    pub range: [f64; 4],
}

impl ManualZoom {
    pub fn valid_range([min, max, field_min, field_max]: [f64; 4]) -> bool {
        min >= 0.5
            && min < max
            && max <= 150.
            && field_min >= min
            && field_max >= max
            && field_min <= field_max
            && field_max <= 160.
    }
    pub fn new(beam: f64, range: [f64; 4]) -> Option<Self> {
        (Self::valid_range(range) && (range[0]..=range[1]).contains(&beam)).then_some(Self { beam, range })
    }
    pub fn field(self) -> f64 {
        let [lo, hi, a, b] = self.range;
        a + (b - a) * ((self.beam - lo) / (hi - lo))
    }
}

impl Scene {
    /// Pan and tilt set by hand, degrees. MVR itself only knows focus points.
    pub fn set_aims(&mut self, values: &BTreeMap<Uuid, [f64; 2]>) {
        let mut data = Element::new("Data").with_attr("provider", crate::PROVIDER).with_attr("ver", "1");
        for (id, [pan, tilt]) in values {
            data.push(
                Element::new("Aim")
                    .with_attr("uuid", id.to_string())
                    .with_attr("pan", pan.to_string())
                    .with_attr("tilt", tilt.to_string()),
            );
        }
        if !data.children.is_empty() {
            self.user_data.push(data);
        }
    }

    pub fn aims(&self) -> BTreeMap<Uuid, [f64; 2]> {
        self.own_data("Aim")
            .filter_map(|e| {
                let number = |key: &str| e.attr(key)?.parse::<f64>().ok().filter(|v| v.is_finite());
                Some((e.attr("uuid")?.parse().ok()?, [number("pan")?, number("tilt")?]))
            })
            .collect()
    }

    fn own_data<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.user_data
            .iter()
            .filter(|e| e.name == "Data" && e.attr("provider") == Some(crate::PROVIDER))
            .flat_map(|data| data.elements())
            .filter(move |e| e.name == name)
    }

    pub fn set_manual_zooms(&mut self, values: &BTreeMap<Uuid, ManualZoom>) {
        let mut data = Element::new("Data").with_attr("provider", crate::PROVIDER).with_attr("ver", "1");
        for (id, zoom) in values {
            let [lo, hi, a, b] = zoom.range;
            data.push(
                Element::new("ManualZoom")
                    .with_attr("uuid", id.to_string())
                    .with_attr("beam", zoom.beam.to_string())
                    .with_attr("min", lo.to_string())
                    .with_attr("max", hi.to_string())
                    .with_attr("fieldMin", a.to_string())
                    .with_attr("fieldMax", b.to_string()),
            );
        }
        if !data.children.is_empty() {
            self.user_data.push(data);
        }
    }

    pub fn manual_zooms(&self) -> BTreeMap<Uuid, ManualZoom> {
        self.own_data("ManualZoom")
            .filter_map(|e| {
                let number = |key: &str| e.attr(key)?.parse::<f64>().ok();
                let range = [number("min")?, number("max")?, number("fieldMin")?, number("fieldMax")?];
                Some((e.attr("uuid")?.parse().ok()?, ManualZoom::new(number("beam")?, range)?))
            })
            .collect()
    }
}
