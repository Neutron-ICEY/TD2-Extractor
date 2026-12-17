//! Synthetic v12 motion for tests of the parser and its callers.
pub fn clip() -> Vec<u8> {
    let mut out = b"ANIM".to_vec();
    for x in [
        12u32,
        2.0f32.to_bits(),
        0.5f32.to_bits(),
        2,
        270,
        1,
        0,
        1,
        1,
        1,
        1,
        0,
        0,
        0,
        0,
        5,
    ] {
        out.extend(x.to_le_bytes());
    }
    out.extend(b"TYPE\x04PRNT\xff\xffDTRADROTDSCATRAI\0\0TRAD");
    out.extend([0u8; 8]);
    out.extend([0, 64, 0, 0, 0, 0, 0, 0]);
    out.extend(b"ROTI\0\0ROTD");
    out.extend([0, 0, 0, 0, 0, 0, 0, 64]);
    out.extend([0, 0, 0, 0, 0, 64, 0, 0]);
    out.extend(b"SCAI\xff\xffSCADNAMEroot\0PART\0\0\0\0IKEF\0\0\0\0IKEA\0\0\0\0");
    let path = b"synthetic/turn.anim\0";
    out.extend((path.len() as u32).to_le_bytes());
    out.extend(path);
    out
}

/// A second, independently rooted two-frame node group on the same clock.
pub fn clip_with_part() -> Vec<u8> {
    let mut out = clip();
    let offset = out.windows(4).position(|w| w == b"PART").unwrap();
    let mut group = out[36..offset].to_vec();
    let name = group.len() - 5;
    group[name..name + 4].copy_from_slice(b"prop");
    out[offset + 4..offset + 8].copy_from_slice(&1u32.to_le_bytes());
    let mut payload = 11u32.to_le_bytes().to_vec();
    payload.extend(b"root\0\x01\0\0\0crate\0PTTP");
    payload.extend(group);
    out.splice(offset + 8..offset + 8, payload);
    out
}
