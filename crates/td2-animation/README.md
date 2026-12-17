# td2-animation

Decode one in-memory TD2 ANIM clip into local translation, rotation and scale tracks for the main skeleton and independent parts. The decoder reads only the supplied bytes. Support depends on both the file version and the track encoding.

| ANIM version | Encoding | Supported layout |
| --- | --- | --- |
| 7 | `TRFO` | Single static frame with the observed position order, identity rotation and unit scale. |
| 10, 12 | `1/0/1` | Shared-exponent vectors and four signed fixed-point rotation components. |
| 13, 14 | `0/0/1` | Single-precision translation vectors and quaternions. |
| 13, 14, 15, 17 | `1/2/1` | Shared-exponent vectors and three 15-bit rotation components. Two bits identify the omitted largest component. |
| 17 | `2/5/2` | Uniformly sampled ACL v5 with variable-width drop-W rotations, vectors, optional scales, single or multiple segments, defaults and constants. |

## Tracks and timing

- `parse` and `parse_with_cancel` return `Result<Animation, Error>`. A cancelled, truncated, invalid, oversized or unsupported clip produces no partial animation. Use `Error::code` to distinguish `cancelled`, `invalid_animation`, `animation_limit`, `unsupported_animation` and `animation_mismatch`.
- `Animation.frame_count` counts samples, `frame_rate` is in frames per second and `duration` is in seconds. The reader checks the number of frame intervals against the duration. `time(i)` divides the zero-based frame index by the source rate and uses the declared duration at the end. This avoids accumulating rounding errors across long clips.
- Each `Track` stores `translations`, `rotations` and `scales` in local source coordinates. A channel has zero values when absent, one when constant, or one per frame. Constant clips retain their duration. The reader normalizes XYZW quaternions and keeps signs continuous between adjacent frames.
- `Animation::bind` takes bone names and direct parent indices and returns model indices in main-track order. Names are case-sensitive. Roots and immediate parents must match. The model can contain extra bones. Missing or duplicated names and changed parents fail the check. Compatible hierarchies can still have different proportions.
- `part_tracks` holds independent `PART` groups on the same timeline. Parent indices are local to each group. `attachment` and `labels` retain metadata without attaching nodes or opening other resources. The reader counts IK effectors, IK curves and marker groups. Marker groups have names in v17 and lack them in v15. Nonempty `EVCH` sections, runtime IK, event playback and animation graph blending are unsupported.

## Limits and validation

Inputs are limited to 64 MiB, 4,096 nodes per group, 256 ancillary groups and 1,000,000 frames. The combined node count across all groups multiplied by the frame count must fit within 4,194,304 samples.

The reader checks section lengths, hierarchy order, names, channel indices, finite values, timing, marker bounds and the end of the stream. ACL checks include FNV-1a, segment tables and bit counts. Range expansion and quaternion reconstruction use double precision before conversion to single precision.

## References and tests

Container layouts and early variable-length fields were checked against static files, clip timing and corresponding models. The ACL reader is an independent Rust implementation based on the [Animation Compression Library v1.3.5](https://github.com/nfrechette/acl/tree/v1.3.5) descriptions of [compressed clips](https://github.com/nfrechette/acl/blob/v1.3.5/includes/acl/core/compressed_clip.h), [track types](https://github.com/nfrechette/acl/blob/v1.3.5/includes/acl/core/track_types.h) and [algorithm versions](https://github.com/nfrechette/acl/blob/v1.3.5/includes/acl/core/algorithm_versions.h). Nicholas Frechette and the ACL contributors publish that project under the [MIT license](https://github.com/nfrechette/acl/blob/v1.3.5/LICENSE). This crate needs no ACL runtime or C++ build step.

Run `cargo test -p td2-animation --locked` from the workspace root. Synthetic tests cover long clips, independent parts, raw and compressed tracks, bit and segment boundaries, mismatches and damaged inputs. Matching models support the interpretation of constant scales in earlier encodings. Animated scales in those encodings have synthetic coverage only. In-game playback remains unverified.
