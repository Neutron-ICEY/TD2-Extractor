//! Little-endian RIFF/WAVE media and the section directory of a Wwise bank.

use super::{
    AudioError as Error, AudioInfo, Container, MAX_INPUT_BYTES, MAX_PCM_BYTES, Pcm, check,
    vorbis::Vorbis,
};
use Error::{Invalid, Limit, Truncated, UnsupportedCodec};

pub(super) const PCM_GUID: [u8; 16] = [
    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];

pub(super) fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

pub(super) fn dword(bytes: &[u8], offset: usize) -> u32 {
    u32::from(word(bytes, offset)) | u32::from(word(bytes, offset + 2)) << 16
}

enum Source<'a> {
    Pcm(&'a [u8]),
    Vorbis(Vorbis<'a>),
    Unsupported,
}

pub(super) struct Media<'a> {
    pub info: AudioInfo,
    pub mask: Option<u32>,
    source: Source<'a>,
}

impl Media<'_> {
    pub fn decode(self, cancelled: &dyn Fn() -> bool) -> Result<Pcm, Error> {
        let bytes = match self.source {
            Source::Unsupported => return Err(UnsupportedCodec(self.info.codec)),
            _ if !self.info.can_decode => return Err(Limit("decoded PCM")),
            Source::Pcm(bytes) => bytes.to_vec(),
            Source::Vorbis(stream) => stream.decode(cancelled)?,
        };
        Ok(Pcm {
            channels: self.info.channels.ok_or(Invalid("channel count"))?,
            sample_rate: self.info.sample_rate.ok_or(Invalid("sample rate"))?,
            bits_per_sample: self.info.bits_per_sample.ok_or(Invalid("sample depth"))?,
            bytes,
        })
    }
}

pub(super) fn parse<'a>(input: &'a [u8], cancelled: &dyn Fn() -> bool) -> Result<Media<'a>, Error> {
    check(cancelled)?;
    if input.len() > MAX_INPUT_BYTES {
        return Err(Limit("audio input"));
    }
    if input.len() < 8 {
        return Err(Truncated("audio header"));
    }
    match &input[..4] {
        b"BKHD" => bank(input, cancelled),
        b"RIFF" => wave(input, cancelled),
        _ => Err(Invalid("unrecognized audio container")),
    }
}

fn chunk<'a>(rest: &mut &'a [u8], padded: bool) -> Result<(&'a [u8], &'a [u8]), Error> {
    let header = rest.get(..8).ok_or(Truncated("chunk header"))?;
    let size = dword(header, 4) as usize;
    let (body, tail) = rest[8..]
        .split_at_checked(size)
        .ok_or(Truncated("chunk body"))?;
    // WEM often omits the final RIFF pad byte. Bank sections are not padded.
    *rest = if padded && !size.is_multiple_of(2) && !tail.is_empty() {
        &tail[1..]
    } else {
        tail
    };
    Ok((&header[..4], body))
}

fn bank<'a>(mut rest: &'a [u8], cancelled: &dyn Fn() -> bool) -> Result<Media<'a>, Error> {
    let (_, header) = chunk(&mut rest, false)?;
    if header.len() < 8 {
        return Err(Truncated("BKHD"));
    }
    let mut index = None;
    let mut data = None;
    while !rest.is_empty() {
        check(cancelled)?;
        let (id, body) = chunk(&mut rest, false)?;
        match id {
            b"BKHD" => return Err(Invalid("duplicate BKHD")),
            b"DIDX" if index.replace(body).is_some() => return Err(Invalid("duplicate DIDX")),
            b"DATA" if data.replace(body).is_some() => return Err(Invalid("duplicate DATA")),
            _ => {}
        }
    }
    let index = index.unwrap_or_default();
    let (records, remainder) = index.as_chunks::<12>();
    if !remainder.is_empty() {
        return Err(Invalid("DIDX record size"));
    }
    let size = data.unwrap_or_default().len() as u64;
    for record in records {
        check(cancelled)?;
        if u64::from(dword(record, 4)) + u64::from(dword(record, 8)) > size {
            return Err(Invalid("DIDX media range"));
        }
    }
    Ok(Media {
        info: AudioInfo {
            container: Container::Bnk,
            codec: "wwise_bank".into(),
            format_tag: None,
            channels: None,
            sample_rate: None,
            bits_per_sample: None,
            sample_count: None,
            duration_ms: None,
            can_decode: false,
            media_count: Some(records.len() as u32),
        },
        mask: None,
        source: Source::Unsupported,
    })
}

fn wave<'a>(input: &'a [u8], cancelled: &dyn Fn() -> bool) -> Result<Media<'a>, Error> {
    let declared = dword(input, 4) as usize;
    if declared > input.len() - 8 {
        return Err(Truncated("RIFF"));
    }
    if declared != input.len() - 8 || input.get(8..12) != Some(b"WAVE") {
        return Err(Invalid("RIFF/WAVE header"));
    }
    let mut rest = &input[12..];
    let mut format = None;
    let mut payload = None;
    while !rest.is_empty() {
        check(cancelled)?;
        let (id, body) = chunk(&mut rest, true)?;
        match id {
            b"fmt " if format.replace(body).is_some() => return Err(Invalid("duplicate fmt")),
            b"data" if payload.replace(body).is_some() => return Err(Invalid("duplicate data")),
            _ => {}
        }
    }
    let fmt = format.ok_or(Invalid("missing fmt"))?;
    let data = payload.ok_or(Invalid("missing data"))?;
    if fmt.len() < 16
        || fmt.len() == 17
        || (fmt.len() >= 18 && 18 + word(fmt, 16) as usize > fmt.len())
    {
        return Err(Truncated("WAVE format"));
    }
    let tag = word(fmt, 0);
    let channels = word(fmt, 2);
    let rate = dword(fmt, 4);
    let bits = word(fmt, 14);
    if channels == 0 || rate == 0 {
        return Err(Invalid("zero channel count or sample rate"));
    }
    let mut info = AudioInfo {
        container: Container::Wem,
        codec: format!("unknown_0x{tag:04x}"),
        format_tag: Some(tag),
        channels: Some(channels),
        sample_rate: Some(rate),
        bits_per_sample: (bits != 0).then_some(bits),
        sample_count: None,
        duration_ms: None,
        can_decode: false,
        media_count: None,
    };
    let mut mask = None;
    let mut source = Source::Unsupported;
    let wwise_pcm = tag == 0xfffe && fmt.len() == 24 && word(fmt, 16) == 6;
    let ext_pcm =
        tag == 0xfffe && fmt.len() >= 40 && word(fmt, 16) >= 22 && fmt[24..40] == PCM_GUID;
    let vorbis = tag == 0xffff && fmt.len() == 66 && word(fmt, 16) == 48;
    if wwise_pcm || vorbis {
        // Packed channel configuration: count, kind, then speaker bits.
        let config = dword(fmt, 20);
        if (config >> 8) & 15 == 1 {
            if config as u8 as u16 != channels {
                return Err(Invalid("Wwise channel configuration"));
            }
            mask = Some(config >> 12);
        }
    } else if ext_pcm {
        mask = Some(dword(fmt, 20));
        if word(fmt, 18) > bits {
            return Err(Invalid("valid bits per sample"));
        }
    }
    if mask.is_some_and(|m| m != 0 && m.count_ones() != u32::from(channels)) {
        return Err(Invalid("channel mask"));
    }
    let supported = channels <= 6 && rate < (1 << 20);
    if tag == 1 || wwise_pcm || ext_pcm {
        info.codec = "pcm".into();
        if supported && matches!(bits, 8 | 16 | 24 | 32) {
            let width = channels * (bits / 8);
            if word(fmt, 12) != width || dword(fmt, 8) != rate * u32::from(width) {
                return Err(Invalid("PCM block alignment or byte rate"));
            }
            if data.is_empty() || data.len() % usize::from(width) != 0 {
                return Err(Invalid("PCM sample alignment"));
            }
            info.sample_count = Some((data.len() / usize::from(width)) as u64);
            info.can_decode = data.len() <= MAX_PCM_BYTES;
            source = Source::Pcm(data);
        }
    } else if vorbis {
        info.codec = "vorbis".into();
        info.bits_per_sample = Some(16);
        let samples = u64::from(dword(fmt, 24));
        info.sample_count = Some(samples);
        if supported {
            match Vorbis::parse(fmt, data, cancelled) {
                Ok(stream) => {
                    info.can_decode = samples * u64::from(channels) * 2 <= MAX_PCM_BYTES as u64;
                    source = Source::Vorbis(stream);
                }
                Err(UnsupportedCodec(codec)) => info.codec = codec,
                Err(error) => return Err(error),
            }
        }
    }
    info.duration_ms = info.sample_count.map(|n| n * 1000 / u64::from(rate));
    Ok(Media { info, mask, source })
}

pub(super) fn wav(pcm: Pcm, mask: Option<u32>) -> Vec<u8> {
    let depth = pcm.bits_per_sample;
    let channels = pcm.channels;
    let width = channels * (depth / 8);
    let extended = channels > 2 || mask.is_some_and(|m| m != if channels == 1 { 4 } else { 3 });
    let fmt_len: u32 = if extended { 40 } else { 16 };
    let tag: u16 = if extended { 0xfffe } else { 1 };
    let size = pcm.bytes.len() as u32;
    let riff_size = 20 + fmt_len + size + (size & 1);
    let mut out = Vec::with_capacity(riff_size as usize + 8);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&fmt_len.to_le_bytes());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&pcm.sample_rate.to_le_bytes());
    out.extend_from_slice(&(pcm.sample_rate * u32::from(width)).to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&depth.to_le_bytes());
    if extended {
        out.extend_from_slice(&22u16.to_le_bytes());
        out.extend_from_slice(&depth.to_le_bytes());
        out.extend_from_slice(&mask.unwrap_or_default().to_le_bytes());
        out.extend_from_slice(&PCM_GUID);
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&pcm.bytes);
    if size & 1 != 0 {
        out.push(0);
    }
    out
}
