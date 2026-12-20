use crate::{
    Id,
    command::{CmdResult, Kind, Registry},
    engine::Ctx,
    mounts,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
pub(super) fn register(r: &mut Registry) {
    r.add("mount.rehang", Kind::Edit, "Move equipment to another compatible host and align its socket", rehang);
    r.add("mount.report", Kind::Query, "List mechanical constraints and unresolved or displaced connections", report);
}
#[derive(Deserialize, JsonSchema)]
struct Rehang {
    id: Id,
    parent: Id,
    /// Distance in local mm along the rail. Omit to project the current location.
    along: Option<f64>,
}
fn rehang(ctx: &mut Ctx, a: Rehang) -> CmdResult {
    super::annotate::ensure_unlocked(ctx.doc(), &[a.id])?;
    let placement = mounts::rehang(ctx.doc_mut(), a.id, a.parent, a.along)?;
    Ok(json!({"id":a.id,"parent":a.parent,"placement":placement}))
}
#[derive(Deserialize, JsonSchema)]
struct Empty {}
fn report(ctx: &mut Ctx, _: Empty) -> CmdResult {
    let doc = ctx.doc();
    let rows: Vec<_> = doc
        .objects
        .values()
        .filter_map(|o| {
            let constraint = mounts::constraint(doc, o.id);
            let warning = mounts::warning(doc, o.id);
            if constraint.is_none() && warning.is_none() {
                return None;
            }
            Some(json!({
                "id":o.id, "parent":o.parent, "constraint":constraint,
                "warning":warning, "position":o.placement.position
            }))
        })
        .collect();
    Ok(json!({"mounts":rows}))
}
