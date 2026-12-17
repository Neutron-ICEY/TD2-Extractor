# Path evidence

`path-evidence` compares known path suffixes in the current index with complete reference catalogs. Each result keeps the original `id`, `path`, `path_complete`, `path_gaps`, `path_inferred` and availability. Two files with identical contents can have different names. Use the original indexed ID for reads and exports. The comparison leaves the index, lookup rules and exported names unchanged.

## Query a catalog

Run [setup](../../README.md#command-line) first. By default, the tool searches `hunter/sdf_streaming/pc` under the installation. Repeated `--reference-toc` arguments replace discovery with explicit files. A reference needs no index. Choose trusted, complete catalogs from the same installation and game build.

```powershell
.\td2-extract.exe path-evidence --ext dds,mmaterial --limit 10
.\td2-extract.exe path-evidence --ext locpackbin --availability available
.\td2-extract.exe --json path-evidence --evidence masked --limit 5
.\td2-extract.exe path-evidence --candidate-prefix 'example/icons/' --limit 20
.\td2-extract.exe --json path-evidence --directory-hints --limit 0
```

The default session accepts complete plaintext references. Configured sessions require full decoding and validation for encoded references. Both modes reject references recovered only in part.

Ordinary filters apply to indexed entries. `--candidate-prefix` applies to proposed names. Filtering and pagination follow the evidence checks, so filtering out a competing name cannot remove an ambiguity. `--limit 0` still performs bounded anchor checks.

| `--evidence` | Basis | Interpretation |
| --- | --- | --- |
| `direct` | A complete name and an indexed suffix uniquely match each other and have the same logical size. | Check `reference.content` for byte comparison results. |
| `subtree` | Other matches in the same subtree support a common prefix. | The entry lacks its own direct match and may still be unreadable. |
| `masked` | Known symbols and gaps agree uniquely in both directions and all copies match in size and content. | The suggestion applies only to that entry. It cannot support a prefix or fill other gaps. |

## JSON results

- `result.toc_sha256` identifies the indexed TOC. `references` lists each complete reference digest and entry count. `subtrees` reports ambiguities, size differences, `anchors` and sampled `content_matches` for each prefix. The `examples` retain source IDs, reference paths, digests and reference IDs, plus the content hash for equal samples.
- `masked` summarizes gap comparisons and their budgets. `items[].candidate_path` holds a proposed name separately from the indexed path. A direct or masked `reference` identifies a representative TOC, locator and total `occurrences`.
- `equal` requires every copy to match. `different` clears the proposed name and retains the conflict on the page. `unavailable`, `budget` and `read_error` distinguish missing comparison data, exhausted budgets and failed reads. Pagination and `total` count catalog matches.

## Material declarations

`material_mask` appears only in material receipts. It is weaker than a `masked` match against independent copies. When normal resolution fails, the resolver can compare a declared relative DDS path with indexed gaps using normalized separators and case.

- Require an anchored prefix with independent content matches. Keep every visible character and match each recorded gap to one non-separator. The suffix must end in `.dds` or `?dds`. A missing extension classification alone does not rule out a candidate.
- Use ASCII paths containing a directory separator, at least 12 visible alphanumeric characters and at least four in the file stem. Gaps may cover at most one third of the suffix. Check ordering against intact neighbors. Conflicting or unverified reference evidence and an exhausted comparison budget cannot be overridden by a declaration.
- A declaration must select one eligible index entry. Distinct declarations in the same material chain may not compete for it. Repeated references share one output. Unselected materials are not scanned for additional declarations.
- `mask_evidence` reports the prefix, anchors, content matches and `dds_validated`. A true value requires a DDS header and successful texture parsing and conversion. It cannot establish the missing characters or original name. The exported texture uses the index ID.

## Evidence rules

Each comparison is built in memory against one immutable `Catalog`. Automatic discovery uses the local streaming installation convention. Explicit reference paths are read directly. Repeating the same file path adds no evidence. Each reference must have a complete, checksummed root and a different TOC digest from the indexed archive.

1. Use original, gap-free, unrooted suffixes containing a directory separator as anchors. Compare spelling and case exactly. Distinct complete names that share the same suffix, one name with multiple targets, and duplicate names inside one reference catalog are ambiguous. Repeated names across separate TOCs count as one path. Logical sizes include embedded headers. Length conflicts and ambiguous targets are withheld.
2. A subtree needs one prefix and two byte-equal samples with different path stems and different content digests. Copies of the same file cannot supply two independent anchors. Sampled mismatches, inconsistent ordering and competing prefixes prevent a suggestion. A later recovered subtree is reached by backtracking to an ancestor. Its hidden prefix must be a prefix of every earlier supported prefix. Reassembled path ranges must be strictly ordered. The cut may fall inside a component or at the very start of a name.
3. Name gaps are compared only after this prefix check. The original symbol count, all visible characters and ordering against neighboring names must agree. A question mark is a wildcard only at a recorded gap. An already occupied complete name still participates in ambiguity checks. A masked match requires equal logical sizes and a complete byte comparison against every occurrence. No candidate is propagated from a masked match.
4. A direct metadata match on the requested page gets an additional bounded byte comparison unless already sampled. The original availability flags are always retained. Both archives use the same session. A marked compressed page requires explicit configuration and successful decoding. Missing packages remain unavailable.

Comparison limits are 256 TOCs, 1,048,576 reference entries, 512 MiB for the combined on-disk TOCs and expanded directories, 256 MiB of reference names and 1,024 distinct names sharing one basename. Automatic discovery is depth limited. The raw suffix pass allows 67,108,864 comparisons. The gap pass allows 8,388,608 comparisons and discards all masked suggestions if it cannot finish. Sampling and each result page have separate limits of 128 pairs and 64 MiB of decoded data counting both sides, with 4 MiB per file. Insufficient samples withhold the prefix. Oversized, unavailable or unreadable pairs cannot establish a masked candidate.

### Optional directory hints

`--directory-hints` adds `result.directory_hints` without changing candidate counts, file names, lookups or export paths. The summary covers the whole catalog even with filters, an offset or `--limit 0`. The default omits this field and the extra sampling pass. A complete catalog or a comparison without a supported subtree returns no groups. Explicit references and configured sessions keep the same TOC validation rules.

1. Look for short ASCII masks with one visible dot, a partly known extension and at most one known parent component. Sample only siblings in the same subtree with distinct stems and the same extension mask. Skip missing or marked files even in a configured session. The source must contain just one eligible NUL-terminated relative directory string, 16 to 512 bytes long with at least four components. Each component can contain ASCII letters, digits, underscores or hyphens. Its final component must fit the source stem uniquely among the selected masks.
2. Require an existing supported prefix ending at a separator, followed by a matching indexed directory with two or more intact components, at least twelve visible letters or digits and at least one recorded gap. Compare the prefix exactly and the remaining visible symbols using ASCII case folding. A gap cannot stand for a separator. Ignore rows already verified by the file comparison. Require two distinct sibling references, each supported by two or more rows, in increasing directory order.
3. Each group preserves the source ID, zero-based logical byte offset, original directory spelling and indexed mask. `case_differences` counts entries requiring case folding. `remaining_gaps` groups entries by unknown symbols after that directory. Even a string with an exact case match can be stale or unused. It supplies no proof of the original file name or extension.
4. Allow up to 32 source masks, 2 MiB per file, 16 MiB of attempted reads and 8,388,608 target comparisons. Missing, oversized, unreadable or ambiguous sources are skipped. A total budget overrun, ambiguous target or order conflict withholds all groups. No source contents other than the matched directory strings are included.

Material export can use these candidates to match a declared dependency to a unique indexed entry. A known content conflict blocks export. Only the main index supplies the selected ID, resource bytes and output name. See [material receipts](../../README.md#material-bundles).

## Rust

```rust
use td2_core::{Catalog, Filter, Task, evidence::EvidenceQuery};

fn browse(catalog: &Catalog, task: &Task<'_>) -> td2_core::Result<()> {
    let comparison = catalog.path_evidence(&[], task)?;
    let first = comparison.search(&EvidenceQuery::default(), task)?;
    println!("{} matches", first.total);
    comparison.visit_candidates(&Filter::default(), task, |entry, path, level| {
        println!("@{:08x} {level:?} {path}", entry.locator);
        Ok(())
    })
}
```

Call `comparison.directory_hints(task)?` separately for the optional catalog-wide summary. Reuse `PathEvidence` for multiple queries. `visit_candidates` traverses metadata candidates in locator order without paginating or performing extra page-level byte checks. Construction-time checks still apply, including complete byte verification for every masked candidate. Return an error from the callback or cancel the task to stop. Rebuild the comparison after changing an archive.
