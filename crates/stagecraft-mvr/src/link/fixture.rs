//! Private duplex StageCraft ↔ FixtureCraft messages. Only Open and Draft
//! carry a binary payload. No shared temporary paths or network listener.
use super::{read_json, write_json};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const MAGIC: &[u8; 8] = b"GDTF\0\0\0\x01";
pub const MAX_BYTES: usize = 256 << 20;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Viewer {
    Offline,
    Updating,
    Loaded,
    Missing,
    Failed,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Message {
    Open { key: String, mode: String, uses: usize },
    Focus { mode: String },
    Draft { seq: u64, revision: u64 },
    Original { seq: u64, revision: u64, reason: Option<String> },
    Apply { seq: u64 },
    Preview { seq: u64, viewer: Viewer },
    Feedback { seq: u64, uses: usize, applied: bool, error: Option<String> },
    Tool { request: u64, name: String, args: serde_json::Value },
    Result { request: u64, value: serde_json::Value },
    Detach,
}
impl Message {
    fn payload(&self) -> bool {
        matches!(self, Self::Open { .. } | Self::Draft { .. })
    }
    pub fn write(&self, mut out: impl Write, data: &[u8]) -> io::Result<()> {
        if data.len() > MAX_BYTES || self.payload() == data.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid fixture payload length"));
        }
        write_json(&mut out, MAGIC, self)?;
        if self.payload() {
            out.write_all(&(data.len() as u32).to_be_bytes())?;
            out.write_all(data)?;
        }
        out.flush()
    }
    pub fn read(mut input: impl Read) -> io::Result<Option<(Self, Vec<u8>)>> {
        let Some(msg) = read_json::<Self>(&mut input, MAGIC)? else { return Ok(None) };
        let mut bytes = Vec::new();
        if msg.payload() {
            let mut size = [0; 4];
            input.read_exact(&mut size)?;
            let len = u32::from_be_bytes(size) as usize;
            if !(1..=MAX_BYTES).contains(&len) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid GDTF size"));
            }
            bytes.resize(len, 0);
            input.read_exact(&mut bytes)?;
        }
        Ok(Some((msg, bytes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framed_binary_and_control() {
        let mut out = vec![];
        let msg = Message::Draft { seq: 5, revision: 7 };
        assert!(msg.write(&mut out, &[]).is_err());
        msg.write(&mut out, b"PK\n\x00").unwrap();
        assert!(Message::read(&out[..out.len() - 1]).is_err());
        Message::Apply { seq: 5 }.write(&mut out, &[]).unwrap();
        let mut r = out.as_slice();
        let (header, data) = Message::read(&mut r).unwrap().unwrap();
        assert!(matches!(header, Message::Draft { seq: 5, revision: 7 }));
        assert_eq!(data, b"PK\n\x00");
        assert!(matches!(Message::read(&mut r).unwrap(), Some((Message::Apply { seq: 5 }, _))));
        assert!(Message::read(r).unwrap().is_none());
    }
}
