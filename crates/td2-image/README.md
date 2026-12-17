# td2-image

CPU-only image conversion for complete in-memory texture entries. The crate has no
archive, filesystem, GPU, or platform-specific API dependencies. If an archive
stores a header separately, prepend exactly its declared bytes to the decoded
chunks in their original order. Do not include the table's length or unused
record space.

## API

```rust
use td2_image::{OutputFormat, Surface, TextureError, decode, encode, probe};

fn preview_and_png(entry: &[u8]) -> Result<Vec<u8>, TextureError> {
    let info = probe(entry)?;
    let at = Surface::default();
    let preview = decode(entry, at)?;
    assert_eq!((preview.width, preview.height), (info.width, info.height));
    encode(entry, OutputFormat::Png, at)
}
```

- `probe` validates the header, layout and payload length without expanding the
  pixels. `can_decode` indicates whether a raster decoder exists for the format.
  `trailing_bytes` reports data beyond the declared DDS surfaces.
- `decode` returns tightly packed RGBA8 in source scanline order. There is no
  vertical flip. `Rgba::write_png` writes an existing preview as an 8-bit PNG.
- `encode` returns a file in memory. The default surface selects mip 0 (largest),
  layer 0, depth slice 0. All indices are zero-based. Cube arrays flatten to
  consecutive faces in +X, −X, +Y, −Y, +Z, −Z order, with absent faces skipped
  for partial legacy cubes. The valid volume depth shrinks with the mip level.
- `encode_strip(entry, format, mip)` stacks all stored layers, faces or volume
  slices at one mip from top to bottom in index order. The corresponding CLI
  flag is `--stack`. It cannot be combined with a layer or depth selection.
  No face rotation, mirroring or reprojection is performed.

| Output | Selection and precision |
| --- | --- |
| DDS | All surfaces. Only the default selection is accepted. Native DDS bytes, including trailing bytes, are preserved. A recognized outer prefix is removed. STF becomes a DX10 DDS with reordered mips and unchanged pixel blocks. |
| PNG | A surface or strip. 8 bits per component for the decoder's 8-bit formats, otherwise 16 bits. |
| TIFF | A surface or strip. Unsigned 8-bit, unsigned 16-bit or 32-bit float according to decoder precision. The alpha sample is tagged as unassociated. |
| TGA | A surface or strip. Uncompressed, 8 bits per component with alpha. |

The DDS sRGB flag is reported in metadata. Encoding keeps the numeric values in
their existing transfer space without applying gamma, tone mapping or an ICC
profile. Floating-point values outside [0, 1] are clipped for integer raster
outputs. Use floating-point TIFF or DDS for HDR. Explicit premultiplied alpha is
converted to straight alpha for raster output.

## Channels and rounding

- [Legacy DDS masks](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-pixelformat)
  determine channel order. For example, a 24-bit pixel with red mask `0xff0000`
  and blue mask `0xff` has blue in the first byte of a little-endian scanline.
  L8 and L16 luminance expand to grey RGB. L8A8 adds the independent alpha byte.
  PNG and TIFF retain all 16 bits of L16. The 8-bit preview rounds the value
  divided by 257.
- Typed R8, R16 and R32 scalar data, including legacy FourCC 114, populate the
  red channel. Green and blue default to zero and alpha to one, following
  [Direct3D 11.3 §19.1.3.3](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm).
  For mask editing, BC4 displays the single stored value as grey. BC5 displays
  its two components without reconstructing a normal. Signed normalized values
  map to the unsigned display range, so the absent blue component in BC5 maps
  to 0 for UNORM and 128 for SNORM in 8-bit output.
- BC1 uses the CPU decoder's nearest 8-bit representation of the normalized
  RGB565 palette from [Khronos Data Format 1.4 §18](https://registry.khronos.org/DataFormat/specs/1.4/dataformat.1.4.html).
  Synthetic tests cover all per-channel endpoints, modes and selectors with
  a maximum half-step rounding error. [Direct3D 11.3 §§19.5.2–19.5.6](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm)
  defines a separate reference that replicates high bits before interpolation.
  For example, a 5-bit value of 3 rounds to 25 here and expands to 24 by bit
  replication. The Direct3D hardware error bound depends on the endpoints in
  each block. It cannot be applied as one global threshold between two images.
  This tool makes no claim of exact GPU emulation or hardware conformance.

## Inputs and limits

- Legacy DDS and DX10 DDS support 2D images, mip chains, arrays, cubemaps, and
  volume slices. Formats include BC1 through BC7, signed BC4/5, both BC6H
  variants, RGB/BGR, RGBA/BGRA, luminance and floating-point surfaces. See the
  [decoder format list](https://docs.rs/dds/0.2.0/dds/enum.Format.html).
  A known byte layout may still lack a raster interpretation, such as a
  DXGI integer texture. Such entries can be exported as DDS.
- A valid DDS beginning at byte 32 is accepted. Proprietary prefixes requiring
  bit shifts or another transformation of the inner header are unsupported.
  A legacy depth field with the depth flag and missing volume capability is
  accepted when the volume length matches exactly. Padded uncompressed rows
  require an explicit pitch and a single surface.
- STF version 2 support follows the community specification for 76-byte headers,
  packed descriptors, smallest-first mip storage and alignment of large levels.
  The supported cases are single images and volumes. STF arrays, cube layouts,
  unknown format identifiers and unexplained data after the mips are rejected.
  STF coverage is based on synthetic fixtures. It is independent of validation
  of native DDS entries.
- The assembled input limit is 512 MiB. Each dimension and the declared array
  count must fit in 65,535. This also applies to the full height of a strip.
  A selected raster, including the entire strip, may occupy at most 256 MiB,
  sufficient for an 8192 × 8192 RGBA8 surface. The input, encoded output,
  codec working space and row repacking may coexist with this buffer.
  Select a smaller mip when a high-precision raster exceeds the limit.
- Stable error codes are `image_unsupported`, `image_invalid`, `image_truncated`,
  `image_limit` and `image_codec`. A complete entry is required even if only the
  first surface will be decoded.

## Validation and references

Run `cargo test -p td2-image` from the workspace. Tests build synthetic inputs in
memory and check pixel values, channel order, transparency, high precision,
surface selection, DDS block preservation and malformed layouts.

- [Microsoft DDS header](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-header)
  and [DX10 extension](https://learn.microsoft.com/en-us/windows/win32/direct3ddds/dds-header-dxt10)
- [Starodubysko's STF v2 texture specification, section 5.1](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L166-L189)
- [dds](https://docs.rs/dds/0.2.0/dds/), [image](https://docs.rs/image/0.25.10/image/)
  and [tiff](https://docs.rs/tiff/0.11.3/tiff/)

The crate is MIT-licensed. Dependency licenses remain in force, including
Apache-2.0 for the transitive `astc-decode` library. Retain applicable notices
when distributing binaries.
