# td2-archive

Read-only Rust library for WEST v37 directories and BERG packages. Each invocation opens one explicit table of contents. A main directory and a streaming directory have independent name trees and package numbers.

## Reading an archive

1. `Archive::open` reads the directory metadata and hashes the TOC, without expanding its tree. A nonempty package slot is considered installed when the expected ordinary file and length match. Missing language packs are counted separately within the missing total.
2. `Archive::scan` expands the directory and visits entries in increasing `locator` order. The callback returns `false` to stop. For a persistent index, publish its records only after a successful scan and store the TOC digest and package inventory alongside them. A locator is an offset in the inflated directory and is scoped to that directory.
3. `Archive::write_to` takes a previously scanned entry, rechecks descriptor totals and package bounds, then writes its embedded header and all chunks in order. Discard incomplete output on any error. Package header checks happen when opening the package. Each decoded page uses at most 64 KiB of output space. A cancellation callback is checked before output and again for each page.

`Entry.available` indicates package presence. `stored_size` sums bytes in packages. `decoded_size` includes the embedded header. Treat archive paths as untrusted input and validate them separately before use on a filesystem.

`Chunk::page_count()` includes implicit pages and verbatim data. A marked chunk can contain both stored and compressed pages. `Chunk::unsupported_page_indices()` yields zero-based indices of its marked compressed pages, and `Entry::unsupported_page_count()` counts them across all chunks. `Entry::unsupported()` is a quick check for scanned entries. These helpers report the intrinsic requirement for parameters, regardless of the current configuration. Without parameters, a marked compressed page takes priority over a missing package. Both checks run before writing any header or data. Every chunk depends on its referenced package, including a zero-length chunk. A file with no chunks has no package dependency. An unsupported codec in an otherwise ordinary page can still produce `unsupported_encoding` during decoding.

## Optional v37 parameters

`Archive::open` keeps the unconfigured behavior. For data you are authorized to process, create `V37Parameters::new(&key, &iv)` with a 24-byte key and 16-byte IV supplied by the caller. Pass a reference to `Archive::open_with_parameters`. `Archive::open_related` shares those inputs with a reference directory and rejects encoded references without them. Always require a complete scan for a reference.

- `has_parameters()` reports whether inputs were supplied. A clone shares one allocation, cleared when its last owner drops. Callers must clear their own input buffers. The parameter type has no debug or serialization interface. These inputs and their fingerprints are absent from scan metadata and index records.
- The two-byte zlib header check selects a single path. Recognizable zlib data goes to the ordinary decoder unchanged. An encoded TOC with supplied inputs must pass a bounded full-stream decode and a rooted scan. Failure never starts suffix recovery or a second transform. A coincidental zlib prefix on encoded data can therefore cause rejection.
- The [community v37 description](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L58-L108) assigns AES-192-OFB to the first 256 bytes of a buffer, or the entire buffer if shorter. The TOC buffer begins at its compressed payload. Only the prefix is transformed before zlib expansion. The reader requires the expected source SHA-256, zlib end marker, Adler-32 check, exact input consumption and exact output length. A complete scan must also traverse the trie from zero through its end.
- To reopen an index already built from a complete scan of the same TOC, call `verify_parameters()` or `verify_parameters_with_cancel(&cancelled)` after matching the source digest. On a configured encoded TOC these stream the entire payload through the same checks with bounded scratch buffers. They skip the trie and never read package data. On plaintext or unconfigured input they are no-ops. A successful check says nothing about individual pages.
- For [v37 descriptors](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L136-L162), bit `0x20` records a stored size and bit `0x40` marks the chunk. The marker does not suppress a page table. Above 64 KiB the table gives one little-endian 16-bit size for each 64 KiB of output, including the final partial page. A zero or equal size denotes a verbatim page. Only marked compressed pages use the prefix transform. Each such page starts from the configured IV, independently of the TOC, prior pages and earlier reads. The decoder must consume the full compressed page and fill its expected output.
- `ParameterMismatch` means that the configured TOC or a marked page did not validate. Possible causes include incorrect inputs, damage and unsupported marked formats. There is no verified page authenticator. Valid-looking output cannot establish authenticity. [lztans 0.1.1](https://github.com/patodois/lztans/blob/v0.1.1/README.md#L3-L30) supports Kraken, Mermaid/Selkie and Leviathan. It rejects LZNA, BitKnit and blocks carrying the checksum flag.

### Evidence and limits

The [MIT-licensed specification](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/LICENSE) is by Starodubysko. Its [v0.1.0 usage notes](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/README.md#L7-L30) report testing only with *Avatar: Frontiers of Pandora*. Sharing a v37 parameter pair across the TOC and pages and resetting OFB per page are interpretations of the documented dispatch and extraction order. The configured TD2 path has synthetic coverage only. No title-specific parameters or compatible game samples are supplied.

Tests include public [NIST SP 800-38A, Appendix F.4.3–4](https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-38a.pdf#page=60) vectors, short and long prefixes, multiple marked pages mixed with raw and ordinary pages, changed inputs, checksum errors, cancellation and rejection of a recoverable suffix on configured failure. The `synthesis` feature provides `write_v37_fixture` for test-only inputs. It accepts separate synthetic TOC and page parameters to exercise these failures independently.

## Complete and partial directories

A regular zlib stream must pass its checksum, declared size and end-of-stream checks. Only an encoded layout opened without parameters uses suffix recovery. The reader skips the first 256 compressed bytes and the Adler-32 trailer. It probes for non-final dynamic DEFLATE blocks in the next 64 KiB at all eight bit alignments, with up to 2,048 trials and four full expansions. Both decoders must reach the same end and produce the same length, with at least 64 KiB of history-independent output at the end.

DEFLATE can copy bytes from the missing 32 KiB history. Two synthetic histories identify the exact source of each dependent byte. At slot `i`, the first history holds `a = i & 255` and the second holds `a XOR (128 | (i >> 8))`. Equal outputs originate from available data. An unequal pair identifies one history slot through any number of chained or overlapping copies. All occurrences of a slot must agree. The pair alone reveals nothing about its original value.

### Choosing a boundary

An initial candidate must begin at a visible split with an original absolute pointer. An unattached segment or leaf cannot establish the start of a recovered tree. The first probe requires 1,024 consecutive complete descriptors and at least 512 exact branch boundaries. The reader then checks the first split's left endpoint and walks the remaining trees to the end. If necessary it retries in the history-independent region.

In the observed v37 tries, the last path on the left either ends at the split depth or has a smaller symbol there. The first path on the right has the split key at that depth. This is an empirical layout assumption. Earlier subtrees are considered only when the initial traversal has at least 512 comparable right symbols and no observed contradiction on either side. An unavailable root still leaves every recovered path relative to its local subtree.

### Resolving earlier subtrees

- A fully traversed left child fixes its right sibling's offset. All visible and previously resolved pointer bytes must agree. An enclosing range and the surviving low bytes can also fix higher digits. A split spanning the initial boundary must agree with independently traversed suffix-tree endpoints.
- For a missing header selector, the reader tests all four index widths against a visible split bounding a single left-hand file with a fully readable following descriptor. Two or more aligned witnesses for the same history slot must support the unique width. This establishes only the low two bits.
- A bounded lookahead retains possible segments of 1 to 31 symbols, splits and leaves. It checks known character roles, pointer ranges, descriptor lengths and package bounds. A segment length must survive uniquely, allowing for every candidate endpoint in a partial pointer range of up to 256 positions. Separate bounded occurrences of the same tag may narrow the possibilities by intersection. Each contributing site must be revisited with its original bounds. Unresolved alternatives, conflicting evidence and exhausted probe budgets cannot supply a value.
- An ambiguous child can be skipped only if an earlier split establishes its far boundary. The low pointer byte must be original, and the other bytes must already be fixed. Visible leading right-hand symbols must match the split key. An unresolved symbol requires another enclosing bound and can veto a proposed value. Skipped interiors and rejected leaves cannot supply split-key or endpoint inferences. A known leaf with missing required fields is withheld when its extent can be established.
- The search favors candidates retaining more readable leaves. It replays proposed starts from the original suffix evidence, checks that earlier node roles and branch closures survive, and requires a stable result. The final recovered traversal runs through the end with new deductions disabled before calling the visitor.

The anchor search and earlier extension each cover up to 1 MiB. Overlapping candidate walks share a budget of 32 × 1,024 × 1,024 work units per search stage. Structural lookahead is four levels deep. Paths are limited to 4,096 symbols with at most 1,024 pending splits. These limits can omit otherwise readable records. Local structural checks cannot authenticate the original stream, restore an omitted ancestor or establish how many files are absent.

## Interpreting a scan

| Field | Meaning |
| --- | --- |
| `ScanReport.complete` | Traversal finished from a verified root. |
| `recovered` | The reader used an independently readable suffix. The whole-stream checksum is unavailable. |
| `entries` | Number of entries sent to the visitor. Counts stop when the visitor returns `false`. |
| `skipped_bytes` | Omitted prefix length in the inflated TOC. |
| `skipped_subtree_bytes` | Bytes skipped inside the recovered region, separate from the prefix. |
| `skipped_subtrees` | Pending subtrees omitted. One skipped interval can cover several pending descendants. |
| `rejected_entries` | Located leaves withheld because required fields remain unresolved. Leaves inside skipped intervals are never counted here. |
| `partial_descriptors` | Emitted entries with `descriptor_partial`. An opaque word was unavailable or only the selector width was established. |
| `inferred_descriptors` | Emitted entries with `descriptor_inferred`. At least one field needed to read the entry follows from structural constraints. |

The descriptor counts can overlap. Neither describes the confidence of a file name. `Entry.path_complete` records whether the root is present. `path_gaps` and `path_inferred` are disjoint, zero-based symbol positions within `path`. Positions in `path_inferred` contain symbols resolved by tree constraints and shared history slots. Only positions in `path_gaps` use `?` as an unknown symbol. A literal question mark is possible. Use the TOC-scoped locator for stable selection. Similar names in another archive cannot establish missing bytes.

## Format evidence

The [community SDF specification](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md) describes the v37 section layout, trie, variable-width fields, page markers and package convention. The reader was implemented independently from those descriptions and static archive observations. [RFC 1950](https://www.rfc-editor.org/rfc/rfc1950.html) and [RFC 1951](https://www.rfc-editor.org/rfc/rfc1951.html) define zlib framing and DEFLATE. The [lztans decoder](https://github.com/patodois/lztans/blob/v0.1.1/README.md) handles ordinary compressed pages. See the workspace [dependency inventory](../../THIRD_PARTY.md).

The following interpretation is specific to the observed v37 layouts.

- The first package metadata column holds file lengths indexed by package ID. Zero lengths denote unoccupied slots. A locale suffix can be resolved from the fixed-width tags.
- A signed single-package streaming directory can retain a 60-byte opaque field with the locale flag clear. The total section lengths determine whether that field is present. Such leaves retain a header selector even with an empty embedded header table.
- Embedded headers must be trimmed to their declared lengths. Trailing record bytes may be nonzero. Empty chunks may explicitly use an offset of zero. The trailing chunk word has no verified checksum interpretation here.

The included tests build synthetic data locally. Run `cargo test --locked -p td2-archive --all-features`. The optional `synthesis` feature exposes the fixture builder for downstream tests.
