//! Recovery only considers bytes past the documented encoded prefix. A
//! dynamic DEFLATE block can reference earlier output even when its Huffman
//! tables are independent, so a successful inflate alone is insufficient.
use super::{Archive, Error, Result, V37Parameters, header, parameters::PREFIX};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use zeroize::Zeroizing;

pub(super) struct Inflated {
    pub bytes: Vec<u8>,
    pub start: usize,
    /// Indexed by inflated offset. Zero means literal-independent, otherwise
    /// the value is one plus the source slot in the missing history window.
    pub erased: Vec<u16>,
}

const WINDOW: usize = 1 << 15;
const PROBE: usize = 64 * 1024;
const MAX_TRIALS: usize = 2048;
const MAX_EXPANSIONS: usize = 4;

// Recompute the source digest in the same pass as the strict inflate. A cache
// check uses a sink so it needs neither a full tree allocation nor a trie walk.
pub(super) fn configured(
    archive: &Archive,
    parameters: &V37Parameters,
    out: &mut dyn Write,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let mut file = File::open(&archive.toc)?;
    let mut hash = Sha256::new();
    let mut packed = Zeroizing::new(vec![0u8; PROBE]);
    let mut decoded = vec![0u8; PROBE];
    let mut decoder = Decompress::new(true);
    let mut status = Status::Ok;
    let expected = u64::from(archive.summary.decoded_size);
    let compressed = u64::from(archive.summary.compressed_size);
    let mismatch = || Error::ParameterMismatch("TOC");
    let mut at = 0;
    for boundary in [
        archive.payload,
        archive.payload + compressed,
        archive.summary.toc_size,
    ] {
        while at < boundary {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let n = (boundary - at).min(PROBE as u64) as usize;
            let bytes = &mut packed[..n];
            file.read_exact(bytes)?;
            hash.update(&*bytes);
            let first = at == archive.payload;
            at += n as u64;
            if boundary != archive.payload + compressed {
                continue;
            }
            if first {
                parameters.transform(bytes);
            }
            let mut input = &bytes[..];
            // At the very end the decoder may still have pending output.
            while !input.is_empty() || at == boundary && status != Status::StreamEnd {
                if cancelled() {
                    return Err(Error::Cancelled);
                }
                if status == Status::StreamEnd {
                    return Err(mismatch());
                }
                let before = (decoder.total_in(), decoder.total_out());
                status = decoder
                    .decompress(input, &mut decoded, FlushDecompress::None)
                    .map_err(|_| mismatch())?;
                let consumed = (decoder.total_in() - before.0) as usize;
                let written = (decoder.total_out() - before.1) as usize;
                if decoder.total_out() > expected
                    || (consumed == 0 && written == 0 && status != Status::StreamEnd)
                {
                    return Err(mismatch());
                }
                out.write_all(&decoded[..written])?;
                input = &input[consumed..];
            }
        }
    }
    if status != Status::StreamEnd
        || decoder.total_in() != compressed
        || decoder.total_out() != expected
    {
        return Err(mismatch());
    }
    if file.metadata()?.len() != archive.summary.toc_size
        || format!("{:x}", hash.finalize()) != archive.summary.toc_sha256
    {
        return Err(Error::Corrupt("TOC changed during validation".into()));
    }
    Ok(())
}

pub(super) fn read(archive: &Archive) -> Result<Inflated> {
    if archive.summary.encoded
        && let Some(parameters) = &archive.parameters
    {
        let mut bytes = Vec::new();
        configured(archive, parameters, &mut bytes, &|| false)?;
        return Ok(Inflated {
            bytes,
            start: 0,
            erased: Vec::new(),
        });
    }
    let mut file = File::open(&archive.toc)?;
    if header::digest(&mut file)? != archive.summary.toc_sha256 {
        return Err(Error::Corrupt("TOC changed during indexing".into()));
    }
    file.seek(SeekFrom::Start(archive.payload))?;
    let mut payload = vec![0; archive.summary.compressed_size as usize];
    file.read_exact(&mut payload)?;
    let len = archive.summary.decoded_size as usize;
    if !archive.summary.encoded {
        if let Some(bytes) = zlib(&payload, len) {
            return Ok(Inflated {
                bytes,
                start: 0,
                erased: Vec::new(),
            });
        }
        return Err(Error::Corrupt(
            "zlib checksum, size or stream mismatch".into(),
        ));
    }
    recover(&payload, len).ok_or_else(|| {
        Error::UnsupportedEncoding("no independently readable v37 DEFLATE suffix".into())
    })
}

fn zlib(payload: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut d = Decompress::new(true);
    let mut out = vec![0; len + 1];
    let status = d
        .decompress(payload, &mut out, FlushDecompress::Finish)
        .ok()?;
    if status != Status::StreamEnd
        || d.total_out() != len as u64
        || d.total_in() != payload.len() as u64
    {
        return None;
    }
    out.truncate(len);
    Some(out)
}

fn align(input: &[u8], shift: u8, out: &mut [u8]) {
    if shift == 0 {
        out.copy_from_slice(input);
    } else {
        for (dst, pair) in out.iter_mut().zip(input.windows(2)) {
            *dst = (pair[0] >> shift) | (pair[1] << (8 - shift));
        }
        if let (Some(dst), Some(&last)) = (out.last_mut(), input.last()) {
            *dst = last >> shift;
        }
    }
}

// RFC 1951 §3.2.7. Preflight the code-length alphabet before spending work
// on an inflater. Complete prefix codes fill exactly 128 slots at depth 7.
fn candidate(input: &[u8]) -> bool {
    if input[0] & 7 != 4 || input[0] >> 3 > 29 || input[1] & 31 > 29 {
        return false;
    }
    let count = 4 + ((input[1] >> 5) | ((input[2] & 1) << 3));
    let mut bits = u64::from_le_bytes(
        input[2..10]
            .try_into()
            .expect("probe of at least ten bytes"),
    ) >> 1;
    let mut slots = 0;
    for _ in 0..count {
        let width = bits & 7;
        if width != 0 {
            slots += 128 >> width;
        }
        bits >>= 3;
    }
    slots == 128
}

fn decoder(second: bool) -> Option<Decompress> {
    let mut decoder = Decompress::new(false);
    let mut dictionary = [0; WINDOW];
    for (slot, byte) in dictionary.iter_mut().enumerate() {
        *byte = slot as u8;
        if second {
            *byte ^= 0x80 | (slot >> 8) as u8;
        }
    }
    decoder.set_dictionary(&dictionary).ok()?;
    Some(decoder)
}

fn recover(payload: &[u8], len: usize) -> Option<Inflated> {
    // Skip both the encoded prefix and the zlib Adler-32 trailer. Never use
    // a partial traversal to claim a verified whole-stream checksum.
    let input = payload.get(PREFIX..payload.len().checked_sub(4)?)?;
    if len < PROBE || input.len() < PROBE {
        return None;
    }
    let mut attempts = 0;
    let mut expansions = 0;
    let mut probe = vec![0; PROBE];
    let mut sample = vec![0; input.len().min(2 * PROBE)];
    let mut candidates = Vec::new();
    for shift in 0..8 {
        align(&input[..sample.len()], shift, &mut sample);
        for (i, bytes) in sample.windows(10).take(PROBE).enumerate() {
            if candidate(bytes) {
                candidates.push((i, shift));
            }
        }
    }
    candidates.sort_unstable();
    for (i, shift) in candidates {
        attempts += 1;
        if attempts > MAX_TRIALS || expansions >= MAX_EXPANSIONS {
            break;
        }
        let n = sample.len().min(input.len() - i);
        align(&input[i..i + n], shift, &mut sample[..n]);
        let mut d = decoder(false)?;
        if d.decompress(&sample[..n], &mut probe, FlushDecompress::None)
            .is_err()
            || d.total_out() != PROBE as u64
        {
            continue;
        }
        expansions += 1;
        let mut stream = vec![0; input.len() - i];
        align(&input[i..], shift, &mut stream);
        if let Some(data) = independent_tail(&stream, len, shift) {
            return Some(data);
        }
    }
    None
}

fn independent_tail(stream: &[u8], len: usize, shift: u8) -> Option<Inflated> {
    let mut decoder_a = decoder(false)?;
    let mut bytes = vec![0; len];
    let status = decoder_a
        .decompress(stream, &mut bytes, FlushDecompress::Finish)
        .ok()?;
    let produced = decoder_a.total_out() as usize;
    if status != Status::StreamEnd
        || produced == 0
        || produced >= len
        || stream.len().checked_sub(decoder_a.total_in() as usize)? > usize::from(shift != 0)
    {
        return None;
    }
    // Equal bytes come from literals. Unequal bytes encode an exact 15-bit
    // history slot: the first supplies the low byte, XOR supplies the high
    // seven bits with bit 7 set. LZ77 preserves both through overlapping copies.
    let mut decoder_b = decoder(true)?;
    let mut buf = vec![0; PROBE];
    let start = len - produced;
    let mut erased = Vec::new();
    loop {
        let at = decoder_b.total_out() as usize;
        let src = stream.get(decoder_b.total_in() as usize..)?;
        let status = decoder_b
            .decompress(src, &mut buf, FlushDecompress::None)
            .ok()?;
        let end = decoder_b.total_out() as usize;
        let chunk = bytes.get(at..end)?;
        if let Some(diff) = chunk.iter().zip(&buf).rposition(|(a, b)| a != b) {
            erased.resize(start + at + diff + 1, 0);
            for (i, (&a, &b)) in chunk[..=diff].iter().zip(&buf).enumerate() {
                if a != b {
                    let slot = usize::from(a) | (usize::from((a ^ b) & 0x7f) << 8);
                    if a ^ b < 0x80 || start + slot < WINDOW {
                        return None;
                    }
                    erased[start + at + i] = (slot + 1) as u16;
                }
            }
        }
        if status == Status::StreamEnd {
            break;
        }
        if at == end {
            return None;
        }
    }
    if decoder_b.total_out() != decoder_a.total_out()
        || decoder_b.total_in() != decoder_a.total_in()
        || len.checked_sub(start.max(erased.len()))? < PROBE
    {
        return None;
    }
    bytes.copy_within(0..produced, start);
    bytes[..start].fill(0);
    for (byte, &slot) in bytes.iter_mut().zip(&erased) {
        if slot != 0 {
            *byte = 0;
        }
    }
    Some(Inflated {
        bytes,
        start,
        erased,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    #[test]
    fn history_dependence_propagates_beyond_the_first_copy() {
        let dictionary = b"abcde0123456789uvwxyz";
        let mut original = dictionary.repeat(1024);
        let split = original.len();
        original.extend_from_slice(&[0x7b; 100_000]);
        let mut compressor = Compress::new(Compression::best(), false);
        compressor.set_dictionary(dictionary).unwrap();
        let mut stream = Vec::with_capacity(original.len());
        let status = compressor
            .compress_vec(&original, &mut stream, FlushCompress::Finish)
            .unwrap();
        assert_eq!(status, Status::StreamEnd);
        let omitted = 188;
        let decoded = independent_tail(&stream, original.len() + omitted, 0).unwrap();
        assert_eq!(decoded.start, omitted);
        assert!(decoded.erased.len() > omitted + dictionary.len() * 2);
        for (at, &slot) in decoded.erased.iter().enumerate().skip(omitted) {
            if slot != 0 {
                let index = usize::from(slot) - 1 + dictionary.len() - WINDOW;
                assert_eq!(dictionary[index], original[at - omitted]);
                assert_eq!(decoded.bytes[at], 0);
            }
        }
        assert!(decoded.erased[omitted..].iter().any(|&v| v != 0));
        assert_eq!(&decoded.bytes[omitted + split..], &original[split..]);
    }

    #[test]
    fn rejects_stream_fragments_with_extra_input_or_wrong_length() {
        let mut compressor = Compress::new(Compression::best(), false);
        let raw = vec![0x15; PROBE + 5];
        let mut stream = Vec::with_capacity(raw.len());
        compressor
            .compress_vec(&raw, &mut stream, FlushCompress::Finish)
            .unwrap();
        assert!(independent_tail(&stream, raw.len() - 1, 0).is_none());
        stream.push(0);
        assert!(independent_tail(&stream, raw.len() + 5, 0).is_none());
        stream.extend_from_slice(&[0; 3]);
        assert!(independent_tail(&stream, raw.len() + 5, 0).is_none());
    }
}
