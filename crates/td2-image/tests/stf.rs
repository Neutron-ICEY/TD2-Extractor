//! Synthetic STF v2 descriptors independent of the implementation.

use td2_image::{Container, OutputFormat, Surface, decode, encode, probe};

fn stf(width: u32, height: u32, dimension: u64, depth: u64, mips: u64, code: u8) -> Vec<u8> {
    let descriptor = u64::from(code)
        | (dimension << 8)
        | (u64::from(width) << 10)
        | (u64::from(height) << 25)
        | (depth << 40)
        | (mips << 56);
    let mut bytes = vec![0; 76];
    bytes[0..4].copy_from_slice(b"STF\x02");
    bytes[4..12].copy_from_slice(&descriptor.to_le_bytes());
    bytes
}

#[test]
fn block_compressed_mips_are_reordered_without_reencoding() {
    let mut input = stf(128, 64, 1, 1, 6, 0x1c);
    let mut largest_first = Vec::new();
    for (i, n) in [4096, 1024, 256, 64, 16, 8].into_iter().enumerate() {
        let mut block = [0; 8];
        block[1] = 0xf8;
        block[2] = i as u8;
        largest_first.push(block.repeat(n / 8));
    }
    for mip in largest_first.iter().skip(1).rev() {
        input.extend(mip);
    }
    input.extend([0xab; 8]); // The largest level starts at a 16-byte body offset.
    input.extend(&largest_first[0]);
    let info = probe(&input).unwrap();
    assert_eq!(info.container, Container::Stf2);
    assert!(info.is_srgb);
    let out = encode(&input, OutputFormat::Dds, Surface::default()).unwrap();
    assert_eq!(&out[..4], b"DDS ");
    assert_eq!(&out[84..88], b"DX10");
    assert_eq!(&out[128..132], &72u32.to_le_bytes());
    assert_eq!(out[148..], largest_first.concat());
    for mip in 0..6 {
        let at = Surface {
            mip,
            ..Default::default()
        };
        let pixels = decode(&input, at).unwrap();
        assert_eq!(pixels, decode(&out, at).unwrap());
        assert_eq!(
            pixels.pixels,
            [255, 0, 0, 255].repeat((128 >> mip) * (64 >> mip))
        );
    }
}

#[test]
fn volume_depth_and_extended_mips() {
    let mut input = stf(2, 2, 2, 2, 1, 0x04);
    input[11] |= 0x10; // one more mip in the first descriptor
    input[12..16].copy_from_slice(&(1u32 << 23).to_le_bytes());
    input.extend([1, 2, 3, 4]);
    input.extend([5, 6, 7, 8].repeat(4));
    input.extend([9, 10, 11, 12].repeat(4));
    let info = probe(&input).unwrap();
    assert_eq!(
        (info.width, info.height, info.depth, info.mip_levels),
        (2, 2, 2, 2)
    );
    let small = Surface {
        mip: 1,
        ..Default::default()
    };
    let back = Surface {
        depth: 1,
        ..Default::default()
    };
    assert_eq!(decode(&input, small).unwrap().pixels, [3, 2, 1, 4]);
    assert_eq!(
        decode(&input, back).unwrap().pixels,
        [11, 10, 9, 12].repeat(4)
    );
    let out = encode(&input, OutputFormat::Dds, Surface::default()).unwrap();
    assert_eq!(decode(&out, back).unwrap(), decode(&input, back).unwrap());
    assert_eq!(decode(&out, small).unwrap(), decode(&input, small).unwrap());
}

#[test]
fn unsupported_or_invalid_payloads_are_rejected() {
    for (data, code) in [
        (b"STF\x02".to_vec(), "image_truncated"),
        (stf(4, 4, 1, 1, 1, 0xff), "image_unsupported"),
        (stf(4, 4, 1, 1, 1, 0x4c), "image_truncated"),
        (stf(4, 4, 1, 1, 0, 0x4c), "image_invalid"),
        (stf(4, 4, 1, 6, 1, 0x4c), "image_unsupported"),
        (stf(4, 4, 3, 1, 1, 0x4c), "image_unsupported"),
    ] {
        assert_eq!(probe(&data).unwrap_err().code(), code);
    }
    let mut extra = stf(1, 1, 1, 1, 1, 0x0e);
    extra.extend([0; 5]);
    assert_eq!(probe(&extra).unwrap_err().code(), "image_invalid");
}

#[test]
fn integer_data_can_be_exported_without_guessing_a_display_range() {
    let mut data = stf(1, 1, 1, 1, 1, 0x0f);
    data.extend([5, 12, 9, 44]);
    assert!(!probe(&data).unwrap().can_decode);
    let out = encode(&data, OutputFormat::Dds, Surface::default()).unwrap();
    assert_eq!(out[148..], [5, 12, 9, 44]);
    assert_eq!(
        decode(&data, Surface::default()).unwrap_err().code(),
        "image_unsupported"
    );
}
