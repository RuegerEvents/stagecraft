//! Quantities for the active combination. Inactive alternatives live outside doc.objects.
use crate::{
    ObjectKind,
    command::{CmdResult, Kind, Registry},
    engine::Ctx,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf};

pub(super) fn register(r: &mut Registry) {
    r.add(
        "materials.list",
        Kind::Query,
        "Count equipment by type, product and source in the active design. Optionally write CSV.",
        list,
    );
}
#[derive(Deserialize, JsonSchema)]
struct Args {
    /// Optional CSV destination.
    path: Option<PathBuf>,
    /// Restrict to a source, e.g. rental, venue or owned.
    source: Option<String>,
}
fn cell(value: &str) -> String {
    let guard = if value.trim_start().starts_with(['=', '+', '-', '@']) { "'" } else { "" };
    format!("\"{guard}{}\"", value.replace('"', "\"\""))
}
fn list(ctx: &mut Ctx, a: Args) -> CmdResult {
    let doc = ctx.doc();
    let design =
        doc.variants.groups.iter().map(|(key, g)| format!("{key} = {}", g.active)).collect::<Vec<_>>().join(" / ");
    let mut totals = BTreeMap::new();
    for o in doc.objects.values() {
        let source = o.attrs.get("source").map(String::as_str).unwrap_or("unspecified");
        if a.source.as_deref().is_some_and(|s| s != source) {
            continue;
        }
        if let Some(a) = crate::array::spec(o) {
            *totals.entry(("Audio", a.profile().name.to_owned(), source)).or_insert(0_u64) += a.count() as u64;
            *totals
                .entry(("Audio", format!("{} · {}", a.hardware_name(), a.profile().name), source))
                .or_insert(0_u64) += 1;
            continue;
        }
        let mut category = o.kind.type_name();
        let mut count = 1;
        let label = if let Some((preset, [w, d, h])) = crate::props::spec(o) {
            category = preset.category;
            format!("{} ({w} × {d} × {h} mm)", preset.name)
        } else {
            match &o.kind {
                ObjectKind::Platform { width, depth, height, system, .. } => {
                    format!("{} {width} × {depth} × {height} mm", system.as_deref().unwrap_or("Platform"))
                }
                ObjectKind::Truss { profile, length } => format!("{profile} {length} mm"),
                ObjectKind::Fixture { gdtf: Some(key), .. } => key.clone(),
                ObjectKind::SeatRow { count: n, seat_width, depth } => {
                    count = *n;
                    format!("Seat {seat_width} × {depth} mm")
                }
                ObjectKind::Floor { .. }
                | ObjectKind::Ceiling { .. }
                | ObjectKind::Beam { .. }
                | ObjectKind::Stair { .. }
                | ObjectKind::Railing { .. }
                | ObjectKind::Wall { .. }
                | ObjectKind::Note { .. }
                | ObjectKind::Underlay { .. }
                | ObjectKind::Group { .. }
                | ObjectKind::WingSet { .. }
                | ObjectKind::TrussRun { .. } => continue,
                _ => o.name.clone(),
            }
        };
        *totals.entry((category, label, source)).or_insert(0_u64) += u64::from(count);
    }
    let mut rows = Vec::new();
    let mut csv = String::from("\u{feff}Design,Category,Item,Source,Quantity\r\n");
    for ((category, label, source), quantity) in totals {
        rows.push(json!({"category":category,"item":label,"source":source,"quantity":quantity}));
        if a.path.is_some() {
            csv.push_str(&format!(
                "{},{},{},{},{quantity}\r\n",
                cell(&design),
                cell(category),
                cell(&label),
                cell(source)
            ));
        }
    }
    if let Some(path) = a.path {
        crate::file::write_atomic(&path, csv.as_bytes())?;
    }
    Ok(json!({"design":design,"rows":rows}))
}
