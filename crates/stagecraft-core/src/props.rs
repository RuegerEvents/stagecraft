//! Parametric library models. Bounds store editable dimensions, so standard model
//! picking, clipboard and document serialization work without embedded mesh files.
use crate::{Document, Id, Object, ObjectKind, model::P3};
pub struct Preset {
    pub key: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    /// Width, depth and height in mm.
    pub size: P3,
}
macro_rules! catalog {
 ($($cat:literal => [$($key:literal,$name:literal,$size:expr;)*])*) => {
 pub const CATALOG:&[Preset]=&[$($(Preset{key:$key,name:$name,category:$cat,size:$size},)*)*];
 };
}
catalog! {
"Audio"=>[
"top8","8″ Top",[260.,265.,430.];
"top10","10″ Top",[310.,310.,510.];
"top12","12″ Top",[365.,355.,610.];
"top15","15″ Top",[440.,410.,720.];
"sub","18″ Subwoofer",[550.,700.,650.];
"monitor","Stage monitor",[540.,415.,330.];
]
"Stands"=>[
"tripod","Speaker tripod",[1100.,1100.,1800.];
"tbar","Lighting stand with T-bar",[1500.,1200.,2600.];
"crank","Crank stand",[1700.,1700.,3500.];
"pole","Distance pole",[35.,35.,1100.];
]
"Furniture"=>[
"chair","Chair",[470.,510.,860.];
"table","Table",[1800.,750.,740.];
"lectern","Lectern",[650.,500.,1150.];
]
"Equipment"=>[
"flight_case","Flight case",[1200.,600.,760.];
]
"Decor"=>[
"plant_s","Potted plant S",[460.,460.,650.];
"plant_m","Potted plant M",[780.,780.,1450.];
"plant_l","Potted plant L",[1100.,1100.,2100.];
]
}
/// Attribute with the `#rrggbb` colour of a prop's fabric cover.
pub const COVER: &str = "prop.cover";

impl Preset {
    /// Takes a fabric cover: a stretch cover over a chair, a cloth over a table.
    pub fn coverable(&self) -> bool {
        matches!(self.key, "chair" | "table")
    }
}

/// The colour of the fabric cover a prop wears.
pub fn cover(o: &Object) -> Option<[u8; 3]> {
    spec(o).filter(|(p, _)| p.coverable())?;
    crate::model::parse_color(o.attrs.get(COVER)?)
}

pub fn spec(o: &Object) -> Option<(&'static Preset, P3)> {
    let ObjectKind::Model { parts, bounds: [a, b] } = &o.kind else { return None };
    if !parts.is_empty() {
        return None;
    }
    let key = o.attrs.get("prop.preset")?;
    Some((CATALOG.iter().find(|p| p.key == key)?, std::array::from_fn(|i| b[i] - a[i])))
}
pub fn mount_point(doc: &Document, parent: Id) -> Option<P3> {
    let o = doc.objects.get(&parent)?;
    let h = match o.kind {
        ObjectKind::Platform { height, .. } | ObjectKind::Support { height, .. } => height,
        _ => spec(o)?.1[2],
    };
    Some([0., 0., h])
}

fn socket_key(kind: &ObjectKind) -> Option<String> {
    let ObjectKind::Model { parts, .. } = kind else { return None };
    if parts.is_empty() {
        return None;
    }
    serde_json::to_string(parts).ok()
}

pub(crate) fn remember_socket(doc: &mut Document, id: Id, position: P3) {
    if let Some(key) = doc.objects.get(&id).and_then(|o| socket_key(&o.kind)) {
        doc.model_sockets.insert(key, position);
    }
}

pub(crate) fn saved_socket(doc: &Document, kind: &ObjectKind) -> Option<P3> {
    doc.model_sockets.get(&socket_key(kind)?).copied()
}
