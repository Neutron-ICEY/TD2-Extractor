# td2-audio

Inspect a WEM or BNK in memory and convert supported audio to WAV or FLAC. The crate only reads the bytes provided by its caller.

| Input | Supported layouts |
| --- | --- |
| RIFF/WAVE PCM | `0x0001`, Wwise's 24-byte `0xfffe` variant and WAVEFORMATEXTENSIBLE with the PCM subtype GUID. Integer samples can be 8, 16, 24 or 32 bits. |
| Wwise Vorbis | `0xffff` with a 66-byte `fmt ` chunk, 16-bit packet lengths, external codebooks, a short initial packet, short and long modes, floor 1, residue 1 or stereo residue 2, and a single submap. Output is 16-bit PCM. |
| Wwise BNK | The reader recognizes `BKHD`, validates `DIDX` records against `DATA` and reports the embedded media count. Save a bank as raw data. It cannot be converted as a single audio clip. |

## API and limits

- `probe` validates the container, format, Vorbis setup and packet boundaries. Its `AudioInfo` reports sample frames per channel in `sample_count` and rounds `duration_ms` down. For Vorbis, `bits_per_sample` describes the decoded output. A positive `can_decode` means the layout and size checks passed. Synthesis may still detect damaged packets.
- `decode` returns interleaved little-endian PCM in file channel order. Eight-bit PCM uses an unsigned bias. Higher bit depths use signed integers.
- `encode` and `encode_with_cancel` produce WAV or FLAC. The cancellable path polls between blocks, packets and FLAC frames and discards incomplete output on cancellation.
- The encoder supports one to six channels and retains the sample rate and recognized channel mask. Multichannel WAV uses WAVEFORMATEXTENSIBLE. FLAC can store `WAVEFORMATEXTENSIBLE_CHANNEL_MASK` to identify channels such as LFE in a 2.1 mix. Some players ignore this tag.
- Input is limited to 512 MiB and decoded PCM to 256 MiB. Input, decoded samples and encoded output may coexist in memory. Errors include `unsupported_audio_codec`, `audio_invalid`, `audio_truncated`, `audio_limit` and `cancelled`.
- Output preserves sample values and omits RIFF loop points, markers and other ancillary metadata. FLAC stores decoded PCM losslessly. It cannot recover information lost during Vorbis compression.

## Codec behavior

The reader reconstructs the codebooks, setup and packets described in [Vorbis I](https://xiph.org/vorbis/doc/Vorbis_I_spec.html) and uses Lewton for decoding. The compact Wwise fields and timing were checked against static samples. Validation covers the setup FNV-1 hash, codebook and mapping references, adjacent block timing, frame counts and expanded codebook size.

The first short packet primes the overlap window and is then decoded as the first output packet. An independent Xiph decoding experiment informed this compatibility choice. Unverified long-packet starts are rejected. Output is trimmed to the declared frame count. The decoder multiplies floating-point samples by 32,768, rounds ties to even and saturates to the signed 16-bit range.

FLAC output follows [RFC 9639](https://www.rfc-editor.org/rfc/rfc9639.html) with independent channels, fixed blocking, fixed predictors of orders 0 through 4 and Rice coding. Constant and verbatim subframes are selected when appropriate. Each stream carries header CRC-8, frame CRC-16 and the STREAMINFO MD5 of PCM samples.

## Codebooks and tests

The source distribution includes `crates/td2-audio/xiph.py` and the 598 generated codebooks in `src/books.rs` under the [Xiph.Org BSD three-clause license](XIPH-LICENSE.txt). The generator reads an unmodified, unpacked [libvorbis 1.3.7 release](https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.xz) with SHA-256 `b33cc4934322bcbf6efcbacf49e3ca01aadbea4114ec9589d1b1e9d20f72954b`. It verifies three headers and preserves declaration order across floor, uncoupled and stereo books.

Run `cargo test -p td2-audio --locked` from the workspace root. Tests generate their own fixtures. Normal builds use the checked-in tables and require no Python, C compiler or external audio utilities. To verify those tables with Python 3.10 or newer, replace the example directory with the unpacked source path. Omitting `--check` regenerates the Rust file.

```powershell
py -3 crates/td2-audio/xiph.py .\libvorbis-1.3.7 --check
```
