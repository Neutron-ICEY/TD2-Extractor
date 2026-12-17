use super::{Clip, Encoding, Error, Reader, Track, check, normalized, valid};

#[derive(Default, Clone, Copy)]
struct Counts {
    moving: usize,
    fixed: usize,
}

#[derive(Default)]
pub(super) struct Layout([Counts; 3]);

impl Layout {
    pub(super) fn read(r: &mut Reader<'_>, version: u32) -> Result<Self, Error> {
        let mut layout = Self::default();
        for c in &mut layout.0 {
            c.moving = r.count()?;
        }
        if version != 7 {
            for c in &mut layout.0 {
                c.fixed = r.count()?;
            }
        }
        Ok(layout)
    }

    pub(super) fn decode(
        self,
        r: &mut Reader<'_>,
        clip: &Clip<'_>,
        tracks: &mut [Track],
    ) -> Result<(), Error> {
        let [t, q, s] = self.0;
        let float = clip.encoding == Encoding::Float;
        let tsize = if float { 12 } else { 8 };
        let qsize = match clip.encoding {
            Encoding::Float => 16,
            Encoding::Packed => 6,
            _ => 8,
        };
        let n = tracks.len();
        if [t, q]
            .iter()
            .any(|c| c.fixed > n || c.moving > n || c.fixed + c.moving != n)
            && clip.version != 7
        {
            return Err(Error::Invalid("inconsistent channel counts"));
        }
        valid(
            s.fixed <= n && s.moving <= n && s.fixed + s.moving <= n,
            "invalid scale count",
        )?;
        let mut fixed_s = Reader(&[]);
        let mut fixed_t = Reader(&[]);
        let mut fixed_q = Reader(&[]);
        if clip.version == 7 {
            if t.moving != 0 || q.moving != 0 || s.moving != 0 {
                return Err(Error::Unsupported("dynamic v7"));
            }
            r.tag(b"TRFO")?;
            for track in tracks.iter_mut() {
                let pad = r.f32()?;
                let [z, y, x] = [r.f32()?, r.f32()?, r.f32()?];
                let rotation = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                let scale = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                // Only this static layout has a matching model for validation.
                if pad != 0.0 || rotation != [1., 0., 0., 0.] || scale != [1.; 4] {
                    return Err(Error::Unsupported("v7 transform"));
                }
                track.translations.push([x, y, z]);
                track.rotations.push([0., 0., 0., 1.]);
                track.scales.push([1.; 3]);
            }
        } else {
            r.tag(b"DTRA")?;
            fixed_t = Reader(r.take(t.fixed * tsize)?);
            r.tag(b"DROT")?;
            fixed_q = Reader(r.take(q.fixed * qsize)?);
            r.tag(b"DSCA")?;
            fixed_s = Reader(r.take(s.fixed * 8)?);
        }

        for (tag, data, counts, mut fixed, size) in [
            (b"TRAI", b"TRAD", t, fixed_t, tsize),
            (b"ROTI", b"ROTD", q, fixed_q, qsize),
            (b"SCAI", b"SCAD", s, fixed_s, 8),
        ] {
            r.tag(tag)?;
            let mapping = channels(r, n, counts)?;
            r.tag(data)?;
            let mut samples = Reader(r.take(counts.moving * clip.frames * size)?);
            let mut push = |i: usize, input: &mut Reader<'_>| -> Result<(), Error> {
                let track = &mut tracks[i];
                match tag {
                    b"TRAI" if float => {
                        track
                            .translations
                            .push([input.f32()?, input.f32()?, input.f32()?])
                    }
                    b"TRAI" => track.translations.push(vector(input)?),
                    b"ROTI" => track.rotations.push(rotation(input, clip.encoding)?),
                    _ => track.scales.push(vector(input)?),
                }
                Ok(())
            };
            for index in mapping.constant {
                push(index, &mut fixed)?;
            }
            if !mapping.moving.is_empty() {
                for _ in 0..clip.frames {
                    check(clip.cancelled)?;
                    for &index in &mapping.moving {
                        push(index, &mut samples)?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Channels {
    moving: Vec<usize>,
    constant: Vec<usize>,
}

fn channels(r: &mut Reader<'_>, n: usize, counts: Counts) -> Result<Channels, Error> {
    let mut out = Channels::default();
    for bone in 0..n {
        let value = r.u16()?;
        if value == u16::MAX {
            continue;
        }
        let list = if value & 0x8000 != 0 {
            &mut out.constant
        } else {
            &mut out.moving
        };
        valid(
            (value & 0x7fff) as usize == list.len(),
            "invalid track index",
        )?;
        list.push(bone);
    }
    valid(
        out.moving.len() == counts.moving && out.constant.len() == counts.fixed,
        "invalid track count",
    )?;
    Ok(out)
}

// Each signed high word takes four more low bits from the final word.
// Its remaining nibble holds the exponent shared by all three axes.
fn vector(r: &mut Reader<'_>) -> Result<[f32; 3], Error> {
    let high = [r.u16()?, r.u16()?, r.u16()?];
    let tail = r.u16()?;
    let scale = (1u32 << (tail & 15)) as f32 / 524288.0;
    Ok(std::array::from_fn(|i| {
        let low = (tail >> (12 - 4 * i)) & 15;
        ((high[i] as i16 as i32) * 16 + i32::from(low)) as f32 * scale
    }))
}

fn rotation(r: &mut Reader<'_>, encoding: Encoding) -> Result<[f32; 4], Error> {
    if encoding == Encoding::Float {
        return normalized([r.f32()?, r.f32()?, r.f32()?, r.f32()?]);
    }
    if encoding == Encoding::Fixed {
        let data = [r.u16()?, r.u16()?, r.u16()?, r.u16()?];
        return normalized(data.map(|v| v as i16 as f32 / 16384.0));
    }
    let words = [r.u16()?, r.u16()?, r.u16()?];
    if words[2] & 0x8000 != 0 {
        return Err(Error::Unsupported("packed rotation flags"));
    }
    let largest = ((words[0] >> 15) | ((words[1] >> 15) << 1)) as usize;
    let mut q = [0.0; 4];
    let mut remainder = 1.0;
    for (j, word) in words.into_iter().enumerate() {
        let v = ((word & 0x7fff) as f32 - 16383.) * (std::f32::consts::SQRT_2 / 32767.);
        q[j + usize::from(j >= largest)] = v;
        remainder -= v * v;
    }
    valid(
        q.iter().all(|v| v * v <= remainder + 0.001),
        "invalid largest quaternion component",
    )?;
    q[largest] = remainder.sqrt();
    normalized(q)
}
