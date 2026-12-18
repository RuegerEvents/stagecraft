//! Passive ArtDmx and E1.31 level data. Check every declared length before
//! exposing a frame. A truncated packet must never look like a blackout.
use super::Protocol;

#[derive(Debug)]
pub(super) struct Packet<'a> {
    pub wire: u16,
    pub cid: Option<[u8; 16]>,
    pub name: &'a [u8],
    pub priority: u8,
    pub preview: bool,
    pub terminated: bool,
    pub sequence: u8,
    pub slots: &'a [u8],
}

pub(super) fn parse(protocol: Protocol, data: &[u8]) -> Option<Packet<'_>> {
    let be = |i: usize| u16::from_be_bytes([data[i], data[i + 1]]);
    match protocol {
        Protocol::ArtNet => {
            if data.len() < 18 || &data[..10] != b"Art-Net\0\x00\x50" || be(10) < 14 || data[15] > 127 {
                return None;
            }
            let len = be(16) as usize;
            if !(2..=512).contains(&len) || !len.is_multiple_of(2) || data.len() != 18 + len {
                return None;
            }
            Some(Packet {
                wire: u16::from_le_bytes([data[14], data[15]]),
                cid: None,
                name: &[],
                priority: 0,
                preview: false,
                terminated: false,
                sequence: data[12],
                slots: &data[18..],
            })
        }
        Protocol::Sacn => {
            if !(126..=638).contains(&data.len())
                || &data[..16] != b"\x00\x10\0\0ASC-E1.17\0\0\0"
                || [16, 38, 115].iter().any(|&i| be(i) != 0x7000 | (data.len() - i) as u16)
                || data[18..22] != 4u32.to_be_bytes()
                || data[40..44] != 2u32.to_be_bytes()
                || data[117..123] != [2, 0xa1, 0, 0, 0, 1]
                || be(123) as usize != data.len() - 125
                || data[125] != 0
                || data[108] > 200
                || !(1..=63999).contains(&be(113))
            {
                return None;
            }
            let terminated = data[112] & 0x40 != 0;
            if !terminated && data.len() == 126 {
                return None;
            }
            Some(Packet {
                wire: be(113),
                cid: Some(data[22..38].try_into().ok()?),
                name: data[44..108].split(|b| *b == 0).next().unwrap_or_default(),
                priority: data[108],
                preview: data[112] & 0x80 != 0,
                terminated,
                sequence: data[111],
                slots: &data[126..],
            })
        }
    }
}
