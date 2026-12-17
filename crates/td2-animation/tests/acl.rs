use td2_animation::{Error, parse};

fn checksum(blob: &mut [u8]) {
    let hash = blob[8..].iter().fold(2166136261u32, |v, &x| {
        (v ^ u32::from(x)).wrapping_mul(16777619)
    });
    blob[4..8].copy_from_slice(&hash.to_le_bytes());
}

fn wrap(mut h: Vec<u8>, single: bool) -> Vec<u8> {
    h.extend([0u8; 15]);
    let mut payload = Vec::new();
    payload.extend((16 + h.len() as u32).to_le_bytes());
    payload.extend([0; 4]);
    payload.extend(0xac10ac10u32.to_le_bytes());
    payload.extend([5, 0, 0, 0]);
    payload.extend(h);
    checksum(&mut payload);
    let mut b = b"ANIM".to_vec();
    for x in [
        17u32,
        2.0f32.to_bits(),
        if single { 0 } else { 1.5f32.to_bits() },
        if single { 1 } else { 4 },
        512,
        2,
        5,
        2,
    ] {
        b.extend(x.to_le_bytes());
    }
    if single {
        b.extend(1u32.to_le_bytes());
        b.extend(5u32.to_le_bytes());
        b.extend(b"TYPE\x04PRNT\xff\xffTRAI\0\x80ROTI\0\x80SCAI\xff\xff");
    } else {
        b.extend(2u32.to_le_bytes());
        b.extend(10u32.to_le_bytes());
        b.extend(b"TYPE\x04\x04PRNT\xff\xff\0\0TRAI\0\0\0\x80ROTI\0\x80\0\0SCAI\0\x80\xff\xff");
    }
    b.extend((payload.len() as u32).to_le_bytes());
    b.extend(payload);
    b.extend(b"NAMEroot\0");
    if !single {
        b.extend(b"leaf\0");
    }
    b.extend(b"PART\0\0\0\0IKEF\0\0\0\0IKEA\0\0\0\0EVCH\0\0\0\0");
    b.extend(10u32.to_le_bytes());
    b.extend(b"wave.anim\0");
    b.extend(1u32.to_le_bytes());
    b.extend(b"root\0");
    b.extend(1u32.to_le_bytes());
    b.extend([0; 12]);
    b
}

fn segmented() -> Vec<u8> {
    // Two bones, two segments. The varying channels are root translation
    // and child rotation. Each raw quaternion crosses byte boundaries.
    let mut h = vec![2, 0, 2, 0, 4, 3, 3, 7, 7, 1, 1, 0];
    h.extend(4u32.to_le_bytes());
    h.extend(2.0f32.to_le_bytes());
    for x in [32u16, 44, 76, 80, 84, 108] {
        h.extend(x.to_le_bytes());
    }
    for x in [0u32, 2, u32::MAX, 105, 156, 158, 172, 0, 199, 202, u32::MAX] {
        h.extend(x.to_le_bytes());
    }
    h.extend(0x84000000u32.to_le_bytes());
    h.extend(0xac000000u32.to_le_bytes());
    for x in [
        1f32, 2., 3., 0., 1., 0., 1., 2., 3., 10., 8., 2., 0., 0., 0., 0., 0., 0.5,
    ] {
        h.extend(x.to_le_bytes());
    }
    assert_eq!(h.len(), 156);
    h.extend([1, 18, 0, 0, 51, 255, 255, 102, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(h.len(), 172);
    let mut stream = String::new();
    for (xyz, z) in [("000111000", 0f32), ("111000111", 0.75)] {
        stream.push_str(xyz);
        for value in [0f32, 0., z] {
            stream.push_str(&format!("{:032b}", value.to_bits()));
        }
    }
    stream.push_str("000000");
    for i in (0..stream.len()).step_by(8) {
        h.push(u8::from_str_radix(&stream[i..i + 8], 2).unwrap());
    }
    assert_eq!(h.len(), 199);
    h.extend([0, 0, 0]); // Per-segment constant tracks, no pose bits.
    for value in [0x1234u16, 0, 65535, 0, 0, 65535] {
        h.extend(value.to_le_bytes());
    }
    h.extend([0; 2]);
    wrap(h, false)
}

#[test]
fn raw_and_reduced_samples_share_a_frame_and_preserve_ranges() {
    let a = parse(&segmented()).unwrap();
    assert_eq!((a.version, a.frame_count, a.markers), (17, 4, 1));
    let root = &a.tracks[0];
    let child = &a.tracks[1];
    assert_eq!(root.parent, None);
    assert_eq!(child.parent, Some(0));
    assert_eq!(root.rotations, [[0., 0., 0., 1.]]);
    assert_eq!(root.scales, [[1., 2., 3.]]);
    assert_eq!(child.translations, [[0., 1., 0.]]);
    assert!(child.scales.is_empty());
    assert_eq!(root.translations[0], [1., 10., 3.4]);
    assert_eq!(root.translations[1], [11., 2., 4.2]);
    assert!((root.translations[2][0] - (1. + 10. * 4660. / 65535.)).abs() < 1e-6);
    assert_eq!(root.translations[2][1..], [2., 5.]);
    assert_eq!(root.translations[2], root.translations[3]);
    assert_eq!(child.rotations[0], [0., 0., 0., 1.]);
    assert!((child.rotations[1][2] - 0.75).abs() < 1e-6);
    assert!((child.rotations[1][3] - (1. - 0.75f32.powi(2)).sqrt()).abs() < 1e-6);
    assert!((child.rotations[2][2] - 0.5).abs() < 1e-6);
    assert_eq!(child.rotations[2], child.rotations[3]);
}

#[test]
fn static_clip_does_not_require_an_animated_payload() {
    let mut h = vec![1, 0, 1, 0, 4, 3, 3, 7, 0, 0, 1, 0];
    h.extend(1u32.to_le_bytes());
    h.extend(2.0f32.to_le_bytes());
    for x in [65535u16, 32, 48, 52, 56, 68] {
        h.extend(x.to_le_bytes());
    }
    for x in [0u32, u32::MAX, u32::MAX, u32::MAX, 0x80000000, 0xc0000000] {
        h.extend(x.to_le_bytes());
    }
    for x in [0f32, 8., 1.] {
        h.extend(x.to_le_bytes());
    }
    let a = parse(&wrap(h, true)).unwrap();
    assert_eq!(a.time(0), 0.);
    assert_eq!(a.tracks[0].translations, [[0., 8., 1.]]);
    assert_eq!(a.tracks[0].rotations, [[0., 0., 0., 1.]]);
    assert!(a.tracks[0].scales.is_empty());
}

#[test]
fn bad_hash_bad_offsets_and_untrusted_segment_metadata_are_rejected() {
    let src = segmented();
    for i in 0..src.len() {
        assert!(parse(&src[..i]).is_err());
    }
    let start = src
        .windows(4)
        .position(|w| w == 0xac10ac10u32.to_le_bytes())
        .unwrap()
        - 8;
    let size = u32::from_le_bytes(src[start..start + 4].try_into().unwrap()) as usize;
    let mut b = src.clone();
    b[start + 16 + 156] ^= 1;
    assert_eq!(parse(&b).unwrap_err(), Error::Invalid("ACL hash mismatch"));
    for (pos, value) in [
        (0, 1),
        (2, 0),
        (4, 3),
        (6, 4),
        (12, 5),
        (20, 33),
        (24, 79),
        (28, 80),
        (36, 0),
        (36, 4),
        (44, 104),
        (48, 157),
        (52, 161),
        (56, 169),
        (76 + 3, 0xff),
        (156, 19),
        (156, 0),
        (199, 18),
    ] {
        let mut b = src.clone();
        b[start + 16 + pos] = value;
        checksum(&mut b[start..start + size]);
        assert!(parse(&b).is_err(), "accepted corruption at offset {pos}");
    }
    let mut b = src;
    b[start + 16 + 84..start + 16 + 88].copy_from_slice(&f32::NAN.to_le_bytes());
    checksum(&mut b[start..start + size]);
    assert!(parse(&b).is_err());
}
