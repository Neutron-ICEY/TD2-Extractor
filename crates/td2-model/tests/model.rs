mod common;

use std::cell::Cell;
use td2_model::{Error, parse, parse_with_cancel};

fn words(bytes: &mut Vec<u8>, values: &[u32]) {
    bytes.extend(values.iter().flat_map(|x| x.to_le_bytes()));
}

fn patch(bytes: &mut [u8], start: usize, value: usize) {
    bytes[start..start + 4].copy_from_slice(&(value as u32).to_le_bytes())
}

fn transform(bytes: &mut Vec<u8>, x: f32) {
    for i in 0..16 {
        let v = match i {
            12 => x,
            0 | 5 | 10 | 15 => 1.,
            _ => 0.,
        };
        bytes.extend(v.to_le_bytes());
    }
}

// Two stored levels. File order is coarse to detailed, but the level table
// runs in the opposite direction. The palette deliberately reverses the bones.
fn two_levels(version: u8, weighted: bool) -> Vec<u8> {
    let mut b = vec![b'M', b'M', b'B', version];
    words(&mut b, &[0, if weighted { 2 } else { 0 }]);
    if weighted {
        b.extend(b"\x04\0root");
        transform(&mut b, 1.);
        b.extend((-1i16).to_le_bytes());
        b.extend(b"\x03\0tip");
        transform(&mut b, 2.);
        b.extend(0i16.to_le_bytes());
    }
    words(&mut b, &[1]);
    b.extend(b"\x03\0box");
    b.extend([0; 48]);
    if matches!(version, 10 | 11) {
        b.push(0);
    }
    b.extend([4, if weighted { 5 } else { 3 }, 0, 11, 0, 0, 0]);
    if weighted {
        b.extend([14, 0, 2, 0, 15, 0, 3, 0]);
    }
    b.extend([14, 0, 4, 128, 19, 0, 7, 128]);
    if weighted {
        b.extend(2u16.to_le_bytes());
        transform(&mut b, -3.);
        b.extend(1u16.to_le_bytes());
        transform(&mut b, -1.);
        b.extend(0u16.to_le_bytes());
    } else {
        b.extend([0, 0]);
    }
    b.extend([2, 16, 17, 17, 241]);
    let stride = if weighted { 16 } else { 8 };
    let block = 3 * stride + 32;
    let mut offsets = Vec::new();
    for base in [block, 0] {
        words(&mut b, &[3]);
        if version == 9 {
            words(&mut b, &[123]);
        }
        if matches!(version, 10 | 11) {
            words(&mut b, &[base / stride]);
        }
        let second = base + 3 * stride;
        words(&mut b, &[3, (second + 24) / 2, base, second, second + 24]);
        offsets.push(b.len());
        words(&mut b, &[0, block]);
        if version >= 11 {
            words(&mut b, &[0]);
        }
    }
    if version >= 12 {
        b.push(1);
    }
    words(&mut b, &[1f32.to_bits(), if weighted { 2 } else { 0 }]);
    b.push(1);
    b.extend(4096f32.to_le_bytes());
    b.extend([stride as u8, 0, 8, 0]);
    words(&mut b, &[0, 6, 6, 2 * block]);
    for level in [1, 0] {
        let start = b.len();
        patch(&mut b, offsets[level], start);
        for [x, y] in [[0, 0], [32767, 0], [0, 32767]] {
            b.extend(
                [x, y, 0i16, if level == 0 { 2 } else { 1 }]
                    .into_iter()
                    .flat_map(i16::to_le_bytes),
            );
            if weighted {
                b.extend([170, 85, 0, 0, 0, 1, 1, 0]);
            }
        }
        for [u, v] in [[-2048, 0], [4096, 0], [0, 8192]] {
            b.extend([128, 128, 255, 255]);
            b.extend([u, v].into_iter().flat_map(i16::to_le_bytes));
        }
        b.extend([0, 0, 1, 0, 2, 0, 0, 0]);
        if level == 1 {
            let base_len = b.len();
            patch(&mut b, 4, base_len);
        }
    }
    b
}

#[test]
fn rigid_v12_uses_palette_and_aligned_streams() {
    let model = parse(&common::triangle()).unwrap();
    let m = &model.meshes[0];
    assert_eq!(m.name, "triangle");
    assert_eq!(m.lod, 0);
    assert_eq!(m.positions, [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]);
    assert_eq!(m.indices, [0, 1, 2]);
    assert_eq!(m.normals, [[0., 0., 1.]; 3]);
    assert_eq!(m.uvs[0], [[0., 0.], [1., 0.], [0., 1.]]);
    assert_eq!(m.weights, [[1., 0., 0., 0., 0., 0., 0., 0.]; 3]);
    assert_eq!(m.joints, [[0; 8]; 3]);
    assert_eq!(model.bones[0].parent, None);
    assert!(m.material.is_none());
}

#[test]
fn version_specific_fields_keep_file_and_buffer_offsets_separate() {
    for version in 9..=12 {
        for weighted in [false, true] {
            let model = parse(&two_levels(version, weighted)).unwrap();
            assert_eq!(model.version, version);
            assert_eq!(model.meshes.len(), 2);
            for (i, m) in model.meshes.iter().enumerate() {
                assert_eq!(m.lod, i as u32);
                assert_eq!(m.positions[1][0], (2 - i) as f32);
                assert_eq!(m.indices, [0, 1, 2]);
                assert_eq!(m.uvs[0], [[-0.5, 0.], [1., 0.], [0., 2.]]);
                assert!(m.normals[0][2] > 0.999);
                if weighted {
                    assert!(std::sync::Arc::ptr_eq(&m.palette, &model.meshes[0].palette));
                    assert_eq!(m.palette[0].0, 1);
                    assert_eq!(model.bones[1].parent, Some(0));
                    assert_eq!(model.bones[1].translation, [2., 0., 0.]);
                    assert_eq!(model.bones[1].inverse_bind[12], -3.);
                    assert_eq!(m.joints, [[1, 0, 0, 0, 0, 0, 0, 0]; 3]);
                    assert_eq!(m.weights[0], [2. / 3., 1. / 3., 0., 0., 0., 0., 0., 0.]);
                } else {
                    assert!(model.bones.is_empty() && m.joints.is_empty() && m.weights.is_empty());
                }
            }
        }
    }
}

#[test]
fn wide_indices_are_decoded_and_bounded() {
    let mut b = common::triangle();
    let start = b.len() - 72;
    let lod = start - 34 - 36;
    patch(&mut b, lod + 8, 16);
    patch(&mut b, start - 16, 1);
    patch(&mut b, lod + 28, 84);
    patch(&mut b, start - 4, 84);
    b.truncate(start + 64);
    words(&mut b, &[0, 1, 2, 0, 0]);
    let size = b.len();
    patch(&mut b, 4, size);
    assert_eq!(parse(&b).unwrap().meshes[0].indices, [0, 1, 2]);
    patch(&mut b, start + 68, 65536);
    assert_eq!(parse(&b).unwrap_err().code(), "model_invalid");
}

#[test]
fn truncated_unknown_overlapping_and_oversized_data_fail() {
    let b = two_levels(12, true);
    for n in 0..b.len() {
        assert!(parse(&b[..n]).is_err(), "prefix {n}");
    }
    let mut x = b.clone();
    x[3] = 13;
    assert!(matches!(parse(&x), Err(Error::Version(13))));
    let mut x = b.clone();
    patch(&mut x, 8, 4097);
    assert_eq!(parse(&x).unwrap_err().code(), "model_limit");
    let mut x = b.clone();
    x[82..84].copy_from_slice(&0i16.to_le_bytes());
    assert_eq!(parse(&x).unwrap_err().code(), "model_invalid");
    let mut x = b.clone();
    x[18..22].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(parse(&x).unwrap_err().code(), "model_invalid");
    let mut x = b.clone();
    let header = x.len() - 160;
    let table = header - 34 - 72;
    patch(&mut x, table + 24, header);
    assert_eq!(parse(&x).unwrap_err().code(), "model_invalid");
    let mut x = b.clone();
    patch(&mut x, table + 16, 0);
    assert_eq!(parse(&x).unwrap_err().code(), "model_invalid");
    for (offset, invalid) in [(8, 171), (12, 2), (13, 0), (72, 3)] {
        let mut x = b.clone();
        x[header + offset] = invalid;
        assert_eq!(parse(&x).unwrap_err().code(), "model_invalid");
    }
    let mut x = common::triangle();
    x[149] = 250;
    assert_eq!(parse(&x).unwrap_err().code(), "model_unsupported");
}

#[test]
fn cancellation_during_decode_returns_no_partial_model() {
    let b = two_levels(11, true);
    let count = Cell::new(0);
    let cancelled = || {
        count.set(count.get() + 1);
        count.get() >= 6
    };
    assert!(matches!(
        parse_with_cancel(&b, &cancelled),
        Err(Error::Cancelled)
    ));
}

#[test]
fn different_mesh_bind_matrices_remain_distinct() {
    let source = common::triangle();
    let header = source.len() - 72;
    let lod = header - 70;
    let record = &source[88..header];
    let mut data = source[..header].to_vec();
    data.extend(record);
    let start = data.len();
    data.extend(&source[header..]);
    data.extend(&source[header..]);
    patch(&mut data, 4, start + 144);
    patch(&mut data, 84, 2);
    patch(&mut data, lod + 24, start);
    patch(&mut data, lod + record.len() + 24, start + 72);
    let shift = lod + record.len() - 5 - 66 + 48;
    let translation = 0.00001f32;
    data[shift..shift + 4].copy_from_slice(&translation.to_le_bytes());
    let model = parse(&data).unwrap();
    assert_eq!(model.meshes.len(), 2);
    assert_eq!(model.bones[0].inverse_bind[12], 0.);
    assert_eq!(model.meshes[0].palette[0].1[12], 0.);
    assert_eq!(model.meshes[1].palette[0].1[12], translation);
    data[shift..shift + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(matches!(parse(&data), Err(Error::Invalid(_))));
}

#[test]
fn preserves_uninterpreted_color_bytes_in_channel_order() {
    let source = common::triangle();
    let old_start = source.len() - 72;
    let mut data = source[..157].to_vec();
    data[147] = 7;
    data.extend([14, 0, 8, 128, 14, 0, 8, 129, 14, 0, 8, 130]);
    data.extend(&source[157..old_start]);
    let start = data.len();
    let lod = start - 70;
    patch(&mut data, 4, start + 108);
    patch(&mut data, lod + 8, 50);
    patch(&mut data, lod + 20, 100);
    patch(&mut data, lod + 24, start);
    patch(&mut data, lod + 28, 108);
    data[start - 18] = 20;
    patch(&mut data, start - 4, 108);
    data.extend(&source[old_start..old_start + 40]);
    for (i, attrs) in source[old_start + 40..old_start + 64]
        .as_chunks::<8>()
        .0
        .iter()
        .enumerate()
    {
        data.extend([0, 1, 2, 3, 127, 128, 0, 255, 9, 8, 7, i as u8]);
        data.extend(attrs);
    }
    data.extend(&source[old_start + 64..]);
    let model = parse(&data).unwrap();
    let m = &model.meshes[0];
    assert_eq!(m.colors.len(), 3);
    assert_eq!(m.colors[0], [[0, 1, 2, 3]; 3]);
    assert_eq!(m.colors[1], [[127, 128, 0, 255]; 3]);
    assert_eq!(m.colors[2][2], [9, 8, 7, 2]);
    assert_eq!(m.normals, [[0., 0., 1.]; 3]);
}

#[test]
fn zero_normal_omits_only_its_level_without_changing_topology() {
    let mut b = two_levels(12, false);
    let declaration = b.windows(4).position(|x| x == [14, 0, 4, 128]).unwrap();
    b[declaration] = 61;
    let coarse = b.len() - 112;
    for base in [coarse, coarse + 56] {
        for offset in [24, 32, 40] {
            b[base + offset..base + offset + 3].copy_from_slice(&[0, 0, 127]);
        }
    }
    let reference = parse(&b).unwrap();
    b[coarse + 32..coarse + 35].fill(0);
    let actual = parse(&b).unwrap();
    assert_eq!(actual.meshes[0], reference.meshes[0]);
    let mut expected = reference.meshes[1].clone();
    expected.normals.clear();
    assert_eq!(actual.meshes[1], expected);
}

#[test]
fn damaged_records_never_panic_or_return_out_of_range_indices() {
    for mut bytes in [
        two_levels(12, true),
        two_levels(10, false),
        common::triangle(),
    ] {
        for pos in 0..bytes.len() {
            let original = bytes[pos];
            for replacement in [0, 1, 127, 255] {
                bytes[pos] = replacement;
                if let Ok(model) = parse(&bytes) {
                    for mesh in model.meshes {
                        assert!(
                            mesh.indices
                                .iter()
                                .all(|&i| (i as usize) < mesh.positions.len())
                        );
                        assert!(
                            mesh.joints
                                .iter()
                                .flatten()
                                .all(|&j| (j as usize) < model.bones.len())
                        );
                        assert!(
                            mesh.normals.is_empty() || mesh.normals.len() == mesh.positions.len()
                        );
                    }
                }
            }
            bytes[pos] = original;
        }
    }
}
