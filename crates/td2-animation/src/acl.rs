//! Bounded reader for ACL uniformly sampled v5 (variable Drop-W and
//! variable vectors). See README for the public format reference.

use super::{Clip, Error, Reader, Track, check, normalized, valid};

fn check_hash(input: &[u8], expected: u32, clip: &Clip<'_>) -> Result<(), Error> {
    let mut hash = 2166136261u32;
    for chunk in input.chunks(65536) {
        check(clip.cancelled)?;
        for &b in chunk {
            hash = (hash ^ u32::from(b)).wrapping_mul(16777619);
        }
    }
    valid(hash == expected, "ACL hash mismatch")
}

#[derive(Clone, Copy)]
struct Target {
    bone: usize,
    axis: usize,
}

impl Target {
    fn push(self, tracks: &mut [Track], xyz: [f64; 3]) -> Result<(), Error> {
        valid(
            xyz.iter().all(|v| v.abs() <= f64::from(f32::MAX)),
            "non-finite ACL sample",
        )?;
        let track = &mut tracks[self.bone];
        match self.axis {
            0 => {
                let [x, y, z] = xyz;
                // Drop-W is ill-conditioned near half-turns. Round to f32 only
                // after expanding both ranges and recovering the missing component.
                let w = (1. - x * x - y * y - z * z).max(0.).sqrt();
                track
                    .rotations
                    .push(normalized([x, y, z, w].map(|v| v as f32))?);
            }
            1 => track.translations.push(xyz.map(|v| v as f32)),
            _ => track.scales.push(xyz.map(|v| v as f32)),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Range {
    min: [f64; 3],
    extent: [f64; 3],
}

impl Range {
    fn expand(self, v: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| self.min[i] + v[i] * self.extent[i])
    }
}

fn bit(words: &[u8], i: usize) -> bool {
    // MSB first within each little-endian word.
    words[i / 32 * 4 + 3 - (i % 32) / 8] & (0x80 >> (i % 8)) != 0
}

fn vector(r: &mut Reader<'_>) -> Result<[f64; 3], Error> {
    Ok([r.f32()?, r.f32()?, r.f32()?].map(f64::from))
}

struct Header {
    pose_bits: usize,
    format: usize,
    range: usize,
    data: usize,
}

struct Stream<'a> {
    header_length: usize,
    r: Reader<'a>,
}

impl Stream<'_> {
    // Walk canonical section order instead of seeking to untrusted offsets.
    fn at(&self, offset: usize) -> Result<(), Error> {
        valid(
            self.header_length - self.r.0.len() == offset,
            "invalid ACL section offset",
        )
    }

    fn align(&mut self, alignment: usize) -> Result<(), Error> {
        let pos = self.header_length - self.r.0.len();
        self.r.take((alignment - pos % alignment) % alignment)?;
        Ok(())
    }
}

fn read_map<'a>(r: &mut Reader<'a>, tag: &[u8; 4], n: usize) -> Result<&'a [u8], Error> {
    r.tag(tag)?;
    let map = r.take(2 * n)?;
    let mut counters = [0u16; 2];
    for &word in map.as_chunks::<2>().0 {
        let v = u16::from_le_bytes(word);
        if v == u16::MAX {
            continue;
        }
        let counter = &mut counters[(v >> 15) as usize];
        valid(v & 0x7fff == *counter, "invalid channel ordinal")?;
        *counter += 1;
    }
    Ok(map)
}

pub(super) fn decode(
    r: &mut Reader<'_>,
    clip: &Clip<'_>,
    tracks: &mut [Track],
) -> Result<(), Error> {
    let n = tracks.len();
    let t = read_map(r, b"TRAI", n)?;
    let q = read_map(r, b"ROTI", n)?;
    let s = read_map(r, b"SCAI", n)?;
    let maps = [q, t, s];
    let length = r.count()?;
    let mut outer = Reader(r.take(length)?);
    valid(outer.count()? == length, "ACL envelope size mismatch")?;
    let hash = outer.u32()?;
    check_hash(outer.0, hash, clip)?;
    if outer.u32()? != 0xac10ac10 || outer.u16()? != 5 || outer.take(2)?[0] != 0 {
        return Err(Error::Unsupported("ACL version or algorithm"));
    }
    let mut stream = Stream {
        header_length: outer.0.len(),
        r: outer,
    };
    let h = &mut stream.r;
    valid(h.u16()? as usize == n, "ACL bone count mismatch")?;
    let segments = h.u16()? as usize;
    valid(
        (1..=clip.frames).contains(&segments),
        "invalid ACL segment count",
    )?;
    let flags = h.take(8)?;
    if flags[..4] != [4, 3, 3, 7]
        || flags[4] != if segments > 1 { 7 } else { 0 }
        || flags[5] > 1
        || flags[6] != 1
    {
        return Err(Error::Unsupported("ACL formats, ranges, or default scale"));
    }
    let width = 2 + flags[5] as usize;
    valid(
        h.count()? == clip.frames && h.f32()? == clip.rate,
        "ACL timeline mismatch",
    )?;
    let starts = h.u16()? as usize;
    let headers = h.u16()? as usize;
    let defaults = h.u16()? as usize;
    let constants = h.u16()? as usize;
    let values = h.u16()? as usize;
    let ranges = h.u16()? as usize;
    let mut boundaries = vec![0];
    if segments > 1 {
        stream.at(starts)?;
        valid(stream.r.u32()? == 0, "ACL nonzero first segment")?;
        for _ in 1..segments {
            let next = stream.r.count()?;
            valid(
                next > *boundaries.last().unwrap() && next < clip.frames,
                "invalid ACL segment start",
            )?;
            boundaries.push(next);
        }
        valid(stream.r.u32()? == u32::MAX, "bad ACL segment terminator")?;
    } else {
        valid(starts == 65535, "unexpected ACL segment table")?;
    }
    boundaries.push(clip.frames);
    stream.at(headers)?;
    let mut table = Reader(stream.r.take(segments * 16)?);
    let bitset_bytes = (n * width).div_ceil(32) * 4;
    stream.at(defaults)?;
    let default = stream.r.take(bitset_bytes)?;
    stream.at(constants)?;
    let constant = stream.r.take(bitset_bytes)?;
    if values != 65535 {
        stream.at(values)?;
    }
    let mut animated = Vec::new();
    for bone in 0..n {
        for (axis, map) in maps.iter().enumerate() {
            let v = u16::from_le_bytes([map[2 * bone], map[2 * bone + 1]]);
            if axis >= width {
                if v != u16::MAX {
                    return Err(Error::Unsupported("scale map without ACL scale payload"));
                }
                continue;
            }
            let i = bone * width + axis;
            let target = Target { bone, axis };
            // Compression may collapse an originally animated channel to a
            // constant. Only the ACL bitsets index the compressed payload.
            if bit(default, i) {
                valid(bit(constant, i), "bad ACL default mask")?;
                if v != u16::MAX {
                    target.push(tracks, if axis == 2 { [1.; 3] } else { [0.; 3] })?;
                }
            } else {
                valid(v != u16::MAX, "missing ACL channel ordinal")?;
                if bit(constant, i) {
                    valid(values != 65535, "missing ACL constant table")?;
                    target.push(tracks, vector(&mut stream.r)?)?;
                } else {
                    valid(v & 0x8000 == 0, "conflicting ACL channel kind")?;
                    animated.push(target);
                }
            }
        }
    }
    if ranges != 65535 || !animated.is_empty() {
        stream.at(ranges)?;
    }
    let mut channels = Vec::new();
    for target in animated {
        let range = Range {
            min: vector(&mut stream.r)?,
            extent: vector(&mut stream.r)?,
        };
        valid(range.extent.iter().all(|v| *v >= 0.), "invalid ACL range")?;
        channels.push((target, range));
    }
    for frames in boundaries.windows(2) {
        check(clip.cancelled)?;
        let section = Header {
            pose_bits: table.count()?,
            format: table.count()?,
            range: table.count()?,
            data: table.count()?,
        };
        segment(
            &mut stream,
            section,
            &channels,
            tracks,
            frames[1] - frames[0],
            segments > 1,
            clip,
        )?;
    }
    // ACL v1 writes 15 bytes of SIMD over-read padding after the last section.
    valid(stream.r.0.len() == 15, "incorrect ACL padding")
}

fn bits(rate: u8) -> Result<usize, Error> {
    match rate {
        0 => Ok(0),
        1..=17 => Ok(usize::from(rate) + 2),
        18 => Ok(32),
        _ => Err(Error::Invalid("invalid ACL bit rate")),
    }
}

fn segment(
    stream: &mut Stream<'_>,
    section: Header,
    channels: &[(Target, Range)],
    tracks: &mut [Track],
    frames: usize,
    segmented: bool,
    clip: &Clip<'_>,
) -> Result<(), Error> {
    const NONE: usize = u32::MAX as usize;
    let Header {
        pose_bits,
        format,
        range,
        data,
    } = section;
    let n = channels.len();
    if n == 0 {
        return valid(
            pose_bits == 0 && format == NONE && range == NONE && data == NONE,
            "unexpected ACL segment data",
        );
    }
    stream.at(format)?;
    let rates = stream.r.take(n)?;
    let mut stride = 0;
    for &rate in rates {
        stride += 3 * bits(rate)?;
    }
    valid(stride == pose_bits, "wrong ACL sample stride")?;
    let local = if segmented {
        stream.align(2)?;
        stream.at(range)?;
        stream.r.take(n * 6)?
    } else {
        valid(
            range == NONE && !rates.contains(&0),
            "bad ACL single segment range",
        )?;
        &[]
    };
    stream.align(4)?;
    if stride == 0 {
        valid(data == NONE, "unexpected ACL samples")?;
    } else {
        stream.at(data)?;
    }
    let samples = stream
        .r
        .take(stride.checked_mul(frames).ok_or(Error::Limit)?.div_ceil(8))?;
    let mut offset = 0;
    for (i, &(target, global)) in channels.iter().enumerate() {
        let width = bits(rates[i])?;
        let reduced = if segmented { &local[i * 6..][..6] } else { &[] };
        for frame in 0..frames {
            if frame % 4096 == 0 {
                check(clip.cancelled)?;
            }
            let xyz = if width == 0 {
                let mut r = Reader(reduced);
                [r.u16()?, r.u16()?, r.u16()?].map(|v| f64::from(v) / 65535.)
            } else {
                let raw = std::array::from_fn(|j| {
                    extract(samples, frame * stride + offset + j * width, width)
                });
                if width == 32 {
                    raw.map(|v| f64::from(f32::from_bits(v)))
                } else {
                    let unit = raw.map(|v| f64::from(v) / f64::from((1u32 << width) - 1));
                    if segmented {
                        std::array::from_fn(|j| {
                            (f64::from(reduced[j]) + unit[j] * f64::from(reduced[j + 3])) / 255.
                        })
                    } else {
                        unit
                    }
                }
            };
            target.push(tracks, if width == 32 { xyz } else { global.expand(xyz) })?;
        }
        offset += width * 3;
    }
    Ok(())
}

// The whole frame extent and stride were validated above. Fields are MSB-first
// and may cross both byte and frame boundaries. Read at most five bytes.
fn extract(data: &[u8], offset: usize, width: usize) -> u32 {
    let start = offset / 8;
    let skip = offset % 8;
    let n = (skip + width).div_ceil(8);
    let mut bits = 0u64;
    for &b in &data[start..start + n] {
        bits = (bits << 8) | u64::from(b);
    }
    ((bits >> (8 * n - skip - width)) & ((1u64 << width) - 1)) as u32
}
