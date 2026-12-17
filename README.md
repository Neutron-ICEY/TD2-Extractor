# TD2 Extractor

**v0.6.0 · Experimental · Windows x64**

Browse, inspect and export assets from a local installation of *Tom Clancy's The Division 2*. TD2 Extractor reads WEST v37 catalogs and BERG packages offline. It never launches the game, attaches to a running process or contacts an online service.

[Desktop](#desktop) · [Command line](#command-line) · [JSON automation](#json-automation) · [Known limits](#known-limits) · [Build](#build-from-source) · [Rust API](#rust-api)

> **Unofficial project.** TD2 Extractor is independent of Ubisoft and Massive Entertainment. Neither company sponsors or endorses it. Use only files you are authorized to access. The project includes no game assets or game keys. **We do not provide parameters or help anyone obtain them.** Game content and trademarks belong to their respective owners. The software license grants no right to redistribute game content.

## Get started

Download `td2-extract-0.6.0-windows-x64.zip` from Releases and extract it outside the game folder. Both executables run independently. No installer, external runtime package or codec pack is required. The desktop app uses Windows fonts and requires an OpenGL driver.

| Asset | Output | CLI option |
| --- | --- | --- |
| [Raw files](crates/td2-archive/README.md) | Original logical bytes, including embedded headers | `--raw` |
| [Textures](crates/td2-image/README.md) | PNG, DDS, TIFF or TGA | `--image png` |
| [BV2 documents](crates/td2-bv2/README.md) | Readable text or typed JSON | `--decompile` or `--bv2-json` |
| [Materials](#material-bundles) | Resolved textures and a per-material manifest | `--material --image png` |
| [WEM audio](crates/td2-audio/README.md) | WAV or lossless FLAC from decoded PCM | `--sound wav` or `--sound flac` |
| [MMB models](crates/td2-model/README.md) | Meshes, skeletons and skinning in GLB or glTF | `--model glb` |
| [ANIM clips](crates/td2-animation/README.md) | Standalone or paired motion in GLB or glTF | `--animation gltf` |

### Desktop

1. Open `td2-gui.exe`. It finds the installation and prepares a local index. Use **Game Folder** to select the installation manually or **Open TOC** to open a specific `.sdftoc` file.
2. Press **Ctrl+F** and enter part of a path. Set **Extension** to `dds` and select **Available** to find textures. Click a row to preview it or copy its ID.
3. Check the rows to export. Choose a format, click **Browse** to select a local folder outside the game, then click **Export Selected**. **Keep Raw** also saves the original file.

Selections apply to the current page. A new search or page change clears them. Use **View Failures** to review any errors. Cancelling keeps completed files.

### Command line

Open PowerShell in the extracted folder. Run `setup` again after game updates. It creates, reuses or refreshes the index as needed. Use `doctor` for read-only diagnostics.

```powershell
.\td2-extract.exe doctor
.\td2-extract.exe setup
.\td2-extract.exe stats --summary
.\td2-extract.exe search --ext dds --availability available --limit 10
```

Replace `@0000002a` with a DDS ID from your search. Keep the quotes in PowerShell. IDs are valid only for the same table of contents (TOC) digest.

```powershell
.\td2-extract.exe inspect '@0000002a'
.\td2-extract.exe read '@0000002a' --format sha256
.\td2-extract.exe extract '@0000002a' --image png --out .\exports
```

- **Discovery.** Use `--game-dir` for an installation or `--toc` for one catalog. Without either flag, the CLI checks `TD2_GAME_DIR`, the Ubisoft registry on Windows and Steam libraries in that order. Repeat any custom source and `--index-dir` options on each command. Use a separate cache directory per TOC.
- **Selection.** Pass exact IDs or paths, a UTF-8 `--manifest` with one target per line, or filters. A filtered export processes **every match**. Count matches first with `search --limit 0` and the same filters. Run `.\td2-extract.exe extract --help` for all options.
- **Output.** Choose one conversion per command. Add `--raw` to save the original as a separate result. The exporter avoids overwriting existing files. Use local folders for exports and caches. UNC shares are unsupported.

### Material bundles

For a `.mmaterial` ID, `--material --image png` writes textures and `material.json`. The manifest records local and inherited slots, matched IDs, output paths, SHA-256 hashes and any unresolved references. Repeated targets share one file. A partial bundle retains the successful textures.

For a model, use `--with-animation` with a compatible clip ID from the same catalog. For a clip, use `--skeleton` with an MMB ID. Pairing requires unique bone names and matching direct parents. Use `--textures` on a model to embed supported direct color textures.

## JSON automation

`--json` writes one UTF-8 object to stdout and progress events as JSON Lines to stderr. `--quiet` suppresses progress. After `setup`, this PowerShell example selects one available texture and reports the SHA-256 of its original bytes.

```powershell
$hits = .\td2-extract.exe --json --quiet search --ext dds --availability available --limit 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$hits.ok) { throw $hits.error.message }
if ($hits.result.items.Count -eq 0) { throw "No available DDS files." }

$id = $hits.result.items[0].id
$read = .\td2-extract.exe --json --quiet read $id --format sha256 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$read.ok) { throw $read.error.message }
$read.result.data
```

Check both the exit code and `ok`. Exit code `5` means a partial export. Inspect `result.items[].error` and `result.items[].scene.issues` before relying on the output. Review reports for local paths before sharing them.

## Known limits

- **Catalog coverage.** Without external parameters, an encoded catalog can yield `limited` coverage. Some records are absent, some paths contain only a suffix and `?` may mark missing characters. Use the indexed ID. [Path evidence](crates/td2-core/PATH-EVIDENCE.md) can suggest names without modifying the index.
- **Readability.** `Available` means the tool can attempt a read. Indexing does not decode package contents. Missing packages and unsupported encodings have separate counts. Without parameters, a marked compressed page blocks the entire entry with `unsupported_encoding`.
- **Conversion.** Some Wwise Vorbis layouts are unsupported. BNK files can be inspected and saved raw. Model exports preserve supported geometry and bindings. Complex runtime shaders, layered materials, IK and game events are outside the preview. A missing direct `Color` sampler can leave a usable scene with `scene_incomplete`.

<details>
<summary>Optional local configuration</summary>

The default workflow requires no configuration. The CLI accepts a local file path via `--keyfile` or `TD2_KEYFILE`, with the flag taking precedence. The GUI uses **Load Keyfile** for the current session and ignores the environment variable. Configured sessions use a separate index. Keep any private file outside the repository, game, cache and export folders.

The optional format is a UTF-8 JSON object up to 64 KiB. Its only field, `aes_ofb_v37`, contains exactly `key` and `iv` as 48 and 32 hexadecimal characters respectively. Only synthetic inputs have been tested in this mode. No parameters or assistance obtaining them are available from this project.

</details>

## Build from source

Use Rust 1.88 or newer. On Windows, the MSVC toolchain with C++ Build Tools is the simplest option. From the workspace root, build both programs into `target/release/`. A default build selects only the CLI.

```powershell
cargo build --release --locked -p td2-cli -p td2-gui
```

The tests use synthetic data. The notice check requires Python 3.11+ and a populated Cargo cache.

```powershell
cargo fetch --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all -- --check
py -3 scripts/notices.py --check
```

<details>
<summary>Windows GNU release build</summary>

The Windows package uses Rust 1.100.1 for `x86_64-pc-windows-gnu`. Select that toolchain with the matching LLVM tools component and run `cargo fetch --locked` first. In a fresh PowerShell session, use the matching LLVM linker and DLL import tool together.

```powershell
$bin = Join-Path (rustc --print sysroot) 'lib\rustlib\x86_64-pc-windows-gnu\bin'
$tempTools = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempTools -ErrorAction Stop | Out-Null
$dlltool = Join-Path $tempTools 'llvm-dlltool.exe'
$oldPath = $env:PATH
$oldFlags = $env:RUSTFLAGS
try {
    Copy-Item -LiteralPath (Join-Path $bin 'llvm-ar.exe') -Destination $dlltool -ErrorAction Stop
    $env:PATH = "$tempTools;$bin;$oldPath"
    $env:RUSTFLAGS = '-C target-feature=+crt-static -C dlltool=llvm-dlltool.exe -C linker=rust-lld.exe -C linker-flavor=ld.lld -C link-self-contained=yes'
    cargo rustc --release --locked -p td2-gui --bin td2-gui -- -C link-arg=--no-insert-timestamp
    if ($LASTEXITCODE) { throw 'GUI build failed' }
    cargo rustc --release --locked -p td2-cli --bin td2-extract -- -C link-arg=--no-insert-timestamp
    if ($LASTEXITCODE) { throw 'CLI build failed' }
} finally {
    $env:PATH = $oldPath
    $env:RUSTFLAGS = $oldFlags
    if (Test-Path -LiteralPath $dlltool) { Remove-Item -LiteralPath $dlltool }
    Remove-Item -LiteralPath $tempTools -ErrorAction Stop
}
```

</details>

## Rust API

Use `td2-core` as a local path dependency from a Rust project. The library returns structured results without installing terminal handlers. This example opens the default catalog and lists the first page of available textures.

```rust
use td2_core::{Availability, Catalog, Filter, Page, Source, Task, setup};

fn main() -> td2_core::Result<()> {
    let task = Task::default();
    let prepared = setup(&Source::default(), &task)?;
    let catalog = Catalog::open(&prepared.report.source, &task)?;
    let filter = Filter {
        extensions: vec!["dds".into()],
        availability: Some(Availability::Available),
        ..Filter::default()
    };
    for item in catalog.search(&filter, Page::default(), &task)?.items {
        println!("{} {}", item.id, item.path);
    }
    Ok(())
}
```

## License and attribution

Original code is licensed under [MIT](LICENSE). See the [dependency inventory](THIRD_PARTY.md) and [third-party notices](THIRD_PARTY_NOTICES.txt), including the [Xiph.Org codebook license](crates/td2-audio/XIPH-LICENSE.txt). When distributing either binary, keep the license, notices and the complete `licenses/` directory from the Windows package.

<details>
<summary>Windows runtime notice sources</summary>

| Packaged files | Source |
| --- | --- |
| `Rust-COPYRIGHT.txt`, `Rust-LICENSE-APACHE.txt`, `Rust-LICENSE-MIT.txt`, `Rust-COPYRIGHT-library.html` | [Rust 1.100.1 GNU x64](https://static.rust-lang.org/dist/channel-rust-1.100.1.toml) · `rustc` archive root `COPYRIGHT`, `LICENSE-APACHE`, `LICENSE-MIT` and `rustc/share/doc/rust/COPYRIGHT-library.html` |
| `Rust-MinGW.txt`, `GCC-COPYING3.txt`, `GCC-COPYING.RUNTIME.txt` | Same Rust archive · `rustc/share/doc/README.txt`, `COPYING3` (GPLv3), `COPYING.RUNTIME` (GCC Runtime Library Exception 3.1 for libgcc) |
| `MinGW-COPYING.txt`, `MinGW-runtime.txt`, `MinGW-winpthreads.txt` | MinGW-w64 v13.0.0 · [COPYING](https://github.com/mingw-w64/mingw-w64/blob/v13.0.0/COPYING), [runtime notices](https://github.com/mingw-w64/mingw-w64/blob/v13.0.0/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt), [winpthreads](https://github.com/mingw-w64/mingw-w64/blob/v13.0.0/mingw-w64-libraries/winpthreads/COPYING) |

</details>
