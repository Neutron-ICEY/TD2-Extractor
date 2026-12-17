mod common;

use common::{clip, clip_with_part};
use std::cell::Cell;
use td2_animation::{Error, Track, parse, parse_with_cancel};

fn pos(x: &[u8], tag: &[u8; 4]) -> usize {
    x.windows(4).rposition(|w| w == tag).unwrap() + 4
}

#[test]
fn uniform_legacy_clock_and_local_keys() {
    for version in [10, 12] {
        let mut b = clip();
        b[4] = version;
        let a = parse(&b).unwrap();
        assert_eq!(a.name, "turn");
        assert_eq!(a.frame_count, 2);
        assert_eq!([a.time(0), a.time(1)], [0., 0.5]);
        assert_eq!(a.tracks.len(), 1);
        let t = &a.tracks[0];
        assert_eq!(t.name, "root");
        assert_eq!(t.parent, None);
        assert_eq!(t.translations, [[0., 0., 0.], [0.5, 0., 0.]]);
        assert_eq!(t.rotations, [[0., 0., 0., 1.], [0., 0., 1., 0.]]);
        assert!(t.scales.is_empty());
    }
}

#[test]
fn shared_exponent_vectors_and_largest_component_quaternions() {
    for version in [13, 14, 15, 17] {
        let mut b = clip();
        b[4] = version;
        b[28] = 2;
        let at = pos(&b, b"TRAD");
        b[at..at + 8].copy_from_slice(&[0xfe, 0xff, 0, 4, 3, 0, 0x31, 0x12]);
        let at = pos(&b, b"ROTD");
        let packed = [0xbfffu16, 0xbfff, 0x3fff, 0xbfff, 0x3fff, 0x3fff];
        b.splice(at..at + 16, packed.into_iter().flat_map(u16::to_le_bytes));
        if version >= 14 {
            let end = pos(&b, b"IKEA") + 4;
            b.splice(end..end, b"EVCH\0\0\0\0".iter().copied());
        }
        if version >= 15 {
            b.extend(0u32.to_le_bytes());
        }
        let a = parse(&b).unwrap();
        let t = &a.tracks[0];
        assert_eq!(t.translations[0], [-31., 16386., 51.].map(|v| v / 262144.));
        assert_eq!(t.rotations, [[0., 0., 0., 1.], [0., 1., 0., 0.]]);
        b[at + 5] |= 0x80;
        assert!(matches!(parse(&b), Err(Error::Unsupported(_))));
    }
}

#[test]
fn constant_and_animated_scale_use_the_same_vector_packing() {
    for fixed in [false, true] {
        let mut b = clip();
        b[if fixed { 60 } else { 48 }] = 1;
        let i = pos(&b, b"SCAI");
        b[i..i + 2].copy_from_slice(&(if fixed { 0x8000u16 } else { 0 }).to_le_bytes());
        let offset = pos(&b, if fixed { b"DSCA" } else { b"SCAD" });
        let scale = [0, 0x40, 0, 0x20, 0, 0x60, 1, 0];
        let mut bytes = scale.to_vec();
        if !fixed {
            bytes.extend(scale);
        }
        b.splice(offset..offset, bytes);
        let a = parse(&b).unwrap();
        let expected = vec![[1., 0.5, 1.5]; if fixed { 1 } else { 2 }];
        assert_eq!(a.tracks[0].scales, expected);
    }
}

#[test]
fn v7_static_layout_is_restricted_to_the_confirmed_case() {
    let mut b = b"ANIM".to_vec();
    for v in [7u32, 1f32.to_bits(), 0, 1, 291, 1, 0, 0, 0, 5] {
        b.extend(v.to_le_bytes());
    }
    b.extend(b"TYPE\x04PRNT\xff\xffTRFO");
    for v in [0f32, 3., 2., 1., 1., 0., 0., 0., 1., 1., 1., 1.] {
        b.extend(v.to_le_bytes());
    }
    b.extend(b"TRAI\xff\xffTRADROTI\xff\xffROTDSCAI\xff\xffSCAD");
    let tail = clip();
    b.extend(&tail[pos(&tail, b"NAME") - 4..]);
    let a = parse(&b).unwrap();
    assert_eq!(a.time(0), 0.);
    assert_eq!(a.tracks[0].translations, [[1., 2., 3.]]);
    assert_eq!(a.tracks[0].rotations, [[0., 0., 0., 1.]]);
    let q = pos(&b, b"TRFO") + 16;
    b[q..q + 4].fill(0);
    assert!(matches!(parse(&b), Err(Error::Unsupported(_))));
}

#[test]
fn independent_parts_have_separate_names_and_local_parent_indices() {
    let mut b = clip_with_part();
    let a = parse(&b).unwrap();
    assert_eq!((a.parts, a.part_tracks.len(), a.tracks.len()), (1, 1, 1));
    assert_eq!(a.bind([("root", None)]).unwrap(), [0]);
    let part = &a.part_tracks[0];
    assert_eq!(part.attachment.as_deref(), Some("root"));
    assert_eq!(part.labels, ["crate"]);
    assert_eq!(part.tracks[0].name, "prop");
    assert_eq!(part.tracks[0].parent, None);
    assert_eq!(part.tracks[0].translations.len(), 2);
    let i = pos(&b, b"PART");
    b[i + 4] = 9;
    assert!(parse(&b).is_err());
}

#[test]
fn binding_uses_exact_names_and_direct_parentage() {
    let mut a = parse(&clip()).unwrap();
    a.tracks.push(Track {
        name: "leaf".into(),
        parent: Some(0),
        ..Track::default()
    });
    assert_eq!(
        a.bind([("unused", None), ("root", None), ("leaf", Some(1))])
            .unwrap(),
        [1, 2]
    );
    for invalid in [
        [("root", None), ("Leaf", Some(0))],
        [("root", None), ("root", Some(0))],
        [("root", None), ("leaf", None)],
        [("root", Some(1)), ("leaf", Some(0))],
    ] {
        assert_eq!(a.bind(invalid).unwrap_err().code(), "animation_mismatch");
    }
}

#[test]
fn direct_frame_times_do_not_drift_or_grow_fake_motion() {
    let old = clip();
    let mut b = old[..40].to_vec();
    b[8..12].copy_from_slice(&30f32.to_le_bytes());
    b[12..16].copy_from_slice(&(3700f32 / 30.).to_le_bytes());
    b[16..20].copy_from_slice(&3701u32.to_le_bytes());
    for x in [0u32, 0, 0, 1, 1, 0, 5] {
        b.extend(x.to_le_bytes());
    }
    b.extend(b"TYPE\x04PRNT\xff\xffDTRA");
    b.extend([0; 8]);
    b.extend(b"DROT\0\0\0\0\0\0\0\x40DSCATRAI\0\x80TRADROTI\0\x80ROTD");
    b.extend(&old[pos(&old, b"SCAI") - 4..]);
    let a = parse(&b).unwrap();
    assert_eq!(a.tracks[0].rotations.len(), 1);
    assert_eq!(a.tracks[0].translations.len(), 1);
    for frame in 0..3701 {
        assert_eq!(a.time(frame), frame as f32 / 30.);
    }
    assert_eq!(a.time(3700), a.duration);
}

#[test]
fn orientation_sign_continuity() {
    let mut b = clip();
    let i = pos(&b, b"ROTD");
    b[i + 8..i + 16].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0xc0]);
    let t = &parse(&b).unwrap().tracks[0];
    assert_eq!(t.rotations[0], t.rotations[1]);
}

#[test]
fn invalid_headers_names_hierarchies_and_counts_fail_closed() {
    let src = clip();
    for i in 0..src.len() {
        assert!(parse(&src[..i]).is_err());
    }
    for offset in [
        0,
        4,
        24,
        36,
        40,
        44,
        64,
        pos(&src, b"TRAI"),
        pos(&src, b"NAME"),
        pos(&src, b"IKEA") + 4,
    ] {
        let mut bad = src.clone();
        bad[offset..offset + 4].fill(0xff);
        assert!(parse(&bad).is_err(), "accepted corruption at {offset}");
    }
    let mut b = src.clone();
    b[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(parse(&b).is_err());
    let mut b = src.clone();
    b[12..16].copy_from_slice(&0.25f32.to_le_bytes());
    assert!(parse(&b).is_err());
    let mut b = src.clone();
    let at = pos(&b, b"PRNT");
    b[at..at + 2].fill(0);
    assert!(parse(&b).is_err());
    let mut b = src;
    b[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse(&b).unwrap_err(), Error::Limit);
}

#[test]
fn cancellation_before_and_during_decode() {
    let calls = Cell::new(0);
    assert_eq!(
        parse_with_cancel(&[], &|| true).unwrap_err(),
        Error::Cancelled
    );
    let result = parse_with_cancel(&clip(), &|| {
        calls.set(calls.get() + 1);
        calls.get() > 2
    });
    assert_eq!(result.unwrap_err(), Error::Cancelled);
}

#[test]
fn float_channels_cover_constant_and_moving_layouts() {
    for fixed in [true, false] {
        let old = clip();
        let mut b = old[..36].to_vec();
        b[4] = if fixed { 13 } else { 14 };
        b[24] = 0;
        let slots = if fixed {
            [0u32, 0, 0, 1, 1, 0]
        } else {
            [1u32, 1, 0, 0, 0, 0]
        };
        b.extend(1u32.to_le_bytes());
        b.extend(slots.into_iter().flat_map(u32::to_le_bytes));
        b.extend(5u32.to_le_bytes());
        b.extend(b"TYPE\x04PRNT\xff\xffDTRA");
        let t = [-0.5f32, 2., 0.25];
        let q = [0f32, 0., 1., 0.];
        if fixed {
            b.extend(t.into_iter().flat_map(f32::to_le_bytes));
        }
        b.extend(b"DROT");
        if fixed {
            b.extend(q.into_iter().flat_map(f32::to_le_bytes));
        }
        b.extend(b"DSCATRAI");
        let index = if fixed { 0x8000u16 } else { 0 };
        b.extend(index.to_le_bytes());
        b.extend(b"TRAD");
        if !fixed {
            b.extend(t.into_iter().chain(t).flat_map(f32::to_le_bytes));
        }
        b.extend(b"ROTI");
        b.extend(index.to_le_bytes());
        b.extend(b"ROTD");
        if !fixed {
            b.extend(q.into_iter().chain(q).flat_map(f32::to_le_bytes));
        }
        b.extend(&old[pos(&old, b"SCAI") - 4..]);
        if !fixed {
            let end = pos(&b, b"IKEA") + 4;
            b.splice(end..end, b"EVCH\0\0\0\0".iter().copied());
        }
        let a = parse(&b).unwrap();
        let n = if fixed { 1 } else { 2 };
        assert_eq!(a.tracks[0].translations, vec![t; n]);
        assert_eq!(a.tracks[0].rotations, vec![q; n]);
        let start = if fixed {
            pos(&b, b"DTRA")
        } else {
            pos(&b, b"TRAD")
        };
        b[start..start + 4].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert!(parse(&b).is_err());
    }
}

#[test]
fn v15_marker_groups_are_unnamed_and_frame_bounded() {
    let mut b = clip();
    b[4] = 15;
    b[28] = 2;
    let rot = pos(&b, b"ROTD");
    let packed = [0xbfffu16, 0xbfff, 0x3fff];
    b.splice(
        rot..rot + 16,
        packed.into_iter().chain(packed).flat_map(u16::to_le_bytes),
    );
    let end = pos(&b, b"IKEA") + 4;
    b.splice(end..end, b"EVCH\0\0\0\0".iter().copied());
    b.extend(2u32.to_le_bytes());
    for _ in 0..2 {
        b.extend(1u32.to_le_bytes());
        b.extend([0; 8]);
        b.extend(0u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
    }
    let a = parse(&b).unwrap();
    assert_eq!(a.markers, 2);
    let n = b.len();
    b[n - 2] = 2;
    assert!(parse(&b).is_err());
}
