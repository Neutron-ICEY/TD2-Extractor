//! A self-contained synthetic v12 model. No archive or game data is required.

/// One right triangle in the XY plane with UV0, +Z normals and one rigid joint.
pub fn triangle() -> Vec<u8> {
    let mut data = b"MMB\x0c".to_vec();
    data.extend([0; 4]); // Base chunk length, filled in below.
    data.extend(1u32.to_le_bytes());
    data.extend(b"\x04\0root");
    let identity = (0..16).flat_map(|i| if i % 5 == 0 { 1f32 } else { 0f32 }.to_le_bytes());
    data.extend(identity.clone());
    data.extend((-1i16).to_le_bytes());

    data.extend(1u32.to_le_bytes());
    data.extend(b"\x08\0triangle");
    data.extend(
        [
            0.,
            0.,
            0.,
            1.,
            1.,
            0.,
            std::f32::consts::SQRT_2,
            0.5,
            0.5,
            0.,
            0.707,
            0.5,
        ]
        .map(f32::to_le_bytes)
        .into_iter()
        .flatten(),
    );
    data.extend([0, 4, 0]);
    data.extend([11, 0, 0, 0, 15, 0, 3, 0, 61, 0, 4, 128, 19, 0, 7, 128]);
    data.extend(1u16.to_le_bytes());
    data.extend(identity);
    data.extend(0u16.to_le_bytes());

    data.extend([1, 0, 0, 0, 240]);
    let lod = data.len();
    data.extend(
        [3u32, 3, 32, 0, 40, 64, 0, 72, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    data.push(1);
    data.extend(1f32.to_le_bytes());
    data.extend(1u32.to_le_bytes());
    data.push(1);
    data.extend(32767f32.to_le_bytes());
    data.extend([12, 0, 8, 0, 0, 0, 0, 0]);
    data.extend([3u32, 3, 72].into_iter().flat_map(u32::to_le_bytes));

    let offset = data.len() as u32;
    data[lod + 24..lod + 28].copy_from_slice(&offset.to_le_bytes());
    for [x, y] in [[0, 0], [32767, 0], [0, 32767]] {
        data.extend([x, y, 0i16, 1, 0, 0].into_iter().flat_map(i16::to_le_bytes));
    }
    data.extend([0; 4]); // Align to the secondary stride.
    for [u, v] in [[0, 0], [32767, 0], [0, 32767]] {
        data.extend([0, 0, 127, 255]);
        data.extend([u, v].into_iter().flat_map(i16::to_le_bytes));
    }
    data.extend([0, 0, 1, 0, 2, 0]);
    data.extend([0; 2]);
    let total = data.len() as u32;
    data[4..8].copy_from_slice(&total.to_le_bytes());
    data
}
