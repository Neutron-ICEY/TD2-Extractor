# td2-bv2

Read a single in-memory resource as a typed value tree. The parser only
examines the supplied bytes. It never opens a path, follows an include,
loads a parent, or executes a script.

## API

```rust
use td2_bv2::{Value, parse};

let data = br#"{ textures = { { name = "Color", value = F"demo/a.dds" } } }"#;
let doc = parse(data)?;
assert_eq!(doc.resource_paths(), ["demo/a.dds"]);
assert_eq!(doc.checked_texture_slots()?[0].slot, "Color");
assert!(matches!(doc.root.get("textures"), Some(Value::Table(_))));
let mut text = Vec::new();
doc.write_text(&mut text)?;
assert_eq!(text, data);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`Document` implements `serde::Serialize`. The JSON representation includes
`format`, `root` and either `binary` or `source`. Each value carries a `type`.
Tables have zero-based positional `items` and ordered `fields` with typed
keys. Null positions, sparse numeric keys and duplicate fields are kept.
`Value::get` returns the first matching textual key.

`resource_ids()` lists typed 128-bit identifiers, including keys and
declaration attributes. `resource_paths()` lists nonempty file values,
includes and candidate paths in ordinary strings or symbols. It uses a
filename-extension heuristic for those candidates. Both methods keep
repeated references and traverse positional items before keyed fields.
They do not search inside quoted code or localization records. Resolve and
validate all references separately.

## Formats and evidence

- Version 4 BV2 uses the low two prefix bits for compact integer widths.
  The alternative BVM layout uses the high two bits and has synthetic
  test coverage only. A different version or an unrecognized slot fails
  explicitly. Use the original resource for byte-exact archival.
- The binary interpretation was inferred from static data. Counts and
  string descriptors are unsigned. The root and value words use signed
  6, 14, 30 or 32-bit payloads. `binary` includes the sign-extended bit
  patterns, original widths, string flags, slot tags and unused entries.
  Inline integers use an arithmetic shift. Inline floats retain the sign
  and 23 fraction bits with a six-bit exponent biased by 31. Vector floats
  use full IEEE 754 binary32 components.
- Each table stores item and field counts, then items, keys and values.
  Slot references must point backwards. The reader preserves one- and
  two-word out-of-line scalar payloads as `bits32` and `bits64` hex.
  Identifier words are rendered in order 1, 0, 3, 2. Tags 22 and 24
  retain distinct types. The slot flag remains available in the original
  tag. No object identity, field schema or runtime meaning is inferred.
- `juice` covers UTF-8 declarations, includes, arguments, attributes, base
  names, nested bodies and brace-delimited tables. It also reads layer
  data containing a header table, a NUL and adjacent body tables. Numeric
  tuples in tables are vectors. In line-oriented declarations a scalar
  field's last token is its value and earlier tokens are arguments.
  This is a syntax reader for a subset of the text formats.
- `write_text` emits a readable binary tree or preserves the text input,
  including comments, newlines, BOM and any layer separator. The binary
  rendering is intended for inspection. No recompiler is provided.

## Materials

`checked_texture_slots()` returns local bindings and rejects malformed
rows or ambiguous parent fields. Lowercase `textures` uses `name` and
`value`. Capitalized `Textures` uses `index` and `texture`, with the index
represented as a decimal string. Duplicate slots, empty names and empty
paths are preserved. An explicit null texture becomes an empty path in
the binding list and stays null in the tree. A missing path is an error.
`texture_slots()` is a best-effort view that skips malformed bindings.
`parent_material()` returns the direct `Parent` path when present.

## Bounds

The reader limits input to 32 MiB, individual strings or tokens to 1 MiB,
nested values to depth 28 and expanded nodes to 131,072. Binary data also
has limits of 262,144 strings, 262,144 slots, 2,097,152 words and 32 MiB
of expanded string content. Unknown tags, truncation, invalid indices,
non-finite numbers, trailing bytes, empty documents and over-limit data
return typed errors. The caller retains the original bytes.
