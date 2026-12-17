# td2-model

`parse` reads a complete MMB byte slice and returns the skeleton and all stored levels of detail (LODs). It needs no game process, filesystem access or network connection. `parse_with_cancel` checks for cancellation while reading bones, meshes, vertices and indices. Errors and cancellation discard the partial model.

## Geometry and materials

- `Model.meshes` follows source mesh order, then the stored level order within each mesh. `Mesh.lod` starts at zero for the most detailed level. Meshes may have different level counts. The reader keeps identically named nodes separate and leaves runtime LOD selection to the caller.
- Positions, normals and triangle winding retain the source coordinate convention. Normals are normalized. A missing normal declaration or any zero direction leaves the whole level's normal channel empty. Other attributes and triangles remain intact. Non-finite components are errors.
- Indices address vertices in the same level. UVs retain all supported channels, including negative and tiled values. The V coordinate is unchanged.
- `colors` keeps the four source bytes and channel order of each kind 8 attribute. These channels may contain masks. The reader applies no color conversion and makes no assumptions about shader inputs. Kind 5 contributes its known width to the stride without emitting tangents or inferring handedness.
- `Mesh.name` identifies a mesh for an external graph resolver. The observed MMB layouts contain no identifiable direct material path, so `material` starts empty. Resolve bindings from graph nodes and their references separately.

## Skeleton and skinning

`Bone` holds parent-relative translation, rotation and scale. Parents precede children. A root's `parent` is `None`. Rotations use normalized XYZW quaternions. Matrices are column-major and act on column vectors. The bone rest pose can differ from the mesh bind pose.

`Mesh.palette` pairs each model bone index with that mesh's original inverse bind matrix. All levels of a mesh share one palette. The same bone may use different matrices across meshes, so use the current mesh's palette for skinning. `Bone.inverse_bind` gives the first matrix seen for that bone. For unreferenced bones it is the inverse accumulated rest transform.

`Mesh.joints` already indexes `Model.bones`. Do not remap it through the palette. Each skinned vertex has one to four active influences. A single influence has weight 1. Quantized weights must sum to 255 and are divided by 255 on decode. Inactive lanes in the eight-element joint and weight arrays are zero. Unskinned meshes have empty joint and weight vectors.

## Supported layouts

Static MMB samples cover v9 through v12. Their little-endian headers share a signature, version, base block length and bone count at byte offset 8. Each mesh has its own vertex declaration, palette, level records and stream descriptions. Absolute file offsets and relative offsets within the mesh buffer are checked against each other, along with alignment, level totals and file bounds.

| Version | Bytes per level | Interpretation |
| --- | ---: | --- |
| 9 | 36 | The second word is unresolved. The reader uses the independent byte offset. |
| 10 | 36 | The vertex element offset must agree with the byte offset. |
| 11 | 40 | The reader also consumes a trailing float. |
| 12 | 36 | The vertex element offset is absent. A counted float list follows the level table. |

| Data | Supported declarations |
| --- | --- |
| Primary positions | Format 11 uses three signed 16-bit components multiplied by a positive fourth scale and divided by 32,767. Format 6 stores three floats. |
| Primary joints and weights | Format 15 stores four local byte indices. A single influence needs no weight stream. Multiple influences use four byte weights in format 14. |
| Secondary normals | Signed bytes in format 61, unsigned bytes in format 14 or three floats in format 6. |
| Secondary UVs | Format 19 uses signed 16-bit pairs with per-channel divisors. Format 8 stores float pairs with a zero divisor field. A mesh may mix both layouts. |
| Secondary vertex colors | One to three consecutive four-byte sets in format 14. |
| Indices | Type 0 uses `u16`. Type 1 uses `u32` and has specification and synthetic test coverage. Local samples contained only `u16` indices. |

## Limits and errors

A file can contain up to 256 MiB, 4,096 bones and 4,096 source meshes. The combined limits across levels are 2 million vertices and 12 million indices. A mesh supports up to eight levels, 32 attribute declarations and eight consecutive UV channels. Names are limited to 1,024 bytes. The input and decoded model can coexist in memory.

Unknown versions, unsupported attributes and unsupported transforms return `model_unsupported`. Other codes are `model_invalid`, `model_truncated`, `model_limit` and `cancelled`.

## References and tests

[Section 5.2 of the community specification](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L191-L217) by Starodubysko describes attribute types and bone records under the [MIT license](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/LICENSE). The [author's test scope](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/README.md#L7-L11) covers a different Snowdrop title. The independent TD2 implementation derives version differences, LOD and dual-stream layouts, palette order and UV divisors from static observations. Resource coverage and in-game rendering remain unverified beyond those checks.

Run `cargo test --locked -p td2-model` from the workspace root. Synthetic tests cover multiple versions, reversed hierarchy storage, per-mesh inverse bind differences, vertex colors, mixed UV formats, malformed input and cancellation.
