//! Small wire packet builders for input tests.

/// Build an ArtDmx packet with the given raw 15-bit port address.
pub fn artnet(wire: u16, seq: u8, levels: &[u8]) -> Vec<u8> {
    let levels = &levels[..levels.len().min(512)];
    let mut packet = Vec::with_capacity(18 + levels.len());
    packet.extend_from_slice(b"Art-Net\0");
    packet.extend_from_slice(&0x5000u16.to_le_bytes());
    packet.extend_from_slice(&14u16.to_be_bytes());
    packet.push(seq);
    packet.push(0);
    packet.push(wire as u8);
    packet.push(((wire >> 8) & 0x7f) as u8);
    packet.extend_from_slice(&(levels.len() as u16).to_be_bytes());
    packet.extend_from_slice(levels);
    packet
}

/// Build an E1.31 data packet. `cid` is repeated across all 16 CID bytes.
pub fn sacn(wire: u16, cid: u8, seq: u8, priority: u8, options: u8, levels: &[u8]) -> Vec<u8> {
    let levels = &levels[..levels.len().min(512)];
    let total_len = 126 + levels.len();
    let mut packet = Vec::with_capacity(total_len);
    packet.extend_from_slice(&0x0010u16.to_be_bytes());
    packet.extend_from_slice(&0u16.to_be_bytes());
    packet.extend_from_slice(b"ASC-E1.17\0\0\0");
    packet.extend_from_slice(&(0x7000u16 | ((total_len - 16) as u16)).to_be_bytes());
    packet.extend_from_slice(&4u32.to_be_bytes());
    packet.extend_from_slice(&[cid; 16]);
    packet.extend_from_slice(&(0x7000u16 | ((total_len - 38) as u16)).to_be_bytes());
    packet.extend_from_slice(&2u32.to_be_bytes());
    let mut name = [0u8; 64];
    name[..5].copy_from_slice(b"Bench");
    packet.extend_from_slice(&name);
    packet.push(priority);
    packet.extend_from_slice(&0u16.to_be_bytes());
    packet.push(seq);
    packet.push(options);
    packet.extend_from_slice(&wire.to_be_bytes());
    packet.extend_from_slice(&(0x7000u16 | ((total_len - 115) as u16)).to_be_bytes());
    packet.push(2);
    packet.push(0xa1);
    packet.extend_from_slice(&0u16.to_be_bytes());
    packet.extend_from_slice(&1u16.to_be_bytes());
    packet.extend_from_slice(&((levels.len() + 1) as u16).to_be_bytes());
    packet.push(0);
    packet.extend_from_slice(levels);
    packet
}
