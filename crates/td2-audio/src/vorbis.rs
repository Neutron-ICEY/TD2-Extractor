//! Wwise Vorbis with 16-bit packet lengths and compact external codebooks.

use super::{
    AudioError as Error, check,
    container::{dword, word},
    setup,
};
use Error::{Invalid, Truncated, UnsupportedCodec};
use lewton::{
    audio::{self, PreviousWindowRight},
    header,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) struct Vorbis<'a> {
    channels: u8,
    rate: u32,
    samples: u32,
    blocks: [u8; 2],
    setup: setup::Setup,
    packets: &'a [u8],
}

fn packet<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8], Error> {
    if rest.len() < 2 {
        return Err(Truncated("Vorbis packet length"));
    }
    let size = usize::from(word(rest, 0));
    if size == 0 {
        return Err(Invalid("empty Vorbis packet"));
    }
    let (data, tail) = rest[2..]
        .split_at_checked(size)
        .ok_or(Truncated("Vorbis packet"))?;
    *rest = tail;
    Ok(data)
}

fn restore(input: &[u8], previous: u8, next: u8, output: &mut Vec<u8>) {
    // The compact packet starts with its mode. Supply the audio packet bit,
    // then restore the neighboring window flags only for the long mode.
    let long = input[0] & 1 != 0;
    let shift = if long { 3 } else { 1 };
    output.clear();
    let mut carry = 0;
    for &byte in input {
        output.push((byte << shift) | carry);
        carry = byte >> (8 - shift);
    }
    output.push(carry);
    if long {
        output[0] = (output[0] & 0xf0) | 2 | (previous << 2) | (next << 3);
    }
}

fn fnv1(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c9dc5, |hash, &byte| {
        hash.wrapping_mul(0x01000193) ^ u32::from(byte)
    })
}

impl<'a> Vorbis<'a> {
    // The parent RIFF parser has checked the 66-byte format and channel count.
    pub fn parse(fmt: &[u8], data: &'a [u8], cancelled: &dyn Fn() -> bool) -> Result<Self, Error> {
        let channels = fmt[2];
        let rate = dword(fmt, 4);
        let samples = dword(fmt, 24);
        let start = dword(fmt, 40) as usize;
        let audio = dword(fmt, 44) as usize;
        let max_size = usize::from(word(fmt, 48));
        let blocks = [fmt[64], fmt[65]];
        if blocks[0] < 6 || blocks[1] > 13 || blocks[0] >= blocks[1] {
            return Err(UnsupportedCodec("vorbis_block_sizes".into()));
        }
        if samples == 0 || start >= audio || !start.is_multiple_of(4) {
            return Err(Invalid("Vorbis sample count or offsets"));
        }
        let mut section = data
            .get(start..audio)
            .ok_or(Truncated("Vorbis setup range"))?;
        let compact = packet(&mut section)?;
        if !section.is_empty() || fnv1(compact) != dword(fmt, 60) {
            return Err(Invalid("Vorbis setup length or checksum"));
        }
        let setup = setup::parse(compact, channels, blocks)?;
        let packets = &data[audio..];
        let mut rest = packets;
        let mut previous = 0;
        let mut duration = 0u64;
        // Bound decoder work independently of the declared duration. Adjacent
        // blocks contribute one quarter of each size. The last overlap can
        // include encoder padding outside the declared sample range.
        let maximum = u64::from(samples) + (1 << blocks[1]);
        while !rest.is_empty() {
            check(cancelled)?;
            let body = packet(&mut rest)?;
            if previous == 0 && body[0] & 1 != 0 {
                return Err(UnsupportedCodec("vorbis_initial_long_block".into()));
            }
            if body.len() > max_size {
                return Err(Invalid("Vorbis maximum packet size"));
            }
            let block = 1u64 << blocks[usize::from(body[0] & 1)];
            if previous != 0 {
                duration += (previous + block) / 4;
            }
            if duration > maximum {
                return Err(Invalid("Vorbis packet duration"));
            }
            previous = block;
        }
        if duration < u64::from(samples) {
            return Err(Truncated("Vorbis sample count"));
        }
        Ok(Self {
            channels,
            rate,
            samples,
            blocks,
            setup,
            packets,
        })
    }

    fn ident(&self) -> Vec<u8> {
        let mut out = b"\x01vorbis".to_vec();
        out.extend_from_slice(&0u32.to_le_bytes());
        out.push(self.channels);
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&[0; 12]);
        out.push(self.blocks[0] | (self.blocks[1] << 4));
        out.push(1);
        out
    }

    pub fn decode(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, Error> {
        let ident = header::read_header_ident(&self.ident())
            .map_err(|_| Invalid("Vorbis identification"))?;
        let setup = catch_unwind(|| {
            header::read_header_setup(&self.setup.packet(), self.channels, self.blocks.into())
        })
        .map_err(|_| Invalid("Vorbis setup expansion"))?
        .map_err(|_| Invalid("Vorbis setup"))?;
        let mut right = PreviousWindowRight::new();
        let mut read = |bytes: &[u8]| {
            catch_unwind(AssertUnwindSafe(|| {
                audio::read_audio_packet_generic::<Vec<Vec<f32>>>(&ident, &setup, bytes, &mut right)
            }))
            .map_err(|_| Invalid("Vorbis packet synthesis"))?
            .map_err(|_| Invalid("Vorbis packet"))
        };
        // Compatibility with the observed WEM timing: prime the overlap with
        // the first short packet, then synthesize it against its own right
        // window. Long-first streams are outside this profile.
        let mut buffer = Vec::new();
        let mut initial = self.packets;
        restore(packet(&mut initial)?, 0, 0, &mut buffer);
        read(&buffer)?;
        let frame_size = usize::from(self.channels) * 2;
        let target = self.samples as usize * frame_size;
        check(cancelled)?;
        let mut out = Vec::new();
        out.try_reserve_exact(target)
            .map_err(|_| Error::Limit("decoded PCM allocation"))?;
        let mut rest = self.packets;
        let mut previous = 0;
        while !rest.is_empty() {
            check(cancelled)?;
            let body = packet(&mut rest)?;
            let next = rest.get(2).map_or(0, |byte| byte & 1);
            restore(body, previous, next, &mut buffer);
            previous = body[0] & 1;
            let planes = read(&buffer)?;
            let count = planes.first().ok_or(Invalid("Vorbis channels"))?.len();
            if planes.len() != usize::from(self.channels) || planes.iter().any(|p| p.len() != count)
            {
                return Err(Invalid("Vorbis channel lengths"));
            }
            for index in 0..count.min((target - out.len()) / frame_size) {
                for plane in &planes {
                    let value = (plane[index] * 32768.0).round_ties_even() as i16;
                    out.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        if out.len() != target {
            return Err(Truncated("decoded Vorbis samples"));
        }
        Ok(out)
    }
}
