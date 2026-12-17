//! All test inputs are synthetic. No archived media is required.
use md5::{Digest, Md5};
use std::cell::Cell;
use td2_audio::{
    AudioError, Container,
    OutputFormat::{Flac, Wav},
    decode, encode, encode_with_cancel, probe,
};

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(data);
    bytes
}

fn wave(fmt: &[u8], data: &[u8]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    body.extend(chunk(b"fmt ", fmt));
    body.extend(chunk(b"data", data));
    chunk(b"RIFF", &body)
}

fn pcm(channels: u16, depth: u16) -> Vec<u8> {
    let mut fmt = 1u16.to_le_bytes().to_vec();
    let width = channels * (depth / 8);
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&48000u32.to_le_bytes());
    fmt.extend_from_slice(&(48000 * u32::from(width)).to_le_bytes());
    fmt.extend_from_slice(&width.to_le_bytes());
    fmt.extend_from_slice(&depth.to_le_bytes());
    fmt
}

fn verify_lossless(input: &[u8], samples: &[i32]) {
    let original = decode(input).unwrap();
    let wav = encode(input, Wav).unwrap();
    assert_eq!(decode(&wav).unwrap(), original);
    let flac = encode(input, Flac).unwrap();
    let mut reader = claxon::FlacReader::new(flac.as_slice()).unwrap();
    let info = reader.streaminfo();
    assert_eq!(info.bits_per_sample, u32::from(original.bits_per_sample));
    assert_eq!(info.channels, u32::from(original.channels));
    assert_eq!(info.sample_rate, original.sample_rate);
    assert_eq!(
        info.samples.unwrap(),
        samples.len() as u64 / u64::from(original.channels)
    );
    let mut bytes = original.bytes;
    if original.bits_per_sample == 8 {
        for byte in &mut bytes {
            *byte ^= 128;
        }
    }
    assert_eq!(&flac[26..42], Md5::digest(&bytes).as_slice());
    let recovered = reader.samples().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(recovered, samples);
}

#[test]
fn pcm_depths_channels_and_short_final_block() {
    for channels in 1..=6 {
        for depth in [8, 16, 24] {
            let mut data = Vec::new();
            let mut samples = Vec::new();
            let mut state = 41u32;
            for frame in 0..8193 {
                for channel in 0..channels {
                    // A ramp, incoherent noise, then one constant sample.
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let raw = if frame < 4096 {
                        frame * 13 + u32::from(channel)
                    } else {
                        state
                    };
                    let sample = ((raw << (32 - depth)) as i32) >> (32 - depth);
                    samples.push(sample);
                    if depth == 8 {
                        data.push((sample + 128) as u8);
                    } else {
                        data.extend_from_slice(&sample.to_le_bytes()[..usize::from(depth / 8)]);
                    }
                }
            }
            let input = wave(&pcm(channels, depth), &data);
            let info = probe(&input).unwrap();
            assert_eq!(info.sample_count, Some(8193));
            assert_eq!(info.duration_ms, Some(170));
            assert_eq!(info.format_tag, Some(1));
            assert!(info.can_decode);
            verify_lossless(&input, &samples);
        }
    }
}

#[test]
fn full_width_pcm_has_no_signed_overflow() {
    let data: Vec<_> = [i32::MIN, i32::MAX, i32::MIN, 0]
        .into_iter()
        .flat_map(i32::to_le_bytes)
        .collect();
    let input = wave(&pcm(1, 32), &data);
    assert_eq!(decode(&encode(&input, Wav).unwrap()).unwrap().bytes, data);
    // Claxon 0.4 predates the 32-bit frame code. Check this high-entropy
    // verbatim subframe directly, including the signed little-endian digest.
    let output = encode(&input, Flac).unwrap();
    assert_eq!(&output[26..42], Md5::digest(&data).as_slice());
    assert_eq!(output[45] & 0x0e, 14);
    assert_eq!(output[50], 2);
    let recovered: Vec<_> = output[51..67]
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&s| i32::from_be_bytes(s).to_le_bytes())
        .collect();
    assert_eq!(recovered, data);
}

#[test]
fn wwise_short_pcm_and_speaker_mask() {
    let mut fmt = pcm(3, 16);
    fmt[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
    fmt.extend_from_slice(&[6, 0, 0, 0]);
    fmt.extend_from_slice(&0xb103u32.to_le_bytes()); // FL FR LFE
    let input = wave(&fmt, &[1, 0, 2, 0, 3, 0]);
    verify_lossless(&input, &[1, 2, 3]);
    let wav = encode(&input, Wav).unwrap();
    assert_eq!(&wav[40..44], &11u32.to_le_bytes());
    assert_eq!(probe(&wav).unwrap().format_tag, Some(0xfffe));
    let flac = encode(&input, Flac).unwrap();
    let field = b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0xb";
    assert!(flac.windows(field.len()).any(|x| x == field));
    fmt[20] = 4;
    assert!(probe(&wave(&fmt, &[0; 6])).is_err());
}

#[test]
fn non_pcm_subtypes_are_not_guessed_from_sample_width() {
    let mut fmt = pcm(1, 32);
    fmt[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
    fmt.extend_from_slice(&[22, 0, 32, 0, 4, 0, 0, 0]);
    fmt.extend_from_slice(&[3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    for tag in [0xfffeu16, 3, 0x1234] {
        fmt[..2].copy_from_slice(&tag.to_le_bytes());
        let input = wave(&fmt, &[0; 4]);
        assert!(!probe(&input).unwrap().can_decode);
        assert_eq!(
            encode(&input, Flac).unwrap_err().code(),
            "unsupported_audio_codec"
        );
    }
}

#[test]
fn riff_rejects_truncation_duplicate_chunks_and_bad_alignment() {
    let input = wave(&pcm(2, 16), &[0; 4]);
    for n in 0..input.len() {
        assert!(probe(&input[..n]).is_err());
    }
    assert!(probe(&wave(&pcm(2, 16), &[0; 3])).is_err());
    let mut body = input[8..].to_vec();
    body.extend(chunk(b"data", &[0; 4]));
    assert!(probe(&chunk(b"RIFF", &body)).is_err());
    let mut body = b"WAVE".to_vec();
    body.extend(chunk(b"JUNK", &[1]));
    body.push(0);
    body.extend_from_slice(&input[12..]);
    assert_eq!(decode(&chunk(b"RIFF", &body)).unwrap().bytes, [0; 4]);
}

#[test]
fn bank_counts_media_without_converting_the_package() {
    let mut bytes = chunk(b"BKHD", &[0; 8]);
    assert_eq!(probe(&bytes).unwrap().media_count, Some(0));
    let mut record = vec![0; 12];
    record[8] = 1;
    bytes.extend(chunk(b"DIDX", &record));
    assert!(probe(&bytes).is_err());
    bytes.extend(chunk(b"DATA", &[0]));
    let info = probe(&bytes).unwrap();
    assert_eq!(info.container, Container::Bnk);
    assert_eq!(info.media_count, Some(1));
    assert!(!info.can_decode);
    assert_eq!(
        decode(&bytes).unwrap_err().code(),
        "unsupported_audio_codec"
    );
    bytes[16 + 8 + 4..16 + 8 + 8].fill(255);
    assert!(probe(&bytes).is_err());
}

#[test]
fn cancellation_while_encoding_discards_partial_data() {
    let input = wave(&pcm(1, 16), &[0; 16384]);
    let polls = Cell::new(0);
    let result = encode_with_cancel(&input, Flac, &|| {
        polls.set(polls.get() + 1);
        polls.get() >= 6
    });
    assert!(matches!(result, Err(AudioError::Cancelled)));
}

#[test]
fn constant_blocks_cross_utf8_frame_number_boundary() {
    let samples = vec![0; 4096 * 130 + 1];
    let input = wave(&pcm(1, 8), &vec![128; samples.len()]);
    verify_lossless(&input, &samples);
    assert!(encode(&input, Flac).unwrap().len() < 5000);
}

// A two-mode stream built from two public Xiph books. Both floors have just
// the two endpoints. A single vector in the first packet excites the MDCT.
fn compact(book: u32) -> Vec<u8> {
    let mut bytes = Vec::<u8>::new();
    let mut bit = 0;
    let mut put = |value: u32, width: usize| {
        for i in 0..width {
            if bit % 8 == 0 {
                bytes.push(0);
            }
            bytes[bit / 8] |= (((value >> i) & 1) as u8) << (bit % 8);
            bit += 1;
        }
    };
    put(1, 8);
    put(book, 10); // Xiph _huff_book__44u2__long
    put(190, 10); // Xiph _44u2__p1_0
    put(1, 6);
    for range in [7, 10] {
        put(0, 5);
        put(0, 2);
        put(range, 4);
    }
    put(1, 6);
    for _ in 0..2 {
        put(1, 2);
        put(0, 24);
        put(8, 24);
        put(3, 24);
        put(7, 6);
        put(0, 8);
        put(1, 4);
        put(0, 28);
        put(1, 8);
    }
    put(1, 6);
    for mode in 0..=1 {
        put(0, 12);
        put(mode, 8);
        put(mode, 8);
    }
    put(1, 6);
    for mode in 0..=1 {
        put(mode, 1);
        put(mode, 8);
    }
    bytes
}

fn synthetic_vorbis(book: u32) -> (Vec<u8>, Vec<u8>) {
    let mut fmt = vec![0; 66];
    fmt[..4].copy_from_slice(&[255, 255, 1, 0]);
    fmt[4..8].copy_from_slice(&48000u32.to_le_bytes());
    fmt[16] = 48;
    fmt[24..28].copy_from_slice(&1000u32.to_le_bytes());
    let setup = compact(book);
    let mut packets = (setup.len() as u16).to_le_bytes().to_vec();
    packets.extend_from_slice(&setup);
    fmt[44..48].copy_from_slice(&(packets.len() as u32).to_le_bytes());
    fmt[48] = 4;
    let hash = setup.iter().fold(2166136261u32, |h, &b| {
        h.wrapping_mul(16777619) ^ u32::from(b)
    });
    fmt[60..64].copy_from_slice(&hash.to_le_bytes());
    fmt[64..].copy_from_slice(&[8, 11]);
    let first = 2u32 | (230 << 2) | (230 << 10) | (1 << 23);
    packets.extend_from_slice(&4u16.to_le_bytes());
    packets.extend_from_slice(&first.to_le_bytes());
    for m in [0, 1, 0] {
        packets.extend_from_slice(&[1, 0, m]);
    }
    (fmt, packets)
}

#[test]
fn synthetic_vorbis_restores_windows_and_trims_pcm() {
    let (fmt, packets) = synthetic_vorbis(189);
    let input = wave(&fmt, &packets);
    let info = probe(&input).unwrap();
    assert_eq!(info.codec, "vorbis");
    assert_eq!(info.sample_count, Some(1000));
    let bytes = decode(&input).unwrap().bytes;
    assert_eq!(bytes.len(), 2000);
    assert!(bytes[..256].iter().any(|&b| b != 0));
    assert!(bytes[512..].iter().all(|&b| b == 0));
    let samples: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&s| i32::from(i16::from_le_bytes(s)))
        .collect();
    verify_lossless(&input, &samples);
}

#[test]
fn vorbis_rejects_unknown_books_bad_hash_and_invalid_packets() {
    let (fmt, packets) = synthetic_vorbis(1023);
    assert_eq!(
        decode(&wave(&fmt, &packets)).unwrap_err().code(),
        "unsupported_audio_codec"
    );
    let (fmt, packets) = synthetic_vorbis(189);
    let mut corrupt = fmt.clone();
    corrupt[60] ^= 1;
    assert!(matches!(
        decode(&wave(&corrupt, &packets)),
        Err(AudioError::Invalid(_))
    ));
    for end in 0..packets.len() {
        assert!(probe(&wave(&fmt, &packets[..end])).is_err());
    }
    let mut bad = packets.clone();
    bad[packets.len() - 3] = 0;
    assert!(matches!(
        probe(&wave(&fmt, &bad)),
        Err(AudioError::Invalid(_))
    ));
    let mut bad = fmt.clone();
    bad[44..48].fill(255);
    assert!(matches!(
        probe(&wave(&bad, &packets)),
        Err(AudioError::Truncated(_))
    ));
}

#[test]
fn first_long_packet_and_oversize_stream_are_rejected_before_decode() {
    let (mut fmt, mut packets) = synthetic_vorbis(189);
    let start = u32::from_le_bytes(fmt[44..48].try_into().unwrap()) as usize;
    packets[start + 2] |= 1;
    assert_eq!(
        decode(&wave(&fmt, &packets)).unwrap_err().code(),
        "unsupported_audio_codec"
    );

    // A few hundred KiB of silent packets can claim more than 256 MiB of PCM.
    let frames = td2_audio::MAX_PCM_BYTES / 2 + 1;
    fmt[24..28].copy_from_slice(&(frames as u32).to_le_bytes());
    packets.truncate(start);
    packets.extend_from_slice(&[1, 0, 0]);
    packets.extend([1, 0, 1].repeat(frames.div_ceil(1024)));
    let input = wave(&fmt, &packets);
    assert!(!probe(&input).unwrap().can_decode);
    assert!(matches!(decode(&input), Err(AudioError::Limit(_))));
    let calls = Cell::new(0);
    let result = encode_with_cancel(&input, Wav, &|| {
        calls.set(calls.get() + 1);
        calls.get() == 10
    });
    assert!(matches!(result, Err(AudioError::Cancelled)));
}

#[test]
fn compact_header_cannot_expand_unbounded_vector_tables() {
    let (mut fmt, _) = synthetic_vorbis(189);
    // Three references to Xiph _16c0_s_p1_0, 6561 vectors of dimension 8 each.
    let ids = 316u32 | (316 << 10) | (316 << 20);
    let mut compact = vec![2];
    compact.extend_from_slice(&ids.to_le_bytes());
    let hash = compact.iter().fold(2166136261u32, |h, &b| {
        h.wrapping_mul(16777619) ^ u32::from(b)
    });
    fmt[60..64].copy_from_slice(&hash.to_le_bytes());
    let mut payload = (compact.len() as u16).to_le_bytes().to_vec();
    payload.extend(compact);
    fmt[44..48].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    assert!(matches!(
        probe(&wave(&fmt, &payload)),
        Err(AudioError::Limit(_))
    ));
}
