//! GDTF Share commands: search the list, download a revision into the library.
//! The network is the installed [`crate::share::ShareProvider`]'s.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::fixture::import_bytes;
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::share::{ShareHit, ShareProvider, provider};

pub(super) fn register(r: &mut Registry) {
    r.add(
        "gdtf.share_search",
        Kind::Query,
        "Search GDTF Share for fixture types (needs the GDTF Share login); returns revision ids for gdtf.share_add",
        search,
    );
    r.add(
        "gdtf.share_add",
        Kind::Edit,
        "Download a GDTF Share revision and import it into the fixture type library",
        add,
    );
}

fn need() -> Result<std::sync::Arc<dyn ShareProvider>, CmdError> {
    provider().ok_or_else(|| CmdError::invalid("GDTF Share is not available in this build (no network provider)"))
}

#[derive(Deserialize, JsonSchema)]
struct SearchArgs {
    /// Words that must all appear in manufacturer, fixture or mode names, e.g.
    /// `astera quikspot`.
    query: String,
    /// Most hits returned. Default 20.
    #[serde(default = "twenty")]
    max: usize,
    /// Every revision instead of the newest per fixture type. Default false.
    #[serde(default)]
    all_revisions: bool,
    /// Fetch a new list from GDTF Share instead of the cached one (up to a day old).
    /// Default false.
    #[serde(default)]
    refresh: bool,
}

fn twenty() -> usize {
    20
}

fn search(ctx: &mut Ctx, a: SearchArgs) -> CmdResult {
    if a.query.trim().is_empty() {
        return Err(CmdError::invalid_args("`query` must not be empty"));
    }
    let hits = need()?.search(&a.query, !a.all_revisions, a.refresh).map_err(CmdError::io)?;
    let doc = ctx.doc();
    // In the library already: same fixture type GUID, or same maker and name.
    let owned: std::collections::HashSet<String> = doc
        .fixture_types
        .values()
        .filter(|t| !t.placeholder)
        .flat_map(|t| [t.fixture_type_id.to_lowercase(), format!("{}@{}", t.manufacturer, t.name).to_lowercase()])
        .collect();
    let have = |h: &ShareHit| {
        (!h.uuid.is_empty() && owned.contains(&h.uuid.to_lowercase()))
            || owned.contains(&format!("{}@{}", h.manufacturer, h.fixture).to_lowercase())
    };
    let total = hits.len();
    let list: Vec<_> = hits
        .iter()
        .take(a.max.max(1))
        .map(|h| {
            let mut v = serde_json::to_value(h).expect("serialises");
            v["in_library"] = json!(have(h));
            v
        })
        .collect();
    Ok(json!({ "hits": list, "total": total }))
}

#[derive(Deserialize, JsonSchema)]
struct AddArgs {
    /// Revision id from `gdtf.share_search`.
    rid: u64,
    /// Library key. Default `Manufacturer@Name` from the file. Give a placeholder's
    /// key (`gdtf.create`) to replace it: its fixtures keep FID, address and position
    /// and move to the GDTF's first mode unless it has a mode of the same name.
    key: Option<String>,
}

fn add(ctx: &mut Ctx, a: AddArgs) -> CmdResult {
    let (file_name, bytes) = need()?.download(a.rid).map_err(CmdError::io)?;
    let mut out = import_bytes(ctx, &file_name, bytes, a.key.as_deref())?;
    out["rid"] = json!(a.rid);
    Ok(out)
}
