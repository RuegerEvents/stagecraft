//! An editable GDTF keeps the original ZIP and a bounded history of XML revisions.
//! BeamCraft's per-instance sessions never allocate a history.
pub(crate) mod measurements;
pub(crate) mod panel;
mod picking;
mod transform;
pub(crate) mod xml;
use crate::{DEMO, Session, validation};
use fixture_runtime::Runtime;
use serde_json::{Value, json};
use stagecraft_gdtf::{Gdtf, placeholder};
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

#[derive(Clone)]
struct Version {
    xml: Arc<str>,
    mode: String,
    frame: Vec<Vec<u8>>,
    id: u64,
}

#[derive(Clone)]
pub(crate) struct History {
    source: Arc<[u8]>,
    original: Arc<Gdtf>,
    undo: Vec<Version>,
    redo: Vec<Version>,
    id: u64,
    saved: Option<u64>,
}

impl History {
    pub fn new(source: &[u8], original: Arc<Gdtf>) -> Self {
        Self { source: source.into(), original, undo: vec![], redo: vec![], id: 0, saved: Some(0) }
    }
    fn push(&mut self, version: Version) {
        self.undo.push(version);
        self.redo.clear();
        while self.undo.len() > 1
            && (self.undo.len() > 64 || self.undo.iter().map(|x| x.xml.len()).sum::<usize>() > 64 << 20)
        {
            self.undo.remove(0);
        }
    }
}

fn description(g: &Gdtf) -> Result<&str, String> {
    std::str::from_utf8(g.archive.get("description.xml").ok_or("Only root-level description.xml can be edited")?)
        .map_err(|_| "Only UTF-8 profiles can be edited without loss.".into())
}

fn repack(source: &[u8], file: &Gdtf) -> Result<Vec<u8>, String> {
    let mut input = ZipArchive::new(Cursor::new(source)).map_err(|e| e.to_string())?;
    if input.has_duplicate_names() {
        return Err("Duplicate entries prevent lossless export".into());
    }
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    output.set_raw_comment(input.comment().into()).map_err(|e| e.to_string())?;
    let mut found = false;
    for i in 0..input.len() {
        let entry = input.by_index_raw(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        if entry.enclosed_name().is_none() {
            return Err(format!("Unsafe entry path {name}"));
        }
        if name.trim_start_matches("./").eq_ignore_ascii_case("description.xml") {
            if found {
                return Err("Ambiguous description.xml".into());
            }
            found = true;
            output
                .start_file(
                    name.as_ref(),
                    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
                )
                .map_err(|e| e.to_string())?;
            output.write_all(description(file)?.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            output.raw_copy_file(entry).map_err(|e| e.to_string())?;
        }
    }
    if !found {
        return Err("No root description.xml".into());
    }
    let bytes = output.finish().map_err(|e| e.to_string())?.into_inner();
    let check = Gdtf::from_bytes(&bytes).map_err(|e| e.to_string())?;
    if check.archive.paths().ne(file.archive.paths())
        || file.archive.paths().any(|k| file.archive.get(k) != check.archive.get(k))
    {
        return Err("The round trip changed an archive resource. Nothing was written.".into());
    }
    Ok(bytes)
}

impl Session {
    pub fn dirty(&self) -> bool {
        self.history.as_ref().is_some_and(|h| h.saved != Some(h.id))
    }
    pub fn can_undo(&self) -> bool {
        self.history.as_ref().is_some_and(|h| !h.undo.is_empty())
    }
    pub fn can_redo(&self) -> bool {
        self.history.as_ref().is_some_and(|h| !h.redo.is_empty())
    }
    pub(crate) fn tree(&self) -> Result<Vec<xml::Row>, String> {
        xml::rows(description(&self.file)?)
    }
    pub fn errors(&self) -> Vec<String> {
        let mut errors = validation::errors(&self.file, self.history.as_ref().map(|h| h.original.as_ref()));
        if let Some(history) = &self.history {
            errors.extend(history.original.warnings.iter().filter(|w| w.context == "archive").map(ToString::to_string));
        }
        if let Err(e) = description(&self.file).and_then(xml::parse) {
            errors.push(e);
        }
        errors
    }

    fn snapshot(&self) -> Result<Version, String> {
        let history = self.history.as_ref().ok_or("No editable source")?;
        Ok(Version {
            xml: description(&self.file)?.into(),
            mode: self.mode.clone(),
            frame: self.frame.clone(),
            id: history.id,
        })
    }

    fn apply_xml(&mut self, xml: &str, mode: &str, frame: &[Vec<u8>], id: u64) -> Result<(), String> {
        xml::parse(xml)?;
        let file = Gdtf::from_archive(self.file.archive.with_description(xml.as_bytes().to_vec()), vec![])
            .map_err(|e| e.to_string())?;
        let mode = file
            .fixture
            .mode(mode)
            .or_else(|| file.fixture.modes.first())
            .ok_or("A fixture needs at least one mode")?
            .name
            .clone();
        let runtime = Runtime::new(&file, &mode)?;
        let mut levels = runtime.defaults();
        for (dst, src) in levels.iter_mut().zip(frame) {
            let count = src.len().min(dst.len());
            dst[..count].copy_from_slice(&src[..count]);
        }
        self.history.as_mut().ok_or("No editable source")?.id = id;
        self.file = Arc::new(file);
        self.runtime = Arc::new(runtime);
        self.frame = levels;
        self.mode = mode;
        self.revision += 1;
        Ok(())
    }

    pub(crate) fn edit(&mut self, op: xml::Edit) -> Result<usize, String> {
        if op.revision.is_some_and(|r| r != self.revision) {
            return Err("The fixture changed. Refresh the tree before applying this edit.".into());
        }
        let before = self.snapshot()?;
        let (updated, selected) = xml::change(&before.xml, &op)?;
        if updated != before.xml.as_ref() {
            let mut mode = before.mode.clone();
            if op.action == xml::Action::Set
                && let Some(name) = op.attributes.get("Name")
            {
                let doc = xml::parse(&before.xml)?;
                if let Some(n) = doc.descendants().filter(roxmltree::Node::is_element).nth(op.node)
                    && n.has_tag_name("DMXMode")
                    && n.attribute("Name") == Some(&mode)
                {
                    mode = name.clone();
                }
            }
            self.apply_xml(&updated, &mode, &before.frame, self.revision + 1)?;
            self.history.as_mut().unwrap().push(before);
        }
        Ok(selected)
    }

    pub(crate) fn restore(&mut self, redo: bool) -> Result<(), String> {
        let current = self.snapshot()?;
        let h = self.history.as_ref().unwrap();
        let v = if redo { h.redo.last() } else { h.undo.last() }.ok_or("No more history")?.clone();
        self.apply_xml(&v.xml, &v.mode, &v.frame, v.id)?;
        let h = self.history.as_mut().unwrap();
        if redo {
            h.redo.pop();
            h.undo.push(current);
        } else {
            h.undo.pop();
            h.redo.push(current);
        }
        Ok(())
    }

    pub(crate) fn new_profile(&mut self, template: &str) -> Result<(), String> {
        let id = uuid::Uuid::new_v4().to_string();
        let dimmer;
        let bytes: &[u8] = match template {
            "moving_head" | "measured_head" => DEMO,
            "spectrum" => include_bytes!("../../../../testdata/gdtf/BeamCraft@Spectrum.gdtf"),
            "dimmer" => {
                dimmer = placeholder::write(&placeholder::Placeholder {
                    manufacturer: "Custom".into(),
                    name: "Dimmer".into(),
                    long_name: "Dimmer".into(),
                    description: String::new(),
                    fixture_type_id: id.clone(),
                    size_m: [0.2, 0.2, 0.3],
                    power_w: None,
                    weight_kg: None,
                    beam_angle: 25.,
                    modes: vec![("Standard".into(), 1)],
                });
                &dimmer
            }
            _ => return Err("Unknown template".into()),
        };
        let mut next = Self::load(bytes)?;
        if template == "measured_head" {
            let xml = measurements::head::initial(description(&next.file)?)?;
            let initial = next.snapshot()?;
            next.apply_xml(&xml, &initial.mode, &initial.frame, 1)?;
        }
        let node = next.tree()?.into_iter().find(|r| r.tag == "FixtureType").ok_or("No fixture")?.id;
        next.edit(xml::Edit {
            node,
            attributes: [
                ("Name", "New fixture"),
                ("Manufacturer", "Custom"),
                ("ShortName", "New"),
                ("LongName", "New fixture"),
                ("FixtureTypeID", &id),
                ("Description", ""),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
            ..Default::default()
        })?;
        if let Some(revision) = next.tree()?.iter().find(|r| r.tag == "Revision") {
            next.edit(xml::Edit {
                node: revision.id,
                attributes: [("Text".into(), "Created from a FixtureCraft template".into())].into(),
                ..Default::default()
            })?;
        }
        let history = next.history.as_mut().unwrap();
        history.undo.clear();
        history.id = 0;
        history.saved = None;
        history.original = next.file.clone();
        next.revision = self.revision + 1;
        next.preview = self.preview;
        *self = next;
        Ok(())
    }

    pub(crate) fn original(&self) -> Result<Self, String> {
        let file = self.history.as_ref().ok_or("No source")?.original.clone();
        let mode =
            file.fixture.mode(&self.mode).ok_or("No mode with this name exists in the original profile.")?.name.clone();
        let mut original = Self::for_mode(file, &mode)?;
        original.preview = self.preview;
        original.revision = self.revision.wrapping_add(1 << 63);
        for (dst, src) in original.frame.iter_mut().zip(&self.frame) {
            let n = dst.len().min(src.len());
            dst[..n].copy_from_slice(&src[..n]);
        }
        Ok(original)
    }

    pub(crate) fn project_changed(&self) -> bool {
        self.history.as_ref().is_some_and(|h| description(&self.file) != description(&h.original))
    }

    pub(crate) fn project_applied(&mut self) {
        if let Some(h) = &mut self.history {
            h.original = self.file.clone();
            h.saved = Some(h.id);
        }
    }

    /// Take a cheap snapshot for a worker. Share models, images and the
    /// source archive without retaining any undo/redo entries.
    pub(crate) fn project_snapshot(&self) -> impl FnOnce() -> Result<Vec<u8>, String> + Send + use<> {
        let file = self.file.clone();
        let source = self.history.as_ref().map(|h| h.source.clone());
        move || repack(&source.ok_or("No editable source")?, &file)
    }

    pub fn export(&mut self, path: &Path, overwrite: bool) -> Result<(), String> {
        self.ensure_no_review()?;
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gdtf")) {
            return Err("Choose a .gdtf filename".into());
        }
        if let Some(error) = self.errors().first() {
            return Err(format!("Fix before export: {error}"));
        }
        let history = self.history.as_mut().ok_or("No editable source")?;
        let data = repack(&history.source, &self.file)?;
        if overwrite { craft_atomic::atomic_write(path, &data) } else { craft_atomic::write_new(path, &data) }
            .map_err(|e| e.to_string())?;
        history.saved = Some(history.id);
        Ok(())
    }

    pub(crate) fn edit_command(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let mut selected = None;
        match name {
            n if n.starts_with("fixture_model_") => return self.model_command(name, args),
            "fixture_new" | "fixture_open" => {
                if self.dirty() && args["discard"] != true {
                    return Err("Export your changes first or explicitly discard them.".into());
                }
                if name == "fixture_new" {
                    self.new_profile(args["template"].as_str().ok_or("Missing template")?)?;
                } else {
                    self.open(Path::new(args["path"].as_str().ok_or("Missing path")?))?;
                }
            }
            "fixture_tree" => {
                let tag = args["tag"].as_str();
                let rows: Vec<_> = self.tree()?.into_iter().filter(|r| tag.is_none_or(|t| t == r.tag)).collect();
                return Ok(json!({"revision":self.revision,"nodes":rows}));
            }
            "fixture_transform" => {
                let op: transform::Transform = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                self.transform(op)?;
                selected = Some(op.node);
            }
            "fixture_edit" => {
                selected = Some(self.edit(serde_json::from_value(args.clone()).map_err(|e| e.to_string())?)?)
            }
            "fixture_undo" | "fixture_redo" => self.restore(name == "fixture_redo")?,
            "fixture_validate" => (),
            "fixture_export" => {
                self.export(Path::new(args["path"].as_str().ok_or("Missing path")?), args["overwrite"] == true)?
            }
            _ => return Err(format!("Unknown command {name}")),
        }
        let errors = self.errors();
        Ok(
            json!({"revision":self.revision,"dirty":self.dirty(),"node":selected,"valid":errors.is_empty(),"errors":errors,
            "warnings":self.runtime.warnings,"mode":self.mode,"name":self.file.fixture.name,"manufacturer":self.file.fixture.manufacturer,
            "footprint":self.frame.iter().map(Vec::len).collect::<Vec<_>>()}),
        )
    }
}
