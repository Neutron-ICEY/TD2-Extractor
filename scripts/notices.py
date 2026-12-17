"""Generate the dependency inventory and binary notices from a fetched, locked graph.

Requires Python 3.11+ and Cargo. No source downloads, network requests or Git calls.
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-gnu"
SDF_SOURCE = "https://github.com/Starodubysko/hunter-sdf-mcp/blob/7d7e2e8ffd6519bfcce73569f1852e864fc581a3"
SDF_SPEC = f"{SDF_SOURCE}/docs/HUNTER_SDF_SPEC.md"
SDF_SECTIONS = (
    ("WEST v37 header and section layout, section 1.2", "L26-L49"),
    ("Archive directory tree, section 3.1", "L110-L120"),
    ("v37 chunk descriptors, packages and pages, sections 3.3–4.2", "L136-L162"),
    ("STF v2 texture headers, mip order and alignment, section 5.1", "L166-L189"),
    ("MMB vertex attributes and bone records, section 5.2", "L191-L217"),
)
PURPOSE = {
    "aes": "AES-192 for externally configured WEST v37 data",
    "bytemuck": "Pixel buffer layout",
    "claxon": "Independent FLAC round-trip validation in audio tests",
    "clap": "Command-line parsing and help",
    "ctrlc": "Keyboard cancellation",
    "dds": "DDS parsing and decoding",
    "eframe": "Native egui desktop window and OpenGL rendering",
    "flate2": "DEFLATE container decoding",
    "image": "Raster image encoding",
    "lewton": "Vorbis audio packet decoding",
    "lztans": "Compressed archive pages",
    "md-5": "FLAC STREAMINFO checksum of PCM samples",
    "ofb": "Output feedback mode for encoded v37 prefixes",
    "postcard": "Compact index records",
    "rfd": "Windows file and directory dialogs",
    "serde": "Structured data and index records",
    "serde_json": "Local configuration, CLI output, manifests, BV2, materials and glTF 2.0",
    "sha2": "TOC, index and byte range checksums",
    "steamlocate": "Steam library and application discovery",
    "tempfile": "Safe staging files and isolated synthetic tests",
    "thiserror": "Typed errors",
    "tiff": "TIFF output with an explicit alpha tag",
    "winreg": "Read-only installation discovery",
    "zeroize": "Clear local configuration and cipher buffers",
}


def metadata() -> dict:
    output = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=ROOT,
    )
    return json.loads(output)


def tree(target: str, edges: str, *roots: str) -> set[str]:
    # Cargo metadata can include optional packages reached by other features or
    # targets. Ask Cargo to resolve each binary independently before merging.
    packages = [arg for root in roots for arg in ("-p", root)] or ["--workspace"]
    output = subprocess.check_output(
        ["cargo", "tree", "--locked", "--offline", "--target", target, *packages,
         "--edges", edges, "--prefix", "none", "--format", "{p}", "--color", "never"],
        cwd=ROOT, encoding="utf-8",
    )
    result = set()
    for line in output.splitlines():
        if line.strip():
            name, version, *_ = line.split()
            if not version.startswith("v"):
                raise ValueError(f"Unexpected cargo tree output: {line}")
            result.add(f"{name} {version[1:]}")
    return result


def scopes(target: str, packages: dict[str, dict]) -> dict[str, str]:
    cli = tree(target, "normal,no-proc-macro", "td2-cli")
    gui = tree(target, "normal,no-proc-macro", "td2-gui")
    build = tree(target, "normal,build", "td2-cli", "td2-gui")
    test = tree(target, "normal,build,dev")
    other = tree("all", "normal,build,dev")
    known = {label(p) for p in packages.values()}
    if not (cli | gui) <= build <= test or not (test | other) <= known:
        raise ValueError("Cargo tree and metadata disagree")
    groups = [("both", cli & gui), ("CLI", cli), ("GUI", gui), ("build", build),
              ("test", test), ("other", other), ("inactive", known)]
    return {name: next(group for group, members in groups if name in members) for name in known}


def label(package: dict) -> str:
    return f"{package['name']} {package['version']}"


def selected(package: dict) -> tuple[str, ...]:
    """Choose one permitted alternative and preserve both parts of any AND."""
    declaration = package["license"]
    if declaration == "(MIT OR Apache-2.0) AND Unicode-3.0":
        return "MIT", "Unicode-3.0"
    if declaration == "Apache-2.0 AND MIT":
        return "Apache-2.0", "MIT"
    if not declaration or " AND " in declaration or "(" in declaration:
        raise ValueError(f"Review license expression for {label(package)}")
    options = {s.strip() for s in declaration.replace("/", " OR ").split(" OR ")}
    if package["name"] == "r-efi" and "Apache-2.0" in options:
        return ("Apache-2.0",)
    for choice in ("MIT", "BSD-3-Clause", "Apache-2.0", "Apache-2.0 WITH LLVM-exception",
                   "Unicode-3.0", "Zlib", "BSL-1.0", "CC0-1.0", "ISC"):
        if choice in options:
            return (choice,)
    raise ValueError(f"Review license for {label(package)}: {declaration}")


def check_text(text: str, license_id: str, name: str) -> None:
    markers = {
        "MIT": ("permission is hereby granted", "the software is provided",
                "the software or the use or other dealings in the software"),
        "Apache-2.0": ("apache license", "version 2.0", "end of terms and conditions"),
        "Apache-2.0 WITH LLVM-exception": ("apache license", "end of terms and conditions",
                                          "llvm exceptions", "combined software"),
        "Unicode-3.0": ("unicode license v3", "copyright and permission notice", "copyright holder"),
        "BSD-3-Clause": ("redistribution and use", "redistributions in binary form",
                         "neither the name", "possibility of such damage"),
        "Zlib": ("this software is provided", "altered source versions", "source distribution"),
        "BSL-1.0": ("boost software license - version 1.0", "the copyright notices",
                    "dealings in the software"),
        "CC0-1.0": ("cc0 1.0 universal", "waiver", "public license fallback", "use of the work"),
        "ISC": ("permission to use, copy, modify", "the software is provided", "use or performance"),
    }
    compact = " ".join(text.lower().split())
    if len(compact) < 500 or not all(part in compact for part in markers[license_id]):
        raise ValueError(f"Review {license_id} text for {name}")


def supplements(external: list[dict]) -> dict[str, dict[str, str]]:
    """Verify the frozen texts for packages that omit license files on crates.io."""
    folder = ROOT / "scripts/licenses"
    sources = json.loads((folder / "sources.json").read_text(encoding="utf-8"))
    packages = {label(p): p for p in external}
    result: dict[str, dict[str, str]] = {}
    for filename, entry in sources.items():
        if Path(filename).name != filename or not filename.endswith(".txt"):
            raise ValueError(f"Unexpected license filename {filename}")
        raw = (folder / filename).read_text(encoding="utf-8")
        if hashlib.sha256(raw.encode()).hexdigest() != entry["sha256"]:
            raise ValueError(f"License text changed: {filename}")
        kind = entry["license"]
        for url, names in entry["sources"].items():
            for name in names:
                if name not in packages or kind in result.get(name, {}):
                    raise ValueError(f"Stale or duplicate license source: {name}")
                p = packages[name]
                if kind != "notice" and kind not in selected(p):
                    raise ValueError(f"Unexpected {kind} source for {name}")
                if url.startswith("https://raw.githubusercontent.com/") and "/spdx/" not in url:
                    vcs = Path(p["manifest_path"]).with_name(".cargo_vcs_info.json")
                    sha = json.loads(vcs.read_text(encoding="utf-8"))["git"]["sha1"]
                    if f"/{sha}/" not in url:
                        raise ValueError(f"Review upstream license revision for {name}")
                heading = url
                if filename == "MIT-SPDX.txt":
                    heading += "\nStandard MIT template. The published package declares MIT without a license file."
                    if p["authors"]:
                        heading += "\nPackage authors: " + ", ".join(p["authors"])
                result.setdefault(name, {})[kind] = f"{heading}\n\n{raw.strip()}"
    return result


# Additional notices embedded in sources, outside the package-level license.
# Each span must consist entirely of comment lines.
HEADERS = {
    "ab_glyph_rasterizer": ("src/raster.rs", 1, 18),
    "astc-decode": ("src/lib.rs", 1, 33),
    "clap_derive": ("src/lib.rs", 1, 13),
    "claxon": ("src/lib.rs", 1, 6),
    "cursor-icon": ("src/lib.rs", 34, 102),
    "dpi": ("src/libm.rs", 1, 11),
    "gethostname": ("src/lib.rs", 1, 13),
    "gl_generator": ("lib.rs", 1, 13),
    "icu_provider": ("src/marker.rs", 251, 262),
    "khronos_api": ("src/lib.rs", 1, 13),
    "winit": ("src/keyboard.rs", 3, 70),
    "x11rb": ("src/cursor/find_cursor.rs", 3, 8),
}


def extra_notices(name: str, source: Path) -> list[str]:
    result = []
    if name in HEADERS:
        filename, start, end = HEADERS[name]
        lines = (source / filename).read_text(encoding="utf-8").splitlines()[start - 1:end]
        if len(lines) != end - start + 1 or any(s.strip() and not s.lstrip().startswith("//") for s in lines):
            raise ValueError(f"Review embedded notice for {name}")
        notice = "\n".join(s.lstrip().removeprefix("//").removeprefix(" ") for s in lines)
        if "Copyright" not in notice or (name in {"winit", "cursor-icon"} and
                                         "END OF W3C SHORT NOTICE" not in notice):
            raise ValueError(f"Review attribution in {name}/{filename}")
        result.append(f"{filename}\n\n{notice}")
    if name == "gl_generator":
        first = (source / "registry/mod.rs").read_text(encoding="utf-8").splitlines()[0]
        if not first.startswith("// Copyright"):
            raise ValueError("Review gl_generator registry attribution")
        result.append(first.removeprefix("// "))
    if name == "khronos_api":
        for filename, start, stop in [("api/xml/wgl.xml", "<comment>", "-----"),
                                      ("api_egl/api/egl.xml", "<!--", "-->")]:
            registry = (source / filename).read_text(encoding="utf-8")
            notice, end, _ = registry.partition(start)[2].partition(stop)
            if not end or "Khronos Group" not in notice or not 500 < len(notice) < 3000:
                raise ValueError(f"Review API registry notice in {filename}")
            result.append(f"{filename}\n\n{notice.strip()}")
    return result


def texts(package: dict, additional: dict[str, str]) -> list[str]:
    source = Path(package["manifest_path"]).parent
    files = {p.name.lower(): p for p in source.iterdir() if p.is_file()}
    if (source / "LICENSES").is_dir():
        files.update({p.name.lower(): p for p in (source / "LICENSES").iterdir() if p.is_file()})
    result = extra_notices(package["name"], source)
    for kind in selected(package):
        if kind in additional:
            content = additional[kind]
        else:
            choices = ["license", "license.md", "license.txt"]
            if kind == "MIT":
                choices = ["license-mit", "license-mit.md", "license-mit.txt",
                           "license.mit", "mit.txt", "license-libm-mit"] + choices
            if kind == "Unicode-3.0" and "license-unicode" in files:
                choices = ["license-unicode"]
            path = next((files[k] for k in choices if k in files), None)
            if path is None:
                raise ValueError(f"Review missing {kind} license for {label(package)}")
            raw = path.read_text(encoding="utf-8-sig").strip()
            raw = "\n".join(line.rstrip(" \t") for line in raw.split("\n"))
            content = f"{path.relative_to(source).as_posix()}\n\n{raw}"
        check_text(content.split("\n\n", 1)[1], kind, label(package))
        result.append(content)
    if "notice" in additional:
        result.append(additional["notice"])
    extras = [path for key, path in sorted(files.items())
              if key.startswith(("notice", "copyright", "attribution"))]
    if package["name"] == "tracing-core":
        extras.append(source / "src/spin/LICENSE")
    for path in extras:
        text = path.read_text(encoding="utf-8-sig").strip()
        if len(text) < 80:
            raise ValueError(f"Review short notice for {label(package)}")
        result.append(f"{path.relative_to(source).as_posix()}\n\n{text}")
    return result


def generate(target: str) -> dict[str, str]:
    all_graph = metadata()
    packages = {p["id"]: p for p in all_graph["packages"]}
    scope_by_label = scopes(target, packages)
    external = sorted((p for p in packages.values() if p["source"]), key=label)
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    if {label(p) for p in external} != {label(p) for p in lock["package"] if "source" in p}:
        raise ValueError("Cargo.lock and metadata disagree")
    extra = supplements(external)
    parents: dict[str, set[str]] = {key: set() for key in packages}
    for node in all_graph["resolve"]["nodes"]:
        for dep in node["deps"]:
            parents[dep["pkg"]].add(packages[node["id"]]["name"])

    rows = []
    notices = [
        "TD2 Extractor — third-party notices",
        f"Target {target}",
        "These notices cover both executables, build and test dependencies, other",
        "targets, inactive packages in Cargo.lock and the Xiph.Org data in td2-audio.",
        "See THIRD_PARTY.md for the meaning of each scope. Inclusion in this list",
        "does not imply that a package is linked into either executable.",
        "Each component retains its own license. For alternative licenses, the",
        "selected text is identified in the corresponding section.", "",
        "Format references for independently written readers and writers:",
        "Snowdrop SDF Binary Specification (MIT), Starodubysko",
        f"{SDF_SOURCE}/LICENSE",
        *(f"{title}\n{SDF_SPEC}#{lines}" for title, lines in SDF_SECTIONS),
        "Animation Compression Library v1.3.5 (MIT), Nicholas Frechette and ACL contributors",
        "https://github.com/nfrechette/acl/tree/v1.3.5",
        "Khronos glTF 2.0 specification",
        "https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html",
        "No ACL library, glTF schemas or reference assets are bundled.",
    ]
    counts = {s: 0 for s in ("both", "CLI", "GUI", "build", "test", "other", "inactive")}
    for p in external:
        key = p["id"]
        scope = scope_by_label[label(p)]
        counts[scope] += 1
        if p["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise ValueError(f"Review package origin for {label(p)}")
        name, version = p["name"], p["version"]
        url = f"https://crates.io/crates/{name}/{version}"
        purpose = PURPOSE.get(name, "via " + ", ".join(sorted(parents[key])))
        if any(parent.startswith("td2-") for parent in parents[key]) and name not in PURPOSE:
            raise ValueError(f"Document direct dependency {name}")
        choice = " AND ".join(selected(p))
        rows.append(f"| [{name}]({url}) | {version} | {scope} | {p['license']} | {choice} | {purpose} |")
        notices += ["", "=" * 72, label(p), url, f"Declared: {p['license']}",
                    f"Selected: {choice}", f"Scope: {scope}", ""]
        notices.append("\n\n".join(texts(p, extra.get(label(p), {}))))

    xiph = (ROOT / "crates/td2-audio/XIPH-LICENSE.txt").read_text(encoding="utf-8")
    clauses = ("libvorbis 1.3.7 (BSD-3-Clause)", "COPYRIGHT 1994-2007",
               "Copyright (c) 2002-2020 Xiph.org Foundation",
               "Redistributions of source code", "Redistributions in binary form",
               "Neither the name", "THIS SOFTWARE IS PROVIDED", "POSSIBILITY OF SUCH DAMAGE.")
    if not all(clause in xiph for clause in clauses):
        raise ValueError("Review Xiph.Org attribution")
    notices += ["", "=" * 72, xiph.rstrip()]

    inventory = [
        "# Third-party inventory", "",
        "## Audio data", "",
        "Xiph.Org libvorbis 1.3.7 codebook data is distributed under BSD-3-Clause.",
        "See the [attribution and license](crates/td2-audio/XIPH-LICENSE.txt) and the",
        "[source archive](https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.xz).",
        "The source generator `crates/td2-audio/xiph.py` reads public codebooks from the unpacked archive.",
        "The generated data is included separately from the Cargo dependencies below.", "",
        "## Format references", "",
        "The archive, texture and model readers were implemented independently with reference to",
        f"Starodubysko's *Snowdrop SDF Binary Specification* ([MIT]({SDF_SOURCE}/LICENSE)).", "",
        *(f"- [{title}]({SDF_SPEC}#{lines})" for title, lines in SDF_SECTIONS), "",
        "The Rust animation decoder was written independently using the public layout",
        "definitions in [Animation Compression Library v1.3.5](https://github.com/nfrechette/acl/tree/v1.3.5)",
        "by Nicholas Frechette and contributors ([MIT](https://github.com/nfrechette/acl/blob/v1.3.5/LICENSE)).",
        "The scene writer follows the [Khronos glTF 2.0 specification](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html).",
        "Neither ACL code, glTF schemas nor reference assets are bundled.", "",
        "## Cargo dependencies", "",
        f"Target `{target}`. The lockfile includes {len(external)} external package versions.", "",
        f"- **both** includes {counts['both']} ordinary dependencies shared by the CLI and GUI.",
        f"- **CLI** adds {counts['CLI']} ordinary dependencies specific to the command line.",
        f"- **GUI** adds {counts['GUI']} ordinary dependencies specific to the desktop application.",
        f"- **build** adds {counts['build']} build dependencies and procedural macros.",
        f"- **test** counts additional dependencies for workspace tests on this target ({counts['test']}).",
        f"- **other** adds {counts['other']} packages in Cargo's all-target tree.",
        f"- **inactive** includes {counts['inactive']} locked packages absent from those trees.", "",
        "Scopes come from `cargo tree` with the workspace's current features, in the order above.",
        "They describe dependency resolution. Linkers and optimizers may omit unused code.",
        "The GUI uses system fonts. The default egui font bundle is disabled.", "",
        "See [notices](THIRD_PARTY_NOTICES.txt) for the selected texts and attributions.",
        "The [supplemental source list](scripts/licenses/sources.json) identifies package versions,",
        "upstream revisions or standard license texts, and SHA-256 digests with LF line endings.",
        "Where an upstream text was unavailable, the standard text follows the Cargo declaration.",
        "For Apple platforms, also review the SDK notes in the [objc2 license](scripts/licenses/objc2-NOTICE.txt).",
        "Review compiler runtime, platform SDKs and operating system components separately when packaging.",
        "Run `cargo fetch --locked` before `python scripts/notices.py --check`. The check runs offline.", "",
        "| Package | Version | Scope | Declared license | Selected license | Purpose or parent |",
        "|---|---|---|---|---|---|", *rows,
    ]
    return {"THIRD_PARTY.md": "\n".join(inventory) + "\n",
            "THIRD_PARTY_NOTICES.txt": "\n".join(notices) + "\n"}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Validate existing output without writing")
    parser.add_argument("--target", default=TARGET)
    args = parser.parse_args()
    outputs = generate(args.target)
    for name, text in outputs.items():
        path = ROOT / name
        if args.check:
            if not path.exists() or path.read_text(encoding="utf-8") != text:
                raise SystemExit(f"{name} must be regenerated")
        else:
            path.write_text(text, encoding="utf-8", newline="\n")
        print(f"{name}  {len(text.encode('utf-8'))} bytes")


if __name__ == "__main__":
    main()
