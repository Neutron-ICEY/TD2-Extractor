# Third-party inventory

## Audio data

Xiph.Org libvorbis 1.3.7 codebook data is distributed under BSD-3-Clause.
See the [attribution and license](crates/td2-audio/XIPH-LICENSE.txt) and the
[source archive](https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.xz).
The source generator `crates/td2-audio/xiph.py` reads public codebooks from the unpacked archive.
The generated data is included separately from the Cargo dependencies below.

## Format references

The archive, texture and model readers were implemented independently with reference to
Starodubysko's *Snowdrop SDF Binary Specification* ([MIT](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/LICENSE)).

- [WEST v37 header and section layout, section 1.2](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L26-L49)
- [Archive directory tree, section 3.1](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L110-L120)
- [v37 chunk descriptors, packages and pages, sections 3.3–4.2](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L136-L162)
- [STF v2 texture headers, mip order and alignment, section 5.1](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L166-L189)
- [MMB vertex attributes and bone records, section 5.2](https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3/docs/HUNTER_SDF_SPEC.md#L191-L217)

The Rust animation decoder was written independently using the public layout
definitions in [Animation Compression Library v1.3.5](https://github.com/nfrechette/acl/tree/v1.3.5)
by Nicholas Frechette and contributors ([MIT](https://github.com/nfrechette/acl/blob/v1.3.5/LICENSE)).
The scene writer follows the [Khronos glTF 2.0 specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html).
Neither ACL code, glTF schemas nor reference assets are bundled.

## Cargo dependencies

Target `x86_64-pc-windows-gnu`. The lockfile includes 349 external package versions.

- **both** includes 72 ordinary dependencies shared by the CLI and GUI.
- **CLI** adds 6 ordinary dependencies specific to the command line.
- **GUI** adds 70 ordinary dependencies specific to the desktop application.
- **build** adds 24 build dependencies and procedural macros.
- **test** counts additional dependencies for workspace tests on this target (1).
- **other** adds 140 packages in Cargo's all-target tree.
- **inactive** includes 36 locked packages absent from those trees.

Scopes come from `cargo tree` with the workspace's current features, in the order above.
They describe dependency resolution. Linkers and optimizers may omit unused code.
The GUI uses system fonts. The default egui font bundle is disabled.

See [notices](THIRD_PARTY_NOTICES.txt) for the selected texts and attributions.
The [supplemental source list](scripts/licenses/sources.json) identifies package versions,
upstream revisions or standard license texts, and SHA-256 digests with LF line endings.
Where an upstream text was unavailable, the standard text follows the Cargo declaration.
For Apple platforms, also review the SDK notes in the [objc2 license](scripts/licenses/objc2-NOTICE.txt).
Review compiler runtime, platform SDKs and operating system components separately when packaging.
Run `cargo fetch --locked` before `python scripts/notices.py --check`. The check runs offline.

| Package | Version | Scope | Declared license | Selected license | Purpose or parent |
|---|---|---|---|---|---|
| [ab_glyph](https://crates.io/crates/ab_glyph/0.2.33) | 0.2.33 | GUI | Apache-2.0 | Apache-2.0 | via epaint |
| [ab_glyph_rasterizer](https://crates.io/crates/ab_glyph_rasterizer/0.1.10) | 0.1.10 | GUI | Apache-2.0 | Apache-2.0 | via ab_glyph |
| [adler2](https://crates.io/crates/adler2/2.0.1) | 2.0.1 | both | 0BSD OR MIT OR Apache-2.0 | MIT | via miniz_oxide |
| [aes](https://crates.io/crates/aes/0.9.2) | 0.9.2 | both | MIT OR Apache-2.0 | MIT | AES-192 for externally configured WEST v37 data |
| [ahash](https://crates.io/crates/ahash/0.8.17) | 0.8.17 | GUI | MIT OR Apache-2.0 | MIT | via eframe, egui, egui-wgpu, epaint |
| [android-activity](https://crates.io/crates/android-activity/0.6.1) | 0.6.1 | other | MIT OR Apache-2.0 | MIT | via winit |
| [android-properties](https://crates.io/crates/android-properties/0.2.2) | 0.2.2 | other | MIT | MIT | via android-activity |
| [android_system_properties](https://crates.io/crates/android_system_properties/0.1.7) | 0.1.7 | other | MIT OR Apache-2.0 | MIT | via jni |
| [anstyle](https://crates.io/crates/anstyle/1.0.15) | 1.0.15 | CLI | MIT OR Apache-2.0 | MIT | via clap_builder |
| [ar_archive_writer](https://crates.io/crates/ar_archive_writer/0.5.5) | 0.5.5 | other | Apache-2.0 WITH LLVM-exception | Apache-2.0 WITH LLVM-exception | via psm |
| [arboard](https://crates.io/crates/arboard/3.7.0) | 3.7.0 | GUI | MIT OR Apache-2.0 | MIT | via egui-winit |
| [arrayvec](https://crates.io/crates/arrayvec/0.7.9) | 0.7.9 | inactive | MIT OR Apache-2.0 | MIT | via naga, wgpu, wgpu-core |
| [as-raw-xcb-connection](https://crates.io/crates/as-raw-xcb-connection/1.0.1) | 1.0.1 | other | MIT OR Apache-2.0 | MIT | via x11rb |
| [astc-decode](https://crates.io/crates/astc-decode/0.3.1) | 0.3.1 | both | Apache-2.0 | Apache-2.0 | via dds |
| [atomic-waker](https://crates.io/crates/atomic-waker/1.1.2) | 1.1.2 | other | Apache-2.0 OR MIT | MIT | via winit |
| [autocfg](https://crates.io/crates/autocfg/1.5.2) | 1.5.2 | build | Apache-2.0 OR MIT | MIT | via memoffset, num-traits |
| [bit-set](https://crates.io/crates/bit-set/0.8.0) | 0.8.0 | inactive | Apache-2.0 OR MIT | MIT | via naga, wgpu-core |
| [bit-vec](https://crates.io/crates/bit-vec/0.8.0) | 0.8.0 | inactive | Apache-2.0 OR MIT | MIT | via bit-set, wgpu-core |
| [bitflags](https://crates.io/crates/bitflags/1.3.2) | 1.3.2 | other | MIT/Apache-2.0 | MIT | via core-graphics, core-graphics-types, redox_syscall |
| [bitflags](https://crates.io/crates/bitflags/2.13.2) | 2.13.2 | both | MIT OR Apache-2.0 | MIT | via android-activity, calloop, dds, dispatch2, egui, glutin, libredox, naga, ndk, nix, objc2-app-kit, objc2-cloud-kit, objc2-core-data, objc2-core-foundation, objc2-core-graphics, objc2-foundation, objc2-io-surface, objc2-metal, objc2-quartz-core, objc2-ui-kit, objc2-user-notifications, png, redox_syscall, rustix, smithay-client-toolkit, wayland-client, wayland-csd-frame, wayland-protocols, wayland-protocols-experimental, wayland-protocols-misc, wayland-protocols-wlr, wgpu, wgpu-core, wgpu-hal, wgpu-types, winit, xkbcommon-dl |
| [block-buffer](https://crates.io/crates/block-buffer/0.10.4) | 0.10.4 | both | MIT OR Apache-2.0 | MIT | via digest |
| [block-buffer](https://crates.io/crates/block-buffer/0.12.2) | 0.12.2 | both | MIT OR Apache-2.0 | MIT | via cipher |
| [block2](https://crates.io/crates/block2/0.5.1) | 0.5.1 | other | MIT | MIT | via objc2-app-kit, objc2-cloud-kit, objc2-contacts, objc2-core-data, objc2-core-image, objc2-core-location, objc2-foundation, objc2-link-presentation, objc2-metal, objc2-quartz-core, objc2-ui-kit, objc2-uniform-type-identifiers, objc2-user-notifications, winit |
| [block2](https://crates.io/crates/block2/0.6.2) | 0.6.2 | other | MIT | MIT | via dispatch2, objc2-app-kit, rfd |
| [bumpalo](https://crates.io/crates/bumpalo/3.20.4) | 3.20.4 | other | MIT OR Apache-2.0 | MIT | via wasm-bindgen-macro-support |
| [bytemuck](https://crates.io/crates/bytemuck/1.25.2) | 1.25.2 | both | Zlib OR Apache-2.0 OR MIT | MIT | Pixel buffer layout |
| [bytemuck_derive](https://crates.io/crates/bytemuck_derive/1.12.1) | 1.12.1 | build | Zlib OR Apache-2.0 OR MIT | MIT | via bytemuck |
| [byteorder](https://crates.io/crates/byteorder/1.5.1) | 1.5.1 | both | Unlicense OR MIT | MIT | via lewton |
| [byteorder-lite](https://crates.io/crates/byteorder-lite/0.1.0) | 0.1.0 | both | Unlicense OR MIT | MIT | via image |
| [calloop](https://crates.io/crates/calloop/0.13.0) | 0.13.0 | other | MIT | MIT | via winit |
| [calloop](https://crates.io/crates/calloop/0.14.5) | 0.14.5 | other | MIT | MIT | via calloop-wayland-source, smithay-client-toolkit |
| [calloop-wayland-source](https://crates.io/crates/calloop-wayland-source/0.4.2) | 0.4.2 | other | MIT | MIT | via smithay-client-toolkit |
| [cc](https://crates.io/crates/cc/1.14.0) | 1.14.0 | other | MIT OR Apache-2.0 | MIT | via android-activity, psm, stacker, wayland-backend |
| [cfg-if](https://crates.io/crates/cfg-if/1.0.5) | 1.0.5 | both | MIT OR Apache-2.0 | MIT | via ahash, crc32fast, getrandom, half, jni, js-sys, libloading, md-5, naga, nix, parking_lot_core, polling, sha2, stacker, wasm-bindgen, wgpu, wgpu-hal, winreg |
| [cfg_aliases](https://crates.io/crates/cfg_aliases/0.2.2) | 0.2.2 | build | MIT | MIT | via glutin, glutin-winit, naga, nix, wgpu, wgpu-core, wgpu-hal, winit |
| [cgl](https://crates.io/crates/cgl/0.3.2) | 0.3.2 | other | MIT / Apache-2.0 | MIT | via glutin |
| [cipher](https://crates.io/crates/cipher/0.5.2) | 0.5.2 | both | MIT OR Apache-2.0 | MIT | via aes, ofb |
| [clap](https://crates.io/crates/clap/4.6.10) | 4.6.10 | CLI | MIT OR Apache-2.0 | MIT | Command-line parsing and help |
| [clap_builder](https://crates.io/crates/clap_builder/4.6.10) | 4.6.10 | CLI | MIT OR Apache-2.0 | MIT | via clap |
| [clap_derive](https://crates.io/crates/clap_derive/4.6.9) | 4.6.9 | build | MIT OR Apache-2.0 | MIT | via clap |
| [clap_lex](https://crates.io/crates/clap_lex/1.1.2) | 1.1.2 | CLI | MIT OR Apache-2.0 | MIT | via clap_builder |
| [claxon](https://crates.io/crates/claxon/0.4.3) | 0.4.3 | test | Apache-2.0 | Apache-2.0 | Independent FLAC round-trip validation in audio tests |
| [clipboard-win](https://crates.io/crates/clipboard-win/5.5.0) | 5.5.0 | GUI | BSL-1.0 | BSL-1.0 | via arboard |
| [cobs](https://crates.io/crates/cobs/0.3.0) | 0.3.0 | both | MIT OR Apache-2.0 | MIT | via postcard |
| [codespan-reporting](https://crates.io/crates/codespan-reporting/0.12.0) | 0.12.0 | inactive | Apache-2.0 | Apache-2.0 | via naga |
| [concurrent-queue](https://crates.io/crates/concurrent-queue/2.5.0) | 2.5.0 | other | Apache-2.0 OR MIT | MIT | via polling, winit |
| [core-foundation](https://crates.io/crates/core-foundation/0.9.4) | 0.9.4 | other | MIT OR Apache-2.0 | MIT | via core-graphics, core-graphics-types, winit |
| [core-foundation-sys](https://crates.io/crates/core-foundation-sys/0.8.7) | 0.8.7 | other | MIT OR Apache-2.0 | MIT | via core-foundation |
| [core-graphics](https://crates.io/crates/core-graphics/0.23.2) | 0.23.2 | other | MIT OR Apache-2.0 | MIT | via winit |
| [core-graphics-types](https://crates.io/crates/core-graphics-types/0.1.3) | 0.1.3 | other | MIT OR Apache-2.0 | MIT | via core-graphics |
| [cpubits](https://crates.io/crates/cpubits/0.1.1) | 0.1.1 | both | MIT OR Apache-2.0 | MIT | via aes |
| [cpufeatures](https://crates.io/crates/cpufeatures/0.2.17) | 0.2.17 | both | MIT OR Apache-2.0 | MIT | via sha2 |
| [cpufeatures](https://crates.io/crates/cpufeatures/0.3.2) | 0.3.2 | both | MIT OR Apache-2.0 | MIT | via aes |
| [crc](https://crates.io/crates/crc/3.4.0) | 3.4.0 | both | MIT OR Apache-2.0 | MIT | via steamlocate |
| [crc-catalog](https://crates.io/crates/crc-catalog/2.5.0) | 2.5.0 | both | MIT OR Apache-2.0 | MIT | via crc |
| [crc32fast](https://crates.io/crates/crc32fast/1.5.6) | 1.5.6 | both | MIT OR Apache-2.0 | MIT | via flate2, png |
| [crossbeam-utils](https://crates.io/crates/crossbeam-utils/0.8.23) | 0.8.23 | other | MIT OR Apache-2.0 | MIT | via concurrent-queue |
| [crunchy](https://crates.io/crates/crunchy/0.2.4) | 0.2.4 | other | MIT | MIT | via half |
| [crypto-common](https://crates.io/crates/crypto-common/0.1.7) | 0.1.7 | both | MIT OR Apache-2.0 | MIT | via digest |
| [crypto-common](https://crates.io/crates/crypto-common/0.2.2) | 0.2.2 | both | MIT OR Apache-2.0 | MIT | via cipher |
| [ctrlc](https://crates.io/crates/ctrlc/3.5.4) | 3.5.4 | CLI | MIT OR Apache-2.0 | MIT | Keyboard cancellation |
| [cursor-icon](https://crates.io/crates/cursor-icon/1.2.0) | 1.2.0 | GUI | MIT OR Apache-2.0 OR Zlib | MIT | via smithay-client-toolkit, wayland-csd-frame, winit |
| [dds](https://crates.io/crates/dds/0.2.0) | 0.2.0 | both | MIT OR Apache-2.0 | MIT | DDS parsing and decoding |
| [digest](https://crates.io/crates/digest/0.10.7) | 0.10.7 | both | MIT OR Apache-2.0 | MIT | via md-5, sha2 |
| [dispatch](https://crates.io/crates/dispatch/0.2.0) | 0.2.0 | other | MIT | MIT | via objc2-foundation |
| [dispatch2](https://crates.io/crates/dispatch2/0.3.1) | 0.3.1 | other | Zlib OR Apache-2.0 OR MIT | MIT | via ctrlc, glutin, objc2-core-foundation, objc2-core-graphics, rfd |
| [displaydoc](https://crates.io/crates/displaydoc/0.2.7) | 0.2.7 | build | MIT OR Apache-2.0 | MIT | via icu_collections, icu_locale_core, icu_properties, icu_provider, tinystr, zerotrie |
| [dlib](https://crates.io/crates/dlib/0.5.3) | 0.5.3 | other | MIT | MIT | via wayland-sys, xkbcommon-dl |
| [document-features](https://crates.io/crates/document-features/0.2.12) | 0.2.12 | build | MIT OR Apache-2.0 | MIT | via eframe, egui-wgpu, wgpu, wgpu-core |
| [downcast-rs](https://crates.io/crates/downcast-rs/1.2.1) | 1.2.1 | other | MIT/Apache-2.0 | MIT | via wayland-backend |
| [dpi](https://crates.io/crates/dpi/0.1.2) | 0.1.2 | GUI | Apache-2.0 AND MIT | Apache-2.0 AND MIT | via winit |
| [ecolor](https://crates.io/crates/ecolor/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | via epaint |
| [eframe](https://crates.io/crates/eframe/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | Native egui desktop window and OpenGL rendering |
| [egui](https://crates.io/crates/egui/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | via eframe, egui-wgpu, egui-winit, egui_glow |
| [egui-wgpu](https://crates.io/crates/egui-wgpu/0.33.3) | 0.33.3 | inactive | MIT OR Apache-2.0 | MIT | via eframe |
| [egui-winit](https://crates.io/crates/egui-winit/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | via eframe |
| [egui_glow](https://crates.io/crates/egui_glow/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | via eframe |
| [emath](https://crates.io/crates/emath/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | via ecolor, egui, epaint |
| [embedded-io](https://crates.io/crates/embedded-io/0.4.0) | 0.4.0 | inactive | MIT OR Apache-2.0 | MIT | via postcard |
| [embedded-io](https://crates.io/crates/embedded-io/0.6.1) | 0.6.1 | inactive | MIT OR Apache-2.0 | MIT | via postcard |
| [epaint](https://crates.io/crates/epaint/0.33.3) | 0.33.3 | GUI | MIT OR Apache-2.0 | MIT | via egui, egui-wgpu |
| [equivalent](https://crates.io/crates/equivalent/1.0.3) | 1.0.3 | other | Apache-2.0 OR MIT | MIT | via indexmap |
| [errno](https://crates.io/crates/errno/0.3.15) | 0.3.15 | other | MIT OR Apache-2.0 | MIT | via rustix |
| [error-code](https://crates.io/crates/error-code/3.4.0) | 3.4.0 | GUI | BSL-1.0 | BSL-1.0 | via clipboard-win |
| [fastrand](https://crates.io/crates/fastrand/2.5.0) | 2.5.0 | both | Apache-2.0 OR MIT | MIT | via tempfile |
| [fax](https://crates.io/crates/fax/0.2.7) | 0.2.7 | other | MIT | MIT | via tiff |
| [fdeflate](https://crates.io/crates/fdeflate/0.3.7) | 0.3.7 | both | MIT OR Apache-2.0 | MIT | via png |
| [find-msvc-tools](https://crates.io/crates/find-msvc-tools/0.1.18) | 0.1.18 | other | MIT OR Apache-2.0 | MIT | via cc |
| [flate2](https://crates.io/crates/flate2/1.1.11) | 1.1.11 | both | MIT OR Apache-2.0 | MIT | DEFLATE container decoding |
| [foldhash](https://crates.io/crates/foldhash/0.2.0) | 0.2.0 | inactive | Zlib | Zlib | via hashbrown |
| [foreign-types](https://crates.io/crates/foreign-types/0.5.0) | 0.5.0 | other | MIT/Apache-2.0 | MIT | via core-graphics |
| [foreign-types-macros](https://crates.io/crates/foreign-types-macros/0.2.4) | 0.2.4 | other | MIT/Apache-2.0 | MIT | via foreign-types |
| [foreign-types-shared](https://crates.io/crates/foreign-types-shared/0.3.1) | 0.3.1 | other | MIT/Apache-2.0 | MIT | via foreign-types |
| [form_urlencoded](https://crates.io/crates/form_urlencoded/1.2.3) | 1.2.3 | GUI | MIT OR Apache-2.0 | MIT | via url |
| [futures-core](https://crates.io/crates/futures-core/0.3.34) | 0.3.34 | other | MIT OR Apache-2.0 | MIT | via futures-util |
| [futures-task](https://crates.io/crates/futures-task/0.3.34) | 0.3.34 | other | MIT OR Apache-2.0 | MIT | via futures-util |
| [futures-util](https://crates.io/crates/futures-util/0.3.34) | 0.3.34 | other | MIT OR Apache-2.0 | MIT | via js-sys |
| [generic-array](https://crates.io/crates/generic-array/0.14.7) | 0.14.7 | both | MIT | MIT | via block-buffer, crypto-common |
| [gethostname](https://crates.io/crates/gethostname/1.1.0) | 1.1.0 | other | Apache-2.0 | Apache-2.0 | via x11rb |
| [getrandom](https://crates.io/crates/getrandom/0.4.4) | 0.4.4 | both | MIT OR Apache-2.0 | MIT | via ahash, jobserver, tempfile |
| [gl_generator](https://crates.io/crates/gl_generator/0.14.0) | 0.14.0 | build | Apache-2.0 | Apache-2.0 | via glutin_egl_sys, glutin_glx_sys, glutin_wgl_sys |
| [glam](https://crates.io/crates/glam/0.25.0) | 0.25.0 | both | MIT OR Apache-2.0 | MIT | via dds |
| [glow](https://crates.io/crates/glow/0.16.0) | 0.16.0 | GUI | MIT OR Apache-2.0 OR Zlib | MIT | via eframe, egui_glow |
| [glutin](https://crates.io/crates/glutin/0.32.3) | 0.32.3 | GUI | Apache-2.0 | Apache-2.0 | via eframe, glutin-winit |
| [glutin-winit](https://crates.io/crates/glutin-winit/0.5.0) | 0.5.0 | GUI | MIT | MIT | via eframe |
| [glutin_egl_sys](https://crates.io/crates/glutin_egl_sys/0.7.1) | 0.7.1 | GUI | Apache-2.0 | Apache-2.0 | via glutin |
| [glutin_glx_sys](https://crates.io/crates/glutin_glx_sys/0.6.1) | 0.6.1 | other | Apache-2.0 | Apache-2.0 | via glutin |
| [glutin_wgl_sys](https://crates.io/crates/glutin_wgl_sys/0.6.1) | 0.6.1 | GUI | Apache-2.0 | Apache-2.0 | via glutin |
| [half](https://crates.io/crates/half/2.7.1) | 2.7.1 | both | MIT OR Apache-2.0 | MIT | via naga, tiff |
| [hashbrown](https://crates.io/crates/hashbrown/0.16.1) | 0.16.1 | inactive | MIT OR Apache-2.0 | MIT | via naga, wgpu, wgpu-core |
| [hashbrown](https://crates.io/crates/hashbrown/0.17.2) | 0.17.2 | other | MIT OR Apache-2.0 | MIT | via indexmap |
| [heck](https://crates.io/crates/heck/0.5.0) | 0.5.0 | build | MIT OR Apache-2.0 | MIT | via clap_derive |
| [hermit-abi](https://crates.io/crates/hermit-abi/0.5.3) | 0.5.3 | other | MIT OR Apache-2.0 | MIT | via polling |
| [hexf-parse](https://crates.io/crates/hexf-parse/0.2.1) | 0.2.1 | inactive | CC0-1.0 | CC0-1.0 | via naga |
| [hybrid-array](https://crates.io/crates/hybrid-array/0.4.16) | 0.4.16 | both | MIT OR Apache-2.0 | MIT | via block-buffer, crypto-common, inout |
| [icu_collections](https://crates.io/crates/icu_collections/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_normalizer, icu_properties |
| [icu_locale_core](https://crates.io/crates/icu_locale_core/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_properties, icu_provider |
| [icu_normalizer](https://crates.io/crates/icu_normalizer/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via idna_adapter |
| [icu_normalizer_data](https://crates.io/crates/icu_normalizer_data/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_normalizer |
| [icu_properties](https://crates.io/crates/icu_properties/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_normalizer, idna_adapter |
| [icu_properties_data](https://crates.io/crates/icu_properties_data/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_properties |
| [icu_provider](https://crates.io/crates/icu_provider/2.4.0) | 2.4.0 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_normalizer, icu_properties |
| [idna](https://crates.io/crates/idna/1.1.0) | 1.1.0 | GUI | MIT OR Apache-2.0 | MIT | via url |
| [idna_adapter](https://crates.io/crates/idna_adapter/1.2.2) | 1.2.2 | GUI | Apache-2.0 OR MIT | MIT | via idna |
| [image](https://crates.io/crates/image/0.25.10) | 0.25.10 | both | MIT OR Apache-2.0 | MIT | Raster image encoding |
| [indexmap](https://crates.io/crates/indexmap/2.15.0) | 2.15.0 | other | Apache-2.0 OR MIT | MIT | via naga, toml_edit, wgpu-core |
| [inout](https://crates.io/crates/inout/0.2.6) | 0.2.6 | both | MIT OR Apache-2.0 | MIT | via cipher |
| [itoa](https://crates.io/crates/itoa/1.0.19) | 1.0.19 | both | MIT OR Apache-2.0 | MIT | via serde_json |
| [jni](https://crates.io/crates/jni/0.22.5) | 0.22.5 | other | MIT OR Apache-2.0 | MIT | via android-activity, webbrowser |
| [jni-macros](https://crates.io/crates/jni-macros/0.22.5) | 0.22.5 | other | MIT OR Apache-2.0 | MIT | via jni |
| [jni-sys](https://crates.io/crates/jni-sys/0.3.1) | 0.3.1 | other | MIT OR Apache-2.0 | MIT | via ndk, ndk-sys |
| [jni-sys](https://crates.io/crates/jni-sys/0.4.1) | 0.4.1 | other | MIT OR Apache-2.0 | MIT | via jni, jni-sys |
| [jni-sys-macros](https://crates.io/crates/jni-sys-macros/0.4.1) | 0.4.1 | other | MIT OR Apache-2.0 | MIT | via jni-sys |
| [jobserver](https://crates.io/crates/jobserver/0.1.36) | 0.1.36 | other | MIT OR Apache-2.0 | MIT | via cc |
| [js-sys](https://crates.io/crates/js-sys/0.3.107) | 0.3.107 | other | MIT OR Apache-2.0 | MIT | via eframe, getrandom, glow, rfd, wasm-bindgen-futures, web-sys, web-time, wgpu-types, winit |
| [keyvalues-parser](https://crates.io/crates/keyvalues-parser/0.2.4) | 0.2.4 | both | MIT OR Apache-2.0 | MIT | via keyvalues-serde, steamlocate |
| [keyvalues-serde](https://crates.io/crates/keyvalues-serde/0.2.4) | 0.2.4 | both | MIT OR Apache-2.0 | MIT | via steamlocate |
| [khronos_api](https://crates.io/crates/khronos_api/3.1.0) | 3.1.0 | build | Apache-2.0 | Apache-2.0 | via gl_generator |
| [lewton](https://crates.io/crates/lewton/0.10.2) | 0.10.2 | both | MIT OR Apache-2.0 | MIT | Vorbis audio packet decoding |
| [libc](https://crates.io/crates/libc/0.2.191) | 0.2.191 | other | MIT OR Apache-2.0 | MIT | via android-activity, android_system_properties, cc, cgl, core-foundation, core-graphics, core-graphics-types, cpufeatures, dispatch2, errno, getrandom, jobserver, libredox, memmap2, nix, objc2-app-kit, objc2-foundation, orbclient, parking_lot_core, rustix, smithay-client-toolkit, smithay-clipboard, stacker, winit, x11-dl, x11rb |
| [libloading](https://crates.io/crates/libloading/0.8.9) | 0.8.9 | GUI | ISC | ISC | via dlib, glutin, wgpu-hal, x11rb |
| [libm](https://crates.io/crates/libm/0.2.16) | 0.2.16 | inactive | MIT | MIT | via naga, num-traits |
| [libredox](https://crates.io/crates/libredox/0.1.25) | 0.1.25 | other | MIT | MIT | via orbclient |
| [linux-raw-sys](https://crates.io/crates/linux-raw-sys/0.12.1) | 0.12.1 | other | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT | via rustix |
| [linux-raw-sys](https://crates.io/crates/linux-raw-sys/0.4.15) | 0.4.15 | other | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT | via rustix |
| [litemap](https://crates.io/crates/litemap/0.8.3) | 0.8.3 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_locale_core |
| [litrs](https://crates.io/crates/litrs/1.1.0) | 1.1.0 | build | MIT OR Apache-2.0 | MIT | via document-features |
| [lock_api](https://crates.io/crates/lock_api/0.4.14) | 0.4.14 | GUI | MIT OR Apache-2.0 | MIT | via parking_lot |
| [log](https://crates.io/crates/log/0.4.35) | 0.4.35 | GUI | MIT OR Apache-2.0 | MIT | via android-activity, arboard, calloop, eframe, egui, egui-wgpu, egui-winit, egui_glow, epaint, gl_generator, jni, naga, ndk, rfd, smithay-client-toolkit, tracing, wayland-sys, webbrowser, wgpu, wgpu-core, wgpu-hal, wgpu-types, xkbcommon-dl |
| [lztans](https://crates.io/crates/lztans/0.1.1) | 0.1.1 | both | MIT OR Apache-2.0 | MIT | Compressed archive pages |
| [md-5](https://crates.io/crates/md-5/0.10.6) | 0.10.6 | both | MIT OR Apache-2.0 | MIT | FLAC STREAMINFO checksum of PCM samples |
| [memchr](https://crates.io/crates/memchr/2.8.4) | 2.8.4 | both | Unlicense OR MIT | MIT | via object, pest, quick-xml, serde_json, winnow |
| [memmap2](https://crates.io/crates/memmap2/0.9.12) | 0.9.12 | other | MIT OR Apache-2.0 | MIT | via smithay-client-toolkit |
| [memoffset](https://crates.io/crates/memoffset/0.9.1) | 0.9.1 | GUI | MIT | MIT | via egui_glow |
| [miniz_oxide](https://crates.io/crates/miniz_oxide/0.8.9) | 0.8.9 | both | MIT OR Zlib OR Apache-2.0 | MIT | via png |
| [miniz_oxide](https://crates.io/crates/miniz_oxide/0.9.1) | 0.9.1 | both | MIT OR Zlib OR Apache-2.0 | MIT | via flate2 |
| [moxcms](https://crates.io/crates/moxcms/0.8.2) | 0.8.2 | both | BSD-3-Clause OR Apache-2.0 | BSD-3-Clause | via image |
| [naga](https://crates.io/crates/naga/27.0.3) | 27.0.3 | inactive | MIT OR Apache-2.0 | MIT | via wgpu-core, wgpu-hal |
| [ndk](https://crates.io/crates/ndk/0.9.0) | 0.9.0 | other | MIT OR Apache-2.0 | MIT | via android-activity, winit |
| [ndk-context](https://crates.io/crates/ndk-context/0.1.1) | 0.1.1 | other | MIT OR Apache-2.0 | MIT | via android-activity, webbrowser |
| [ndk-sys](https://crates.io/crates/ndk-sys/0.6.0+11769913) | 0.6.0+11769913 | other | MIT OR Apache-2.0 | MIT | via android-activity, ndk |
| [nix](https://crates.io/crates/nix/0.32.0) | 0.32.0 | other | MIT | MIT | via ctrlc |
| [nohash-hasher](https://crates.io/crates/nohash-hasher/0.2.0) | 0.2.0 | GUI | Apache-2.0 OR MIT | MIT | via egui, epaint |
| [num-traits](https://crates.io/crates/num-traits/0.2.19) | 0.2.19 | both | MIT OR Apache-2.0 | MIT | via half, image, moxcms, naga |
| [num_enum](https://crates.io/crates/num_enum/0.7.6) | 0.7.6 | other | BSD-3-Clause OR MIT OR Apache-2.0 | MIT | via android-activity, ndk |
| [num_enum_derive](https://crates.io/crates/num_enum_derive/0.7.6) | 0.7.6 | other | BSD-3-Clause OR MIT OR Apache-2.0 | MIT | via num_enum |
| [objc-sys](https://crates.io/crates/objc-sys/0.3.5) | 0.3.5 | other | MIT | MIT | via objc2 |
| [objc2](https://crates.io/crates/objc2/0.5.3) | 0.5.3 | other | MIT | MIT | via block2, eframe, egui-winit, objc2-app-kit, objc2-cloud-kit, objc2-contacts, objc2-core-data, objc2-core-image, objc2-core-location, objc2-foundation, objc2-link-presentation, objc2-metal, objc2-quartz-core, objc2-symbols, objc2-ui-kit, objc2-uniform-type-identifiers, objc2-user-notifications, winit |
| [objc2](https://crates.io/crates/objc2/0.6.5) | 0.6.5 | other | MIT | MIT | via arboard, block2, dispatch2, glutin, objc2-app-kit, objc2-core-foundation, objc2-core-graphics, objc2-foundation, objc2-io-surface, rfd, webbrowser |
| [objc2-app-kit](https://crates.io/crates/objc2-app-kit/0.2.2) | 0.2.2 | other | MIT | MIT | via eframe, objc2-link-presentation, winit |
| [objc2-app-kit](https://crates.io/crates/objc2-app-kit/0.3.2) | 0.3.2 | other | Zlib OR Apache-2.0 OR MIT | MIT | via arboard, glutin, rfd, webbrowser |
| [objc2-cloud-kit](https://crates.io/crates/objc2-cloud-kit/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-ui-kit |
| [objc2-contacts](https://crates.io/crates/objc2-contacts/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-core-location |
| [objc2-core-data](https://crates.io/crates/objc2-core-data/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-app-kit, objc2-ui-kit |
| [objc2-core-foundation](https://crates.io/crates/objc2-core-foundation/0.3.2) | 0.3.2 | other | Zlib OR Apache-2.0 OR MIT | MIT | via arboard, glutin, objc2-app-kit, objc2-core-graphics, objc2-foundation, objc2-io-surface, rfd |
| [objc2-core-graphics](https://crates.io/crates/objc2-core-graphics/0.3.2) | 0.3.2 | other | Zlib OR Apache-2.0 OR MIT | MIT | via arboard, objc2-app-kit |
| [objc2-core-image](https://crates.io/crates/objc2-core-image/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-app-kit, objc2-ui-kit |
| [objc2-core-location](https://crates.io/crates/objc2-core-location/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-cloud-kit, objc2-ui-kit, objc2-user-notifications |
| [objc2-encode](https://crates.io/crates/objc2-encode/4.1.0) | 4.1.0 | other | MIT | MIT | via objc2 |
| [objc2-foundation](https://crates.io/crates/objc2-foundation/0.2.2) | 0.2.2 | other | MIT | MIT | via eframe, egui-winit, objc2-app-kit, objc2-cloud-kit, objc2-contacts, objc2-core-data, objc2-core-image, objc2-core-location, objc2-link-presentation, objc2-metal, objc2-quartz-core, objc2-symbols, objc2-ui-kit, objc2-uniform-type-identifiers, objc2-user-notifications, winit |
| [objc2-foundation](https://crates.io/crates/objc2-foundation/0.3.2) | 0.3.2 | other | MIT | MIT | via arboard, glutin, objc2-app-kit, rfd, webbrowser |
| [objc2-io-surface](https://crates.io/crates/objc2-io-surface/0.3.2) | 0.3.2 | inactive | Zlib OR Apache-2.0 OR MIT | MIT | via objc2-core-graphics |
| [objc2-link-presentation](https://crates.io/crates/objc2-link-presentation/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-ui-kit |
| [objc2-metal](https://crates.io/crates/objc2-metal/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-core-image, objc2-quartz-core |
| [objc2-quartz-core](https://crates.io/crates/objc2-quartz-core/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-app-kit, objc2-ui-kit |
| [objc2-symbols](https://crates.io/crates/objc2-symbols/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-ui-kit |
| [objc2-ui-kit](https://crates.io/crates/objc2-ui-kit/0.2.2) | 0.2.2 | other | MIT | MIT | via egui-winit, winit |
| [objc2-uniform-type-identifiers](https://crates.io/crates/objc2-uniform-type-identifiers/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-ui-kit |
| [objc2-user-notifications](https://crates.io/crates/objc2-user-notifications/0.2.2) | 0.2.2 | inactive | MIT | MIT | via objc2-ui-kit |
| [object](https://crates.io/crates/object/0.39.1) | 0.39.1 | other | Apache-2.0 OR MIT | MIT | via ar_archive_writer |
| [ofb](https://crates.io/crates/ofb/0.7.1) | 0.7.1 | both | MIT OR Apache-2.0 | MIT | Output feedback mode for encoded v37 prefixes |
| [once_cell](https://crates.io/crates/once_cell/1.21.4) | 1.21.4 | both | MIT OR Apache-2.0 | MIT | via ahash, glutin, naga, tempfile, wayland-sys, wgpu-core, x11-dl, x11rb, xkbcommon-dl |
| [orbclient](https://crates.io/crates/orbclient/0.3.55) | 0.3.55 | other | MIT | MIT | via winit |
| [owned_ttf_parser](https://crates.io/crates/owned_ttf_parser/0.25.3) | 0.25.3 | GUI | Apache-2.0 | Apache-2.0 | via ab_glyph |
| [parking_lot](https://crates.io/crates/parking_lot/0.12.5) | 0.12.5 | GUI | MIT OR Apache-2.0 | MIT | via arboard, eframe, epaint, wgpu-core |
| [parking_lot_core](https://crates.io/crates/parking_lot_core/0.9.12) | 0.9.12 | GUI | MIT OR Apache-2.0 | MIT | via parking_lot |
| [percent-encoding](https://crates.io/crates/percent-encoding/2.3.2) | 2.3.2 | GUI | MIT OR Apache-2.0 | MIT | via arboard, eframe, form_urlencoded, url, winit |
| [pest](https://crates.io/crates/pest/2.9.7) | 2.9.7 | both | MIT OR Apache-2.0 | MIT | via keyvalues-parser |
| [pest_stack_guard](https://crates.io/crates/pest_stack_guard/1.0.1) | 1.0.1 | both | MIT OR Apache-2.0 | MIT | via pest |
| [pin-project](https://crates.io/crates/pin-project/1.2.0) | 1.2.0 | other | Apache-2.0 OR MIT | MIT | via winit |
| [pin-project-internal](https://crates.io/crates/pin-project-internal/1.2.0) | 1.2.0 | other | Apache-2.0 OR MIT | MIT | via pin-project |
| [pin-project-lite](https://crates.io/crates/pin-project-lite/0.2.19) | 0.2.19 | GUI | Apache-2.0 OR MIT | MIT | via futures-util, polling, tokio, tracing |
| [pkg-config](https://crates.io/crates/pkg-config/0.3.34) | 0.3.34 | other | MIT OR Apache-2.0 | MIT | via wayland-sys, x11-dl |
| [plain](https://crates.io/crates/plain/0.2.3) | 0.2.3 | other | MIT/Apache-2.0 | MIT | via libredox |
| [png](https://crates.io/crates/png/0.18.1) | 0.18.1 | both | MIT OR Apache-2.0 | MIT | via image |
| [polling](https://crates.io/crates/polling/3.12.0) | 3.12.0 | other | Apache-2.0 OR MIT | MIT | via calloop |
| [portable-atomic](https://crates.io/crates/portable-atomic/1.15.0) | 1.15.0 | inactive | Apache-2.0 OR MIT | MIT | via portable-atomic-util, wgpu, wgpu-core, wgpu-hal |
| [portable-atomic-util](https://crates.io/crates/portable-atomic-util/0.2.8) | 0.2.8 | inactive | Apache-2.0 OR MIT | MIT | via wgpu-hal |
| [postcard](https://crates.io/crates/postcard/1.2.0) | 1.2.0 | both | MIT OR Apache-2.0 | MIT | Compact index records |
| [potential_utf](https://crates.io/crates/potential_utf/0.1.6) | 0.1.6 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_collections |
| [proc-macro-crate](https://crates.io/crates/proc-macro-crate/3.5.0) | 3.5.0 | other | MIT OR Apache-2.0 | MIT | via num_enum_derive |
| [proc-macro2](https://crates.io/crates/proc-macro2/1.0.107) | 1.0.107 | build | MIT OR Apache-2.0 | MIT | via bytemuck_derive, clap_derive, displaydoc, foreign-types-macros, jni-macros, num_enum_derive, pin-project-internal, quote, serde_derive, syn, synstructure, thiserror-impl, wasm-bindgen-macro-support, wayland-scanner, yoke-derive, zerocopy-derive, zerofrom-derive, zerovec-derive |
| [profiling](https://crates.io/crates/profiling/1.0.18) | 1.0.18 | GUI | MIT OR Apache-2.0 | MIT | via eframe, egui, egui-wgpu, egui-winit, egui_glow, epaint, wgpu, wgpu-core |
| [psm](https://crates.io/crates/psm/0.1.32) | 0.1.32 | other | MIT OR Apache-2.0 | MIT | via pest_stack_guard, stacker |
| [pxfm](https://crates.io/crates/pxfm/0.2.2) | 0.2.2 | both | BSD-3-Clause OR Apache-2.0 | BSD-3-Clause | via moxcms |
| [quick-error](https://crates.io/crates/quick-error/2.0.1) | 2.0.1 | both | MIT/Apache-2.0 | MIT | via tiff |
| [quick-xml](https://crates.io/crates/quick-xml/0.41.0) | 0.41.0 | other | MIT | MIT | via wayland-scanner |
| [quote](https://crates.io/crates/quote/1.0.47) | 1.0.47 | build | MIT OR Apache-2.0 | MIT | via bytemuck_derive, clap_derive, displaydoc, foreign-types-macros, jni-macros, jni-sys-macros, num_enum_derive, pin-project-internal, serde_derive, syn, synstructure, thiserror-impl, wasm-bindgen-macro, wasm-bindgen-macro-support, wayland-scanner, yoke-derive, zerocopy-derive, zerofrom-derive, zerovec-derive |
| [r-efi](https://crates.io/crates/r-efi/7.2.0) | 7.2.0 | other | MIT OR Apache-2.0 OR LGPL-2.1-or-later | Apache-2.0 | via getrandom |
| [raw-window-handle](https://crates.io/crates/raw-window-handle/0.6.2) | 0.6.2 | GUI | MIT OR Apache-2.0 OR Zlib | MIT | via eframe, egui-winit, glutin, glutin-winit, ndk, rfd, wgpu, wgpu-core, wgpu-hal, winit |
| [redox_syscall](https://crates.io/crates/redox_syscall/0.4.1) | 0.4.1 | other | MIT | MIT | via winit |
| [redox_syscall](https://crates.io/crates/redox_syscall/0.5.18) | 0.5.18 | other | MIT | MIT | via parking_lot_core |
| [redox_syscall](https://crates.io/crates/redox_syscall/0.9.5) | 0.9.5 | other | MIT | MIT | via libredox |
| [renderdoc-sys](https://crates.io/crates/renderdoc-sys/1.1.0) | 1.1.0 | inactive | MIT OR Apache-2.0 | MIT | via wgpu-hal |
| [resize](https://crates.io/crates/resize/0.8.9) | 0.8.9 | both | MIT | MIT | via dds |
| [rfd](https://crates.io/crates/rfd/0.15.4) | 0.15.4 | GUI | MIT | MIT | Windows file and directory dialogs |
| [rgb](https://crates.io/crates/rgb/0.8.53) | 0.8.53 | both | MIT | MIT | via resize |
| [rustc-hash](https://crates.io/crates/rustc-hash/1.1.0) | 1.1.0 | inactive | Apache-2.0/MIT | MIT | via naga, wgpu-core |
| [rustc-hash](https://crates.io/crates/rustc-hash/2.1.5) | 2.1.5 | inactive | Apache-2.0 OR MIT | MIT | via type-map |
| [rustc_version](https://crates.io/crates/rustc_version/0.4.1) | 0.4.1 | other | MIT OR Apache-2.0 | MIT | via jni-macros |
| [rustix](https://crates.io/crates/rustix/0.38.44) | 0.38.44 | other | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT | via calloop, winit |
| [rustix](https://crates.io/crates/rustix/1.1.6) | 1.1.6 | other | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT | via calloop, calloop-wayland-source, gethostname, polling, smithay-client-toolkit, tempfile, wayland-backend, wayland-client, wayland-cursor, x11rb |
| [rustversion](https://crates.io/crates/rustversion/1.0.23) | 1.0.23 | other | MIT OR Apache-2.0 | MIT | via num_enum, wasm-bindgen |
| [scoped-tls](https://crates.io/crates/scoped-tls/1.0.1) | 1.0.1 | other | MIT/Apache-2.0 | MIT | via wayland-backend |
| [scopeguard](https://crates.io/crates/scopeguard/1.2.0) | 1.2.0 | GUI | MIT OR Apache-2.0 | MIT | via lock_api |
| [semver](https://crates.io/crates/semver/1.0.28) | 1.0.28 | other | MIT OR Apache-2.0 | MIT | via rustc_version |
| [serde](https://crates.io/crates/serde/1.0.230) | 1.0.230 | both | MIT OR Apache-2.0 | MIT | Structured data and index records |
| [serde_core](https://crates.io/crates/serde_core/1.0.230) | 1.0.230 | both | MIT OR Apache-2.0 | MIT | via keyvalues-parser, keyvalues-serde, serde, serde_json, toml_datetime |
| [serde_derive](https://crates.io/crates/serde_derive/1.0.230) | 1.0.230 | build | MIT OR Apache-2.0 | MIT | via serde, serde_core, steamlocate |
| [serde_json](https://crates.io/crates/serde_json/1.0.157) | 1.0.157 | both | MIT OR Apache-2.0 | MIT | Local configuration, CLI output, manifests, BV2, materials and glTF 2.0 |
| [sha2](https://crates.io/crates/sha2/0.10.9) | 0.10.9 | both | MIT OR Apache-2.0 | MIT | TOC, index and byte range checksums |
| [shlex](https://crates.io/crates/shlex/2.0.1) | 2.0.1 | other | MIT OR Apache-2.0 | MIT | via cc |
| [simd-adler32](https://crates.io/crates/simd-adler32/0.3.10) | 0.3.10 | both | MIT | MIT | via fdeflate, miniz_oxide |
| [simd_cesu8](https://crates.io/crates/simd_cesu8/1.2.1) | 1.2.1 | other | Apache-2.0 OR MIT | MIT | via jni, jni-macros |
| [simdutf8](https://crates.io/crates/simdutf8/0.1.5) | 0.1.5 | other | MIT OR Apache-2.0 | MIT | via simd_cesu8 |
| [slab](https://crates.io/crates/slab/0.4.12) | 0.4.12 | other | MIT | MIT | via calloop, futures-util |
| [slotmap](https://crates.io/crates/slotmap/1.1.1) | 1.1.1 | other | Zlib | Zlib | via glow |
| [smallvec](https://crates.io/crates/smallvec/1.16.6) | 1.16.6 | GUI | MIT OR Apache-2.0 | MIT | via egui, icu_normalizer, idna, parking_lot_core, wayland-backend, wgpu, wgpu-core |
| [smithay-client-toolkit](https://crates.io/crates/smithay-client-toolkit/0.20.0) | 0.20.0 | other | MIT | MIT | via smithay-clipboard |
| [smithay-clipboard](https://crates.io/crates/smithay-clipboard/0.7.3) | 0.7.3 | other | MIT | MIT | via egui-winit |
| [smol_str](https://crates.io/crates/smol_str/0.2.2) | 0.2.2 | GUI | MIT OR Apache-2.0 | MIT | via winit |
| [stable_deref_trait](https://crates.io/crates/stable_deref_trait/1.2.1) | 1.2.1 | GUI | MIT OR Apache-2.0 | MIT | via yoke |
| [stacker](https://crates.io/crates/stacker/0.1.25) | 0.1.25 | other | MIT OR Apache-2.0 | MIT | via pest_stack_guard |
| [static_assertions](https://crates.io/crates/static_assertions/1.1.0) | 1.1.0 | GUI | MIT OR Apache-2.0 | MIT | via eframe, wgpu |
| [steamlocate](https://crates.io/crates/steamlocate/2.1.1) | 2.1.1 | both | MIT | MIT | Steam library and application discovery |
| [strsim](https://crates.io/crates/strsim/0.11.1) | 0.11.1 | CLI | MIT | MIT | via clap_builder |
| [syn](https://crates.io/crates/syn/2.0.119) | 2.0.119 | build | MIT OR Apache-2.0 | MIT | via jni-sys-macros, num_enum_derive, thiserror-impl, zerocopy-derive |
| [syn](https://crates.io/crates/syn/3.0.10) | 3.0.10 | build | MIT OR Apache-2.0 | MIT | via bytemuck_derive, clap_derive, displaydoc, foreign-types-macros, jni-macros, pin-project-internal, serde_derive, synstructure, thiserror-impl, wasm-bindgen-macro-support, yoke-derive, zerofrom-derive, zerovec-derive |
| [synstructure](https://crates.io/crates/synstructure/0.14.0) | 0.14.0 | build | MIT | MIT | via yoke-derive, zerofrom-derive |
| [tempfile](https://crates.io/crates/tempfile/3.27.0) | 3.27.0 | both | MIT OR Apache-2.0 | MIT | Safe staging files and isolated synthetic tests |
| [thiserror](https://crates.io/crates/thiserror/1.0.69) | 1.0.69 | other | MIT OR Apache-2.0 | MIT | Typed errors |
| [thiserror](https://crates.io/crates/thiserror/2.0.21) | 2.0.21 | both | MIT OR Apache-2.0 | MIT | Typed errors |
| [thiserror-impl](https://crates.io/crates/thiserror-impl/1.0.69) | 1.0.69 | other | MIT OR Apache-2.0 | MIT | via thiserror |
| [thiserror-impl](https://crates.io/crates/thiserror-impl/2.0.21) | 2.0.21 | build | MIT OR Apache-2.0 | MIT | via thiserror |
| [tiff](https://crates.io/crates/tiff/0.11.3) | 0.11.3 | both | MIT | MIT | TIFF output with an explicit alpha tag |
| [tinystr](https://crates.io/crates/tinystr/0.8.5) | 0.8.5 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_locale_core |
| [tinyvec](https://crates.io/crates/tinyvec/1.13.3) | 1.13.3 | both | Zlib OR Apache-2.0 OR MIT | MIT | via lewton |
| [tokio](https://crates.io/crates/tokio/1.54.2) | 1.54.2 | other | MIT | MIT | via wasm-bindgen-futures |
| [toml_datetime](https://crates.io/crates/toml_datetime/1.1.3+spec-1.1.0) | 1.1.3+spec-1.1.0 | other | MIT OR Apache-2.0 | MIT | via toml_edit |
| [toml_edit](https://crates.io/crates/toml_edit/0.25.21+spec-1.1.0) | 0.25.21+spec-1.1.0 | other | MIT OR Apache-2.0 | MIT | via proc-macro-crate |
| [toml_parser](https://crates.io/crates/toml_parser/1.1.7+spec-1.1.0) | 1.1.7+spec-1.1.0 | other | MIT OR Apache-2.0 | MIT | via toml_edit |
| [tracing](https://crates.io/crates/tracing/0.1.45) | 0.1.45 | GUI | MIT | MIT | via calloop, winit |
| [tracing-core](https://crates.io/crates/tracing-core/0.1.37) | 0.1.37 | GUI | MIT | MIT | via tracing |
| [ttf-parser](https://crates.io/crates/ttf-parser/0.25.1) | 0.25.1 | GUI | MIT OR Apache-2.0 | MIT | via owned_ttf_parser |
| [type-map](https://crates.io/crates/type-map/0.5.1) | 0.5.1 | inactive | MIT/Apache-2.0 | MIT | via egui-wgpu |
| [typenum](https://crates.io/crates/typenum/1.20.1) | 1.20.1 | both | MIT OR Apache-2.0 | MIT | via crypto-common, generic-array, hybrid-array |
| [ucd-trie](https://crates.io/crates/ucd-trie/0.1.8) | 0.1.8 | both | MIT OR Apache-2.0 | MIT | via pest |
| [unicode-ident](https://crates.io/crates/unicode-ident/1.0.27) | 1.0.27 | build | (MIT OR Apache-2.0) AND Unicode-3.0 | MIT AND Unicode-3.0 | via naga, proc-macro2, syn, wasm-bindgen-shared |
| [unicode-segmentation](https://crates.io/crates/unicode-segmentation/1.14.0) | 1.14.0 | GUI | MIT OR Apache-2.0 | MIT | via egui, winit |
| [unicode-width](https://crates.io/crates/unicode-width/0.2.3) | 0.2.3 | inactive | MIT OR Apache-2.0 | MIT | via codespan-reporting |
| [url](https://crates.io/crates/url/2.5.9) | 2.5.9 | GUI | MIT OR Apache-2.0 | MIT | via webbrowser |
| [utf8_iter](https://crates.io/crates/utf8_iter/1.1.0) | 1.1.0 | GUI | Apache-2.0 OR MIT | MIT | via icu_collections, idna |
| [utf_types](https://crates.io/crates/utf_types/1.0.0) | 1.0.0 | GUI | Apache-2.0 OR MIT | MIT | via utf8_iter |
| [version_check](https://crates.io/crates/version_check/0.9.5) | 0.9.5 | build | MIT/Apache-2.0 | MIT | via ahash, generic-array, slotmap |
| [wasm-bindgen](https://crates.io/crates/wasm-bindgen/0.2.130) | 0.2.130 | other | MIT OR Apache-2.0 | MIT | via eframe, egui_glow, getrandom, glow, js-sys, rfd, wasm-bindgen-futures, web-sys, web-time, winit |
| [wasm-bindgen-futures](https://crates.io/crates/wasm-bindgen-futures/0.4.80) | 0.4.80 | other | MIT OR Apache-2.0 | MIT | via eframe, rfd, winit |
| [wasm-bindgen-macro](https://crates.io/crates/wasm-bindgen-macro/0.2.130) | 0.2.130 | other | MIT OR Apache-2.0 | MIT | via wasm-bindgen |
| [wasm-bindgen-macro-support](https://crates.io/crates/wasm-bindgen-macro-support/0.2.130) | 0.2.130 | other | MIT OR Apache-2.0 | MIT | via wasm-bindgen-macro |
| [wasm-bindgen-shared](https://crates.io/crates/wasm-bindgen-shared/0.2.130) | 0.2.130 | other | MIT OR Apache-2.0 | MIT | via wasm-bindgen, wasm-bindgen-macro-support |
| [wayland-backend](https://crates.io/crates/wayland-backend/0.3.17) | 0.3.17 | other | MIT | MIT | via calloop-wayland-source, smithay-client-toolkit, smithay-clipboard, wayland-client, wayland-csd-frame, wayland-protocols, wayland-protocols-experimental, wayland-protocols-misc, wayland-protocols-wlr |
| [wayland-client](https://crates.io/crates/wayland-client/0.31.15) | 0.31.15 | other | MIT | MIT | via calloop-wayland-source, smithay-client-toolkit, wayland-cursor, wayland-protocols, wayland-protocols-experimental, wayland-protocols-misc, wayland-protocols-wlr |
| [wayland-csd-frame](https://crates.io/crates/wayland-csd-frame/0.3.0) | 0.3.0 | other | MIT | MIT | via smithay-client-toolkit |
| [wayland-cursor](https://crates.io/crates/wayland-cursor/0.31.14) | 0.31.14 | other | MIT | MIT | via smithay-client-toolkit |
| [wayland-protocols](https://crates.io/crates/wayland-protocols/0.32.13) | 0.32.13 | other | MIT | MIT | via smithay-client-toolkit, wayland-protocols-experimental, wayland-protocols-misc, wayland-protocols-wlr |
| [wayland-protocols-experimental](https://crates.io/crates/wayland-protocols-experimental/20250721.0.1) | 20250721.0.1 | other | MIT | MIT | via smithay-client-toolkit |
| [wayland-protocols-misc](https://crates.io/crates/wayland-protocols-misc/0.3.12) | 0.3.12 | other | MIT | MIT | via smithay-client-toolkit |
| [wayland-protocols-wlr](https://crates.io/crates/wayland-protocols-wlr/0.3.12) | 0.3.12 | other | MIT | MIT | via smithay-client-toolkit |
| [wayland-scanner](https://crates.io/crates/wayland-scanner/0.31.11) | 0.31.11 | other | MIT | MIT | via smithay-client-toolkit, wayland-client, wayland-protocols, wayland-protocols-experimental, wayland-protocols-misc, wayland-protocols-wlr |
| [wayland-sys](https://crates.io/crates/wayland-sys/0.31.11) | 0.31.11 | other | MIT | MIT | via wayland-backend |
| [web-sys](https://crates.io/crates/web-sys/0.3.107) | 0.3.107 | other | MIT OR Apache-2.0 | MIT | via eframe, egui_glow, glow, rfd, webbrowser, wgpu-types, winit |
| [web-time](https://crates.io/crates/web-time/1.1.0) | 1.1.0 | GUI | MIT OR Apache-2.0 | MIT | via eframe, egui-wgpu, egui-winit, winit |
| [webbrowser](https://crates.io/crates/webbrowser/1.2.8) | 1.2.8 | GUI | MIT OR Apache-2.0 | MIT | via egui-winit |
| [weezl](https://crates.io/crates/weezl/0.1.12) | 0.1.12 | other | MIT OR Apache-2.0 | MIT | via tiff |
| [wgpu](https://crates.io/crates/wgpu/27.0.1) | 27.0.1 | inactive | MIT OR Apache-2.0 | MIT | via egui-wgpu |
| [wgpu-core](https://crates.io/crates/wgpu-core/27.0.3) | 27.0.3 | inactive | MIT OR Apache-2.0 | MIT | via wgpu |
| [wgpu-core-deps-windows-linux-android](https://crates.io/crates/wgpu-core-deps-windows-linux-android/27.0.0) | 27.0.0 | inactive | MIT OR Apache-2.0 | MIT | via wgpu-core |
| [wgpu-hal](https://crates.io/crates/wgpu-hal/27.0.4) | 27.0.4 | inactive | MIT OR Apache-2.0 | MIT | via wgpu, wgpu-core, wgpu-core-deps-windows-linux-android |
| [wgpu-types](https://crates.io/crates/wgpu-types/27.0.1) | 27.0.1 | inactive | MIT OR Apache-2.0 | MIT | via wgpu, wgpu-core, wgpu-hal |
| [windows-link](https://crates.io/crates/windows-link/0.100.0) | 0.100.0 | other | MIT OR Apache-2.0 | MIT | via jni |
| [windows-link](https://crates.io/crates/windows-link/0.101.0) | 0.101.0 | other | MIT OR Apache-2.0 | MIT | via windows-sys |
| [windows-link](https://crates.io/crates/windows-link/0.2.1) | 0.2.1 | both | MIT OR Apache-2.0 | MIT | via gethostname, libloading, parking_lot_core, windows-sys |
| [windows-sys](https://crates.io/crates/windows-sys/0.101.0) | 0.101.0 | other | MIT OR Apache-2.0 | MIT | via polling |
| [windows-sys](https://crates.io/crates/windows-sys/0.52.0) | 0.52.0 | GUI | MIT OR Apache-2.0 | MIT | via glutin, glutin_egl_sys, winit |
| [windows-sys](https://crates.io/crates/windows-sys/0.59.0) | 0.59.0 | GUI | MIT OR Apache-2.0 | MIT | via rfd, rustix |
| [windows-sys](https://crates.io/crates/windows-sys/0.61.2) | 0.61.2 | both | MIT OR Apache-2.0 | MIT | via arboard, ctrlc, eframe, errno, rustix, stacker, tempfile, winreg |
| [windows-targets](https://crates.io/crates/windows-targets/0.52.6) | 0.52.6 | GUI | MIT OR Apache-2.0 | MIT | via windows-sys |
| [windows_aarch64_gnullvm](https://crates.io/crates/windows_aarch64_gnullvm/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_aarch64_msvc](https://crates.io/crates/windows_aarch64_msvc/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_i686_gnu](https://crates.io/crates/windows_i686_gnu/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_i686_gnullvm](https://crates.io/crates/windows_i686_gnullvm/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_i686_msvc](https://crates.io/crates/windows_i686_msvc/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_x86_64_gnu](https://crates.io/crates/windows_x86_64_gnu/0.52.6) | 0.52.6 | GUI | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_x86_64_gnullvm](https://crates.io/crates/windows_x86_64_gnullvm/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [windows_x86_64_msvc](https://crates.io/crates/windows_x86_64_msvc/0.52.6) | 0.52.6 | other | MIT OR Apache-2.0 | MIT | via windows-targets |
| [winit](https://crates.io/crates/winit/0.30.13) | 0.30.13 | GUI | Apache-2.0 | Apache-2.0 | via eframe, egui-wgpu, egui-winit, egui_glow, glutin-winit |
| [winnow](https://crates.io/crates/winnow/1.0.5) | 1.0.5 | other | MIT | MIT | via toml_edit, toml_parser |
| [winreg](https://crates.io/crates/winreg/0.56.0) | 0.56.0 | both | MIT | MIT | Read-only installation discovery |
| [writeable](https://crates.io/crates/writeable/0.6.4) | 0.6.4 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_locale_core, icu_provider |
| [x11-dl](https://crates.io/crates/x11-dl/2.21.0) | 2.21.0 | other | MIT | MIT | via glutin, glutin_glx_sys, winit |
| [x11rb](https://crates.io/crates/x11rb/0.13.2) | 0.13.2 | other | MIT OR Apache-2.0 | MIT | via arboard, winit |
| [x11rb-protocol](https://crates.io/crates/x11rb-protocol/0.13.2) | 0.13.2 | other | MIT OR Apache-2.0 | MIT | via x11rb |
| [xcursor](https://crates.io/crates/xcursor/0.3.12) | 0.3.12 | other | MIT | MIT | via wayland-cursor |
| [xkbcommon-dl](https://crates.io/crates/xkbcommon-dl/0.4.2) | 0.4.2 | other | MIT | MIT | via winit |
| [xkeysym](https://crates.io/crates/xkeysym/0.2.1) | 0.2.1 | other | MIT OR Apache-2.0 OR Zlib | MIT | via smithay-client-toolkit, xkbcommon-dl |
| [xml-rs](https://crates.io/crates/xml-rs/0.8.29) | 0.8.29 | build | MIT | MIT | via gl_generator |
| [yoke](https://crates.io/crates/yoke/0.8.4) | 0.8.4 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_collections, icu_provider, zerotrie, zerovec |
| [yoke-derive](https://crates.io/crates/yoke-derive/0.8.4) | 0.8.4 | build | Unicode-3.0 | Unicode-3.0 | via yoke |
| [zerocopy](https://crates.io/crates/zerocopy/0.8.66) | 0.8.66 | both | BSD-2-Clause OR Apache-2.0 OR MIT | MIT | via ahash, dds, half |
| [zerocopy-derive](https://crates.io/crates/zerocopy-derive/0.8.66) | 0.8.66 | build | BSD-2-Clause OR Apache-2.0 OR MIT | MIT | via zerocopy |
| [zerofrom](https://crates.io/crates/zerofrom/0.1.8) | 0.1.8 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_collections, icu_provider, yoke, zerotrie, zerovec |
| [zerofrom-derive](https://crates.io/crates/zerofrom-derive/0.1.8) | 0.1.8 | build | Unicode-3.0 | Unicode-3.0 | via zerofrom |
| [zeroize](https://crates.io/crates/zeroize/1.9.2) | 1.9.2 | both | Apache-2.0 OR MIT | MIT | Clear local configuration and cipher buffers |
| [zerotrie](https://crates.io/crates/zerotrie/0.2.5) | 0.2.5 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_properties, icu_provider |
| [zerovec](https://crates.io/crates/zerovec/0.11.9) | 0.11.9 | GUI | Unicode-3.0 | Unicode-3.0 | via icu_collections, icu_locale_core, icu_normalizer, icu_properties, icu_provider, potential_utf, tinystr |
| [zerovec-derive](https://crates.io/crates/zerovec-derive/0.11.7) | 0.11.7 | build | Unicode-3.0 | Unicode-3.0 | via zerovec |
| [zlib-rs](https://crates.io/crates/zlib-rs/0.6.10) | 0.6.10 | both | Zlib | Zlib | via flate2 |
| [zmij](https://crates.io/crates/zmij/1.0.23) | 1.0.23 | both | MIT | MIT | via serde_json |
| [zune-core](https://crates.io/crates/zune-core/0.5.5) | 0.5.5 | other | MIT OR Apache-2.0 OR Zlib | MIT | via zune-jpeg |
| [zune-jpeg](https://crates.io/crates/zune-jpeg/0.5.17) | 0.5.17 | other | MIT OR Apache-2.0 OR Zlib | MIT | via tiff |
