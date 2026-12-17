//! RFC 9639. Independent channels, one Rice partition, fixed predictors of
//! orders 0..=4. Use verbatim subframes when prediction does not save space.

use super::{AudioError, Pcm, check};
use md5::{Digest, Md5};

const BLOCK: usize = 4096;

pub(super) fn encode(
    mut pcm: Pcm,
    mask: Option<u32>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, AudioError> {
    let channels = usize::from(pcm.channels);
    let depth = u32::from(pcm.bits_per_sample);
    let width = depth as usize / 8;
    let stride = channels * width;
    let frames = pcm.bytes.len() / stride;
    let mut out = Vec::with_capacity(pcm.bytes.len().min(4 << 20));
    out.extend_from_slice(b"fLaC");
    // The final block may be shorter, even for fixed-size streams.
    let default_masks = [0, 4, 3, 7, 0x33, 0x37, 0x3f];
    let custom_mask = mask.filter(|&value| value != default_masks[channels]);
    out.extend_from_slice(&[if custom_mask.is_some() { 0 } else { 0x80 }, 0, 0, 34]);
    for _ in 0..2 {
        out.extend_from_slice(&(BLOCK as u16).to_be_bytes());
    }
    out.extend_from_slice(&[0; 6]); // frame lengths unknown
    let properties = (u64::from(pcm.sample_rate) << 44)
        | ((channels as u64 - 1) << 41)
        | (u64::from(depth - 1) << 36)
        | frames as u64;
    out.extend_from_slice(&properties.to_be_bytes());
    let digest_at = out.len();
    out.extend_from_slice(&[0; 16]);
    if let Some(mask) = custom_mask {
        channel_mask(&mut out, mask);
    }
    let mut hash = Md5::new();
    let mut samples = Vec::with_capacity(BLOCK);
    for (number, block) in pcm.bytes.chunks_mut(stride * BLOCK).enumerate() {
        check(cancelled)?;
        if depth == 8 {
            // RIFF stores unsigned 8-bit PCM. FLAC hashes signed LE samples.
            for byte in block.iter_mut() {
                *byte ^= 0x80;
            }
        }
        hash.update(&*block);
        let start = out.len();
        header(
            &mut out,
            number as u32,
            channels,
            depth,
            pcm.sample_rate,
            block.len() / stride,
        );
        let mut bits = Writer {
            out: &mut out,
            pending: 0,
            count: 0,
        };
        for channel in 0..channels {
            samples.clear();
            for frame in block.chunks_exact(stride) {
                let start = channel * width;
                let bytes = &frame[start..start + width];
                let mut signed = [0; 4];
                signed[4 - width..].copy_from_slice(bytes);
                samples.push(i64::from(i32::from_le_bytes(signed) >> (32 - depth)));
            }
            subframe(&mut bits, &samples, depth);
        }
        bits.align();
        let crc = crc16(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    out[digest_at..digest_at + 16].copy_from_slice(&hash.finalize());
    Ok(out)
}

// RFC 9639 §8.6.2. Preserve speaker assignments such as L/R/LFE (2.1).
fn channel_mask(out: &mut Vec<u8>, mask: u32) {
    let vendor = b"td2-audio";
    let field = format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x{mask:x}");
    let size = 12 + vendor.len() + field.len();
    out.extend_from_slice(&[0x84, 0, 0, size as u8]);
    out.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    out.extend_from_slice(vendor);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(field.len() as u32).to_le_bytes());
    out.extend_from_slice(field.as_bytes());
}

fn header(out: &mut Vec<u8>, number: u32, channels: usize, depth: u32, rate: u32, count: usize) {
    let start = out.len();
    // Fixed-block strategy, explicit sample depth and 16-bit block length.
    // Less common rates are carried only in STREAMINFO.
    let rate_code = match rate {
        8_000 => 4,
        16_000 => 5,
        22_050 => 6,
        24_000 => 7,
        32_000 => 8,
        44_100 => 9,
        48_000 => 10,
        96_000 => 11,
        _ => 0,
    };
    let depth_code = match depth {
        8 => 1,
        16 => 4,
        24 => 6,
        32 => 7,
        _ => 0,
    };
    out.extend_from_slice(&[
        0xff,
        0xf8,
        0x70 | rate_code,
        ((channels - 1) << 4) as u8 | (depth_code << 1),
    ]);
    // Even mono 8-bit at MAX_PCM_BYTES needs at most 65,536 frames.
    if number < 128 {
        out.push(number as u8);
    } else {
        if number < 2048 {
            out.push(0xc0 | (number >> 6) as u8);
        } else {
            out.push(0xe0 | (number >> 12) as u8);
            out.push(0x80 | ((number >> 6) & 63) as u8);
        }
        out.push(0x80 | (number & 63) as u8);
    }
    out.extend_from_slice(&((count - 1) as u16).to_be_bytes());
    let mut crc = 0u8;
    for &byte in &out[start..] {
        crc ^= byte;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 0x80 != 0 { 0x07 } else { 0 };
        }
    }
    out.push(crc);
}

fn crc16(bytes: &[u8]) -> u16 {
    const TABLE: [u16; 256] = {
        let mut values = [0u16; 256];
        let mut index = 0;
        while index < 256 {
            let mut crc = (index as u16) << 8;
            let mut n = 0;
            while n < 8 {
                crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x8005 } else { 0 };
                n += 1;
            }
            values[index] = crc;
            index += 1;
        }
        values
    };
    bytes.iter().fold(0, |crc, &byte| {
        (crc << 8) ^ TABLE[usize::from((crc >> 8) as u8 ^ byte)]
    })
}

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    pending: u64,
    count: u32,
}

impl Writer<'_> {
    fn put(&mut self, value: u32, width: u32) {
        self.pending = (self.pending << width) | (u64::from(value) & ((1u64 << width) - 1));
        self.count += width;
        while self.count >= 8 {
            self.count -= 8;
            self.out.push((self.pending >> self.count) as u8);
        }
    }

    fn align(&mut self) {
        self.put(0, (8 - self.count) & 7);
    }

    fn rice(&mut self, value: u32, k: u32) {
        let mut zeros = value >> k;
        while zeros > 31 {
            self.put(0, 32);
            zeros -= 32;
        }
        self.put(1, zeros + 1);
        self.put(value, k);
    }
}

// Evaluate the finite differences in i64 so even fourth-order prediction
// of 32-bit PCM has no intermediate overflow. The residual itself must fit
// the signed 32-bit range excluding i32::MIN (RFC 9639 §9.2.7).
fn fold(value: i64) -> u32 {
    ((value << 1) ^ (value >> 63)) as u32
}

fn subframe(bits: &mut Writer<'_>, samples: &[i64], depth: u32) {
    if samples.iter().all(|&value| value == samples[0]) {
        bits.put(0, 8);
        bits.put(samples[0] as u32, depth);
        return;
    }
    let mut best = None;
    let mut cost = u64::from(depth) * samples.len() as u64;
    let mut differences = samples.to_vec();
    let mut residuals = Vec::new();
    for order in 0..=4.min(samples.len() - 1) {
        if order > 0 {
            for i in (order..samples.len()).rev() {
                differences[i] -= differences[i - 1];
            }
        }
        let tail = &differences[order..];
        if tail.iter().any(|&v| v.unsigned_abs() > i32::MAX as u64) {
            continue;
        }
        let sum: u64 = tail.iter().map(|&v| u64::from(fold(v))).sum();
        let k = (sum / tail.len() as u64).max(1).ilog2().min(14);
        let quotients: u64 = tail.iter().map(|&v| u64::from(fold(v) >> k)).sum();
        let size = (order as u64 * u64::from(depth))
            + 10
            + quotients
            + tail.len() as u64 * u64::from(k + 1);
        if size < cost {
            cost = size;
            best = Some((order, k));
            residuals.clear();
            residuals.extend(tail.iter().map(|&v| fold(v)));
        }
    }
    if let Some((order, k)) = best {
        bits.put(0x10 | ((order as u32) << 1), 8);
        for &sample in &samples[..order] {
            bits.put(sample as u32, depth);
        }
        bits.put(0, 6); // Rice method 0, partition order 0
        bits.put(k, 4);
        for value in residuals {
            bits.rice(value, k);
        }
    } else {
        bits.put(2, 8);
        for &sample in samples {
            bits.put(sample as u32, depth);
        }
    }
}
