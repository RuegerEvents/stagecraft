//! `.stagecraft` files: a ZIP with `document.json` and the embedded assets under
//! `assets/<sha256>.<ext>` (GDTF fixture types; images later).
//!
//! Format 1 files have no assets and load as they are.
//!
//! A save also writes a preview for Finder and Quick Look when a [`PreviewMaker`] is
//! installed (the sheet crate installs one): `preview.pdf` (plan, 3D) and `thumbnail.png`,
//! both stored uncompressed so the Quick Look extension reads them without inflating.
//! Loading ignores them.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use zip::write::SimpleFileOptions;

use crate::asset::{Bytes, hash_hex};
use crate::command::CmdError;
use crate::model::{Document, FORMAT_VERSION};

const DOCUMENT_ENTRY: &str = "document.json";

/// Zip entry of the Quick Look preview: a PDF, page 1 the plan, page 2 the 3D view.
pub const PREVIEW_ENTRY: &str = "preview.pdf";
/// Zip entry of the Finder thumbnail: a PNG of the 3D view.
pub const THUMBNAIL_ENTRY: &str = "thumbnail.png";

/// What Finder and Quick Look show of a saved document.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub pdf: Vec<u8>,
    /// PNG; `None` without a GPU (Quick Look then draws the PDF's first page).
    pub thumbnail: Option<Vec<u8>>,
}

/// Makes the [`Preview`] of a document on save. Core cannot draw, so the sheet crate
/// (plan only) and the GUI or command line (with a GPU for the 3D page) install one.
pub trait PreviewMaker: Send + Sync {
    fn make(&self, doc: &Document) -> Option<Preview>;
}

static PREVIEW_MAKER: std::sync::RwLock<Option<std::sync::Arc<dyn PreviewMaker>>> = std::sync::RwLock::new(None);

/// Install the preview maker; replaces an earlier one.
pub fn install_preview_maker(m: std::sync::Arc<dyn PreviewMaker>) {
    *PREVIEW_MAKER.write().unwrap_or_else(|e| e.into_inner()) = Some(m);
}

/// Install `m` unless a maker is installed already.
pub fn install_preview_maker_if_none(m: std::sync::Arc<dyn PreviewMaker>) {
    let mut g = PREVIEW_MAKER.write().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some(m);
    }
}

/// The preview of `doc` from the installed maker, if any.
pub fn make_preview(doc: &Document) -> Option<Preview> {
    let m = PREVIEW_MAKER.read().unwrap_or_else(|e| e.into_inner()).clone()?;
    m.make(doc)
}

/// Save with the preview of the installed [`PreviewMaker`] (none if there is none).
pub fn save(doc: &Document, path: &Path) -> Result<(), CmdError> {
    save_with(doc, path, make_preview(doc).as_ref())
}

/// Save with the given preview, or none (autosaves skip it).
pub fn save_with(doc: &Document, path: &Path, preview: Option<&Preview>) -> Result<(), CmdError> {
    let mut doc_out = doc.clone();
    doc_out.format = FORMAT_VERSION;
    let json = serde_json::to_vec_pretty(&doc_out).map_err(|e| CmdError::io(e.to_string()))?;

    // GDTFs are ZIPs already; compressing them again gains nothing.
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    write_atomic_with(path, |file| {
        let zerr = std::io::Error::other;
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(DOCUMENT_ENTRY, SimpleFileOptions::default()).map_err(zerr)?;
        zip.write_all(&json)?;
        for a in doc.assets.values() {
            zip.start_file(a.zip_path(), stored).map_err(zerr)?;
            zip.write_all(a.data.as_slice())?;
        }
        if let Some(p) = preview {
            zip.start_file(PREVIEW_ENTRY, stored).map_err(zerr)?;
            zip.write_all(&p.pdf)?;
            if let Some(png) = &p.thumbnail {
                zip.start_file(THUMBNAIL_ENTRY, stored).map_err(zerr)?;
                zip.write_all(png)?;
            }
        }
        zip.finish().map_err(zerr)?;
        Ok(())
    })
}

/// Write `bytes` to `path` so that a crash, a full disk or a failed write never leaves half a
/// file: the old file stays until the new one is complete and flushed (craft-atomic: staged
/// beside the target, synced, renamed). Saves and exports go through here.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CmdError> {
    write_atomic_with(path, |f| f.write_all(bytes))
}

/// [`write_atomic`] with the content streamed into the staging file.
pub fn write_atomic_with(path: &Path, write: impl FnOnce(&mut File) -> std::io::Result<()>) -> Result<(), CmdError> {
    #[cfg(not(target_arch = "wasm32"))]
    let out = craft_atomic::atomic_write_with(path, write);
    // No files in the browser; keep the signature so callers need no cfg.
    #[cfg(target_arch = "wasm32")]
    let out = File::create(path).and_then(|mut f| write(&mut f));
    out.map_err(|e| CmdError::io(format!("{}: {e}", path.display())))
}

/// What a `.stagecraft` may hold. Every entry is read through craft-zip within these numbers,
/// whatever its headers declare.
const ZIP_LIMITS: craft_zip::Limits = craft_zip::Limits { max_entries: 100_000, max_total_bytes: 16 << 30 };
/// Largest `document.json`.
const MAX_DOCUMENT: u64 = 1 << 30;
/// Largest embedded asset.
const MAX_ASSET: u64 = 2 << 30;

pub fn load(path: &Path) -> Result<Document, CmdError> {
    let io = |e: std::io::Error| CmdError::io(format!("{}: {e}", path.display()));
    let zerr = |e: craft_zip::Error| CmdError::io(format!("{}: {e}", path.display()));
    let bytes = std::fs::read(path).map_err(io)?;
    let mut zip = craft_zip::Archive::open(&bytes, ZIP_LIMITS).map_err(zerr)?;
    if zip.has_duplicate_names() {
        return Err(CmdError::io(format!("{}: two entries share a name; refusing to guess", path.display())));
    }
    let buf = zip
        .read(DOCUMENT_ENTRY, MAX_DOCUMENT)
        .map_err(zerr)?
        .ok_or_else(|| CmdError::io(format!("{}: no {DOCUMENT_ENTRY} in the file", path.display())))?;
    let mut doc: Document =
        serde_json::from_slice(&buf).map_err(|e| CmdError::io(format!("{}: {e}", path.display())))?;
    drop(buf);
    if doc.format > FORMAT_VERSION {
        return Err(CmdError::io(format!(
            "{} was written by a newer StageCraft (format {}, this one reads up to {})",
            path.display(),
            doc.format,
            FORMAT_VERSION
        )));
    }
    let keys: Vec<String> = doc.assets.keys().cloned().collect();
    for k in keys {
        let a = doc.assets.get_mut(&k).expect("listed");
        let data = zip.read(&a.zip_path(), MAX_ASSET).map_err(zerr)?.ok_or_else(|| {
            CmdError::io(format!("{}: asset {} ({}) is missing", path.display(), a.file_name, a.hash))
        })?;
        if hash_hex(&data) != a.hash {
            return Err(CmdError::io(format!("{}: asset {} is damaged (hash mismatch)", path.display(), a.file_name)));
        }
        a.size = data.len() as u64;
        a.data = Bytes::new(data);
    }
    doc.format = FORMAT_VERSION;
    Ok(doc)
}
