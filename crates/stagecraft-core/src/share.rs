//! GDTF Share for commands (`gdtf.share_search`, `gdtf.share_add`).
//!
//! Core has no sockets, so the network lives in a [`ShareProvider`] that a native
//! build installs at start (the app's `main` does, through
//! `stagecraft_ui::library::install_share_provider`). Without one the commands fail
//! with a clear message, e.g. in wasm. Tests install a mock.

use std::sync::{Arc, RwLock};

use serde::Serialize;

/// One revision on GDTF Share, as the commands report it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ShareHit {
    /// Revision id: what `gdtf.share_add` takes.
    pub rid: u64,
    pub manufacturer: String,
    pub fixture: String,
    pub revision: String,
    /// Fixture type GUID (several revisions share it).
    pub uuid: String,
    /// Unix seconds.
    pub last_modified: i64,
    pub creator: String,
    pub uploader: String,
    /// GDTF version of the file.
    pub version: String,
    pub rating: f32,
    pub filesize: u64,
    pub modes: Vec<ShareHitMode>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ShareHitMode {
    pub name: String,
    /// DMX footprint.
    pub footprint: u32,
}

/// Where GDTF Share data comes from. Calls block (network); errors are messages for
/// the user and never contain credentials.
pub trait ShareProvider: Send + Sync {
    /// Revisions matching every word of `query`, best first. `latest_only` keeps the
    /// newest revision per fixture type. `refresh` fetches a new list instead of the
    /// cached one.
    fn search(&self, query: &str, latest_only: bool, refresh: bool) -> Result<Vec<ShareHit>, String>;
    /// The `.gdtf` of revision `rid`: a file name for the asset and the bytes.
    fn download(&self, rid: u64) -> Result<(String, Vec<u8>), String>;
}

static PROVIDER: RwLock<Option<Arc<dyn ShareProvider>>> = RwLock::new(None);

/// Install the GDTF Share provider (replaces an earlier one; tests swap mocks).
pub fn install(p: Arc<dyn ShareProvider>) {
    *PROVIDER.write().unwrap_or_else(|e| e.into_inner()) = Some(p);
}

/// The installed provider, if any.
pub fn provider() -> Option<Arc<dyn ShareProvider>> {
    PROVIDER.read().unwrap_or_else(|e| e.into_inner()).clone()
}
