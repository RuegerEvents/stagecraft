//! Private, versioned scene frames for the StageCraft → BeamCraft child process.
//! Lengths are big endian. Scene payloads are ordinary MVR archives.
pub mod fixture;

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const SCENE_MAGIC: &[u8; 8] = b"SCN\0\0\0\0\x01";
const ACK_MAGIC: &[u8; 8] = b"ACK\0\0\0\0\x01";
const MAX_JSON: usize = 1024 * 1024;
const MAX_SCENE: usize = 512 * 1024 * 1024;

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub target: [f64; 3],
    pub distance: f64,
    pub yaw: f64,
    pub pitch: f64,
    pub fov: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Header {
    pub revision: u64,
    pub title: String,
    pub key: String,
    pub hidden: Vec<uuid::Uuid>,
    pub camera: Option<Camera>,
    pub focus: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ack {
    pub revision: u64,
    pub error: Option<String>,
    pub fixtures: usize,
    pub models: usize,
    pub warnings: usize,
    /// Number of successfully resolved units per embedded GDTF hash.
    #[serde(default)]
    pub profiles: std::collections::BTreeMap<String, usize>,
}

fn write_json(out: &mut impl Write, magic: &[u8; 8], value: &impl Serialize) -> io::Result<()> {
    let json = serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if json.len() > MAX_JSON {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "JSON frame exceeds 1 MiB"));
    }
    out.write_all(magic)?;
    out.write_all(&(json.len() as u32).to_be_bytes())?;
    out.write_all(&json)
}

fn read_json<T: for<'de> Deserialize<'de>>(input: &mut impl Read, magic: &[u8; 8]) -> io::Result<Option<T>> {
    let mut got_magic = [0; 8];
    let mut count = 0;
    while count < got_magic.len() {
        match input.read(&mut got_magic[count..])? {
            0 if count == 0 => return Ok(None),
            0 => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated frame magic")),
            n => count += n,
        }
    }
    if &got_magic != magic {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid frame magic/version"));
    }
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_JSON {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "JSON frame exceeds 1 MiB"));
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_scene(mut out: impl Write, header: &Header, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_SCENE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "scene exceeds 512 MiB"));
    }
    write_json(&mut out, SCENE_MAGIC, header)?;
    out.write_all(&(bytes.len() as u64).to_be_bytes())?;
    out.write_all(bytes)?;
    out.flush()
}

pub fn read_scene(mut input: impl Read) -> io::Result<Option<(Header, Vec<u8>)>> {
    let Some(header) = read_json(&mut input, SCENE_MAGIC)? else { return Ok(None) };
    let mut len = [0; 8];
    input.read_exact(&mut len)?;
    let len = u64::from_be_bytes(len);
    if len > MAX_SCENE as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "scene exceeds 512 MiB"));
    }
    let mut bytes = vec![0; len as usize];
    input.read_exact(&mut bytes)?;
    Ok(Some((header, bytes)))
}

pub fn write_ack(mut out: impl Write, ack: &Ack) -> io::Result<()> {
    write_json(&mut out, ACK_MAGIC, ack)?;
    out.flush()
}

pub fn read_ack(mut input: impl Read) -> io::Result<Ack> {
    read_json(&mut input, ACK_MAGIC)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "missing acknowledgement"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_round_trip_and_eof() {
        let header = Header {
            revision: 3,
            title: "demo".into(),
            key: "test".into(),
            hidden: vec![],
            camera: None,
            focus: true,
            warnings: vec![],
        };
        let mut frame = Vec::new();
        write_scene(&mut frame, &header, b"mvr").unwrap();
        let (actual, bytes) = read_scene(frame.as_slice()).unwrap().unwrap();
        assert_eq!(actual.revision, header.revision);
        assert_eq!(bytes, b"mvr");
        assert!(read_scene(&b""[..]).unwrap().is_none());
    }

    #[test]
    fn ack_round_trip() {
        let ack = Ack { revision: 1, error: None, fixtures: 2, models: 4, warnings: 0, profiles: Default::default() };
        let mut frame = Vec::new();
        write_ack(&mut frame, &ack).unwrap();
        assert_eq!(read_ack(frame.as_slice()).unwrap().fixtures, 2);
    }

    #[test]
    fn rejects_truncated_frames_and_bad_magic() {
        assert_eq!(read_ack(&b"ACK"[..]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(read_scene(&b"badmagic"[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
