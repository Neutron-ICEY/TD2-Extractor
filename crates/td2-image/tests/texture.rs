//! Independently constructed, in-memory DDS and STF fixtures.

use std::io::Cursor;

use image::ImageFormat;
use td2_image::{Container, OutputFormat, Rgba, Surface, decode, encode, probe};
use tiff::decoder::{Decoder, DecodingResult};
use tiff::tags::Tag;

const FIRST: Surface = Surface {
    layer: 0,
    mip: 0,
    depth: 0,
};

fn put(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn dds(width: u32, height: u32, mips: u32) -> Vec<u8> {
    let mut data = vec![0; 128];
    data[..4].copy_from_slice(b"DDS ");
    for (offset, value) in [
        (4, 124),
        (8, if mips > 0 { 0x21007 } else { 0x1007 }),
        (12, height),
        (16, width),
        (28, mips),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 0xff),
        (96, 0xff00),
        (100, 0xff0000),
        (104, 0xff000000),
        (108, 0x1000),
    ] {
        put(&mut data, offset, value);
    }
    data
}

fn fourcc(width: u32, height: u32, mips: u32, code: [u8; 4]) -> Vec<u8> {
    let mut data = dds(width, height, mips);
    data[80..108].fill(0);
    put(&mut data, 80, 4);
    data[84..88].copy_from_slice(&code);
    data
}

fn dx10(width: u32, height: u32, mips: u32, format: u32) -> Vec<u8> {
    let mut data = fourcc(width, height, mips, *b"DX10");
    data.resize(148, 0);
    put(&mut data, 128, format);
    put(&mut data, 132, 3);
    put(&mut data, 140, 1);
    data
}

#[test]
fn four_formats_keep_orientation_and_alpha() {
    let pixels = [
        200, 4, 10, 255, 3, 41, 10, 0, 0, 255, 0, 128, 0, 0, 255, 255,
    ];
    let mut input = dds(2, 2, 0);
    put(&mut input, 112, 0xfe000000);
    input.extend(pixels);
    let info = probe(&input).unwrap();
    assert_eq!((info.width, info.height, info.mip_levels), (2, 2, 1));
    assert!(!info.is_cube && !info.is_srgb && info.can_decode);
    let preview = decode(&input, FIRST).unwrap();
    assert_eq!(preview.pixels, pixels);
    assert_eq!(encode(&input, OutputFormat::Dds, FIRST).unwrap(), input);
    for (format, readable) in [
        (OutputFormat::Png, ImageFormat::Png),
        (OutputFormat::Tga, ImageFormat::Tga),
    ] {
        let output = encode(&input, format, FIRST).unwrap();
        let image = image::load_from_memory_with_format(&output, readable)
            .unwrap()
            .to_rgba8();
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.as_raw().as_slice(), pixels);
    }
    let tga = encode(&input, OutputFormat::Tga, FIRST).unwrap();
    assert_eq!(tga.len(), 18 + pixels.len());
    assert_eq!(tga[2], 2);
    assert_eq!(tga[12..18], [2, 0, 2, 0, 32, 0x28]);
    assert_eq!(tga[18..26], [10, 4, 200, 255, 10, 41, 3, 0]);
    let mut png = Vec::new();
    preview.write_png(&mut png).unwrap();
    assert_eq!(png, encode(&input, OutputFormat::Png, FIRST).unwrap());
    let output = encode(&input, OutputFormat::Tiff, FIRST).unwrap();
    let mut decoder = Decoder::new(Cursor::new(output)).unwrap();
    assert_eq!(decoder.dimensions().unwrap(), (2, 2));
    assert_eq!(decoder.get_tag_u16_vec(Tag::ExtraSamples).unwrap(), [2]);
    assert!(matches!(decoder.read_image().unwrap(), DecodingResult::U8(p) if p == pixels));

    let mut prefixed = vec![0xab; 32];
    prefixed.extend(&input);
    assert_eq!(probe(&prefixed).unwrap().container, Container::PrefixedDds);
    assert_eq!(encode(&prefixed, OutputFormat::Dds, FIRST).unwrap(), input);
}

#[test]
fn legacy_masks_luminance_and_padded_rows() {
    let mut bgra = dds(1, 1, 0);
    put(&mut bgra, 92, 0xff0000);
    put(&mut bgra, 100, 0xff);
    bgra.extend([1, 2, 3, 4]);
    assert_eq!(decode(&bgra, FIRST).unwrap().pixels, [3, 2, 1, 4]);

    let mut gray = dds(2, 1, 0);
    gray[92..108].fill(0);
    for (offset, value) in [(80, 0x20001), (88, 16), (92, 255), (104, 0xff00)] {
        put(&mut gray, offset, value);
    }
    gray.extend([5, 170, 99, 0]);
    assert_eq!(probe(&gray).unwrap().format, "L8A8");
    assert_eq!(
        decode(&gray, FIRST).unwrap().pixels,
        [5, 5, 5, 170, 99, 99, 99, 0]
    );

    let mut bgr = dds(1, 2, 0);
    for (offset, value) in [
        (8, 0x100f),
        (20, 4),
        (80, 0x40),
        (88, 24),
        (92, 0xff0000),
        (100, 255),
        (104, 0),
    ] {
        put(&mut bgr, offset, value);
    }
    bgr.extend([1, 2, 3, 99, 4, 5, 6, 99]);
    assert_eq!(
        decode(&bgr, FIRST).unwrap().pixels,
        [3, 2, 1, 255, 6, 5, 4, 255]
    );
    bgr.pop();
    assert_eq!(probe(&bgr).unwrap_err().code(), "image_truncated");
}

#[test]
fn rgba16_and_hdr_use_high_precision_when_available() {
    let mut input = dx10(1, 1, 1, 11);
    let rgba = [500u16, 320, 49241, 0xffff];
    for value in rgba {
        input.extend(value.to_le_bytes());
    }
    let png = encode(&input, OutputFormat::Png, FIRST).unwrap();
    assert_eq!(
        image::load_from_memory(&png)
            .unwrap()
            .as_rgba16()
            .unwrap()
            .as_raw()
            .as_slice(),
        rgba
    );
    let tiff = encode(&input, OutputFormat::Tiff, FIRST).unwrap();
    let mut decoder = Decoder::new(Cursor::new(tiff)).unwrap();
    assert!(matches!(decoder.read_image().unwrap(),DecodingResult::U16(p) if p==rgba));

    let mut hdr = fourcc(1, 1, 0, 116u32.to_le_bytes());
    let rgba = [3.5f32, -1.0, 0.25, 1.0];
    for value in rgba {
        hdr.extend(value.to_le_bytes());
    }
    let tiff = encode(&hdr, OutputFormat::Tiff, FIRST).unwrap();
    let mut decoder = Decoder::new(Cursor::new(tiff)).unwrap();
    assert!(matches!(decoder.read_image().unwrap(),DecodingResult::F32(p) if p==rgba));
    assert_eq!(decode(&hdr, FIRST).unwrap().pixels, [255, 0, 64, 255]);
}

#[test]
fn explicit_premultiplied_alpha_only_affects_raster_outputs() {
    let mut input = dx10(1, 1, 1, 28);
    put(&mut input, 144, 2);
    input.extend([64, 128, 0, 128]);
    assert_eq!(decode(&input, FIRST).unwrap().pixels, [128, 255, 0, 128]);
    assert_eq!(encode(&input, OutputFormat::Dds, FIRST).unwrap(), input);
}

#[test]
fn legacy_dxt_and_dx10_blocks_cover_bc1_through_bc7() {
    let red = [0, 0xf8, 0, 0, 0, 0, 0, 0];
    let mut bc2 = vec![0x55; 8];
    bc2.extend(red);
    let mut bc3 = vec![13, 0, 0, 0, 0, 0, 0, 0];
    bc3.extend(red);
    let mut bc5 = vec![25, 0, 0, 0, 0, 0, 0, 0];
    bc5.extend([250, 0, 0, 0, 0, 0, 0, 0]);
    // Mode 6 with two identical single-subset endpoints and both P bits set.
    let mut bc7 = 1u128 << 6;
    for (i, v) in [127u128, 127, 0, 0, 63, 63, 64, 64].into_iter().enumerate() {
        bc7 |= v << (7 + 7 * i);
    }
    bc7 |= 3 << 63;
    for (code, block, expected) in [
        (71, red.to_vec(), [255, 0, 0, 255]),
        (72, vec![0, 0, 0, 0, 255, 255, 255, 255], [0, 0, 0, 0]),
        (74, bc2, [255, 0, 0, 85]),
        (77, bc3, [255, 0, 0, 13]),
        (80, vec![31, 0, 0, 0, 0, 0, 0, 0], [31, 31, 31, 255]),
        (81, vec![127, 0, 0, 0, 0, 0, 0, 0], [255, 255, 255, 255]),
        (83, bc5, [25, 250, 0, 255]),
        (
            84,
            vec![129, 0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 0, 0, 0, 0, 0],
            [0, 255, 128, 255], // Signed zero in the missing blue component is mid-grey.
        ),
        (95, vec![0; 16], [0, 0, 0, 255]),
        (96, vec![0; 16], [0, 0, 0, 255]),
        (98, bc7.to_le_bytes().to_vec(), [255, 1, 127, 129]),
        (99, bc7.to_le_bytes().to_vec(), [255, 1, 127, 129]),
    ] {
        let mut input = dx10(3, 2, 1, code);
        input.extend(&block);
        let info = probe(&input).unwrap();
        assert_eq!(info.is_srgb, matches!(code, 72 | 99));
        assert_eq!(
            decode(&input, FIRST).unwrap().pixels,
            expected.repeat(6),
            "DXGI {code}"
        );
        let legacy = match code {
            71 => Some(*b"DXT1"),
            74 => Some(*b"DXT3"),
            77 => Some(*b"DXT5"),
            80 => Some(*b"ATI1"),
            83 => Some(*b"ATI2"),
            _ => None,
        };
        if let Some(cc) = legacy {
            let mut data = fourcc(3, 2, 0, cc);
            data[68..72].copy_from_slice(b"NVTT");
            data.extend(block);
            assert_eq!(decode(&data, FIRST).unwrap().pixels, expected.repeat(6));
        }
    }
}

#[test]
fn array_cube_and_volume_index_mips_independently() {
    let mut cube = dx10(2, 2, 2, 28);
    put(&mut cube, 136, 4);
    put(&mut cube, 140, 2);
    for face in 0..12 {
        cube.extend([face, 0, 0, 255].repeat(4));
        cube.extend([face, 1, 0, 255]);
    }
    let info = probe(&cube).unwrap();
    assert!(info.is_cube && info.layers == 12 && info.mip_levels == 2);
    for face in 0..12 {
        let at = Surface {
            layer: face,
            mip: 1,
            depth: 0,
        };
        assert_eq!(decode(&cube, at).unwrap().pixels, [face as u8, 1, 0, 255]);
    }
    assert_eq!(encode(&cube, OutputFormat::Dds, FIRST).unwrap(), cube);
    put(&mut cube, 136, 0);
    put(&mut cube, 140, 12);
    assert!(!probe(&cube).unwrap().is_cube);
    let last = Surface { layer: 11, ..FIRST };
    assert_eq!(
        decode(&cube, last).unwrap().pixels,
        [11, 0, 0, 255].repeat(4)
    );
    assert!(encode(&cube, OutputFormat::Dds, last).is_err());

    let mut volume = dx10(2, 2, 2, 28);
    put(&mut volume, 8, 0x821007);
    put(&mut volume, 24, 2);
    put(&mut volume, 132, 4);
    volume.extend([2; 16]);
    volume.extend([3; 16]);
    volume.extend([4; 4]);
    assert_eq!(probe(&volume).unwrap().depth, 2);
    assert_eq!(
        decode(&volume, Surface { depth: 1, ..FIRST })
            .unwrap()
            .pixels,
        [3; 16]
    );
    assert_eq!(
        decode(&volume, Surface { mip: 1, ..FIRST }).unwrap().pixels,
        [4; 4]
    );
    assert!(
        decode(
            &volume,
            Surface {
                mip: 1,
                depth: 1,
                ..FIRST
            }
        )
        .is_err()
    );
}

#[test]
fn invalid_headers_or_selections_fail_before_decoding() {
    for (data, expected) in [
        (vec![], "image_truncated"),
        (b"DDS ".to_vec(), "image_truncated"),
        (b"other".to_vec(), "image_unsupported"),
        (dds(0, 1, 1), "image_invalid"),
        (dds(1, 1, 2), "image_invalid"),
        (dx10(65536, 1, 0, 28), "image_limit"),
        (dx10(32768, 32768, 0, 28), "image_limit"),
        (dx10(8, 8, 2, 98), "image_truncated"),
        (fourcc(4, 4, 0, *b"DX10"), "image_truncated"),
        (fourcc(1, 1, 0, *b"FAKE"), "image_unsupported"),
    ] {
        assert_eq!(probe(&data).unwrap_err().code(), expected);
    }
    let mut input = dds(1, 1, 1);
    input.extend([1, 2, 3, 4]);
    for at in [
        Surface { layer: 1, ..FIRST },
        Surface { depth: 1, ..FIRST },
        Surface { mip: 1, ..FIRST },
    ] {
        assert_eq!(decode(&input, at).unwrap_err().code(), "image_invalid");
    }
    let inconsistent = Rgba {
        width: 2,
        height: 2,
        pixels: vec![1],
    };
    assert!(inconsistent.write_png(Vec::new()).is_err());
}

#[test]
fn legacy_volume_without_caps_and_unknown_trailing_bytes() {
    let mut input = dds(1, 1, 0);
    put(&mut input, 8, 0x801007);
    put(&mut input, 24, 2);
    input.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(probe(&input).unwrap().depth, 2);
    assert_eq!(
        decode(&input, Surface { depth: 1, ..FIRST })
            .unwrap()
            .pixels,
        [5, 6, 7, 8]
    );
    input.pop();
    assert_eq!(probe(&input).unwrap_err().code(), "image_truncated");
    put(&mut input, 8, 0x1007);
    assert_eq!(probe(&input).unwrap().trailing_bytes, 3);
    assert_eq!(encode(&input, OutputFormat::Dds, FIRST).unwrap(), input);
}

#[test]
fn dds_legacy_cube_uses_face_then_mip_order() {
    let mut input = dds(2, 2, 2);
    put(&mut input, 108, 0x401008);
    put(&mut input, 112, 0xfe00);
    for layer in 0..6 {
        input.extend([layer; 16]);
        input.extend([layer + 70; 4]);
    }
    let info = probe(&input).unwrap();
    assert!(info.is_cube && info.layers == 6);
    for layer in 0..6 {
        let at = Surface {
            layer,
            mip: 1,
            ..FIRST
        };
        assert_eq!(decode(&input, at).unwrap().pixels, [layer as u8 + 70; 4]);
    }
    input.pop();
    assert_eq!(decode(&input, FIRST).unwrap_err().code(), "image_truncated");
}

#[test]
fn legacy_numeric_and_luminance_formats() {
    let mut half = fourcc(1, 1, 1, 113u32.to_le_bytes());
    for value in [0x3c00u16, 0x3800, 0, 0x3c00] {
        half.extend(value.to_le_bytes());
    }
    assert_eq!(decode(&half, FIRST).unwrap().pixels, [255, 128, 0, 255]);
    let mut single = fourcc(1, 1, 1, 114u32.to_le_bytes());
    single.extend(0.5_f32.to_le_bytes());
    assert_eq!(decode(&single, FIRST).unwrap().pixels, [128, 0, 0, 255]);

    for (bits, mask, bytes) in [(8, 0xff, vec![113]), (16, 0xffff, vec![113, 113])] {
        let mut input = dds(1, 1, 0);
        input[92..108].fill(0);
        put(&mut input, 80, 0x20000);
        put(&mut input, 88, bits);
        put(&mut input, 92, mask);
        input.extend(bytes);
        assert_eq!(decode(&input, FIRST).unwrap().pixels, [113, 113, 113, 255]);
    }
    let mut srgb = dx10(1, 1, 1, 29);
    srgb.extend([71, 19, 226, 0]);
    assert!(probe(&srgb).unwrap().is_srgb);
    assert_eq!(decode(&srgb, FIRST).unwrap().pixels, [71, 19, 226, 0]);
}

#[test]
fn bc6h_extreme_endpoints_survive_float_tiff() {
    // BC6H mode 11 stores two direct 10-bit RGB endpoints. All indices select
    // the first endpoint. The largest finite half-float magnitude is 65,504.
    for (dxgi, red, expected) in [(95, 1023u128, 65504.0f32), (96, 513u128, -65504.0f32)] {
        let mut input = dx10(1, 1, 1, dxgi);
        input.extend((3 | (red << 5)).to_le_bytes());
        let bytes = encode(&input, OutputFormat::Tiff, FIRST).unwrap();
        let mut decoder = Decoder::new(Cursor::new(bytes)).unwrap();
        let DecodingResult::F32(rgba) = decoder.read_image().unwrap() else {
            panic!("BC6H should yield float TIFF");
        };
        assert_eq!(rgba, [expected, 0.0, 0.0, 1.0]);
    }
}

#[test]
fn partial_block_rows_do_not_spill_into_following_mips() {
    let mut input = fourcc(5, 3, 2, *b"DXT1");
    input.extend([0, 0xf8, 0, 0, 0, 0, 0, 0]);
    input.extend([0xe0, 7, 0, 0, 0, 0, 0, 0]);
    input.extend([31, 0, 0, 0, 0, 0, 0, 0]);
    let mut row = [255, 0, 0, 255].repeat(4);
    row.extend([0, 255, 0, 255]);
    assert_eq!(decode(&input, FIRST).unwrap().pixels, row.repeat(3));
    assert_eq!(
        decode(&input, Surface { mip: 1, ..FIRST }).unwrap().pixels,
        [0, 0, 255, 255].repeat(2)
    );
}

#[test]
fn corrupt_headers_and_incomplete_buffers_remain_fallible() {
    let mut original = dx10(4, 4, 2, 28);
    original.extend([0x31; 80]);
    for end in 0..original.len() {
        assert_eq!(
            decode(&original[..end], FIRST).unwrap_err().code(),
            "image_truncated"
        );
    }
    for offset in 0..148 {
        let mut damaged = original.clone();
        for byte in [0, 1, 0x80, 255] {
            damaged[offset] = byte;
            if let Ok(preview) = decode(&damaged, FIRST) {
                assert_eq!(
                    preview.pixels.len(),
                    4 * preview.width as usize * preview.height as usize
                );
            }
        }
    }
    let mut invalid = dx10(4, 4, 1, 28);
    put(&mut invalid, 140, 0);
    assert_eq!(probe(&invalid).unwrap_err().code(), "image_invalid");
}

#[test]
fn bc1_matches_normalized_rgb565_within_half_a_byte_step() {
    // Khronos Data Format 1.4, tables 118-119. Each atlas exercises every
    // endpoint pair for one channel, with selectors 0, 1, 2, 3 on every row.
    for (channel, bits, shift) in [(0, 5, 11), (1, 6, 5), (2, 5, 0)] {
        let side = 1u32 << bits;
        for marker in [false, true] {
            let mut bytes = fourcc(4 * side, 4 * side, 0, *b"DXT1");
            // A red marker can select either mode for green and blue. For
            // equal red endpoints a blue marker controls the tie-break.
            for b in 0..side {
                for a in 0..side {
                    let flag = if channel == 0 { 1u16 } else { 0x8000 };
                    let c0 = ((a as u16) << shift) | if marker { flag } else { 0 };
                    let c1 = ((b as u16) << shift) | if marker { 0 } else { flag };
                    bytes.extend(c0.to_le_bytes());
                    bytes.extend(c1.to_le_bytes());
                    bytes.extend([0xe4; 4]);
                }
            }
            let pixels = decode(&bytes, FIRST).unwrap().pixels;
            for b in 0..side {
                for a in 0..side {
                    let opaque = if channel == 0 && a != b {
                        a > b
                    } else {
                        marker
                    };
                    let palette = if opaque {
                        [(a, 1), (b, 1), (2 * a + b, 3), (a + 2 * b, 3)]
                    } else {
                        [(a, 1), (b, 1), (a + b, 2), (0, 1)]
                    };
                    for (selector, (value, weight)) in palette.into_iter().enumerate() {
                        let pos = 4 * ((b * 4 * side * 4 + a * 4) as usize + selector);
                        let observed = u32::from(pixels[pos + channel]);
                        let denominator = weight * (side - 1);
                        let residual = (observed * denominator).abs_diff(value * 255);
                        assert!(
                            2 * residual <= denominator,
                            "RGB[{channel}], endpoints {a}/{b}, selector {selector}, opaque {opaque}"
                        );
                        let alpha = if selector == 3 && !opaque { 0 } else { 255 };
                        assert_eq!(pixels[pos + 3], alpha);
                    }
                }
            }
        }
    }
}

#[test]
fn stack_preserves_array_cube_and_volume_order_and_mip_size() {
    let mut input = dx10(2, 2, 2, 28);
    put(&mut input, 140, 6);
    for index in 0..6 {
        input.extend([index, 0, 0, 255].repeat(4));
        input.extend([index, 2, 3, 55]);
    }
    let array = td2_image::encode_strip(&input, OutputFormat::Png, 1).unwrap();
    let rgba = image::load_from_memory(&array).unwrap().to_rgba8();
    assert_eq!(rgba.dimensions(), (1, 6));
    for layer in 0..6 {
        assert_eq!(rgba.get_pixel(0, layer).0, [layer as u8, 2, 3, 55]);
    }

    put(&mut input, 136, 4);
    put(&mut input, 140, 1);
    let cube = td2_image::encode_strip(&input, OutputFormat::Tga, 0).unwrap();
    let rgba = image::load_from_memory_with_format(&cube, ImageFormat::Tga)
        .unwrap()
        .to_rgba8();
    assert_eq!(rgba.dimensions(), (2, 12));
    for y in 0..12 {
        assert_eq!(rgba.get_pixel(1, y).0, [(y / 2) as u8, 0, 0, 255]);
    }
    assert!(td2_image::encode_strip(&input, OutputFormat::Dds, 0).is_err());
    assert!(td2_image::encode_strip(&input, OutputFormat::Tga, u8::MAX).is_err());

    let mut volume = dx10(2, 2, 2, 28);
    put(&mut volume, 8, 0x821007);
    put(&mut volume, 132, 4);
    put(&mut volume, 24, 4);
    volume.extend([0; 64]);
    volume.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    let result = td2_image::encode_strip(&volume, OutputFormat::Tiff, 1).unwrap();
    let mut tiff = Decoder::new(Cursor::new(result)).unwrap();
    assert_eq!(tiff.dimensions().unwrap(), (1, 2));
    assert!(matches!(tiff.read_image().unwrap(),DecodingResult::U8(buf) if buf==[1,2,3,4,5,6,7,8]));

    let mut tall = dx10(1, 32768, 1, 61);
    put(&mut tall, 140, 2);
    tall.resize(148 + 65536, 0);
    assert_eq!(
        td2_image::encode_strip(&tall, OutputFormat::Tga, 0)
            .unwrap_err()
            .code(),
        "image_limit"
    );
}

#[test]
fn luminance_and_red_channels_are_distinct_at_full_precision() {
    let values = [0u16, 1, 254, 255, 256, 12345, 32767, 32768, 65534, 65535];
    let mut luma = dds(values.len() as u32, 1, 0);
    luma[92..108].fill(0);
    put(&mut luma, 80, 0x20000);
    put(&mut luma, 88, 16);
    put(&mut luma, 92, 0xffff);
    let mut red = dx10(values.len() as u32, 1, 1, 56);
    for v in values {
        luma.extend(v.to_le_bytes());
        red.extend(v.to_le_bytes());
    }
    assert_eq!(probe(&luma).unwrap().format, "L16");
    for (input, gray) in [(&luma, true), (&red, false)] {
        let png = encode(input, OutputFormat::Png, FIRST).unwrap();
        let rgba = image::load_from_memory(&png).unwrap().into_rgba16();
        let preview = decode(input, FIRST).unwrap();
        for (i, v) in values.into_iter().enumerate() {
            let other = if gray { v } else { 0 };
            assert_eq!(rgba.get_pixel(i as u32, 0).0, [v, other, other, 65535]);
            let q = ((u32::from(v) + 128) / 257) as u8;
            assert_eq!(preview.pixels[i * 4], q);
            assert_eq!(preview.pixels[i * 4 + 1], if gray { q } else { 0 });
        }
    }

    let mut scalar = fourcc(3, 1, 0, 114u32.to_le_bytes());
    for v in [-0.25_f32, 0.13, 3.0] {
        scalar.extend(v.to_le_bytes());
    }
    let bytes = encode(&scalar, OutputFormat::Tiff, FIRST).unwrap();
    let mut decoder = Decoder::new(Cursor::new(bytes)).unwrap();
    let DecodingResult::F32(rgba) = decoder.read_image().unwrap() else {
        panic!("R32_FLOAT should produce a float TIFF");
    };
    assert_eq!(
        rgba,
        [
            -0.25, 0.0, 0.0, 1.0, 0.13, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 1.0
        ]
    );
    let png = encode(&scalar, OutputFormat::Png, FIRST).unwrap();
    let rgba = image::load_from_memory(&png).unwrap().into_rgba16();
    assert_eq!(rgba.get_pixel(0, 0).0, [0, 0, 0, 65535]);
    assert_eq!(
        rgba.get_pixel(1, 0).0,
        [(0.13_f32 * 65535.0).round() as u16, 0, 0, 65535]
    );
    assert_eq!(rgba.get_pixel(2, 0).0, [65535, 0, 0, 65535]);
}
